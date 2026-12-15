use astra_i18n::Messages;
use astra_ui::{
    A11yTree, AlertKind, ButtonSpec, ButtonVariant, Canvas, ControlSize, ControlState, Face,
    PackageUpdate, Rect, ToggleSpec, UiIcon, UpdateCache, UpdateCheckResult, WidgetId,
    draw_alert, draw_button, draw_preference_group, draw_preference_heading,
    draw_settings_divider, draw_switch_row,
};

use crate::{SettingsApp, SettingsHits};

const ROW_H: i32 = 46;
const STATUS_H: i32 = 108;

#[derive(Default, Clone)]
pub(super) struct UpdatesHits {
    pub check_btn: Option<Rect>,
    pub install_btn: Option<Rect>,
    pub auto_check_switch: Option<Rect>,
}

pub(super) fn snapshot_mock_cache() -> UpdateCache {
    let astra_updates = vec![
        PackageUpdate {
            name: "astra-shell".to_owned(),
            old_version: "0.6.0-1".to_owned(),
            new_version: "0.6.1-1".to_owned(),
            repo: "astraos".to_owned(),
            is_astra: true,
        },
        PackageUpdate {
            name: "astra-compositor".to_owned(),
            old_version: "0.6.0-1".to_owned(),
            new_version: "0.6.1-1".to_owned(),
            repo: "astraos".to_owned(),
            is_astra: true,
        },
    ];
    let arch_updates = vec![
        PackageUpdate {
            name: "linux".to_owned(),
            old_version: "6.18.1-1".to_owned(),
            new_version: "6.18.2-1".to_owned(),
            repo: "core".to_owned(),
            is_astra: false,
        },
        PackageUpdate {
            name: "mesa".to_owned(),
            old_version: "25.0.1-1".to_owned(),
            new_version: "25.0.2-1".to_owned(),
            repo: "extra".to_owned(),
            is_astra: false,
        },
    ];
    let result = UpdateCheckResult {
        checked_at_epoch: astra_ui::now_epoch_secs().saturating_sub(300),
        astra_updates,
        arch_updates,
        requires_reboot: true,
        error: None,
    };
    let sig = result.signature();
    UpdateCache {
        result,
        last_notified_signature: sig,
    }
}

pub(super) fn content_height(result: &UpdateCheckResult) -> i32 {
    let mut h = STATUS_H + 14;
    if result.requires_reboot {
        h += 50;
    }
    if result.error.is_some() {
        h += 50;
    }
    // Auto-check toggle group (heading + 48 card + spacing)
    h += 92;
    let astra_rows = result.astra_updates.len().max(1) as i32;
    let arch_rows = result.arch_updates.len().max(1) as i32;
    h += 38 + (12 + astra_rows * ROW_H) + 18;
    h += 38 + (12 + arch_rows * ROW_H);
    h
}

fn format_checked_subtitle(
    messages: &Messages,
    checked_at_epoch: u64,
    checking: bool,
) -> String {
    if checking {
        return messages.get("settings-updates-checking");
    }
    if checked_at_epoch == 0 {
        return messages.get("settings-updates-never-checked");
    }
    let now = astra_ui::now_epoch_secs();
    let elapsed = now.saturating_sub(checked_at_epoch);
    if elapsed < 60 {
        messages.get("settings-updates-checked-just-now")
    } else if elapsed < 3600 {
        let mins = (elapsed / 60).max(1).to_string();
        messages.get_with_args("settings-updates-checked-mins", &[("mins", &mins)])
    } else {
        let hours = (elapsed / 3600).max(1).to_string();
        messages.get_with_args("settings-updates-checked-hours", &[("hours", &hours)])
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_update_package_group(
    canvas: &mut Canvas<'_>,
    main_x: i32,
    y: &mut i32,
    main_w: i32,
    heading: &str,
    empty_label: &str,
    packages: &[PackageUpdate],
    theme: astra_ui::Theme,
) {
    draw_preference_heading(canvas, Rect(main_x + 2, *y, main_w - 4, 24), heading, theme);
    *y += 28;
    let rows = packages.len().max(1) as i32;
    let card = Rect(main_x, *y, main_w, 12 + rows * ROW_H);
    draw_preference_group(canvas, card, theme);

    if packages.is_empty() {
        canvas.label(
            Rect(card.0 + 16, card.1 + 16, card.2 - 32, 22),
            empty_label,
            13,
            theme.secondary,
        );
    } else {
        for (idx, pkg) in packages.iter().enumerate() {
            let row = Rect(card.0 + 16, card.1 + 6 + idx as i32 * ROW_H, card.2 - 32, ROW_H);
            if idx > 0 {
                draw_settings_divider(canvas, Rect(row.0, row.1, row.2, 1), theme);
            }
            let version_text = format!("{} -> {} ({})", pkg.old_version, pkg.new_version, pkg.repo);
            let ver_w = canvas
                .measure_text(&version_text, Face::Interface, 12)
                .min((row.2 / 2).max(120));
            let name_w = (row.2 - ver_w - 16).max(80);
            canvas.label(
                Rect(row.0, row.1 + 12, name_w, 22),
                &pkg.name,
                13,
                theme.text,
            );
            canvas.label(
                Rect(row.0 + row.2 - ver_w, row.1 + 13, ver_w, 20),
                &version_text,
                12,
                theme.secondary,
            );
        }
    }
    *y += card.3 + 18;
}

impl SettingsApp {
    pub(super) fn draw_updates(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        hits: &mut SettingsHits,
        Rect(main_x, mut y, main_w, _): Rect,
    ) {
        let theme = self.theme;
        let appearance = self.appearance;
        let hovered = |rect: Rect| self.pointer.is_some_and(|(x, y)| rect.contains(x, y));
        let result = &self.updates_cache.result;
        let total = result.total_count();

        // Top summary card + Check Now / Install All Updates buttons
        let card = Rect(main_x, y, main_w, STATUS_H);
        draw_preference_group(canvas, card, theme);
        canvas.icon(
            Rect(card.0 + 16, card.1 + 18, 22, 22),
            if total == 0 {
                UiIcon::Check
            } else {
                UiIcon::Download
            },
            if total == 0 {
                theme.secondary
            } else {
                theme.accent
            },
        );
        let headline = if total == 0 {
            self.messages.get("settings-updates-status-uptodate")
        } else {
            let count_s = total.to_string();
            self.messages
                .get_with_args("settings-updates-status-available", &[("count", &count_s)])
        };
        let subtitle =
            format_checked_subtitle(&self.messages, result.checked_at_epoch, self.updates_checking);
        canvas.label(
            Rect(card.0 + 48, card.1 + 15, card.2 - 64, 22),
            &headline,
            15,
            theme.text,
        );
        canvas.label(
            Rect(card.0 + 48, card.1 + 38, card.2 - 64, 18),
            &subtitle,
            12,
            theme.secondary,
        );

        let check_lbl = if self.updates_checking {
            self.messages.get("settings-updates-checking")
        } else {
            self.messages.get("settings-updates-check-now")
        };
        let check_w = (canvas.measure_text(&check_lbl, Face::Interface, 13) + 60).clamp(132, 220);
        let check_r = Rect(card.0 + 48, card.1 + 64, check_w, 30);
        draw_button(
            canvas,
            a11y,
            check_r,
            &ButtonSpec {
                id: WidgetId(730),
                label: &check_lbl,
                variant: ButtonVariant::Glass,
                size: ControlSize::Default,
                icon: Some(UiIcon::Refresh),
                state: ControlState {
                    hovered: hovered(check_r),
                    disabled: self.updates_checking,
                    ..Default::default()
                },
                spinner_tick: 0,
            },
            theme,
            appearance,
        );
        hits.updates.check_btn = Some(check_r);

        if total > 0 {
            let install_lbl = self.messages.get("settings-updates-install-all");
            let install_w =
                (canvas.measure_text(&install_lbl, Face::Interface, 13) + 60).clamp(156, 260);
            let install_r = Rect(check_r.0 + check_r.2 + 10, card.1 + 64, install_w, 30);
            draw_button(
                canvas,
                a11y,
                install_r,
                &ButtonSpec {
                    id: WidgetId(731),
                    label: &install_lbl,
                    variant: ButtonVariant::Primary,
                    size: ControlSize::Default,
                    icon: Some(UiIcon::Download),
                    state: ControlState {
                        hovered: hovered(install_r),
                        disabled: self.updates_checking,
                        ..Default::default()
                    },
                    spinner_tick: 0,
                },
                theme,
                appearance,
            );
            hits.updates.install_btn = Some(install_r);
        } else {
            hits.updates.install_btn = None;
        }
        y += card.3 + 14;

        if result.requires_reboot {
            let alert_r = Rect(main_x, y, main_w, 40);
            draw_alert(
                canvas,
                a11y,
                alert_r,
                WidgetId(732),
                AlertKind::Warning,
                &self.messages.get("settings-updates-reboot-notice"),
                theme,
            );
            y += 50;
        }
        if let Some(err) = &result.error {
            let alert_r = Rect(main_x, y, main_w, 40);
            let msg = self
                .messages
                .get_with_args("settings-updates-check-error", &[("detail", err)]);
            draw_alert(
                canvas,
                a11y,
                alert_r,
                WidgetId(733),
                AlertKind::Error,
                &msg,
                theme,
            );
            y += 50;
        }

        // Auto-check toggle
        draw_preference_heading(
            canvas,
            Rect(main_x + 2, y, main_w - 4, 24),
            &self.messages.get("settings-updates-auto-group"),
            theme,
        );
        y += 28;
        let auto_r = Rect(main_x, y, main_w, 48);
        draw_preference_group(canvas, auto_r, theme);
        let auto_row = Rect(auto_r.0 + 18, auto_r.1 + 6, auto_r.2 - 36, 36);
        let auto_lbl = self.messages.get("settings-updates-auto-check");
        draw_switch_row(
            canvas,
            a11y,
            auto_row,
            &auto_lbl,
            None,
            &ToggleSpec {
                id: WidgetId(734),
                label: &auto_lbl,
                checked: self.updates_config.auto_check,
                indeterminate: false,
                state: ControlState {
                    hovered: hovered(auto_row),
                    ..Default::default()
                },
                progress: Some(self.updates_auto_anim.value()),
                lift: None,
            },
            theme,
        );
        hits.updates.auto_check_switch = Some(auto_row);
        y += 64;

        let none_lbl = self.messages.get("settings-updates-none");
        draw_update_package_group(
            canvas,
            main_x,
            &mut y,
            main_w,
            &self.messages.get("settings-updates-astra-group"),
            &none_lbl,
            &result.astra_updates,
            theme,
        );
        draw_update_package_group(
            canvas,
            main_x,
            &mut y,
            main_w,
            &self.messages.get("settings-updates-arch-group"),
            &none_lbl,
            &result.arch_updates,
            theme,
        );
    }
}
