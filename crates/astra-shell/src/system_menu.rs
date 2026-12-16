use std::{cell::RefCell, path::PathBuf, process::ExitCode};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Anchor, App, AppIconImage, Appearance, ButtonSpec, ButtonVariant, Canvas,
    ControlSize, ControlState, Event, Face, Keysym, LauncherView, MenuItem, MenuPlacement,
    MenuState, Metrics, PANEL_HEIGHT, PANEL_POPOVER_MARGIN, Pointer, Rect, Theme, WidgetId,
    WindowControlsLayout, WindowControlsSpec, WindowOptions, astraos_brand_icon, channel,
    draw_button, draw_dock_menu_with_glass, draw_panel_menu_with_glass, draw_settings_card,
    draw_settings_divider, draw_window_controls, render_offscreen, run, run_layer,
};

use crate::{
    centers::{OverlayGlass, popup_layer_options},
    dock::{self, pins},
    launcher,
    sys::{
        SystemInfo, desktop_app_by_id, dock_desktop_id, power_action, probe_system_info, query_ctl,
        send_ctl, spawn_app,
    },
};

const MENU_ABOUT: u32 = 1;
const MENU_SETTINGS: u32 = 2;
const MENU_LOCK: u32 = 3;
const MENU_SLEEP: u32 = 4;
const MENU_RESTART: u32 = 5;
const MENU_SHUTDOWN: u32 = 6;
const MENU_LOGOUT: u32 = 7;
const MENU_UPDATES: u32 = 8;
const DOCK_OPEN: u32 = 21;
const DOCK_NEW: u32 = 22;
const DOCK_CLOSE: u32 = 23;
const DOCK_PIN: u32 = 24;
const DOCK_MINIMIZE: u32 = 25;
const DOCK_EMPTY_TRASH: u32 = 26;
const DOCK_SHOW_ALL: u32 = 27;
const DOCK_HIDE: u32 = 28;
const DOCK_SETTINGS: u32 = 29;
const DOCK_VIEW_GRID: u32 = 30;
const DOCK_VIEW_LIST: u32 = 31;
const DOCK_WINDOW_BASE: u32 = 100;
const TRAY_BACK_ID: u32 = u32::MAX;
const TRAY_ITEM_BASE: u32 = 1000;

struct TrayMenuState {
    service: String,
    menu_path: String,
    anchor_x: i32,
    back_label: String,
    nodes: Vec<crate::tray::DbusMenuNode>,
    stack: Vec<Vec<crate::tray::DbusMenuNode>>,
}

impl TrayMenuState {
    fn build_items(&self) -> Vec<MenuItem> {
        let mut items = Vec::new();
        if !self.stack.is_empty() {
            items.push(MenuItem {
                id: TRAY_BACK_ID,
                label: self.back_label.clone(),
                shortcut: None,
                icon: None,
                checked: false,
                disabled: false,
                separator_before: false,
            });
        }
        let mut pending_sep = !items.is_empty();
        for (idx, node) in self.nodes.iter().enumerate() {
            if !node.visible {
                continue;
            }
            if node.is_separator {
                pending_sep = !items.is_empty();
                continue;
            }
            items.push(MenuItem {
                id: TRAY_ITEM_BASE + idx as u32,
                label: node.label.clone(),
                shortcut: node.has_submenu.then(|| "›".to_owned()),
                icon: None,
                checked: node.checked,
                disabled: !node.enabled,
                separator_before: pending_sep,
            });
            pending_sep = false;
        }
        items
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct DockWindowEntry {
    id: u64,
    visible: bool,
    focused: bool,
    title: String,
}

fn parse_dock_windows(raw: &str) -> Vec<DockWindowEntry> {
    let mut windows = Vec::new();
    for line in raw.lines() {
        let mut fields = line.splitn(4, '\t');
        let (Some(id), Some(state), Some(focused), Some(title)) =
            (fields.next(), fields.next(), fields.next(), fields.next())
        else {
            continue;
        };
        let Ok(id) = id.parse::<u64>() else {
            continue;
        };
        let clean = title.trim();
        if id == 0 || clean.is_empty() {
            continue;
        }
        windows.push(DockWindowEntry {
            id,
            visible: state == "visible",
            focused: focused == "1",
            title: clean.to_owned(),
        });
        if windows.len() >= 8 {
            break;
        }
    }
    windows
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DockWindows {
    Closed,
    Visible,
    Minimized,
}

enum DockMenuKind {
    Apps,
    App(DockWindows),
    Trash { full: bool },
}

pub struct DockMenu {
    pub app: String,
    pub anchor: Rect,
    pub placement: MenuPlacement,
    kind: DockMenuKind,
    desktop_id: Option<String>,
    windows_list: Vec<DockWindowEntry>,
}

struct DockMenuActions {
    app: String,
    locale: String,
    placement: MenuPlacement,
    pin: Option<(pins::DockPin, bool)>,
    windows: Vec<DockWindowEntry>,
    new_window_desktop_id: Option<String>,
}

impl DockMenu {
    pub fn parse(args: &[String]) -> Result<(Self, usize), String> {
        let [app, side, x, y, width, height, state, rest @ ..] = args else {
            return Err("expected --dock-menu APP SIDE X Y W H STATE".into());
        };
        let placement = match side.as_str() {
            "above" => MenuPlacement::Above,
            "left" => MenuPlacement::Left,
            "right" => MenuPlacement::Right,
            _ => return Err("invalid dock menu side".into()),
        };
        let number = |value: &str| value.parse().map_err(|_| "invalid dock menu anchor");
        let (desktop_id, consumed) = match rest.first() {
            Some(arg) if !arg.starts_with("--") => {
                let id = (arg != "-" && !arg.is_empty()).then(|| arg.clone());
                (id, 8)
            }
            _ => (None, 7),
        };
        Ok((
            Self {
                app: app.to_owned(),
                anchor: Rect(number(x)?, number(y)?, number(width)?, number(height)?),
                placement,
                kind: if app == dock::TRASH_MENU_TARGET {
                    DockMenuKind::Trash {
                        full: state == "full",
                    }
                } else if app == dock::APPS_MENU_TARGET {
                    DockMenuKind::Apps
                } else {
                    DockMenuKind::App(match state.as_str() {
                        "visible" | "yes" => DockWindows::Visible,
                        "minimized" => DockWindows::Minimized,
                        _ => DockWindows::Closed,
                    })
                },
                desktop_id,
                windows_list: Vec::new(),
            },
            consumed,
        ))
    }

    fn pin_action(&self, locale: &str) -> Option<(pins::DockPin, bool)> {
        if matches!(self.kind, DockMenuKind::Apps | DockMenuKind::Trash { .. })
            || dock::is_builtin(&self.app)
        {
            return None;
        }
        if let Some(pin) = pins::current().into_iter().find(|pin| pin.key == self.app) {
            return Some((pin, true));
        }
        let desktop_id = self
            .desktop_id
            .clone()
            .or_else(|| dock_desktop_id(&self.app, locale))?;
        Some((
            pins::DockPin {
                key: self.app.clone(),
                desktop_id,
            },
            false,
        ))
    }

    fn resolved_desktop_id(&self, pin: Option<&(pins::DockPin, bool)>, locale: &str) -> Option<String> {
        self.desktop_id
            .clone()
            .or_else(|| pin.map(|(p, _)| p.desktop_id.clone()))
            .or_else(|| dock_desktop_id(&self.app, locale))
    }

    fn items(
        &self,
        messages: &Messages,
        pinned: Option<bool>,
        can_new_window: bool,
        apps_view: LauncherView,
    ) -> Vec<MenuItem> {
        let item = |id, key, separator_before| MenuItem {
            id,
            label: messages.get(key),
            shortcut: None,
            icon: None,
            checked: false,
            disabled: false,
            separator_before,
        };
        let windows = match self.kind {
            DockMenuKind::Apps => {
                return vec![
                    item(DOCK_OPEN, "shell-dock-open-apps", false),
                    MenuItem {
                        checked: apps_view == LauncherView::Grid,
                        ..item(DOCK_VIEW_GRID, "shell-apps-view-grid", true)
                    },
                    MenuItem {
                        checked: apps_view == LauncherView::List,
                        ..item(DOCK_VIEW_LIST, "shell-apps-view-list", false)
                    },
                    item(DOCK_SETTINGS, "shell-dock-settings", true),
                ];
            }
            DockMenuKind::App(windows) => windows,
            DockMenuKind::Trash { full } => {
                return vec![
                    item(DOCK_OPEN, "shell-dock-open-trash", false),
                    MenuItem {
                        disabled: !full,
                        ..item(DOCK_EMPTY_TRASH, "shell-dock-empty-trash", false)
                    },
                ];
            }
        };

        let mut items = Vec::new();
        for (idx, win) in self.windows_list.iter().enumerate() {
            items.push(MenuItem {
                id: DOCK_WINDOW_BASE + idx as u32,
                label: win.title.clone(),
                shortcut: (!win.visible).then(|| messages.get("shell-dock-minimized-tag")),
                icon: None,
                checked: win.focused,
                disabled: false,
                separator_before: false,
            });
        }

        let has_window_rows = !self.windows_list.is_empty();
        if windows == DockWindows::Closed {
            items.push(item(DOCK_OPEN, "shell-dock-open", has_window_rows));
        } else {
            let mut first_action = true;
            let mut sep = || {
                let s = first_action && has_window_rows;
                first_action = false;
                s
            };
            if self.windows_list.len() > 1
                || (windows == DockWindows::Minimized && self.windows_list.is_empty())
            {
                items.push(item(DOCK_SHOW_ALL, "shell-dock-show-all", sep()));
            } else if windows == DockWindows::Minimized && self.windows_list.len() == 1 {
                items.push(item(DOCK_SHOW_ALL, "shell-dock-restore", sep()));
            }
            if can_new_window {
                items.push(item(DOCK_NEW, "shell-dock-new-window", sep()));
            }
            if windows == DockWindows::Visible {
                items.push(item(DOCK_HIDE, "shell-dock-hide", sep()));
            }
        }
        if let Some(pinned) = pinned {
            items.push(item(
                DOCK_PIN,
                if pinned {
                    "shell-dock-unpin"
                } else {
                    "shell-dock-pin"
                },
                true,
            ));
        }
        if windows != DockWindows::Closed {
            items.push(item(DOCK_CLOSE, "shell-dock-quit", true));
        }
        items
    }
}

fn menu_anchor() -> Rect {
    Rect(PANEL_POPOVER_MARGIN, PANEL_HEIGHT, 28, 1)
}

fn system_menu_items(messages: &Messages) -> Vec<MenuItem> {
    let pending_updates = astra_ui::UpdateCache::load().result.total_count();
    let updates_label = if pending_updates > 0 {
        let count_s = pending_updates.to_string();
        messages.get_with_args("shell-menu-updates-count", &[("count", &count_s)])
    } else {
        messages.get("shell-menu-updates")
    };
    // Compact text-only menu-bar grouping: About | Settings/Updates | Sleep/Restart/Shut Down | Lock/Log Out.
    vec![
        MenuItem {
            id: MENU_ABOUT,
            label: messages.get("shell-menu-about"),
            shortcut: None,
            icon: None,
            checked: false,
            disabled: false,
            separator_before: false,
        },
        MenuItem {
            id: MENU_SETTINGS,
            label: messages.get("shell-menu-settings"),
            shortcut: None,
            icon: None,
            checked: false,
            disabled: false,
            separator_before: true,
        },
        MenuItem {
            id: MENU_UPDATES,
            label: updates_label,
            shortcut: None,
            icon: None,
            checked: false,
            disabled: false,
            separator_before: false,
        },
        MenuItem {
            id: MENU_SLEEP,
            label: messages.get("shell-menu-sleep"),
            shortcut: None,
            icon: None,
            checked: false,
            disabled: false,
            separator_before: true,
        },
        MenuItem {
            id: MENU_RESTART,
            label: messages.get("shell-menu-restart"),
            shortcut: None,
            icon: None,
            checked: false,
            disabled: false,
            separator_before: false,
        },
        MenuItem {
            id: MENU_SHUTDOWN,
            label: messages.get("shell-menu-shutdown"),
            shortcut: None,
            icon: None,
            checked: false,
            disabled: false,
            separator_before: false,
        },
        MenuItem {
            id: MENU_LOCK,
            label: messages.get("shell-menu-lock"),
            shortcut: None,
            icon: None,
            checked: false,
            disabled: false,
            separator_before: true,
        },
        MenuItem {
            id: MENU_LOGOUT,
            label: messages.get("shell-menu-logout"),
            shortcut: None,
            icon: None,
            checked: false,
            disabled: false,
            separator_before: false,
        },
    ]
}

#[derive(Default, Clone)]
struct SystemMenuHits {
    bounds: Rect,
    rows: Vec<Rect>,
}

fn app_menu_items(key: &str, messages: &Messages) -> Vec<MenuItem> {
    let item = |id, label_key, separator_before| MenuItem {
        id,
        label: messages.get(label_key),
        shortcut: None,
        icon: None,
        checked: false,
        disabled: false,
        separator_before,
    };
    let mut items = Vec::new();
    if matches!(key, "files" | "terminal" | "settings") {
        items.push(item(DOCK_NEW, "shell-dock-new-window", false));
    }
    items.push(item(
        DOCK_MINIMIZE,
        "shell-dock-minimize",
        !items.is_empty(),
    ));
    items.push(item(DOCK_CLOSE, "shell-dock-close-windows", true));
    items
}

pub(super) struct SystemMenuApp {
    size: (i32, i32),
    appearance: Appearance,
    theme: Theme,
    menu: MenuState,
    dock_app: Option<DockMenuActions>,
    app_menu: Option<(String, i32)>,
    tray_menu: Option<TrayMenuState>,
    glass: OverlayGlass,
    hits: RefCell<SystemMenuHits>,
}

impl SystemMenuApp {
    pub(super) fn new(appearance: Appearance, locale: &str, instant: bool) -> Self {
        let messages = Messages::new(locale);
        let mut menu = MenuState::default();
        menu.open_at_settled(menu_anchor(), system_menu_items(&messages));
        Self::with_menu(appearance, menu, None, None, None, instant)
    }

    pub(super) fn new_app_menu(
        key: &str,
        anchor_x: i32,
        appearance: Appearance,
        locale: &str,
        instant: bool,
    ) -> Self {
        let messages = Messages::new(locale);
        let mut menu = MenuState::default();
        let anchor = Rect(anchor_x.max(PANEL_POPOVER_MARGIN), PANEL_HEIGHT, 40, 1);
        menu.open_at_settled(anchor, app_menu_items(key, &messages));
        Self::with_menu(
            appearance,
            menu,
            None,
            Some((key.to_owned(), anchor_x)),
            None,
            instant,
        )
    }

    pub(super) fn new_tray_menu(
        service: &str,
        menu_path: &str,
        anchor_x: i32,
        nodes: Vec<crate::tray::DbusMenuNode>,
        appearance: Appearance,
        locale: &str,
        instant: bool,
    ) -> Self {
        let messages = Messages::new(locale);
        let tray = TrayMenuState {
            service: service.to_owned(),
            menu_path: menu_path.to_owned(),
            anchor_x,
            back_label: messages.get("shell-tray-back"),
            nodes,
            stack: Vec::new(),
        };
        let mut menu = MenuState::default();
        let anchor = Rect(anchor_x.max(PANEL_POPOVER_MARGIN), PANEL_HEIGHT, 1, 1);
        menu.open_at_settled(anchor, tray.build_items());
        Self::with_menu(appearance, menu, None, None, Some(tray), instant)
    }

    fn with_menu(
        appearance: Appearance,
        mut menu: MenuState,
        dock_app: Option<DockMenuActions>,
        app_menu: Option<(String, i32)>,
        tray_menu: Option<TrayMenuState>,
        instant: bool,
    ) -> Self {
        menu.highlighted = None;
        let namespace = if dock_app.is_some() {
            "astra-dock-menu"
        } else {
            "astra-system-menu"
        };
        Self {
            size: (1280, 800),
            theme: Theme::for_mode(appearance.mode),
            appearance,
            menu,
            dock_app,
            app_menu,
            tray_menu,
            glass: OverlayGlass::new(namespace, !instant),
            hits: RefCell::new(SystemMenuHits::default()),
        }
    }

    fn namespace(&self) -> &'static str {
        if self.dock_app.is_some() {
            "astra-dock-menu"
        } else {
            "astra-system-menu"
        }
    }

    fn begin_close(&mut self) -> Action {
        self.glass.clear();
        self.menu.close();
        Action::Close
    }

    fn activate(&mut self, id: u32) -> Action {
        if let Some(tray) = &mut self.tray_menu {
            if id == TRAY_BACK_ID {
                if let Some(prev) = tray.stack.pop() {
                    tray.nodes = prev;
                    let anchor = self.menu.anchor;
                    self.menu.open_at_settled(anchor, tray.build_items());
                    self.menu.highlighted = None;
                    return Action::Redraw;
                }
                return Action::Ignore;
            }
            let Some(idx) = id.checked_sub(TRAY_ITEM_BASE).map(|v| v as usize) else {
                return Action::Ignore;
            };
            let Some(node) = tray.nodes.get(idx).cloned() else {
                return Action::Ignore;
            };
            if node.has_submenu {
                let children = if !node.children.is_empty() {
                    node.children
                } else {
                    crate::tray::fetch_dbusmenu_submenu(&tray.service, &tray.menu_path, node.id)
                        .unwrap_or_default()
                };
                if !children.is_empty() {
                    let prev = std::mem::replace(&mut tray.nodes, children);
                    tray.stack.push(prev);
                    let anchor = self.menu.anchor;
                    self.menu.open_at_settled(anchor, tray.build_items());
                    self.menu.highlighted = None;
                    return Action::Redraw;
                }
            }
            crate::tray::activate_dbusmenu_item(&tray.service, &tray.menu_path, node.id);
            return self.begin_close();
        }
        if let Some((key, _)) = &self.app_menu {
            let command = match id {
                DOCK_NEW => "new-dock",
                DOCK_MINIMIZE => "minimize-dock",
                DOCK_CLOSE => "close-dock",
                _ => return Action::Ignore,
            };
            send_ctl(&format!("{command} {key}"));
            return self.begin_close();
        }
        if let Some(actions) = &self.dock_app {
            match id {
                DOCK_OPEN if actions.app == dock::TRASH_MENU_TARGET => {
                    spawn_app("astra-files", &["--trash"]);
                }
                DOCK_EMPTY_TRASH if actions.app == dock::TRASH_MENU_TARGET => {
                    spawn_app("astra-files", &["--confirm-empty-trash"]);
                }
                DOCK_OPEN if actions.app == dock::APPS_MENU_TARGET => {
                    send_ctl("launcher");
                }
                DOCK_VIEW_GRID => {
                    launcher::set_saved_view(LauncherView::Grid);
                }
                DOCK_VIEW_LIST => {
                    launcher::set_saved_view(LauncherView::List);
                }
                DOCK_SETTINGS => {
                    spawn_app("astra-settings", &["--section", "dock"]);
                }
                DOCK_OPEN => dock::activate_app(
                    &actions.app,
                    actions
                        .pin
                        .as_ref()
                        .filter(|(_, pinned)| *pinned)
                        .map(|(pin, _)| pin.desktop_id.as_str()),
                    &actions.locale,
                ),
                DOCK_NEW if !dock::is_builtin(&actions.app) => {
                    if let Some(desktop_id) = &actions.new_window_desktop_id
                        && let Some(entry) = desktop_app_by_id(desktop_id, &actions.locale)
                    {
                        entry.launch();
                    }
                }
                DOCK_NEW | DOCK_CLOSE | DOCK_MINIMIZE | DOCK_SHOW_ALL | DOCK_HIDE => {
                    let command = match id {
                        DOCK_NEW => "new-dock",
                        DOCK_CLOSE => "close-dock",
                        DOCK_SHOW_ALL => "show-all-dock",
                        DOCK_HIDE => "hide-dock",
                        _ => "minimize-dock",
                    };
                    send_ctl(&format!("{command} {}", actions.app));
                }
                DOCK_PIN => {
                    if let Some((pin, pinned)) = &actions.pin
                        && let Err(error) = pins::set(pin, !pinned)
                    {
                        eprintln!("AstraOS Dock could not save the pin: {error}");
                    }
                }
                id if id >= DOCK_WINDOW_BASE => {
                    if let Some(win) = actions.windows.get((id - DOCK_WINDOW_BASE) as usize) {
                        send_ctl(&format!("focus-dock-window {}", win.id));
                    } else {
                        return Action::Ignore;
                    }
                }
                _ => return Action::Ignore,
            }
            return self.begin_close();
        }

        match id {
            MENU_ABOUT => {
                send_ctl("about");
                self.begin_close()
            }
            MENU_SETTINGS => {
                spawn_app("astra-settings", &[]);
                self.begin_close()
            }
            MENU_UPDATES => {
                spawn_app("astra-settings", &["--section", "updates"]);
                self.begin_close()
            }
            MENU_LOCK => {
                send_ctl("lock");
                Action::Close
            }
            MENU_SLEEP => {
                if !send_ctl("suspend") {
                    power_action("suspend");
                }
                Action::Close
            }
            MENU_RESTART => {
                power_action("reboot");
                Action::Close
            }
            MENU_SHUTDOWN => {
                power_action("poweroff");
                Action::Close
            }
            MENU_LOGOUT => {
                power_action("logout");
                Action::Close
            }
            _ => self.begin_close(),
        }
    }
}

impl App for SystemMenuApp {
    type Message = ();

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(w, h) => {
                self.size = (w, h);
                Action::Redraw
            }
            Event::AppearanceChanged(a) => {
                self.appearance = a;
                self.theme = Theme::for_mode(a.mode);
                Action::Redraw
            }
            Event::Pointer(Pointer::Move, x, y) => {
                if !self.menu.open {
                    return Action::Ignore;
                }
                self.menu.pointer = Some((x, y));
                let hits = self.hits.borrow();
                let hovered = hits.rows.iter().position(|r| r.contains(x, y));
                if self.menu.highlighted != hovered {
                    self.menu
                        .set_highlighted(hovered, self.appearance.reduced_motion);
                    Action::Redraw
                } else {
                    Action::Ignore
                }
            }
            Event::Pointer(Pointer::Leave, _, _) => {
                if !self.menu.open {
                    return Action::Ignore;
                }
                self.menu.pointer = None;
                if self.menu.highlighted.is_some() {
                    self.menu
                        .set_highlighted(None, self.appearance.reduced_motion);
                    Action::Redraw
                } else {
                    Action::Ignore
                }
            }
            Event::Pointer(Pointer::Press | Pointer::SecondaryPress, x, y) => {
                if !self.menu.open {
                    return Action::Ignore;
                }
                let hits = self.hits.borrow().clone();
                if !hits.bounds.contains(x, y) {
                    return self.begin_close();
                }
                for (idx, rect) in hits.rows.iter().enumerate() {
                    if rect.contains(x, y)
                        && let Some(item) = self.menu.items.get(idx)
                        && !item.disabled
                    {
                        let id = item.id;
                        return self.activate(id);
                    }
                }
                Action::Ignore
            }
            Event::Key(key, _) => {
                if !self.menu.open {
                    return Action::Ignore;
                }
                match key.keysym {
                    Keysym::Escape => {
                        if self
                            .dock_app
                            .as_ref()
                            .is_some_and(|actions| actions.app == dock::TRASH_MENU_TARGET)
                        {
                            query_ctl("restore-dock-trash-focus");
                        }
                        self.begin_close()
                    }
                    Keysym::Down | Keysym::Tab => {
                        self.menu.move_down();
                        Action::Redraw
                    }
                    Keysym::Up | Keysym::ISO_Left_Tab => {
                        self.menu.move_up();
                        Action::Redraw
                    }
                    Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                        if let Some(id) = self.menu.selected_item().map(|item| item.id) {
                            self.activate(id)
                        } else {
                            Action::Ignore
                        }
                    }
                    Keysym::Left | Keysym::BackSpace
                        if self.tray_menu.as_ref().is_some_and(|t| !t.stack.is_empty()) =>
                    {
                        self.activate(TRAY_BACK_ID)
                    }
                    _ => Action::Ignore,
                }
            }
            _ => Action::Ignore,
        }
    }

    fn input_region(&self) -> Option<Rect> {
        let bounds = self.hits.borrow().bounds;
        if bounds.2 > 0 && bounds.3 > 0 {
            Some(bounds)
        } else {
            Some(Rect(0, 0, 0, 0))
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let mut a11y = A11yTree::default();
        let panel = self.dock_app.is_none();
        let appearance = self.glass.material(self.appearance);
        let compositor_glass = self.glass.supports_blur() && !appearance.reduced_transparency;
        if panel {
            if let Some((bounds, rows)) = draw_panel_menu_with_glass(
                canvas,
                &mut a11y,
                WidgetId(90),
                &self.menu,
                self.theme,
                appearance,
                compositor_glass,
            ) {
                self.glass.sync_popover_radius(bounds, 14, appearance);
                *self.hits.borrow_mut() = SystemMenuHits { bounds, rows };
            } else {
                self.glass.clear();
                *self.hits.borrow_mut() = SystemMenuHits::default();
            }
        } else {
            if let Some(layout) = draw_dock_menu_with_glass(
                canvas,
                &mut a11y,
                WidgetId(90),
                &self.menu,
                self.theme,
                appearance,
                compositor_glass,
            ) {
                self.glass
                    .sync_dock_popup(layout.bounds, layout.radius, layout.arrow, appearance);
                *self.hits.borrow_mut() = SystemMenuHits {
                    bounds: layout.bounds,
                    rows: layout.rows,
                };
            } else {
                self.glass.clear();
                *self.hits.borrow_mut() = SystemMenuHits::default();
            }
        }
    }
}

pub(super) fn run_system_menu(
    appearance: Appearance,
    locale: &str,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let app = SystemMenuApp::new(appearance, locale, snapshot.is_some());
    run_menu(app, snapshot)
}

pub(super) fn run_app_menu(
    key: &str,
    anchor_x: i32,
    appearance: Appearance,
    locale: &str,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let app = SystemMenuApp::new_app_menu(key, anchor_x, appearance, locale, snapshot.is_some());
    run_menu(app, snapshot)
}

pub(super) fn run_tray_menu(
    service: &str,
    menu_path: &str,
    anchor_x: i32,
    appearance: Appearance,
    locale: &str,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let nodes = if snapshot.is_some() {
        Vec::new()
    } else {
        match crate::tray::fetch_dbusmenu(service, menu_path) {
            Ok(nodes) => nodes,
            Err(err) => {
                eprintln!("astra-shell tray-menu fetch failed: {err}");
                return ExitCode::FAILURE;
            }
        }
    };
    let app = SystemMenuApp::new_tray_menu(
        service,
        menu_path,
        anchor_x,
        nodes,
        appearance,
        locale,
        snapshot.is_some(),
    );
    if app.menu.items.is_empty() && snapshot.is_none() {
        return ExitCode::SUCCESS;
    }
    run_menu(app, snapshot)
}

pub(super) fn run_dock_menu(
    mut request: DockMenu,
    appearance: Appearance,
    locale: &str,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let instant = snapshot.is_some();
    if !instant {
        match &mut request.kind {
            DockMenuKind::Trash { full } => {
                *full = astra_files::trash_has_items(&astra_files::trash_root().join("files"));
            }
            DockMenuKind::App(windows) if *windows != DockWindows::Closed => {
                if let Some(raw) = query_ctl(&format!("dock-windows {}", request.app)) {
                    request.windows_list = parse_dock_windows(&raw);
                }
            }
            _ => {}
        }
    }
    let pin = request.pin_action(locale);
    let new_window_desktop_id = if matches!(request.kind, DockMenuKind::App(_))
        && !dock::is_builtin(&request.app)
    {
        request.resolved_desktop_id(pin.as_ref(), locale)
    } else {
        None
    };
    let can_new_window = dock::is_builtin(&request.app) || new_window_desktop_id.is_some();
    let apps_view = if instant {
        LauncherView::Grid
    } else {
        launcher::saved_view()
    };
    let items = request.items(
        &Messages::new(locale),
        pin.as_ref().map(|(_, pinned)| *pinned),
        can_new_window,
        apps_view,
    );
    let mut menu = MenuState::default();
    menu.open_context_at(
        request.anchor,
        items,
        request.placement,
        instant || appearance.reduced_motion,
    );
    let actions = DockMenuActions {
        app: request.app,
        locale: locale.to_owned(),
        placement: request.placement,
        pin,
        windows: request.windows_list,
        new_window_desktop_id,
    };
    let app = SystemMenuApp::with_menu(appearance, menu, Some(actions), None, None, instant);
    run_menu(app, snapshot)
}

fn run_menu(mut app: SystemMenuApp, snapshot: Option<PathBuf>) -> ExitCode {
    let namespace = app.namespace();
    if let Some(path) = snapshot {
        let surface = match render_offscreen(1280, 800, 1, |c| {
            super::draw_astra_wallpaper(c, 1280, 800);
            app.draw(c);
        }) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("astra-shell system-menu snapshot failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(err) = surface.save_png(&path) {
            eprintln!("astra-shell failed saving {}: {err}", path.display());
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    let (screen_w, screen_h) = app.glass.screen_size();
    let options = if let Some(dock) = &app.dock_app {
        let surf_w = 400_i32.min(screen_w);
        let surf_h = ((app.menu.items.len() as i32 * 30 + 68).clamp(240, 540))
            .min((screen_h - PANEL_HEIGHT - 12).max(200));
        let a = app.menu.anchor;
        let (surf_x, surf_y) = match dock.placement {
            MenuPlacement::Left => (
                (a.0 - surf_w + 16).clamp(0, (screen_w - surf_w).max(0)),
                (a.1 + a.3 / 2 - surf_h / 2).clamp(0, (screen_h - surf_h).max(0)),
            ),
            MenuPlacement::Right => (
                (a.0 + a.2 - 16).clamp(0, (screen_w - surf_w).max(0)),
                (a.1 + a.3 / 2 - surf_h / 2).clamp(0, (screen_h - surf_h).max(0)),
            ),
            _ => (
                (a.0 + a.2 / 2 - surf_w / 2).clamp(0, (screen_w - surf_w).max(0)),
                (a.1 - surf_h + 24).clamp(0, (screen_h - surf_h).max(0)),
            ),
        };
        app.menu.anchor = Rect(a.0 - surf_x, a.1 - surf_y, a.2, a.3);
        app.size = (surf_w, surf_h);
        popup_layer_options(
            namespace,
            Anchor::TOP | Anchor::LEFT,
            (surf_w as u32, surf_h as u32),
            (surf_y, 0, 0, surf_x),
        )
    } else if let Some(tray) = &app.tray_menu {
        let surf_w = 340_i32.min(screen_w);
        let surf_h = ((app.menu.items.len() as i32 * 30 + 64).clamp(160, 560))
            .min((screen_h - PANEL_HEIGHT - 12).max(160));
        let surf_x = (tray.anchor_x - surf_w / 2).clamp(0, (screen_w - surf_w).max(0));
        app.menu.anchor = Rect(
            (tray.anchor_x - surf_x).clamp(8, (surf_w - 8).max(8)),
            PANEL_HEIGHT,
            1,
            1,
        );
        app.size = (surf_w, surf_h);
        popup_layer_options(
            namespace,
            Anchor::TOP | Anchor::LEFT,
            (surf_w as u32, surf_h as u32),
            (0, 0, 0, surf_x),
        )
    } else if let Some((_, anchor_x)) = app.app_menu {
        let surf_w = 300_i32.min(screen_w);
        let surf_h = 240_i32.min(screen_h);
        let surf_x = (anchor_x - PANEL_POPOVER_MARGIN).clamp(0, (screen_w - surf_w).max(0));
        app.menu.anchor.0 = (anchor_x.max(PANEL_POPOVER_MARGIN) - surf_x).max(0);
        app.size = (surf_w, surf_h);
        popup_layer_options(
            namespace,
            Anchor::TOP | Anchor::LEFT,
            (surf_w as u32, surf_h as u32),
            (0, 0, 0, surf_x),
        )
    } else {
        let size = (300, 340);
        app.size = (size.0 as i32, size.1 as i32);
        popup_layer_options(namespace, Anchor::TOP | Anchor::LEFT, size, (0, 0, 0, 0))
    };

    let (_tx, rx) = channel::channel();
    match run_layer(options, app, rx) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("astra-shell system-menu: {err}");
            ExitCode::FAILURE
        }
    }
}

// ---------------------------------------------------------------------------
// ABOUT ASTRAOS WINDOW
// ---------------------------------------------------------------------------

const ABOUT_WIDTH: i32 = 396;
const ABOUT_HEIGHT: i32 = 448;
const ABOUT_HEADER_H: i32 = 48;

#[derive(Default, Clone)]
struct AboutHits {
    controls: WindowControlsLayout,
    header: Rect,
    settings_btn: Rect,
}

pub(super) struct AboutApp {
    size: (i32, i32),
    appearance: Appearance,
    theme: Theme,
    messages: Messages,
    info: SystemInfo,
    brand_icon: AppIconImage,
    focused: bool,
    pointer: Option<(i32, i32)>,
    pressed: bool,
    hits: RefCell<AboutHits>,
}

impl AboutApp {
    pub(super) fn new(appearance: Appearance, locale: &str) -> Self {
        Self {
            size: (ABOUT_WIDTH, ABOUT_HEIGHT),
            theme: Theme::for_mode(appearance.mode),
            appearance,
            messages: Messages::new(locale),
            info: probe_system_info(),
            brand_icon: astraos_brand_icon(),
            focused: true,
            pointer: None,
            pressed: false,
            hits: RefCell::new(AboutHits::default()),
        }
    }
}

impl App for AboutApp {
    type Message = ();

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(w, h) => {
                self.size = (w, h);
                Action::Redraw
            }
            Event::Focus(active) => {
                self.focused = active;
                Action::Redraw
            }
            Event::AppearanceChanged(a) => {
                self.appearance = a;
                self.theme = Theme::for_mode(a.mode);
                Action::Redraw
            }
            Event::Key(key, _) => match key.keysym {
                Keysym::Escape => Action::Close,
                _ => Action::Ignore,
            },
            Event::Pointer(Pointer::Move, x, y) => {
                self.pointer = Some((x, y));
                Action::Redraw
            }
            Event::Pointer(Pointer::Leave, _, _) => {
                self.pointer = None;
                self.pressed = false;
                Action::Redraw
            }
            Event::Pointer(Pointer::Press, x, y) => {
                self.pointer = Some((x, y));
                self.pressed = true;
                let hits = self.hits.borrow().clone();
                if hits.controls.close_rect.contains(x, y) {
                    return Action::Close;
                }
                if hits
                    .controls
                    .minimize_rect
                    .is_some_and(|r| r.contains(x, y))
                {
                    return Action::Minimize;
                }
                if hits.settings_btn.contains(x, y) {
                    spawn_app("astra-settings", &[]);
                    return Action::Close;
                }
                if hits.header.contains(x, y) && !hits.controls.group_rect.contains(x, y) {
                    return Action::Move;
                }
                Action::Redraw
            }
            Event::Pointer(Pointer::Release, x, y) => {
                self.pointer = Some((x, y));
                self.pressed = false;
                Action::Redraw
            }
            _ => Action::Ignore,
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let (w, h) = self.size;
        let theme = self.theme;
        let appearance = self.appearance;
        let mut a11y = A11yTree::default();
        let hovered = |r: Rect| self.pointer.is_some_and(|(x, y)| r.contains(x, y));

        canvas.window_chrome(w, h, ABOUT_HEADER_H, None, theme, appearance);

        let close_lbl = self.messages.get("shell-menu-about");
        let controls = draw_window_controls(
            canvas,
            &mut a11y,
            (14, (ABOUT_HEADER_H - 14) / 2),
            &WindowControlsSpec {
                close_id: WidgetId(100),
                close_label: &close_lbl,
                minimize_id: Some(WidgetId(101)),
                minimize_label: "",
                maximize_id: None,
                maximize_label: "",
                window_focused: self.focused,
                pointer: self.pointer,
                pressed: self.pressed,
            },
            theme,
            appearance,
        );

        let title = self.messages.get("shell-about-title");
        let title_w = canvas.measure_text(&title, Face::Interface, Metrics::FONT_SECONDARY);
        canvas.label(
            Rect((w - title_w) / 2, 0, title_w + 4, ABOUT_HEADER_H),
            &title,
            Metrics::FONT_SECONDARY,
            theme.secondary,
        );

        // Hero AstraOS emblem
        let badge_slot = 78;
        let badge = Rect(
            (w - badge_slot) / 2,
            ABOUT_HEADER_H + 13,
            badge_slot,
            badge_slot,
        );
        canvas.framed_app_icon(badge, &self.brand_icon, 1.0, theme);

        let name_y = badge.1 + badge.3 + 9;
        let brand = "AstraOS";
        let brand_w = canvas.measure_text(brand, Face::Interface, 22);
        canvas.label(
            Rect((w - brand_w) / 2, name_y, brand_w + 4, 28),
            brand,
            22,
            theme.text,
        );

        let ver_str = format!(
            "{} {}",
            self.messages.get("shell-about-version"),
            self.info.version
        );
        let ver_w = canvas.measure_text(&ver_str, Face::Interface, Metrics::FONT_CAPTION);
        canvas.label(
            Rect((w - ver_w) / 2, name_y + 28, ver_w + 4, 18),
            &ver_str,
            Metrics::FONT_CAPTION,
            theme.secondary,
        );

        // System specs card
        let rows_data = [
            (
                self.messages.get("shell-about-os"),
                self.info.os_base.as_str(),
            ),
            (
                self.messages.get("shell-about-kernel"),
                self.info.kernel.as_str(),
            ),
            (self.messages.get("shell-about-cpu"), self.info.cpu.as_str()),
            (
                self.messages.get("shell-about-memory"),
                self.info.memory.as_str(),
            ),
            (
                self.messages.get("shell-about-desktop"),
                self.info.desktop.as_str(),
            ),
        ];
        let row_h = 34;
        let card_y = name_y + 60;
        let card_r = Rect(
            24,
            card_y,
            (w - 48).max(200),
            row_h * rows_data.len() as i32,
        );
        draw_settings_card(canvas, card_r, theme, appearance);

        for (idx, (label, val)) in rows_data.iter().enumerate() {
            let ry = card_r.1 + idx as i32 * row_h;
            if idx > 0 {
                draw_settings_divider(canvas, Rect(card_r.0 + 14, ry, card_r.2 - 28, 1), theme);
            }
            let lbl_w = 104;
            canvas.label(
                Rect(card_r.0 + 14, ry, lbl_w, row_h),
                label,
                Metrics::FONT_CAPTION,
                theme.secondary,
            );
            let val_x = card_r.0 + 14 + lbl_w + 8;
            let val_w = (card_r.0 + card_r.2 - 14 - val_x).max(60);
            let measured = canvas.measure_text(val, Face::Interface, Metrics::FONT_CAPTION);
            let draw_x = if measured < val_w {
                val_x + val_w - measured
            } else {
                val_x
            };
            canvas.label(
                Rect(draw_x, ry, val_w, row_h),
                val,
                Metrics::FONT_CAPTION,
                theme.text,
            );
        }

        let btn_lbl = self.messages.get("shell-about-settings");
        let btn_w = (canvas.measure_text(&btn_lbl, Face::Interface, Metrics::FONT_SECONDARY) + 32)
            .clamp(160, w - 48);
        let btn_r = Rect((w - btn_w) / 2, h - 52, btn_w, 34);
        draw_button(
            canvas,
            &mut a11y,
            btn_r,
            &ButtonSpec {
                id: WidgetId(105),
                label: &btn_lbl,
                variant: ButtonVariant::Glass,
                size: ControlSize::Default,
                icon: None,
                state: ControlState {
                    hovered: hovered(btn_r),
                    pressed: self.pressed && hovered(btn_r),
                    ..Default::default()
                },
                spinner_tick: 0,
            },
            theme,
            appearance,
        );

        *self.hits.borrow_mut() = AboutHits {
            controls,
            header: Rect(0, 0, w, ABOUT_HEADER_H),
            settings_btn: btn_r,
        };
    }
}

pub(super) fn run_about(
    appearance: Appearance,
    locale: &str,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let app = AboutApp::new(appearance, locale);
    if let Some(path) = snapshot {
        let surface = match render_offscreen(ABOUT_WIDTH, ABOUT_HEIGHT, 1, |c| app.draw(c)) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("astra-shell about snapshot failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(err) = surface.save_png(&path) {
            eprintln!("astra-shell failed saving {}: {err}", path.display());
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    let title = app.messages.get("shell-about-title");
    let (_tx, rx) = channel::channel();
    match run(
        WindowOptions {
            title: &title,
            app_id: "org.astraos.About",
            size: (ABOUT_WIDTH, ABOUT_HEIGHT),
            minimum: (360, 400),
            fullscreen: false,
        },
        app,
        rx,
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("astra-shell about: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use astra_ui::ThemeMode;

    #[test]
    fn system_menu_is_icon_free_opens_instantly_and_omits_shortcut_hints_and_username() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let appearance = Appearance {
                mode,
                reduced_motion: false,
                ..Appearance::default()
            };
            for (locale, expected_logout) in [("en", "Log Out"), ("uk", "Вийти"), ("ru", "Выйти")]
            {
                let mut app = SystemMenuApp::new(appearance, locale, false);
                assert_eq!(app.menu.items.len(), 8);
                assert!(app.menu.items.iter().all(|item| item.icon.is_none()));
                assert!(
                    app.menu.items.iter().all(|item| item.shortcut.is_none()),
                    "system menu must not display keyboard shortcut hints"
                );
                assert!(
                    !app.menu.is_animating(),
                    "topbar menu must open without appear animation"
                );
                assert!(matches!(
                    app.event(Event::Resize(1280, 800)),
                    Action::Redraw
                ));
                assert!(app.menu.items[1].separator_before);
                assert_eq!(app.menu.items[2].id, MENU_UPDATES);
                assert!(app.menu.items[3].separator_before);
                assert_eq!(app.menu.items[3].id, MENU_SLEEP);
                assert!(app.menu.items[6].separator_before);
                assert_eq!(app.menu.items[6].id, MENU_LOCK);
                assert_eq!(app.menu.items[7].id, MENU_LOGOUT);
                assert_eq!(app.menu.items[7].label, expected_logout);

                let surface = render_offscreen(1280, 800, 1, |c| app.draw(c)).unwrap();
                assert_eq!(surface.width, 1280);
                let hits = app.hits.borrow().clone();
                assert_eq!(hits.rows.len(), 8);
                assert!(hits.bounds.0 >= 8 && hits.bounds.1 >= PANEL_HEIGHT);

                // Hover highlights immediately on pointer move
                let row2 = hits.rows[2];
                let action = app.event(Event::Pointer(
                    Pointer::Move,
                    row2.0 + 10,
                    row2.1 + row2.3 / 2,
                ));
                assert!(matches!(action, Action::Redraw));
                assert_eq!(app.menu.highlighted, Some(2));

                // Clicking outside closes immediately with no close animation
                let close_action = app.event(Event::Pointer(Pointer::Press, 800, 600));
                assert!(matches!(close_action, Action::Close));
            }
        }
    }

    #[test]
    fn dock_context_menu_opens_instantly_and_keeps_topbar_clickable() {
        let request = DockMenu {
            app: "terminal".into(),
            anchor: Rect(420, 740, 48, 48),
            placement: MenuPlacement::Above,
            kind: DockMenuKind::App(DockWindows::Visible),
            desktop_id: None,
            windows_list: Vec::new(),
        };
        let messages = Messages::new("en");
        let items = request.items(&messages, None, true, LauncherView::Grid);
        let mut menu = MenuState::default();
        menu.open_context_at(request.anchor, items, request.placement, false);
        let mut app = SystemMenuApp::with_menu(
            Appearance::default(),
            menu,
            Some(DockMenuActions {
                app: request.app,
                locale: "en".into(),
                placement: request.placement,
                pin: None,
                windows: Vec::new(),
                new_window_desktop_id: None,
            }),
            None,
            None,
            true,
        );
        assert!(!app.menu.is_animating());
        assert_eq!(app.menu.highlighted, None);
        let _ = render_offscreen(1280, 800, 1, |c| app.draw(c)).unwrap();
        let region = app
            .input_region()
            .expect("dock menu restricts input to its own bubble bounds");
        assert!(region.1 >= PANEL_HEIGHT);
        assert!(region.2 > 120 && region.2 < 400);
        assert!(region.3 > 80 && region.3 < 300);
        assert!(matches!(
            app.event(Event::Pointer(Pointer::SecondaryPress, 20, 400)),
            Action::Close
        ));
        // Centered horizontally over anchor (420 + 48/2 = 444).
        let center_x = region.0 + region.2 / 2;
        assert!((center_x - 444).abs() <= 2);

        let app_menu = SystemMenuApp::new_app_menu("files", 46, Appearance::default(), "ru", true);
        assert_eq!(app_menu.menu.items.len(), 3);
        assert_eq!(app_menu.menu.items[0].id, DOCK_NEW);
        assert_eq!(app_menu.menu.items[1].id, DOCK_MINIMIZE);
        assert_eq!(app_menu.menu.items[2].id, DOCK_CLOSE);
        let custom_menu = SystemMenuApp::new_app_menu("studio", 46, Appearance::default(), "en", true);
        assert_eq!(custom_menu.menu.items.len(), 2);
        assert_eq!(custom_menu.menu.items[0].id, DOCK_MINIMIZE);

        let with_id: Vec<String> = [
            "org.example.App",
            "above",
            "420",
            "740",
            "54",
            "86",
            "visible",
            "org.example.App.desktop",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        let (parsed, consumed) = DockMenu::parse(&with_id).unwrap();
        assert_eq!(consumed, 8);
        assert_eq!(
            parsed.desktop_id.as_deref(),
            Some("org.example.App.desktop")
        );
        let (parsed_legacy, consumed_legacy) = DockMenu::parse(&with_id[..7]).unwrap();
        assert_eq!(consumed_legacy, 7);
        assert_eq!(parsed_legacy.desktop_id, None);
    }

    #[test]
    fn dock_trash_menu_skips_empty_action_and_stays_inside_the_output() {
        for locale in ["en", "uk", "ru"] {
            for full in [false, true] {
                let request = DockMenu {
                    app: dock::TRASH_MENU_TARGET.into(),
                    anchor: Rect(1260, 739, 40, 57),
                    placement: MenuPlacement::Left,
                    kind: DockMenuKind::Trash { full },
                    desktop_id: None,
                    windows_list: Vec::new(),
                };
                assert!(request.pin_action(locale).is_none());
                let messages = Messages::new(locale);
                let items = request.items(&messages, None, false, LauncherView::Grid);
                assert_eq!(items.len(), 2);
                assert_eq!(items[1].id, DOCK_EMPTY_TRASH);
                assert_eq!(items[1].disabled, !full);
                assert!(items.iter().all(|item| !item.label.starts_with("shell-")));

                let mut state = MenuState::default();
                state.open_context_at(request.anchor, items, request.placement, true);
                state.move_down();
                assert_eq!(state.selected_item().unwrap().id, DOCK_OPEN);
                state.move_down();
                assert_eq!(
                    state.selected_item().unwrap().id,
                    if full { DOCK_EMPTY_TRASH } else { DOCK_OPEN }
                );

                for mode in [ThemeMode::Light, ThemeMode::Dark] {
                    let appearance = Appearance {
                        mode,
                        ..Appearance::default()
                    };
                    render_offscreen(1280, 800, 1, |canvas| {
                        let layout = draw_dock_menu_with_glass(
                            canvas,
                            &mut A11yTree::default(),
                            WidgetId(90),
                            &state,
                            Theme::for_mode(mode),
                            appearance,
                            false,
                        )
                        .unwrap();
                        assert_eq!(
                            layout.bounds.intersection(Rect(0, 0, 1280, 800)),
                            layout.bounds
                        );
                    })
                    .unwrap();
                }
            }
        }
    }

    #[test]
    fn about_window_renders_cleanly_in_all_locales_and_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let appearance = Appearance {
                mode,
                ..Appearance::default()
            };
            for locale in ["en", "uk", "ru"] {
                let app = AboutApp::new(appearance, locale);
                let surface =
                    render_offscreen(ABOUT_WIDTH, ABOUT_HEIGHT, 1, |c| app.draw(c)).unwrap();
                assert_eq!(surface.width, ABOUT_WIDTH);
                assert_eq!(surface.height, ABOUT_HEIGHT);
                assert!(app.hits.borrow().settings_btn.2 >= 160);
            }
        }
    }

    #[test]
    fn macos_dock_context_menus_include_windows_hide_show_all_new_window_and_apps_view() {
        let parsed = parse_dock_windows("11\tvisible\t1\tProject Notes\n12\tminimized\t0\tInbox\n");
        assert_eq!(parsed.len(), 2);
        assert!(parsed[0].visible && parsed[0].focused);
        assert!(!parsed[1].visible && !parsed[1].focused);

        for locale in ["en", "uk", "ru"] {
            let messages = Messages::new(locale);

            // Multi-window third-party app: window list + Show All Windows + New Window + Hide + Pin + Quit
            let app_req = DockMenu {
                app: "org.example.app".into(),
                anchor: Rect(420, 740, 48, 48),
                placement: MenuPlacement::Above,
                kind: DockMenuKind::App(DockWindows::Visible),
                desktop_id: Some("org.example.App.desktop".into()),
                windows_list: parsed.clone(),
            };
            let items = app_req.items(&messages, Some(false), true, LauncherView::Grid);
            assert!(items.iter().all(|item| !item.label.starts_with("shell-")));
            assert_eq!(items[0].id, DOCK_WINDOW_BASE);
            assert!(items[0].checked);
            assert_eq!(items[1].id, DOCK_WINDOW_BASE + 1);
            assert!(items[1].shortcut.is_some());
            assert!(items.iter().any(|i| i.id == DOCK_SHOW_ALL));
            assert!(items.iter().any(|i| i.id == DOCK_NEW));
            assert!(items.iter().any(|i| i.id == DOCK_HIDE));
            assert!(items.iter().any(|i| i.id == DOCK_PIN));
            assert!(items.iter().any(|i| i.id == DOCK_CLOSE));

            // Apps button context menu: Open Apps + Grid/List View + Dock Settings
            let apps_req = DockMenu {
                app: dock::APPS_MENU_TARGET.into(),
                anchor: Rect(200, 740, 48, 48),
                placement: MenuPlacement::Above,
                kind: DockMenuKind::Apps,
                desktop_id: None,
                windows_list: Vec::new(),
            };
            let apps_items = apps_req.items(&messages, None, false, LauncherView::List);
            assert!(apps_items.iter().all(|item| !item.label.starts_with("shell-")));
            assert_eq!(apps_items[0].id, DOCK_OPEN);
            assert_eq!(apps_items[1].id, DOCK_VIEW_GRID);
            assert!(!apps_items[1].checked);
            assert_eq!(apps_items[2].id, DOCK_VIEW_LIST);
            assert!(apps_items[2].checked);
            assert_eq!(apps_items[3].id, DOCK_SETTINGS);
        }
    }
}
