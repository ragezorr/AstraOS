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
    A11yTree, Action, Anchor, App, Appearance, Canvas, ControlState, Event, FocusManager,
    KeyboardInteractivity, Keysym, Layer, LayerOptions, Metrics, PANEL_HEIGHT, PanelItemSpec,
    PanelStyle, Pointer, Rect, UiIcon, WidgetId, channel, draw_panel_item, panel_item_width_ex,
    render_offscreen, run_layer,
};

use crate::{
    battery::{self, Battery},
    status_popup::StatusKind,
};

use crate::sys::{
    AudioSummary, NetworkSummary, active_wifi_details, connect_panel_watch, probe_audio,
    probe_network, probe_panel_clock, probe_xkb_short, send_ctl, spawn_app,
};

enum PanelMsg {
    Clock((String, String)),
    Layout(String),
    Network(NetworkSummary),
    WifiSignal(String, Option<u8>),
    Audio(AudioSummary),
    Battery(Option<Battery>),
    NotificationCount(usize),
    ActiveOverlay(Option<PanelAction>),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PanelAction {
    SystemMenu,
    Install,
    Layout,
    Sound,
    Battery,
    Network,
    ControlCenter,
    NotificationCenter,
}

#[derive(Clone, Copy)]
struct Item<'a> {
    action: PanelAction,
    name: &'a str,
    label: Option<&'a str>,
    icon: Option<UiIcon>,
    label_before_icon: bool,
    badge_label: bool,
}

impl PanelAction {
    fn id(self) -> WidgetId {
        WidgetId(self as u64 + 1)
    }

    fn from_overlay_name(name: &str) -> Option<Self> {
        match name.trim() {
            "system-menu" => Some(Self::SystemMenu),
            "input" => Some(Self::Layout),
            "sound" => Some(Self::Sound),
            "battery" => Some(Self::Battery),
            "wifi" => Some(Self::Network),
            "control-center" => Some(Self::ControlCenter),
            "notification-center" => Some(Self::NotificationCenter),
            _ => None,
        }
    }

    fn activate(self, bounds: Rect) {
        let center_x = bounds.0 + bounds.2 / 2;
        match self {
            Self::SystemMenu => {
                send_ctl("system-menu");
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
    notifications: Option<zbus::blocking::Connection>,
    notification_count: usize,
    active_overlay: Option<PanelAction>,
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
            notifications: None,
            notification_count: 0,
            active_overlay: None,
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
            Event::AppearanceChanged(a) => self.appearance = a,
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
                PanelMsg::NotificationCount(count) => self.notification_count = count,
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
                PanelMsg::ActiveOverlay(next) if self.active_overlay != next => {
                    self.active_overlay = next;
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
                        if let Some((control, bounds)) = self
                            .hits
                            .get_mut()
                            .iter()
                            .find(|(control, _)| focus.is_focused(control.id()))
                        {
                            send_ctl("unfocus-panel");
                            control.activate(*bounds);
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
            Event::Pointer(Pointer::Release, x, y) => {
                self.hovered = self.control_at(x, y);
                if let Some(pressed) = self.pressed.take()
                    && self.hovered == Some(pressed)
                {
                    if self.keyboard_active {
                        send_ctl("unfocus-panel");
                    }
                    if let Some((_, bounds)) = self
                        .hits
                        .get_mut()
                        .iter()
                        .find(|(item, _)| *item == pressed)
                    {
                        pressed.activate(*bounds);
                    }
                }
            }
            _ => return Action::Ignore,
        }
        Action::Redraw
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let (w, h) = self.size;
        let style = PanelStyle::new(self.appearance);
        let mut a11y = A11yTree::default();
        let mut hits = self.hits.borrow_mut();
        hits.clear();
        let mut focus = self.focus.borrow_mut();
        focus.begin_frame();
        style.draw_background(canvas, Rect(0, 0, w, h));

        let system_menu_name = self.messages.get("shell-system-menu");
        let install = self.messages.get("shell-install-astraos");
        let keyboard = self.messages.get("shell-layout");
        let network = self.messages.get("shell-wifi");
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
        let mut left = [
            Item {
                action: PanelAction::SystemMenu,
                name: system_menu_name.as_str(),
                label: None,
                icon: Some(UiIcon::AstraMark),
                label_before_icon: false,
                badge_label: false,
            },
            Item {
                action: PanelAction::Install,
                name: install.as_str(),
                label: Some(install.as_str()),
                icon: Some(UiIcon::Disk),
                label_before_icon: false,
                badge_label: false,
            },
        ];
        let left = &mut left[..if self.live { 2 } else { 1 }];
        let battery_label = self.battery.map(|battery| format!("{}%", battery.percent));
        let battery_name = self.battery.map(|battery| {
            format!(
                "{} · {} · {}%",
                self.messages.get("shell-battery"),
                battery.status(&self.messages),
                battery.percent
            )
        });
        // Menu-bar status order: Input · Sound · Battery · Wi-Fi · Control Center · Date & Time.
        let right = [
            Item {
                action: PanelAction::Layout,
                name: keyboard_name.as_str(),
                label: Some(self.layout.as_str()),
                icon: None,
                label_before_icon: false,
                badge_label: true,
            },
            Item {
                action: PanelAction::Sound,
                name: volume_name.as_str(),
                label: None,
                icon: Some(self.volume_icon()),
                label_before_icon: false,
                badge_label: false,
            },
            Item {
                action: PanelAction::Battery,
                name: battery_name.as_deref().unwrap_or_default(),
                label: battery_label.as_deref(),
                icon: self.battery.map(Battery::icon),
                label_before_icon: true,
                badge_label: false,
            },
            Item {
                action: PanelAction::Network,
                name: network.as_str(),
                label: None,
                icon: Some(self.net.wifi_icon()),
                label_before_icon: false,
                badge_label: false,
            },
            Item {
                action: PanelAction::ControlCenter,
                name: quick.as_str(),
                label: None,
                icon: Some(UiIcon::ControlCenter),
                label_before_icon: false,
                badge_label: false,
            },
        ];
        let mut right: Vec<_> = right
            .into_iter()
            .filter(|item| item.action != PanelAction::Battery || self.battery.is_some())
            .collect();

        let item_w = |canvas: &mut Canvas<'_>, item: Item<'_>| {
            panel_item_width_ex(canvas, item.label, item.icon, item.badge_label)
        };
        let pad = Metrics::SPACE_SM;
        let group_gap = Metrics::SPACE_XS;
        let preferred_status_gap = Metrics::SPACE_XS;
        let clock_gap = Metrics::SPACE_SM;
        let status_intervals = right.len().saturating_sub(1) as i32;
        let mut right_width: i32 = right.iter().map(|&item| item_w(canvas, item)).sum();
        let measure_left = |canvas: &mut Canvas<'_>, items: &[Item<'_>]| {
            items.iter().map(|&item| item_w(canvas, item)).sum::<i32>()
        };
        let mut left_width = measure_left(canvas, left);
        let clock = if self.clock.1.is_empty() {
            self.clock.0.clone()
        } else {
            format!("{}  {}", self.clock.1, self.clock.0)
        };
        let clock = if self.notification_count > 0 {
            format!("● {}   {clock}", self.notification_count)
        } else {
            clock
        };
        let mut clock_label = clock.as_str();
        let mut clock_width = panel_item_width_ex(canvas, Some(clock_label), None, false);
        let fixed_width = right_width + 2 * pad + group_gap + clock_gap;
        if fixed_width + left_width + clock_width + status_intervals * preferred_status_gap > w {
            for item in left.iter_mut() {
                item.label = None;
            }
            for item in &mut right {
                if item.action == PanelAction::Battery {
                    let prev = item_w(canvas, *item);
                    item.label = None;
                    right_width -= prev - item_w(canvas, *item);
                }
            }
            clock_label = &self.clock.0;
            clock_width = panel_item_width_ex(canvas, Some(clock_label), None, false);
            left_width = measure_left(canvas, left);
        }
        let gap = if status_intervals > 0 {
            ((w - fixed_width - left_width - clock_width) / status_intervals)
                .clamp(0, preferred_status_gap)
        } else {
            0
        };

        let mut draw_item = |canvas: &mut Canvas<'_>, item: Item<'_>, x: i32| {
            let width = item_w(canvas, item);
            let bounds = Rect(x, 0, width, h);
            focus.register(item.action.id(), true);
            draw_panel_item(
                canvas,
                &mut a11y,
                bounds,
                &PanelItemSpec {
                    id: item.action.id(),
                    name: item.name,
                    label: item.label,
                    icon: item.icon,
                    active: self.active_overlay == Some(item.action),
                    label_before_icon: item.label_before_icon,
                    badge_label: item.badge_label,
                    state: ControlState {
                        hovered: self.hovered == Some(item.action),
                        pressed: self.pressed == Some(item.action)
                            && self.hovered == Some(item.action),
                        focused: self.keyboard_active && focus.is_focused(item.action.id()),
                        ..ControlState::default()
                    },
                },
                style,
            );
            hits.push((item.action, bounds));
            width
        };

        let mut x = pad;
        for item in left.iter().copied() {
            if x + item_w(canvas, item) <= w - pad {
                x += draw_item(canvas, item, x);
            }
        }

        let clock_x = w - pad - clock_width;
        let mut right_x = clock_x - clock_gap - status_intervals * gap - right_width;
        for item in right {
            if right_x >= x + group_gap {
                right_x += draw_item(canvas, item, right_x);
            } else {
                right_x += item_w(canvas, item);
            }
            right_x += gap;
        }
        if clock_x >= x {
            let name = format!(
                "{} · {clock}",
                self.messages.get("shell-notification-center")
            );
            draw_item(
                canvas,
                Item {
                    action: PanelAction::NotificationCenter,
                    name: &name,
                    label: Some(clock_label),
                    icon: None,
                    label_before_icon: false,
                    badge_label: false,
                },
                clock_x,
            );
        }
        if !self.announced.replace(true) {
            println!("AstraOS Panel ready");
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
    let counts = tx.clone();
    app.notifications = crate::notifications::start(move |count| {
        let _ = counts.send(PanelMsg::NotificationCount(count));
    })
    .map_err(|err| {
        eprintln!("astra-shell notification service: {err}");
    })
    .ok();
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
                let overlay = parts.next().and_then(PanelAction::from_overlay_name);
                if tx_watch.send(PanelMsg::ActiveOverlay(overlay)).is_err() {
                    return;
                }
                let seq = parts.next().and_then(|s| s.parse::<u64>().ok());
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

    let wifi_connected = Arc::new(AtomicBool::new(app.net.wifi_connected));
    let wifi_connected_net = wifi_connected.clone();
    let tx_net = tx.clone();
    std::thread::spawn(move || {
        loop {
            if matches!(watch_network(&tx_net), Ok(false)) {
                break;
            }
            let net = probe_network();
            wifi_connected_net.store(net.wifi_connected, Ordering::Relaxed);
            if tx_net.send(PanelMsg::Network(net)).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_secs(15));
        }
    });

    let locale = locale.to_owned();
    std::thread::spawn(move || {
        let mut previous_clock_minute = crate::notifications::now_seconds() / 60;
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
            let clock_minute = crate::notifications::now_seconds() / 60;
            if clock_minute != previous_clock_minute {
                previous_clock_minute = clock_minute;
                if tx
                    .send(PanelMsg::Clock(probe_panel_clock(&locale)))
                    .is_err()
                {
                    return;
                }
            }
            if !layout_events.load(Ordering::Relaxed)
                && tx.send(PanelMsg::Layout(probe_xkb_short())).is_err()
            {
                return;
            }
            if battery_tick && tx.send(PanelMsg::Battery(battery::probe())).is_err() {
                return;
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
        for battery in [
            None,
            Some(Battery {
                percent: 68,
                state: battery::ChargeState::Charging,
                ac_online: true,
            }),
        ] {
            app.battery = battery;
            render_offscreen(640, PANEL_HEIGHT, 1, |canvas| app.draw(canvas)).unwrap();
            let hits = app.hits.borrow();
            let hit = hits
                .iter()
                .find(|(action, _)| *action == PanelAction::Battery);
            assert_eq!(hit.is_some(), battery.is_some());
            if let Some((_, bounds)) = hit {
                assert_eq!(
                    app.control_at(bounds.0 + 4, PANEL_HEIGHT / 2),
                    Some(PanelAction::Battery)
                );
            }
        }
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
                    let expected_icon_w =
                        panel_item_width_ex(canvas, None, Some(UiIcon::AstraMark), false);
                    let first = app.hits.borrow()[0];
                    assert_eq!(first.0, PanelAction::SystemMenu);
                    assert_eq!(first.1.2, expected_icon_w);
                })
                .unwrap();
                let hits = app.hits.borrow();
                assert_eq!(hits.len(), 7, "{locale}, {width}px");
                assert!(
                    hits.windows(2)
                        .all(|pair| pair[0].1.0 + pair[0].1.2 <= pair[1].1.0)
                );
                for &(item, rect) in hits.iter() {
                    assert_eq!(app.control_at(rect.0, rect.1), Some(item));
                    assert!(rect.0 >= 0 && rect.0 + rect.2 <= width);
                }
                if width >= 640 {
                    // Verify menu-bar status order on the right: Layout, Sound, Network, ControlCenter, NotificationCenter.
                    let right_actions: Vec<_> = hits[2..].iter().map(|(a, _)| *a).collect();
                    assert_eq!(
                        right_actions,
                        vec![
                            PanelAction::Layout,
                            PanelAction::Sound,
                            PanelAction::Network,
                            PanelAction::ControlCenter,
                            PanelAction::NotificationCenter,
                        ]
                    );
                }
                assert_eq!(
                    app.control_at(width - 10, PANEL_HEIGHT / 2),
                    Some(PanelAction::NotificationCenter)
                );
            }
        }
    }

    #[test]
    fn active_overlay_maps_every_panel_popup_kind() {
        for (wire, expected) in [
            ("system-menu", Some(PanelAction::SystemMenu)),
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
}
