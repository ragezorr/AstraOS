use std::{cell::Cell, path::PathBuf, process::ExitCode, time::Duration};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, App, Appearance, Canvas, Event, Face, Keysym, Metrics, POPOVER_RADIUS,
    PillSliderSpec, Pointer, PopoverRowSpec, PopoverSpec, Rect, Theme, ToggleSpec, UiIcon,
    WidgetId, channel, draw_pill_slider, draw_popover, draw_popover_divider, draw_popover_row,
    draw_popover_section, draw_popover_switch, pill_slider_track, pill_slider_value_from_x,
    render_offscreen, run_layer, slider_key_step,
};

use crate::{
    battery::{self, Battery},
    centers::{Controls, OverlayGlass, overlay_input_region, overlay_options, popover_bounds},
    sys::{
        AudioSink, AudioSummary, KeyboardLayoutOption, NetworkSummary, WifiError, WifiNetwork,
        connect_wifi_network, probe_audio, probe_audio_sinks, probe_keyboard_layouts,
        probe_low_power, probe_network, probe_wifi_networks, select_keyboard_layout, send_ctl,
        set_audio_volume, set_default_audio_sink, set_low_power, set_wifi_enabled, spawn_app,
        toggle_audio_mute,
    },
};

mod wifi;

enum PopupMessage {
    Battery(Option<Battery>),
    Connected(WifiNetwork, Result<(), WifiError>),
}

const NAMESPACE: &str = "astra-status-popup";
const MAX_KNOWN_NETS: usize = 4;
const MAX_OTHER_NETS: usize = 4;
const MAX_AUDIO_SINKS: usize = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusKind {
    Wifi,
    Battery,
    Sound,
    Input,
}

impl StatusKind {
    pub fn open(self, anchor_center_x: i32) {
        let kind = match self {
            Self::Wifi => "wifi",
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
    LowPower,
    MuteToggle,
    VolumeSlider,
    AudioSink(usize),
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
            Self::WifiNetwork(i) => 100 + i as u64,
            Self::OtherWifiNetwork(i) => 200 + i as u64,
            Self::AudioSink(i) => 300 + i as u64,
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
    password_prompt: Option<wifi::PasswordPrompt>,
    connecting: bool,
    worker: std::rc::Rc<Cell<Option<std::thread::JoinHandle<()>>>>,
    tx: Option<channel::Sender<PopupMessage>>,
    battery: Option<Battery>,
    low_power: Option<bool>,
    audio: AudioSummary,
    volume_preview: Option<u8>,
    sinks: Vec<AudioSink>,
    layouts: Vec<KeyboardLayoutOption>,
    error: bool,
    controls: Controls<Control>,
    bounds: Cell<Rect>,
    slider_track: Cell<Rect>,
    glass: OverlayGlass,
}

impl StatusPopup {
    fn new(kind: StatusKind, anchor_x: i32, appearance: Appearance, locale: &str, live: bool) -> Self {
        let mut net = NetworkSummary::default();
        let mut wifi_networks = Vec::new();
        let mut battery = None;
        let mut low_power = None;
        let mut audio = AudioSummary::default();
        let mut sinks = Vec::new();
        let mut layouts = Vec::new();

        match kind {
            StatusKind::Wifi => {
                net = probe_network();
                if net.wifi_enabled {
                    wifi_networks = probe_wifi_networks(false);
                }
            }
            StatusKind::Battery => {
                battery = battery::probe();
                low_power = probe_low_power();
            }
            StatusKind::Sound => {
                audio = probe_audio();
                sinks = probe_audio_sinks();
            }
            StatusKind::Input => {
                layouts = probe_keyboard_layouts();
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
            password_prompt: None,
            connecting: false,
            worker: Default::default(),
            tx: None,
            battery,
            low_power,
            audio,
            volume_preview: None,
            sinks,
            layouts,
            error: false,
            controls: Controls::default(),
            bounds: Cell::default(),
            slider_track: Cell::default(),
            glass: OverlayGlass::new(NAMESPACE, live),
        }
    }

    fn known_networks(&self) -> Vec<&WifiNetwork> {
        self.wifi_networks
            .iter()
            .filter(|n| n.known || n.active)
            .take(MAX_KNOWN_NETS)
            .collect()
    }

    fn other_networks(&self) -> Vec<&WifiNetwork> {
        self.wifi_networks
            .iter()
            .filter(|n| !n.known && !n.active)
            .take(MAX_OTHER_NETS)
            .collect()
    }

    fn preview_volume(&mut self, x: i32) {
        let track = self.slider_track.get();
        if track.2 > 0 {
            self.volume_preview = Some((pill_slider_value_from_x(track, x) * 100.0).round() as u8);
        }
    }

    fn set_volume(&mut self, value: u8) -> bool {
        let ok = set_audio_volume(value);
        self.audio = probe_audio();
        ok
    }

    fn activate(&mut self, control: Control) -> Action {
        match control {
            Control::WifiSwitch => {
                let target = !self.net.wifi_enabled;
                self.error = !set_wifi_enabled(target);
                self.net = probe_network();
                self.wifi_networks = if self.net.wifi_enabled {
                    probe_wifi_networks(false)
                } else {
                    Vec::new()
                };
                self.show_other_networks = false;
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
                    self.wifi_networks = probe_wifi_networks(true);
                }
                Action::Redraw
            }
            Control::OtherWifiNetwork(idx) => {
                if let Some(&network) = self.other_networks().get(idx) {
                    return self.select_network(network.clone());
                }
                Action::Ignore
            }
            Control::LowPower => {
                if let Some(cur) = self.low_power {
                    let ok = set_low_power(!cur);
                    self.error = !ok;
                    self.low_power = probe_low_power().or(Some(!cur));
                }
                Action::Redraw
            }
            Control::MuteToggle => {
                self.error = !toggle_audio_mute();
                self.audio = probe_audio();
                Action::Redraw
            }
            Control::VolumeSlider => Action::Ignore,
            Control::AudioSink(idx) => {
                if let Some(id) = self.sinks.get(idx).map(|s| s.id) {
                    self.error = !set_default_audio_sink(id);
                    self.sinks = probe_audio_sinks();
                    self.audio = probe_audio();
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
                    StatusKind::Sound => Some("sound"),
                    StatusKind::Input => Some("language"),
                    StatusKind::Battery => None,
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
        match self.kind {
            StatusKind::Wifi => {
                let mut h = 20 + 30 + div_h + footer_h + err_h;
                if self.net.wifi_enabled {
                    let known = self.known_networks().len().max(1) as i32;
                    h += sec_h + known * row_h + div_h + 30 + div_h;
                    if self.show_other_networks {
                        let others = self.other_networks().len().max(1) as i32;
                        h += others * row_h;
                    }
                }
                (296, h)
            }
            StatusKind::Battery => {
                let h = if self.battery.is_some() {
                    20 + 26 + 38 + div_h + sec_h + row_h + div_h + footer_h + err_h
                } else {
                    20 + 26 + 32 + div_h + footer_h
                };
                (276, h)
            }
            StatusKind::Sound => {
                let sink_rows = self.sinks.len().clamp(1, MAX_AUDIO_SINKS) as i32;
                let h = 20 + 26 + 30 + div_h + sec_h + sink_rows * row_h + div_h + footer_h + err_h;
                (296, h)
            }
            StatusKind::Input => {
                let count = self.layouts.len().max(1) as i32;
                let h = 20 + sec_h + count * 32 + div_h + footer_h;
                (248, h)
            }
        }
    }

    fn draw_wifi(&self, canvas: &mut Canvas<'_>, a11y: &mut A11yTree, inner: Rect, theme: Theme) {
        let mut y = inner.1;
        let title = self.messages.get(if self.connecting {
            "shell-wifi-connecting"
        } else {
            "shell-wifi"
        });

        // Header: "Wi-Fi" left + accent toggle switch right.
        canvas.label(
            Rect(inner.0 + 6, y, inner.2 - 54, 30),
            &title,
            Metrics::FONT_BODY,
            theme.text,
        );
        let sw_rect = Rect(inner.0 + inner.2 - 44, y, 42, 30);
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
        y += 30;

        draw_popover_divider(canvas, inner.0, y + 5, inner.2, theme);
        y += 11;

        if self.net.wifi_enabled {
            draw_popover_section(
                canvas,
                Rect(inner.0, y, inner.2, 20),
                &self.messages.get("shell-wifi-known-networks"),
                theme,
            );
            y += 20;

            let known = self.known_networks();
            if known.is_empty() {
                let row = Rect(inner.0, y, inner.2, 34);
                draw_popover_row(
                    canvas,
                    a11y,
                    row,
                    &PopoverRowSpec {
                        id: WidgetId(99),
                        label: &self.messages.get("shell-wifi-not-connected"),
                        icon: Some(UiIcon::WifiSignal(0)),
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
                for (i, net) in known.iter().enumerate() {
                    let row = Rect(inner.0, y, inner.2, 34);
                    let ctrl = Control::WifiNetwork(i);
                    draw_popover_row(
                        canvas,
                        a11y,
                        row,
                        &PopoverRowSpec {
                            id: ctrl.id(),
                            label: &net.ssid,
                            icon: Some(net.signal_icon()),
                            badge_text: None,
                            badge_active: net.active,
                            badge_warning: false,
                            trailing_icon: net.secured.then_some(UiIcon::Lock),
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

            if self.show_other_networks {
                let others = self.other_networks();
                if others.is_empty() {
                    let row = Rect(inner.0, y, inner.2, 34);
                    canvas.label(
                        Rect(row.0 + 6, row.1, row.2 - 12, row.3),
                        &self.messages.get("shell-wifi-no-networks"),
                        Metrics::FONT_CAPTION,
                        theme.secondary,
                    );
                    y += 34;
                } else {
                    for (i, net) in others.iter().enumerate() {
                        let row = Rect(inner.0, y, inner.2, 34);
                        let ctrl = Control::OtherWifiNetwork(i);
                        draw_popover_row(
                            canvas,
                            a11y,
                            row,
                            &PopoverRowSpec {
                                id: ctrl.id(),
                                label: &net.ssid,
                                icon: Some(net.signal_icon()),
                                badge_text: None,
                                badge_active: false,
                                badge_warning: false,
                                trailing_icon: net.secured.then_some(UiIcon::Lock),
                                trailing_text: None,
                                muted: false,
                                state: self.controls.state(ctrl, ctrl.id(), row, true),
                            },
                            theme,
                        );
                        y += 34;
                    }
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

    fn draw_battery(&self, canvas: &mut Canvas<'_>, a11y: &mut A11yTree, inner: Rect, theme: Theme) {
        let mut y = inner.1;
        let title = self.messages.get("shell-battery");

        // Header: "Battery" left + "80%" right-aligned muted.
        canvas.label(
            Rect(inner.0 + 6, y, inner.2 - 58, 26),
            &title,
            Metrics::FONT_BODY,
            theme.text,
        );
        if let Some(battery) = self.battery {
            let pct = format!("{}%", battery.percent);
            let pw = canvas.measure_text(&pct, Face::Interface, Metrics::FONT_SECONDARY);
            canvas.label(
                Rect(inner.0 + inner.2 - pw - 6, y, pw, 26),
                &pct,
                Metrics::FONT_SECONDARY,
                theme.secondary,
            );
        }
        y += 26;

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

        canvas.label(
            Rect(inner.0 + 6, y, inner.2 - 80, 26),
            &title,
            Metrics::FONT_BODY,
            theme.text,
        );
        let rw = canvas.measure_text(&right_text, Face::Interface, Metrics::FONT_SECONDARY);
        canvas.label(
            Rect(inner.0 + inner.2 - rw - 6, y, rw, 26),
            &right_text,
            Metrics::FONT_SECONDARY,
            theme.secondary,
        );
        y += 26;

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
        draw_popover_section(
            canvas,
            Rect(inner.0, y, inner.2, 20),
            &self.messages.get("shell-input-sources"),
            theme,
        );
        y += 20;

        for (i, opt) in self.layouts.iter().enumerate() {
            let row = Rect(inner.0, y, inner.2, 32);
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
        overlay_input_region(self.size)
    }

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(w, h) => self.size = (w, h),
            Event::AppearanceChanged(next) => self.appearance = next,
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
                    self.controls.tab(Keysym::Tab, astra_ui::Modifiers::default());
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
                self.controls.keyboard = true;
                if let Some(control) = self.controls.focused() {
                    if matches!(key.keysym, Keysym::Return | Keysym::KP_Enter | Keysym::space) {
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
        let preferred = self.preferred_size();
        let anchor = if self.anchor_x == 0 {
            self.size.0
        } else {
            self.anchor_x
        };
        let rect = popover_bounds(self.size, anchor, preferred);
        self.bounds.set(rect);
        self.glass.sync_radius(rect, POPOVER_RADIUS, self.appearance);
        self.controls.begin_frame();
        let theme = Theme::for_mode(self.appearance.mode);
        let mut a11y = A11yTree::default();
        let title = self.messages.get(self.kind.title_key());
        let inner = draw_popover(
            canvas,
            &mut a11y,
            rect,
            &PopoverSpec {
                id: WidgetId(1),
                name: &title,
                pointer: self.controls.pointer,
            },
            theme,
            self.appearance,
        );

        canvas.with_clip(inner, |canvas| match self.kind {
            StatusKind::Wifi => self.draw_wifi(canvas, &mut a11y, inner, theme),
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
        if matches!(kind, StatusKind::Battery) {
            std::thread::spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_secs(5));
                    if tx.send(PopupMessage::Battery(battery::probe())).is_err() {
                        break;
                    }
                }
            });
        }
        let worker = app.worker.clone();
        let result = run_layer(overlay_options(NAMESPACE), app, rx);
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
    fn all_four_status_popups_render_cleanly_in_all_locales() {
        for locale in ["en", "uk", "ru"] {
            for kind in [
                StatusKind::Wifi,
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
                render_offscreen(1280, 800, 1, |canvas| popup.draw(canvas)).unwrap();
                let rect = popup.bounds.get();
                assert!(rect.2 >= 240 && rect.3 >= 100);
            }
        }
    }
}
