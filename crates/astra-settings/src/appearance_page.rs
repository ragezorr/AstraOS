use astra_ui::{
    A11yTree, Canvas, ControlState, Rect, ThemeChoiceSpec, ThemeMode, ToggleSpec,
    draw_preference_group, draw_preference_heading, draw_settings_divider, draw_switch_row,
    draw_theme_choice,
};

use crate::{AppearanceField, SettingsApp, SettingsHits};

pub(super) const HEIGHT: i32 = 468;

impl SettingsApp {
    pub(super) fn draw_appearance(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        hits: &mut SettingsHits,
        Rect(x, y, width, _): Rect,
    ) {
        let theme = self.theme;
        let focused = |field| {
            self.window_focused && !self.search_focused && self.appearance_focus == Some(field)
        };
        let hovered = |rect: Rect| self.pointer.is_some_and(|(x, y)| rect.contains(x, y));
        let heading = self.messages.get("settings-appearance-theme");
        draw_preference_heading(canvas, Rect(x + 2, y, width - 4, 24), &heading, theme);

        let choice_width = (width - 12) / 2;
        for (index, (field, mode, key)) in [
            (
                AppearanceField::Light,
                ThemeMode::Light,
                "settings-appearance-light",
            ),
            (
                AppearanceField::Dark,
                ThemeMode::Dark,
                "settings-appearance-dark",
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let rect = Rect(
                x + index as i32 * (choice_width + 12),
                y + 30,
                choice_width,
                127,
            );
            let label = self.messages.get(key);
            draw_theme_choice(
                canvas,
                a11y,
                rect,
                &ThemeChoiceSpec {
                    id: field.id(),
                    label: &label,
                    mode,
                    selected: self.appearance.mode == mode,
                    state: ControlState {
                        hovered: hovered(rect),
                        focused: focused(field),
                        ..Default::default()
                    },
                },
                theme,
            );
            hits.appearance.push((field, rect));
        }

        let window = AppearanceField::WindowButtons;
        let motion = AppearanceField::Motion;
        let transparency = AppearanceField::Transparency;
        for (heading, group_y, fields) in [
            ("settings-group-windows", y + 180, &[window][..]),
            (
                "settings-group-accessibility",
                y + 294,
                &[motion, transparency][..],
            ),
        ] {
            let heading = self.messages.get(heading);
            draw_preference_heading(canvas, Rect(x + 2, group_y, width - 4, 24), &heading, theme);
            let group = Rect(x, group_y + 30, width, 16 + fields.len() as i32 * 64);
            draw_preference_group(canvas, group, theme);
            for (index, &field) in fields.iter().enumerate() {
                let (title_key, hint_key, checked, progress) = match field {
                    AppearanceField::WindowButtons => (
                        "settings-appearance-colored-controls",
                        "settings-appearance-colored-controls-desc",
                        self.appearance.colored_window_controls,
                        self.colored_controls_anim.value(),
                    ),
                    AppearanceField::Motion => (
                        "settings-appearance-motion",
                        "settings-appearance-motion-desc",
                        self.appearance.reduced_motion,
                        self.motion_anim.value(),
                    ),
                    AppearanceField::Transparency => (
                        "settings-appearance-transparency",
                        "settings-appearance-transparency-desc",
                        self.appearance.reduced_transparency,
                        self.transp_anim.value(),
                    ),
                    AppearanceField::Light | AppearanceField::Dark => continue,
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
                hits.appearance.push((field, rect));
            }
        }
    }
}
