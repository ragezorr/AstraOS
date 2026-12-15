use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Canvas, ControlSize, ControlState, LidCloseAction, Metrics, Rect,
    SegmentedSpec, SelectSpec, ToggleSpec, UiIcon, WidgetId, draw_preference_group,
    draw_preference_heading, draw_segmented_control, draw_select, draw_settings_divider,
    draw_switch_row,
};

use crate::{
    OpenMenu, SettingsApp, SettingsHits,
    power_backend::{BatterySummary, PowerProfile, PowerProfileState},
};

pub(super) const HEIGHT: i32 = 528;

pub(super) const SCREEN_OFF_SECS: [u32; 7] = [60, 180, 300, 600, 900, 1800, 0];
pub(super) const AUTO_LOCK_SECS: [u32; 7] = [60, 180, 300, 600, 900, 1800, 0];
pub(super) const SUSPEND_SECS: [u32; 6] = [300, 600, 900, 1800, 3600, 0];
pub(super) const LID_ACTIONS: [LidCloseAction; 3] = [
    LidCloseAction::Suspend,
    LidCloseAction::Lock,
    LidCloseAction::Nothing,
];

#[derive(Default, Clone)]
pub(super) struct PowerHits {
    pub profile_seg: Option<Rect>,
    pub screen_off_select: Option<Rect>,
    pub auto_lock_select: Option<Rect>,
    pub suspend_select: Option<Rect>,
    pub lock_on_suspend_switch: Option<Rect>,
    pub lid_select: Option<Rect>,
}

pub(super) fn timeout_label(messages: &Messages, secs: u32) -> String {
    match secs {
        0 => messages.get("settings-power-never"),
        60 => messages.get("settings-power-1m"),
        180 => messages.get("settings-power-3m"),
        300 => messages.get("settings-power-5m"),
        600 => messages.get("settings-power-10m"),
        900 => messages.get("settings-power-15m"),
        1800 => messages.get("settings-power-30m"),
        3600 => messages.get("settings-power-1h"),
        other => format!("{} min", (other / 60).max(1)),
    }
}

pub(super) fn lid_action_label(messages: &Messages, action: LidCloseAction) -> String {
    match action {
        LidCloseAction::Suspend => messages.get("settings-power-lid-suspend"),
        LidCloseAction::Lock => messages.get("settings-power-lid-lock"),
        LidCloseAction::Nothing => messages.get("settings-power-lid-nothing"),
    }
}

pub(super) fn snapshot_mock() -> (PowerProfileState, BatterySummary) {
    (
        PowerProfileState {
            available: true,
            active: PowerProfile::Balanced,
            available_profiles: PowerProfile::ALL.to_vec(),
            backend: "ppd-dbus",
        },
        BatterySummary {
            present: true,
            percent: 82,
            charging: true,
        },
    )
}

impl SettingsApp {
    pub(super) fn draw_power(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        hits: &mut SettingsHits,
        Rect(main_x, mut y, main_w, _): Rect,
    ) {
        let theme = self.theme;
        let appearance = self.appearance;
        let hovered = |rect: Rect| self.pointer.is_some_and(|(x, y)| rect.contains(x, y));

        // Group 1: Power Mode
        draw_preference_heading(
            canvas,
            Rect(main_x + 2, y, main_w - 4, 24),
            &self.messages.get("settings-power-mode-group"),
            theme,
        );
        y += 30;
        let mode_card = Rect(main_x, y, main_w, 98);
        draw_preference_group(canvas, mode_card, theme);
        let ix = mode_card.0 + 18;
        let iw = mode_card.2 - 36;
        let mut cy = mode_card.1 + 14;

        let subtitle = if self.battery.present {
            let key = if self.battery.charging {
                "shell-battery-charging"
            } else {
                "shell-battery-discharging"
            };
            format!(
                "{} · {}%",
                self.messages.get(key),
                self.battery.percent
            )
        } else if !self.power_profiles.available {
            self.messages.get("settings-power-profile-unavailable")
        } else {
            self.messages.get("settings-power-profile-desc")
        };

        canvas.alpha_rounded(Rect(ix, cy, 32, 32), 8, theme.accent, 28);
        canvas.icon(
            Rect(ix + 5, cy + 8, 22, 16),
            if self.battery.present {
                UiIcon::Battery(self.battery.percent, self.battery.charging)
            } else {
                UiIcon::Power
            },
            theme.accent,
        );
        canvas.label(
            Rect(ix + 42, cy, iw - 42, 18),
            &self.messages.get("settings-power-profile"),
            Metrics::FONT_BODY,
            theme.text,
        );
        canvas.label(
            Rect(ix + 42, cy + 18, iw - 42, 16),
            &subtitle,
            Metrics::FONT_CAPTION,
            theme.secondary,
        );
        cy += 42;

        let seg_r = Rect(ix, cy, iw.min(440), 32);
        let p_saver = self.messages.get("settings-power-saver");
        let p_bal = self.messages.get("settings-power-balanced");
        let p_perf = self.messages.get("settings-power-performance");
        let opts = [p_saver.as_str(), p_bal.as_str(), p_perf.as_str()];
        let selected = PowerProfile::ALL
            .iter()
            .position(|p| *p == self.power_profiles.active)
            .unwrap_or(1);
        draw_segmented_control(
            canvas,
            a11y,
            seg_r,
            &SegmentedSpec {
                id: WidgetId(401),
                labels: &opts,
                selected,
                focused: false,
                animated_index: Some(self.power_profile_anim.value()),
                pointer: self.pointer,
            },
            theme,
            appearance,
        );
        if self.power_profiles.available {
            hits.power.profile_seg = Some(seg_r);
        }
        y += mode_card.3 + 16;

        // Group 2: Screen & Idle
        draw_preference_heading(
            canvas,
            Rect(main_x + 2, y, main_w - 4, 24),
            &self.messages.get("settings-power-idle-group"),
            theme,
        );
        y += 30;
        let idle_card = Rect(main_x, y, main_w, 260);
        draw_preference_group(canvas, idle_card, theme);
        cy = idle_card.1 + 14;

        let sel_w = iw.min(260);
        let screen_r = Rect(ix, cy, sel_w, 56);
        let screen_lbl = self.messages.get("settings-power-screen-off");
        let screen_val = timeout_label(&self.messages, self.power_config.screen_off_secs);
        draw_select(
            canvas,
            a11y,
            screen_r,
            &SelectSpec {
                id: WidgetId(402),
                label: &screen_lbl,
                value: &screen_val,
                size: ControlSize::Default,
                open: self.open_menu == OpenMenu::PowerScreenOff,
                state: ControlState {
                    hovered: hovered(screen_r),
                    ..Default::default()
                },
            },
            theme,
            appearance,
        );
        hits.power.screen_off_select = Some(screen_r);

        let lock_x = ix + sel_w + 16;
        let lock_w = (iw - sel_w - 16).max(160);
        let lock_r = Rect(lock_x, cy, lock_w.min(260), 56);
        let lock_lbl = self.messages.get("settings-power-auto-lock");
        let lock_val = timeout_label(&self.messages, self.power_config.auto_lock_secs);
        draw_select(
            canvas,
            a11y,
            lock_r,
            &SelectSpec {
                id: WidgetId(403),
                label: &lock_lbl,
                value: &lock_val,
                size: ControlSize::Default,
                open: self.open_menu == OpenMenu::PowerAutoLock,
                state: ControlState {
                    hovered: hovered(lock_r),
                    ..Default::default()
                },
            },
            theme,
            appearance,
        );
        hits.power.auto_lock_select = Some(lock_r);
        cy += 72;

        let susp_r = Rect(ix, cy, iw.min(360), 56);
        let susp_lbl = self.messages.get("settings-power-suspend");
        let susp_val = timeout_label(&self.messages, self.power_config.suspend_secs);
        draw_select(
            canvas,
            a11y,
            susp_r,
            &SelectSpec {
                id: WidgetId(404),
                label: &susp_lbl,
                value: &susp_val,
                size: ControlSize::Default,
                open: self.open_menu == OpenMenu::PowerSuspend,
                state: ControlState {
                    hovered: hovered(susp_r),
                    ..Default::default()
                },
            },
            theme,
            appearance,
        );
        hits.power.suspend_select = Some(susp_r);
        cy += 72;

        draw_settings_divider(canvas, Rect(ix, cy, iw, 1), theme);
        cy += 8;
        let los_r = Rect(ix, cy, iw, 58);
        let los_lbl = self.messages.get("settings-power-lock-on-suspend");
        let los_desc = self.messages.get("settings-power-lock-on-suspend-desc");
        draw_switch_row(
            canvas,
            a11y,
            los_r,
            &los_lbl,
            Some(&los_desc),
            &ToggleSpec {
                id: WidgetId(405),
                label: &los_lbl,
                checked: self.power_config.lock_on_suspend,
                indeterminate: false,
                state: ControlState {
                    hovered: hovered(los_r),
                    ..Default::default()
                },
                progress: Some(self.lock_on_suspend_anim.value()),
                lift: None,
            },
            theme,
        );
        hits.power.lock_on_suspend_switch = Some(los_r);
        y += idle_card.3 + 16;

        // Group 3: Laptop Lid
        draw_preference_heading(
            canvas,
            Rect(main_x + 2, y, main_w - 4, 24),
            &self.messages.get("settings-power-lid-group"),
            theme,
        );
        y += 30;
        let lid_card = Rect(main_x, y, main_w, 84);
        draw_preference_group(canvas, lid_card, theme);
        let lid_r = Rect(ix, lid_card.1 + 14, iw.min(360), 56);
        let lid_lbl = self.messages.get("settings-power-lid-action");
        let lid_val = lid_action_label(&self.messages, self.power_config.lid_close_action);
        draw_select(
            canvas,
            a11y,
            lid_r,
            &SelectSpec {
                id: WidgetId(406),
                label: &lid_lbl,
                value: &lid_val,
                size: ControlSize::Default,
                open: self.open_menu == OpenMenu::PowerLid,
                state: ControlState {
                    hovered: hovered(lid_r),
                    ..Default::default()
                },
            },
            theme,
            appearance,
        );
        hits.power.lid_select = Some(lid_r);
    }
}
