use super::*;

#[derive(Default, Clone)]
pub(super) struct InputHits {
    pub tap_switch: Option<Rect>,
    pub natural_scroll_switch: Option<Rect>,
    pub dwt_switch: Option<Rect>,
    pub speed_slider: Option<Rect>,
    pub layout_select: Option<Rect>,
    pub toggle_select: Option<Rect>,
}

// Pointer card: 16 top + 3 switch rows (44, 44, 36 + 2 dividers) + 74 slider + 16 bottom ≈ 286;
// Keyboard card: 16 top + 58 + 16 + 58 + 16 bottom = 164; headings 2*30 + gap 20 => ~530.
pub(super) const HEIGHT: i32 = 540;

pub(super) fn toggle_label(messages: &Messages, opt: &str) -> String {
    let key = match astra_ui::sanitize_xkb_toggle(opt) {
        "grp:win_space_toggle" => "settings-input-toggle-win-space",
        "grp:ctrl_shift_toggle" => "settings-input-toggle-ctrl-shift",
        "grp:caps_toggle" => "settings-input-toggle-caps",
        _ => "settings-input-toggle-alt-shift",
    };
    messages.get(key)
}

pub(super) fn speed_to_norm(speed: f32) -> f32 {
    ((speed.clamp(-1.0, 1.0) + 1.0) * 0.5).clamp(0.0, 1.0)
}

pub(super) fn speed_from_norm(norm: f32) -> f32 {
    (((norm.clamp(0.0, 1.0) * 2.0 - 1.0) * 20.0).round() / 20.0).clamp(-1.0, 1.0)
}

impl SettingsApp {
    pub(super) fn draw_input(
        &self,
        canvas: &mut Canvas,
        a11y: &mut A11yTree,
        hits: &mut SettingsHits,
        area: Rect,
    ) {
        let theme = self.theme;
        let appearance = self.appearance;
        let hovered = |rect: Rect| self.pointer.is_some_and(|(x, y)| rect.contains(x, y));
        let main_x = area.0;
        let main_w = area.2;
        let mut y = area.1;

        // Group 1: Touchpad & Mouse
        draw_preference_heading(
            canvas,
            Rect(main_x + 2, y, main_w - 4, 24),
            &self.messages.get("settings-input-pointer-group"),
            theme,
        );
        y += 30;
        let ptr_card = Rect(main_x, y, main_w, 294);
        draw_preference_group(canvas, ptr_card, theme);
        let ix = ptr_card.0 + 18;
        let iw = ptr_card.2 - 36;
        let mut cy = ptr_card.1 + 14;

        let tap_r = Rect(ix, cy, iw, 44);
        let tap_lbl = self.messages.get("settings-input-tap");
        let tap_desc = self.messages.get("settings-input-tap-desc");
        draw_switch_row(
            canvas,
            a11y,
            tap_r,
            &tap_lbl,
            Some(&tap_desc),
            &ToggleSpec {
                id: WidgetId(501),
                label: &tap_lbl,
                checked: self.input_config.tap_to_click,
                indeterminate: false,
                state: ControlState {
                    hovered: hovered(tap_r),
                    ..Default::default()
                },
                progress: Some(self.tap_click_anim.value()),
                lift: None,
            },
            theme,
        );
        hits.input.tap_switch = Some(tap_r);
        cy += 52;

        draw_settings_divider(canvas, Rect(ix, cy - 4, iw, 1), theme);
        let scroll_r = Rect(ix, cy + 4, iw, 44);
        let scroll_lbl = self.messages.get("settings-input-natural-scroll");
        let scroll_desc = self.messages.get("settings-input-natural-scroll-desc");
        draw_switch_row(
            canvas,
            a11y,
            scroll_r,
            &scroll_lbl,
            Some(&scroll_desc),
            &ToggleSpec {
                id: WidgetId(502),
                label: &scroll_lbl,
                checked: self.input_config.natural_scroll,
                indeterminate: false,
                state: ControlState {
                    hovered: hovered(scroll_r),
                    ..Default::default()
                },
                progress: Some(self.natural_scroll_anim.value()),
                lift: None,
            },
            theme,
        );
        hits.input.natural_scroll_switch = Some(scroll_r);
        cy += 56;

        draw_settings_divider(canvas, Rect(ix, cy - 4, iw, 1), theme);
        let dwt_r = Rect(ix, cy + 4, iw, 36);
        let dwt_lbl = self.messages.get("settings-input-dwt");
        draw_switch_row(
            canvas,
            a11y,
            dwt_r,
            &dwt_lbl,
            None,
            &ToggleSpec {
                id: WidgetId(503),
                label: &dwt_lbl,
                checked: self.input_config.disable_while_typing,
                indeterminate: false,
                state: ControlState {
                    hovered: hovered(dwt_r),
                    ..Default::default()
                },
                progress: Some(self.dwt_anim.value()),
                lift: None,
            },
            theme,
        );
        hits.input.dwt_switch = Some(dwt_r);
        cy += 50;

        draw_settings_divider(canvas, Rect(ix, cy - 4, iw, 1), theme);
        let speed_lbl = self.messages.get("settings-input-speed");
        canvas.label(
            Rect(ix, cy + 4, iw - 80, 20),
            &speed_lbl,
            Metrics::FONT_SECONDARY,
            theme.secondary,
        );
        cy += 26;
        let pct_i = (self.input_config.pointer_speed * 100.0).round() as i32;
        let speed_txt = if pct_i > 0 {
            format!("+{pct_i}%")
        } else {
            format!("{pct_i}%")
        };
        let speed_r = Rect(ix, cy, iw.min(420), 40);
        draw_slider(
            canvas,
            a11y,
            speed_r,
            &SliderSpec {
                id: WidgetId(504),
                label: &speed_lbl,
                value: speed_to_norm(self.input_config.pointer_speed),
                value_text: Some(&speed_txt),
                state: ControlState {
                    pressed: self.dragging_pointer_speed,
                    hovered: hovered(speed_r),
                    ..Default::default()
                },
                pointer: self.pointer,
            },
            theme,
            appearance,
        );
        hits.input.speed_slider = Some(speed_r);

        // Group 2: Keyboard
        y = ptr_card.1 + ptr_card.3 + 20;
        draw_preference_heading(
            canvas,
            Rect(main_x + 2, y, main_w - 4, 24),
            &self.messages.get("settings-input-keyboard-group"),
            theme,
        );
        y += 30;
        let kbd_card = Rect(main_x, y, main_w, 166);
        draw_preference_group(canvas, kbd_card, theme);
        cy = kbd_card.1 + 16;

        let sel_w = iw.min(360);
        let lay_r = Rect(ix, cy, sel_w, 58);
        let lay_lbl = self.messages.get("settings-lang-layout");
        draw_select(
            canvas,
            a11y,
            lay_r,
            &SelectSpec {
                id: WidgetId(505),
                label: &lay_lbl,
                value: LAYOUTS[self.layout_idx].1,
                size: ControlSize::Default,
                open: self.open_menu == OpenMenu::InputLayout,
                state: ControlState {
                    hovered: hovered(lay_r),
                    ..Default::default()
                },
            },
            theme,
            appearance,
        );
        hits.input.layout_select = Some(lay_r);
        cy += 74;

        let tog_r = Rect(ix, cy, sel_w, 58);
        let tog_lbl = self.messages.get("settings-input-toggle");
        let tog_val = toggle_label(&self.messages, &self.input_config.xkb_toggle);
        draw_select(
            canvas,
            a11y,
            tog_r,
            &SelectSpec {
                id: WidgetId(506),
                label: &tog_lbl,
                value: &tog_val,
                size: ControlSize::Default,
                open: self.open_menu == OpenMenu::InputToggle,
                state: ControlState {
                    hovered: hovered(tog_r),
                    ..Default::default()
                },
            },
            theme,
            appearance,
        );
        hits.input.toggle_select = Some(tog_r);
    }
}
