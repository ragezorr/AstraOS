use std::{cell::Cell, path::PathBuf, process::ExitCode, time::Duration};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Anchor, App, Appearance, Canvas, ControlState, Event, Keysym, LayerPlacement,
    Metrics, POPOVER_HEADER_HEIGHT, POPOVER_PADDING, PillSliderSpec, Pointer, PopoverRowSpec, PopoverSpec,
    Rect, ScrollState, Theme, ToggleSpec, UiIcon, WidgetId, channel, draw_pill_slider,
    draw_popover_divider, draw_popover_glass, draw_popover_header, draw_popover_row,
    draw_popover_section, draw_popover_switch, draw_scrollbar, pill_slider_track,
    pill_slider_value_from_x, render_offscreen, run_layer, slider_key_step,
};

use crate::{
    battery::{self, Battery},
    centers::{Controls, OverlayGlass, ShellCache, popover_bounds, popup_layer_options},
    sys::{
        AudioSink, AudioSummary, BluetoothDevice, BluetoothSummary, KeyboardLayoutOption,
        NetworkSummary, WifiError, WifiNetwork, connect_bluetooth_device, connect_wifi_network,
        disconnect_bluetooth_device, probe_audio, probe_audio_sinks, probe_audio_sources,
        probe_bluetooth_devices, probe_keyboard_layouts, probe_low_power, probe_mic_audio,
        probe_network, probe_wifi_networks, select_keyboard_layout, send_ctl, set_audio_volume,
        set_bluetooth_enabled, set_default_audio_sink, set_low_power, set_mic_mute,
        set_wifi_enabled, spawn_app, toggle_audio_mute,
    },
};

mod wifi;

enum PopupMessage {
    InitialWifi(NetworkSummary, Vec<WifiNetwork>),
    WifiNetworks(Vec<WifiNetwork>),
    WifiToggled(bool, NetworkSummary, Vec<WifiNetwork>),
    InitialBluetooth(BluetoothSummary, Vec<BluetoothDevice>),
    BluetoothUpdated(bool, BluetoothSummary, Vec<BluetoothDevice>),
    InitialSound(AudioSummary, Vec<AudioSink>, AudioSummary, Vec<AudioSink>),
    SoundUpdated(bool, AudioSummary, Option<Vec<AudioSink>>, Option<AudioSummary>, Option<Vec<AudioSink>>),
    InitialLowPower(Option<bool>),
    LowPowerUpdated(bool, Option<bool>),
    Battery(Option<Battery>),
    Connected(WifiNetwork, Result<(), WifiError>),
}

const NAMESPACE: &str = "astra-status-popup";
const POPOVER_WIDTH: i32 = 296;
const WIFI_ROW_HEIGHT: i32 = 34;
const WIFI_VISIBLE_ROWS: usize = 4;
const MAX_AUDIO_SINKS: usize = 4;
const MAX_AUDIO_SOURCES: usize = 3;
const MAX_BLUETOOTH_ROWS: usize = 5;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    Wifi,
    Bluetooth,
    Battery,
    Sound,
    Input,
}

impl StatusKind {
    pub fn open(self, anchor_center_x: i32) {
        let kind = match self {
            Self::Wifi => "wifi",
            Self::Bluetooth => "bluetooth",
            Self::Battery => "battery",
            Self::Sound => "sound",
            Self::Input => "input",
        };
        if !send_ctl(&format!("status-popup {kind} {anchor_center_x}")) {
            spawn_app(
                "astra-shell",
                &["--status-popup", kind, &anchor_center_x.to_string()],
            );
        }
    }

    fn title_key(self) -> &'static str {
        match self {
            Self::Wifi => "shell-wifi",
            Self::Bluetooth => "shell-bluetooth",
            Self::Battery => "shell-battery",
            Self::Sound => "shell-sound",
            Self::Input => "shell-input-sources",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    WifiSwitch,
    WifiNetwork(usize),
    OtherNetworksToggle,
    OtherWifiNetwork(usize),
    BluetoothSwitch,
    BluetoothDevice(usize),
    LowPower,
    MuteToggle,
    VolumeSlider,
    AudioSink(usize),
    MicMuteToggle,
    AudioSource(usize),
    KeyboardLayout(usize),
    Settings,
}

impl Control {
    fn id(self) -> WidgetId {
        WidgetId(match self {
            Self::WifiSwitch => 2,
            Self::OtherNetworksToggle => 3,
            Self::LowPower => 4,
            Self::MuteToggle => 5,
            Self::VolumeSlider => 6,
            Self::Settings => 7,
            Self::BluetoothSwitch => 8,
            Self::MicMuteToggle => 9,
            Self::WifiNetwork(i) => (1 << 32) | i as u64,
            Self::OtherWifiNetwork(i) => (2 << 32) | i as u64,
            Self::BluetoothDevice(i) => 200 + i as u64,
            Self::AudioSink(i) => 300 + i as u64,
            Self::AudioSource(i) => 350 + i as u64,
            Self::KeyboardLayout(i) => 400 + i as u64,
        })
    }
}

struct StatusPopup {
    kind: StatusKind,
    anchor_x: i32,
    size: (i32, i32),
    appearance: Appearance,
    messages: Messages,
    net: NetworkSummary,
    wifi_networks: Vec<WifiNetwork>,
    show_other_networks: bool,
    wifi_offsets: [usize; 2],
    wifi_viewports: Cell<[Rect; 2]>,
    bt: BluetoothSummary,
    bt_devices: Vec<BluetoothDevice>,
    bt_offset: usize,
    bt_viewport: Cell<Rect>,
    bt_busy_path: Option<String>,
    password_prompt: Option<wifi::PasswordPrompt>,
    connecting: bool,
    worker: std::rc::Rc<Cell<Option<std::thread::JoinHandle<()>>>>,
    tx: Option<channel::Sender<PopupMessage>>,
    battery: Option<Battery>,
    low_power: Option<bool>,
    audio: AudioSummary,
    volume_preview: Option<u8>,
    sinks: Vec<AudioSink>,
    mic: AudioSummary,
    sources: Vec<AudioSink>,
    layouts: Vec<KeyboardLayoutOption>,
    error: bool,
    controls: Controls<Control>,
    bounds: Cell<Rect>,
    slider_track: Cell<Rect>,
    glass: OverlayGlass,
    compact_placement: Option<LayerPlacement>,
}

impl StatusPopup {
    fn new(
        kind: StatusKind,
        anchor_x: i32,
        appearance: Appearance,
        locale: &str,
        live: bool,
    ) -> Self {
        let mut net = NetworkSummary::default();
        let mut wifi_networks = Vec::new();
        let mut bt = BluetoothSummary::default();
        let mut bt_devices = Vec::new();
        let mut battery = None;
        let mut low_power = None;
        let mut audio = AudioSummary::default();
        let mut sinks = Vec::new();
        let mut mic = AudioSummary::default();
        let mut sources = Vec::new();
        let mut layouts = Vec::new();

        if live {
            let cached = ShellCache::load();
            match kind {
                StatusKind::Wifi => net = cached.network,
                StatusKind::Bluetooth => bt = cached.bluetooth,
                StatusKind::Battery => battery = battery::probe(),
                StatusKind::Sound => audio = cached.audio,
                StatusKind::Input => layouts = probe_keyboard_layouts(),
            }
        } else {
            match kind {
                StatusKind::Wifi => {
                    net = probe_network();
                    if net.wifi_enabled {
                        wifi_networks = probe_wifi_networks(false);
                    }
                }
                StatusKind::Bluetooth => {
                    let (summary, devices) = probe_bluetooth_devices();
                    bt = summary;
                    bt_devices = devices;
                }
                StatusKind::Battery => {
                    battery = battery::probe();
                    low_power = probe_low_power();
                }
                StatusKind::Sound => {
                    audio = probe_audio();
                    sinks = probe_audio_sinks();
                    mic = probe_mic_audio();
                    sources = probe_audio_sources();
                }
                StatusKind::Input => {
                    layouts = probe_keyboard_layouts();
                }
            }
        }

        Self {
            kind,
            anchor_x,
            size: (1280, 800),
            appearance,
            messages: Messages::new(locale),
            net,
            wifi_networks,
            // Settings has no panel anchor. Show available choices immediately.
            show_other_networks: kind == StatusKind::Wifi && anchor_x == 0,
            wifi_offsets: [0; 2],
            wifi_viewports: Cell::default(),
            bt,
            bt_devices,
            bt_offset: 0,
            bt_viewport: Cell::default(),
            bt_busy_path: None,
            password_prompt: None,
            connecting: false,
            worker: Default::default(),
            tx: None,
            battery,
            low_power,
            audio,
            volume_preview: None,
            sinks,
            mic,
            sources,
            layouts,
            error: false,
            controls: Controls::default(),
            bounds: Cell::default(),
            slider_track: Cell::default(),
            glass: OverlayGlass::new(NAMESPACE, live),
            compact_placement: None,
        }
    }

    fn known_bluetooth_devices(&self) -> Vec<&BluetoothDevice> {
        self.bt_devices
            .iter()
            .filter(|d| d.paired || d.connected)
            .collect()
    }

    fn known_networks(&self) -> Vec<&WifiNetwork> {
        self.wifi_networks
            .iter()
            .filter(|n| n.known || n.active)
            .collect()
    }

    fn other_networks(&self) -> Vec<&WifiNetwork> {
        self.wifi_networks
            .iter()
            .filter(|n| !n.known && !n.active)
            .collect()
    }

    fn wifi_rows(&self) -> [usize; 2] {
        let mut rows = [
            self.known_networks().len().clamp(1, WIFI_VISIBLE_ROWS),
            if self.show_other_networks {
                self.other_networks().len().clamp(1, WIFI_VISIBLE_ROWS)
            } else {
                0
            },
        ];
        let controls_height = 165 + if self.error { 22 } else { 0 };
        let space = ((self.size.1 - astra_ui::PANEL_HEIGHT - 17 - controls_height)
            / WIFI_ROW_HEIGHT)
            .max(2) as usize;
        while rows[0] + rows[1] > space {
            let group = usize::from(rows[1] >= rows[0]);
            rows[group] -= 1;
        }
        rows
    }

    fn wifi_len(&self, group: usize) -> usize {
        if group == 0 {
            self.known_networks().len()
        } else {
            self.other_networks().len()
        }
    }

    fn scroll_wifi(&mut self, group: usize, delta: isize) -> bool {
        let maximum = self.wifi_len(group).saturating_sub(self.wifi_rows()[group]);
        let current = self.wifi_offsets[group].min(maximum);
        let next = current.saturating_add_signed(delta).min(maximum);
        self.wifi_offsets[group] = next;
        if current != next {
            self.controls.pressed = None;
        }
        current != next
    }

    fn move_wifi_focus(&mut self, direction: isize) -> bool {
        let (group, index) = match self.controls.focused() {
            Some(Control::WifiNetwork(index)) => (0, index),
            Some(Control::OtherWifiNetwork(index)) => (1, index),
            _ => return false,
        };
        let Some(next) = index.checked_add_signed(direction) else {
            return false;
        };
        if next >= self.wifi_len(group) {
            return false;
        }
        let count = self.wifi_rows()[group];
        let start = self.wifi_offsets[group].min(self.wifi_len(group).saturating_sub(count));
        self.wifi_offsets[group] = start.clamp((next + 1).saturating_sub(count), next);
        let control = if group == 0 {
            Control::WifiNetwork(next)
        } else {
            Control::OtherWifiNetwork(next)
        };
        self.controls.focus(control.id());
        true
    }

    fn preview_volume(&mut self, x: i32) {
        let track = self.slider_track.get();
        if track.2 > 0 {
            self.volume_preview = Some((pill_slider_value_from_x(track, x) * 100.0).round() as u8);
        }
    }

    fn set_volume(&mut self, value: u8) -> bool {
        self.audio.volume_pct = value;
        self.audio.muted = false;
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || {
                let ok = set_audio_volume(value);
                let _ = tx.send(PopupMessage::SoundUpdated(
                    ok,
                    probe_audio(),
                    None,
                    None,
                    None,
                ));
            });
            true
        } else {
            let ok = set_audio_volume(value);
            self.audio = probe_audio();
            ok
        }
    }

    fn activate(&mut self, control: Control) -> Action {
        match control {
            Control::WifiSwitch => {
                let target = !self.net.wifi_enabled;
                self.net.wifi_enabled = target;
                self.show_other_networks = false;
                self.wifi_offsets = [0; 2];
                if !target {
                    self.wifi_networks.clear();
                }
                if let Some(tx) = self.tx.clone() {
                    std::thread::spawn(move || {
                        let ok = set_wifi_enabled(target);
                        let net = probe_network();
                        let networks = if net.wifi_enabled {
                            probe_wifi_networks(false)
                        } else {
                            Vec::new()
                        };
                        let _ = tx.send(PopupMessage::WifiToggled(ok, net, networks));
                    });
                } else {
                    self.error = !set_wifi_enabled(target);
                    self.net = probe_network();
                    self.wifi_networks = if self.net.wifi_enabled {
                        probe_wifi_networks(false)
                    } else {
                        Vec::new()
                    };
                }
                Action::Redraw
            }
            Control::WifiNetwork(idx) => {
                if let Some(&network) = self.known_networks().get(idx) {
                    return self.select_network(network.clone());
                }
                Action::Ignore
            }
            Control::OtherNetworksToggle => {
                self.show_other_networks = !self.show_other_networks;
                if self.show_other_networks && self.net.wifi_enabled {
                    self.wifi_offsets = [0; 2];
                    if let Some(tx) = self.tx.clone() {
                        // Active Wi-Fi scan can take 2-5s; run off the Wayland UI thread.
                        std::thread::spawn(move || {
                            let _ = tx.send(PopupMessage::WifiNetworks(probe_wifi_networks(true)));
                        });
                    } else {
                        self.wifi_networks = probe_wifi_networks(true);
                    }
                }
                Action::Redraw
            }
            Control::OtherWifiNetwork(idx) => {
                if let Some(&network) = self.other_networks().get(idx) {
                    return self.select_network(network.clone());
                }
                Action::Ignore
            }
            Control::BluetoothSwitch => {
                let target = !self.bt.powered;
                self.bt.powered = target;
                if !target {
                    self.bt.connected_device = None;
                    self.bt.connected_count = 0;
                    for d in &mut self.bt_devices {
                        d.connected = false;
                    }
                }
                if let Some(tx) = self.tx.clone() {
                    std::thread::spawn(move || {
                        let ok = set_bluetooth_enabled(target);
                        let (summary, devices) = probe_bluetooth_devices();
                        let _ = tx.send(PopupMessage::BluetoothUpdated(ok, summary, devices));
                    });
                } else {
                    self.error = !set_bluetooth_enabled(target);
                    let (summary, devices) = probe_bluetooth_devices();
                    self.bt = summary;
                    self.bt_devices = devices;
                }
                Action::Redraw
            }
            Control::BluetoothDevice(idx) => {
                if self.bt_busy_path.is_some() {
                    return Action::Ignore;
                }
                if let Some(dev) = self.known_bluetooth_devices().get(idx).copied().cloned() {
                    let path = dev.object_path.clone();
                    let was_connected = dev.connected;
                    self.bt_busy_path = Some(path.clone());
                    if let Some(tx) = self.tx.clone() {
                        std::thread::spawn(move || {
                            let res = if was_connected {
                                disconnect_bluetooth_device(&path)
                            } else {
                                connect_bluetooth_device(&path)
                            };
                            let (summary, devices) = probe_bluetooth_devices();
                            let _ = tx.send(PopupMessage::BluetoothUpdated(
                                res.is_ok(),
                                summary,
                                devices,
                            ));
                        });
                    } else {
                        let res = if was_connected {
                            disconnect_bluetooth_device(&path)
                        } else {
                            connect_bluetooth_device(&path)
                        };
                        self.error = res.is_err();
                        let (summary, devices) = probe_bluetooth_devices();
                        self.bt = summary;
                        self.bt_devices = devices;
                        self.bt_busy_path = None;
                    }
                    return Action::Redraw;
                }
                Action::Ignore
            }
            Control::LowPower => {
                if let Some(cur) = self.low_power {
                    let next = !cur;
                    self.low_power = Some(next);
                    if let Some(tx) = self.tx.clone() {
                        std::thread::spawn(move || {
                            let ok = set_low_power(next);
                            let _ = tx.send(PopupMessage::LowPowerUpdated(
                                ok,
                                probe_low_power().or(Some(next)),
                            ));
                        });
                    } else {
                        let ok = set_low_power(next);
                        self.error = !ok;
                        self.low_power = probe_low_power().or(Some(next));
                    }
                }
                Action::Redraw
            }
            Control::MuteToggle => {
                self.audio.muted = !self.audio.muted;
                if let Some(tx) = self.tx.clone() {
                    std::thread::spawn(move || {
                        let ok = toggle_audio_mute();
                        let _ = tx.send(PopupMessage::SoundUpdated(
                            ok,
                            probe_audio(),
                            None,
                            None,
                            None,
                        ));
                    });
                } else {
                    self.error = !toggle_audio_mute();
                    self.audio = probe_audio();
                }
                Action::Redraw
            }
            Control::VolumeSlider => Action::Ignore,
            Control::AudioSink(idx) => {
                if let Some(id) = self.sinks.get(idx).map(|s| s.id) {
                    if let Some(tx) = self.tx.clone() {
                        std::thread::spawn(move || {
                            let ok = set_default_audio_sink(id);
                            let sinks = probe_audio_sinks();
                            let audio = probe_audio();
                            let _ = tx.send(PopupMessage::SoundUpdated(
                                ok,
                                audio,
                                Some(sinks),
                                None,
                                None,
                            ));
                        });
                    } else {
                        self.error = !set_default_audio_sink(id);
                        self.sinks = probe_audio_sinks();
                        self.audio = probe_audio();
                    }
                }
                Action::Redraw
            }
            Control::MicMuteToggle => {
                let next_mute = !self.mic.muted;
                self.mic.muted = next_mute;
                if let Some(tx) = self.tx.clone() {
                    std::thread::spawn(move || {
                        let ok = set_mic_mute(next_mute);
                        let _ = tx.send(PopupMessage::SoundUpdated(
                            ok,
                            probe_audio(),
                            None,
                            Some(probe_mic_audio()),
                            None,
                        ));
                    });
                } else {
                    self.error = !set_mic_mute(next_mute);
                    self.mic = probe_mic_audio();
                }
                Action::Redraw
            }
            Control::AudioSource(idx) => {
                if let Some(id) = self.sources.get(idx).map(|s| s.id) {
                    if let Some(tx) = self.tx.clone() {
                        std::thread::spawn(move || {
                            let ok = set_default_audio_sink(id);
                            let sources = probe_audio_sources();
                            let mic = probe_mic_audio();
                            let _ = tx.send(PopupMessage::SoundUpdated(
                                ok,
                                probe_audio(),
                                None,
                                Some(mic),
                                Some(sources),
                            ));
                        });
                    } else {
                        self.error = !set_default_audio_sink(id);
                        self.sources = probe_audio_sources();
                        self.mic = probe_mic_audio();
                    }
                }
                Action::Redraw
            }
            Control::KeyboardLayout(idx) => {
                if let Some(xkb) = self.layouts.get(idx).map(|l| l.xkb.clone()) {
                    self.error = !select_keyboard_layout(&xkb);
                    return Action::Close;
                }
                Action::Redraw
            }
            Control::Settings => {
                let section = match self.kind {
                    StatusKind::Wifi => Some("network"),
                    StatusKind::Bluetooth => Some("bluetooth"),
                    StatusKind::Battery => Some("power"),
                    StatusKind::Sound => Some("sound"),
                    StatusKind::Input => Some("input"),
                };
                if let Some(sec) = section {
                    spawn_app("astra-settings", &["--section", sec]);
                } else {
                    spawn_app("astra-settings", &[]);
                }
                Action::Close
            }
        }
    }

    fn preferred_size(&self) -> (i32, i32) {
        let row_h = 34;
        let div_h = 11;
        let sec_h = 20;
        let footer_h = 32;
        let err_h = if self.error { 22 } else { 0 };
        let body_h = match self.kind {
            StatusKind::Wifi => {
                let mut h = div_h + footer_h + err_h;
                if self.net.wired_connected {
                    h += row_h + div_h;
                }
                if self.net.wifi_enabled {
                    let rows = self.wifi_rows();
                    h += sec_h + (rows[0] + rows[1]) as i32 * row_h + div_h + 30 + div_h;
                }
                h
            }
            StatusKind::Bluetooth => {
                let mut h = div_h + footer_h + err_h;
                if self.bt.available && self.bt.powered {
                    let rows = self.known_bluetooth_devices().len().clamp(1, MAX_BLUETOOTH_ROWS);
                    h += sec_h + rows as i32 * row_h + div_h;
                } else {
                    h += 28 + div_h;
                }
                h
            }
            StatusKind::Battery => {
                if self.battery.is_some() {
                    38 + div_h + sec_h + row_h + div_h + footer_h + err_h
                } else {
                    32 + div_h + footer_h
                }
            }
            StatusKind::Sound => {
                let sink_rows = self.sinks.len().clamp(1, MAX_AUDIO_SINKS) as i32;
                let mut h = 30 + div_h + sec_h + sink_rows * row_h + div_h + footer_h + err_h;
                if !self.sources.is_empty() || self.mic.available {
                    let source_rows = self.sources.len().clamp(1, MAX_AUDIO_SOURCES) as i32;
                    h += sec_h + row_h + source_rows * row_h + div_h;
                }
                h
            }
            StatusKind::Input => self.layouts.len().max(1) as i32 * row_h + div_h + footer_h,
        };
        (
            POPOVER_WIDTH,
            2 * POPOVER_PADDING + POPOVER_HEADER_HEIGHT + body_h,
        )
    }

    fn draw_network_rows(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        viewport: Rect,
        group: usize,
        theme: Theme,
    ) {
        let nets = if group == 0 {
            self.known_networks()
        } else {
            self.other_networks()
        };
        let count = (viewport.3 / WIFI_ROW_HEIGHT) as usize;
        let first = self.wifi_offsets[group].min(nets.len().saturating_sub(count));
        let scroll = ScrollState {
            offset: first as i32 * WIFI_ROW_HEIGHT,
            viewport_size: viewport.3,
            content_size: nets.len() as i32 * WIFI_ROW_HEIGHT,
        };
        let width = viewport.2 - if scroll.max_offset() > 0 { 12 } else { 0 };
        if nets.is_empty() {
            let key = if group == 0 {
                "shell-wifi-not-connected"
            } else {
                "shell-wifi-no-networks"
            };
            canvas.label(
                viewport.inset(6, 0),
                &self.messages.get(key),
                Metrics::FONT_CAPTION,
                theme.secondary,
            );
        }
        for (row, (index, net)) in nets.iter().enumerate().skip(first).take(count).enumerate() {
            let bounds = Rect(
                viewport.0,
                viewport.1 + row as i32 * WIFI_ROW_HEIGHT,
                width,
                WIFI_ROW_HEIGHT,
            );
            let control = if group == 0 {
                Control::WifiNetwork(index)
            } else {
                Control::OtherWifiNetwork(index)
            };
            draw_popover_row(
                canvas,
                a11y,
                bounds,
                &PopoverRowSpec {
                    id: control.id(),
                    label: &net.ssid,
                    icon: Some(net.signal_icon()),
                    badge_text: None,
                    badge_active: net.active,
                    badge_warning: false,
                    trailing_icon: if net.active {
                        Some(UiIcon::Check)
                    } else {
                        net.secured.then_some(UiIcon::Lock)
                    },
                    trailing_text: None,
                    muted: false,
                    state: self.controls.state(control, control.id(), bounds, true),
                },
                theme,
            );
        }
        draw_scrollbar(
            canvas,
            a11y,
            WidgetId(90 + group as u64),
            viewport,
            scroll,
            theme,
        );
    }

    fn draw_wifi(&self, canvas: &mut Canvas<'_>, a11y: &mut A11yTree, inner: Rect, theme: Theme) {
        let mut y = inner.1;
        let title = self.messages.get(if self.connecting {
            "shell-wifi-connecting"
        } else {
            "shell-wifi"
        });

        let header = Rect(inner.0, y, inner.2, POPOVER_HEADER_HEIGHT);
        let (heading, switch) = header.split_right(44, 4);
        draw_popover_header(canvas, heading, &title, None, theme);
        let sw_rect = switch.inset(1, 0);
        draw_popover_switch(
            canvas,
            a11y,
            sw_rect,
            &ToggleSpec {
                id: Control::WifiSwitch.id(),
                label: &title,
                checked: self.net.wifi_enabled,
                indeterminate: false,
                state: self.controls.state(
                    Control::WifiSwitch,
                    Control::WifiSwitch.id(),
                    sw_rect,
                    self.net.available,
                ),
                progress: None,
                lift: None,
            },
            theme,
        );
        y += POPOVER_HEADER_HEIGHT;

        draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
        y += 11;

        if self.net.wired_connected {
            let wired_rect = Rect(inner.0, y, inner.2, WIFI_ROW_HEIGHT);
            let wired_name = self
                .net
                .wired_name
                .as_deref()
                .unwrap_or("Ethernet");
            let wired_status = self.messages.get("shell-wired-connected");
            draw_popover_row(
                canvas,
                a11y,
                wired_rect,
                &PopoverRowSpec {
                    id: WidgetId(99),
                    label: wired_name,
                    icon: Some(UiIcon::Ethernet),
                    badge_text: None,
                    badge_active: true,
                    badge_warning: false,
                    trailing_icon: Some(UiIcon::Check),
                    trailing_text: Some(&wired_status),
                    muted: false,
                    state: ControlState::default(),
                },
                theme,
            );
            y += WIFI_ROW_HEIGHT;
            draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
            y += 11;
        }

        if self.net.wifi_enabled {
            draw_popover_section(
                canvas,
                Rect(inner.0, y, inner.2, 20),
                &self.messages.get("shell-wifi-known-networks"),
                theme,
            );
            y += 20;

            let rows = self.wifi_rows();
            let known_bounds = Rect(inner.0, y, inner.2, rows[0] as i32 * WIFI_ROW_HEIGHT);
            self.draw_network_rows(canvas, a11y, known_bounds, 0, theme);
            y += known_bounds.3;
            draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
            y += 11;

            let other_row = Rect(inner.0, y, inner.2, 30);
            draw_popover_row(
                canvas,
                a11y,
                other_row,
                &PopoverRowSpec {
                    id: Control::OtherNetworksToggle.id(),
                    label: &self.messages.get("shell-wifi-other-networks"),
                    icon: None,
                    badge_text: None,
                    badge_active: false,
                    badge_warning: false,
                    trailing_icon: Some(if self.show_other_networks {
                        UiIcon::ChevronDown
                    } else {
                        UiIcon::ChevronRight
                    }),
                    trailing_text: None,
                    muted: true,
                    state: self.controls.state(
                        Control::OtherNetworksToggle,
                        Control::OtherNetworksToggle.id(),
                        other_row,
                        true,
                    ),
                },
                theme,
            );
            y += 30;

            let other_bounds = Rect(inner.0, y, inner.2, rows[1] as i32 * WIFI_ROW_HEIGHT);
            if self.show_other_networks {
                self.draw_network_rows(canvas, a11y, other_bounds, 1, theme);
                y += other_bounds.3;
            }
            self.wifi_viewports.set([known_bounds, other_bounds]);

            draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
            y += 11;
        }

        let footer = Rect(inner.0, y, inner.2, 32);
        draw_popover_row(
            canvas,
            a11y,
            footer,
            &PopoverRowSpec {
                id: Control::Settings.id(),
                label: &self.messages.get("shell-wifi-settings"),
                icon: None,
                badge_text: None,
                badge_active: false,
                badge_warning: false,
                trailing_icon: None,
                trailing_text: None,
                muted: false,
                state: self
                    .controls
                    .state(Control::Settings, Control::Settings.id(), footer, true),
            },
            theme,
        );
        if self.error {
            canvas.label(
                Rect(inner.0 + 6, footer.1 + footer.3 + 2, inner.2 - 12, 18),
                &self.messages.get("shell-control-failed"),
                Metrics::FONT_CAPTION,
                theme.danger,
            );
        }
    }

    fn draw_bluetooth(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        inner: Rect,
        theme: Theme,
    ) {
        let mut y = inner.1;
        let title = self.messages.get("shell-bluetooth");
        let header = Rect(inner.0, y, inner.2, POPOVER_HEADER_HEIGHT);
        let (heading, switch) = header.split_right(44, 4);
        draw_popover_header(canvas, heading, &title, None, theme);
        let sw_rect = switch.inset(1, 0);
        draw_popover_switch(
            canvas,
            a11y,
            sw_rect,
            &ToggleSpec {
                id: Control::BluetoothSwitch.id(),
                label: &title,
                checked: self.bt.powered,
                indeterminate: false,
                state: self.controls.state(
                    Control::BluetoothSwitch,
                    Control::BluetoothSwitch.id(),
                    sw_rect,
                    self.bt.available,
                ),
                progress: None,
                lift: None,
            },
            theme,
        );
        y += POPOVER_HEADER_HEIGHT;

        draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
        y += 11;

        if !self.bt.available || !self.bt.powered {
            let msg = if !self.bt.available {
                self.messages.get("shell-bluetooth-unavailable")
            } else {
                self.messages.get("shell-bluetooth-off")
            };
            canvas.label(
                Rect(inner.0 + 6, y + 4, inner.2 - 12, 22),
                &msg,
                Metrics::FONT_CAPTION,
                theme.secondary,
            );
            y += 28;
        } else {
            draw_popover_section(
                canvas,
                Rect(inner.0, y, inner.2, 20),
                &self.messages.get("shell-bluetooth-devices"),
                theme,
            );
            y += 20;

            let known = self.known_bluetooth_devices();
            let visible = known.len().clamp(1, MAX_BLUETOOTH_ROWS);
            let viewport = Rect(inner.0, y, inner.2, visible as i32 * WIFI_ROW_HEIGHT);
            self.bt_viewport.set(viewport);
            if known.is_empty() {
                canvas.label(
                    viewport.inset(6, 0),
                    &self.messages.get("shell-bluetooth-none"),
                    Metrics::FONT_CAPTION,
                    theme.secondary,
                );
            } else {
                let first = self.bt_offset.min(known.len().saturating_sub(visible));
                let scroll = ScrollState {
                    offset: first as i32 * WIFI_ROW_HEIGHT,
                    viewport_size: viewport.3,
                    content_size: known.len() as i32 * WIFI_ROW_HEIGHT,
                };
                let width = viewport.2 - if scroll.max_offset() > 0 { 12 } else { 0 };
                for (row, (idx, dev)) in known
                    .iter()
                    .enumerate()
                    .skip(first)
                    .take(visible)
                    .enumerate()
                {
                    let bounds = Rect(
                        viewport.0,
                        viewport.1 + row as i32 * WIFI_ROW_HEIGHT,
                        width,
                        WIFI_ROW_HEIGHT,
                    );
                    let busy = self.bt_busy_path.as_deref() == Some(dev.object_path.as_str());
                    let battery_str = dev.battery_pct.map(|p| format!("{p}%"));
                    let trailing_text = if busy {
                        Some(self.messages.get("shell-bluetooth-connecting"))
                    } else {
                        battery_str
                    };
                    let ctrl = Control::BluetoothDevice(idx);
                    draw_popover_row(
                        canvas,
                        a11y,
                        bounds,
                        &PopoverRowSpec {
                            id: ctrl.id(),
                            label: &dev.name,
                            icon: Some(dev.ui_icon()),
                            badge_text: None,
                            badge_active: dev.connected,
                            badge_warning: false,
                            trailing_icon: dev.connected.then_some(UiIcon::Check),
                            trailing_text: trailing_text.as_deref(),
                            muted: !dev.connected,
                            state: self.controls.state(
                                ctrl,
                                ctrl.id(),
                                bounds,
                                self.bt_busy_path.is_none(),
                            ),
                        },
                        theme,
                    );
                }
                draw_scrollbar(canvas, a11y, WidgetId(95), viewport, scroll, theme);
            }
            y += viewport.3;
        }

        draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
        y += 11;

        let footer = Rect(inner.0, y, inner.2, 32);
        draw_popover_row(
            canvas,
            a11y,
            footer,
            &PopoverRowSpec {
                id: Control::Settings.id(),
                label: &self.messages.get("shell-bluetooth-settings"),
                icon: None,
                badge_text: None,
                badge_active: false,
                badge_warning: false,
                trailing_icon: None,
                trailing_text: None,
                muted: false,
                state: self
                    .controls
                    .state(Control::Settings, Control::Settings.id(), footer, true),
            },
            theme,
        );
        if self.error {
            canvas.label(
                Rect(inner.0 + 6, footer.1 + footer.3 + 2, inner.2 - 12, 18),
                &self.messages.get("shell-control-failed"),
                Metrics::FONT_CAPTION,
                theme.danger,
            );
        }
    }

    fn draw_battery(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        inner: Rect,
        theme: Theme,
    ) {
        let mut y = inner.1;
        let title = self.messages.get("shell-battery");

        let percent = self.battery.map(|battery| format!("{}%", battery.percent));
        draw_popover_header(
            canvas,
            Rect(inner.0, y, inner.2, POPOVER_HEADER_HEIGHT),
            &title,
            percent.as_deref(),
            theme,
        );
        y += POPOVER_HEADER_HEIGHT;

        if let Some(battery) = self.battery {
            // Power source + status block (no bulky progress bar).
            canvas.label(
                Rect(inner.0 + 6, y + 2, inner.2 - 12, 17),
                &battery.power_source_label(&self.messages),
                Metrics::FONT_CAPTION,
                theme.secondary,
            );
            canvas.label(
                Rect(inner.0 + 6, y + 19, inner.2 - 12, 17),
                &battery.status(&self.messages),
                Metrics::FONT_CAPTION,
                theme.secondary,
            );
            y += 38;

            draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
            y += 11;

            draw_popover_section(
                canvas,
                Rect(inner.0, y, inner.2, 20),
                &self.messages.get("shell-battery-energy-mode"),
                theme,
            );
            y += 20;

            let lp_row = Rect(inner.0, y, inner.2, 34);
            let lp_active = self.low_power == Some(true);
            let lp_enabled = self.low_power.is_some();
            draw_popover_row(
                canvas,
                a11y,
                lp_row,
                &PopoverRowSpec {
                    id: Control::LowPower.id(),
                    label: &self.messages.get("shell-battery-low-power"),
                    icon: Some(UiIcon::BatteryLow),
                    badge_text: None,
                    badge_active: false,
                    badge_warning: lp_active,
                    trailing_icon: lp_active.then_some(UiIcon::Check),
                    trailing_text: None,
                    muted: false,
                    state: self.controls.state(
                        Control::LowPower,
                        Control::LowPower.id(),
                        lp_row,
                        lp_enabled,
                    ),
                },
                theme,
            );
            y += 34;
        } else {
            canvas.label(
                Rect(inner.0 + 6, y + 4, inner.2 - 12, 24),
                &self.messages.get("shell-battery-missing"),
                Metrics::FONT_SECONDARY,
                theme.secondary,
            );
            y += 32;
        }

        draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
        y += 11;

        let footer = Rect(inner.0, y, inner.2, 32);
        draw_popover_row(
            canvas,
            a11y,
            footer,
            &PopoverRowSpec {
                id: Control::Settings.id(),
                label: &self.messages.get("shell-battery-settings"),
                icon: None,
                badge_text: None,
                badge_active: false,
                badge_warning: false,
                trailing_icon: None,
                trailing_text: None,
                muted: false,
                state: self
                    .controls
                    .state(Control::Settings, Control::Settings.id(), footer, true),
            },
            theme,
        );
    }

    fn draw_sound(&self, canvas: &mut Canvas<'_>, a11y: &mut A11yTree, inner: Rect, theme: Theme) {
        let mut y = inner.1;
        let title = self.messages.get("shell-sound");
        let pct = self.volume_preview.unwrap_or(self.audio.volume_pct);
        let right_text = if !self.audio.available {
            self.messages.get("shell-control-unavailable")
        } else if self.audio.muted {
            self.messages.get("shell-muted")
        } else {
            format!("{pct}%")
        };

        draw_popover_header(
            canvas,
            Rect(inner.0, y, inner.2, POPOVER_HEADER_HEIGHT),
            &title,
            Some(&right_text),
            theme,
        );
        y += POPOVER_HEADER_HEIGHT;

        // Sleek pill volume slider (left speaker acts as quick mute toggle).
        let slider_row = Rect(inner.0 + 6, y, inner.2 - 12, 30);
        let mute_hit = Rect(slider_row.0 - 2, slider_row.1, 22, slider_row.3);
        let _mute_state = self.controls.state(
            Control::MuteToggle,
            Control::MuteToggle.id(),
            mute_hit,
            self.audio.available,
        );
        let track = pill_slider_track(slider_row, true, true);
        self.slider_track.set(track);
        let track_hit = Rect(track.0 - 4, slider_row.1, track.2 + 8, slider_row.3);
        let mut sl_state = self.controls.state(
            Control::VolumeSlider,
            Control::VolumeSlider.id(),
            track_hit,
            self.audio.available,
        );
        sl_state.pressed = self.volume_preview.is_some();
        let left_icon = if self.audio.muted {
            UiIcon::VolumeMute
        } else {
            UiIcon::VolumeZero
        };
        draw_pill_slider(
            canvas,
            a11y,
            slider_row,
            &PillSliderSpec {
                id: Control::VolumeSlider.id(),
                label: &title,
                value: if self.audio.muted {
                    0.0
                } else {
                    f32::from(pct) / 100.0
                },
                left_icon: Some(left_icon),
                right_icon: Some(UiIcon::Volume),
                state: sl_state,
            },
            theme,
        );
        y += 30;

        draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
        y += 11;

        draw_popover_section(
            canvas,
            Rect(inner.0, y, inner.2, 20),
            &self.messages.get("shell-sound-output"),
            theme,
        );
        y += 20;

        if self.sinks.is_empty() {
            let row = Rect(inner.0, y, inner.2, 34);
            draw_popover_row(
                canvas,
                a11y,
                row,
                &PopoverRowSpec {
                    id: WidgetId(399),
                    label: &self.messages.get("shell-sound-no-output"),
                    icon: Some(UiIcon::VolumeMute),
                    badge_text: None,
                    badge_active: false,
                    badge_warning: false,
                    trailing_icon: None,
                    trailing_text: None,
                    muted: true,
                    state: ControlStateDisabled(),
                },
                theme,
            );
            y += 34;
        } else {
            for (i, sink) in self.sinks.iter().take(MAX_AUDIO_SINKS).enumerate() {
                let row = Rect(inner.0, y, inner.2, 34);
                let ctrl = Control::AudioSink(i);
                draw_popover_row(
                    canvas,
                    a11y,
                    row,
                    &PopoverRowSpec {
                        id: ctrl.id(),
                        label: &sink.name,
                        icon: Some(UiIcon::Volume),
                        badge_text: None,
                        badge_active: sink.active,
                        badge_warning: false,
                        trailing_icon: sink.active.then_some(UiIcon::Check),
                        trailing_text: None,
                        muted: false,
                        state: self.controls.state(ctrl, ctrl.id(), row, true),
                    },
                    theme,
                );
                y += 34;
            }
        }

        draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
        y += 11;

        if !self.sources.is_empty() || self.mic.available {
            draw_popover_section(
                canvas,
                Rect(inner.0, y, inner.2, 20),
                &self.messages.get("shell-sound-input"),
                theme,
            );
            y += 20;

            let mic_row = Rect(inner.0, y, inner.2, 34);
            let mic_label = if self.mic.muted {
                self.messages.get("shell-sound-mic-muted")
            } else {
                let pct_s = self.mic.volume_pct.to_string();
                self.messages
                    .get_with_args("shell-sound-mic-active", &[("pct", &pct_s)])
            };
            draw_popover_row(
                canvas,
                a11y,
                mic_row,
                &PopoverRowSpec {
                    id: Control::MicMuteToggle.id(),
                    label: &mic_label,
                    icon: Some(if self.mic.muted {
                        UiIcon::VolumeMute
                    } else {
                        UiIcon::Volume
                    }),
                    badge_text: None,
                    badge_active: !self.mic.muted && self.mic.available,
                    badge_warning: self.mic.muted,
                    trailing_icon: None,
                    trailing_text: None,
                    muted: self.mic.muted,
                    state: self.controls.state(
                        Control::MicMuteToggle,
                        Control::MicMuteToggle.id(),
                        mic_row,
                        self.mic.available,
                    ),
                },
                theme,
            );
            y += 34;

            if self.sources.is_empty() {
                let row = Rect(inner.0, y, inner.2, 34);
                draw_popover_row(
                    canvas,
                    a11y,
                    row,
                    &PopoverRowSpec {
                        id: WidgetId(398),
                        label: &self.messages.get("shell-sound-no-input"),
                        icon: Some(UiIcon::VolumeMute),
                        badge_text: None,
                        badge_active: false,
                        badge_warning: false,
                        trailing_icon: None,
                        trailing_text: None,
                        muted: true,
                        state: ControlStateDisabled(),
                    },
                    theme,
                );
                y += 34;
            } else {
                for (i, source) in self.sources.iter().take(MAX_AUDIO_SOURCES).enumerate() {
                    let row = Rect(inner.0, y, inner.2, 34);
                    let ctrl = Control::AudioSource(i);
                    draw_popover_row(
                        canvas,
                        a11y,
                        row,
                        &PopoverRowSpec {
                            id: ctrl.id(),
                            label: &source.name,
                            icon: Some(UiIcon::VolumeMid),
                            badge_text: None,
                            badge_active: source.active,
                            badge_warning: false,
                            trailing_icon: source.active.then_some(UiIcon::Check),
                            trailing_text: None,
                            muted: false,
                            state: self.controls.state(ctrl, ctrl.id(), row, true),
                        },
                        theme,
                    );
                    y += 34;
                }
            }

            draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
            y += 11;
        }

        let footer = Rect(inner.0, y, inner.2, 32);
        draw_popover_row(
            canvas,
            a11y,
            footer,
            &PopoverRowSpec {
                id: Control::Settings.id(),
                label: &self.messages.get("shell-sound-settings"),
                icon: None,
                badge_text: None,
                badge_active: false,
                badge_warning: false,
                trailing_icon: None,
                trailing_text: None,
                muted: false,
                state: self
                    .controls
                    .state(Control::Settings, Control::Settings.id(), footer, true),
            },
            theme,
        );
    }

    fn draw_input(&self, canvas: &mut Canvas<'_>, a11y: &mut A11yTree, inner: Rect, theme: Theme) {
        let mut y = inner.1;
        draw_popover_header(
            canvas,
            Rect(inner.0, y, inner.2, POPOVER_HEADER_HEIGHT),
            &self.messages.get("shell-input-sources"),
            None,
            theme,
        );
        y += POPOVER_HEADER_HEIGHT;

        for (i, opt) in self.layouts.iter().enumerate() {
            let row = Rect(inner.0, y, inner.2, 34);
            let ctrl = Control::KeyboardLayout(i);
            draw_popover_row(
                canvas,
                a11y,
                row,
                &PopoverRowSpec {
                    id: ctrl.id(),
                    label: &opt.name,
                    icon: None,
                    badge_text: Some(&opt.short),
                    badge_active: opt.active,
                    badge_warning: false,
                    trailing_icon: opt.active.then_some(UiIcon::Check),
                    trailing_text: None,
                    muted: false,
                    state: self.controls.state(ctrl, ctrl.id(), row, true),
                },
                theme,
            );
            y += 34;
        }

        draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
        y += 11;

        let footer = Rect(inner.0, y, inner.2, 32);
        draw_popover_row(
            canvas,
            a11y,
            footer,
            &PopoverRowSpec {
                id: Control::Settings.id(),
                label: &self.messages.get("shell-input-settings"),
                icon: None,
                badge_text: None,
                badge_active: false,
                badge_warning: false,
                trailing_icon: None,
                trailing_text: None,
                muted: false,
                state: self
                    .controls
                    .state(Control::Settings, Control::Settings.id(), footer, true),
            },
            theme,
        );
    }
}

#[allow(non_snake_case)]
fn ControlStateDisabled() -> astra_ui::ControlState {
    astra_ui::ControlState {
        disabled: true,
        ..astra_ui::ControlState::default()
    }
}

impl App for StatusPopup {
    type Message = PopupMessage;

    fn input_region(&self) -> Option<Rect> {
        if self.password_prompt.is_some() {
            return Some(Rect(0, 0, self.size.0, self.size.1));
        }
        let bounds = self.bounds.get();
        if bounds.2 > 0 && bounds.3 > 0 {
            Some(bounds)
        } else {
            Some(Rect(0, 0, 0, 0))
        }
    }

    fn layer_placement(&self) -> Option<LayerPlacement> {
        let compact = self.compact_placement?;
        if self.password_prompt.is_some() {
            Some(LayerPlacement {
                anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
                size: (0, 0),
                exclusive_zone: -1,
                margin: (0, 0, 0, 0),
            })
        } else {
            Some(compact)
        }
    }

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(w, h) => self.size = (w, h),
            Event::AppearanceChanged(next) => self.appearance = next,
            Event::Message(PopupMessage::InitialWifi(net, networks)) => {
                let mut cache = ShellCache::load();
                cache.network = net.clone();
                cache.save();
                self.net = net;
                self.wifi_networks = networks;
            }
            Event::Message(PopupMessage::WifiNetworks(networks)) => {
                self.wifi_networks = networks;
            }
            Event::Message(PopupMessage::WifiToggled(ok, net, networks)) => {
                self.error = !ok;
                let mut cache = ShellCache::load();
                cache.network = net.clone();
                cache.save();
                self.net = net;
                self.wifi_networks = networks;
            }
            Event::Message(PopupMessage::InitialBluetooth(summary, devices)) => {
                let mut cache = ShellCache::load();
                cache.bluetooth = summary.clone();
                cache.save();
                self.bt = summary;
                self.bt_devices = devices;
            }
            Event::Message(PopupMessage::BluetoothUpdated(ok, summary, devices)) => {
                self.error = !ok;
                self.bt_busy_path = None;
                let mut cache = ShellCache::load();
                cache.bluetooth = summary.clone();
                cache.save();
                self.bt = summary;
                self.bt_devices = devices;
            }
            Event::Message(PopupMessage::InitialSound(audio, sinks, mic, sources)) => {
                let mut cache = ShellCache::load();
                cache.audio = audio.clone();
                cache.save();
                self.audio = audio;
                self.sinks = sinks;
                self.mic = mic;
                self.sources = sources;
            }
            Event::Message(PopupMessage::SoundUpdated(ok, audio, sinks, mic, sources)) => {
                self.error = !ok;
                let mut cache = ShellCache::load();
                cache.audio = audio.clone();
                cache.save();
                self.audio = audio;
                if let Some(sinks) = sinks {
                    self.sinks = sinks;
                }
                if let Some(mic) = mic {
                    self.mic = mic;
                }
                if let Some(sources) = sources {
                    self.sources = sources;
                }
            }
            Event::Message(PopupMessage::InitialLowPower(low_power)) => {
                self.low_power = low_power;
            }
            Event::Message(PopupMessage::LowPowerUpdated(ok, low_power)) => {
                self.error = !ok;
                self.low_power = low_power;
            }
            Event::Message(PopupMessage::Battery(next)) if next != self.battery => {
                self.battery = next
            }
            Event::Message(PopupMessage::Connected(network, result)) => {
                return self.connection_result(network, result);
            }
            event if self.password_prompt.is_some() => return self.password_event(event),
            Event::Key(key, _) if self.connecting && key.keysym == Keysym::Escape => {
                return Action::Close;
            }
            _ if self.connecting => return Action::Ignore,
            Event::Pointer(Pointer::Scroll(delta), x, y) if self.kind == StatusKind::Bluetooth => {
                if delta != 0.0 && self.bt_viewport.get().contains(x, y) {
                    let count = self.known_bluetooth_devices().len();
                    let max_off = count.saturating_sub(MAX_BLUETOOTH_ROWS);
                    let cur = self.bt_offset.min(max_off);
                    let next = cur
                        .saturating_add_signed(if delta > 0.0 { 1 } else { -1 })
                        .min(max_off);
                    if cur != next {
                        self.bt_offset = next;
                        return Action::Redraw;
                    }
                }
                return Action::Ignore;
            }
            Event::Pointer(Pointer::Scroll(delta), x, y) if self.kind == StatusKind::Wifi => {
                if delta != 0.0
                    && let Some(group) = self
                        .wifi_viewports
                        .get()
                        .iter()
                        .position(|r| r.contains(x, y))
                {
                    return if self.scroll_wifi(group, if delta > 0.0 { 1 } else { -1 }) {
                        Action::Redraw
                    } else {
                        Action::Ignore
                    };
                }
                return Action::Ignore;
            }
            Event::Pointer(Pointer::Move, x, y) => {
                self.controls.pointer = Some((x, y));
                if self.volume_preview.is_some() {
                    self.preview_volume(x);
                }
            }
            Event::Pointer(Pointer::Leave, _, _) => self.controls.pointer = None,
            Event::Pointer(Pointer::Press | Pointer::SecondaryPress, x, y) => {
                if !self.bounds.get().contains(x, y) {
                    return Action::Close;
                }
                self.controls.press(x, y);
                if self.controls.pressed == Some(Control::VolumeSlider) {
                    self.preview_volume(x);
                }
            }
            Event::Pointer(Pointer::Release, x, y) => {
                let clicked = self.controls.release(x, y);
                if self.volume_preview.is_some() {
                    self.preview_volume(x);
                    if let Some(value) = self.volume_preview.take() {
                        self.error = !self.set_volume(value);
                    }
                } else if let Some(control) = clicked {
                    return self.activate(control);
                }
            }
            Event::Key(key, modifiers) => {
                if key.keysym == Keysym::Escape {
                    return Action::Close;
                }
                if key.keysym == Keysym::Down {
                    if self.move_wifi_focus(1) {
                        return Action::Redraw;
                    }
                    self.controls
                        .tab(Keysym::Tab, astra_ui::Modifiers::default());
                    return Action::Redraw;
                }
                if key.keysym == Keysym::Up {
                    if self.move_wifi_focus(-1) {
                        return Action::Redraw;
                    }
                    self.controls
                        .tab(Keysym::ISO_Left_Tab, astra_ui::Modifiers::default());
                    return Action::Redraw;
                }
                if self.controls.tab(key.keysym, modifiers) {
                    return Action::Redraw;
                }
                self.controls.keyboard = true;
                if let Some(control) = self.controls.focused() {
                    if matches!(
                        key.keysym,
                        Keysym::Return | Keysym::KP_Enter | Keysym::space
                    ) {
                        return self.activate(control);
                    }
                    if control == Control::VolumeSlider
                        && let Some(next) = slider_key_step(
                            f32::from(self.audio.volume_pct) / 100.0,
                            key.keysym,
                            0.05,
                        )
                    {
                        self.error = !self.set_volume((next * 100.0).round() as u8);
                        return Action::Redraw;
                    }
                }
                return Action::Ignore;
            }
            _ => return Action::Ignore,
        }
        Action::Redraw
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        if let Some(prompt) = &self.password_prompt {
            self.glass.clear();
            prompt.draw(canvas, &self.messages, self.appearance, self.connecting);
            return;
        }
        self.wifi_viewports.set([Rect::default(); 2]);
        self.bt_viewport.set(Rect::default());
        let preferred = self.preferred_size();
        let anchor = if self.anchor_x == 0 {
            self.size.0
        } else {
            self.anchor_x
        };
        let rect = popover_bounds(self.size, anchor, preferred);
        self.bounds.set(rect);
        self.glass.sync_popover(rect, self.appearance);
        self.controls.begin_frame();
        let theme = Theme::for_status_popover(self.appearance.mode);
        let mut a11y = A11yTree::default();
        let title = self.messages.get(self.kind.title_key());
        let material = self.glass.material(self.appearance);
        let compositor_glass = self.glass.supports_blur() && !material.reduced_transparency;
        let inner = draw_popover_glass(
            canvas,
            &mut a11y,
            rect,
            &PopoverSpec {
                id: WidgetId(1),
                name: &title,
                pointer: self.controls.pointer,
            },
            theme,
            material,
            compositor_glass,
        );

        canvas.with_clip(inner, |canvas| match self.kind {
            StatusKind::Wifi => self.draw_wifi(canvas, &mut a11y, inner, theme),
            StatusKind::Bluetooth => self.draw_bluetooth(canvas, &mut a11y, inner, theme),
            StatusKind::Battery => self.draw_battery(canvas, &mut a11y, inner, theme),
            StatusKind::Sound => self.draw_sound(canvas, &mut a11y, inner, theme),
            StatusKind::Input => self.draw_input(canvas, &mut a11y, inner, theme),
        });
    }
}

pub fn run_status_popup(
    kind: StatusKind,
    anchor_x: i32,
    appearance: Appearance,
    locale: &str,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let mut app = StatusPopup::new(kind, anchor_x, appearance, locale, snapshot.is_none());
    // Provide clean realistic preview data in offline snapshots when host hardware/daemons are absent.
    if snapshot.is_some() {
        match kind {
            StatusKind::Wifi if app.wifi_networks.is_empty() => {
                app.net.available = true;
                app.net.wifi_enabled = true;
                app.net.wifi_connected = true;
                app.net.wifi_signal = Some(92);
                app.wifi_networks = vec![
                    WifiNetwork {
                        ssid: "Astra Home 5G".into(),
                        signal: 92,
                        secured: true,
                        active: true,
                        known: true,
                    },
                    WifiNetwork {
                        ssid: "Studio Guest".into(),
                        signal: 64,
                        secured: true,
                        active: false,
                        known: true,
                    },
                    WifiNetwork {
                        ssid: "CoffeeSpot".into(),
                        signal: 45,
                        secured: false,
                        active: false,
                        known: false,
                    },
                ];
            }
            StatusKind::Bluetooth if !app.bt.available => {
                app.bt = BluetoothSummary {
                    available: true,
                    powered: true,
                    connected_device: Some("Studio Buds".into()),
                    connected_count: 1,
                };
                app.bt_devices = vec![
                    BluetoothDevice {
                        object_path: "/org/bluez/hci0/dev_1".into(),
                        address: "77:88:99:AA:BB:CC".into(),
                        name: "Studio Buds".into(),
                        icon: "audio-headset".into(),
                        paired: true,
                        trusted: true,
                        connected: true,
                        battery_pct: Some(85),
                    },
                    BluetoothDevice {
                        object_path: "/org/bluez/hci0/dev_2".into(),
                        address: "11:22:33:44:55:66".into(),
                        name: "Keychron K3".into(),
                        icon: "input-keyboard".into(),
                        paired: true,
                        trusted: true,
                        connected: false,
                        battery_pct: Some(72),
                    },
                ];
            }
            StatusKind::Battery if app.battery.is_none() => {
                app.battery = Some(Battery {
                    percent: 80,
                    state: battery::ChargeState::Full,
                    ac_online: true,
                });
                app.low_power = Some(false);
            }
            StatusKind::Sound if !app.audio.available => {
                app.audio = AudioSummary {
                    available: true,
                    volume_pct: 72,
                    muted: false,
                };
                app.sinks = vec![
                    AudioSink {
                        id: 52,
                        name: "Built-in Speakers".into(),
                        active: true,
                    },
                    AudioSink {
                        id: 58,
                        name: "Studio Headphones".into(),
                        active: false,
                    },
                ];
                app.mic = AudioSummary {
                    available: true,
                    volume_pct: 85,
                    muted: false,
                };
                app.sources = vec![
                    AudioSink {
                        id: 60,
                        name: "Built-in Microphone".into(),
                        active: true,
                    },
                    AudioSink {
                        id: 61,
                        name: "USB Headset Mic".into(),
                        active: false,
                    },
                ];
            }
            _ => {}
        }
    }

    let result = if let Some(path) = snapshot {
        render_offscreen(1280, 800, 1, |canvas| {
            super::draw_astra_wallpaper(canvas, 1280, 800);
            app.draw(canvas);
        })
        .and_then(|surface| {
            surface.save_png(&path)?;
            Ok(())
        })
    } else {
        let (tx, rx) = channel::channel();
        app.tx = Some(tx.clone());
        match kind {
            StatusKind::Wifi => {
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let net = probe_network();
                    let networks = if net.wifi_enabled {
                        probe_wifi_networks(false)
                    } else {
                        Vec::new()
                    };
                    let _ = tx.send(PopupMessage::InitialWifi(net, networks));
                });
            }
            StatusKind::Bluetooth => {
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let (summary, devices) = probe_bluetooth_devices();
                    let _ = tx.send(PopupMessage::InitialBluetooth(summary, devices));
                });
            }
            StatusKind::Sound => {
                let tx = tx.clone();
                std::thread::spawn(move || {
                    let (audio, sinks, mic, sources) = std::thread::scope(|s| {
                        let a = s.spawn(probe_audio);
                        let k = s.spawn(probe_audio_sinks);
                        let m = s.spawn(probe_mic_audio);
                        let r = s.spawn(probe_audio_sources);
                        (
                            a.join().unwrap_or_default(),
                            k.join().unwrap_or_default(),
                            m.join().unwrap_or_default(),
                            r.join().unwrap_or_default(),
                        )
                    });
                    let _ = tx.send(PopupMessage::InitialSound(audio, sinks, mic, sources));
                });
            }
            StatusKind::Battery => {
                let tx_init = tx.clone();
                std::thread::spawn(move || {
                    let _ = tx_init.send(PopupMessage::InitialLowPower(probe_low_power()));
                });
                std::thread::spawn(move || {
                    loop {
                        std::thread::sleep(Duration::from_secs(5));
                        if tx.send(PopupMessage::Battery(battery::probe())).is_err() {
                            break;
                        }
                    }
                });
            }
            StatusKind::Input => {}
        }
        let (screen_w, screen_h) = app.glass.screen_size();
        let surf_w = 340_i32.min(screen_w);
        let surf_h = 540_i32.min(screen_h);
        let surf_x = if anchor_x == 0 {
            (screen_w - surf_w).max(0)
        } else {
            (anchor_x - surf_w / 2).clamp(0, (screen_w - surf_w).max(0))
        };
        app.anchor_x = if anchor_x == 0 { 0 } else { anchor_x - surf_x };
        app.size = (surf_w, surf_h);
        let placement = LayerPlacement {
            anchor: Anchor::TOP | Anchor::LEFT,
            size: (surf_w as u32, surf_h as u32),
            exclusive_zone: -1,
            margin: (0, 0, 0, surf_x),
        };
        app.compact_placement = Some(placement);
        let worker = app.worker.clone();
        let result = run_layer(
            popup_layer_options(
                NAMESPACE,
                placement.anchor,
                placement.size,
                placement.margin,
            ),
            app,
            rx,
        );
        // Hiding the dialog must not abort the final save after authentication.
        if let Some(handle) = worker.take() {
            let _ = handle.join();
        }
        result
    };
    if let Err(err) = result {
        eprintln!("astra-shell status popup: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_popups_share_panel_geometry_and_register_the_footer() {
        for kind in [
            StatusKind::Wifi,
            StatusKind::Bluetooth,
            StatusKind::Battery,
            StatusKind::Sound,
            StatusKind::Input,
        ] {
            let mut popup = StatusPopup::new(kind, 600, Appearance::default(), "uk", false);
            popup.size = (640, 480);
            render_offscreen(640, 480, 1, |canvas| popup.draw(canvas)).unwrap();
            let bounds = popup.bounds.get();
            assert_eq!(bounds.0 + bounds.2, 640 - astra_ui::PANEL_POPOVER_MARGIN);
            assert_eq!(bounds.1, astra_ui::PANEL_POPOVER_TOP);
            assert_eq!(bounds.2, POPOVER_WIDTH);
            popup.controls.focus(Control::Settings.id());
            assert_eq!(popup.controls.focused(), Some(Control::Settings));
        }
    }

    #[test]
    fn mouse_open_focus_event_does_not_enable_keyboard_focus_ring() {
        let mut popup = StatusPopup::new(StatusKind::Wifi, 980, Appearance::default(), "en", false);
        assert!(!popup.controls.keyboard);
        popup.event(Event::Focus(true));
        assert!(!popup.controls.keyboard);
        popup.event(Event::Key(
            astra_ui::KeyEvent {
                raw_code: 15,
                keysym: Keysym::Tab,
                utf8: None,
                time: 0,
            },
            astra_ui::Modifiers::default(),
        ));
        assert!(popup.controls.keyboard);

        // Right-clicking outside the popup closes it immediately.
        render_offscreen(1280, 800, 1, |canvas| popup.draw(canvas)).unwrap();
        let action = popup.event(Event::Pointer(Pointer::SecondaryPress, 10, 400));
        assert!(matches!(action, Action::Close));
    }

    #[test]
    fn wifi_wheel_and_keyboard_reach_entries_beyond_the_first_four() {
        let mut popup = StatusPopup::new(StatusKind::Wifi, 980, Appearance::default(), "en", false);
        popup.net.wifi_enabled = true;
        popup.show_other_networks = true;
        popup.wifi_networks = (0..16)
            .map(|i| WifiNetwork {
                ssid: format!("Network {i}"),
                signal: 70,
                secured: false,
                active: false,
                known: i < 8,
            })
            .collect();
        let draw = |popup: &StatusPopup| render_offscreen(1280, 800, 1, |c| popup.draw(c)).unwrap();
        draw(&popup);
        let bounds = popup.wifi_viewports.get()[1];
        popup.event(Event::Pointer(
            Pointer::Scroll(20.0),
            bounds.0 + 5,
            bounds.1 + 10,
        ));
        assert_eq!(popup.wifi_offsets, [0, 1]);
        draw(&popup);
        popup.controls.focus(Control::OtherWifiNetwork(4).id());
        assert!(popup.move_wifi_focus(1));
        draw(&popup);
        assert_eq!(popup.controls.focused(), Some(Control::OtherWifiNetwork(5)));
        assert_eq!(popup.wifi_offsets, [0, 2]);
    }

    #[test]
    fn all_four_status_popups_render_cleanly_in_all_locales() {
        for locale in ["en", "uk", "ru"] {
            for kind in [
                StatusKind::Wifi,
                StatusKind::Bluetooth,
                StatusKind::Battery,
                StatusKind::Sound,
                StatusKind::Input,
            ] {
                let mut popup = StatusPopup::new(kind, 960, Appearance::default(), locale, false);
                popup.net.available = true;
                popup.net.wifi_enabled = true;
                popup.wifi_networks = vec![WifiNetwork {
                    ssid: "Astra Test".into(),
                    signal: 85,
                    secured: true,
                    active: true,
                    known: true,
                }];
                popup.bt = BluetoothSummary {
                    available: true,
                    powered: true,
                    connected_device: Some("Studio Buds".into()),
                    connected_count: 1,
                };
                popup.bt_devices = vec![BluetoothDevice {
                    object_path: "/org/bluez/hci0/dev_1".into(),
                    address: "77:88:99:AA:BB:CC".into(),
                    name: "Studio Buds".into(),
                    icon: "audio-headset".into(),
                    paired: true,
                    trusted: true,
                    connected: true,
                    battery_pct: Some(88),
                }];
                popup.battery = Some(Battery {
                    percent: 80,
                    state: battery::ChargeState::Full,
                    ac_online: true,
                });
                popup.low_power = Some(false);
                popup.audio = AudioSummary {
                    available: true,
                    volume_pct: 65,
                    muted: false,
                };
                popup.sinks = vec![AudioSink {
                    id: 1,
                    name: "Speakers".into(),
                    active: true,
                }];
                popup.mic = AudioSummary {
                    available: true,
                    volume_pct: 80,
                    muted: false,
                };
                popup.sources = vec![AudioSink {
                    id: 2,
                    name: "Microphone".into(),
                    active: true,
                }];
                render_offscreen(1280, 800, 1, |canvas| popup.draw(canvas)).unwrap();
                let rect = popup.bounds.get();
                assert!(rect.2 >= 240 && rect.3 >= 100);
            }
        }
    }
}
