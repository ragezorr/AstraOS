use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    process::ExitCode,
    sync::Arc,
    time::Duration,
};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Anchor, App, AppBadgeKind, AppIconImage, Appearance, Canvas, ControlState,
    DOCK_BOUNCE_TOTAL_MS, DockConfig, DockIndicator, DockItem, DockLayout, DockMagnifier,
    DockMotion, DockPosition, DockStyle, Event, FocusManager, KeyboardInteractivity, Keysym, Layer,
    LayerOptions, LayerPlacement, Pointer, Rect, SpringValue, ThemeMode, UiIcon, WidgetId, channel,
    dock_bounce_lift, draw_dock_with_motion, render_offscreen, run_layer,
};

use crate::sys::{
    AppEntry, desktop_app_by_id, load_app_icon_by_id, query_ctl, send_ctl, spawn_app,
};

mod config;
pub(crate) mod pins;
mod trash;

const HIDE_GRACE_SECS: f32 = 0.45;
const TRIGGER_STRIP_PX: i32 = 4;
pub(crate) const APPS_MENU_TARGET: &str = "apps";
pub(crate) const TRASH_MENU_TARGET: &str = "@trash";

#[derive(Clone, Copy)]
struct Slot {
    label: &'static str,
    icon: UiIcon,
    app: Option<&'static str>,
}

const PINNED_SLOTS: [Slot; 4] = [
    Slot {
        label: "shell-apps",
        icon: UiIcon::Apps,
        app: None,
    },
    Slot {
        label: "shell-app-files",
        icon: UiIcon::Folder,
        app: Some("files"),
    },
    Slot {
        label: "shell-app-terminal",
        icon: UiIcon::Terminal,
        app: Some("terminal"),
    },
    Slot {
        label: "shell-app-settings",
        icon: UiIcon::Settings,
        app: Some("settings"),
    },
];

type PinnedIndicators = [DockIndicator; PINNED_SLOTS.len()];
type GlassKey = (u8, i32, DockStyle, DockPosition, bool);

fn builtin_slot(key: &str) -> Option<usize> {
    PINNED_SLOTS.iter().position(|slot| slot.app == Some(key))
}

pub(crate) fn is_builtin(key: &str) -> bool {
    builtin_slot(key).is_some()
}

pub(crate) fn activate_app(key: &str, desktop_id: Option<&str>, locale: &str) {
    let command = format!("activate-dock {key}");
    if let Some(id) = desktop_id {
        if query_ctl(&command).is_some_and(|reply| reply.trim() == "missing")
            && let Some(entry) = desktop_app_by_id(id, locale)
        {
            entry.launch();
        }
    } else {
        send_ctl(&command);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DynamicDockApp {
    key: String,
    label: String,
    badge: AppBadgeKind,
    indicator: DockIndicator,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct DockWatchState {
    pinned: PinnedIndicators,
    dynamic: Vec<DynamicDockApp>,
    menu_app: Option<String>,
}

enum DockMessage {
    State(DockWatchState),
    Trash(bool),
    Config(DockConfig, Vec<pins::DockPin>),
}

struct PinnedApp {
    pin: pins::DockPin,
    desktop: Option<AppEntry>,
}

struct AppSlot<'a> {
    key: &'a str,
    label: &'a str,
    badge: AppBadgeKind,
    icon: Option<&'a AppIconImage>,
    desktop_id: Option<&'a str>,
    indicator: DockIndicator,
    separate_before: bool,
}

pub(crate) fn percent_decode(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| raw.to_owned())
}

fn indicator_from_counts(visible: &str, minimized: &str, active: &str) -> DockIndicator {
    match (visible.parse::<u32>(), minimized.parse::<u32>(), active) {
        (Ok(visible), _, "1") if visible > 0 => DockIndicator::Focused,
        (Ok(visible), _, _) if visible > 0 => DockIndicator::Running,
        (Ok(0), Ok(hidden), _) if hidden > 0 => DockIndicator::Minimized,
        _ => DockIndicator::None,
    }
}

fn parse_dock_state(line: &str) -> DockWatchState {
    let mut state = DockWatchState::default();
    for record in line.split_whitespace() {
        if let Some(encoded_menu) = record.strip_prefix("@menu:") {
            let decoded = percent_decode(encoded_menu);
            if !decoded.is_empty() {
                state.menu_app = Some(decoded);
            }
            continue;
        }
        if let Some(rest) = record.strip_prefix('+') {
            let mut fields = rest.splitn(5, ':');
            let (Some(key), Some(visible), Some(minimized), Some(active), label_raw) = (
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
            ) else {
                continue;
            };
            let indicator = indicator_from_counts(visible, minimized, active);
            if indicator == DockIndicator::None || key.is_empty() {
                continue;
            }
            let label = label_raw
                .map(percent_decode)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| key.to_owned());
            let badge = AppBadgeKind::from_desktop(key, key, "", &label);
            state.dynamic.push(DynamicDockApp {
                key: key.to_owned(),
                label,
                badge,
                indicator,
            });
            continue;
        }
        let mut fields = record.split(':');
        let (Some(key), Some(visible), Some(minimized), Some(active)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Some(index) = builtin_slot(key) else {
            continue;
        };
        state.pinned[index] = indicator_from_counts(visible, minimized, active);
    }
    state
}

fn sync_glass(appearance: Appearance, config: DockConfig, visible: bool, radius: i32) {
    if !visible || appearance.reduced_transparency {
        send_ctl("dock-glass off");
    } else {
        let edge = match config.style {
            DockStyle::Floating => "floating",
            DockStyle::Docked => config.position.as_str(),
        };
        let radius = if radius > 0 {
            radius
        } else {
            config.metrics().radius_for_style(config.style)
        };
        let tone = match appearance.mode {
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        };
        send_ctl(&format!(
            "dock-glass {} {} {} {}",
            appearance.glass_intensity.min(100),
            radius,
            edge,
            tone
        ));
    }
}

fn placement_for(config: DockConfig, visible: bool, surface_size: (u32, u32)) -> LayerPlacement {
    let anchor = match config.position {
        DockPosition::Bottom => Anchor::BOTTOM,
        DockPosition::Left => Anchor::LEFT,
        DockPosition::Right => Anchor::RIGHT,
    };
    let edge = if config.auto_hide && !visible {
        0
    } else {
        config.edge_margin()
    };
    let margin = match config.position {
        DockPosition::Bottom => (0, 0, edge, 0),
        DockPosition::Left => (0, 0, 0, edge),
        DockPosition::Right => (0, edge, 0, 0),
    };
    let exclusive_zone = if config.auto_hide {
        0
    } else {
        config.metrics().thickness + 1
    };
    LayerPlacement {
        anchor,
        size: surface_size,
        exclusive_zone,
        margin,
    }
}

struct DockApp {
    appearance: Appearance,
    config: DockConfig,
    locale: String,
    pinned_labels: [String; PINNED_SLOTS.len()],
    user_pins: Vec<PinnedApp>,
    trash_label: String,
    watch: DockWatchState,
    dynamic_icons: HashMap<String, Option<Arc<AppIconImage>>>,
    trash_full: bool,
    pointer: Option<usize>,
    magnifier: DockMagnifier,
    reveal_anim: SpringValue,
    bounce_slot: Option<usize>,
    bounce_elapsed: f32,
    pressed: Option<usize>,
    keyboard: bool,
    revealed: bool,
    hide_timer: f32,
    compositor_glass: bool,
    surface_size: Cell<(i32, i32)>,
    focus: FocusManager,
    layout: RefCell<DockLayout>,
    announced: Cell<bool>,
    last_glass: Cell<Option<GlassKey>>,
}

impl DockApp {
    fn new(appearance: Appearance, config: DockConfig, locale: &str, live: bool) -> Self {
        let messages = Messages::new(locale);
        let size = config.surface_size(
            PINNED_SLOTS.len() + usize::from(config.show_trash),
            usize::from(config.show_trash),
        );
        let mut magnifier = DockMagnifier::default();
        magnifier.set_enabled(config.magnification > 0);
        let compositor_glass =
            live && query_ctl("get-overlay-glass").is_some_and(|s| s.trim() == "true");
        let mut app = Self {
            appearance,
            config,
            locale: locale.to_owned(),
            pinned_labels: PINNED_SLOTS.map(|slot| messages.get(slot.label)),
            user_pins: Vec::new(),
            trash_label: messages.get("files-trash"),
            watch: DockWatchState::default(),
            dynamic_icons: HashMap::new(),
            trash_full: false,
            pointer: None,
            magnifier,
            reveal_anim: SpringValue::gentle(if config.auto_hide { 0.0 } else { 1.0 }),
            bounce_slot: None,
            bounce_elapsed: 0.0,
            pressed: None,
            keyboard: false,
            revealed: !config.auto_hide,
            hide_timer: 0.0,
            compositor_glass,
            surface_size: Cell::new((size.0 as i32, size.1 as i32)),
            focus: FocusManager::default(),
            layout: RefCell::new(DockLayout::default()),
            announced: Cell::new(false),
            last_glass: Cell::new(None),
        };
        app.rebuild_focus();
        app
    }

    fn slot_count(&self) -> usize {
        PINNED_SLOTS.len() + self.app_slots().count() + usize::from(self.config.show_trash)
    }

    fn separator_count(&self) -> usize {
        usize::from(self.unpinned_apps().next().is_some()) + usize::from(self.config.show_trash)
    }

    fn unpinned_apps(&self) -> impl Iterator<Item = &DynamicDockApp> {
        self.watch.dynamic.iter().filter(|app| {
            !self
                .user_pins
                .iter()
                .any(|pinned| pinned.pin.key == app.key)
        })
    }

    fn app_slots(&self) -> impl Iterator<Item = AppSlot<'_>> {
        let pinned = self.user_pins.iter().map(|pinned| {
            let key = &pinned.pin.key;
            let running = self.watch.dynamic.iter().find(|app| &app.key == key);
            let desktop = pinned.desktop.as_ref();
            AppSlot {
                key,
                label: desktop.map_or_else(
                    || running.map_or(key.as_str(), |app| app.label.as_str()),
                    |app| app.name.as_str(),
                ),
                badge: desktop.map_or_else(
                    || AppBadgeKind::from_desktop(key, key, "", key),
                    |app| app.badge,
                ),
                icon: desktop.and_then(|app| app.icon.as_deref()),
                desktop_id: Some(&pinned.pin.desktop_id),
                indicator: running.map_or(DockIndicator::None, |app| app.indicator),
                separate_before: false,
            }
        });
        pinned.chain(self.unpinned_apps().enumerate().map(|(index, app)| {
            AppSlot {
                key: &app.key,
                label: &app.label,
                badge: app.badge,
                icon: self
                    .dynamic_icons
                    .get(&app.key)
                    .and_then(|icon| icon.as_deref()),
                desktop_id: None,
                indicator: app.indicator,
                separate_before: index == 0,
            }
        }))
    }

    fn update_pins(&mut self, pins: Vec<pins::DockPin>) -> bool {
        if self.user_pins.iter().map(|app| &app.pin).eq(&pins) {
            return false;
        }
        self.user_pins = pins
            .into_iter()
            .map(|pin| PinnedApp {
                desktop: desktop_app_by_id(&pin.desktop_id, &self.locale),
                pin,
            })
            .collect();
        true
    }

    fn desired_surface_size(&self) -> (u32, u32) {
        self.config
            .surface_size(self.slot_count(), self.separator_count())
    }

    fn rebuild_focus(&mut self) {
        let mut focus = FocusManager::default();
        for i in 0..self.slot_count() {
            focus.register(WidgetId(i as u64), true);
        }
        self.focus = focus;
    }

    fn is_visible(&self) -> bool {
        !self.config.auto_hide || self.revealed || self.keyboard || self.reveal_anim.value() > 0.02
    }

    fn bounce_offset_px(&self) -> f32 {
        if self.bounce_slot.is_none() || self.appearance.reduced_motion {
            return 0.0;
        }
        let lift = dock_bounce_lift(f64::from(self.bounce_elapsed) * 1000.0).unwrap_or(0.0);
        (lift * f64::from(self.config.metrics().bounce_height())) as f32
    }

    fn indicator_for_slot(&self, index: usize) -> Option<DockIndicator> {
        if index < PINNED_SLOTS.len() {
            PINNED_SLOTS[index].app.map(|_| self.watch.pinned[index])
        } else {
            self.app_slots()
                .nth(index - PINNED_SLOTS.len())
                .map(|app| app.indicator)
        }
    }

    fn push_glass(&self, radius: i32) {
        let slide_settled = !self.config.auto_hide || self.reveal_anim.value() >= 0.96;
        let visible = self.is_visible() && slide_settled && !self.appearance.reduced_transparency;
        let dark = matches!(self.appearance.mode, ThemeMode::Dark);
        let key = if visible {
            Some((
                self.appearance.glass_intensity.min(100),
                radius,
                self.config.style,
                self.config.position,
                dark,
            ))
        } else {
            None
        };
        if self.last_glass.get() != key {
            self.last_glass.set(key);
            sync_glass(self.appearance, self.config, visible, radius);
        }
    }

    fn item_at(&self, x: i32, y: i32) -> Option<usize> {
        self.layout
            .borrow()
            .items
            .iter()
            .position(|item| item.contains(x, y))
    }

    fn activate(&mut self, index: usize) -> bool {
        if self.keyboard {
            send_ctl("unfocus-dock");
        }
        let should_bounce = !self.appearance.reduced_motion
            && self.indicator_for_slot(index) == Some(DockIndicator::None);
        if should_bounce {
            self.bounce_slot = Some(index);
            self.bounce_elapsed = 0.0;
        }
        if index < PINNED_SLOTS.len() {
            match PINNED_SLOTS[index].app {
                Some(app) => {
                    send_ctl(&format!("activate-dock {app}"));
                }
                None => {
                    send_ctl("launcher");
                }
            }
            return should_bounce;
        }
        let dyn_idx = index - PINNED_SLOTS.len();
        if let Some(app) = self.app_slots().nth(dyn_idx) {
            activate_app(app.key, app.desktop_id, &self.locale);
            return should_bounce;
        }
        if self.trash_slot() == Some(index) {
            spawn_app("astra-files", &["--trash"]);
        }
        false
    }

    fn trash_slot(&self) -> Option<usize> {
        self.config.show_trash.then(|| self.slot_count() - 1)
    }

    fn slot_for_menu_app(&self, key: &str) -> Option<usize> {
        if key == APPS_MENU_TARGET {
            return Some(0);
        }
        if key == TRASH_MENU_TARGET {
            return self.trash_slot();
        }
        if let Some(idx) = builtin_slot(key) {
            return Some(idx);
        }
        self.app_slots()
            .position(|slot| slot.key == key)
            .map(|pos| PINNED_SLOTS.len() + pos)
    }

    fn open_context(&mut self, index: usize) -> Action {
        let Some((app, indicator, desktop_id)) = (if self.trash_slot() == Some(index) {
            Some((TRASH_MENU_TARGET, DockIndicator::None, None))
        } else if let Some(pinned) = PINNED_SLOTS.get(index) {
            Some((
                pinned.app.unwrap_or(APPS_MENU_TARGET),
                self.watch.pinned[index],
                None,
            ))
        } else {
            self.app_slots()
                .nth(index - PINNED_SLOTS.len())
                .map(|app| (app.key, app.indicator, app.desktop_id))
        }) else {
            return Action::Ignore;
        };
        let Some(origin) = query_ctl("dock-origin") else {
            return Action::Ignore;
        };
        let Some((x, y)) = origin
            .split_whitespace()
            .next()
            .and_then(|x| x.parse::<i32>().ok())
            .zip(
                origin
                    .split_whitespace()
                    .nth(1)
                    .and_then(|y| y.parse::<i32>().ok()),
            )
        else {
            return Action::Ignore;
        };
        let layout = self.layout.borrow();
        let Some(slot) = layout.items.get(index) else {
            return Action::Ignore;
        };
        let icon = layout.icon_rects.get(index).copied().unwrap_or(*slot);
        let dock = layout.bounds;
        let (side, anchor) = match self.config.position {
            DockPosition::Bottom => (
                "above",
                Rect(x + icon.0, y + dock.1.min(icon.1), icon.2, dock.3),
            ),
            DockPosition::Left => (
                "right",
                Rect(
                    x + dock.0,
                    y + icon.1,
                    (dock.0 + dock.2).max(icon.0 + icon.2) - dock.0,
                    icon.3,
                ),
            ),
            DockPosition::Right => (
                "left",
                Rect(x + dock.0.min(icon.0), y + icon.1, dock.2, icon.3),
            ),
        };
        if self.keyboard {
            send_ctl("unfocus-dock");
        }
        let state = match indicator {
            DockIndicator::None => "closed",
            DockIndicator::Minimized => "minimized",
            DockIndicator::Running | DockIndicator::Focused => "visible",
        };
        let desktop_arg = desktop_id.unwrap_or("-");
        let ctl = format!(
            "dock-menu\t{app}\t{side}\t{}\t{}\t{}\t{}\t{state}\t{desktop_arg}",
            anchor.0, anchor.1, anchor.2, anchor.3
        );
        if !send_ctl(&ctl) {
            spawn_app(
                "astra-shell",
                &[
                    "--dock-menu",
                    app,
                    side,
                    &anchor.0.to_string(),
                    &anchor.1.to_string(),
                    &anchor.2.to_string(),
                    &anchor.3.to_string(),
                    state,
                    desktop_arg,
                ],
            );
        }
        self.pointer = None;
        self.magnifier.reset();
        self.pressed = None;
        Action::Redraw
    }

    fn trigger_strip(&self) -> Rect {
        let (w, h) = self.surface_size.get();
        match self.config.position {
            DockPosition::Bottom => Rect(0, (h - TRIGGER_STRIP_PX).max(0), w, TRIGGER_STRIP_PX),
            DockPosition::Left => Rect(0, 0, TRIGGER_STRIP_PX, h),
            DockPosition::Right => Rect((w - TRIGGER_STRIP_PX).max(0), 0, TRIGGER_STRIP_PX, h),
        }
    }
}

impl App for DockApp {
    type Message = DockMessage;

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(w, h) => {
                self.surface_size.set((w, h));
            }
            Event::AppearanceChanged(appearance) => {
                self.appearance = appearance;
                self.push_glass(self.layout.borrow().radius);
            }
            Event::Message(DockMessage::Config(next, pins)) => {
                let pins_changed = self.update_pins(pins);
                if self.config == next && !pins_changed {
                    return Action::Ignore;
                }
                let slots_changed = pins_changed || self.config.show_trash != next.show_trash;
                let auto_hide_changed = self.config.auto_hide != next.auto_hide;
                self.config = next;
                if slots_changed {
                    self.pointer = None;
                    self.magnifier.reset();
                    self.pressed = None;
                    self.rebuild_focus();
                }
                self.magnifier.set_enabled(next.magnification > 0);
                if !next.auto_hide {
                    self.revealed = true;
                    self.reveal_anim.snap(1.0);
                    self.hide_timer = 0.0;
                } else if auto_hide_changed {
                    self.revealed = false;
                    self.reveal_anim.snap(0.0);
                    self.hide_timer = 0.0;
                    self.pointer = None;
                    self.magnifier.reset();
                    self.pressed = None;
                }
                self.push_glass(next.metrics().radius_for_style(next.style));
            }
            Event::Message(DockMessage::State(next)) if self.watch != next => {
                let apps_changed = !self
                    .watch
                    .dynamic
                    .iter()
                    .map(|app| &app.key)
                    .eq(next.dynamic.iter().map(|app| &app.key));
                for app in &next.dynamic {
                    self.dynamic_icons
                        .entry(app.key.clone())
                        .or_insert_with(|| load_app_icon_by_id(&app.key));
                }
                self.watch = next;
                if let Some(slot) = self.bounce_slot
                    && self.indicator_for_slot(slot) != Some(DockIndicator::None)
                {
                    self.bounce_slot = None;
                    self.bounce_elapsed = 0.0;
                }
                if apps_changed {
                    self.pointer = None;
                    self.pressed = None;
                    self.rebuild_focus();
                }
            }
            Event::Message(DockMessage::Trash(full)) if self.trash_full != full => {
                self.trash_full = full
            }
            Event::Focus(keyboard) => {
                self.keyboard = keyboard;
                if keyboard {
                    self.revealed = true;
                    self.reveal_anim
                        .set_target(1.0, self.appearance.reduced_motion);
                    self.hide_timer = 0.0;
                    let restore_trash = query_ctl("take-dock-trash-focus")
                        .is_some_and(|reply| reply.trim() == "trash");
                    let slot = if restore_trash {
                        self.trash_slot()
                    } else {
                        None
                    };
                    self.focus.focus(WidgetId(slot.unwrap_or(0) as u64));
                    self.push_glass(self.layout.borrow().radius);
                    if self.reveal_anim.is_active() {
                        return Action::Animate;
                    }
                } else if self.config.auto_hide && self.pointer.is_none() {
                    self.hide_timer = HIDE_GRACE_SECS;
                    return Action::Animate;
                }
            }
            Event::Key(key, mods)
                if self.keyboard
                    && (key.keysym == Keysym::Menu
                        || (key.keysym == Keysym::F10 && mods.shift)) =>
            {
                if let Some(id) = self.focus.current() {
                    return self.open_context(id.0 as usize);
                }
                return Action::Ignore;
            }
            Event::Key(key, mods) if self.keyboard => match key.keysym {
                Keysym::Escape => {
                    send_ctl("unfocus-dock");
                }
                Keysym::Left | Keysym::Up | Keysym::ISO_Left_Tab => {
                    self.focus.tab_prev();
                }
                Keysym::Tab if mods.shift => {
                    self.focus.tab_prev();
                }
                Keysym::Right | Keysym::Down | Keysym::Tab => {
                    self.focus.tab_next();
                }
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    if let Some(id) = self.focus.current()
                        && self.activate(id.0 as usize)
                    {
                        return Action::Animate;
                    }
                }
                _ => return Action::Ignore,
            },
            Event::Pointer(Pointer::Move, x, y) => {
                if self.config.auto_hide {
                    self.hide_timer = 0.0;
                    if !self.revealed {
                        self.revealed = true;
                        self.reveal_anim
                            .set_target(1.0, self.appearance.reduced_motion);
                        self.push_glass(self.config.metrics().radius);
                        return if self.reveal_anim.is_active() {
                            Action::Animate
                        } else {
                            Action::Redraw
                        };
                    }
                }
                let hovered = self.item_at(x, y);
                let axis = if self.config.position.is_vertical() {
                    f64::from(y)
                } else {
                    f64::from(x)
                };
                let in_dock = hovered.is_some() || self.layout.borrow().bounds.contains(x, y);
                if self.config.magnification > 0 {
                    let changed = if in_dock {
                        self.magnifier.track(axis)
                    } else {
                        self.magnifier.leave()
                    };
                    if self.appearance.reduced_motion {
                        self.magnifier.snap_to_target();
                    }
                    if self.pointer != hovered || changed || self.magnifier.is_moving() {
                        self.pointer = hovered;
                        return if self.magnifier.is_moving() {
                            Action::Animate
                        } else {
                            Action::Redraw
                        };
                    }
                    return Action::Ignore;
                }
                if self.pointer == hovered {
                    return Action::Ignore;
                }
                self.pointer = hovered;
            }
            Event::Pointer(Pointer::Leave, ..) => {
                self.pointer = None;
                if self.config.magnification > 0 {
                    self.magnifier.leave();
                    if self.appearance.reduced_motion {
                        self.magnifier.snap_to_target();
                    }
                }
                if self.config.auto_hide && self.revealed && !self.keyboard {
                    self.hide_timer = HIDE_GRACE_SECS;
                    return Action::Animate;
                }
                if self.magnifier.is_moving() {
                    return Action::Animate;
                }
            }
            Event::Pointer(Pointer::SecondaryPress, x, y) => {
                if let Some(index) = self.item_at(x, y) {
                    return self.open_context(index);
                }
                return Action::Ignore;
            }
            Event::Pointer(Pointer::Press, x, y) => {
                if self.config.auto_hide && !self.revealed {
                    self.revealed = true;
                    self.reveal_anim
                        .set_target(1.0, self.appearance.reduced_motion);
                    self.hide_timer = 0.0;
                    self.push_glass(self.config.metrics().radius);
                    return if self.reveal_anim.is_active() {
                        Action::Animate
                    } else {
                        Action::Redraw
                    };
                }
                self.pressed = self.item_at(x, y);
                self.pointer = self.pressed;
            }
            Event::Pointer(Pointer::Release, x, y) => {
                let target = self.item_at(x, y);
                self.pointer = target;
                if let Some(index) = self.pressed.take()
                    && target == Some(index)
                    && self.activate(index)
                {
                    return Action::Animate;
                }
            }
            Event::Tick(dt) => {
                let mut animating = false;
                let mut redrawn = false;
                if self.magnifier.is_moving() {
                    if self.appearance.reduced_motion {
                        self.magnifier.snap_to_target();
                    } else {
                        self.magnifier.advance(dt);
                        if self.magnifier.is_moving() {
                            animating = true;
                        }
                    }
                    redrawn = true;
                }
                if self.reveal_anim.is_active() {
                    if self.appearance.reduced_motion {
                        self.reveal_anim.snap(self.reveal_anim.target());
                    } else if self.reveal_anim.advance(dt) {
                        animating = true;
                    }
                    redrawn = true;
                }
                if self.bounce_slot.is_some() {
                    if self.appearance.reduced_motion {
                        self.bounce_slot = None;
                        self.bounce_elapsed = 0.0;
                    } else {
                        self.bounce_elapsed += dt.clamp(0.0, 0.05);
                        if f64::from(self.bounce_elapsed) * 1000.0 >= DOCK_BOUNCE_TOTAL_MS {
                            self.bounce_slot = None;
                            self.bounce_elapsed = 0.0;
                        } else {
                            animating = true;
                        }
                    }
                    redrawn = true;
                }
                if self.config.auto_hide && self.revealed && !self.keyboard && self.hide_timer > 0.0
                {
                    self.hide_timer = (self.hide_timer - dt).max(0.0);
                    if self.hide_timer <= 0.0 {
                        self.revealed = false;
                        self.reveal_anim
                            .set_target(0.0, self.appearance.reduced_motion);
                        self.pointer = None;
                        self.magnifier.reset();
                        self.pressed = None;
                        self.push_glass(0);
                        return if self.reveal_anim.is_active() {
                            Action::Animate
                        } else {
                            Action::Redraw
                        };
                    }
                    animating = true;
                }
                if animating {
                    return Action::Animate;
                }
                if redrawn {
                    return Action::Redraw;
                }
                return Action::Ignore;
            }
            _ => return Action::Ignore,
        }
        Action::Redraw
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let (width, height) = canvas.logical_size();
        self.surface_size.set((width, height));
        if !self.is_visible() {
            *self.layout.borrow_mut() = DockLayout::default();
            self.push_glass(0);
            if !self.announced.replace(true) {
                println!("AstraOS Dock ready");
            }
            return;
        }
        let mut items: Vec<DockItem<'_>> = Vec::with_capacity(self.slot_count());
        let mut idx = 0usize;

        for (i, slot) in PINNED_SLOTS.iter().enumerate() {
            let hovered = self.pointer == Some(idx);
            items.push(DockItem {
                id: WidgetId(idx as u64),
                name: &self.pinned_labels[i],
                icon: slot.icon,
                badge: None,
                icon_image: None,
                indicator: self.watch.pinned[i],
                separate_before: false,
                state: ControlState {
                    hovered,
                    pressed: hovered && self.pressed == Some(idx),
                    focused: self.keyboard && self.focus.is_focused(WidgetId(idx as u64)),
                    ..ControlState::default()
                },
            });
            idx += 1;
        }

        for app in self.app_slots() {
            let hovered = self.pointer == Some(idx);
            items.push(DockItem {
                id: WidgetId(idx as u64),
                name: app.label,
                icon: UiIcon::Apps,
                badge: Some(app.badge),
                icon_image: app.icon,
                indicator: app.indicator,
                separate_before: app.separate_before,
                state: ControlState {
                    hovered,
                    pressed: hovered && self.pressed == Some(idx),
                    focused: self.keyboard && self.focus.is_focused(WidgetId(idx as u64)),
                    ..ControlState::default()
                },
            });
            idx += 1;
        }

        if self.config.show_trash {
            let hovered = self.pointer == Some(idx);
            items.push(DockItem {
                id: WidgetId(idx as u64),
                name: &self.trash_label,
                icon: if self.trash_full {
                    UiIcon::TrashFull
                } else {
                    UiIcon::Trash
                },
                badge: None,
                icon_image: None,
                indicator: DockIndicator::None,
                separate_before: true,
                state: ControlState {
                    hovered,
                    pressed: hovered && self.pressed == Some(idx),
                    focused: self.keyboard && self.focus.is_focused(WidgetId(idx as u64)),
                    ..ControlState::default()
                },
            });
        }

        let mut a11y = A11yTree::default();
        let slide_offset = if self.config.auto_hide {
            let hidden_frac = (1.0 - self.reveal_anim.value()).clamp(0.0, 1.0);
            hidden_frac * (self.config.metrics().thickness + self.config.edge_margin() + 4) as f32
        } else {
            0.0
        };
        let mag_amount = self.magnifier.amount() as f32;
        let pointer_axis = (mag_amount > 0.001).then_some(self.magnifier.focus() as f32);
        let menu_open_slot = self
            .watch
            .menu_app
            .as_deref()
            .and_then(|key| self.slot_for_menu_app(key));
        let layout = draw_dock_with_motion(
            canvas,
            &mut a11y,
            Rect(0, 0, width, height),
            &items,
            self.appearance,
            self.config,
            DockMotion {
                pointer_axis,
                strength: mag_amount,
                bounce_slot: self.bounce_slot,
                bounce_px: self.bounce_offset_px(),
                slide_offset,
                compositor_glass: self.compositor_glass && !self.appearance.reduced_transparency,
                menu_open_slot,
            },
        );
        *self.layout.borrow_mut() = layout;
        self.push_glass(self.layout.borrow().radius);
        if !self.announced.replace(true) {
            println!("AstraOS Dock ready");
        }
    }

    fn input_region(&self) -> Option<Rect> {
        if self.is_visible() {
            Some(self.layout.borrow().bounds)
        } else {
            Some(self.trigger_strip())
        }
    }

    fn layer_placement(&self) -> Option<LayerPlacement> {
        let size = self.desired_surface_size();
        let mut placement = placement_for(self.config, self.is_visible(), size);
        if !self.config.auto_hide {
            let bounds = self.layout.borrow().bounds;
            let drawn = if self.config.position.is_vertical() {
                bounds.2
            } else {
                bounds.3
            };
            if drawn > 0 && drawn < self.config.metrics().thickness {
                placement.exclusive_zone = drawn + 1;
            }
        }
        Some(placement)
    }
}

pub(super) fn run_dock(
    appearance: Appearance,
    locale: &str,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let config = DockConfig::current();
    let live = snapshot.is_none();
    let mut app = DockApp::new(appearance, config, locale, live);
    if app.update_pins(pins::current()) {
        app.rebuild_focus();
    }
    let files = astra_files::trash_root().join("files");
    app.trash_full = astra_files::trash_has_items(&files);
    let (tx, rx) = channel::channel();
    if let Some(path) = snapshot {
        app.watch =
            parse_dock_state("files:1:0:0 terminal:0:1:0 settings:0:0:0 +studio:1:0:1:Studio");
        app.pointer = Some(4);
        app.revealed = true;
        app.reveal_anim.snap(1.0);
        let (w, h) = app.desired_surface_size();
        if app.config.magnification > 0 {
            app.magnifier.track(f64::from(w) * 0.5);
            app.magnifier.snap_to_target();
        }
        let result = render_offscreen(w as i32, h as i32, 1, |canvas| {
            super::draw_astra_wallpaper(canvas, w as i32, h as i32);
            app.draw(canvas);
        })
        .and_then(|surface| surface.save_png(&path));
        if let Err(error) = result {
            eprintln!("astra-shell dock snapshot: {error}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }
    let trash_events = tx.clone();
    std::thread::spawn(move || {
        if let Err(error) = trash::watch(&files, |full| {
            trash_events.send(DockMessage::Trash(full)).is_ok()
        }) {
            eprintln!("AstraOS Dock trash watch: {error}");
        }
    });
    let config_events = tx.clone();
    std::thread::spawn(move || {
        if let Err(error) =
            config::watch(|next, pins| config_events.send(DockMessage::Config(next, pins)).is_ok())
        {
            eprintln!("AstraOS Dock config watch: {error}");
        }
    });
    if let Some(path) = std::env::var_os("ASTRA_COMPOSITOR_CTL") {
        std::thread::spawn(move || {
            loop {
                if let Ok(mut socket) = UnixStream::connect(&path)
                    && writeln!(socket, "watch-dock").is_ok()
                {
                    for line in BufReader::new(socket).lines().map_while(Result::ok) {
                        if tx
                            .send(DockMessage::State(parse_dock_state(&line)))
                            .is_err()
                        {
                            return;
                        }
                    }
                }
                if tx
                    .send(DockMessage::State(DockWatchState::default()))
                    .is_err()
                {
                    return;
                }
                std::thread::sleep(Duration::from_millis(350));
            }
        });
    }
    let placement = placement_for(config, app.is_visible(), app.desired_surface_size());
    app.push_glass(config.metrics().radius_for_style(config.style));
    let result = run_layer(
        LayerOptions {
            namespace: "astra-dock",
            layer: Layer::Top,
            anchor: placement.anchor,
            size: placement.size,
            exclusive_zone: placement.exclusive_zone,
            margin: placement.margin,
            keyboard: KeyboardInteractivity::OnDemand,
            transparent: true,
        },
        app,
        rx,
    );
    if let Err(error) = result {
        eprintln!("astra-shell dock: {error}");
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinguishes_focused_running_minimized_and_dynamic_apps() {
        let state = parse_dock_state(
            "files:2:0:1 terminal:0:1:0 settings:1:1:0 +studio:1:0:0:Studio +org.astraos.about:0:1:0:About%20AstraOS",
        );
        assert_eq!(
            state.pinned,
            [
                DockIndicator::None,
                DockIndicator::Focused,
                DockIndicator::Minimized,
                DockIndicator::Running,
            ]
        );
        assert_eq!(state.dynamic.len(), 2);
        assert_eq!(state.dynamic[0].key, "studio");
        assert_eq!(state.dynamic[0].label, "Studio");
        assert_eq!(state.dynamic[0].badge, AppBadgeKind::Graphics);
        assert_eq!(state.dynamic[0].indicator, DockIndicator::Running);

        assert_eq!(state.dynamic[1].key, "org.astraos.about");
        assert_eq!(state.dynamic[1].label, "About AstraOS");
        assert_eq!(state.dynamic[1].indicator, DockIndicator::Minimized);
    }

    #[test]
    fn a_user_pin_stays_in_the_favorites_group_with_or_without_a_window() {
        let mut app = DockApp::new(Appearance::default(), DockConfig::default(), "en", false);
        app.user_pins.push(PinnedApp {
            pin: pins::DockPin {
                key: "studio".into(),
                desktop_id: "studio.desktop".into(),
            },
            desktop: None,
        });
        app.watch = parse_dock_state("+studio:0:1:0:Studio +browser:1:0:1:Browser");
        let slots: Vec<_> = app.app_slots().collect();
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].key, "studio");
        assert_eq!(slots[0].indicator, DockIndicator::Minimized);
        assert!(!slots[0].separate_before);
        assert!(slots[1].separate_before);
        app.watch = DockWatchState::default();
        let pin = app.app_slots().next().unwrap();
        assert_eq!(pin.desktop_id, Some("studio.desktop"));
        assert_eq!(pin.indicator, DockIndicator::None);
    }

    #[test]
    fn auto_hide_placement_reserves_zero_zone_and_flushes_trigger_margin() {
        let cfg = DockConfig {
            auto_hide: true,
            style: DockStyle::Floating,
            position: DockPosition::Bottom,
            ..DockConfig::default()
        };
        let hidden = placement_for(cfg, false, cfg.surface_size(5, 1));
        assert_eq!(hidden.exclusive_zone, 0);
        assert_eq!(hidden.margin, (0, 0, 0, 0));

        let shown = placement_for(cfg, true, cfg.surface_size(5, 1));
        assert_eq!(shown.exclusive_zone, 0);
        assert_eq!(shown.margin, (0, 0, 5, 0));
    }

    #[test]
    fn launch_bounce_arcs_and_respects_reduced_motion() {
        let mut app = DockApp::new(Appearance::default(), DockConfig::default(), "en", false);
        assert_eq!(app.bounce_offset_px(), 0.0);
        let peak_px = app.config.metrics().bounce_height() as f32;
        app.bounce_slot = Some(1);
        app.bounce_elapsed = 0.300;
        assert!((app.bounce_offset_px() - peak_px).abs() < 0.25);
        app.bounce_elapsed = 0.485;
        let mid_fall = app.bounce_offset_px();
        assert!(mid_fall > 0.0 && mid_fall < peak_px);
        app.appearance.reduced_motion = true;
        assert_eq!(app.bounce_offset_px(), 0.0);
    }

    #[test]
    fn dock_state_parses_open_menu_target_and_resolves_slot() {
        let mut app = DockApp::new(Appearance::default(), DockConfig::default(), "en", false);
        app.watch = parse_dock_state("files:1:0:1 @menu:apps");
        assert_eq!(app.watch.menu_app.as_deref(), Some("apps"));
        assert_eq!(app.slot_for_menu_app("apps"), Some(0));
        assert_eq!(app.slot_for_menu_app("files"), Some(1));
        assert_eq!(app.slot_for_menu_app(TRASH_MENU_TARGET), app.trash_slot());
    }
}
