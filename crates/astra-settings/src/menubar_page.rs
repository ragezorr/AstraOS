use astra_ui::{
    A11yTree, Canvas, ControlState, Rect, ToggleSpec, draw_preference_group,
    draw_preference_heading, draw_settings_divider, draw_switch_row,
};

use crate::{MenuBarField, SettingsApp, SettingsHits};

pub(super) const HEIGHT: i32 = 340;

impl SettingsApp {
    pub(super) fn draw_menubar(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        hits: &mut SettingsHits,
        Rect(x, y, width, _): Rect,
    ) {
        let theme = self.theme;
        let focused = |field| {
            self.window_focused && !self.search_focused && self.menubar_focus == Some(field)
        };
        let hovered = |rect: Rect| self.pointer.is_some_and(|(px, py)| rect.contains(px, py));

        let groups = [
            (
                "settings-menubar-group-style",
                y,
                &[MenuBarField::Background][..],
            ),
            (
                "settings-menubar-group-controls",
                y + 132,
                &[
                    MenuBarField::BatteryPercentage,
                    MenuBarField::Sound,
                    MenuBarField::Input,
                ][..],
            ),
        ];

        for (heading_key, group_y, fields) in groups {
            let heading = self.messages.get(heading_key);
            draw_preference_heading(canvas, Rect(x + 2, group_y, width - 4, 24), &heading, theme);
            let group = Rect(x, group_y + 30, width, 16 + fields.len() as i32 * 64);
            draw_preference_group(canvas, group, theme);
            for (index, &field) in fields.iter().enumerate() {
                let (title_key, hint_key, checked, progress) = match field {
                    MenuBarField::Background => (
                        "settings-appearance-menubar-bg",
                        "settings-appearance-menubar-bg-desc",
                        self.appearance.menu_bar_background,
                        self.menubar_bg_anim.value(),
                    ),
                    MenuBarField::BatteryPercentage => (
                        "settings-appearance-battery-pct",
                        "settings-appearance-battery-pct-desc",
                        self.appearance.show_battery_percentage,
                        self.battery_pct_anim.value(),
                    ),
                    MenuBarField::Sound => (
                        "settings-menubar-sound",
                        "settings-menubar-sound-desc",
                        self.appearance.show_menu_bar_sound,
                        self.menubar_sound_anim.value(),
                    ),
                    MenuBarField::Input => (
                        "settings-menubar-input",
                        "settings-menubar-input-desc",
                        self.appearance.show_menu_bar_input,
                        self.menubar_input_anim.value(),
                    ),
                };
                let rect = Rect(x + 16, group.1 + 9 + index as i32 * 64, width - 32, 58);
                if index > 0 {
                    draw_settings_divider(canvas, Rect(rect.0, rect.1 - 5, rect.2, 1), theme);
                }
                let title = self.messages.get(title_key);
                let hint = self.messages.get(hint_key);
                draw_switch_row(
                    canvas,
                    a11y,
                    rect,
                    &title,
                    Some(&hint),
                    &ToggleSpec {
                        id: field.id(),
                        label: &title,
                        checked,
                        indeterminate: false,
                        state: ControlState {
                            hovered: hovered(rect),
                            focused: focused(field),
                            ..Default::default()
                        },
                        progress: Some(progress),
                        lift: None,
                    },
                    theme,
                );
                hits.menubar.push((field, rect));
            }
        }
    }
}
