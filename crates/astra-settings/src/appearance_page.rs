use astra_ui::{
    A11yTree, Canvas, ControlState, Face, Metrics, Rect, SliderSpec, ThemeChoiceSpec, ThemeMode,
    ToggleSpec, draw_glass_preview, draw_preference_group, draw_preference_heading,
    draw_settings_divider, draw_slider, draw_switch_row, draw_theme_choice,
};

use crate::{AppearanceField, SettingsApp, SettingsHits};

pub(super) const HEIGHT: i32 = 710;

impl SettingsApp {
    pub(super) fn draw_appearance(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        hits: &mut SettingsHits,
        Rect(x, y, width, _): Rect,
    ) {
        let theme = self.theme;
        let appearance = self.appearance;
        let focused = |field| {
            self.window_focused && !self.search_focused && self.appearance_focus == Some(field)
        };
        let hovered = |rect: Rect| self.pointer.is_some_and(|(px, py)| rect.contains(px, py));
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

        // Liquid Glass intensity preview + slider (macOS 27 Appearance style)
        let glass_y = y + 180;
        let glass_heading = self.messages.get("settings-appearance-glass");
        draw_preference_heading(
            canvas,
            Rect(x + 2, glass_y, width - 4, 24),
            &glass_heading,
            theme,
        );
        let glass_group = Rect(x, glass_y + 30, width, 188);
        draw_preference_group(canvas, glass_group, theme);
        let preview_rect = Rect(x + 16, glass_group.1 + 14, width - 32, 92);
        draw_glass_preview(canvas, preview_rect, theme, appearance);

        let slider_rect = Rect(x + 16, glass_group.1 + 116, width - 32, 36);
        let pct_text = format!("{}%", appearance.glass_intensity.min(100));
        draw_slider(
            canvas,
            a11y,
            slider_rect,
            &SliderSpec {
                id: AppearanceField::GlassIntensity.id(),
                label: &glass_heading,
                value: f32::from(appearance.glass_intensity.min(100)) / 100.0,
                value_text: Some(&pct_text),
                state: ControlState {
                    disabled: appearance.reduced_transparency,
                    pressed: self.dragging_glass_intensity,
                    hovered: !appearance.reduced_transparency && hovered(slider_rect),
                    focused: focused(AppearanceField::GlassIntensity),
                    ..Default::default()
                },
                pointer: self.pointer,
            },
            theme,
            appearance,
        );
        hits.glass_intensity_slider = Some(slider_rect);
        hits.appearance
            .push((AppearanceField::GlassIntensity, slider_rect));

        let clear_lbl = self.messages.get("settings-appearance-glass-clear");
        let tinted_lbl = self.messages.get("settings-appearance-glass-tinted");
        let tinted_w =
            canvas.measure_text(&tinted_lbl, Face::Interface, Metrics::FONT_CAPTION) + 4;
        let caption_y = glass_group.1 + 158;
        canvas.label(
            Rect(x + 16, caption_y, (width - 32) / 2, 16),
            &clear_lbl,
            Metrics::FONT_CAPTION,
            theme.secondary,
        );
        canvas.label(
            Rect(x + width - 16 - tinted_w, caption_y, tinted_w, 16),
            &tinted_lbl,
            Metrics::FONT_CAPTION,
            theme.secondary,
        );

        let window = AppearanceField::WindowButtons;
        let motion = AppearanceField::Motion;
        let transparency = AppearanceField::Transparency;
        for (heading, group_y, fields) in [
            ("settings-group-windows", y + 422, &[window][..]),
            (
                "settings-group-accessibility",
                y + 536,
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
                    AppearanceField::Light
                    | AppearanceField::Dark
                    | AppearanceField::GlassIntensity => continue,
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
