use std::{cell::Cell, path::PathBuf, process::ExitCode};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Anchor, App, Appearance, Canvas, CcCircleSpec, CenterTileSpec, Color, Event,
    Keysym, Metrics, PillSliderSpec, Pointer, PopoverSpec, Rect, Theme, ThemeMode, UiIcon,
    WidgetId, channel, draw_cc_card, draw_cc_circle_button, draw_cc_pill_tile,
    draw_cc_surface_glass, draw_pill_slider, pill_slider_track, pill_slider_value_from_x,
    render_offscreen, run_layer, slider_key_step,
};

use crate::{
    centers::{Controls, OverlayGlass, ShellCache, overlay_bounds, popup_layer_options},
    notifications,
    status_popup::StatusKind,
    sys::{
        AudioSummary, BluetoothSummary, NetworkSummary, probe_audio, probe_backlight,
        probe_bluetooth, probe_network, set_audio_volume, set_backlight_pct, set_bluetooth_enabled,
        set_wifi_enabled, spawn_app, toggle_audio_mute,
    },
};

const NAMESPACE: &str = "astra-quick-settings";

enum ControlMsg {
    Snapshot(ControlSnapshot),
    Network(bool, NetworkSummary),
    Bluetooth(bool, BluetoothSummary),
    Audio(bool, AudioSummary),
    Brightness(bool, Option<u8>),
    Focus(bool, Option<bool>),
}

struct ControlSnapshot {
    network: NetworkSummary,
    bluetooth: BluetoothSummary,
    audio: AudioSummary,
    brightness: Option<u8>,
    dnd: Option<bool>,
    notice_proxy: Option<zbus::blocking::Proxy<'static>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Control {
    Wifi,
    Bluetooth,
    BluetoothDetail,
    Motion,
    Overview,
    ScreenMirror,
    Dark,
    Screenshot,
    Focus,
    DisplaySlider,
    Mute,
    VolumeSlider,
    SoundOutput,
    Settings,
}

impl Control {
    fn id(self) -> WidgetId {
        WidgetId(2 + self as u64)
    }
}

struct ControlCenter {
    size: (i32, i32),
    appearance: Appearance,
    messages: Messages,
    network: NetworkSummary,
    bluetooth: BluetoothSummary,
    audio: AudioSummary,
    brightness: Option<u8>,
    dnd: Option<bool>,
    notice_proxy: Option<zbus::blocking::Proxy<'static>>,
    tx: Option<channel::Sender<ControlMsg>>,
    volume_preview: Option<u8>,
    brightness_preview: Option<u8>,
    error: bool,
    controls: Controls<Control>,
    sheet: Cell<Rect>,
    display_track: Cell<Rect>,
    sound_track: Cell<Rect>,
    glass: OverlayGlass,
}

impl ControlCenter {
    fn new(appearance: Appearance, locale: &str, live: bool) -> Self {
        let cached = if live {
            ShellCache::load()
        } else {
            ShellCache::default()
        };
        Self {
            size: if live { (408, 560) } else { (1280, 800) },
            appearance,
            messages: Messages::new(locale),
            network: cached.network,
            bluetooth: cached.bluetooth,
            audio: cached.audio,
            brightness: None,
            dnd: cached.dnd,
            notice_proxy: None,
            tx: None,
            volume_preview: None,
            brightness_preview: None,
            error: false,
            controls: Controls::default(),
            sheet: Cell::default(),
            display_track: Cell::default(),
            sound_track: Cell::default(),
            glass: OverlayGlass::new(NAMESPACE, live),
        }
    }

    fn save_cache(&self) {
        ShellCache {
            network: self.network.clone(),
            bluetooth: self.bluetooth.clone(),
            audio: self.audio.clone(),
            dnd: self.dnd,
        }
        .save();
    }

    fn save_appearance(&mut self, next: Appearance) -> bool {
        if next.save_user().is_ok() {
            self.appearance = next;
            true
        } else {
            false
        }
    }

    fn set_volume(&mut self, volume: u8) -> bool {
        self.audio.volume_pct = volume;
        self.audio.muted = false;
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || {
                let ok = set_audio_volume(volume);
                let _ = tx.send(ControlMsg::Audio(ok, probe_audio()));
            });
            true
        } else {
            let ok = set_audio_volume(volume);
            self.audio = probe_audio();
            ok
        }
    }

    fn set_brightness(&mut self, value: u8) -> bool {
        self.brightness = Some(value);
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || {
                let ok = set_backlight_pct(value);
                let _ = tx.send(ControlMsg::Brightness(
                    ok,
                    probe_backlight().or(Some(value)),
                ));
            });
            true
        } else {
            let ok = set_backlight_pct(value);
            self.brightness = probe_backlight().or(Some(value));
            ok
        }
    }

    fn preview_volume(&mut self, x: i32) {
        let track = self.sound_track.get();
        if track.2 > 0 {
            self.volume_preview = Some((pill_slider_value_from_x(track, x) * 100.0).round() as u8);
        }
    }

    fn preview_brightness(&mut self, x: i32) {
        let track = self.display_track.get();
        if track.2 > 0 {
            self.brightness_preview =
                Some((pill_slider_value_from_x(track, x) * 100.0).round() as u8);
        }
    }

    fn activate(&mut self, control: Control) -> Action {
        let ok = match control {
            Control::Wifi => {
                let target = !self.network.wifi_enabled;
                self.network.wifi_enabled = target;
                if let Some(tx) = self.tx.clone() {
                    std::thread::spawn(move || {
                        let ok = set_wifi_enabled(target);
                        let _ = tx.send(ControlMsg::Network(ok, probe_network()));
                    });
                    true
                } else {
                    let ok = set_wifi_enabled(target);
                    self.network = probe_network();
                    ok
                }
            }
            Control::Bluetooth => {
                let target = !self.bluetooth.powered;
                self.bluetooth.powered = target;
                if !target {
                    self.bluetooth.connected_device = None;
                    self.bluetooth.connected_count = 0;
                }
                if let Some(tx) = self.tx.clone() {
                    std::thread::spawn(move || {
                        let ok = set_bluetooth_enabled(target);
                        let _ = tx.send(ControlMsg::Bluetooth(ok, probe_bluetooth()));
                    });
                    true
                } else {
                    let ok = set_bluetooth_enabled(target);
                    self.bluetooth = probe_bluetooth();
                    ok
                }
            }
            Control::BluetoothDetail => {
                StatusKind::Bluetooth.open(0);
                return Action::Close;
            }
            Control::Focus => {
                if let Some(tx) = self.tx.clone() {
                    let proxy = self.notice_proxy.clone();
                    if let Some(cur) = self.dnd {
                        self.dnd = Some(!cur);
                    }
                    std::thread::spawn(move || {
                        let new_value = proxy
                            .as_ref()
                            .and_then(|p| p.call("ToggleDoNotDisturb", &()).ok());
                        let _ = tx.send(ControlMsg::Focus(new_value.is_some(), new_value));
                    });
                    true
                } else {
                    let new_value = self
                        .notice_proxy
                        .as_ref()
                        .and_then(|proxy| proxy.call("ToggleDoNotDisturb", &()).ok());
                    if new_value.is_some() {
                        self.dnd = new_value;
                    }
                    new_value.is_some()
                }
            }
            Control::Dark => self.save_appearance(Appearance {
                mode: match self.appearance.mode {
                    ThemeMode::Light => ThemeMode::Dark,
                    ThemeMode::Dark => ThemeMode::Light,
                },
                ..self.appearance
            }),
            Control::Motion => self.save_appearance(Appearance {
                reduced_motion: !self.appearance.reduced_motion,
                ..self.appearance
            }),
            Control::Mute => {
                self.audio.muted = !self.audio.muted;
                if let Some(tx) = self.tx.clone() {
                    std::thread::spawn(move || {
                        let ok = toggle_audio_mute();
                        let _ = tx.send(ControlMsg::Audio(ok, probe_audio()));
                    });
                    true
                } else {
                    let ok = toggle_audio_mute();
                    self.audio = probe_audio();
                    ok
                }
            }
            Control::ScreenMirror | Control::Overview => {
                spawn_app("astra-settings", &["--section", "display"]);
                return Action::Close;
            }
            Control::Screenshot => {
                crate::sys::send_ctl("screenshot");
                return Action::Close;
            }
            Control::SoundOutput => {
                spawn_app("astra-settings", &["--section", "sound"]);
                return Action::Close;
            }
            Control::DisplaySlider | Control::VolumeSlider => return Action::Ignore,
            Control::Settings => {
                spawn_app("astra-settings", &[]);
                return Action::Close;
            }
        };
        self.error = !ok;
        Action::Redraw
    }
}

impl App for ControlCenter {
    type Message = ControlMsg;

    fn input_region(&self) -> Option<Rect> {
        let sheet = self.sheet.get();
        if sheet.2 > 0 && sheet.3 > 0 {
            Some(sheet)
        } else {
            Some(Rect(0, 0, 0, 0))
        }
    }

    fn event(&mut self, event: Event<ControlMsg>) -> Action {
        match event {
            Event::Message(msg) => match msg {
                ControlMsg::Snapshot(snap) => {
                    self.network = snap.network;
                    self.bluetooth = snap.bluetooth;
                    self.audio = snap.audio;
                    if snap.brightness.is_some() {
                        self.brightness = snap.brightness;
                    }
                    self.dnd = snap.dnd;
                    self.notice_proxy = snap.notice_proxy;
                    self.save_cache();
                }
                ControlMsg::Network(ok, net) => {
                    self.error = !ok;
                    self.network = net;
                    self.save_cache();
                }
                ControlMsg::Bluetooth(ok, bt) => {
                    self.error = !ok;
                    self.bluetooth = bt;
                    self.save_cache();
                }
                ControlMsg::Audio(ok, audio) => {
                    self.error = !ok;
                    self.audio = audio;
                    self.save_cache();
                }
                ControlMsg::Brightness(ok, brightness) => {
                    self.error = !ok;
                    if brightness.is_some() {
                        self.brightness = brightness;
                    }
                }
                ControlMsg::Focus(ok, dnd) => {
                    self.error = !ok;
                    if dnd.is_some() {
                        self.dnd = dnd;
                        self.save_cache();
                    }
                }
            },
            Event::Resize(w, h) => self.size = (w, h),
            Event::AppearanceChanged(appearance) => self.appearance = appearance,
            Event::Key(key, modifiers) => {
                let symbol = key.keysym;
                if symbol == Keysym::Escape {
                    return Action::Close;
                }
                if symbol == Keysym::Down {
                    self.controls
                        .tab(Keysym::Tab, astra_ui::Modifiers::default());
                    return Action::Redraw;
                }
                if symbol == Keysym::Up {
                    self.controls
                        .tab(Keysym::ISO_Left_Tab, astra_ui::Modifiers::default());
                    return Action::Redraw;
                }
                if self.controls.tab(symbol, modifiers) {
                    return Action::Redraw;
                }
                self.controls.keyboard = true;
                if let Some(item) = self.controls.focused() {
                    if matches!(symbol, Keysym::Return | Keysym::KP_Enter | Keysym::space) {
                        return self.activate(item);
                    }
                    if item == Control::VolumeSlider
                        && let Some(next) =
                            slider_key_step(f32::from(self.audio.volume_pct) / 100.0, symbol, 0.05)
                    {
                        self.error = !self.set_volume((next * 100.0).round() as u8);
                        return Action::Redraw;
                    }
                    if item == Control::DisplaySlider
                        && let Some(cur) = self.brightness
                        && let Some(next) = slider_key_step(f32::from(cur) / 100.0, symbol, 0.05)
                    {
                        self.error = !self.set_brightness((next * 100.0).round() as u8);
                        return Action::Redraw;
                    }
                }
                return Action::Ignore;
            }
            Event::Pointer(Pointer::Move, x, y) => {
                self.controls.pointer = Some((x, y));
                if self.volume_preview.is_some() {
                    self.preview_volume(x);
                }
                if self.brightness_preview.is_some() {
                    self.preview_brightness(x);
                }
            }
            Event::Pointer(Pointer::Leave, _, _) => self.controls.pointer = None,
            Event::Pointer(Pointer::Press | Pointer::SecondaryPress, x, y) => {
                if !self.sheet.get().contains(x, y) {
                    return Action::Close;
                }
                self.controls.press(x, y);
                if self.controls.pressed == Some(Control::VolumeSlider) {
                    self.preview_volume(x);
                } else if self.controls.pressed == Some(Control::DisplaySlider) {
                    self.preview_brightness(x);
                }
            }
            Event::Pointer(Pointer::Release, x, y) => {
                let clicked = self.controls.release(x, y);
                if self.volume_preview.is_some() {
                    self.preview_volume(x);
                    if let Some(value) = self.volume_preview.take() {
                        self.error = !self.set_volume(value);
                    }
                } else if self.brightness_preview.is_some() {
                    self.preview_brightness(x);
                    if let Some(value) = self.brightness_preview.take() {
                        self.error = !self.set_brightness(value);
                    }
                } else if let Some(item) = clicked {
                    return self.activate(item);
                }
            }
            _ => return Action::Ignore,
        }
        Action::Redraw
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let appearance = self.appearance;
        let theme = Theme::for_mode(appearance.mode);
        let dark = appearance.mode == ThemeMode::Dark;

        // Compact Control Center proportions (no title bar, no duplicate power buttons).
        let panel_w = 376;
        let panel_h = if self.error { 514 } else { 494 };
        let sheet = overlay_bounds(self.size, (panel_w, panel_h));
        self.sheet.set(sheet);
        self.glass.sync_popover(sheet, appearance);
        let appearance = self.glass.material(appearance);
        self.controls.begin_frame();

        let mut a11y = A11yTree::default();
        let title = self.messages.get("shell-control-center");
        let compositor_glass = self.glass.supports_blur() && !appearance.reduced_transparency;
        let inner = draw_cc_surface_glass(
            canvas,
            &mut a11y,
            sheet,
            &PopoverSpec {
                id: WidgetId(1),
                name: &title,
                pointer: self.controls.pointer,
            },
            theme,
            appearance,
            compositor_glass,
        );

        let gap = 10;
        let col = (inner.2 - gap) / 2;
        let right_x = inner.0 + col + gap;
        let pill_h = 58;
        let row4_h = 64;
        let slider_h = 64;
        let on_lbl = self.messages.get("shell-control-on");
        let off_lbl = self.messages.get("shell-control-off");
        let unavail_lbl = self.messages.get("shell-control-unavailable");

        canvas.with_clip(inner, |canvas| {
            // --- Left column: 3 full-pill connectivity/mode cards (Wi-Fi, Bluetooth, Reduced motion) ---
            let wifi_sub = if !self.network.available {
                unavail_lbl.clone()
            } else if !self.network.wifi_enabled {
                off_lbl.clone()
            } else if let Some(ssid) = &self.network.wifi_ssid {
                ssid.clone()
            } else {
                on_lbl.clone()
            };
            let wifi_rect = Rect(inner.0, inner.1, col, pill_h);
            draw_cc_pill_tile(
                canvas,
                &mut a11y,
                wifi_rect,
                &CenterTileSpec {
                    id: Control::Wifi.id(),
                    label: &self.messages.get("shell-wifi"),
                    subtitle: &wifi_sub,
                    icon: self.network.wifi_icon(),
                    checked: self.network.wifi_enabled,
                    state: self.controls.state(
                        Control::Wifi,
                        Control::Wifi.id(),
                        wifi_rect,
                        self.network.available,
                    ),
                },
                theme,
                appearance,
            );

            let bt_sub = if !self.bluetooth.available {
                unavail_lbl.as_str()
            } else if !self.bluetooth.powered {
                off_lbl.as_str()
            } else if let Some(dev) = &self.bluetooth.connected_device {
                dev.as_str()
            } else {
                on_lbl.as_str()
            };
            let bt_rect = Rect(inner.0, inner.1 + pill_h + gap, col, pill_h);
            let toggle_hit = Rect(bt_rect.0, bt_rect.1, 48, bt_rect.3);
            let detail_hit = Rect(bt_rect.0 + 48, bt_rect.1, (bt_rect.2 - 48).max(0), bt_rect.3);
            let mut bt_state = self.controls.state(
                Control::Bluetooth,
                Control::Bluetooth.id(),
                toggle_hit,
                self.bluetooth.available,
            );
            let bt_detail_state = self.controls.state(
                Control::BluetoothDetail,
                Control::BluetoothDetail.id(),
                detail_hit,
                self.bluetooth.available,
            );
            bt_state.hovered |= bt_detail_state.hovered;
            bt_state.pressed |= bt_detail_state.pressed;
            bt_state.focused |= bt_detail_state.focused;
            draw_cc_pill_tile(
                canvas,
                &mut a11y,
                bt_rect,
                &CenterTileSpec {
                    id: Control::Bluetooth.id(),
                    label: &self.messages.get("shell-bluetooth"),
                    subtitle: bt_sub,
                    icon: UiIcon::Bluetooth,
                    checked: self.bluetooth.powered,
                    state: bt_state,
                },
                theme,
                appearance,
            );
            if self.bluetooth.available {
                canvas.icon(
                    Rect(bt_rect.0 + bt_rect.2 - 20, bt_rect.1 + (bt_rect.3 - 12) / 2, 12, 12),
                    UiIcon::ChevronRight,
                    theme.secondary,
                );
            }

            let motion_rect = Rect(inner.0, inner.1 + 2 * (pill_h + gap), col, pill_h);
            draw_cc_pill_tile(
                canvas,
                &mut a11y,
                motion_rect,
                &CenterTileSpec {
                    id: Control::Motion.id(),
                    label: &self.messages.get("shell-motion-tile"),
                    subtitle: if appearance.reduced_motion {
                        &on_lbl
                    } else {
                        &off_lbl
                    },
                    icon: UiIcon::Sliders,
                    checked: appearance.reduced_motion,
                    state: self.controls.state(
                        Control::Motion,
                        Control::Motion.id(),
                        motion_rect,
                        true,
                    ),
                },
                theme,
                appearance,
            );

            // --- Right column top: 2×2 Now Playing rounded square ---
            let np_rect = Rect(right_x, inner.1, col, pill_h * 2 + gap);
            draw_cc_card(canvas, np_rect, 26, theme, appearance);
            let art = Rect(np_rect.0 + 14, np_rect.1 + 14, 36, 36);
            canvas.alpha_rounded(
                art,
                9,
                if dark {
                    Color(255, 255, 255)
                } else {
                    Color(0, 0, 0)
                },
                if dark { 28 } else { 18 },
            );
            canvas.label(
                Rect(np_rect.0 + 14, np_rect.1 + 58, np_rect.2 - 28, 20),
                &self.messages.get("shell-not-playing"),
                Metrics::FONT_SECONDARY,
                theme.text,
            );
            let media_y = np_rect.1 + np_rect.3 - 32;
            let mid_x = np_rect.0 + np_rect.2 / 2;
            let muted_media = theme.secondary;
            canvas.icon(
                Rect(mid_x - 42, media_y, 20, 20),
                UiIcon::MediaPrev,
                muted_media,
            );
            canvas.icon(
                Rect(mid_x - 10, media_y, 20, 20),
                UiIcon::MediaPlay,
                muted_media,
            );
            canvas.icon(
                Rect(mid_x + 22, media_y, 20, 20),
                UiIcon::MediaNext,
                muted_media,
            );

            // --- Right column row 3: 2 circular tiles (Window Overview, Screen Mirroring) ---
            let r3_y = inner.1 + 2 * (pill_h + gap);
            let c3_d = pill_h;
            let c3_pad = (col - 2 * c3_d - gap).max(0) / 2;
            let overview_rect = Rect(right_x + c3_pad, r3_y, c3_d, c3_d);
            draw_cc_circle_button(
                canvas,
                &mut a11y,
                overview_rect,
                &CcCircleSpec {
                    id: Control::Overview.id(),
                    name: &self.messages.get("shell-overview"),
                    icon: UiIcon::Overview,
                    active: false,
                    state: self.controls.state(
                        Control::Overview,
                        Control::Overview.id(),
                        overview_rect,
                        true,
                    ),
                },
                theme,
                appearance,
            );
            let mirror_rect = Rect(right_x + col - c3_pad - c3_d, r3_y, c3_d, c3_d);
            draw_cc_circle_button(
                canvas,
                &mut a11y,
                mirror_rect,
                &CcCircleSpec {
                    id: Control::ScreenMirror.id(),
                    name: &self.messages.get("shell-screen-mirror"),
                    icon: UiIcon::ScreenMirror,
                    active: false,
                    state: self.controls.state(
                        Control::ScreenMirror,
                        Control::ScreenMirror.id(),
                        mirror_rect,
                        true,
                    ),
                },
                theme,
                appearance,
            );

            // --- Row 4: Dark Mode circle + Screenshot circle + Focus wide pill ---
            let r4_y = inner.1 + 3 * (pill_h + gap);
            let c4_d = row4_h;
            let c4_pad = (col - 2 * c4_d - gap).max(0) / 2;
            let dark_rect = Rect(inner.0 + c4_pad, r4_y, c4_d, c4_d);
            draw_cc_circle_button(
                canvas,
                &mut a11y,
                dark_rect,
                &CcCircleSpec {
                    id: Control::Dark.id(),
                    name: &self.messages.get("shell-dark-mode"),
                    icon: UiIcon::Contrast,
                    active: dark,
                    state: self
                        .controls
                        .state(Control::Dark, Control::Dark.id(), dark_rect, true),
                },
                theme,
                appearance,
            );
            let shot_rect = Rect(inner.0 + col - c4_pad - c4_d, r4_y, c4_d, c4_d);
            draw_cc_circle_button(
                canvas,
                &mut a11y,
                shot_rect,
                &CcCircleSpec {
                    id: Control::Screenshot.id(),
                    name: &self.messages.get("shell-screenshot"),
                    icon: UiIcon::Screenshot,
                    active: false,
                    state: self.controls.state(
                        Control::Screenshot,
                        Control::Screenshot.id(),
                        shot_rect,
                        true,
                    ),
                },
                theme,
                appearance,
            );

            let focus_rect = Rect(right_x, r4_y, col, row4_h);
            let dnd_active = self.dnd == Some(true);
            let dnd_enabled = self.dnd.is_some();
            draw_cc_pill_tile(
                canvas,
                &mut a11y,
                focus_rect,
                &CenterTileSpec {
                    id: Control::Focus.id(),
                    label: &self.messages.get("shell-focus"),
                    subtitle: if !dnd_enabled {
                        ""
                    } else if dnd_active {
                        &on_lbl
                    } else {
                        ""
                    },
                    icon: UiIcon::Moon,
                    checked: dnd_active,
                    state: self.controls.state(
                        Control::Focus,
                        Control::Focus.id(),
                        focus_rect,
                        dnd_enabled,
                    ),
                },
                theme,
                appearance,
            );

            // --- Row 5: Display Brightness full-capsule slider ---
            let disp_y = r4_y + row4_h + gap;
            let disp_rect = Rect(inner.0, disp_y, inner.2, slider_h);
            draw_cc_card(canvas, disp_rect, slider_h / 2, theme, appearance);
            let disp_title = self.messages.get("shell-display");
            canvas.label(
                Rect(disp_rect.0 + 18, disp_rect.1 + 8, disp_rect.2 - 36, 18),
                &disp_title,
                Metrics::FONT_SECONDARY,
                theme.text,
            );
            let disp_slider_row = Rect(disp_rect.0 + 18, disp_rect.1 + 30, disp_rect.2 - 36, 24);
            let d_track = pill_slider_track(disp_slider_row, true, true);
            self.display_track.set(d_track);
            let d_pct = self.brightness_preview.or(self.brightness).unwrap_or(75);
            let mut d_state = self.controls.state(
                Control::DisplaySlider,
                Control::DisplaySlider.id(),
                Rect(
                    d_track.0 - 4,
                    disp_slider_row.1,
                    d_track.2 + 8,
                    disp_slider_row.3,
                ),
                self.brightness.is_some(),
            );
            d_state.pressed = self.brightness_preview.is_some();
            draw_pill_slider(
                canvas,
                &mut a11y,
                disp_slider_row,
                &PillSliderSpec {
                    id: Control::DisplaySlider.id(),
                    label: &disp_title,
                    value: f32::from(d_pct) / 100.0,
                    left_icon: Some(UiIcon::SunSmall),
                    right_icon: Some(UiIcon::Sun),
                    state: d_state,
                },
                theme,
            );

            // --- Row 6: Sound Volume full-capsule slider + nested Audio Output circle ---
            let sound_y = disp_y + slider_h + gap;
            let sound_rect = Rect(inner.0, sound_y, inner.2, slider_h);
            draw_cc_card(canvas, sound_rect, slider_h / 2, theme, appearance);
            let sound_title = self.messages.get("shell-sound");
            canvas.label(
                Rect(sound_rect.0 + 18, sound_rect.1 + 8, sound_rect.2 - 74, 18),
                &sound_title,
                Metrics::FONT_SECONDARY,
                theme.text,
            );
            let sound_slider_row =
                Rect(sound_rect.0 + 18, sound_rect.1 + 30, sound_rect.2 - 74, 24);
            let mute_hit = Rect(
                sound_slider_row.0 - 2,
                sound_slider_row.1,
                22,
                sound_slider_row.3,
            );
            let _mute_state = self.controls.state(
                Control::Mute,
                Control::Mute.id(),
                mute_hit,
                self.audio.available,
            );
            let s_track = pill_slider_track(sound_slider_row, true, true);
            self.sound_track.set(s_track);
            let s_pct = self.volume_preview.unwrap_or(self.audio.volume_pct);
            let mut s_state = self.controls.state(
                Control::VolumeSlider,
                Control::VolumeSlider.id(),
                Rect(
                    s_track.0 - 4,
                    sound_slider_row.1,
                    s_track.2 + 8,
                    sound_slider_row.3,
                ),
                self.audio.available,
            );
            s_state.pressed = self.volume_preview.is_some();
            draw_pill_slider(
                canvas,
                &mut a11y,
                sound_slider_row,
                &PillSliderSpec {
                    id: Control::VolumeSlider.id(),
                    label: &sound_title,
                    value: if self.audio.muted {
                        0.0
                    } else {
                        f32::from(s_pct) / 100.0
                    },
                    left_icon: Some(if self.audio.muted {
                        UiIcon::VolumeMute
                    } else {
                        UiIcon::VolumeZero
                    }),
                    right_icon: Some(UiIcon::Volume),
                    state: s_state,
                },
                theme,
            );

            // Nested circular Audio Output button on right end of Sound capsule.
            let out_btn = Rect(
                sound_rect.0 + sound_rect.2 - 46,
                sound_rect.1 + (sound_rect.3 - 34) / 2,
                34,
                34,
            );
            let out_state = self.controls.state(
                Control::SoundOutput,
                Control::SoundOutput.id(),
                out_btn,
                true,
            );
            let out_bg = if dark {
                Color(255, 255, 255)
            } else {
                Color(0, 0, 0)
            };
            let out_a = if out_state.pressed {
                54
            } else if out_state.hovered {
                38
            } else {
                26
            };
            canvas.alpha_rounded(out_btn, 17, out_bg, out_a);
            if out_state.focused {
                canvas.stroke_rounded(out_btn, 17, 2, theme.accent);
            }
            canvas.icon(out_btn, UiIcon::AudioCast, theme.text);

            // --- Footer: centered pill button ("Settings…" / Edit Controls style) ---
            let footer_y = sound_y + slider_h + 12;
            let settings_lbl = self.messages.get("shell-open-settings");
            let pill_w = 138;
            let footer_rect = Rect(inner.0 + (inner.2 - pill_w) / 2, footer_y, pill_w, 30);
            let f_state =
                self.controls
                    .state(Control::Settings, Control::Settings.id(), footer_rect, true);
            draw_cc_card(canvas, footer_rect, 15, theme, appearance);
            if f_state.hovered || f_state.pressed {
                canvas.alpha_rounded(
                    footer_rect,
                    15,
                    theme.text,
                    if f_state.pressed { 36 } else { 20 },
                );
            }
            if f_state.focused {
                canvas.stroke_rounded(footer_rect, 15, 2, theme.accent);
            }
            canvas.text_centered(
                footer_rect,
                &settings_lbl,
                astra_ui::Face::Interface,
                Metrics::FONT_CAPTION,
                theme.text,
            );

            if self.error {
                canvas.label(
                    Rect(inner.0 + 8, footer_y + 34, inner.2 - 16, 18),
                    &self.messages.get("shell-control-failed"),
                    Metrics::FONT_CAPTION,
                    theme.danger,
                );
            }
        });
    }
}

pub fn run_control_center(
    appearance: Appearance,
    locale: &str,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let mut app = ControlCenter::new(appearance, locale, snapshot.is_none());
    if snapshot.is_some() {
        app.network.available = true;
        app.network.wifi_enabled = true;
        app.network.wifi_connected = true;
        app.network.wifi_signal = Some(90);
        app.network.wifi_ssid = Some("Astra Home 5G".into());
        app.bluetooth = BluetoothSummary {
            available: true,
            powered: true,
            connected_device: Some("Studio Buds".into()),
            connected_count: 1,
        };
        app.audio = AudioSummary {
            available: true,
            volume_pct: 68,
            muted: false,
        };
        app.brightness = Some(78);
        app.dnd = Some(false);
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
        std::thread::spawn(move || {
            let (network, bluetooth, audio, brightness, (notice_proxy, dnd)) =
                std::thread::scope(|s| {
                    let net = s.spawn(probe_network);
                    let bt = s.spawn(probe_bluetooth);
                    let aud = s.spawn(probe_audio);
                    let bl = s.spawn(probe_backlight);
                    let dnd = s.spawn(|| {
                        let proxy = notifications::proxy().ok();
                        let val = proxy
                            .as_ref()
                            .and_then(|p| p.call("DoNotDisturb", &()).ok());
                        (proxy, val)
                    });
                    (
                        net.join().unwrap_or_default(),
                        bt.join().unwrap_or_default(),
                        aud.join().unwrap_or_default(),
                        bl.join().unwrap_or(None),
                        dnd.join().unwrap_or((None, None)),
                    )
                });
            let _ = tx.send(ControlMsg::Snapshot(ControlSnapshot {
                network,
                bluetooth,
                audio,
                brightness,
                dnd,
                notice_proxy,
            }));
        });
        run_layer(
            popup_layer_options(
                NAMESPACE,
                Anchor::TOP | Anchor::RIGHT,
                (408, 560),
                (0, 0, 0, 0),
            ),
            app,
            rx,
        )
    };
    if let Err(err) = result {
        eprintln!("astra-shell control center: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
