use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    io::{BufRead, BufReader},
    path::PathBuf,
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Anchor, App, AppIconImage, Appearance, Canvas, Color, ControlState, Event,
    FocusManager, KeyboardInteractivity, Keysym, Layer, LayerOptions, Metrics, PANEL_HEIGHT,
    PanelItemSpec, PanelStyle, Pointer, Rect, UiIcon, WidgetId, channel, draw_panel_item,
    panel_item_width_full, panel_item_width_with_image, render_offscreen, run_layer,
};

use crate::{
    battery::{self, Battery},
    status_popup::StatusKind,
};

use crate::sys::{
    AudioSummary, DeviceUsage, NetworkSummary, active_wifi_details, connect_panel_watch,
    probe_audio, probe_device_usage, probe_network, probe_panel_clock, probe_xkb_short, query_ctl,
    send_ctl, spawn_app,
};

enum PanelMsg {
    Clock((String, String)),
    Layout(String),
    Network(NetworkSummary),
    WifiSignal(String, Option<u8>),
    Audio(AudioSummary),
    Battery(Option<Battery>),
    DeviceUsage(DeviceUsage),
    NotificationState(usize, bool),
    ActiveOverlay(Option<PanelAction>),
    ActiveTrayOverlay(Option<String>),
    TrayItems(Vec<crate::tray::TrayItem>),
    Backdrop(Color, bool),
    ActiveApp(Option<(String, String)>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelAction {
    SystemMenu,
    AppMenu,
    Install,
    Layout,
    Sound,
    Battery,
    Network,
    ControlCenter,
    NotificationCenter,
    Tray(usize),
}

#[derive(Clone, Copy)]
struct Item<'a> {
    action: PanelAction,
    name: &'a str,
    label: Option<&'a str>,
    icon: Option<UiIcon>,
    icon_image: Option<&'a AppIconImage>,
    badge_label: bool,
    bold: bool,
    dnd: bool,
    badge_count: usize,
}

impl PanelAction {
    fn id(self) -> WidgetId {
        match self {
            Self::SystemMenu => WidgetId(1),
            Self::AppMenu => WidgetId(2),
            Self::Install => WidgetId(3),
            Self::Layout => WidgetId(4),
            Self::Sound => WidgetId(5),
            Self::Battery => WidgetId(6),
            Self::Network => WidgetId(7),
            Self::ControlCenter => WidgetId(8),
            Self::NotificationCenter => WidgetId(9),
            Self::Tray(idx) => WidgetId(1000 + idx as u64),
        }
    }

    fn from_overlay_name(name: &str) -> Option<Self> {
        match name.trim() {
            "system-menu" => Some(Self::SystemMenu),
            "app-menu" => Some(Self::AppMenu),
            "input" => Some(Self::Layout),
            "sound" => Some(Self::Sound),
            "battery" => Some(Self::Battery),
            "wifi" => Some(Self::Network),
            "control-center" => Some(Self::ControlCenter),
            "notification-center" => Some(Self::NotificationCenter),
            _ => None,
        }
    }

    fn activate(self, bounds: Rect, active_app: Option<&(String, String)>) {
        let center_x = bounds.0 + bounds.2 / 2;
        match self {
            Self::SystemMenu => {
                send_ctl("system-menu");
            }
            Self::AppMenu => {
                if let Some((key, _)) = active_app {
                    send_ctl(&format!("app-menu\t{key}\t{}", bounds.0));
                } else {
                    send_ctl("launcher");
                }
            }
            Self::Install => spawn_app("astra-installer", &[]),
            Self::Layout => StatusKind::Input.open(center_x),
            Self::Sound => StatusKind::Sound.open(center_x),
            Self::Battery => StatusKind::Battery.open(center_x),
            Self::Network => StatusKind::Wifi.open(center_x),
            Self::ControlCenter => {
                send_ctl("control-center");
            }
            Self::NotificationCenter => {
                send_ctl("notification-center");
            }
            Self::Tray(_) => {}
        }
    }
}

struct PanelApp {
    size: (i32, i32),
    appearance: Appearance,
    messages: Messages,
    live: bool,
    clock: (String, String),
    layout: String,
    net: NetworkSummary,
    audio: AudioSummary,
    battery: Option<Battery>,
    device_usage: DeviceUsage,
    notifications: Option<zbus::blocking::Connection>,
    notification_count: usize,
    dnd: bool,
    tray: Option<crate::tray::TrayHandle>,
    tray_items: Vec<crate::tray::TrayItem>,
    portal: Option<crate::portal::PortalHandle>,
    active_overlay: Option<PanelAction>,
    active_tray_service: Option<String>,
    active_app: Option<(String, String)>,
    mean_color: Color,
    light_fg: bool,
    last_glass_cmd: RefCell<Option<String>>,
    hovered: Option<PanelAction>,
    pressed: Option<PanelAction>,
    keyboard_active: bool,
    focus: RefCell<FocusManager>,
    hits: RefCell<Vec<(PanelAction, Rect)>>,
    announced: Cell<bool>,
}

impl PanelApp {
    fn new(appearance: Appearance, locale: &str, live: bool) -> Self {
        let mut app = Self::with_defaults(appearance, locale, live);
        app.clock = probe_panel_clock(locale);
        app.layout = probe_xkb_short();
        app.net = probe_network();
        app.audio = probe_audio();
        app.battery = battery::probe();
        app
    }

    fn with_defaults(appearance: Appearance, locale: &str, live: bool) -> Self {
        Self {
            size: (1280, PANEL_HEIGHT),
            appearance,
            messages: Messages::new(locale),
            live,
            clock: ("--:--".to_owned(), String::new()),
            layout: "EN".to_owned(),
            net: NetworkSummary::default(),
            audio: AudioSummary::default(),
            battery: None,
            device_usage: DeviceUsage::default(),
            notifications: None,
            notification_count: 0,
            dnd: false,
            tray: None,
            tray_items: Vec::new(),
            portal: None,
            active_overlay: None,
            active_tray_service: None,
            active_app: None,
            mean_color: Color(12, 21, 34),
            light_fg: true,
            last_glass_cmd: RefCell::new(None),
            hovered: None,
            pressed: None,
            keyboard_active: false,
            focus: RefCell::new(FocusManager::default()),
            hits: RefCell::new(Vec::new()),
            announced: Cell::new(false),
        }
    }

    fn notify(&self, app: &str, title: &str, body: String) {
        if let Some(bus) = &self.notifications {
            crate::notifications::send_system(
                bus,
                self.messages.get(app),
                self.messages.get(title),
                body,
            );
        }
    }

    fn control_at(&self, x: i32, y: i32) -> Option<PanelAction> {
        self.hits
            .borrow()
            .iter()
            .find_map(|(control, bounds)| bounds.contains(x, y).then_some(*control))
    }

    fn activate_control(&self, control: PanelAction, bounds: Rect) {
        if let PanelAction::Tray(idx) = control {
            if let (Some(tray), Some(item)) = (&self.tray, self.tray_items.get(idx)) {
                let anchor_x = bounds.0 + bounds.2 / 2;
                tray.activate(item, anchor_x, PANEL_HEIGHT, anchor_x);
            }
        } else {
            control.activate(bounds, self.active_app.as_ref());
        }
    }

    fn active_app_title(&self) -> Option<String> {
        let (key, label) = self.active_app.as_ref()?;
        Some(match key.as_str() {
            "files" => self.messages.get("shell-app-files"),
            "terminal" => self.messages.get("shell-app-terminal"),
            "settings" => self.messages.get("shell-app-settings"),
            "org.astraos.about" => self.messages.get("shell-about-title"),
            "org.astraos.installer" => self.messages.get("shell-app-installer"),
            _ => label.clone(),
        })
    }

    fn network_name(&self) -> String {
        if self.net.wired_connected && !self.net.wifi_connected {
            let wired = self.messages.get("shell-wired-network");
            match &self.net.wired_name {
                Some(name) if !name.is_empty() => format!("{wired} · {name}"),
                _ => wired,
            }
        } else if let Some(ssid) = &self.net.wifi_ssid {
            format!("{} · {ssid}", self.messages.get("shell-wifi"))
        } else {
            self.messages.get("shell-wifi")
        }
    }

    fn volume_icon(&self) -> UiIcon {
        if !self.audio.available || self.audio.muted || self.audio.volume_pct == 0 {
            UiIcon::VolumeMute
        } else if self.audio.volume_pct <= 33 {
            UiIcon::VolumeLow
        } else if self.audio.volume_pct <= 66 {
            UiIcon::VolumeMid
        } else {
            UiIcon::Volume
        }
    }
}

impl App for PanelApp {
    type Message = PanelMsg;

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(w, h) => {
                self.size = (w, h);
            }
            Event::AppearanceChanged(a) => {
                self.appearance = a;
                if let Some(portal) = &self.portal {
                    portal.update(a);
                }
            }
            Event::Message(msg) => match msg {
                PanelMsg::Clock(clock) if self.clock != clock => self.clock = clock,
                PanelMsg::Layout(layout) if self.layout != layout => self.layout = layout,
                PanelMsg::Network(net) if self.net != net => {
                    if let Some((title, name)) = wifi_change(&self.net, &net) {
                        self.notify("shell-wifi", title, name.to_owned());
                    }
                    self.net = net;
                    if self.live {
                        let mut cache = crate::centers::ShellCache::load();
                        cache.network = self.net.clone();
                        cache.save();
                    }
                }
                PanelMsg::WifiSignal(ssid, signal)
                    if self.net.wifi_ssid.as_deref() == Some(ssid.as_str())
                        && self.net.wifi_signal != signal =>
                {
                    self.net.wifi_signal = signal;
                    if self.live {
                        let mut cache = crate::centers::ShellCache::load();
                        cache.network = self.net.clone();
                        cache.save();
                    }
                }
                PanelMsg::NotificationState(count, dnd)
                    if self.notification_count != count || self.dnd != dnd =>
                {
                    self.notification_count = count;
                    self.dnd = dnd;
                }
                PanelMsg::Audio(audio) if self.audio != audio => {
                    self.audio = audio;
                    if self.live {
                        let mut cache = crate::centers::ShellCache::load();
                        cache.audio = self.audio.clone();
                        cache.save();
                    }
                }
                PanelMsg::Battery(next) if self.battery != next => {
                    if let Some(battery) = next.filter(|b| low_battery(*b))
                        && !self.battery.is_some_and(low_battery)
                    {
                        self.notify(
                            "shell-battery",
                            "shell-battery-low-title",
                            self.messages.get_with_args(
                                "shell-battery-low-body",
                                &[("percent", &battery.percent.to_string())],
                            ),
                        );
                    }
                    self.battery = next;
                }
                PanelMsg::DeviceUsage(usage) if self.device_usage != usage => {
                    self.device_usage = usage;
                }
                PanelMsg::ActiveOverlay(next) if self.active_overlay != next => {
                    self.active_overlay = next;
                }
                PanelMsg::ActiveTrayOverlay(next) if self.active_tray_service != next => {
                    self.active_tray_service = next;
                }
                PanelMsg::TrayItems(items) => {
                    self.tray_items = items;
                }
                PanelMsg::Backdrop(mean_color, light_fg)
                    if self.mean_color != mean_color || self.light_fg != light_fg =>
                {
                    self.mean_color = mean_color;
                    self.light_fg = light_fg;
                }
                PanelMsg::ActiveApp(next) if self.active_app != next => {
                    self.active_app = next;
                }
                _ => return Action::Ignore,
            },
            Event::Focus(active) => {
                self.keyboard_active = active;
                if active {
                    self.focus.get_mut().focus(PanelAction::SystemMenu.id());
                }
            }
            Event::Key(key, modifiers) if self.keyboard_active => {
                let focus = self.focus.get_mut();
                match key.keysym {
                    Keysym::Escape => {
                        send_ctl("unfocus-panel");
                    }
                    Keysym::Left | Keysym::ISO_Left_Tab => {
                        focus.tab_prev();
                    }
                    Keysym::Tab if modifiers.shift => {
                        focus.tab_prev();
                    }
                    Keysym::Right | Keysym::Tab => {
                        focus.tab_next();
                    }
                    Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                        let matched = self
                            .hits
                            .borrow()
                            .iter()
                            .find(|(control, _)| focus.is_focused(control.id()))
                            .copied();
                        if let Some((control, bounds)) = matched {
                            send_ctl("unfocus-panel");
                            self.activate_control(control, bounds);
                        }
                    }
                    _ => return Action::Ignore,
                }
            }
            Event::Pointer(Pointer::Move, x, y) => {
                let hovered = self.control_at(x, y);
                if self.hovered == hovered {
                    return Action::Ignore;
                }
                self.hovered = hovered;
            }
            Event::Pointer(Pointer::Leave, _, _) => {
                if self.hovered.take().is_none() {
                    return Action::Ignore;
                }
            }
            Event::Pointer(Pointer::Press, x, y) => {
                self.pressed = self.control_at(x, y);
                self.hovered = self.pressed;
            }
            Event::Pointer(Pointer::SecondaryPress, x, y) => {
                let Some(action) = self.control_at(x, y) else {
                    return Action::Ignore;
                };
                match action {
                    PanelAction::Battery => {
                        self.appearance.show_battery_percentage =
                            !self.appearance.show_battery_percentage;
                        let _ = self.appearance.save_user();
                    }
                    PanelAction::Sound => spawn_app("astra-settings", &["--section", "sound"]),
                    PanelAction::Network => spawn_app("astra-settings", &["--section", "network"]),
                    PanelAction::Layout => spawn_app("astra-settings", &["--section", "language"]),
                    PanelAction::ControlCenter => {
                        spawn_app("astra-settings", &["--section", "menubar"]);
                    }
                    PanelAction::Tray(idx) => {
                        if let (Some(tray), Some(item)) = (&self.tray, self.tray_items.get(idx)) {
                            let anchor_x = self
                                .hits
                                .borrow()
                                .iter()
                                .find(|(a, _)| *a == action)
                                .map_or(x, |(_, b)| b.0 + b.2 / 2);
                            tray.context_menu(item, anchor_x, PANEL_HEIGHT, anchor_x);
                        }
                    }
                    _ => return Action::Ignore,
                }
            }
            Event::Pointer(Pointer::Release, x, y) => {
                self.hovered = self.control_at(x, y);
                if let Some(pressed) = self.pressed.take()
                    && self.hovered == Some(pressed)
                {
                    if self.keyboard_active {
                        send_ctl("unfocus-panel");
                    }
                    let matched = self
                        .hits
                        .borrow()
                        .iter()
                        .find(|(item, _)| *item == pressed)
                        .map(|(_, bounds)| *bounds);
                    if let Some(bounds) = matched {
                        self.activate_control(pressed, bounds);
                    }
                }
            }
            _ => return Action::Ignore,
        }
        Action::Redraw
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let (w, h) = self.size;
        let bar_style = PanelStyle::for_bar(self.appearance, self.mean_color, self.light_fg);
        let mut a11y = A11yTree::default();
        let mut hits = self.hits.borrow_mut();
        hits.clear();
        let mut focus = self.focus.borrow_mut();
        focus.begin_frame();
        bar_style.draw_background(canvas, Rect(0, 0, w, h));

        let system_menu_name = self.messages.get("shell-system-menu");
        let active_app_name = self.active_app_title();
        let apps_label = self.messages.get("shell-apps");
        let app_item_label = active_app_name.as_deref().unwrap_or(apps_label.as_str());
        let app_item_bold = active_app_name.is_some();
        let install = self.messages.get("shell-install-astraos");
        let keyboard = self.messages.get("shell-layout");
        let network = self.network_name();
        let volume = self.messages.get("shell-sound");
        let quick = self.messages.get("shell-control-center");
        let keyboard_name = format!("{keyboard} · {}", self.layout);
        let volume_name = if !self.audio.available {
            volume
        } else if self.audio.muted {
            format!("{volume} · {}", self.messages.get("shell-muted"))
        } else {
            format!("{volume} · {}%", self.audio.volume_pct)
        };
        let mut left_items = vec![
            Item {
                action: PanelAction::SystemMenu,
                name: system_menu_name.as_str(),
                label: None,
                icon: Some(UiIcon::AstraMark),
                icon_image: None,
                badge_label: false,
                bold: false,
                dnd: false,
                badge_count: 0,
            },
            Item {
                action: PanelAction::AppMenu,
                name: app_item_label,
                label: Some(app_item_label),
                icon: None,
                icon_image: None,
                badge_label: false,
                bold: app_item_bold,
                dnd: false,
                badge_count: 0,
            },
        ];
        if self.live {
            left_items.push(Item {
                action: PanelAction::Install,
                name: install.as_str(),
                label: Some(install.as_str()),
                icon: Some(UiIcon::Disk),
                icon_image: None,
                badge_label: false,
                bold: false,
                dnd: false,
                badge_count: 0,
            });
        }
        let battery_name = self.battery.map(|battery| {
            format!(
                "{} · {} · {}%",
                self.messages.get("shell-battery"),
                battery.status(&self.messages),
                battery.percent
            )
        });
        let battery_pct = self
            .battery
            .filter(|_| self.appearance.show_battery_percentage)
            .map(|battery| format!("{}%", battery.percent));
        let battery_icon = self
            .battery
            .map(|battery| battery.icon(self.appearance.show_battery_percentage));
        let tray_fallback = self.messages.get("shell-tray-item");
        // Menu-bar status order: Tray · Input · Sound · Battery · Network · Control Center · Date & Time.
        let mut right: Vec<Item<'_>> = self
            .tray_items
            .iter()
            .enumerate()
            .map(|(idx, item)| {
                let raw_name = item.display_name();
                let name = if raw_name.is_empty() {
                    tray_fallback.as_str()
                } else {
                    raw_name
                };
                Item {
                    action: PanelAction::Tray(idx),
                    name,
                    label: None,
                    icon: item.icon.is_none().then_some(UiIcon::Apps),
                    icon_image: item.icon.as_ref(),
                    badge_label: false,
                    bold: false,
                    dnd: false,
                    badge_count: 0,
                }
            })
            .collect();
        right.extend([
            Item {
                action: PanelAction::Layout,
                name: keyboard_name.as_str(),
                label: Some(self.layout.as_str()),
                icon: None,
                icon_image: None,
                badge_label: true,
                bold: false,
                dnd: false,
                badge_count: 0,
            },
            Item {
                action: PanelAction::Sound,
                name: volume_name.as_str(),
                label: None,
                icon: Some(self.volume_icon()),
                icon_image: None,
                badge_label: false,
                bold: false,
                dnd: false,
                badge_count: 0,
            },
            Item {
                action: PanelAction::Battery,
                name: battery_name.as_deref().unwrap_or_default(),
                label: battery_pct.as_deref(),
                icon: battery_icon,
                icon_image: None,
                badge_label: false,
                bold: false,
                dnd: false,
                badge_count: 0,
            },
            Item {
                action: PanelAction::Network,
                name: network.as_str(),
                label: None,
                icon: Some(self.net.panel_icon()),
                icon_image: None,
                badge_label: false,
                bold: false,
                dnd: false,
                badge_count: 0,
            },
            Item {
                action: PanelAction::ControlCenter,
                name: quick.as_str(),
                label: None,
                icon: Some(UiIcon::ControlCenter),
                icon_image: None,
                badge_label: false,
                bold: false,
                dnd: false,
                badge_count: 0,
            },
        ]);
        let right: Vec<_> = right
            .into_iter()
            .filter(|item| match item.action {
                PanelAction::Layout => self.appearance.show_menu_bar_input,
                PanelAction::Sound => self.appearance.show_menu_bar_sound,
                PanelAction::Battery => self.battery.is_some(),
                _ => true,
            })
            .collect();

        let item_w = |canvas: &mut Canvas<'_>, item: Item<'_>| {
            panel_item_width_with_image(
                canvas,
                item.label,
                item.icon,
                item.icon_image.is_some(),
                item.badge_label,
                item.bold,
                item.dnd,
                item.badge_count,
            )
        };
        let pad = Metrics::SPACE_SM;
        let group_gap = Metrics::SPACE_XS;
        let preferred_status_gap = PanelStyle::STATUS_GAP;
        let clock_gap = PanelStyle::CLOCK_GAP;
        let status_intervals = right.len().saturating_sub(1) as i32;
        let right_width: i32 = right.iter().map(|&item| item_w(canvas, item)).sum();
        let measure_left = |canvas: &mut Canvas<'_>, items: &[Item<'_>]| {
            items.iter().map(|&item| item_w(canvas, item)).sum::<i32>()
        };
        let mut left_width = measure_left(canvas, &left_items);
        let clock = if self.clock.1.is_empty() {
            self.clock.0.clone()
        } else {
            format!("{}  {}", self.clock.1, self.clock.0)
        };
        let mut clock_label = clock.as_str();
        let mut clock_width = panel_item_width_full(
            canvas,
            Some(clock_label),
            None,
            false,
            false,
            self.dnd,
            self.notification_count,
        );
        let fixed_insets = 2 * pad + group_gap + clock_gap;
        if fixed_insets
            + right_width
            + left_width
            + clock_width
            + status_intervals * preferred_status_gap
            > w
        {
            for item in left_items.iter_mut() {
                if item.action == PanelAction::Install {
                    item.label = None;
                }
            }
            clock_label = &self.clock.0;
            clock_width = panel_item_width_full(
                canvas,
                Some(clock_label),
                None,
                false,
                false,
                self.dnd,
                self.notification_count,
            );
            left_width = measure_left(canvas, &left_items);
            if fixed_insets + right_width + left_width + clock_width > w {
                left_items.retain(|item| item.action != PanelAction::AppMenu);
                left_width = measure_left(canvas, &left_items);
            }
        }
        let gap = if status_intervals > 0 {
            ((w - fixed_insets - right_width - left_width - clock_width) / status_intervals)
                .clamp(0, preferred_status_gap)
        } else {
            0
        };

        let clock_x = w - pad - clock_width;
        let right_start = clock_x - clock_gap - status_intervals * gap - right_width;

        let privacy_dot = if self.device_usage.camera {
            Some(Color(48, 209, 88))
        } else if self.device_usage.microphone {
            Some(Color(255, 159, 10))
        } else {
            None
        };
        let mut active_plate: Option<Rect> = None;

        let mut draw_item = |canvas: &mut Canvas<'_>, item: Item<'_>, x: i32| {
            let width = item_w(canvas, item);
            let bounds = Rect(x, 0, width, h);
            let active = match item.action {
                PanelAction::Tray(idx) => self
                    .tray_items
                    .get(idx)
                    .zip(self.active_tray_service.as_deref())
                    .is_some_and(|(t, active)| t.bus_name == active),
                other => self.active_overlay == Some(other),
            };
            focus.register(item.action.id(), true);
            let plate = draw_panel_item(
                canvas,
                &mut a11y,
                bounds,
                &PanelItemSpec {
                    id: item.action.id(),
                    name: item.name,
                    label: item.label,
                    icon: item.icon,
                    icon_image: item.icon_image,
                    active,
                    label_before_icon: item.action == PanelAction::Battery,
                    badge_label: item.badge_label,
                    bold: item.bold,
                    dnd: item.dnd,
                    badge_count: item.badge_count,
                    indicator_color: (item.action == PanelAction::ControlCenter)
                        .then_some(privacy_dot)
                        .flatten(),
                    state: ControlState {
                        hovered: self.hovered == Some(item.action),
                        pressed: self.pressed == Some(item.action)
                            && self.hovered == Some(item.action),
                        focused: self.keyboard_active && focus.is_focused(item.action.id()),
                        ..ControlState::default()
                    },
                },
                bar_style,
            );
            if active {
                active_plate = Some(plate);
            }
            hits.push((item.action, bounds));
            width
        };

        let mut x = pad;
        for item in left_items {
            if x + item_w(canvas, item) <= w - pad {
                x += draw_item(canvas, item, x);
            }
        }

        let mut right_x = right_start;
        for item in right {
            if right_x >= x + group_gap {
                right_x += draw_item(canvas, item, right_x);
            } else {
                right_x += item_w(canvas, item);
            }
            right_x += gap;
        }
        if clock_x >= x {
            let name = if self.notification_count > 0 {
                format!(
                    "{} · {} · {clock}",
                    self.messages.get("shell-notification-center"),
                    self.notification_count
                )
            } else {
                format!(
                    "{} · {clock}",
                    self.messages.get("shell-notification-center")
                )
            };
            draw_item(
                canvas,
                Item {
                    action: PanelAction::NotificationCenter,
                    name: &name,
                    label: Some(clock_label),
                    icon: None,
                    icon_image: None,
                    badge_label: false,
                    bold: false,
                    dnd: self.dnd,
                    badge_count: self.notification_count,
                },
                clock_x,
            );
        }
        if self.live {
            let tone = if bar_style.is_light_ink() {
                "dark"
            } else {
                "light"
            };
            let desired = if self.appearance.reduced_transparency {
                "panel-glass off".to_owned()
            } else if self.appearance.menu_bar_background {
                format!(
                    "panel-glass bar {tone} {w} {h} {}",
                    self.appearance.glass_intensity.min(100)
                )
            } else if let Some(plate) = active_plate {
                format!(
                    "panel-glass plate {tone} {} {} {} {} {} {}",
                    plate.0,
                    plate.1,
                    plate.2,
                    plate.3,
                    plate.3 / 2,
                    self.appearance.glass_intensity.min(100)
                )
            } else {
                "panel-glass off".to_owned()
            };
            let mut prev = self.last_glass_cmd.borrow_mut();
            if prev.as_deref() != Some(desired.as_str()) && send_ctl(&desired) {
                *prev = Some(desired);
            }
        }
        if !self.announced.replace(true) {
            println!("AstraOS Panel ready");
        }
    }
}

impl Drop for PanelApp {
    fn drop(&mut self) {
        if self.live && self.last_glass_cmd.get_mut().take().is_some() {
            send_ctl("panel-glass off");
        }
    }
}

fn parse_hex_rgb(raw: &str) -> Option<Color> {
    if raw.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&raw[0..2], 16).ok()?;
    let g = u8::from_str_radix(&raw[2..4], 16).ok()?;
    let b = u8::from_str_radix(&raw[4..6], 16).ok()?;
    Some(Color(r, g, b))
}

fn run_wall_clock_timer(locale: String, tx: channel::Sender<PanelMsg>) {
    use rustix::time::{
        Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
        timerfd_settime,
    };

    let Ok(fd) = timerfd_create(TimerfdClockId::Realtime, TimerfdFlags::CLOEXEC) else {
        let mut previous_minute = crate::notifications::now_seconds() / 60;
        loop {
            std::thread::sleep(Duration::from_secs(1));
            let minute = crate::notifications::now_seconds() / 60;
            if minute != previous_minute {
                previous_minute = minute;
                if tx.send(PanelMsg::Clock(probe_panel_clock(&locale))).is_err() {
                    return;
                }
            }
        }
    };

    let mut buf = [0u8; 8];
    loop {
        let now_sec = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let next_min = (now_sec / 60 + 1) * 60;
        let spec = Itimerspec {
            it_interval: Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            },
            it_value: Timespec {
                tv_sec: next_min,
                tv_nsec: 0,
            },
        };
        if timerfd_settime(
            &fd,
            TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET,
            &spec,
        )
        .is_err()
        {
            std::thread::sleep(Duration::from_secs(1));
        } else {
            match rustix::io::read(&fd, &mut buf) {
                Ok(_) | Err(rustix::io::Errno::CANCELED) => {}
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => std::thread::sleep(Duration::from_secs(1)),
            }
        }
        if tx.send(PanelMsg::Clock(probe_panel_clock(&locale))).is_err() {
            return;
        }
    }
}

fn wifi_change<'a>(
    old: &'a NetworkSummary,
    new: &'a NetworkSummary,
) -> Option<(&'static str, &'a str)> {
    if !new.available || !new.wifi_enabled || old.wifi_ssid == new.wifi_ssid {
        return None;
    }
    match new.wifi_ssid.as_deref() {
        Some(name) => Some(("shell-wifi-connected", name)),
        None => Some(("shell-wifi-lost", old.wifi_ssid.as_deref()?)),
    }
}

fn low_battery(battery: Battery) -> bool {
    !battery.on_ac_power() && battery.percent <= 15
}

const NETWORK_MANAGER: &str = "org.freedesktop.NetworkManager";

fn affects_network_indicator(
    interface: &str,
    properties: impl IntoIterator<Item = impl AsRef<str>>,
) -> bool {
    interface == NETWORK_MANAGER
        && properties.into_iter().any(|name| {
            matches!(
                name.as_ref(),
                "State"
                    | "Connectivity"
                    | "PrimaryConnection"
                    | "ActiveConnections"
                    | "WirelessEnabled"
                    | "WirelessHardwareEnabled"
            )
        })
}

fn watch_network(tx: &channel::Sender<PanelMsg>) -> zbus::Result<bool> {
    use zbus::{
        blocking::{Connection, Proxy},
        zvariant::OwnedValue,
    };

    let connection = Connection::system()?;
    let properties = Proxy::new(
        &connection,
        NETWORK_MANAGER,
        "/org/freedesktop/NetworkManager",
        "org.freedesktop.DBus.Properties",
    )?;
    // Retry on systems where the bus is running but NetworkManager has not started.
    let manager = Proxy::new(
        &connection,
        NETWORK_MANAGER,
        properties.path().clone(),
        NETWORK_MANAGER,
    )?;
    manager.get_property::<u32>("State")?;
    let changed = properties.receive_signal("PropertiesChanged")?;
    if tx.send(PanelMsg::Network(probe_network())).is_err() {
        return Ok(false);
    }
    for message in changed {
        let body = message.body();
        let Ok((interface, fields, invalidated)) =
            body.deserialize::<(&str, HashMap<&str, OwnedValue>, Vec<&str>)>()
        else {
            continue;
        };
        if affects_network_indicator(interface, fields.keys().copied().chain(invalidated))
            && tx.send(PanelMsg::Network(probe_network())).is_err()
        {
            return Ok(false);
        }
    }
    Ok(true)
}

fn acquire_sleep_delay_inhibitor(
    manager: &zbus::blocking::Proxy<'_>,
) -> Option<zbus::zvariant::OwnedFd> {
    manager
        .call::<_, _, zbus::zvariant::OwnedFd>(
            "Inhibit",
            &(
                "sleep",
                "AstraOS",
                "Prepare display and lock screen for sleep",
                "delay",
            ),
        )
        .ok()
}

fn watch_sleep() -> zbus::Result<()> {
    use zbus::blocking::{Connection, Proxy};

    let connection = Connection::system()?;
    let manager = Proxy::new(
        &connection,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )?;
    let mut delay_inhibitor = acquire_sleep_delay_inhibitor(&manager);
    let signals = manager.receive_signal("PrepareForSleep")?;
    for message in signals {
        let Ok(going_to_sleep) = message.body().deserialize::<bool>() else {
            continue;
        };
        if going_to_sleep {
            if send_ctl("prepare-sleep") {
                for _ in 0..24 {
                    if query_ctl("is-sleep-ready").as_deref().map(str::trim) == Some("yes") {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(25));
                }
            }
            delay_inhibitor = None;
        } else {
            delay_inhibitor = acquire_sleep_delay_inhibitor(&manager);
            let _ = send_ctl("resume-from-sleep");
        }
    }
    let _ = delay_inhibitor;
    Ok(())
}

pub(super) fn run_panel(
    appearance: Appearance,
    locale: &str,
    live: bool,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let mut app = PanelApp::new(appearance, locale, live);
    if let Some(path) = snapshot {
        let surface = match render_offscreen(1280, PANEL_HEIGHT, 1, |c| {
            super::draw_astra_wallpaper(c, 1280, PANEL_HEIGHT);
            app.draw(c);
        }) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("astra-shell panel snapshot failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(err) = surface.save_png(&path) {
            eprintln!("astra-shell failed saving {}: {err}", path.display());
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    let (tx, rx) = channel::channel();
    let _lid_inhibitor = if !live {
        crate::sys::acquire_lid_inhibitor()
    } else {
        None
    };
    let counts = tx.clone();
    app.notifications = crate::notifications::start(move |count, dnd| {
        let _ = counts.send(PanelMsg::NotificationState(count, dnd));
    })
    .map_err(|err| {
        eprintln!("astra-shell notification service: {err}");
    })
    .ok();
    let tray_tx = tx.clone();
    app.tray = crate::tray::start(move |items| {
        let _ = tray_tx.send(PanelMsg::TrayItems(items));
    })
    .map_err(|err| {
        eprintln!("astra-shell tray service: {err}");
    })
    .ok();
    app.portal = crate::portal::start(appearance)
        .map_err(|err| {
            eprintln!("astra-shell portal settings service: {err}");
        })
        .ok();
    crate::polkit::start_agent(locale.to_owned());
    send_ctl("ensure-dock");

    let panel_watch = connect_panel_watch();
    let layout_events = Arc::new(AtomicBool::new(panel_watch.is_some()));
    let watcher_active = layout_events.clone();
    let tx_watch = tx.clone();
    std::thread::spawn(move || {
        let mut current = panel_watch;
        let mut last_seq: Option<u64> = None;
        loop {
            let Some(stream) = current.take().or_else(connect_panel_watch) else {
                watcher_active.store(false, Ordering::Relaxed);
                std::thread::sleep(Duration::from_secs(2));
                continue;
            };
            watcher_active.store(true, Ordering::Relaxed);
            for line in BufReader::new(stream).lines().map_while(Result::ok) {
                let mut parts = line.split_whitespace();
                let first = parts.next();
                let overlay = first.and_then(PanelAction::from_overlay_name);
                let tray_overlay = first
                    .and_then(|name| name.strip_prefix("tray:"))
                    .map(str::to_owned);
                if tx_watch.send(PanelMsg::ActiveOverlay(overlay)).is_err() {
                    return;
                }
                if tx_watch
                    .send(PanelMsg::ActiveTrayOverlay(tray_overlay))
                    .is_err()
                {
                    return;
                }
                let seq = parts.next().and_then(|s| s.parse::<u64>().ok());
                let _light = parts.next();
                let _dark = parts.next();
                let app_key = parts.next();
                let app_label = parts.next();
                let mean_color = parts
                    .next()
                    .and_then(parse_hex_rgb)
                    .unwrap_or(Color(12, 21, 34));
                let light_fg = parts.next().is_none_or(|s| s != "0");
                let _busy = parts.next();
                if tx_watch
                    .send(PanelMsg::Backdrop(mean_color, light_fg))
                    .is_err()
                {
                    return;
                }
                if let (Some(key_raw), Some(label_raw)) = (app_key, app_label) {
                    let active_app = if key_raw == "-" {
                        None
                    } else {
                        Some((
                            crate::dock::percent_decode(key_raw),
                            crate::dock::percent_decode(label_raw),
                        ))
                    };
                    if tx_watch.send(PanelMsg::ActiveApp(active_app)).is_err() {
                        return;
                    }
                }
                if seq.is_some() && seq != last_seq {
                    last_seq = seq;
                    let _ = tx_watch.send(PanelMsg::Layout(probe_xkb_short()));
                    let _ = tx_watch.send(PanelMsg::Audio(probe_audio()));
                    let _ = tx_watch.send(PanelMsg::Battery(battery::probe()));
                }
            }
            watcher_active.store(false, Ordering::Relaxed);
            std::thread::sleep(Duration::from_millis(500));
        }
    });

    let net_connected = Arc::new(AtomicBool::new(app.net.connected));
    let net_connected_bg = net_connected.clone();
    if !live
        && std::env::var_os("ASTRA_DISABLE_UPDATE_CHECK").is_none()
        && let Some(notify_bus) = app.notifications.clone()
    {
        let update_locale = locale.to_owned();
        let net_online = net_connected.clone();
        std::thread::Builder::new()
            .name("astra-update-checker".into())
            .spawn(move || {
                std::thread::sleep(Duration::from_secs(60));
                loop {
                    let cfg = astra_ui::UpdatesConfig::load();
                    let mut cache = astra_ui::UpdateCache::load();
                    let now = astra_ui::now_epoch_secs();
                    if cfg.auto_check
                        && net_online.load(Ordering::Relaxed)
                        && cache.is_stale(now, cfg.interval_hours)
                    {
                        let result = astra_ui::check_system_updates();
                        let total = result.total_count();
                        let sig = result.signature();
                        cache.result = result;
                        if total > 0 && !sig.is_empty() && sig != cache.last_notified_signature {
                            let msgs = Messages::new(&update_locale);
                            let count_str = total.to_string();
                            crate::notifications::send_system_with_action(
                                &notify_bus,
                                msgs.get("shell-updates-notify-app"),
                                msgs.get("shell-updates-notify-title"),
                                msgs.get_with_args(
                                    "shell-updates-notify-body",
                                    &[("count", &count_str)],
                                ),
                                "astra-open-updates",
                                &msgs.get("shell-updates-notify-action"),
                            );
                            cache.last_notified_signature = sig;
                        }
                        let _ = cache.save();
                    }
                    std::thread::sleep(Duration::from_secs(30 * 60));
                }
            })
            .ok();
    }

    if !live {
        std::thread::Builder::new()
            .name("astra-sleep-watcher".into())
            .spawn(|| {
                loop {
                    match watch_sleep() {
                        Ok(()) => std::thread::sleep(Duration::from_secs(2)),
                        Err(_) => std::thread::sleep(Duration::from_secs(15)),
                    }
                }
            })
            .ok();
    }

    let wifi_connected = Arc::new(AtomicBool::new(app.net.wifi_connected));
    let wifi_connected_net = wifi_connected.clone();
    let tx_net = tx.clone();
    std::thread::spawn(move || {
        loop {
            if matches!(watch_network(&tx_net), Ok(false)) {
                break;
            }
            let net = probe_network();
            net_connected_bg.store(net.connected, Ordering::Relaxed);
            wifi_connected_net.store(net.wifi_connected, Ordering::Relaxed);
            if tx_net.send(PanelMsg::Network(net)).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_secs(15));
        }
    });

    let clock_tx = tx.clone();
    let clock_locale = locale.to_owned();
    std::thread::spawn(move || run_wall_clock_timer(clock_locale, clock_tx));

    std::thread::spawn(move || {
        let mut seconds = 0;
        let mut wifi_elapsed = 0;
        loop {
            let interval = if layout_events.load(Ordering::Relaxed) {
                5
            } else {
                1
            };
            std::thread::sleep(Duration::from_secs(interval));
            let battery_tick = seconds % 5 + interval >= 5;
            let audio_tick = seconds + interval >= 15;
            seconds = (seconds + interval) % 15;
            if !layout_events.load(Ordering::Relaxed)
                && tx.send(PanelMsg::Layout(probe_xkb_short())).is_err()
            {
                return;
            }
            if battery_tick {
                if tx.send(PanelMsg::Battery(battery::probe())).is_err() {
                    return;
                }
                if tx.send(PanelMsg::DeviceUsage(probe_device_usage())).is_err() {
                    return;
                }
            }
            // Signal strength may change independently of connection state; skip when Wi-Fi is off/disconnected.
            wifi_elapsed += interval;
            if wifi_elapsed >= 30 {
                wifi_elapsed = 0;
                if wifi_connected.load(Ordering::Relaxed)
                    && let Some((Some(ssid), signal)) = active_wifi_details()
                    && tx.send(PanelMsg::WifiSignal(ssid, signal)).is_err()
                {
                    return;
                }
            }
            // The shell sends refresh events for its own audio controls.
            // Keep slower polling for volume changes made by other programs.
            if audio_tick && tx.send(PanelMsg::Audio(probe_audio())).is_err() {
                return;
            }
        }
    });

    match run_layer(
        LayerOptions {
            namespace: "astra-panel",
            layer: Layer::Top,
            anchor: Anchor::TOP | Anchor::LEFT | Anchor::RIGHT,
            size: (0, PANEL_HEIGHT as u32),
            exclusive_zone: PANEL_HEIGHT,
            margin: (0, 0, 0, 0),
            keyboard: KeyboardInteractivity::OnDemand,
            transparent: true,
        },
        app,
        rx,
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("astra-shell panel: {err}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn network_indicator_ignores_unrelated_property_changes() {
        assert!(affects_network_indicator(
            NETWORK_MANAGER,
            ["WirelessEnabled"]
        ));
        assert!(affects_network_indicator(
            NETWORK_MANAGER,
            ["ActiveConnections"]
        ));
        assert!(!affects_network_indicator(
            NETWORK_MANAGER,
            ["Version", "Devices"]
        ));
        assert!(!affects_network_indicator(
            "org.freedesktop.NetworkManager.Device",
            ["State"]
        ));
    }

    #[test]
    fn notify_only_on_wifi_transitions_and_low_battery_off_ac() {
        let mut net = NetworkSummary {
            available: true,
            wifi_enabled: true,
            wifi_ssid: Some("Lab".into()),
            ..Default::default()
        };
        let connected = net.clone();
        net.wifi_signal = Some(51);
        assert_eq!(wifi_change(&connected, &net), None);
        net.wifi_ssid = None;
        assert_eq!(
            wifi_change(&connected, &net),
            Some(("shell-wifi-lost", "Lab"))
        );
        assert_eq!(
            wifi_change(&net, &connected),
            Some(("shell-wifi-connected", "Lab"))
        );
        net.wifi_enabled = false;
        assert_eq!(wifi_change(&connected, &net), None);
        let mut battery = Battery {
            percent: 16,
            state: battery::ChargeState::Discharging,
            ac_online: false,
        };
        assert!(!low_battery(battery));
        battery.percent = 15;
        assert!(low_battery(battery));
        battery.ac_online = true;
        assert!(!low_battery(battery));
    }

    #[test]
    fn battery_is_an_independent_control_only_when_present() {
        let mut app = PanelApp::with_defaults(Appearance::default(), "uk", false);
        app.size.0 = 640;
        for (battery, expected_width) in [
            (None, None),
            (
                Some(Battery {
                    percent: 68,
                    state: battery::ChargeState::Charging,
                    ac_online: true,
                }),
                Some(UiIcon::Battery(68, true).logical_width() + 16),
            ),
            (
                Some(Battery {
                    percent: 68,
                    state: battery::ChargeState::Discharging,
                    ac_online: false,
                }),
                Some(UiIcon::BatteryWithLevel(68, false).logical_width() + 16),
            ),
        ] {
            app.battery = battery;
            render_offscreen(640, PANEL_HEIGHT, 1, |canvas| app.draw(canvas)).unwrap();
            let hits = app.hits.borrow();
            let hit = hits
                .iter()
                .find(|(action, _)| *action == PanelAction::Battery);
            assert_eq!(hit.is_some(), expected_width.is_some());
            if let (Some((_, bounds)), Some(w)) = (hit, expected_width) {
                assert_eq!(bounds.2, w);
                assert_eq!(
                    app.control_at(bounds.0 + 4, PANEL_HEIGHT / 2),
                    Some(PanelAction::Battery)
                );
            }
        }

        // Enabling percentage label uses the plain fill battery icon without double digits.
        app.appearance.show_battery_percentage = true;
        render_offscreen(640, PANEL_HEIGHT, 1, |canvas| {
            app.draw(canvas);
            let expected = panel_item_width_full(
                canvas,
                Some("68%"),
                Some(UiIcon::Battery(68, false)),
                false,
                false,
                false,
                0,
            );
            let hits = app.hits.borrow();
            let hit = hits
                .iter()
                .find(|(action, _)| *action == PanelAction::Battery)
                .unwrap()
                .1;
            assert_eq!(hit.2, expected);
        })
        .unwrap();
    }

    #[test]
    fn panel_controls_fit_and_route_independently_in_all_locales() {
        for locale in ["en", "uk", "ru"] {
            let mut app = PanelApp::with_defaults(Appearance::default(), locale, true);
            app.clock = (
                "14:38".into(),
                astra_i18n::format_panel_date_parts(locale, 3, 28, 9),
            );
            for width in [280, 640, 1280] {
                app.size.0 = width;
                render_offscreen(width, PANEL_HEIGHT, 1, |canvas| {
                    app.draw(canvas);
                    let expected_icon_w = panel_item_width_full(
                        canvas,
                        None,
                        Some(UiIcon::AstraMark),
                        false,
                        false,
                        false,
                        0,
                    );
                    let first = app.hits.borrow()[0];
                    assert_eq!(first.0, PanelAction::SystemMenu);
                    assert_eq!(first.1.2, expected_icon_w);
                })
                .unwrap();
                let hits = app.hits.borrow();
                let expected_len = if width >= 640 { 7 } else { 6 };
                assert_eq!(hits.len(), expected_len, "{locale}, {width}px");
                assert!(
                    hits.windows(2)
                        .all(|pair| pair[0].1.0 + pair[0].1.2 <= pair[1].1.0)
                );
                for &(item, rect) in hits.iter() {
                    assert_eq!(app.control_at(rect.0, rect.1), Some(item));
                    assert!(rect.0 >= 0 && rect.0 + rect.2 <= width);
                }
                if width >= 640 {
                    assert_eq!(hits[1].0, PanelAction::AppMenu);
                    // Default right order: Layout, Network, ControlCenter, NotificationCenter (Sound optional).
                    let right_actions: Vec<_> = hits[3..].iter().map(|(a, _)| *a).collect();
                    assert_eq!(
                        right_actions,
                        vec![
                            PanelAction::Layout,
                            PanelAction::Network,
                            PanelAction::ControlCenter,
                            PanelAction::NotificationCenter,
                        ]
                    );
                    for pair in hits[3..hits.len() - 1].windows(2) {
                        assert_eq!(
                            pair[1].1.0 - (pair[0].1.0 + pair[0].1.2),
                            PanelStyle::STATUS_GAP
                        );
                    }
                    let clock = hits[hits.len() - 1].1;
                    let center = hits[hits.len() - 2].1;
                    assert_eq!(clock.0 - (center.0 + center.2), PanelStyle::CLOCK_GAP);
                    assert!(hits[3..].iter().all(|(_, rect)| rect.2 >= PANEL_HEIGHT));
                }
                assert_eq!(
                    app.control_at(width - 10, PANEL_HEIGHT / 2),
                    Some(PanelAction::NotificationCenter)
                );
            }

            // Pinning Sound and hiding Input mirrors customizable menu-bar controls.
            app.appearance.show_menu_bar_sound = true;
            app.appearance.show_menu_bar_input = false;
            app.size.0 = 1280;
            render_offscreen(1280, PANEL_HEIGHT, 1, |canvas| app.draw(canvas)).unwrap();
            let hits = app.hits.borrow();
            let custom_right: Vec<_> = hits[3..].iter().map(|(a, _)| *a).collect();
            assert_eq!(
                custom_right,
                vec![
                    PanelAction::Sound,
                    PanelAction::Network,
                    PanelAction::ControlCenter,
                    PanelAction::NotificationCenter,
                ]
            );
        }
    }

    #[test]
    fn active_app_title_localizes_builtin_apps_and_preserves_notifications_when_narrow() {
        let mut app = PanelApp::with_defaults(Appearance::default(), "ru", false);
        app.clock = ("16:05".into(), "Пн 14 дек".into());
        app.active_app = Some(("files".into(), "org.astraos.Files".into()));
        app.notification_count = 3;
        app.dnd = true;
        assert_eq!(app.active_app_title().as_deref(), Some("Файлы"));

        app.size.0 = 320;
        let narrow = render_offscreen(320, PANEL_HEIGHT, 1, |canvas| app.draw(canvas)).unwrap();
        let hits = app.hits.borrow();
        let clock_rect = hits
            .iter()
            .find(|(action, _)| *action == PanelAction::NotificationCenter)
            .unwrap()
            .1;
        // DND moon + badge pill + time remain wide enough even on narrow 320px panels.
        assert!(clock_rect.2 >= 80);
        assert_eq!(narrow.width, 320);
    }

    #[test]
    fn active_overlay_maps_every_panel_popup_kind() {
        for (wire, expected) in [
            ("system-menu", Some(PanelAction::SystemMenu)),
            ("app-menu", Some(PanelAction::AppMenu)),
            ("input", Some(PanelAction::Layout)),
            ("sound", Some(PanelAction::Sound)),
            ("battery", Some(PanelAction::Battery)),
            ("wifi", Some(PanelAction::Network)),
            ("control-center", Some(PanelAction::ControlCenter)),
            ("notification-center", Some(PanelAction::NotificationCenter)),
            ("none", None),
        ] {
            assert_eq!(PanelAction::from_overlay_name(wire), expected);
        }
    }

    #[test]
    fn panel_renders_tray_items_with_hit_rects_highlight_and_narrow_fit() {
        let mut app = PanelApp::with_defaults(Appearance::default(), "en", false);
        app.clock = ("12:34".into(), "Wed 16 Dec".into());
        let icon = AppIconImage::from_rgba(16, 16, [255, 64, 192, 255].repeat(16 * 16)).unwrap();
        app.tray_items = vec![
            crate::tray::TrayItem {
                id: ":1.10/StatusNotifierItem".into(),
                bus_name: ":1.10".into(),
                object_path: "/StatusNotifierItem".into(),
                iface: "org.kde.StatusNotifierItem".into(),
                title: "Sync Client".into(),
                tooltip: String::new(),
                status: "Active".into(),
                item_is_menu: false,
                menu_path: Some("/Menu".into()),
                icon: Some(icon),
            },
            crate::tray::TrayItem {
                id: ":1.11/StatusNotifierItem".into(),
                bus_name: ":1.11".into(),
                object_path: "/StatusNotifierItem".into(),
                iface: "org.kde.StatusNotifierItem".into(),
                title: "Fallback Icon".into(),
                tooltip: String::new(),
                status: "Active".into(),
                item_is_menu: true,
                menu_path: None,
                icon: None,
            },
        ];
        app.active_tray_service = Some(":1.10".into());

        for width in [320, 1280] {
            app.size.0 = width;
            let surface = render_offscreen(width, PANEL_HEIGHT, 1, |canvas| {
                app.draw(canvas);
            })
            .unwrap();
            assert_eq!(surface.width, width);
            let hits = app.hits.borrow();
            assert!(
                hits.windows(2)
                    .all(|pair| pair[0].1.0 + pair[0].1.2 <= pair[1].1.0)
            );
            let tray0 = hits.iter().find(|(a, _)| *a == PanelAction::Tray(0)).unwrap().1;
            let tray1 = hits.iter().find(|(a, _)| *a == PanelAction::Tray(1)).unwrap().1;
            let layout = hits.iter().find(|(a, _)| *a == PanelAction::Layout).unwrap().1;
            assert!(tray0.0 + tray0.2 <= tray1.0);
            assert!(tray1.0 + tray1.2 <= layout.0);
            assert_eq!(
                app.control_at(tray0.0 + tray0.2 / 2, PANEL_HEIGHT / 2),
                Some(PanelAction::Tray(0))
            );
        }
    }
}
