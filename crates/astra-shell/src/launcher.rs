use std::{cell::RefCell, path::PathBuf, process::ExitCode};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Anchor, AnimatedValue, App, Appearance, Canvas, Event, KeyboardInteractivity,
    Keysym, LauncherDir, LauncherItem, LauncherLayout, LauncherSpec, Layer, LayerOptions,
    PANEL_HEIGHT, Pointer, SpringValue, TextInputState, TextKeyResult, Theme, channel,
    draw_launcher, move_launcher_selection, render_offscreen, run_layer,
};

use crate::sys::{AppEntry, discover_apps};

const OPEN_DURATION_MS: f32 = 160.0;
const CLOSE_DURATION_MS: f32 = 120.0;
const DOCK_CLEARANCE: i32 = 96;
const SCROLL_THRESHOLD: f64 = 12.0;

pub(super) struct LauncherApp {
    size: (i32, i32),
    appearance: Appearance,
    theme: Theme,
    messages: Messages,
    apps: Vec<AppEntry>,
    query: TextInputState,
    page: usize,
    page_offset: SpringValue,
    open_anim: AnimatedValue,
    closing: bool,
    started_anim: bool,
    selected: Option<usize>,
    keyboard_nav: bool,
    hovered: Option<usize>,
    pressed: Option<usize>,
    pointer: Option<(i32, i32)>,
    scroll_accum: f64,
    layout: RefCell<LauncherLayout>,
}

impl LauncherApp {
    pub(super) fn new(appearance: Appearance, locale: &str, live: bool, instant: bool) -> Self {
        let messages = Messages::new(locale);
        let apps = discover_apps(&messages, locale, live);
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
            query: TextInputState::new("", false),
            page: 0,
            page_offset: SpringValue::snappy(0.0),
            open_anim,
            closing: false,
            started_anim: instant || appearance.reduced_motion,
            selected: Some(0),
            keyboard_nav: false,
            hovered: None,
            pressed: None,
            pointer: None,
            scroll_accum: 0.0,
            layout: RefCell::new(LauncherLayout::default()),
        }
    }

    fn filtered(&self) -> Vec<&AppEntry> {
        let q = self.query.text().trim().to_lowercase();
        if q.is_empty() {
            return self.apps.iter().collect();
        }
        let mut matches: Vec<&AppEntry> = self
            .apps
            .iter()
            .filter(|a| {
                a.name.to_lowercase().contains(&q)
                    || a.exec.to_lowercase().contains(&q)
                    || a.keywords.contains(&q)
                    || a.categories.contains(&q)
            })
            .collect();
        // Prioritize prefix matches and AstraOS native apps when searching
        matches.sort_by_key(|a| {
            let starts = a.name.to_lowercase().starts_with(&q);
            (!starts, !a.is_native)
        });
        matches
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

    fn begin_close(&mut self) -> Action {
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

    fn launch_index(&mut self, idx: usize) -> Action {
        let list = self.filtered();
        if let Some(app) = list.get(idx) {
            app.launch();
            return self.begin_close();
        }
        Action::Ignore
    }

    fn clear_search(&mut self) -> Action {
        if self.query.text().is_empty() {
            return Action::Ignore;
        }
        self.query = TextInputState::new("", false);
        self.page = 0;
        self.page_offset.snap(0.0);
        self.selected = Some(0);
        self.keyboard_nav = false;
        Action::Redraw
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
                let layout = self.layout.borrow();
                let next_hover = layout
                    .cells
                    .iter()
                    .find_map(|&(idx, rect)| rect.contains(x, y).then_some(idx));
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
                if self.is_animating() {
                    Action::Animate
                } else {
                    Action::Redraw
                }
            }
            Event::Pointer(Pointer::Scroll(delta), _, _) => {
                if self.closing {
                    return Action::Ignore;
                }
                let page_count = self.layout.borrow().page_count;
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
            Event::Pointer(Pointer::Press, x, y) => {
                if self.closing {
                    return Action::Ignore;
                }
                self.pointer = Some((x, y));
                let layout = self.layout.borrow().clone();
                if layout.clear_btn.is_some_and(|r| r.contains(x, y)) {
                    return self.clear_search();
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
                for &(idx, rect) in &layout.cells {
                    if rect.contains(x, y) {
                        self.pressed = Some(idx);
                        self.selected = Some(idx);
                        return Action::Redraw;
                    }
                }
                // Click on empty backdrop dismisses the application launcher
                self.begin_close()
            }
            Event::Pointer(Pointer::Release, x, y) => {
                if self.closing {
                    return Action::Ignore;
                }
                self.pointer = Some((x, y));
                let pressed = self.pressed.take();
                if let Some(idx) = pressed {
                    let layout = self.layout.borrow().clone();
                    if layout
                        .cells
                        .iter()
                        .any(|&(cell_idx, rect)| cell_idx == idx && rect.contains(x, y))
                    {
                        return self.launch_index(idx);
                    }
                    return Action::Redraw;
                }
                Action::Ignore
            }
            Event::Key(key, mods) => {
                if self.closing {
                    return Action::Ignore;
                }
                let layout = self.layout.borrow().clone();
                let total = self.filtered().len();
                let cols = layout.metrics.columns.max(1);
                let cap = layout.metrics.page_capacity.max(1);
                match key.keysym {
                    Keysym::Escape => {
                        if !self.query.text().is_empty() {
                            self.clear_search()
                        } else {
                            self.begin_close()
                        }
                    }
                    Keysym::Page_Down => self.set_page(self.page + 1, layout.page_count),
                    Keysym::Page_Up => {
                        self.set_page(self.page.saturating_sub(1), layout.page_count)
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
                        if let Some(next) = move_launcher_selection(
                            self.selected,
                            self.page,
                            total,
                            cols,
                            cap,
                            dir,
                        ) {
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
                        let idx = self.selected.unwrap_or(self.page * cap);
                        self.launch_index(idx)
                    }
                    _ => match self.query.handle_key(&key, mods) {
                        TextKeyResult::Changed => {
                            self.page = 0;
                            self.page_offset.snap(0.0);
                            self.selected = Some(0);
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
                self.page = 0;
                self.page_offset.snap(0.0);
                self.selected = Some(0);
                self.keyboard_nav = !self.query.text().is_empty();
                Action::Redraw
            }
            _ => Action::Ignore,
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let list = self.filtered();
        let items: Vec<LauncherItem<'_>> = list
            .iter()
            .map(|app| LauncherItem {
                name: &app.name,
                badge: app.badge,
                icon_image: app.icon.as_deref(),
                initial: app.name.chars().next().unwrap_or('A'),
            })
            .collect();

        let placeholder = self.messages.get("shell-search-apps");
        let empty_message = self.messages.get("shell-no-apps");
        let mut a11y = A11yTree::default();
        let layout = draw_launcher(
            canvas,
            &mut a11y,
            &LauncherSpec {
                items: &items,
                query: &self.query,
                placeholder: &placeholder,
                empty_message: &empty_message,
                page: self.page,
                page_offset: self.page_offset.value(),
                hovered: self.hovered,
                pressed: self.pressed,
                selected: self.selected,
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
    use astra_ui::{KeyEvent, Modifiers, ThemeMode};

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
        let mut app = LauncherApp::new(appearance, "en", true, true);
        // Core AstraOS apps are always present even when system .desktop files exist
        assert!(app.apps.iter().any(|a| a.exec == "astra-files"));
        assert!(app.apps.iter().any(|a| a.exec == "astra-terminal"));
        assert!(app.apps.iter().any(|a| a.exec == "astra-settings"));

        render_offscreen(1280, 800, 1, |c| app.draw(c)).unwrap();
        let initial_cells = app.layout.borrow().cells.len();
        assert!(initial_cells >= 4);

        // Live search narrows results and first Escape clears query instead of closing
        app.query.insert_str("terminal");
        assert!(app.filtered().iter().any(|a| a.exec == "astra-terminal"));
        let act1 = app.event(fake_key(Keysym::Escape));
        assert!(matches!(act1, Action::Redraw));
        assert!(app.query.text().is_empty());

        // Second Escape closes the application launcher
        let act2 = app.event(fake_key(Keysym::Escape));
        assert!(matches!(act2, Action::Close));
    }
}
