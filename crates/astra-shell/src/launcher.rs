use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    process::ExitCode,
    time::{SystemTime, UNIX_EPOCH},
};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Anchor, AnimatedValue, App, Appearance, Canvas, DockConfig, Event,
    KeyboardInteractivity, Keysym, LauncherCategory, LauncherCategoryChip, LauncherDir,
    LauncherItem, LauncherLayout, LauncherSort, LauncherSpec, LauncherView, Layer, LayerOptions,
    MenuItem, MenuPlacement, MenuState, PANEL_HEIGHT, Pointer, Rect, SpringValue, TextInputState,
    TextKeyResult, Theme, channel, classify_app_category, draw_launcher, draw_panel_menu_with_glass,
    move_launcher_selection, render_offscreen, run_layer,
};

use crate::{
    dock::pins,
    sys::{AppEntry, app_dock_pin, discover_apps},
};

const OPEN_DURATION_MS: f32 = 160.0;
const CLOSE_DURATION_MS: f32 = 120.0;
const DOCK_CLEARANCE: i32 = 96;
const SCROLL_THRESHOLD: f64 = 12.0;
const LIST_ROW_STRIDE: i32 = 46;
const CTX_OPEN: u32 = 1;
const CTX_PIN: u32 = 2;

#[derive(Clone, Debug, PartialEq, Eq)]
struct LauncherPrefs {
    view: LauncherView,
    sort: LauncherSort,
    recents: Vec<(String, u32, u64)>,
}

impl Default for LauncherPrefs {
    fn default() -> Self {
        Self {
            view: LauncherView::Grid,
            sort: LauncherSort::Suggested,
            recents: Vec::new(),
        }
    }
}

fn state_path() -> Option<PathBuf> {
    Some(DockConfig::user_path()?.with_file_name("launcher-state.list"))
}

fn now_unix_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn read_prefs(path: &Path) -> LauncherPrefs {
    let Ok(content) = fs::read_to_string(path) else {
        return LauncherPrefs::default();
    };
    let mut prefs = LauncherPrefs::default();
    for line in content.lines() {
        if let Some(v) = line.strip_prefix("view=") {
            prefs.view = match v.trim() {
                "list" => LauncherView::List,
                _ => LauncherView::Grid,
            };
        } else if let Some(s) = line.strip_prefix("sort=") {
            prefs.sort = match s.trim() {
                "az" => LauncherSort::Alphabetical,
                _ => LauncherSort::Suggested,
            };
        } else if let Some(rest) = line.strip_prefix("recent=") {
            let mut parts = rest.split('\t');
            if let (Some(id), Some(count), Some(ts)) = (
                parts.next().filter(|s| !s.is_empty()),
                parts.next().and_then(|s| s.parse::<u32>().ok()),
                parts.next().and_then(|s| s.parse::<u64>().ok()),
            ) {
                prefs.recents.push((id.to_owned(), count, ts));
            }
        }
    }
    prefs
}

fn write_prefs(path: &Path, prefs: &LauncherPrefs) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut out = String::new();
    out.push_str(match prefs.view {
        LauncherView::Grid => "view=grid\n",
        LauncherView::List => "view=list\n",
    });
    out.push_str(match prefs.sort {
        LauncherSort::Suggested => "sort=suggested\n",
        LauncherSort::Alphabetical => "sort=az\n",
    });
    for (id, count, ts) in prefs.recents.iter().take(24) {
        let clean: String = id.chars().filter(|c| !c.is_control() && *c != '\t').collect();
        if !clean.is_empty() {
            out.push_str(&format!("recent={clean}\t{count}\t{ts}\n"));
        }
    }
    let tmp = path.with_extension("tmp");
    fs::write(&tmp, out)?;
    fs::rename(tmp, path)
}

pub(crate) fn saved_view() -> LauncherView {
    state_path()
        .map(|p| read_prefs(&p).view)
        .unwrap_or(LauncherView::Grid)
}

pub(crate) fn set_saved_view(view: LauncherView) {
    let Some(path) = state_path() else {
        return;
    };
    let mut prefs = read_prefs(&path);
    if prefs.view != view {
        prefs.view = view;
        let _ = write_prefs(&path, &prefs);
    }
}

fn app_recent_id(app: &AppEntry) -> String {
    app.desktop_id
        .clone()
        .unwrap_or_else(|| app.exec.clone())
}

fn category_locale_key(category: LauncherCategory) -> &'static str {
    match category {
        LauncherCategory::All => "shell-apps-all",
        LauncherCategory::Suggested => "shell-apps-suggested",
        LauncherCategory::Utilities => "shell-apps-cat-utilities",
        LauncherCategory::Productivity => "shell-apps-cat-productivity",
        LauncherCategory::Internet => "shell-apps-cat-internet",
        LauncherCategory::Creativity => "shell-apps-cat-creativity",
        LauncherCategory::Development => "shell-apps-cat-development",
        LauncherCategory::Games => "shell-apps-cat-games",
        LauncherCategory::Other => "shell-apps-cat-other",
    }
}

struct AppContextMenu {
    app_idx: usize,
    menu: MenuState,
    hits: RefCell<Option<(Rect, Vec<Rect>)>>,
}

pub(super) struct LauncherApp {
    size: (i32, i32),
    appearance: Appearance,
    theme: Theme,
    messages: Messages,
    apps: Vec<AppEntry>,
    app_categories: Vec<LauncherCategory>,
    pinned_keys: HashSet<String>,
    prefs: LauncherPrefs,
    interactive: bool,
    active_category: LauncherCategory,
    query: TextInputState,
    page: usize,
    page_offset: SpringValue,
    list_scroll: f32,
    open_anim: AnimatedValue,
    closing: bool,
    started_anim: bool,
    selected: Option<usize>,
    keyboard_nav: bool,
    hovered: Option<usize>,
    pressed: Option<usize>,
    hovered_suggested: Option<usize>,
    pressed_suggested: Option<usize>,
    hovered_pin: Option<usize>,
    pointer: Option<(i32, i32)>,
    scroll_accum: f64,
    context_menu: Option<AppContextMenu>,
    layout: RefCell<LauncherLayout>,
}

impl LauncherApp {
    pub(super) fn new(appearance: Appearance, locale: &str, live: bool, instant: bool) -> Self {
        let messages = Messages::new(locale);
        let apps = discover_apps(&messages, locale, live);
        let app_categories = apps
            .iter()
            .map(|a| classify_app_category(&a.categories, a.badge, &a.exec))
            .collect();
        let interactive = !instant;
        let prefs = if interactive {
            state_path().map(|p| read_prefs(&p)).unwrap_or_default()
        } else {
            LauncherPrefs::default()
        };
        let pinned_keys = if interactive {
            pins::current().into_iter().map(|p| p.key).collect()
        } else {
            HashSet::new()
        };
        let mut open_anim = AnimatedValue::new(0.0);
        if instant || appearance.reduced_motion {
            open_anim.snap(1.0);
        } else {
            open_anim.snap(0.06);
            open_anim.set_target(1.0, OPEN_DURATION_MS, false);
        }
        Self {
            size: (1280, 800),
            theme: Theme::for_mode(appearance.mode),
            appearance,
            messages,
            apps,
            app_categories,
            pinned_keys,
            prefs,
            interactive,
            active_category: LauncherCategory::All,
            query: TextInputState::new("", false),
            page: 0,
            page_offset: SpringValue::snappy(0.0),
            list_scroll: 0.0,
            open_anim,
            closing: false,
            started_anim: instant || appearance.reduced_motion,
            selected: Some(0),
            keyboard_nav: false,
            hovered: None,
            pressed: None,
            hovered_suggested: None,
            pressed_suggested: None,
            hovered_pin: None,
            pointer: None,
            scroll_accum: 0.0,
            context_menu: None,
            layout: RefCell::new(LauncherLayout::default()),
        }
    }

    fn save_prefs(&self) {
        if self.interactive
            && let Some(path) = state_path()
        {
            let _ = write_prefs(&path, &self.prefs);
        }
    }

    fn recent_rank(&self) -> HashMap<String, (u32, u64)> {
        self.prefs
            .recents
            .iter()
            .map(|(id, count, ts)| (id.clone(), (*count, *ts)))
            .collect()
    }

    fn suggested_indices(&self) -> Vec<usize> {
        let ranks = self.recent_rank();
        let mut ranked: Vec<(usize, u32, u64, bool)> = self
            .apps
            .iter()
            .enumerate()
            .map(|(idx, app)| {
                let id = app_recent_id(app);
                let (count, ts) = ranks.get(&id).copied().unwrap_or((0, 0));
                (idx, count, ts, app.is_native)
            })
            .collect();
        ranked.sort_by(|a, b| {
            b.2.cmp(&a.2)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| b.3.cmp(&a.3))
                .then_with(|| a.0.cmp(&b.0))
        });
        ranked.into_iter().take(5).map(|(idx, ..)| idx).collect()
    }

    fn available_categories(&self) -> Vec<LauncherCategory> {
        let mut out = vec![LauncherCategory::All, LauncherCategory::Suggested];
        for candidate in [
            LauncherCategory::Utilities,
            LauncherCategory::Productivity,
            LauncherCategory::Internet,
            LauncherCategory::Creativity,
            LauncherCategory::Development,
            LauncherCategory::Games,
            LauncherCategory::Other,
        ] {
            if self.app_categories.contains(&candidate) {
                out.push(candidate);
            }
        }
        out
    }

    fn filtered_indices(&self) -> Vec<usize> {
        let q = self.query.text().trim().to_lowercase();
        let mut indices: Vec<usize> = if q.is_empty() && self.active_category == LauncherCategory::Suggested {
            self.suggested_indices()
        } else {
            self.apps
                .iter()
                .enumerate()
                .filter(|(idx, a)| {
                    let cat_ok = !q.is_empty()
                        || self.active_category == LauncherCategory::All
                        || self.app_categories[*idx] == self.active_category;
                    if !cat_ok {
                        return false;
                    }
                    if q.is_empty() {
                        return true;
                    }
                    a.name.to_lowercase().contains(&q)
                        || a.exec.to_lowercase().contains(&q)
                        || a.keywords.contains(&q)
                        || a.categories.contains(&q)
                })
                .map(|(idx, _)| idx)
                .collect()
        };

        if !q.is_empty() {
            indices.sort_by_key(|&idx| {
                let a = &self.apps[idx];
                let starts = a.name.to_lowercase().starts_with(&q);
                (!starts, !a.is_native, a.name.to_lowercase())
            });
        } else if self.active_category != LauncherCategory::Suggested {
            match self.prefs.sort {
                LauncherSort::Alphabetical => {
                    indices.sort_by_key(|&idx| self.apps[idx].name.to_lowercase());
                }
                LauncherSort::Suggested => {
                    let ranks = self.recent_rank();
                    indices.sort_by(|&ia, &ib| {
                        let a = &self.apps[ia];
                        let b = &self.apps[ib];
                        let ra = ranks.get(&app_recent_id(a)).copied().unwrap_or((0, 0));
                        let rb = ranks.get(&app_recent_id(b)).copied().unwrap_or((0, 0));
                        rb.1.cmp(&ra.1)
                            .then_with(|| rb.0.cmp(&ra.0))
                            .then_with(|| b.is_native.cmp(&a.is_native))
                            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    });
                }
            }
        }
        indices
    }

    fn is_pinned(&self, app: &AppEntry) -> bool {
        app_dock_pin(app).is_some_and(|(key, _)| self.pinned_keys.contains(&key))
    }

    fn toggle_pin_app(&mut self, app_idx: usize) -> Action {
        let Some(app) = self.apps.get(app_idx) else {
            return Action::Ignore;
        };
        let Some((key, desktop_id)) = app_dock_pin(app) else {
            return Action::Ignore;
        };
        let currently_pinned = self.pinned_keys.contains(&key);
        let pin = pins::DockPin {
            key: key.clone(),
            desktop_id,
        };
        if self.interactive
            && let Err(error) = pins::set(&pin, !currently_pinned)
        {
            eprintln!("AstraOS Apps could not save Dock pin: {error}");
            return Action::Ignore;
        }
        if currently_pinned {
            self.pinned_keys.remove(&key);
        } else {
            self.pinned_keys.insert(key);
        }
        Action::Redraw
    }

    fn record_launch(&mut self, app_idx: usize) {
        let Some(app) = self.apps.get(app_idx) else {
            return;
        };
        let id = app_recent_id(app);
        let ts = now_unix_secs();
        if let Some(entry) = self.prefs.recents.iter_mut().find(|(k, _, _)| k == &id) {
            entry.1 = entry.1.saturating_add(1);
            entry.2 = ts;
        } else {
            self.prefs.recents.push((id, 1, ts));
        }
        self.prefs
            .recents
            .sort_by(|a, b| b.2.cmp(&a.2).then_with(|| b.1.cmp(&a.1)));
        self.prefs.recents.truncate(24);
        self.save_prefs();
    }

    fn set_page(&mut self, next: usize, total_pages: usize) -> Action {
        let clamped = next.min(total_pages.saturating_sub(1));
        if clamped == self.page {
            return Action::Ignore;
        }
        self.page = clamped;
        self.page_offset
            .set_target(clamped as f32, self.appearance.reduced_motion);
        if self.appearance.reduced_motion {
            Action::Redraw
        } else {
            Action::Animate
        }
    }

    fn reset_scroll_and_selection(&mut self) {
        self.page = 0;
        self.page_offset.snap(0.0);
        self.list_scroll = 0.0;
        self.selected = Some(0);
    }

    fn begin_close(&mut self) -> Action {
        self.context_menu = None;
        if self.closing {
            return if self.open_anim.value() > 0.005 {
                Action::Animate
            } else {
                Action::Close
            };
        }
        self.closing = true;
        self.open_anim
            .set_target(0.0, CLOSE_DURATION_MS, self.appearance.reduced_motion);
        if self.open_anim.value() <= 0.005 || self.appearance.reduced_motion {
            Action::Close
        } else {
            Action::Animate
        }
    }

    fn launch_app_index(&mut self, app_idx: usize) -> Action {
        if let Some(app) = self.apps.get(app_idx).cloned() {
            self.record_launch(app_idx);
            if self.interactive {
                app.launch();
            }
            return self.begin_close();
        }
        Action::Ignore
    }

    fn clear_search(&mut self) -> Action {
        if self.query.text().is_empty() {
            return Action::Ignore;
        }
        self.query = TextInputState::new("", false);
        self.reset_scroll_and_selection();
        self.keyboard_nav = false;
        Action::Redraw
    }

    fn toggle_sort(&mut self) -> Action {
        self.prefs.sort = match self.prefs.sort {
            LauncherSort::Suggested => LauncherSort::Alphabetical,
            LauncherSort::Alphabetical => LauncherSort::Suggested,
        };
        self.save_prefs();
        self.reset_scroll_and_selection();
        Action::Redraw
    }

    fn set_view(&mut self, view: LauncherView) -> Action {
        if self.prefs.view == view {
            return Action::Ignore;
        }
        self.prefs.view = view;
        self.save_prefs();
        self.reset_scroll_and_selection();
        Action::Redraw
    }

    fn set_category(&mut self, category: LauncherCategory) -> Action {
        if self.active_category == category {
            return Action::Ignore;
        }
        self.active_category = category;
        self.reset_scroll_and_selection();
        Action::Redraw
    }

    fn open_app_context_menu(&mut self, app_idx: usize, anchor: Rect) -> Action {
        let Some(app) = self.apps.get(app_idx) else {
            return Action::Ignore;
        };
        let mut items = vec![MenuItem {
            id: CTX_OPEN,
            label: self.messages.get("shell-dock-open"),
            shortcut: None,
            icon: None,
            checked: false,
            disabled: false,
            separator_before: false,
        }];
        if app_dock_pin(app).is_some() {
            let pinned = self.is_pinned(app);
            items.push(MenuItem {
                id: CTX_PIN,
                label: self.messages.get(if pinned {
                    "shell-dock-unpin"
                } else {
                    "shell-dock-pin"
                }),
                shortcut: None,
                icon: None,
                checked: false,
                disabled: false,
                separator_before: true,
            });
        }
        let mut menu = MenuState::default();
        menu.open_context_at(anchor, items, MenuPlacement::Auto, true);
        self.context_menu = Some(AppContextMenu {
            app_idx,
            menu,
            hits: RefCell::new(None),
        });
        Action::Redraw
    }

    fn activate_context_menu(&mut self, id: u32) -> Action {
        let Some(ctx) = self.context_menu.take() else {
            return Action::Ignore;
        };
        match id {
            CTX_OPEN => self.launch_app_index(ctx.app_idx),
            CTX_PIN => self.toggle_pin_app(ctx.app_idx),
            _ => Action::Redraw,
        }
    }

    fn ensure_list_selection_visible(&mut self, viewport_h: i32, content_h: i32) {
        if let Some(sel) = self.selected {
            let max_scroll = (content_h - viewport_h).max(0) as f32;
            let row_top = (sel as i32 * LIST_ROW_STRIDE) as f32;
            let row_bottom = row_top + 44.0;
            if row_top < self.list_scroll {
                self.list_scroll = row_top;
            } else if row_bottom > self.list_scroll + viewport_h as f32 {
                self.list_scroll = (row_bottom - viewport_h as f32).clamp(0.0, max_scroll);
            }
        }
    }

    fn is_animating(&self) -> bool {
        self.open_anim.is_active() || self.page_offset.is_active()
    }
}

impl App for LauncherApp {
    type Message = ();

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(w, h) => {
                self.size = (w, h);
                if !self.started_anim {
                    self.started_anim = true;
                    return Action::Animate;
                }
                Action::Redraw
            }
            Event::AppearanceChanged(a) => {
                self.appearance = a;
                self.theme = Theme::for_mode(a.mode);
                Action::Redraw
            }
            Event::Tick(dt) => {
                let open_active = if self.appearance.reduced_motion {
                    self.open_anim.snap(if self.closing { 0.0 } else { 1.0 });
                    false
                } else {
                    self.open_anim.advance(dt)
                };
                let page_active = if self.appearance.reduced_motion {
                    self.page_offset.snap(self.page as f32);
                    false
                } else {
                    self.page_offset.advance(dt)
                };
                if self.closing && self.open_anim.value() <= 0.005 {
                    return Action::Close;
                }
                if open_active || page_active {
                    Action::Animate
                } else {
                    Action::Redraw
                }
            }
            Event::Pointer(Pointer::Move, x, y) => {
                if self.closing {
                    return Action::Ignore;
                }
                self.pointer = Some((x, y));
                if let Some(ctx) = &mut self.context_menu {
                    ctx.menu.pointer = Some((x, y));
                    let hovered = ctx
                        .hits
                        .borrow()
                        .as_ref()
                        .and_then(|(_, rows)| rows.iter().position(|r| r.contains(x, y)));
                    if ctx.menu.highlighted != hovered {
                        ctx.menu
                            .set_highlighted(hovered, self.appearance.reduced_motion);
                        return Action::Redraw;
                    }
                    return Action::Ignore;
                }
                let layout = self.layout.borrow();
                let next_pin = layout
                    .pin_buttons
                    .iter()
                    .find_map(|&(idx, rect)| rect.contains(x, y).then_some(idx));
                let next_hover = if next_pin.is_some() {
                    next_pin
                } else {
                    layout
                        .cells
                        .iter()
                        .find_map(|&(idx, rect)| rect.contains(x, y).then_some(idx))
                };
                let next_suggested = layout
                    .suggested_cells
                    .iter()
                    .find_map(|&(idx, rect)| rect.contains(x, y).then_some(idx));
                self.hovered_pin = next_pin;
                self.hovered_suggested = next_suggested;
                if next_hover != self.hovered {
                    self.hovered = next_hover;
                    if next_hover.is_some() {
                        self.keyboard_nav = false;
                    }
                }
                if self.is_animating() {
                    Action::Animate
                } else {
                    Action::Redraw
                }
            }
            Event::Pointer(Pointer::Leave, _, _) => {
                self.pointer = None;
                self.hovered = None;
                self.pressed = None;
                self.hovered_suggested = None;
                self.pressed_suggested = None;
                self.hovered_pin = None;
                if self.is_animating() {
                    Action::Animate
                } else {
                    Action::Redraw
                }
            }
            Event::Pointer(Pointer::Scroll(delta), _, _) => {
                if self.closing || self.context_menu.is_some() {
                    return Action::Ignore;
                }
                let layout = self.layout.borrow();
                if self.prefs.view == LauncherView::List {
                    let max_scroll =
                        (layout.list_content_height - layout.list_viewport.3).max(0) as f32;
                    if max_scroll <= 0.0 {
                        return Action::Ignore;
                    }
                    let next = (self.list_scroll + delta as f32 * 24.0).clamp(0.0, max_scroll);
                    if (next - self.list_scroll).abs() > 0.1 {
                        self.list_scroll = next;
                        return Action::Redraw;
                    }
                    return Action::Ignore;
                }
                let page_count = layout.page_count;
                drop(layout);
                if page_count <= 1 {
                    return Action::Ignore;
                }
                self.scroll_accum += delta;
                if self.scroll_accum >= SCROLL_THRESHOLD {
                    self.scroll_accum = 0.0;
                    return self.set_page(self.page + 1, page_count);
                } else if self.scroll_accum <= -SCROLL_THRESHOLD {
                    self.scroll_accum = 0.0;
                    return self.set_page(self.page.saturating_sub(1), page_count);
                }
                Action::Ignore
            }
            Event::Pointer(Pointer::SecondaryPress, x, y) => {
                if self.closing {
                    return Action::Ignore;
                }
                self.pointer = Some((x, y));
                if self.context_menu.is_some() {
                    self.context_menu = None;
                    return Action::Redraw;
                }
                let layout = self.layout.borrow().clone();
                if let Some(&(app_idx, _)) = layout
                    .suggested_cells
                    .iter()
                    .find(|&&(_, rect)| rect.contains(x, y))
                {
                    return self.open_app_context_menu(app_idx, Rect(x, y, 2, 2));
                }
                if let Some(&(filtered_pos, _)) =
                    layout.cells.iter().find(|&&(_, rect)| rect.contains(x, y))
                {
                    let filtered = self.filtered_indices();
                    if let Some(&app_idx) = filtered.get(filtered_pos) {
                        return self.open_app_context_menu(app_idx, Rect(x, y, 2, 2));
                    }
                }
                Action::Ignore
            }
            Event::Pointer(Pointer::Press, x, y) => {
                if self.closing {
                    return Action::Ignore;
                }
                self.pointer = Some((x, y));
                if let Some(ctx) = &self.context_menu {
                    let hit_id = ctx.hits.borrow().as_ref().and_then(|(bounds, rows)| {
                        if !bounds.contains(x, y) {
                            return None;
                        }
                        rows.iter()
                            .enumerate()
                            .find_map(|(i, r)| r.contains(x, y).then_some(ctx.menu.items[i].id))
                    });
                    if let Some(id) = hit_id {
                        return self.activate_context_menu(id);
                    }
                    self.context_menu = None;
                    return Action::Redraw;
                }
                let layout = self.layout.borrow().clone();
                if !layout.panel_rect.contains(x, y) {
                    return self.begin_close();
                }
                if layout.clear_btn.is_some_and(|r| r.contains(x, y)) {
                    return self.clear_search();
                }
                if layout.sort_btn.contains(x, y) {
                    return self.toggle_sort();
                }
                if layout.grid_btn.contains(x, y) {
                    return self.set_view(LauncherView::Grid);
                }
                if layout.list_btn.contains(x, y) {
                    return self.set_view(LauncherView::List);
                }
                for &(cat, rect) in &layout.category_chips {
                    if rect.contains(x, y) {
                        return self.set_category(cat);
                    }
                }
                if layout.search_rect.contains(x, y) {
                    return Action::Redraw;
                }
                if layout.prev_btn.is_some_and(|r| r.contains(x, y)) {
                    return self.set_page(self.page.saturating_sub(1), layout.page_count);
                }
                if layout.next_btn.is_some_and(|r| r.contains(x, y)) {
                    return self.set_page(self.page + 1, layout.page_count);
                }
                for (dot_idx, dot_rect) in layout.dots.iter().enumerate() {
                    if dot_rect.contains(x, y) {
                        return self.set_page(dot_idx, layout.page_count);
                    }
                }
                if let Some(&(filtered_pos, _)) = layout
                    .pin_buttons
                    .iter()
                    .find(|&&(_, rect)| rect.contains(x, y))
                {
                    let filtered = self.filtered_indices();
                    if let Some(&app_idx) = filtered.get(filtered_pos) {
                        return self.toggle_pin_app(app_idx);
                    }
                }
                if let Some(&(app_idx, _)) = layout
                    .suggested_cells
                    .iter()
                    .find(|&&(_, rect)| rect.contains(x, y))
                {
                    self.pressed_suggested = Some(app_idx);
                    return Action::Redraw;
                }
                for &(idx, rect) in &layout.cells {
                    if rect.contains(x, y) {
                        self.pressed = Some(idx);
                        self.selected = Some(idx);
                        return Action::Redraw;
                    }
                }
                Action::Ignore
            }
            Event::Pointer(Pointer::Release, x, y) => {
                if self.closing {
                    return Action::Ignore;
                }
                self.pointer = Some((x, y));
                let layout = self.layout.borrow().clone();
                if let Some(app_idx) = self.pressed_suggested.take() {
                    if layout
                        .suggested_cells
                        .iter()
                        .any(|&(id, rect)| id == app_idx && rect.contains(x, y))
                    {
                        return self.launch_app_index(app_idx);
                    }
                    return Action::Redraw;
                }
                if let Some(idx) = self.pressed.take() {
                    if layout
                        .cells
                        .iter()
                        .any(|&(cell_idx, rect)| cell_idx == idx && rect.contains(x, y))
                        && let Some(&app_idx) = self.filtered_indices().get(idx)
                    {
                        return self.launch_app_index(app_idx);
                    }
                    return Action::Redraw;
                }
                Action::Ignore
            }
            Event::Key(key, mods) => {
                if self.closing {
                    return Action::Ignore;
                }
                if let Some(ctx) = &mut self.context_menu {
                    match key.keysym {
                        Keysym::Escape => {
                            self.context_menu = None;
                            return Action::Redraw;
                        }
                        Keysym::Down | Keysym::Tab => {
                            ctx.menu.move_down();
                            return Action::Redraw;
                        }
                        Keysym::Up | Keysym::ISO_Left_Tab => {
                            ctx.menu.move_up();
                            return Action::Redraw;
                        }
                        Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                            if let Some(id) = ctx.menu.selected_item().map(|item| item.id) {
                                return self.activate_context_menu(id);
                            }
                            return Action::Ignore;
                        }
                        _ => return Action::Ignore,
                    }
                }
                let layout = self.layout.borrow().clone();
                let filtered = self.filtered_indices();
                let total = filtered.len();
                let cols = layout.metrics.columns.max(1);
                let cap = layout.metrics.page_capacity.max(1);
                match key.keysym {
                    Keysym::Escape => {
                        if !self.query.text().is_empty() {
                            self.clear_search()
                        } else if self.active_category != LauncherCategory::All {
                            self.set_category(LauncherCategory::All)
                        } else {
                            self.begin_close()
                        }
                    }
                    Keysym::Tab | Keysym::ISO_Left_Tab => {
                        let cats = self.available_categories();
                        let pos = cats
                            .iter()
                            .position(|c| *c == self.active_category)
                            .unwrap_or(0);
                        let next = if key.keysym == Keysym::ISO_Left_Tab || mods.shift {
                            (pos + cats.len() - 1) % cats.len()
                        } else {
                            (pos + 1) % cats.len()
                        };
                        self.set_category(cats[next])
                    }
                    Keysym::Page_Down => {
                        if self.prefs.view == LauncherView::List {
                            let max_scroll =
                                (layout.list_content_height - layout.list_viewport.3).max(0) as f32;
                            self.list_scroll = (self.list_scroll
                                + layout.list_viewport.3.max(LIST_ROW_STRIDE) as f32)
                                .clamp(0.0, max_scroll);
                            Action::Redraw
                        } else {
                            self.set_page(self.page + 1, layout.page_count)
                        }
                    }
                    Keysym::Page_Up => {
                        if self.prefs.view == LauncherView::List {
                            self.list_scroll = (self.list_scroll
                                - layout.list_viewport.3.max(LIST_ROW_STRIDE) as f32)
                                .max(0.0);
                            Action::Redraw
                        } else {
                            self.set_page(self.page.saturating_sub(1), layout.page_count)
                        }
                    }
                    Keysym::Left | Keysym::Right if !self.query.text().is_empty() => {
                        match self.query.handle_key(&key, mods) {
                            TextKeyResult::CursorMoved => Action::Redraw,
                            _ => Action::Ignore,
                        }
                    }
                    Keysym::Left | Keysym::Right | Keysym::Up | Keysym::Down => {
                        let dir = match key.keysym {
                            Keysym::Left => LauncherDir::Left,
                            Keysym::Right => LauncherDir::Right,
                            Keysym::Up => LauncherDir::Up,
                            _ => LauncherDir::Down,
                        };
                        if self.prefs.view == LauncherView::List {
                            let next = match dir {
                                LauncherDir::Up => {
                                    self.selected.and_then(|s| s.checked_sub(1))
                                }
                                LauncherDir::Down => {
                                    if total == 0 {
                                        None
                                    } else {
                                        Some(
                                            self.selected
                                                .map_or(0, |s| (s + 1).min(total - 1)),
                                        )
                                    }
                                }
                                _ => None,
                            };
                            if let Some(next_idx) = next {
                                self.selected = Some(next_idx);
                                self.keyboard_nav = true;
                                self.ensure_list_selection_visible(
                                    layout.list_viewport.3,
                                    layout.list_content_height,
                                );
                                Action::Redraw
                            } else {
                                Action::Ignore
                            }
                        } else if let Some(next) =
                            move_launcher_selection(self.selected, self.page, total, cols, cap, dir)
                        {
                            self.selected = Some(next);
                            self.keyboard_nav = true;
                            let target_page = next / cap;
                            if target_page != self.page {
                                return self.set_page(target_page, layout.page_count);
                            }
                            Action::Redraw
                        } else {
                            Action::Ignore
                        }
                    }
                    Keysym::Return | Keysym::KP_Enter => {
                        let idx = if self.prefs.view == LauncherView::List {
                            self.selected.unwrap_or(0)
                        } else {
                            self.selected.unwrap_or(self.page * cap)
                        };
                        if let Some(&app_idx) = filtered.get(idx) {
                            self.launch_app_index(app_idx)
                        } else {
                            Action::Ignore
                        }
                    }
                    _ => match self.query.handle_key(&key, mods) {
                        TextKeyResult::Changed => {
                            self.reset_scroll_and_selection();
                            self.keyboard_nav = !self.query.text().is_empty();
                            Action::Redraw
                        }
                        TextKeyResult::CursorMoved => Action::Redraw,
                        _ => Action::Ignore,
                    },
                }
            }
            Event::Paste(text) => {
                if self.closing {
                    return Action::Ignore;
                }
                self.query.insert_str(&text);
                self.reset_scroll_and_selection();
                self.keyboard_nav = !self.query.text().is_empty();
                Action::Redraw
            }
            _ => Action::Ignore,
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let cat_labels: Vec<(LauncherCategory, String)> = self
            .available_categories()
            .into_iter()
            .map(|c| (c, self.messages.get(category_locale_key(c))))
            .collect();
        let chips: Vec<LauncherCategoryChip<'_>> = cat_labels
            .iter()
            .map(|(cat, lbl)| LauncherCategoryChip {
                category: *cat,
                label: lbl,
            })
            .collect();

        let filtered = self.filtered_indices();
        let items: Vec<LauncherItem<'_>> = filtered
            .iter()
            .map(|&idx| {
                let app = &self.apps[idx];
                let cat_key = category_locale_key(self.app_categories[idx]);
                LauncherItem {
                    name: &app.name,
                    badge: app.badge,
                    icon_image: app.icon.as_deref(),
                    initial: app.name.chars().next().unwrap_or('A'),
                    category_label: cat_labels
                        .iter()
                        .find(|(c, _)| category_locale_key(*c) == cat_key)
                        .map_or("", |(_, s)| s.as_str()),
                    pinned: self.is_pinned(app),
                    pinnable: app_dock_pin(app).is_some(),
                }
            })
            .collect();

        let suggested_idx = self.suggested_indices();
        let suggested: Vec<(usize, LauncherItem<'_>)> = suggested_idx
            .iter()
            .map(|&idx| {
                let app = &self.apps[idx];
                (
                    idx,
                    LauncherItem {
                        name: &app.name,
                        badge: app.badge,
                        icon_image: app.icon.as_deref(),
                        initial: app.name.chars().next().unwrap_or('A'),
                        category_label: "",
                        pinned: self.is_pinned(app),
                        pinnable: app_dock_pin(app).is_some(),
                    },
                )
            })
            .collect();

        let placeholder = self.messages.get("shell-search-apps");
        let empty_message = self.messages.get("shell-no-apps");
        let suggested_label = self.messages.get("shell-apps-suggested");
        let sort_label = self.messages.get(match self.prefs.sort {
            LauncherSort::Suggested => "shell-apps-sort-suggested",
            LauncherSort::Alphabetical => "shell-apps-sort-az",
        });

        let mut a11y = A11yTree::default();
        let layout = draw_launcher(
            canvas,
            &mut a11y,
            &LauncherSpec {
                items: &items,
                suggested: &suggested,
                suggested_label: &suggested_label,
                categories: &chips,
                active_category: self.active_category,
                view: self.prefs.view,
                sort: self.prefs.sort,
                sort_label: &sort_label,
                query: &self.query,
                placeholder: &placeholder,
                empty_message: &empty_message,
                page: self.page,
                page_offset: self.page_offset.value(),
                list_scroll: self.list_scroll,
                hovered: self.hovered,
                pressed: self.pressed,
                selected: self.selected,
                hovered_suggested: self.hovered_suggested,
                pressed_suggested: self.pressed_suggested,
                hovered_pin: self.hovered_pin,
                keyboard_nav: self.keyboard_nav,
                open_progress: self.open_anim.value(),
                pointer: self.pointer,
                top_margin: PANEL_HEIGHT,
                bottom_margin: DOCK_CLEARANCE,
            },
            self.theme,
            self.appearance,
        );
        *self.layout.borrow_mut() = layout;

        if let Some(ctx) = &self.context_menu {
            let hits = draw_panel_menu_with_glass(
                canvas,
                &mut a11y,
                astra_ui::WidgetId(900),
                &ctx.menu,
                self.theme,
                self.appearance,
                false,
            );
            *ctx.hits.borrow_mut() = hits;
        }
    }
}

pub(super) fn run_launcher(
    appearance: Appearance,
    locale: &str,
    live: bool,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let app = LauncherApp::new(appearance, locale, live, snapshot.is_some());
    if let Some(path) = snapshot {
        let surface = match render_offscreen(1280, 800, 1, |c| {
            super::draw_astra_wallpaper(c, 1280, 800);
            app.draw(c);
        }) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("astra-shell launcher snapshot failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(err) = surface.save_png(&path) {
            eprintln!("astra-shell failed saving {}: {err}", path.display());
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }
    let (_tx, rx) = channel::channel();
    match run_layer(
        LayerOptions {
            namespace: "astra-launcher",
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            size: (0, 0),
            exclusive_zone: -1,
            margin: (0, 0, 0, 0),
            keyboard: KeyboardInteractivity::Exclusive,
            transparent: true,
        },
        app,
        rx,
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("astra-shell launcher: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use astra_ui::{AppBadgeKind, KeyEvent, Modifiers, ThemeMode};

    fn fake_key(keysym: Keysym) -> Event<()> {
        Event::Key(
            KeyEvent {
                raw_code: 0,
                keysym,
                utf8: None,
                time: 0,
            },
            Modifiers::default(),
        )
    }

    #[test]
    fn launcher_paginates_filters_and_escapes_cleanly() {
        let appearance = Appearance {
            mode: ThemeMode::Dark,
            reduced_motion: true,
            ..Appearance::default()
        };
        let mut app = LauncherApp::new(appearance, "en", false, true);
        assert!(app.apps.iter().any(|a| a.exec == "astra-files"));
        assert!(app.apps.iter().any(|a| a.exec == "astra-terminal"));
        assert!(app.apps.iter().any(|a| a.exec == "astra-settings"));

        render_offscreen(1280, 800, 1, |c| app.draw(c)).unwrap();
        let initial_cells = app.layout.borrow().cells.len();
        assert!(initial_cells >= 3);

        app.query.insert_str("terminal");
        assert!(
            app.filtered_indices()
                .iter()
                .any(|&i| app.apps[i].exec == "astra-terminal")
        );
        let act1 = app.event(fake_key(Keysym::Escape));
        assert!(matches!(act1, Action::Redraw));
        assert!(app.query.text().is_empty());

        let act2 = app.event(fake_key(Keysym::Escape));
        assert!(matches!(act2, Action::Close));
    }

    #[test]
    fn launcher_switches_views_categories_sort_and_context_pin() {
        let appearance = Appearance {
            mode: ThemeMode::Light,
            reduced_motion: true,
            ..Appearance::default()
        };
        let mut app = LauncherApp::new(appearance, "ru", false, true);
        app.apps.push(AppEntry {
            name: "Alpha Draw".into(),
            exec: "alpha-draw".into(),
            args: Vec::new(),
            badge: AppBadgeKind::Graphics,
            icon: None,
            categories: "graphics;2dgraphics;".into(),
            keywords: "draw".into(),
            is_native: false,
            desktop_id: Some("alpha-draw.desktop".into()),
        });
        app.app_categories.push(LauncherCategory::Creativity);
        let alpha_idx = app.apps.len() - 1;

        render_offscreen(1280, 800, 1, |c| app.draw(c)).unwrap();
        let layout = app.layout.borrow().clone();
        assert!(layout.category_chips.len() >= 3);

        // Toggle Grid -> List view
        let list_btn = layout.list_btn;
        app.event(Event::Pointer(Pointer::Press, list_btn.0 + 4, list_btn.1 + 4));
        assert_eq!(app.prefs.view, LauncherView::List);

        // Toggle Sort Suggested -> A-Z
        let sort_btn = layout.sort_btn;
        app.event(Event::Pointer(Pointer::Press, sort_btn.0 + 4, sort_btn.1 + 4));
        assert_eq!(app.prefs.sort, LauncherSort::Alphabetical);
        let sorted = app.filtered_indices();
        assert_eq!(sorted[0], alpha_idx);

        // Switch to Creativity category via chip click
        render_offscreen(1280, 800, 1, |c| app.draw(c)).unwrap();
        let creativity_chip = app
            .layout
            .borrow()
            .category_chips
            .iter()
            .find(|(c, _)| *c == LauncherCategory::Creativity)
            .unwrap()
            .1;
        app.event(Event::Pointer(
            Pointer::Press,
            creativity_chip.0 + 6,
            creativity_chip.1 + 6,
        ));
        assert_eq!(app.active_category, LauncherCategory::Creativity);
        assert_eq!(app.filtered_indices(), vec![alpha_idx]);

        // Right-click opens context menu with Pin to Dock; Escape closes only the menu
        render_offscreen(1280, 800, 1, |c| app.draw(c)).unwrap();
        let row_rect = app.layout.borrow().cells[0].1;
        app.event(Event::Pointer(
            Pointer::SecondaryPress,
            row_rect.0 + 20,
            row_rect.1 + 12,
        ));
        assert!(app.context_menu.is_some());
        render_offscreen(1280, 800, 1, |c| app.draw(c)).unwrap();
        let pin_row = app
            .context_menu
            .as_ref()
            .unwrap()
            .hits
            .borrow()
            .as_ref()
            .unwrap()
            .1[1];
        app.event(Event::Pointer(Pointer::Press, pin_row.0 + 8, pin_row.1 + 8));
        assert!(app.context_menu.is_none());
        assert!(app.is_pinned(&app.apps[alpha_idx]));

        // Opening menu again and pressing Escape only dismisses menu
        app.event(Event::Pointer(
            Pointer::SecondaryPress,
            row_rect.0 + 20,
            row_rect.1 + 12,
        ));
        assert!(app.context_menu.is_some());
        let esc = app.event(fake_key(Keysym::Escape));
        assert!(matches!(esc, Action::Redraw));
        assert!(app.context_menu.is_none());
    }

    #[test]
    fn interactive_launcher_is_enabled_outside_live_iso_sessions() {
        let appearance = Appearance::default();
        let normal_session = LauncherApp::new(appearance, "en", false, false);
        assert!(normal_session.interactive);

        let snapshot_session = LauncherApp::new(appearance, "en", true, true);
        assert!(!snapshot_session.interactive);
    }
}
