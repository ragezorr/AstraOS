use std::{cell::Cell, path::PathBuf, process::ExitCode};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Anchor, App, Appearance, Canvas, Color, Event, KeyboardInteractivity, Keysym,
    Layer, LayerOptions, Metrics, NotificationCardSpec, PANEL_HEIGHT, POPOVER_RADIUS, Pointer, PopoverSpec, Rect, Theme,
    UiIcon, WidgetId, channel, draw_notification_card, draw_popover, notification_dismiss_bounds,
    render_offscreen, run_layer,
};
use zbus::blocking::Proxy;

use crate::{
    centers::{Controls, OverlayGlass, overlay_input_region, overlay_options},
    notifications::{Notice, Snapshot, now_seconds, proxy},
};

const CENTER: &str = "astra-notification-center";
const BANNER: &str = "astra-notification-banner";
const STACK_WIDTH: i32 = 356;
const CARD_HEIGHT: i32 = 88;
const CARD_GAP: i32 = 10;
const ACTION_ROW: i32 = 32;
const BANNER_SIZE: (i32, i32) = (376, CARD_HEIGHT + ACTION_ROW + 12);

fn card_height(notice: &Notice) -> i32 {
    if notice.5.iter().any(|(key, _)| key != "default") {
        CARD_HEIGHT + ACTION_ROW
    } else {
        CARD_HEIGHT
    }
}

type Update = Option<Snapshot>;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Button {
    OpenCenter,
    Clear,
    Prev,
    Next,
    Dismiss(u32),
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
    } else if lower.contains("setting") || lower.contains("настр") || lower.contains("налашт") {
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
    state: Update,
    offset: usize,
    page_size: Cell<usize>,
    bounds: Cell<Rect>,
    controls: Controls<Button>,
    glass: OverlayGlass,
    banner: bool,
}

impl NotificationCenter {
    fn new(appearance: Appearance, locale: &str, banner: bool, snapshot: bool) -> Self {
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
            glass: OverlayGlass::new(CENTER, !banner && !snapshot),
            banner,
        }
    }

    fn entries(&self) -> &[Notice] {
        self.state.as_ref().map_or(&[], |snapshot| &snapshot.1)
    }

    fn last_page(&self) -> usize {
        self.entries().len().saturating_sub(self.page_size.get())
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

    fn draw_card(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        rect: Rect,
        (id, app, summary, body, received, actions): &Notice,
        theme: Theme,
    ) {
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
        let timestamp = notification_age(&self.messages, now_seconds().saturating_sub(*received));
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
                timestamp: Some(&timestamp),
                icon: Some(app_icon_for_name(app_name)),
                floating: true,
                dismiss_label: &self.messages.get("shell-notification-dismiss"),
                dismiss_state: state,
            },
            theme,
            self.appearance,
        );
        // Register after × so dismiss wins hit testing even for clickable cards.
        let default = actions.iter().position(|(key, _)| key == "default");
        let body = default
            .map(|index| Button::Invoke(*id, index))
            .or_else(|| self.banner.then_some(Button::OpenCenter));
        if let Some(button) = body {
            let state = self.controls.state(button, button.id(), rect, true);
            if state.focused {
                canvas.stroke_rounded(rect, POPOVER_RADIUS, 2, theme.accent);
            }
        }
        let count = (actions.len() - usize::from(default.is_some())) as i32;
        if count > 0 {
            let width = (rect.2 - (count - 1) * 6) / count;
            let mut x = rect.0;
            for (index, (key, label)) in actions.iter().enumerate() {
                if key == "default" {
                    continue;
                }
                let bounds = Rect(x, rect.1 + rect.3 + 4, width, ACTION_ROW - 4);
                self.draw_pill_btn(
                    canvas,
                    Button::Invoke(*id, index),
                    bounds,
                    label,
                    true,
                    theme,
                );
                x += width + 6;
            }
        }
    }

    fn draw_pill_btn(
        &self,
        canvas: &mut Canvas<'_>,
        button: Button,
        rect: Rect,
        label: &str,
        enabled: bool,
        theme: Theme,
    ) {
        let state = self.controls.state(button, button.id(), rect, enabled);
        let dark = theme.is_dark();
        let bg = if dark {
            Color(38, 40, 48)
        } else {
            Color(246, 247, 251)
        };
        canvas.rounded_aa(rect, rect.3 / 2, bg, if enabled { 215 } else { 130 });
        if state.hovered || state.pressed {
            canvas.alpha_rounded(
                rect,
                rect.3 / 2,
                theme.text,
                if state.pressed { 40 } else { 22 },
            );
        }
        if state.focused && enabled {
            canvas.stroke_rounded(rect, rect.3 / 2, 2, theme.accent);
        }
        canvas.text_centered(
            rect,
            label,
            astra_ui::Face::Interface,
            Metrics::FONT_CAPTION,
            if enabled { theme.text } else { theme.secondary },
        );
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
            Event::Message(state) => {
                if self.banner && state.as_ref().is_none_or(|snapshot| snapshot.2.is_empty()) {
                    return Action::Close;
                }
                let anchor = self.entries().get(self.offset).map(|entry| entry.0);
                self.state = state;
                if self.offset > 0 {
                    if let Some(i) =
                        anchor.and_then(|id| self.entries().iter().position(|n| n.0 == id))
                    {
                        self.offset = i;
                    }
                    self.offset = self.offset.min(self.last_page());
                }
            }
            Event::Pointer(Pointer::Move, x, y) => self.controls.pointer = Some((x, y)),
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
        self.controls.begin_frame();
        let theme = Theme::for_mode(self.appearance.mode);
        let mut a11y = A11yTree::default();
        if self.banner {
            let rect = Rect(8, 0, self.size.0 - 16, CARD_HEIGHT);
            if let Some(notice) = self.state.as_ref().and_then(|state| state.2.first()) {
                self.bounds
                    .set(Rect(rect.0, rect.1, rect.2, card_height(notice)));
                self.draw_card(canvas, &mut a11y, rect, notice, theme);
            }
            return;
        }

        // Notification Center: floating frosted cards over the desktop,
        // compact header row + circular × clear button, no giant empty slab.
        let (w, h) = self.size;
        let stack_w = STACK_WIDTH.min((w - 24).max(0));
        let stack_x = w - stack_w - 12;
        let top = PANEL_HEIGHT + 10;
        let entries = self.entries();
        let avail_h = (h - top - 76).max(CARD_HEIGHT);
        let step = entries.iter().map(card_height).max().unwrap_or(CARD_HEIGHT) + CARD_GAP;
        let count = ((avail_h + CARD_GAP) / step).max(1) as usize;
        self.page_size.set(count);
        let offset = self.offset.min(self.last_page());
        let shown = entries.len().saturating_sub(offset).min(count);

        let header_h = 28;
        let body_h = if entries.is_empty() {
            72
        } else {
            entries[offset..offset + shown]
                .iter()
                .map(card_height)
                .sum::<i32>()
                + (shown.saturating_sub(1) as i32) * CARD_GAP
        };
        let pager_h = if entries.len() > count { 36 } else { 0 };
        let total_rect = Rect(stack_x, top, stack_w, header_h + 6 + body_h + pager_h);
        self.bounds.set(total_rect);

        // Header row floating directly above the notification cards (light text over dark wallpaper).
        let header_title = if self.state.as_ref().is_some_and(|s| s.0) {
            format!(
                "{} · {}",
                self.messages.get("shell-notification-center"),
                self.messages.get("shell-do-not-disturb")
            )
        } else {
            self.messages.get("shell-notification-center")
        };
        let header_ink = Color(248, 250, 255);
        canvas.label(
            Rect(stack_x + 4, top + 1, stack_w - 36, header_h),
            &header_title,
            Metrics::FONT_BODY,
            Color(13, 13, 15),
        );
        canvas.label(
            Rect(stack_x + 4, top, stack_w - 36, header_h),
            &header_title,
            Metrics::FONT_BODY,
            header_ink,
        );

        // Compact circular × clear-all button on right of header.
        if !entries.is_empty() {
            let clear = Rect(stack_x + stack_w - 26, top + 2, 24, 24);
            let c_state = self
                .controls
                .state(Button::Clear, Button::Clear.id(), clear, true);
            let alpha = if c_state.pressed {
                88
            } else if c_state.hovered {
                64
            } else {
                42
            };
            canvas.alpha_rounded(clear, 12, Color(255, 255, 255), alpha);
            if c_state.focused {
                canvas.stroke_rounded(clear, 12, 2, theme.accent);
            }
            canvas.icon(clear, UiIcon::Close, header_ink);
        }

        let cards_y = top + header_h + 6;
        if entries.is_empty() {
            let empty_card = Rect(stack_x, cards_y, stack_w, 72);
            self.glass
                .sync_radius(empty_card, POPOVER_RADIUS, self.appearance);
            let inner = draw_popover(
                canvas,
                &mut a11y,
                empty_card,
                &PopoverSpec {
                    id: WidgetId(1),
                    name: &header_title,
                    pointer: self.controls.pointer,
                },
                theme,
                self.appearance,
            );
            let text = self.messages.get(if self.state.is_some() {
                "shell-notification-empty"
            } else {
                "shell-notification-unavailable"
            });
            canvas.text_centered(
                inner,
                &text,
                astra_ui::Face::Interface,
                Metrics::FONT_SECONDARY,
                theme.secondary,
            );
        } else {
            if count == 1 {
                let single_card = Rect(stack_x, cards_y, stack_w, CARD_HEIGHT);
                self.glass
                    .sync_radius(single_card, POPOVER_RADIUS, self.appearance);
            } else {
                // Multiple floating cards have transparent gaps between them; avoid blurring gaps.
                self.glass.clear();
            }
            let mut y = cards_y;
            for entry in entries.iter().skip(offset).take(count) {
                let card = Rect(stack_x, y, stack_w, CARD_HEIGHT);
                self.draw_card(canvas, &mut a11y, card, entry, theme);
                y += card_height(entry) + CARD_GAP;
            }
            if entries.len() > count {
                let py = cards_y + body_h + 8;
                let col = (stack_w - Metrics::SPACE_SM) / 2;
                self.draw_pill_btn(
                    canvas,
                    Button::Prev,
                    Rect(stack_x, py, col, 28),
                    &self.messages.get("shell-notification-newer"),
                    offset > 0,
                    theme,
                );
                self.draw_pill_btn(
                    canvas,
                    Button::Next,
                    Rect(stack_x + stack_w - col, py, col, 28),
                    &self.messages.get("shell-notification-older"),
                    offset < self.last_page(),
                    theme,
                );
            }
        }
    }
}

pub fn run_notifications(
    appearance: Appearance,
    locale: &str,
    banner: bool,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let mut app = NotificationCenter::new(appearance, locale, banner, snapshot.is_some());
    if snapshot.is_some() && !banner {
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
        if let Ok(client) = proxy() {
            app.state = client.call("Snapshot", &()).ok();
            let listener = client.clone();
            app.proxy = Some(client);
            std::thread::spawn(move || {
                if let Ok(mut changes) = listener.receive_signal("Changed") {
                    loop {
                        let state = listener.call("Snapshot", &()).ok();
                        if tx.send(state).is_err() || changes.next().is_none() {
                            break;
                        }
                    }
                }
                let _ = tx.send(None);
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
                margin: (PANEL_HEIGHT + 8, 4, 0, 0),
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
        app.event(Event::Message(Some((
            false,
            vec![notice.clone()],
            vec![notice],
        ))));
        render_offscreen(376, 100, 1, |canvas| app.draw(canvas)).unwrap();
        let close = notification_dismiss_bounds(app.bounds.get());
        for (x, y, expected) in [
            (100, 40, Button::OpenCenter),
            (close.0 + 8, close.1 + 8, Button::Dismiss(41)),
        ] {
            app.controls.press(x, y);
            assert!(app.controls.release(x, y) == Some(expected));
        }
        assert!(matches!(
            app.event(Event::Message(Some((true, vec![], vec![])))),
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
