use astra_ui::{
    A11yTree, AlertKind, ButtonSpec, ButtonVariant, Canvas, ControlSize, ControlState, Face,
    Metrics, Rect, ToggleSpec, UiIcon, WidgetId, draw_alert, draw_button, draw_preference_group,
    draw_preference_heading, draw_settings_divider, draw_switch_row,
};

use crate::{
    SettingsApp, SettingsHits,
    bluetooth_backend::{BluetoothAdapterState, BluetoothDevice},
};

const ROW_H: i32 = 48;
const STATUS_H: i32 = 112;

#[derive(Default, Clone)]
pub(super) struct BluetoothHits {
    pub power_switch: Option<Rect>,
    pub scan_btn: Option<Rect>,
    pub connect_btns: Vec<(String, bool, Rect)>,
    pub forget_btns: Vec<(String, Rect)>,
    pub pair_btns: Vec<(String, Rect)>,
}

pub(super) fn snapshot_mock_state() -> BluetoothAdapterState {
    BluetoothAdapterState {
        available: true,
        adapter_path: "/org/bluez/hci0".to_owned(),
        alias: "AstraBook".to_owned(),
        powered: true,
        discovering: false,
        devices: vec![
            BluetoothDevice {
                object_path: "/org/bluez/hci0/dev_1".to_owned(),
                address: "77:88:99:AA:BB:CC".to_owned(),
                name: "Studio Buds".to_owned(),
                icon: "audio-headset".to_owned(),
                paired: true,
                trusted: true,
                connected: true,
                battery_pct: Some(88),
            },
            BluetoothDevice {
                object_path: "/org/bluez/hci0/dev_2".to_owned(),
                address: "11:22:33:44:55:66".to_owned(),
                name: "Keychron K3".to_owned(),
                icon: "input-keyboard".to_owned(),
                paired: true,
                trusted: true,
                connected: false,
                battery_pct: Some(72),
            },
            BluetoothDevice {
                object_path: "/org/bluez/hci0/dev_3".to_owned(),
                address: "44:55:66:77:88:99".to_owned(),
                name: "MX Master 3".to_owned(),
                icon: "input-mouse".to_owned(),
                paired: false,
                trusted: false,
                connected: false,
                battery_pct: None,
            },
        ],
    }
}

pub(super) fn content_height(state: &BluetoothAdapterState) -> i32 {
    if !state.available {
        return 44;
    }
    if !state.powered {
        return STATUS_H;
    }
    let paired_cnt = state
        .devices
        .iter()
        .filter(|d| d.paired || d.connected)
        .count()
        .max(1) as i32;
    let nearby_cnt = state
        .devices
        .iter()
        .filter(|d| !d.paired && !d.connected)
        .count()
        .max(1) as i32;
    STATUS_H + 44 + (16 + paired_cnt * ROW_H) + 44 + (16 + nearby_cnt * ROW_H)
}

impl SettingsApp {
    pub(super) fn draw_bluetooth(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        hits: &mut SettingsHits,
        Rect(main_x, mut y, main_w, _): Rect,
    ) {
        let theme = self.theme;
        let appearance = self.appearance;
        let hovered = |rect: Rect| self.pointer.is_some_and(|(x, y)| rect.contains(x, y));

        if !self.bluetooth.available {
            draw_alert(
                canvas,
                a11y,
                Rect(main_x, y, main_w, 44),
                WidgetId(310),
                AlertKind::Warning,
                &self.messages.get("settings-bt-unavailable"),
                theme,
            );
            return;
        }

        let card = Rect(main_x, y, main_w, STATUS_H);
        draw_preference_group(canvas, card, theme);
        let ix = card.0 + 18;
        let iw = card.2 - 36;
        let mut cy = card.1 + 16;

        let status_word = if self.bluetooth.powered {
            if self.bluetooth.discovering {
                self.messages.get("settings-bt-scanning")
            } else {
                self.messages.get("shell-control-on")
            }
        } else {
            self.messages.get("shell-control-off")
        };
        let status_line = if self.bluetooth.alias.is_empty() {
            status_word
        } else {
            format!("{} · {status_word}", self.bluetooth.alias)
        };
        let scan_lbl = if self.bluetooth.discovering {
            self.messages.get("settings-bt-stop-scan")
        } else {
            self.messages.get("settings-bt-scan")
        };
        let sw = (canvas.measure_text(&scan_lbl, Face::Interface, Metrics::FONT_BODY) + 60)
            .max(120);
        canvas.label(
            Rect(ix, cy, iw - sw - 12, 28),
            &status_line,
            Metrics::FONT_BODY,
            theme.text,
        );
        let scan_r = Rect(ix + iw - sw, cy - 2, sw, 32);
        draw_button(
            canvas,
            a11y,
            scan_r,
            &ButtonSpec {
                id: WidgetId(311),
                label: &scan_lbl,
                variant: ButtonVariant::Glass,
                size: ControlSize::Default,
                icon: Some(UiIcon::Refresh),
                state: ControlState {
                    hovered: hovered(scan_r),
                    disabled: !self.bluetooth.powered,
                    ..Default::default()
                },
                spinner_tick: 0,
            },
            theme,
            appearance,
        );
        hits.bluetooth.scan_btn = Some(scan_r);
        cy += 42;

        let power_r = Rect(ix, cy, iw, 36);
        let bt_lbl = self.messages.get("settings-nav-bluetooth");
        draw_switch_row(
            canvas,
            a11y,
            power_r,
            &bt_lbl,
            None,
            &ToggleSpec {
                id: WidgetId(312),
                label: &bt_lbl,
                checked: self.bluetooth.powered,
                indeterminate: false,
                state: ControlState {
                    hovered: hovered(power_r),
                    ..Default::default()
                },
                progress: Some(self.bt_anim.value()),
                lift: None,
            },
            theme,
        );
        hits.bluetooth.power_switch = Some(power_r);

        if !self.bluetooth.powered {
            return;
        }
        y += STATUS_H + 14;

        let paired: Vec<&BluetoothDevice> = self
            .bluetooth
            .devices
            .iter()
            .filter(|d| d.paired || d.connected)
            .collect();
        let nearby: Vec<&BluetoothDevice> = self
            .bluetooth
            .devices
            .iter()
            .filter(|d| !d.paired && !d.connected)
            .collect();

        // My Devices
        draw_preference_heading(
            canvas,
            Rect(main_x + 2, y, main_w - 4, 24),
            &self.messages.get("settings-bt-my-devices"),
            theme,
        );
        y += 30;
        let my_h = 16 + ROW_H * paired.len().max(1) as i32;
        let my_card = Rect(main_x, y, main_w, my_h);
        draw_preference_group(canvas, my_card, theme);
        let mut ry = my_card.1 + 8;
        if paired.is_empty() {
            canvas.label(
                Rect(ix, ry + 8, iw, 24),
                &self.messages.get("settings-bt-no-paired"),
                Metrics::FONT_SECONDARY,
                theme.secondary,
            );
        } else {
            for (idx, dev) in paired.iter().enumerate() {
                if idx > 0 {
                    draw_settings_divider(canvas, Rect(ix, ry - 4, iw, 1), theme);
                }
                let busy = self.bt_busy_path.as_deref() == Some(dev.object_path.as_str());
                let sub = if busy {
                    self.messages.get("shell-bluetooth-connecting")
                } else if dev.connected {
                    if let Some(pct) = dev.battery_pct {
                        format!("{} · {pct}%", self.messages.get("shell-network-connected"))
                    } else {
                        self.messages.get("shell-network-connected")
                    }
                } else {
                    self.messages.get("shell-wifi-not-connected")
                };

                let forget_lbl = self.messages.get("settings-bt-forget");
                let fw = (canvas.measure_text(&forget_lbl, Face::Interface, 13) + 24).max(78);
                let act_lbl = if dev.connected {
                    self.messages.get("settings-net-disconnect")
                } else {
                    self.messages.get("settings-net-connect")
                };
                let aw = (canvas.measure_text(&act_lbl, Face::Interface, 13) + 28).max(106);

                let forget_r = Rect(ix + iw - fw, ry + 8, fw, 32);
                let act_r = Rect(forget_r.0 - aw - 8, ry + 8, aw, 32);
                let text_w = (act_r.0 - (ix + 38) - 8).max(60);

                canvas.alpha_rounded(
                    Rect(ix, ry + 9, 30, 30),
                    8,
                    if dev.connected {
                        theme.accent
                    } else {
                        theme.secondary
                    },
                    if dev.connected { 36 } else { 24 },
                );
                canvas.icon(
                    Rect(ix + 6, ry + 15, 18, 18),
                    dev.ui_icon(),
                    if dev.connected {
                        theme.accent
                    } else {
                        theme.text
                    },
                );
                canvas.text(
                    Rect(ix + 38, ry + 6, text_w, 20),
                    &dev.name,
                    Face::InterfaceSemibold,
                    Metrics::FONT_BODY,
                    theme.text,
                );
                canvas.label(
                    Rect(ix + 38, ry + 25, text_w, 17),
                    &sub,
                    Metrics::FONT_CAPTION,
                    theme.secondary,
                );

                draw_button(
                    canvas,
                    a11y,
                    act_r,
                    &ButtonSpec {
                        id: WidgetId(320 + idx as u64 * 2),
                        label: &act_lbl,
                        variant: ButtonVariant::Glass,
                        size: ControlSize::Default,
                        icon: None,
                        state: ControlState {
                            hovered: hovered(act_r),
                            disabled: self.bt_busy_path.is_some(),
                            ..Default::default()
                        },
                        spinner_tick: 0,
                    },
                    theme,
                    appearance,
                );
                draw_button(
                    canvas,
                    a11y,
                    forget_r,
                    &ButtonSpec {
                        id: WidgetId(321 + idx as u64 * 2),
                        label: &forget_lbl,
                        variant: ButtonVariant::Glass,
                        size: ControlSize::Default,
                        icon: None,
                        state: ControlState {
                            hovered: hovered(forget_r),
                            disabled: self.bt_busy_path.is_some(),
                            ..Default::default()
                        },
                        spinner_tick: 0,
                    },
                    theme,
                    appearance,
                );
                hits.bluetooth
                    .connect_btns
                    .push((dev.object_path.clone(), dev.connected, act_r));
                hits.bluetooth
                    .forget_btns
                    .push((dev.object_path.clone(), forget_r));
                ry += ROW_H;
            }
        }
        y += my_h + 14;

        // Nearby Devices
        draw_preference_heading(
            canvas,
            Rect(main_x + 2, y, main_w - 4, 24),
            &self.messages.get("settings-bt-nearby"),
            theme,
        );
        y += 30;
        let near_h = 16 + ROW_H * nearby.len().max(1) as i32;
        let near_card = Rect(main_x, y, main_w, near_h);
        draw_preference_group(canvas, near_card, theme);
        ry = near_card.1 + 8;
        if nearby.is_empty() {
            canvas.label(
                Rect(ix, ry + 8, iw, 24),
                &self.messages.get("settings-bt-no-nearby"),
                Metrics::FONT_SECONDARY,
                theme.secondary,
            );
        } else {
            for (idx, dev) in nearby.iter().enumerate() {
                if idx > 0 {
                    draw_settings_divider(canvas, Rect(ix, ry - 4, iw, 1), theme);
                }
                let busy = self.bt_busy_path.as_deref() == Some(dev.object_path.as_str());
                let pair_lbl = if busy {
                    self.messages.get("shell-bluetooth-connecting")
                } else {
                    self.messages.get("settings-bt-pair")
                };
                let pw = (canvas.measure_text(&pair_lbl, Face::Interface, 13) + 28).max(118);
                let pair_r = Rect(ix + iw - pw, ry + 8, pw, 32);
                let text_w = (pair_r.0 - (ix + 38) - 8).max(60);

                canvas.alpha_rounded(Rect(ix, ry + 9, 30, 30), 8, theme.secondary, 24);
                canvas.icon(Rect(ix + 6, ry + 15, 18, 18), dev.ui_icon(), theme.text);
                canvas.text(
                    Rect(ix + 38, ry + 6, text_w, 20),
                    &dev.name,
                    Face::InterfaceSemibold,
                    Metrics::FONT_BODY,
                    theme.text,
                );
                canvas.label(
                    Rect(ix + 38, ry + 25, text_w, 17),
                    &dev.address,
                    Metrics::FONT_CAPTION,
                    theme.secondary,
                );
                draw_button(
                    canvas,
                    a11y,
                    pair_r,
                    &ButtonSpec {
                        id: WidgetId(360 + idx as u64),
                        label: &pair_lbl,
                        variant: ButtonVariant::Primary,
                        size: ControlSize::Default,
                        icon: None,
                        state: ControlState {
                            hovered: hovered(pair_r),
                            disabled: self.bt_busy_path.is_some(),
                            ..Default::default()
                        },
                        spinner_tick: 0,
                    },
                    theme,
                    appearance,
                );
                hits.bluetooth
                    .pair_btns
                    .push((dev.object_path.clone(), pair_r));
                ry += ROW_H;
            }
        }
    }
}
