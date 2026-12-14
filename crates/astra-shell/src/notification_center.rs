use std::{cell::Cell, path::PathBuf, process::ExitCode};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Anchor, App, Appearance, ButtonSpec, ButtonVariant, Canvas, ControlSize,
    Event, KeyboardInteractivity, Keysym, Layer, LayerOptions, Metrics,
    NOTIFICATION_ACTION_HEIGHT as ACTION_ROW, NotificationCardSpec, NotificationHeaderSpec,
    NotificationWidgetsSpec, PANEL_HEIGHT, PANEL_POPOVER_MARGIN, PANEL_POPOVER_TOP, POPOVER_RADIUS,
    Pointer, Rect, Theme, UiIcon, WidgetId, channel, draw_button, draw_notification_card,
    draw_notification_header, draw_notification_stack, draw_notification_surface,
    draw_notification_widgets, notification_action_bounds, notification_clear_bounds,
    notification_dismiss_bounds, render_offscreen, run_layer,
};
use zbus::blocking::Proxy;

use crate::{
    centers::{Controls, OverlayGlass, overlay_input_region, overlay_options},
    notifications::{Notice, Snapshot, now_seconds, proxy},
    sys::probe_local_clock,
};

const CENTER: &str = "astra-notification-center";
const BANNER: &str = "astra-notification-banner";
const STACK_WIDTH: i32 = 356;
const CARD_HEIGHT: i32 = 88;
const CARD_GAP: i32 = 10;
const HEADER_HEIGHT: i32 = 32;
const WIDGET_HEIGHT: i32 = 92;
const STACK_EDGE: i32 = 8;
const RECENT_SECONDS: u64 = 60;
const BANNER_SIZE: (i32, i32) = (STACK_WIDTH + 36, CARD_HEIGHT + ACTION_ROW + 36);

fn has_actions(notice: &Notice) -> bool {
    notice.5.iter().any(|(key, _)| key != "default")
}

enum Update {
    Notices(Option<Snapshot>),
    Clock((String, String)),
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
    Prev,
    Next,
    Dismiss(u32),
    ToggleGroup(u32),
    Invoke(u32, usize),
}

impl Button {
    fn id(self) -> WidgetId {
        WidgetId(match self {
            Self::OpenCenter => 1,
            Self::Clear => 2,
            Self::Prev => 3,
            Self::Next => 4,
            Self::Dismiss(id) => u64::from(id) + 10,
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

fn app_icon_for_name(app: &str) -> UiIcon {
    let lower = app.to_lowercase();
    if lower.contains("file") || lower.contains("файл") {
        UiIcon::Folder
    } else if lower == "wi-fi" {
        UiIcon::Wifi
    } else if matches!(lower.as_str(), "battery" | "аккумулятор" | "акумулятор")
    {
        UiIcon::Battery(15, false)
    } else if lower.contains("term") || lower.contains("терм") {
        UiIcon::Terminal
    } else if lower.contains("setting") || lower.contains("настр") || lower.contains("налашт")
    {
        UiIcon::Settings
    } else {
        UiIcon::Info
    }
}

struct NotificationCenter {
    size: (i32, i32),
    appearance: Appearance,
    messages: Messages,
    proxy: Option<Proxy<'static>>,
    state: Option<Snapshot>,
    offset: usize,
    page_size: Cell<usize>,
    bounds: Cell<Rect>,
    controls: Controls<Button>,
    glass: OverlayGlass,
    supports_blur: bool,
    expanded: Cell<Option<u32>>,
    opened_group: Option<String>,
    recent_since: u64,
    clock: (String, String),
    banner: bool,
}

impl NotificationCenter {
    fn new(appearance: Appearance, locale: &str, banner: bool, snapshot: bool) -> Self {
        let glass = OverlayGlass::new(if banner { BANNER } else { CENTER }, !snapshot);
        let supports_blur = glass.supports_blur();
        Self {
            size: if banner { BANNER_SIZE } else { (1280, 800) },
            appearance,
            messages: Messages::new(locale),
            proxy: None,
            state: snapshot.then_some((false, vec![], vec![])),
            offset: 0,
            page_size: Cell::new(1),
            bounds: Cell::default(),
            controls: Controls::default(),
            glass,
            supports_blur,
            expanded: Cell::new(None),
            opened_group: None,
            recent_since: now_seconds().saturating_sub(RECENT_SECONDS),
            clock: ("--:--".to_owned(), String::new()),
            banner,
        }
    }

    fn entries(&self) -> &[Notice] {
        self.state.as_ref().map_or(&[], |snapshot| &snapshot.1)
    }

    fn rows(&self) -> Vec<HistoryRow<'_>> {
        history_rows(
            self.entries(),
            self.opened_group.as_deref(),
            self.recent_since,
        )
    }

    fn last_page(&self) -> usize {
        self.rows().len().saturating_sub(self.page_size.get())
    }

    fn activate(&mut self, button: Button) -> Action {
        match button {
            Button::OpenCenter => {
                if crate::sys::send_ctl("notification-center") {
                    return Action::Close;
                }
            }
            Button::Prev => self.offset = self.offset.saturating_sub(self.page_size.get()),
            Button::Next => {
                self.offset = (self.offset + self.page_size.get()).min(self.last_page())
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
                    self.offset = self.offset.min(self.last_page());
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
            reduced_transparency: self.appearance.reduced_transparency || !self.supports_blur,
            ..self.appearance
        }
    }

    fn card_rect(&self, notice: &Notice, mut rect: Rect, focused: Option<Button>) -> Rect {
        if has_actions(notice) {
            let mut hit = rect;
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
        let state =
            self.controls
                .state(action, action.id(), notification_dismiss_bounds(rect), true);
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
        let hover = self
            .controls
            .pointer
            .is_some_and(|(x, y)| rect.contains(x, y));
        if matches!(group, Some((_, false))) {
            draw_notification_stack(canvas, rect, theme);
        }
        // Browsers separate the site and message with a blank line. Both need
        // to fit in the two-line preview, without changing the stored text.
        let preview = body
            .lines()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        draw_notification_card(
            canvas,
            a11y,
            rect,
            &NotificationCardSpec {
                id: action.id(),
                app: app_name,
                summary,
                body: &preview,
                timestamp: (!matches!(group, Some((_, true)))).then_some(timestamp.as_str()),
                icon: Some(app_icon_for_name(app_name)),
                floating: true,
                expanded: rect.3 > CARD_HEIGHT,
                dismiss_label: &self.messages.get("shell-notification-dismiss"),
                dismiss_visible: self.banner || hover,
                colorful_icon: !self.banner,
                trailing_width: if matches!(group, Some((_, true))) {
                    116
                } else {
                    0
                },
                dismiss_state: state,
            },
            theme,
            self.material(),
        );
        // Register after × so dismiss wins hit testing even for clickable cards.
        let default = actions.iter().position(|(key, _)| key == "default");
        let group_button = Button::ToggleGroup(*id);
        if matches!(group, Some((_, true))) {
            self.draw_action(
                canvas,
                a11y,
                group_button,
                Rect(rect.0 + rect.2 - 144, rect.1 + 5, 106, 28),
                &self.messages.get("shell-notification-collapse"),
                true,
            );
        }
        let body = if matches!(group, Some((_, false))) {
            Some(group_button)
        } else {
            default
                .map(|index| Button::Invoke(*id, index))
                .or_else(|| self.banner.then_some(Button::OpenCenter))
        };
        if let Some(button) = body {
            let target = Rect(rect.0, rect.1, rect.2, CARD_HEIGHT);
            let state = self.controls.state(button, button.id(), target, true);
            if state.focused {
                canvas.stroke_rounded(rect, POPOVER_RADIUS, 2, theme.accent);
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
            if let Some(notice) = self.state.as_ref().and_then(|state| state.2.first()) {
                let base = Rect(24, 12, self.size.0 - 36, CARD_HEIGHT);
                let rect = self.card_rect(notice, base, focused);
                self.expanded
                    .set((rect.3 > CARD_HEIGHT).then_some(notice.0));
                self.bounds.set(rect);
                self.draw_card(canvas, &mut a11y, rect, notice, None);
                return vec![(rect, POPOVER_RADIUS)];
            }
            return Vec::new();
        }

        let (w, h) = self.size;
        let width = STACK_WIDTH.min((w - 2 * PANEL_POPOVER_MARGIN).max(0));
        let x = w - width - PANEL_POPOVER_MARGIN;
        let top = PANEL_POPOVER_TOP;
        let mut y = top;
        let rows = self.rows();
        let reserve = if rows.iter().any(|r| has_actions(r.notice)) {
            ACTION_ROW
        } else {
            0
        };
        let capacity =
            |room: i32| ((room + CARD_GAP) / (CARD_HEIGHT + STACK_EDGE + CARD_GAP)).max(1) as usize;
        let available = h - top - reserve - HEADER_HEIGHT - WIDGET_HEIGHT - 36;
        let paging = rows.len() > capacity(available);
        let count = capacity(available - if paging { 44 } else { 0 });
        self.page_size.set(count);
        let offset = self.offset.min(rows.len().saturating_sub(count));
        let visible = &rows[offset..(offset + count).min(rows.len())];
        let recent = visible.iter().take_while(|row| row.recent).count();

        let mut masks = Vec::with_capacity(visible.len() + 2);
        let mut expanded = None;
        let draw_rows = |rows: &[HistoryRow<'_>],
                         canvas: &mut Canvas<'_>,
                         a11y: &mut A11yTree,
                         masks: &mut Vec<(Rect, i32)>,
                         expanded: &mut Option<u32>,
                         y: &mut i32| {
            for row in rows {
                let rect = self.card_rect(row.notice, Rect(x, *y, width, CARD_HEIGHT), focused);
                if rect.3 > CARD_HEIGHT {
                    *expanded = Some(row.notice.0);
                }
                masks.push((rect, POPOVER_RADIUS));
                self.draw_card(canvas, a11y, rect, row.notice, row.group);
                *y += rect.3 + CARD_GAP;
                if matches!(row.group, Some((_, false))) {
                    *y += STACK_EDGE;
                }
            }
        };
        draw_rows(
            &visible[..recent],
            canvas,
            &mut a11y,
            &mut masks,
            &mut expanded,
            &mut y,
        );

        let title = if self.state.as_ref().is_some_and(|s| s.0) {
            self.messages.get("shell-do-not-disturb")
        } else if visible[recent..].is_empty() && !visible.is_empty() {
            String::new()
        } else {
            self.messages.get("shell-notification-history")
        };
        let header = Rect(x, y, width, HEADER_HEIGHT);
        let clear_label = self.messages.get("shell-notification-clear");
        let clear = (!rows.is_empty()).then(|| {
            let id = Button::Clear.id();
            let state =
                self.controls
                    .state(Button::Clear, id, notification_clear_bounds(header), true);
            (id, clear_label.as_str(), state)
        });
        if let Some(label) = draw_notification_header(
            canvas,
            &mut a11y,
            header,
            &NotificationHeaderSpec {
                title: &title,
                clear,
            },
            theme,
            material,
        ) {
            masks.push(label);
        }
        y += HEADER_HEIGHT + 4;
        if rows.is_empty() {
            let empty = Rect(x, y, width, 56);
            masks.push((empty, POPOVER_RADIUS));
            draw_notification_surface(canvas, empty, theme, material);
            let text = self.messages.get(if self.state.is_some() {
                "shell-notification-empty"
            } else {
                "shell-notification-unavailable"
            });
            canvas.text_centered(
                empty.inset(12, 0),
                &text,
                astra_ui::Face::Interface,
                Metrics::FONT_SECONDARY,
                theme.text,
            );
            y += empty.3 + CARD_GAP;
        } else {
            draw_rows(
                &visible[recent..],
                canvas,
                &mut a11y,
                &mut masks,
                &mut expanded,
                &mut y,
            );
        }
        if paging {
            let pager = Rect(x, y, width, 36);
            masks.push((pager, POPOVER_RADIUS));
            draw_notification_surface(canvas, pager, theme, material);
            let col = (width - 20) / 2;
            for (button, left, key, enabled) in [
                (Button::Prev, x + 6, "shell-notification-newer", offset > 0),
                (
                    Button::Next,
                    x + width - col - 6,
                    "shell-notification-older",
                    offset < self.last_page(),
                ),
            ] {
                self.draw_action(
                    canvas,
                    &mut a11y,
                    button,
                    Rect(left, pager.1 + 4, col, 28),
                    &self.messages.get(key),
                    enabled,
                );
            }
            y += 44;
        }
        if y + WIDGET_HEIGHT + 12 <= h {
            draw_notification_widgets(
                canvas,
                Rect(x, y + 4, width, WIDGET_HEIGHT),
                &NotificationWidgetsSpec {
                    time: &self.clock.0,
                    date: &self.clock.1,
                    time_label: &self.messages.get("shell-notification-local-time"),
                    date_label: &self.messages.get("shell-notification-today"),
                },
                theme,
                material,
            );
            y += 4 + WIDGET_HEIGHT;
        }
        self.expanded.set(expanded);
        self.bounds.set(Rect(x, top, width, y - top));
        masks
    }
}

impl App for NotificationCenter {
    type Message = Update;

    fn input_region(&self) -> Option<Rect> {
        if self.banner {
            Some(self.bounds.get())
        } else {
            overlay_input_region(self.size)
        }
    }

    fn event(&mut self, event: Event<Update>) -> Action {
        match event {
            Event::Resize(width, height) => self.size = (width, height),
            Event::AppearanceChanged(appearance) => self.appearance = appearance,
            Event::Message(Update::Notices(state)) => {
                if self.banner && state.as_ref().is_none_or(|snapshot| snapshot.2.is_empty()) {
                    return Action::Close;
                }
                self.state = state;
                self.offset = self.offset.min(self.last_page());
            }
            Event::Message(Update::Clock(clock)) => self.clock = clock,
            Event::Pointer(Pointer::Move, x, y) => {
                self.controls.keyboard = false;
                self.controls.pointer = Some((x, y));
            }
            Event::Pointer(Pointer::Leave, _, _) => self.controls.pointer = None,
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
                if amount > 0.0 {
                    self.offset = (self.offset + 1).min(self.last_page());
                } else if amount < 0.0 {
                    self.offset = self.offset.saturating_sub(1);
                }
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
                    Keysym::Page_Up => return self.activate(Button::Prev),
                    Keysym::Page_Down => return self.activate(Button::Next),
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
        Action::Redraw
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let masks = self.draw_content(canvas);
        self.glass.sync_group(&masks, self.material());
    }
}

pub fn run_notifications(
    appearance: Appearance,
    locale: &str,
    banner: bool,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let mut app = NotificationCenter::new(appearance, locale, banner, snapshot.is_some());
    if !banner {
        app.clock = probe_local_clock(locale, false);
    }
    if snapshot.is_some() {
        app.state = Some((
            false,
            vec![
                (
                    1,
                    "Astra Files".into(),
                    "Files synced".into(),
                    "Documents folder is up to date.".into(),
                    now_seconds(),
                    vec![],
                ),
                (
                    2,
                    "Astra Terminal".into(),
                    "Build completed".into(),
                    "astra-shell compiled cleanly in 6.2s.".into(),
                    now_seconds().saturating_sub(300),
                    vec![],
                ),
            ],
            vec![],
        ));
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
                        .send(Update::Clock(probe_local_clock(&locale, false)))
                        .is_err()
                    {
                        break;
                    }
                }
            });
        }
        if let Ok(client) = proxy() {
            app.state = client.call("Snapshot", &()).ok();
            let listener = client.clone();
            app.proxy = Some(client);
            std::thread::spawn(move || {
                if let Ok(mut changes) = listener.receive_signal("Changed") {
                    loop {
                        let state = listener.call("Snapshot", &()).ok();
                        if tx.send(Update::Notices(state)).is_err() || changes.next().is_none() {
                            break;
                        }
                    }
                }
                let _ = tx.send(Update::Notices(None));
            });
        } else if banner {
            return ExitCode::SUCCESS;
        }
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
            overlay_options(CENTER)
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
    fn every_visible_card_has_a_separate_backdrop_including_the_banner() {
        let mut app = NotificationCenter::new(Appearance::default(), "ru", false, true);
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
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].0.3, CARD_HEIGHT);
        let mut second = notice;
        second.0 = 2;
        second.1 = "Other app".into();
        app.state.as_mut().unwrap().1.push(second);
        let two = rendered_masks(&app);
        assert_eq!(two.len(), 2);
        assert_eq!(two[0], one[0]);
        assert_eq!(two[1].0.1 - two[0].0.1, CARD_HEIGHT + CARD_GAP);
        app.appearance.reduced_transparency = true;
        assert!(app.material().reduced_transparency);
        app.banner = true;
        app.size = BANNER_SIZE;
        assert_eq!(
            rendered_masks(&app),
            vec![(app.bounds.get(), POPOVER_RADIUS)]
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
        assert_eq!(rendered_masks(&app)[1].0.3, CARD_HEIGHT);
        for expected in [Button::Dismiss(7), Button::Invoke(7, 0), Button::Clear] {
            app.controls
                .tab(Keysym::Tab, astra_ui::Modifiers::default());
            let card = rendered_masks(&app)[1].0;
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
            CARD_HEIGHT + CARD_GAP + STACK_EDGE + HEADER_HEIGHT + 4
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
        assert!(!app.bounds.get().contains(90, 105));
        app.event(Event::Pointer(Pointer::Move, 90, 75));
        render_offscreen(BANNER_SIZE.0, BANNER_SIZE.1, 1, |c| app.draw(c)).unwrap();
        app.event(Event::Pointer(Pointer::Move, 90, 105));
        render_offscreen(BANNER_SIZE.0, BANNER_SIZE.1, 1, |c| app.draw(c)).unwrap();
        assert_eq!(app.bounds.get().3, CARD_HEIGHT + ACTION_ROW);
        for (x, y, index) in [(100, 40, 1), (90, 105, 0), (275, 105, 2)] {
            assert!(app.bounds.get().contains(x, y));
            app.controls.press(x, y);
            assert!(app.controls.release(x, y) == Some(Button::Invoke(42, index)));
        }
        let close = notification_dismiss_bounds(app.bounds.get());
        app.controls.press(close.0 + 8, close.1 + 8);
        assert!(app.controls.release(close.0 + 8, close.1 + 8) == Some(Button::Dismiss(42)));
    }
}
