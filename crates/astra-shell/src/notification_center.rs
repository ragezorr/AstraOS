use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Anchor, App, AppBadgeKind, AppIconImage, Appearance, ButtonSpec,
    ButtonVariant, Canvas, ControlSize, Event, Face, KeyboardInteractivity, Keysym, Layer,
    LayerOptions, Metrics, NOTIFICATION_ACTION_HEIGHT as ACTION_ROW, NOTIFICATION_CARD_RADIUS,
    NOTIFICATION_WIDGET_RADIUS, NotificationCardSpec, NotificationHeaderSpec,
    NotificationWidgetsSpec, PANEL_HEIGHT, PANEL_POPOVER_MARGIN, PANEL_POPOVER_TOP, Pointer, Rect,
    SpringValue, Theme, UiIcon, WidgetId, channel, draw_button, draw_notification_card,
    draw_notification_group_header, draw_notification_header, draw_notification_stack_depth,
    draw_notification_surface_glass, draw_notification_widgets, notification_action_bounds,
    notification_clear_bounds, notification_dismiss_bounds, notification_widget_rects,
    render_offscreen, run_layer,
};
use zbus::blocking::Proxy;

use crate::{
    centers::{Controls, OverlayGlass, popup_layer_options},
    notifications::{Notice, Snapshot, now_seconds, proxy},
    sys::{LocalCalendar, load_app_icon_by_id, probe_local_calendar},
};

const CENTER: &str = "astra-notification-center";
const BANNER: &str = "astra-notification-banner";
const STACK_WIDTH: i32 = 356;
const CARD_HEIGHT: i32 = 76;
const CARD_GAP: i32 = 10;
const HEADER_HEIGHT: i32 = 28;
const GROUP_HEADER_HEIGHT: i32 = 28;
const WIDGET_HEIGHT: i32 = 168;
const STACK_EDGE_SINGLE: i32 = 7;
const STACK_EDGE_DOUBLE: i32 = 13;
const RECENT_SECONDS: u64 = 60;
const BANNER_PAD_LEFT: i32 = 16;
const BANNER_PAD_TOP: i32 = 12;
const BANNER_PAD_RIGHT: i32 = 12;
const BANNER_SIZE: (i32, i32) = (
    STACK_WIDTH + BANNER_PAD_LEFT + BANNER_PAD_RIGHT,
    (CARD_HEIGHT + CARD_GAP) * 3 + ACTION_ROW + BANNER_PAD_TOP + 16,
);

fn has_actions(notice: &Notice) -> bool {
    notice.5.iter().any(|(key, _)| key != "default")
}

fn stack_extra_height(group: Option<(usize, bool)>) -> i32 {
    match group {
        Some((count, false)) if count >= 3 => STACK_EDGE_DOUBLE,
        Some((count, false)) if count >= 2 => STACK_EDGE_SINGLE,
        _ => 0,
    }
}

enum Update {
    Connected(Proxy<'static>),
    Notices(Option<Snapshot>),
    Icons(
        HashMap<u32, String>,
        Vec<(String, Option<Arc<AppIconImage>>)>,
    ),
    Calendar(LocalCalendar),
}

fn load_icon_candidates(candidates: &str) -> Option<Arc<AppIconImage>> {
    for candidate in candidates
        .split('\t')
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if let Some(img) = load_app_icon_by_id(candidate) {
            return Some(img);
        }
    }
    None
}

fn preload_notice_icons(
    snapshot: Option<&Snapshot>,
    icon_hints: &HashMap<u32, String>,
    loaded: &mut HashMap<String, Option<Arc<AppIconImage>>>,
) -> Vec<(String, Option<Arc<AppIconImage>>)> {
    let Some(snapshot) = snapshot else {
        return Vec::new();
    };
    let mut newly = Vec::new();
    for notice in snapshot.1.iter().chain(snapshot.2.iter()) {
        if let Some(candidates) = icon_hints.get(&notice.0)
            && !candidates.is_empty()
            && !loaded.contains_key(candidates)
        {
            let img = load_icon_candidates(candidates);
            loaded.insert(candidates.clone(), img.clone());
            newly.push((candidates.clone(), img));
        }
        let name = notice.1.as_str();
        if name.is_empty() || builtin_icon_for_name(name).is_some() || loaded.contains_key(name) {
            continue;
        }
        let img = load_app_icon_by_id(name);
        loaded.insert(name.to_owned(), img.clone());
        newly.push((name.to_owned(), img));
    }
    newly
}

struct HistoryRow<'a> {
    notice: &'a Notice,
    group: Option<(usize, bool)>,
    recent: bool,
}

fn history_rows<'a>(
    entries: &'a [Notice],
    opened_group: Option<&str>,
    recent_since: u64,
) -> Vec<HistoryRow<'a>> {
    let mut groups: Vec<Vec<&Notice>> = Vec::new();
    // Snapshot order is newest first. Keep the order of each app's newest item.
    for notice in entries {
        if !notice.1.is_empty()
            && let Some(group) = groups.iter_mut().find(|group| group[0].1 == notice.1)
        {
            group.push(notice);
        } else {
            groups.push(vec![notice]);
        }
    }
    let mut rows = Vec::with_capacity(entries.len());
    for group in groups {
        let recent = group[0].4 >= recent_since;
        let count = group.len();
        let open = count > 1 && opened_group == Some(group[0].1.as_str());
        for (index, notice) in group.into_iter().enumerate() {
            rows.push(HistoryRow {
                notice,
                group: (index == 0 && count > 1).then_some((count, open)),
                recent,
            });
            if !open {
                break;
            }
        }
    }
    rows
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    OpenCenter,
    Clear,
    Dismiss(u32),
    DismissGroup(u32),
    ToggleGroup(u32),
    Invoke(u32, usize),
}

impl Button {
    fn id(self) -> WidgetId {
        WidgetId(match self {
            Self::OpenCenter => 1,
            Self::Clear => 2,
            Self::Dismiss(id) => u64::from(id) + 10,
            Self::DismissGroup(id) => (1 << 38) | u64::from(id),
            Self::ToggleGroup(id) => (1 << 39) | u64::from(id),
            Self::Invoke(id, index) => (1 << 40) | (u64::from(id) << 8) | index as u64,
        })
    }
}

fn notification_age(messages: &Messages, seconds: u64) -> String {
    let (key, value) = match seconds {
        0..60 => return messages.get("shell-notification-now"),
        60..3600 => ("shell-notification-minutes", seconds / 60),
        3600..86400 => ("shell-notification-hours", seconds / 3600),
        _ => ("shell-notification-days", seconds / 86400),
    };
    messages.get_with_args(key, &[("count", &value.to_string())])
}

fn builtin_icon_for_name(app: &str) -> Option<UiIcon> {
    let lower = app.to_lowercase();
    if lower.contains("file") || lower.contains("файл") {
        Some(UiIcon::Folder)
    } else if lower == "wi-fi" || lower.contains("network") || lower.contains("сеть") {
        Some(UiIcon::Wifi)
    } else if matches!(lower.as_str(), "battery" | "аккумулятор" | "акумулятор")
    {
        Some(UiIcon::Battery(15, false))
    } else if lower.contains("term") || lower.contains("терм") {
        Some(UiIcon::Terminal)
    } else if lower.contains("setting") || lower.contains("настр") || lower.contains("налашт")
    {
        Some(UiIcon::Settings)
    } else if lower.contains("screenshot") || lower.contains("скриншот") || lower.contains("знімок")
    {
        Some(UiIcon::Screenshot)
    } else if lower.contains("bluetooth") {
        Some(UiIcon::Bluetooth)
    } else if lower == "sound" || lower == "volume" || lower == "звук" {
        Some(UiIcon::Volume)
    } else {
        None
    }
}

struct NotificationCenter {
    size: (i32, i32),
    appearance: Appearance,
    locale: String,
    messages: Messages,
    proxy: Option<Proxy<'static>>,
    state: Option<Snapshot>,
    scroll_y: Cell<i32>,
    max_scroll: Cell<i32>,
    bounds: Cell<Rect>,
    input_bounds: Cell<Rect>,
    controls: Controls<Button>,
    glass: OverlayGlass,
    supports_blur: bool,
    expanded: Cell<Option<u32>>,
    opened_group: Option<String>,
    recent_since: u64,
    calendar: LocalCalendar,
    icon_hints: HashMap<u32, String>,
    app_icons: RefCell<HashMap<String, Option<Arc<AppIconImage>>>>,
    banner_slide: SpringValue,
    banner_paused: bool,
    live: bool,
    banner: bool,
}

impl NotificationCenter {
    fn new(appearance: Appearance, locale: &str, banner: bool, snapshot: bool) -> Self {
        let live = !snapshot;
        let glass = OverlayGlass::new(if banner { BANNER } else { CENTER }, live);
        let supports_blur = glass.supports_blur();
        let mut banner_slide =
            SpringValue::snappy(if banner && live && !appearance.reduced_motion {
                0.75
            } else {
                0.0
            });
        banner_slide.set_target(0.0, !live || appearance.reduced_motion);
        Self {
            size: if banner {
                BANNER_SIZE
            } else if live {
                (416, 800)
            } else {
                (1280, 800)
            },
            appearance,
            locale: locale.to_owned(),
            messages: Messages::new(locale),
            proxy: None,
            state: snapshot.then_some((false, vec![], vec![])),
            scroll_y: Cell::new(0),
            max_scroll: Cell::new(0),
            bounds: Cell::default(),
            input_bounds: Cell::default(),
            controls: Controls::default(),
            glass,
            supports_blur,
            expanded: Cell::new(None),
            opened_group: None,
            recent_since: now_seconds().saturating_sub(RECENT_SECONDS),
            calendar: LocalCalendar::default(),
            icon_hints: HashMap::new(),
            app_icons: RefCell::new(HashMap::new()),
            banner_slide,
            banner_paused: false,
            live,
            banner,
        }
    }

    fn entries(&self) -> &[Notice] {
        self.state.as_ref().map_or(&[], |snapshot| &snapshot.1)
    }

    fn banners(&self) -> &[Notice] {
        self.state.as_ref().map_or(&[], |snapshot| &snapshot.2)
    }

    fn rows(&self) -> Vec<HistoryRow<'_>> {
        history_rows(
            self.entries(),
            self.opened_group.as_deref(),
            self.recent_since,
        )
    }

    fn resolve_icon(
        &self,
        id: u32,
        app_name: &str,
    ) -> (
        Option<UiIcon>,
        Option<AppBadgeKind>,
        Option<Arc<AppIconImage>>,
    ) {
        if let Some(candidates) = self.icon_hints.get(&id)
            && !candidates.is_empty()
        {
            let img = self
                .app_icons
                .borrow_mut()
                .entry(candidates.clone())
                .or_insert_with(|| load_icon_candidates(candidates))
                .clone();
            if img.is_some() {
                return (None, None, img);
            }
        }
        if let Some(icon) = builtin_icon_for_name(app_name) {
            return (Some(icon), None, None);
        }
        let img = self
            .app_icons
            .borrow_mut()
            .entry(app_name.to_owned())
            .or_insert_with(|| load_app_icon_by_id(app_name))
            .clone();
        if img.is_some() {
            (None, None, img)
        } else {
            let badge = AppBadgeKind::from_desktop(app_name, app_name, "", app_name);
            (Some(UiIcon::Info), Some(badge), None)
        }
    }

    fn set_banner_paused(&mut self, paused: bool) {
        if !self.banner || self.banner_paused == paused {
            return;
        }
        self.banner_paused = paused;
        if let Some(proxy) = self.proxy.clone() {
            std::thread::spawn(move || {
                let _ = proxy.call::<_, _, ()>("SetBannerPaused", &(paused,));
            });
        }
    }

    fn activate(&mut self, button: Button) -> Action {
        match button {
            Button::OpenCenter => {
                if crate::sys::send_ctl("notification-center") {
                    return Action::Close;
                }
            }
            Button::ToggleGroup(id) => {
                if let Some(app) = self
                    .entries()
                    .iter()
                    .find(|notice| notice.0 == id)
                    .map(|n| n.1.clone())
                {
                    self.opened_group =
                        (self.opened_group.as_deref() != Some(app.as_str())).then_some(app);
                    self.scroll_y.set(0);
                }
            }
            Button::DismissGroup(id) => {
                if let Some(app) = self
                    .entries()
                    .iter()
                    .find(|notice| notice.0 == id)
                    .map(|n| n.1.clone())
                    && let Some(proxy) = &self.proxy
                {
                    let result: zbus::Result<()> = proxy.call("DismissGroup", &(app.as_str(),));
                    if let Err(err) = result {
                        eprintln!("astra-shell notification group dismiss: {err}");
                        self.state = None;
                    } else if self.opened_group.as_deref() == Some(app.as_str()) {
                        self.opened_group = None;
                    }
                }
            }
            Button::Invoke(id, index) => {
                if let Some(proxy) = &self.proxy
                    && let Some((key, _)) = self
                        .entries()
                        .iter()
                        .find(|n| n.0 == id)
                        .and_then(|n| n.5.get(index))
                    && proxy.call::<_, _, ()>("Invoke", &(id, key)).is_ok()
                {
                    return Action::Close;
                }
            }
            Button::Clear | Button::Dismiss(_) => {
                if let Some(proxy) = &self.proxy {
                    let result: zbus::Result<()> = match button {
                        Button::Clear => proxy.call("Clear", &()),
                        Button::Dismiss(id) => proxy.call("Dismiss", &(id,)),
                        _ => unreachable!(),
                    };
                    if let Err(err) = result {
                        eprintln!("astra-shell notification action: {err}");
                        self.state = None;
                    }
                }
            }
        }
        Action::Redraw
    }

    fn material(&self) -> Appearance {
        Appearance {
            reduced_transparency: self.appearance.reduced_transparency
                || (self.live && !self.supports_blur),
            ..self.appearance
        }
    }

    fn compositor_glass(&self) -> bool {
        self.supports_blur && !self.appearance.reduced_transparency
    }

    fn card_rect(&self, notice: &Notice, mut rect: Rect, focused: Option<Button>) -> Rect {
        if has_actions(notice) {
            let mut hit = Rect(rect.0 - 8, rect.1 - 8, rect.2 + 8, rect.3 + 8);
            if self.expanded.get() == Some(notice.0) {
                hit.3 += ACTION_ROW;
            }
            let reveal = if self.controls.keyboard {
                matches!(focused, Some(Button::Dismiss(id) | Button::Invoke(id, _)) if id == notice.0)
            } else {
                self.controls
                    .pointer
                    .is_some_and(|(x, y)| hit.contains(x, y))
            };
            if reveal {
                rect.3 += ACTION_ROW;
            }
        }
        rect
    }

    fn draw_card(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        rect: Rect,
        (id, app, summary, body, received, actions): &Notice,
        group: Option<(usize, bool)>,
    ) {
        let theme = Theme::for_mode(self.appearance.mode);
        let action = Button::Dismiss(*id);
        let dismiss_rect = notification_dismiss_bounds(rect);
        let state = self.controls.state(action, action.id(), dismiss_rect, true);
        let fallback = self.messages.get("shell-notification-unknown-app");
        let app_name = if app.is_empty() {
            fallback.as_str()
        } else {
            app.as_str()
        };
        let timestamp = if let Some((count, false)) = group {
            self.messages.get_with_args(
                "shell-notification-group-count",
                &[("count", &count.to_string())],
            )
        } else {
            notification_age(&self.messages, now_seconds().saturating_sub(*received))
        };
        let hover_zone = Rect(rect.0 - 8, rect.1 - 8, rect.2 + 8, rect.3 + 8);
        let hover = self
            .controls
            .pointer
            .is_some_and(|(x, y)| hover_zone.contains(x, y));
        if let Some((count, false)) = group {
            draw_notification_stack_depth(canvas, rect, count, theme, self.material());
        }
        // Browsers separate the site and message with a blank line. Both need
        // to fit in the two-line preview, without changing the stored text.
        let preview = body
            .lines()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        let (icon, badge, icon_img) = self.resolve_icon(*id, app_name);
        draw_notification_card(
            canvas,
            a11y,
            rect,
            &NotificationCardSpec {
                id: action.id(),
                app: app_name,
                summary,
                body: &preview,
                timestamp: Some(timestamp.as_str()),
                icon,
                badge,
                icon_image: icon_img.as_deref(),
                floating: true,
                expanded: rect.3 > CARD_HEIGHT,
                compositor_glass: self.compositor_glass(),
                dismiss_label: &self.messages.get("shell-notification-dismiss"),
                dismiss_visible: hover || state.focused,
                colorful_icon: true,
                trailing_width: 0,
                dismiss_state: state,
            },
            theme,
            self.material(),
        );
        // Register after × so dismiss wins hit testing even for clickable cards.
        let default = actions.iter().position(|(key, _)| key == "default");
        let body_btn = if matches!(group, Some((_, false))) {
            Some(Button::ToggleGroup(*id))
        } else {
            default
                .map(|index| Button::Invoke(*id, index))
                .or_else(|| self.banner.then_some(Button::OpenCenter))
        };
        if let Some(button) = body_btn {
            let target = Rect(rect.0, rect.1, rect.2, CARD_HEIGHT);
            let b_state = self.controls.state(button, button.id(), target, true);
            if b_state.focused {
                canvas.stroke_rounded(rect, NOTIFICATION_CARD_RADIUS, 2, theme.accent);
            }
        }
        let count = (actions.len() - usize::from(default.is_some())) as i32;
        if count > 0 && rect.3 > CARD_HEIGHT {
            let mut slot = 0;
            for (index, (key, label)) in actions.iter().enumerate() {
                if key == "default" {
                    continue;
                }
                let bounds = notification_action_bounds(rect, count, slot);
                self.draw_action(
                    canvas,
                    a11y,
                    Button::Invoke(*id, index),
                    bounds,
                    label,
                    true,
                );
                slot += 1;
            }
        }
    }

    fn draw_action(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        button: Button,
        rect: Rect,
        label: &str,
        enabled: bool,
    ) {
        let state = self.controls.state(button, button.id(), rect, enabled);
        draw_button(
            canvas,
            a11y,
            rect,
            &ButtonSpec {
                id: button.id(),
                label,
                variant: ButtonVariant::Secondary,
                size: ControlSize::Compact,
                icon: None,
                state,
                spinner_tick: 0,
            },
            Theme::for_mode(self.appearance.mode),
            self.material(),
        );
    }

    fn draw_content(&self, canvas: &mut Canvas<'_>) -> Vec<(Rect, i32)> {
        let focused = self.controls.focused();
        self.controls.begin_frame();
        let theme = Theme::for_mode(self.appearance.mode);
        let material = self.material();
        let mut a11y = A11yTree::default();

        if self.banner {
            let banners = self.banners();
            if banners.is_empty() {
                self.bounds.set(Rect::default());
                self.input_bounds.set(Rect::default());
                return Vec::new();
            }
            let slide_x = (self.banner_slide.value().clamp(0.0, 1.0) * (STACK_WIDTH + 32) as f32)
                .round() as i32;
            let card_x = BANNER_PAD_LEFT + slide_x;
            let card_w = (self.size.0 - BANNER_PAD_LEFT - BANNER_PAD_RIGHT).max(160);
            let mut y = BANNER_PAD_TOP;
            let mut masks = Vec::with_capacity(banners.len());
            let mut expanded = None;
            let mut first_bounds: Option<Rect> = None;
            let mut union_input: Option<Rect> = None;

            for notice in banners.iter().take(3) {
                let base = Rect(card_x, y, card_w, CARD_HEIGHT);
                let rect = self.card_rect(notice, base, focused);
                if rect.3 > CARD_HEIGHT {
                    expanded = Some(notice.0);
                }
                let clipped = rect.intersection(Rect(0, 0, self.size.0, self.size.1));
                if clipped.2 >= 20 && clipped.3 >= 20 {
                    masks.push((clipped, NOTIFICATION_CARD_RADIUS));
                }
                self.draw_card(canvas, &mut a11y, rect, notice, None);
                if first_bounds.is_none() {
                    first_bounds = Some(rect);
                }
                let hit = Rect(
                    (rect.0 - 8).max(0),
                    (rect.1 - 8).max(0),
                    (rect.2 + 8).min(self.size.0),
                    (rect.3 + 8).min(self.size.1),
                );
                union_input = Some(match union_input {
                    Some(prev) => {
                        let x0 = prev.0.min(hit.0);
                        let y0 = prev.1.min(hit.1);
                        let x1 = (prev.0 + prev.2).max(hit.0 + hit.2);
                        let y1 = (prev.1 + prev.3).max(hit.1 + hit.3);
                        Rect(x0, y0, x1 - x0, y1 - y0)
                    }
                    None => hit,
                });
                y += rect.3 + CARD_GAP;
            }
            self.expanded.set(expanded);
            self.bounds.set(first_bounds.unwrap_or_default());
            self.input_bounds.set(union_input.unwrap_or_default());
            return masks;
        }

        let (w, h) = self.size;
        let width = STACK_WIDTH.min((w - 2 * PANEL_POPOVER_MARGIN).max(0));
        let x = w - width - PANEL_POPOVER_MARGIN;
        let top = PANEL_POPOVER_TOP;
        let viewport = Rect(0, PANEL_HEIGHT, w, (h - PANEL_HEIGHT).max(0));
        let rows = self.rows();
        let recent = rows.iter().take_while(|row| row.recent).count();

        // Pre-compute total content height so smooth scroll clamps cleanly.
        let mut total_h = 0i32;
        let measure_group = |slice: &[HistoryRow<'_>], total: &mut i32| {
            for row in slice {
                if matches!(row.group, Some((_, true))) {
                    *total += GROUP_HEADER_HEIGHT + 4;
                }
                let expanded_h = if has_actions(row.notice)
                    && (self.expanded.get() == Some(row.notice.0)
                        || matches!(focused, Some(Button::Dismiss(id) | Button::Invoke(id, _)) if id == row.notice.0))
                {
                    ACTION_ROW
                } else {
                    0
                };
                *total += CARD_HEIGHT + expanded_h + CARD_GAP + stack_extra_height(row.group);
            }
        };
        measure_group(&rows[..recent], &mut total_h);
        let show_header =
            !rows.is_empty() || self.state.as_ref().is_some_and(|s| s.0) || self.state.is_none();
        if show_header {
            total_h += HEADER_HEIGHT + 6;
        }
        if rows.is_empty() && self.state.is_none() {
            total_h += 56 + CARD_GAP;
        } else {
            measure_group(&rows[recent..], &mut total_h);
        }
        total_h += 6 + WIDGET_HEIGHT + 12;

        let visible_h = (h - top - 8).max(1);
        let max_scroll = (total_h - visible_h).max(0);
        self.max_scroll.set(max_scroll);
        let scroll = self.scroll_y.get().clamp(0, max_scroll);
        self.scroll_y.set(scroll);

        let mut y = top - scroll;
        let mut masks = Vec::with_capacity(rows.len() + 4);
        let mut expanded = None;
        let surface_rect = Rect(0, 0, w, h);

        let draw_rows = |slice: &[HistoryRow<'_>],
                         canvas: &mut Canvas<'_>,
                         a11y: &mut A11yTree,
                         masks: &mut Vec<(Rect, i32)>,
                         expanded: &mut Option<u32>,
                         y: &mut i32| {
            for row in slice {
                if matches!(row.group, Some((_, true))) {
                    let hdr = Rect(x, *y, width, GROUP_HEADER_HEIGHT);
                    if hdr.1 + hdr.3 > PANEL_HEIGHT && hdr.1 < h {
                        let collapse_lbl = self.messages.get("shell-notification-collapse");
                        let dismiss_lbl = self.messages.get("shell-notification-dismiss");
                        let pill_w = (canvas.measure_text(
                            &collapse_lbl,
                            Face::Interface,
                            Metrics::FONT_CAPTION,
                        ) + 22)
                            .clamp(78, 126);
                        let dismiss_btn = Button::DismissGroup(row.notice.0);
                        let collapse_btn = Button::ToggleGroup(row.notice.0);
                        let collapse_r = Rect(
                            hdr.0 + hdr.2 - 30 - pill_w,
                            hdr.1 + (hdr.3 - 24) / 2,
                            pill_w,
                            24,
                        );
                        let close_r = Rect(hdr.0 + hdr.2 - 24, hdr.1 + (hdr.3 - 24) / 2, 24, 24);
                        let c_state =
                            self.controls
                                .state(collapse_btn, collapse_btn.id(), collapse_r, true);
                        let d_state =
                            self.controls
                                .state(dismiss_btn, dismiss_btn.id(), close_r, true);
                        draw_notification_group_header(
                            canvas,
                            a11y,
                            hdr,
                            &row.notice.1,
                            (collapse_btn.id(), collapse_lbl.as_str(), c_state),
                            Some((dismiss_btn.id(), dismiss_lbl.as_str(), d_state)),
                            theme,
                            material,
                        );
                    }
                    *y += GROUP_HEADER_HEIGHT + 4;
                }
                let rect = self.card_rect(row.notice, Rect(x, *y, width, CARD_HEIGHT), focused);
                if rect.3 > CARD_HEIGHT {
                    *expanded = Some(row.notice.0);
                }
                if rect.1 >= PANEL_HEIGHT
                    && rect.1 + rect.3 <= h
                    && surface_rect.intersection(rect) == rect
                {
                    masks.push((rect, NOTIFICATION_CARD_RADIUS));
                }
                if rect.1 + rect.3 + STACK_EDGE_DOUBLE > PANEL_HEIGHT && rect.1 - 8 < h {
                    self.draw_card(canvas, a11y, rect, row.notice, row.group);
                }
                *y += rect.3 + CARD_GAP + stack_extra_height(row.group);
            }
        };

        canvas.with_clip(viewport, |canvas| {
            draw_rows(
                &rows[..recent],
                canvas,
                &mut a11y,
                &mut masks,
                &mut expanded,
                &mut y,
            );

            if show_header {
                let title = if self.state.as_ref().is_some_and(|s| s.0) {
                    self.messages.get("shell-do-not-disturb")
                } else if !rows[recent..].is_empty() {
                    self.messages.get("shell-notification-history")
                } else {
                    String::new()
                };
                let header = Rect(x, y, width, HEADER_HEIGHT);
                if header.1 + header.3 > PANEL_HEIGHT && header.1 < h {
                    let clear_label = self.messages.get("shell-notification-clear");
                    let clear = (!rows.is_empty()).then(|| {
                        let id = Button::Clear.id();
                        let state = self.controls.state(
                            Button::Clear,
                            id,
                            notification_clear_bounds(header),
                            true,
                        );
                        (id, clear_label.as_str(), state)
                    });
                    let _ = draw_notification_header(
                        canvas,
                        &mut a11y,
                        header,
                        &NotificationHeaderSpec {
                            title: &title,
                            clear,
                        },
                        theme,
                        material,
                    );
                }
                y += HEADER_HEIGHT + 6;
            }

            if rows.is_empty() && self.state.is_none() {
                let empty = Rect(x, y, width, 56);
                if empty.1 >= PANEL_HEIGHT && empty.1 + empty.3 <= h {
                    masks.push((empty, NOTIFICATION_CARD_RADIUS));
                }
                draw_notification_surface_glass(
                    canvas,
                    empty,
                    NOTIFICATION_CARD_RADIUS,
                    theme,
                    material,
                    self.compositor_glass(),
                );
                let text = self.messages.get("shell-notification-unavailable");
                canvas.text_centered(
                    empty.inset(12, 0),
                    &text,
                    Face::Interface,
                    Metrics::FONT_SECONDARY,
                    theme.text,
                );
                y += empty.3 + CARD_GAP;
            } else {
                draw_rows(
                    &rows[recent..],
                    canvas,
                    &mut a11y,
                    &mut masks,
                    &mut expanded,
                    &mut y,
                );
            }

            let widget_area = Rect(x, y + 4, width, WIDGET_HEIGHT);
            if widget_area.1 + widget_area.3 > PANEL_HEIGHT && widget_area.1 < h {
                for wr in notification_widget_rects(widget_area) {
                    if wr.1 >= PANEL_HEIGHT
                        && wr.1 + wr.3 <= h
                        && surface_rect.intersection(wr) == wr
                    {
                        masks.push((wr, NOTIFICATION_WIDGET_RADIUS));
                    }
                }
                draw_notification_widgets(
                    canvas,
                    widget_area,
                    &NotificationWidgetsSpec {
                        time: &self.calendar.time,
                        date: &self.calendar.date,
                        time_label: &self.messages.get("shell-notification-local-time"),
                        date_label: &self.messages.get("shell-notification-today"),
                        year: self.calendar.year,
                        month: self.calendar.month,
                        day: self.calendar.day,
                        hour: self.calendar.hour,
                        minute: self.calendar.minute,
                        locale: &self.locale,
                        compositor_glass: self.compositor_glass(),
                    },
                    theme,
                    material,
                );
            }
            y += 4 + WIDGET_HEIGHT;
        });

        self.expanded.set(expanded);
        self.bounds.set(Rect(
            (x - 10).max(0),
            top,
            (width + 10).min(w),
            (y - top).clamp(0, h - top),
        ));
        masks
    }
}

impl App for NotificationCenter {
    type Message = Update;

    fn input_region(&self) -> Option<Rect> {
        let rect = if self.banner {
            self.input_bounds.get()
        } else {
            self.bounds.get()
        };
        if rect.2 > 0 && rect.3 > 0 {
            Some(rect)
        } else {
            Some(Rect(0, 0, 0, 0))
        }
    }

    fn wants_animation(&self) -> bool {
        self.banner && self.banner_slide.is_active()
    }

    fn event(&mut self, event: Event<Update>) -> Action {
        match event {
            Event::Resize(width, height) => self.size = (width, height),
            Event::AppearanceChanged(appearance) => self.appearance = appearance,
            Event::Message(Update::Connected(proxy)) => {
                self.proxy = Some(proxy);
                return Action::Ignore;
            }
            Event::Message(Update::Icons(hints, icons)) => {
                self.icon_hints = hints;
                let mut cache = self.app_icons.borrow_mut();
                for (name, img) in icons {
                    cache.insert(name, img);
                }
            }
            Event::Tick(dt) => {
                if self.banner && self.banner_slide.is_active() {
                    if self.appearance.reduced_motion {
                        self.banner_slide.snap(0.0);
                        return Action::Redraw;
                    }
                    if self.banner_slide.advance(dt) {
                        return Action::Animate;
                    }
                    return Action::Redraw;
                }
                return Action::Ignore;
            }
            Event::Message(Update::Notices(state)) => {
                if self.banner && state.as_ref().is_none_or(|snapshot| snapshot.2.is_empty()) {
                    self.set_banner_paused(false);
                    return Action::Close;
                }
                let had_state = self.state.is_some();
                let new_top = self.banner
                    && self.live
                    && had_state
                    && state.as_ref().and_then(|s| s.2.first().map(|n| n.0))
                        != self.banners().first().map(|n| n.0);
                self.state = state;
                if new_top && !self.appearance.reduced_motion {
                    self.banner_slide.snap(0.75);
                    self.banner_slide.set_target(0.0, false);
                    return Action::Animate;
                }
            }
            Event::Message(Update::Calendar(calendar)) => self.calendar = calendar,
            Event::Pointer(Pointer::Move, x, y) => {
                self.controls.keyboard = false;
                self.controls.pointer = Some((x, y));
                if self.banner {
                    let over = self.input_bounds.get().contains(x, y);
                    self.set_banner_paused(over);
                }
            }
            Event::Pointer(Pointer::Leave, _, _) => {
                self.controls.pointer = None;
                if self.banner {
                    self.set_banner_paused(false);
                }
            }
            Event::Pointer(Pointer::Press | Pointer::SecondaryPress, x, y) => {
                if !self.banner && !self.bounds.get().contains(x, y) {
                    return Action::Close;
                }
                self.controls.press(x, y);
            }
            Event::Pointer(Pointer::Release, x, y) => {
                if let Some(button) = self.controls.release(x, y) {
                    return self.activate(button);
                }
            }
            Event::Pointer(Pointer::Scroll(amount), x, y)
                if !self.banner && self.bounds.get().contains(x, y) =>
            {
                let step = (amount * 28.0).round() as i32;
                let next = (self.scroll_y.get() + step).clamp(0, self.max_scroll.get());
                if next == self.scroll_y.get() {
                    return Action::Ignore;
                }
                self.scroll_y.set(next);
            }
            Event::Key(key, modifiers) => {
                if key.keysym == Keysym::Down {
                    self.controls
                        .tab(Keysym::Tab, astra_ui::Modifiers::default());
                    return Action::Redraw;
                }
                if key.keysym == Keysym::Up {
                    self.controls
                        .tab(Keysym::ISO_Left_Tab, astra_ui::Modifiers::default());
                    return Action::Redraw;
                }
                if self.controls.tab(key.keysym, modifiers) {
                    return Action::Redraw;
                }
                match key.keysym {
                    Keysym::Escape => return Action::Close,
                    Keysym::Page_Up => {
                        let next = (self.scroll_y.get() - 180).max(0);
                        self.scroll_y.set(next);
                    }
                    Keysym::Page_Down => {
                        let next = (self.scroll_y.get() + 180).min(self.max_scroll.get());
                        self.scroll_y.set(next);
                    }
                    Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                        if let Some(button) = self.controls.focused() {
                            return self.activate(button);
                        }
                    }
                    _ => return Action::Ignore,
                }
            }
            _ => return Action::Ignore,
        }
        if self.banner && self.banner_slide.is_active() {
            Action::Animate
        } else {
            Action::Redraw
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let masks = self.draw_content(canvas);
        self.glass.sync_glass_cards(&masks, self.material());
    }
}

pub fn run_notifications(
    appearance: Appearance,
    locale: &str,
    banner: bool,
    expanded: bool,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let mut app = NotificationCenter::new(appearance, locale, banner, snapshot.is_some());
    if !banner {
        app.calendar = probe_local_calendar(locale);
    }
    if snapshot.is_some() {
        let sample_recent = (
            1,
            "Astra Files".into(),
            "Files synced".into(),
            "Documents folder is up to date.".into(),
            now_seconds(),
            vec![
                ("open".into(), "Open".into()),
                ("later".into(), "Dismiss".into()),
            ],
        );
        let sample_term_1 = (
            2,
            "Astra Terminal".into(),
            "Build completed".into(),
            "astra-shell compiled cleanly in 4.2s.".into(),
            now_seconds().saturating_sub(300),
            vec![],
        );
        let sample_term_2 = (
            3,
            "Astra Terminal".into(),
            "Tests passed".into(),
            "101 tests passed across workspace.".into(),
            now_seconds().saturating_sub(480),
            vec![],
        );
        let sample_term_3 = (
            4,
            "Astra Terminal".into(),
            "Clippy clean".into(),
            "Zero warnings in modified crates.".into(),
            now_seconds().saturating_sub(720),
            vec![],
        );
        let banners = if banner {
            vec![sample_recent.clone(), sample_term_1.clone()]
        } else {
            vec![]
        };
        app.state = Some((
            false,
            vec![sample_recent, sample_term_1, sample_term_2, sample_term_3],
            banners,
        ));
        if banner {
            // Simulate hover on the top banner so snapshots show the macOS floating ×
            // button and expanded action row cleanly.
            app.controls.pointer = Some((BANNER_PAD_LEFT + 80, BANNER_PAD_TOP + 30));
        } else if expanded {
            app.opened_group = Some("Astra Terminal".into());
        }
    }
    let result = if let Some(path) = snapshot {
        render_offscreen(app.size.0, app.size.1, 1, |c| {
            super::draw_astra_wallpaper(c, app.size.0, app.size.1);
            app.draw(c);
        })
        .and_then(|surface| {
            surface.save_png(&path)?;
            Ok(())
        })
    } else {
        let (tx, rx) = channel::channel();
        if !banner {
            let clock_tx = tx.clone();
            let locale = locale.to_owned();
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(std::time::Duration::from_secs(60 - now_seconds() % 60));
                    if clock_tx
                        .send(Update::Calendar(probe_local_calendar(&locale)))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        let notice_tx = tx.clone();
        std::thread::spawn(move || {
            let Ok(client) = proxy() else {
                let _ = notice_tx.send(Update::Notices(None));
                return;
            };
            let _ = notice_tx.send(Update::Connected(client.clone()));
            let mut loaded_icons = HashMap::new();
            let initial = client.call("Snapshot", &()).ok();
            let initial_hints: HashMap<u32, String> = client.call("Icons", &()).unwrap_or_default();
            let icons = preload_notice_icons(initial.as_ref(), &initial_hints, &mut loaded_icons);
            if (!initial_hints.is_empty() || !icons.is_empty())
                && notice_tx.send(Update::Icons(initial_hints, icons)).is_err()
            {
                return;
            }
            if notice_tx.send(Update::Notices(initial)).is_err() {
                return;
            }
            if let Ok(mut changes) = client.receive_signal("Changed") {
                while changes.next().is_some() {
                    let state = client.call("Snapshot", &()).ok();
                    let hints: HashMap<u32, String> = client.call("Icons", &()).unwrap_or_default();
                    let icons = preload_notice_icons(state.as_ref(), &hints, &mut loaded_icons);
                    if (!hints.is_empty() || !icons.is_empty())
                        && notice_tx.send(Update::Icons(hints, icons)).is_err()
                    {
                        break;
                    }
                    if notice_tx.send(Update::Notices(state)).is_err() {
                        break;
                    }
                }
            }
            let _ = notice_tx.send(Update::Notices(None));
        });
        let options = if banner {
            LayerOptions {
                namespace: BANNER,
                layer: Layer::Top,
                anchor: Anchor::TOP | Anchor::RIGHT,
                size: (BANNER_SIZE.0 as u32, BANNER_SIZE.1 as u32),
                exclusive_zone: -1,
                margin: (PANEL_HEIGHT - 2, 0, 0, 0),
                keyboard: KeyboardInteractivity::None,
                transparent: true,
            }
        } else {
            popup_layer_options(
                CENTER,
                Anchor::TOP | Anchor::BOTTOM | Anchor::RIGHT,
                (416, 0),
                (0, 0, 0, 0),
            )
        };
        run_layer(options, app, rx)
    };
    if let Err(err) = result {
        eprintln!("astra-shell notifications: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered_masks(app: &NotificationCenter) -> Vec<(Rect, i32)> {
        let mut masks = Vec::new();
        render_offscreen(app.size.0, app.size.1, 1, |canvas| {
            masks = app.draw_content(canvas);
        })
        .unwrap();
        masks
    }

    #[test]
    fn every_visible_card_and_widget_has_a_separate_backdrop_including_the_banner() {
        let mut app = NotificationCenter::new(Appearance::default(), "ru", false, true);
        app.live = true;
        assert!(app.material().reduced_transparency);
        app.supports_blur = true;
        assert!(!app.material().reduced_transparency);
        let notice = (
            1,
            "App".into(),
            "Title".into(),
            "Body".into(),
            now_seconds(),
            vec![],
        );
        app.state = Some((false, vec![notice.clone()], vec![notice.clone()]));
        let one = rendered_masks(&app);
        // 1 notification card + 2 macOS widgets (clock + calendar)
        assert_eq!(one.len(), 3);
        assert_eq!(one[0].0.3, CARD_HEIGHT);
        assert_eq!(one[1].1, NOTIFICATION_WIDGET_RADIUS);
        assert_eq!(one[2].1, NOTIFICATION_WIDGET_RADIUS);
        let mut second = notice;
        second.0 = 2;
        second.1 = "Other app".into();
        app.state.as_mut().unwrap().1.push(second);
        let two = rendered_masks(&app);
        assert_eq!(two.len(), 4);
        assert_eq!(two[0], one[0]);
        assert_eq!(two[1].0.1 - two[0].0.1, CARD_HEIGHT + CARD_GAP);
        app.appearance.reduced_transparency = true;
        assert!(app.material().reduced_transparency);
        app.banner = true;
        app.size = BANNER_SIZE;
        assert_eq!(
            rendered_masks(&app),
            vec![(app.bounds.get(), NOTIFICATION_CARD_RADIUS)]
        );
    }

    #[test]
    fn tab_reveals_actions_and_moves_focus_through_the_expanded_card() {
        let mut app = NotificationCenter::new(Appearance::default(), "uk", false, true);
        let notice = (
            7,
            "App".into(),
            "Title".into(),
            "Body".into(),
            now_seconds(),
            vec![("read".into(), "Read".into())],
        );
        app.recent_since = notice.4 + 1;
        app.state = Some((false, vec![notice], vec![]));
        assert_eq!(rendered_masks(&app)[0].0.3, CARD_HEIGHT);
        for expected in [Button::Dismiss(7), Button::Invoke(7, 0), Button::Clear] {
            app.controls
                .tab(Keysym::Tab, astra_ui::Modifiers::default());
            let card = rendered_masks(&app)[0].0;
            assert!(app.controls.focused() == Some(expected));
            assert_eq!(card.3 > CARD_HEIGHT, expected != Button::Clear);
        }
    }

    #[test]
    fn repeated_app_notifications_collapse_and_expand_in_order() {
        let notice = |id, app: &str, timestamp| {
            (
                id,
                app.to_owned(),
                String::new(),
                String::new(),
                timestamp,
                Vec::new(),
            )
        };
        let mut app = NotificationCenter::new(Appearance::default(), "en", false, true);
        app.recent_since = 90;
        app.state = Some((
            false,
            vec![
                notice(1, "Files", 100),
                notice(2, "Files", 95),
                notice(3, "Network", 80),
                notice(4, "", 70),
                notice(5, "", 60),
            ],
            vec![],
        ));
        let rows = app.rows();
        assert_eq!(
            rows.iter()
                .map(|r| (r.notice.0, r.recent))
                .collect::<Vec<_>>(),
            [(1, true), (3, false), (4, false), (5, false)]
        );
        assert_eq!(rows[0].group, Some((2, false)));
        let collapsed = rendered_masks(&app)
            .into_iter()
            .filter(|(rect, _)| rect.3 == CARD_HEIGHT)
            .collect::<Vec<_>>();
        assert_eq!(
            collapsed[1].0.1 - collapsed[0].0.1,
            CARD_HEIGHT + CARD_GAP + STACK_EDGE_SINGLE + HEADER_HEIGHT + 6
        );
        app.controls
            .press(collapsed[0].0.0 + 60, collapsed[0].0.1 + 42);
        assert!(
            app.controls
                .release(collapsed[0].0.0 + 60, collapsed[0].0.1 + 42)
                == Some(Button::ToggleGroup(1))
        );
        app.activate(Button::ToggleGroup(1));
        let rows = app.rows();
        assert_eq!(
            rows.iter().map(|r| r.notice.0).collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
        assert_eq!(rows[0].group, Some((2, true)));
        assert!(rows[1].recent);
        app.activate(Button::ToggleGroup(1));
        assert_eq!(app.rows()[0].group, Some((2, false)));
    }

    #[test]
    fn older_notices_do_not_keep_the_now_label() {
        let m = Messages::new("ru");
        assert_eq!(notification_age(&m, 59), "Сейчас");
        for (seconds, unit) in [(60, "мин"), (3600, "ч"), (86400, "дн")] {
            let age = notification_age(&m, seconds);
            assert!(age.contains('1') && age.contains(unit));
        }
    }

    #[test]
    fn banner_body_opens_history_but_close_button_dismisses_only_its_notice() {
        let mut app = NotificationCenter::new(Appearance::default(), "ru", true, true);
        let notice = (
            41,
            "Wi-Fi".into(),
            "Connected".into(),
            "Lab".into(),
            now_seconds(),
            vec![],
        );
        app.event(Event::Message(Update::Notices(Some((
            false,
            vec![notice.clone()],
            vec![notice],
        )))));
        render_offscreen(BANNER_SIZE.0, BANNER_SIZE.1, 1, |canvas| app.draw(canvas)).unwrap();
        let close = notification_dismiss_bounds(app.bounds.get());
        for (x, y, expected) in [
            (100, 40, Button::OpenCenter),
            (close.0 + 8, close.1 + 8, Button::Dismiss(41)),
        ] {
            app.controls.press(x, y);
            assert!(app.controls.release(x, y) == Some(expected));
        }
        assert!(matches!(
            app.event(Event::Message(Update::Notices(Some((
                true,
                vec![],
                vec![]
            ))))),
            Action::Close
        ));
    }

    #[test]
    fn browser_actions_are_distinct_from_dismiss_and_default_click() {
        let mut app = NotificationCenter::new(Appearance::default(), "ru", true, true);
        let notice = (
            42,
            "Browser".into(),
            "Title".into(),
            "Body".into(),
            now_seconds(),
            vec![
                ("0".into(), "Read".into()),
                ("default".into(), "Activate".into()),
                ("settings".into(), "Settings".into()),
            ],
        );
        app.state = Some((false, vec![notice.clone()], vec![notice]));
        render_offscreen(BANNER_SIZE.0, BANNER_SIZE.1, 1, |c| app.draw(c)).unwrap();
        assert_eq!(app.bounds.get().3, CARD_HEIGHT);
        assert!(!app.bounds.get().contains(90, 95));
        app.event(Event::Pointer(Pointer::Move, 90, 65));
        render_offscreen(BANNER_SIZE.0, BANNER_SIZE.1, 1, |c| app.draw(c)).unwrap();
        app.event(Event::Pointer(Pointer::Move, 90, 95));
        render_offscreen(BANNER_SIZE.0, BANNER_SIZE.1, 1, |c| app.draw(c)).unwrap();
        assert_eq!(app.bounds.get().3, CARD_HEIGHT + ACTION_ROW);
        for (x, y, index) in [(100, 40, 1), (90, 102, 0), (275, 102, 2)] {
            assert!(app.bounds.get().contains(x, y));
            app.controls.press(x, y);
            assert!(app.controls.release(x, y) == Some(Button::Invoke(42, index)));
        }
        let close = notification_dismiss_bounds(app.bounds.get());
        app.controls.press(close.0 + 8, close.1 + 8);
        assert!(app.controls.release(close.0 + 8, close.1 + 8) == Some(Button::Dismiss(42)));
    }

    #[test]
    fn live_banner_arms_slide_animation_and_keeps_glass_masks_while_sliding() {
        let mut app = NotificationCenter::new(Appearance::default(), "en", true, false);
        assert!(
            app.wants_animation(),
            "live banner must arm animation on initial frame"
        );
        let notice = (
            7,
            "Astra Files".into(),
            "Synced".into(),
            "Documents updated.".into(),
            now_seconds(),
            vec![],
        );
        let _ = app.event(Event::Message(Update::Notices(Some((
            false,
            vec![notice.clone()],
            vec![notice],
        )))));
        let mut masks = Vec::new();
        render_offscreen(BANNER_SIZE.0, BANNER_SIZE.1, 1, |c| {
            masks = app.draw_content(c);
        })
        .unwrap();
        assert!(
            !masks.is_empty(),
            "sliding banner must emit clipped glass masks rather than dropping glass"
        );
        assert!(masks[0].0.0 >= 0 && masks[0].0.0 + masks[0].0.2 <= BANNER_SIZE.0);
    }

    #[test]
    fn notification_center_restricts_input_region_to_column_bounds() {
        let app = NotificationCenter::new(Appearance::default(), "en", false, true);
        render_offscreen(1280, 800, 1, |c| app.draw(c)).unwrap();
        let region = app.input_region().expect("input region");
        assert!(region.0 > 800, "drawer input must not cover left apps");
        assert!(region.2 < 420);
    }

    #[test]
    fn resolves_real_app_icon_from_hint_candidates_and_desktop_name() {
        let icon_file =
            std::env::temp_dir().join(format!("astra-notify-icon-test-{}", std::process::id()));
        let rgba = [0u8, 122, 255, 255].repeat(24 * 24);
        astra_ui::save_rgba_png(&icon_file, 24, 24, &rgba).unwrap();

        let mut app = NotificationCenter::new(Appearance::default(), "en", true, true);
        app.icon_hints
            .insert(55, format!("file://{}", icon_file.to_str().unwrap()));
        let (icon, badge, img) = app.resolve_icon(55, "Unknown Custom App");
        let _ = std::fs::remove_file(&icon_file);
        assert!(icon.is_none());
        assert!(badge.is_none());
        let img = img.expect("explicit notification icon hint must load real AppIconImage");
        assert_eq!((img.width(), img.height()), (24, 24));
    }
}
