mod catalog;

use std::cell::RefCell;
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, AlertKind, AnimatedValue, App, Appearance, ButtonSpec, ButtonVariant, Canvas,
    Color, ControlSize, ControlState, DialogSpec, Event, Face, FocusManager, FrameCache,
    GlassStyle, Keysym, MenuItem, MenuState, Metrics, OffscreenSurface, PANEL_HEIGHT,
    PanelItemSpec, PanelStyle, PathBarItem, Pointer, ProgressSpec, Rect, ScrollState,
    SearchFieldSpec, SegmentedSpec, SelectSpec, ShadowLevel, SheetSpec, SidebarGroup, SidebarItem,
    SidebarSpec, SidebarStyle, SliderSpec, SpringValue, StepItem, StepState, TabBarSpec, TabItem,
    TextFieldSpec, TextInputState, TextKeyResult, Theme, ThemeMode, ToggleSpec, ToolbarItemSpec,
    UiIcon, WidgetId, WindowControlsSpec, WindowOptions, channel, draw_alert, draw_button,
    draw_checkbox, draw_dialog, draw_menu, draw_panel_item, draw_path_bar, draw_progress,
    draw_radio, draw_scroll_edge, draw_scrollbar, draw_search_field, draw_segmented_control,
    draw_select, draw_settings_card, draw_sheet, draw_sidebar, draw_slider, draw_step_sidebar,
    draw_switch, draw_switch_row, draw_tab_bar, draw_text_field, draw_toolbar_group,
    draw_toolbar_title, draw_tooltip, draw_window_controls, render_offscreen, run,
};
use astra_ui::{
    AppBadgeKind, DOCK_SURFACE_HEIGHT, DockConfig, DockIndicator, DockItem, DockMotion, DockStyle,
    LauncherCategory, LauncherCategoryChip, LauncherItem, LauncherSort, LauncherSpec, LauncherView,
    SessionAccount, SessionScreenSpec, draw_dock, draw_dock_with_config, draw_dock_with_motion,
    draw_launcher, draw_session_screen, session_ids,
};

const ID_BTN_DIALOG: WidgetId = WidgetId(10);
const ID_BTN_PRIMARY: WidgetId = WidgetId(11);
const ID_BTN_CLOSE: WidgetId = WidgetId(12);
const ID_SEARCH: WidgetId = WidgetId(15);
const ID_SEGMENTED: WidgetId = WidgetId(16);
const ID_INPUT_HOST: WidgetId = WidgetId(20);
const ID_INPUT_ERR: WidgetId = WidgetId(21);
const ID_INPUT_PASS: WidgetId = WidgetId(22);
const ID_INPUT_REVEALED: WidgetId = WidgetId(23);
const ID_SELECT_LANG: WidgetId = WidgetId(30);
const ID_MENU_LANG: WidgetId = WidgetId(31);
const ID_RADIO_1: WidgetId = WidgetId(40);
const ID_RADIO_2: WidgetId = WidgetId(41);
const ID_CHECKBOX: WidgetId = WidgetId(42);
const ID_SWITCH_HERO: WidgetId = WidgetId(43);
const ID_SWITCH_MOTION: WidgetId = WidgetId(44);
const ID_PROGRESS: WidgetId = WidgetId(50);
const ID_ALERT: WidgetId = WidgetId(51);
const ID_DIALOG: WidgetId = WidgetId(60);
const ID_DIALOG_CANCEL: WidgetId = WidgetId(61);
const ID_DIALOG_CONFIRM: WidgetId = WidgetId(62);

struct CatalogLabels {
    title: String,
    search: String,
    group_steps: String,
    step_1: String,
    step_2: String,
    step_3: String,
    step_4: String,
    btn_open_dialog: String,
    seg_preview: String,
    seg_states: String,
    btn_secondary: String,
    btn_primary: String,
    btn_danger: String,
    btn_warning: String,
    btn_loading: String,
    btn_disabled: String,
    section_inputs: String,
    input_host_label: String,
    input_host_placeholder: String,
    input_error_label: String,
    input_error_msg: String,
    input_pass_label: String,
    input_pass_revealed_label: String,
    section_selection: String,
    select_label: String,
    menu_en: String,
    menu_uk: String,
    menu_ru: String,
    menu_disabled: String,
    radio_opt_1: String,
    radio_opt_2: String,
    checkbox_admin: String,
    switch_motion: String,
    progress_stage: String,
    alert_warning: String,
    dialog_title: String,
    dialog_body: String,
    dialog_confirm: String,
}

impl CatalogLabels {
    fn from_messages(m: &Messages) -> Self {
        Self {
            title: m.get("catalog-title"),
            search: m.get("catalog-search"),
            group_steps: m.get("catalog-group-steps"),
            step_1: m.get("catalog-step-1"),
            step_2: m.get("catalog-step-2"),
            step_3: m.get("catalog-step-3"),
            step_4: m.get("catalog-step-4"),
            btn_open_dialog: m.get("catalog-btn-open-dialog"),
            seg_preview: m.get("catalog-seg-preview"),
            seg_states: m.get("catalog-seg-states"),
            btn_secondary: m.get("catalog-btn-secondary"),
            btn_primary: m.get("catalog-btn-primary"),
            btn_danger: m.get("catalog-btn-danger"),
            btn_warning: m.get("catalog-btn-warning"),
            btn_loading: m.get("catalog-btn-loading"),
            btn_disabled: m.get("catalog-btn-disabled"),
            section_inputs: m.get("catalog-section-inputs"),
            input_host_label: m.get("catalog-input-host-label"),
            input_host_placeholder: m.get("catalog-input-host-placeholder"),
            input_error_label: m.get("catalog-input-error-label"),
            input_error_msg: m.get("catalog-input-error-msg"),
            input_pass_label: m.get("catalog-input-pass-label"),
            input_pass_revealed_label: m.get("catalog-input-pass-revealed-label"),
            section_selection: m.get("catalog-section-selection"),
            select_label: m.get("catalog-select-label"),
            menu_en: m.get("catalog-menu-item-en"),
            menu_uk: m.get("catalog-menu-item-uk"),
            menu_ru: m.get("catalog-menu-item-ru"),
            menu_disabled: m.get("catalog-menu-item-disabled"),
            radio_opt_1: m.get("catalog-radio-opt-1"),
            radio_opt_2: m.get("catalog-radio-opt-2"),
            checkbox_admin: m.get("catalog-checkbox-admin"),
            switch_motion: m.get("catalog-switch-motion"),
            progress_stage: m.get("catalog-progress-stage"),
            alert_warning: m.get("catalog-alert-warning"),
            dialog_title: m.get("catalog-dialog-title"),
            dialog_body: m.get("catalog-dialog-body"),
            dialog_confirm: m.get("catalog-dialog-confirm"),
        }
    }
}

struct CatalogApp {
    size: (i32, i32),
    theme: Theme,
    appearance: Appearance,
    locale: String,
    labels: CatalogLabels,
    focus: FocusManager,
    search_input: TextInputState,
    host_input: TextInputState,
    err_input: TextInputState,
    pass_input: TextInputState,
    revealed_input: TextInputState,
    selected_segment: usize,
    selected_radio: usize,
    checkbox_checked: bool,
    hero_switch_checked: bool,
    switch_checked: bool,
    hero_switch_anim: SpringValue,
    hero_switch_lift: SpringValue,
    motion_switch_anim: SpringValue,
    motion_switch_lift: SpringValue,
    checkbox_anim: AnimatedValue,
    radio_anim: [AnimatedValue; 2],
    segmented_anim: SpringValue,
    dialog_anim: SpringValue,
    hero_hover: [AnimatedValue; 4],
    hero_press: [SpringValue; 4],
    open_dialog_hover: AnimatedValue,
    select_hover: AnimatedValue,
    spinner_phase: f32,
    menu: MenuState,
    dialog_open: bool,
    pointer: (i32, i32),
    pressed: bool,
    held_switch: Option<u8>,
    hit_areas: RefCell<HitAreas>,
}

#[derive(Default)]
struct HitAreas {
    close: Option<Rect>,
    theme_badge: Option<Rect>,
    open_dialog: Option<Rect>,
    hero_frame: Option<Rect>,
    hero_pills: [Option<Rect>; 4],
    segmented: Vec<Rect>,
    host_field: Option<Rect>,
    err_field: Option<Rect>,
    pass_field: Option<Rect>,
    pass_reveal: Option<Rect>,
    revealed_field: Option<Rect>,
    revealed_toggle: Option<Rect>,
    select: Option<Rect>,
    menu_rows: Vec<(usize, u32, Rect)>,
    radio_1: Option<Rect>,
    radio_2: Option<Rect>,
    checkbox: Option<Rect>,
    hero_switch: Option<Rect>,
    switch: Option<Rect>,
    dialog_cancel: Option<Rect>,
    dialog_confirm: Option<Rect>,
}

impl CatalogApp {
    fn new(
        size: (i32, i32),
        mode: ThemeMode,
        locale: String,
        dialog_open: bool,
        snapshot_mode: bool,
    ) -> Self {
        let messages = Messages::new(&locale);
        let labels = CatalogLabels::from_messages(&messages);
        let theme = Theme::for_mode(mode);
        let appearance = Appearance {
            mode,
            ..Appearance::default()
        };
        let mut focus = FocusManager::default();
        for id in [
            ID_SEARCH,
            ID_SEGMENTED,
            ID_BTN_PRIMARY,
            ID_INPUT_HOST,
            ID_INPUT_ERR,
            ID_INPUT_PASS,
            ID_INPUT_REVEALED,
            ID_SELECT_LANG,
            ID_RADIO_1,
            ID_RADIO_2,
            ID_CHECKBOX,
            ID_SWITCH_MOTION,
            ID_BTN_DIALOG,
        ] {
            focus.register(id, true);
        }
        focus.focus(ID_INPUT_HOST);

        let mut revealed_input = TextInputState::new("Astra2026!", true);
        revealed_input.revealed = true;

        let mut app = Self {
            size,
            theme,
            appearance,
            locale,
            labels,
            focus,
            search_input: TextInputState::new("", false),
            host_input: TextInputState::new("astraos", false),
            err_input: TextInputState::new("BadUser", false),
            pass_input: TextInputState::new("AstraSecret1", true),
            revealed_input,
            selected_segment: 0,
            selected_radio: 0,
            checkbox_checked: true,
            hero_switch_checked: true,
            switch_checked: false,
            hero_switch_anim: SpringValue::snappy(1.0),
            hero_switch_lift: SpringValue::snappy(0.0),
            motion_switch_anim: SpringValue::snappy(0.0),
            motion_switch_lift: SpringValue::snappy(0.0),
            checkbox_anim: AnimatedValue::new(1.0),
            radio_anim: [AnimatedValue::new(1.0), AnimatedValue::new(0.0)],
            segmented_anim: SpringValue::snappy(0.0),
            dialog_anim: SpringValue::gentle(if dialog_open { 1.0 } else { 0.0 }),
            hero_hover: [AnimatedValue::new(0.0); 4],
            hero_press: [SpringValue::snappy(0.0); 4],
            open_dialog_hover: AnimatedValue::new(0.0),
            select_hover: AnimatedValue::new(0.0),
            spinner_phase: 0.25,
            menu: MenuState::default(),
            dialog_open,
            pointer: (-1, -1),
            pressed: false,
            held_switch: None,
            hit_areas: RefCell::new(HitAreas::default()),
        };

        if snapshot_mode && !dialog_open {
            // Anchor menu directly below the Language Select capsule.
            app.menu
                .open_at_settled(Rect(248, 490, 290, 40), app.language_items());
        }
        if dialog_open {
            app.focus.push_trap(
                vec![(ID_DIALOG_CANCEL, true), (ID_DIALOG_CONFIRM, true)],
                Some(ID_DIALOG_CANCEL),
            );
        }
        app
    }

    fn pointer_opt(&self) -> Option<(i32, i32)> {
        (self.pointer.0 >= 0 && self.pointer.1 >= 0).then_some(self.pointer)
    }

    fn has_active_animations(&self) -> bool {
        if self.appearance.reduced_motion {
            return false;
        }
        self.hero_switch_anim.is_active()
            || self.hero_switch_lift.is_active()
            || self.motion_switch_anim.is_active()
            || self.motion_switch_lift.is_active()
            || self.checkbox_anim.is_active()
            || self.radio_anim[0].is_active()
            || self.radio_anim[1].is_active()
            || self.segmented_anim.is_active()
            || self.dialog_anim.is_active()
            || self.open_dialog_hover.is_active()
            || self.select_hover.is_active()
            || self.hero_hover.iter().any(AnimatedValue::is_active)
            || self.hero_press.iter().any(SpringValue::is_active)
            || self.menu.is_animating()
    }

    fn snap_all_animations(&mut self) {
        self.hero_switch_anim
            .snap(if self.hero_switch_checked { 1.0 } else { 0.0 });
        self.hero_switch_lift.snap(0.0);
        self.motion_switch_anim
            .snap(if self.switch_checked { 1.0 } else { 0.0 });
        self.motion_switch_lift.snap(0.0);
        self.checkbox_anim
            .snap(if self.checkbox_checked { 1.0 } else { 0.0 });
        self.radio_anim[0].snap(if self.selected_radio == 0 { 1.0 } else { 0.0 });
        self.radio_anim[1].snap(if self.selected_radio == 1 { 1.0 } else { 0.0 });
        self.segmented_anim.snap(self.selected_segment as f32);
        self.dialog_anim
            .snap(if self.dialog_open { 1.0 } else { 0.0 });
        for h in &mut self.hero_hover {
            h.snap(h.target());
        }
        for p in &mut self.hero_press {
            p.snap(p.target());
        }
        self.open_dialog_hover.snap(self.open_dialog_hover.target());
        self.select_hover.snap(self.select_hover.target());
        self.menu.tick(0.0, true);
    }

    fn action_for_state(&self) -> Action {
        if self.has_active_animations() {
            Action::Animate
        } else {
            Action::Redraw
        }
    }

    fn language_items(&self) -> Vec<MenuItem> {
        vec![
            MenuItem {
                id: 1,
                label: self.labels.menu_en.clone(),
                shortcut: Some("Alt+1".to_owned()),
                icon: None,
                checked: self.locale == "en",
                disabled: false,
                separator_before: false,
            },
            MenuItem {
                id: 2,
                label: self.labels.menu_uk.clone(),
                shortcut: Some("Alt+2".to_owned()),
                icon: None,
                checked: self.locale == "uk",
                disabled: false,
                separator_before: false,
            },
            MenuItem {
                id: 3,
                label: self.labels.menu_ru.clone(),
                shortcut: Some("Alt+3".to_owned()),
                icon: None,
                checked: self.locale == "ru",
                disabled: false,
                separator_before: false,
            },
            MenuItem {
                id: 4,
                label: self.labels.menu_disabled.clone(),
                shortcut: None,
                icon: None,
                checked: false,
                disabled: true,
                separator_before: true,
            },
        ]
    }

    fn open_language_menu(&mut self, anchor: Rect) {
        self.menu.open_at(anchor, self.language_items());
    }

    fn active_language_label(&self) -> &str {
        match self.locale.as_str() {
            "uk" => &self.labels.menu_uk,
            "ru" => &self.labels.menu_ru,
            _ => &self.labels.menu_en,
        }
    }

    fn render(&self, canvas: &mut Canvas<'_>) -> (A11yTree, HitAreas) {
        let mut a11y = A11yTree::default();
        let mut hits = HitAreas::default();
        let (w, h) = self.size;

        canvas.fill(Rect(0, 0, w, h), self.theme.background);

        // Floating inset sidebar (16 px radius) matching reference — solid theme.background below means blur: 0
        let sidebar_r = Rect(8, 8, 224, h - 16);
        canvas.glass_surface(
            sidebar_r,
            GlassStyle {
                radius: Metrics::RADIUS_SIDEBAR,
                tint: self.theme.sidebar,
                alpha: 245,
                blur: 0,
                elevated: true,
                reduced_transparency: self.appearance.reduced_transparency,
                refraction: false,
                pointer: None,
                shadow: ShadowLevel::Medium,
                sheen_intensity: 0,
            },
            self.theme,
        );
        let sb_inner = sidebar_r.inset(10, 12);
        let (sb_head, sb_rest) = sb_inner.split_top(28, Metrics::SPACE_SM);
        canvas.label(
            Rect(sb_head.0 + 4, sb_head.1, sb_head.2 - 36, sb_head.3),
            "AstraOS",
            Metrics::FONT_TITLE,
            self.theme.text,
        );
        canvas.icon(
            Rect(sb_head.0 + sb_head.2 - 24, sb_head.1 + 4, 20, 20),
            UiIcon::Sidebar,
            self.theme.secondary,
        );

        let (sb_search, sb_rest) = sb_rest.split_top(32, Metrics::SPACE_MD);
        draw_search_field(
            canvas,
            &mut a11y,
            sb_search,
            &self.search_input,
            &SearchFieldSpec {
                id: ID_SEARCH,
                placeholder: &self.labels.search,
                keycap: Some("/"),
                size: ControlSize::Default,
                focused: self.focus.is_focused(ID_SEARCH),
            },
            self.theme,
            self.appearance,
        );

        let (sb_group_lbl, sb_rest) = sb_rest.split_top(20, Metrics::SPACE_XS);
        canvas.label(
            Rect(sb_group_lbl.0 + 8, sb_group_lbl.1, sb_group_lbl.2 - 8, 20),
            &self.labels.group_steps,
            11,
            self.theme.secondary,
        );

        let (steps_r, sb_bottom) = sb_rest.split_bottom(Metrics::CONTROL_LARGE, Metrics::SPACE_MD);
        let steps = [
            StepItem {
                id: WidgetId(1),
                label: &self.labels.step_1,
                state: StepState::Completed,
            },
            StepItem {
                id: WidgetId(2),
                label: &self.labels.step_2,
                state: StepState::Active,
            },
            StepItem {
                id: WidgetId(3),
                label: &self.labels.step_3,
                state: StepState::Upcoming,
            },
            StepItem {
                id: WidgetId(4),
                label: &self.labels.step_4,
                state: StepState::Upcoming,
            },
        ];
        draw_step_sidebar(
            canvas,
            &mut a11y,
            steps_r,
            &steps,
            self.theme,
            self.appearance,
        );

        draw_button(
            canvas,
            &mut a11y,
            sb_bottom,
            &ButtonSpec {
                id: ID_BTN_DIALOG,
                label: &self.labels.btn_open_dialog,
                variant: ButtonVariant::Glass,
                size: ControlSize::Large,
                icon: None,
                state: ControlState {
                    hovered: sb_bottom.contains(self.pointer.0, self.pointer.1),
                    pressed: self.pressed && sb_bottom.contains(self.pointer.0, self.pointer.1),
                    focused: self.focus.is_focused(ID_BTN_DIALOG),
                    hover_t: Some(self.open_dialog_hover.value()),
                    pointer: self.pointer_opt(),
                    ..ControlState::default()
                },
                spinner_tick: 0,
            },
            self.theme,
            self.appearance,
        );
        hits.open_dialog = Some(sb_bottom);

        // Main area right of sidebar
        let main_x = 248;
        let main_w = (w - main_x - 16).max(300);

        // Top header strip: Title + Theme pill + Close icon
        canvas.label(
            Rect(main_x, 14, main_w - 132, 32),
            &self.labels.title,
            20,
            self.theme.text,
        );

        let badge = format!(
            "{} · {}",
            self.locale.to_uppercase(),
            if self.theme.is_dark() {
                "DARK"
            } else {
                "LIGHT"
            }
        );
        let badge_r = Rect(main_x + main_w - 116, 16, 72, 28);
        canvas.glass_surface(
            badge_r,
            GlassStyle {
                radius: 14,
                tint: if self.theme.is_dark() {
                    Color(44, 44, 48)
                } else {
                    Color(255, 255, 255)
                },
                alpha: 200,
                blur: 0,
                elevated: false,
                reduced_transparency: self.appearance.reduced_transparency,
                refraction: true,
                pointer: self.pointer_opt(),
                shadow: ShadowLevel::None,
                sheen_intensity: 95,
            },
            self.theme,
        );
        hits.theme_badge = Some(badge_r);
        canvas.text_centered(
            badge_r,
            &badge,
            astra_ui::Face::Interface,
            11,
            self.theme.secondary,
        );

        let close_r = Rect(w - 48, 14, 32, 32);
        draw_button(
            canvas,
            &mut a11y,
            close_r,
            &ButtonSpec {
                id: ID_BTN_CLOSE,
                label: "",
                variant: ButtonVariant::Glass,
                size: ControlSize::Default,
                icon: Some(UiIcon::Close),
                state: ControlState {
                    hovered: close_r.contains(self.pointer.0, self.pointer.1),
                    pointer: self.pointer_opt(),
                    ..ControlState::default()
                },
                spinner_tick: 0,
            },
            self.theme,
            self.appearance,
        );
        hits.close = Some(close_r);

        // Hero Preview Showcase Card (header bar + sculpted 3D blades)
        let preview_frame = Rect(main_x, 56, main_w, 184);
        canvas.rounded_aa(preview_frame, 16, self.theme.panel, 255);
        canvas.stroke_rounded(preview_frame, 16, 1, self.theme.border);
        hits.hero_frame = Some(preview_frame);

        let seg_r = Rect(preview_frame.0 + 12, preview_frame.1 + 8, 176, 34);
        hits.segmented = draw_segmented_control(
            canvas,
            &mut a11y,
            seg_r,
            &SegmentedSpec {
                id: ID_SEGMENTED,
                labels: &[&self.labels.seg_preview, &self.labels.seg_states],
                selected: self.selected_segment,
                animated_index: Some(self.segmented_anim.value()),
                focused: self.focus.is_focused(ID_SEGMENTED),
                pointer: self.pointer_opt(),
            },
            self.theme,
            self.appearance,
        );

        let hero_r = Rect(
            preview_frame.0 + 8,
            preview_frame.1 + 50,
            preview_frame.2 - 16,
            126,
        );
        canvas.showcase_wallpaper(hero_r, 12);
        canvas.specular_rim(hero_r, 12, self.theme, false);

        let hero_row1_y = hero_r.1 + 18;
        let pill_w = 138;
        let pill_gap = 12;
        let row1_total = 4 * pill_w + 3 * pill_gap;
        let row1_x = hero_r.0 + (hero_r.2 - row1_total) / 2;

        let hero_pills = [
            (
                WidgetId(101),
                self.labels.btn_secondary.as_str(),
                ButtonVariant::GlassOnDark,
                None,
            ),
            (
                ID_BTN_PRIMARY,
                self.labels.btn_primary.as_str(),
                ButtonVariant::Primary,
                None,
            ),
            (
                WidgetId(102),
                self.labels.btn_danger.as_str(),
                ButtonVariant::Danger,
                None,
            ),
            (
                WidgetId(103),
                self.labels.btn_warning.as_str(),
                ButtonVariant::Warning,
                None,
            ),
        ];
        for (idx, (id, lbl, var, icon)) in hero_pills.into_iter().enumerate() {
            let r = Rect(
                row1_x + idx as i32 * (pill_w + pill_gap),
                hero_row1_y,
                pill_w,
                40,
            );
            hits.hero_pills[idx] = Some(r);
            draw_button(
                canvas,
                &mut a11y,
                r,
                &ButtonSpec {
                    id,
                    label: lbl,
                    variant: var,
                    size: ControlSize::Large,
                    icon,
                    state: ControlState {
                        hovered: r.contains(self.pointer.0, self.pointer.1),
                        pressed: self.pressed && r.contains(self.pointer.0, self.pointer.1),
                        hover_t: Some(self.hero_hover[idx].value()),
                        press_t: Some(self.hero_press[idx].value()),
                        pointer: self.pointer_opt(),
                        ..ControlState::default()
                    },
                    spinner_tick: 0,
                },
                self.theme,
                self.appearance,
            );
        }

        // Hero Row 2: Live Switch (with lift lens), Loading Pill, Focused Pill, Disabled Pill
        let hero_row2_y = hero_row1_y + 54;
        let sw_hero_r = Rect(row1_x, hero_row2_y + 3, 62, 26);
        draw_switch(
            canvas,
            &mut a11y,
            sw_hero_r,
            &ToggleSpec {
                id: ID_SWITCH_HERO,
                label: "",
                checked: self.hero_switch_checked,
                indeterminate: false,
                progress: Some(self.hero_switch_anim.value()),
                lift: Some(self.hero_switch_lift.value()),
                state: ControlState {
                    hovered: sw_hero_r.contains(self.pointer.0, self.pointer.1),
                    pressed: self.held_switch == Some(1)
                        || (self.pressed && sw_hero_r.contains(self.pointer.0, self.pointer.1)),
                    pointer: self.pointer_opt(),
                    ..ControlState::default()
                },
            },
            self.theme,
        );
        hits.hero_switch = Some(sw_hero_r);

        let load_r = Rect(row1_x + 82, hero_row2_y, 146, 32);
        let spinner_tick = ((self.spinner_phase * 8.0) as u8) % 8;
        draw_button(
            canvas,
            &mut a11y,
            load_r,
            &ButtonSpec {
                id: WidgetId(104),
                label: &self.labels.btn_loading,
                variant: ButtonVariant::Primary,
                size: ControlSize::Default,
                icon: Some(UiIcon::ChevronRight),
                state: ControlState {
                    loading: true,
                    ..ControlState::default()
                },
                spinner_tick,
            },
            self.theme,
            self.appearance,
        );

        let foc_r = Rect(row1_x + 240, hero_row2_y, 146, 32);
        draw_button(
            canvas,
            &mut a11y,
            foc_r,
            &ButtonSpec {
                id: WidgetId(105),
                label: &self.labels.btn_primary,
                variant: ButtonVariant::GlassOnDark,
                size: ControlSize::Default,
                icon: None,
                state: ControlState {
                    focused: true,
                    ..ControlState::default()
                },
                spinner_tick: 0,
            },
            self.theme,
            self.appearance,
        );

        let dis_r = Rect(row1_x + 398, hero_row2_y, 146, 32);
        draw_button(
            canvas,
            &mut a11y,
            dis_r,
            &ButtonSpec {
                id: WidgetId(106),
                label: &self.labels.btn_disabled,
                variant: ButtonVariant::GlassOnDark,
                size: ControlSize::Default,
                icon: None,
                state: ControlState {
                    disabled: true,
                    ..ControlState::default()
                },
                spinner_tick: 0,
            },
            self.theme,
            self.appearance,
        );

        // Section 2: Pill Inputs & Password (2x2 grid)
        let sec2_y = 250;
        canvas.label(
            Rect(main_x, sec2_y, main_w, 20),
            &self.labels.section_inputs,
            Metrics::FONT_BODY,
            self.theme.text,
        );
        let col2_w = (main_w - 16) / 2;
        let f1_left = Rect(main_x, sec2_y + 24, col2_w, 78);
        let f1_right = Rect(main_x + col2_w + 16, sec2_y + 24, col2_w, 78);
        let f2_left = Rect(main_x, sec2_y + 108, col2_w, 70);
        let f2_right = Rect(main_x + col2_w + 16, sec2_y + 108, col2_w, 70);

        draw_text_field(
            canvas,
            &mut a11y,
            f1_left,
            &self.host_input,
            &TextFieldSpec {
                id: ID_INPUT_HOST,
                label: &self.labels.input_host_label,
                placeholder: &self.labels.input_host_placeholder,
                error: None,
                size: ControlSize::Large,
                focused: self.focus.is_focused(ID_INPUT_HOST),
                disabled: false,
                reveal_hovered: false,
            },
            self.theme,
            self.appearance,
        );
        hits.host_field = Some(f1_left);

        draw_text_field(
            canvas,
            &mut a11y,
            f1_right,
            &self.err_input,
            &TextFieldSpec {
                id: ID_INPUT_ERR,
                label: &self.labels.input_error_label,
                placeholder: "",
                error: Some(&self.labels.input_error_msg),
                size: ControlSize::Large,
                focused: self.focus.is_focused(ID_INPUT_ERR),
                disabled: false,
                reveal_hovered: false,
            },
            self.theme,
            self.appearance,
        );
        hits.err_field = Some(f1_right);

        hits.pass_reveal = draw_text_field(
            canvas,
            &mut a11y,
            f2_left,
            &self.pass_input,
            &TextFieldSpec {
                id: ID_INPUT_PASS,
                label: &self.labels.input_pass_label,
                placeholder: "",
                error: None,
                size: ControlSize::Large,
                focused: self.focus.is_focused(ID_INPUT_PASS),
                disabled: false,
                reveal_hovered: false,
            },
            self.theme,
            self.appearance,
        );
        hits.pass_field = Some(f2_left);

        hits.revealed_toggle = draw_text_field(
            canvas,
            &mut a11y,
            f2_right,
            &self.revealed_input,
            &TextFieldSpec {
                id: ID_INPUT_REVEALED,
                label: &self.labels.input_pass_revealed_label,
                placeholder: "",
                error: None,
                size: ControlSize::Large,
                focused: self.focus.is_focused(ID_INPUT_REVEALED),
                disabled: false,
                reveal_hovered: true,
            },
            self.theme,
            self.appearance,
        );
        hits.revealed_field = Some(f2_right);

        // Section 3: Select + Menu (left) and Radio/Checkbox/Switch/Progress (right)
        let sec3_y = 442;
        canvas.label(
            Rect(main_x, sec3_y, main_w, 20),
            &self.labels.section_selection,
            Metrics::FONT_BODY,
            self.theme.text,
        );

        let sel_r = Rect(main_x, sec3_y + 24, 290, 66);
        let select_box = draw_select(
            canvas,
            &mut a11y,
            sel_r,
            &SelectSpec {
                id: ID_SELECT_LANG,
                label: &self.labels.select_label,
                value: self.active_language_label(),
                size: ControlSize::Large,
                state: ControlState {
                    hovered: sel_r.contains(self.pointer.0, self.pointer.1),
                    focused: self.focus.is_focused(ID_SELECT_LANG),
                    hover_t: Some(self.select_hover.value()),
                    pointer: self.pointer_opt(),
                    ..ControlState::default()
                },
                open: self.menu.open,
            },
            self.theme,
            self.appearance,
        );
        hits.select = Some(select_box);

        let right_x = main_x + 318;
        let right_w = (main_w - 318).max(200);
        let r1 = Rect(right_x, sec3_y + 24, right_w, 28);
        let r2 = Rect(right_x, sec3_y + 54, right_w, 28);
        let cb = Rect(right_x, sec3_y + 86, right_w, 28);
        let sw = Rect(right_x, sec3_y + 118, right_w, 30);
        let prog_r = Rect(right_x, sec3_y + 158, right_w, 42);

        draw_radio(
            canvas,
            &mut a11y,
            r1,
            &ToggleSpec {
                id: ID_RADIO_1,
                label: &self.labels.radio_opt_1,
                checked: self.selected_radio == 0,
                indeterminate: false,
                progress: Some(self.radio_anim[0].value()),
                lift: None,
                state: ControlState {
                    pressed: self.pressed && r1.contains(self.pointer.0, self.pointer.1),
                    focused: self.focus.is_focused(ID_RADIO_1),
                    ..ControlState::default()
                },
            },
            self.theme,
        );
        draw_radio(
            canvas,
            &mut a11y,
            r2,
            &ToggleSpec {
                id: ID_RADIO_2,
                label: &self.labels.radio_opt_2,
                checked: self.selected_radio == 1,
                indeterminate: false,
                progress: Some(self.radio_anim[1].value()),
                lift: None,
                state: ControlState {
                    pressed: self.pressed && r2.contains(self.pointer.0, self.pointer.1),
                    focused: self.focus.is_focused(ID_RADIO_2),
                    ..ControlState::default()
                },
            },
            self.theme,
        );
        draw_checkbox(
            canvas,
            &mut a11y,
            cb,
            &ToggleSpec {
                id: ID_CHECKBOX,
                label: &self.labels.checkbox_admin,
                checked: self.checkbox_checked,
                indeterminate: false,
                progress: Some(self.checkbox_anim.value()),
                lift: None,
                state: ControlState {
                    pressed: self.pressed && cb.contains(self.pointer.0, self.pointer.1),
                    focused: self.focus.is_focused(ID_CHECKBOX),
                    ..ControlState::default()
                },
            },
            self.theme,
        );
        draw_switch(
            canvas,
            &mut a11y,
            sw,
            &ToggleSpec {
                id: ID_SWITCH_MOTION,
                label: &self.labels.switch_motion,
                checked: self.switch_checked,
                indeterminate: false,
                progress: Some(self.motion_switch_anim.value()),
                lift: Some(self.motion_switch_lift.value()),
                state: ControlState {
                    hovered: sw.contains(self.pointer.0, self.pointer.1),
                    pressed: self.held_switch == Some(2)
                        || (self.pressed && sw.contains(self.pointer.0, self.pointer.1)),
                    focused: self.focus.is_focused(ID_SWITCH_MOTION),
                    pointer: self.pointer_opt(),
                    ..ControlState::default()
                },
            },
            self.theme,
        );
        draw_progress(
            canvas,
            &mut a11y,
            prog_r,
            &ProgressSpec {
                id: ID_PROGRESS,
                label: &self.labels.progress_stage,
                percent: 65,
                indeterminate_tick: None,
            },
            self.theme,
        );
        hits.radio_1 = Some(r1);
        hits.radio_2 = Some(r2);
        hits.checkbox = Some(cb);
        hits.switch = Some(sw);

        // Bottom Alert banner completely below Menu & Progress
        let alert_r = Rect(main_x, 694, main_w, 60);
        draw_alert(
            canvas,
            &mut a11y,
            alert_r,
            ID_ALERT,
            AlertKind::Warning,
            &self.labels.alert_warning,
            self.theme,
        );

        // Open frosted glass Menu overlay
        if self.menu.is_visible()
            && let Some((_bounds, rows)) = draw_menu(
                canvas,
                &mut a11y,
                ID_MENU_LANG,
                &self.menu,
                self.theme,
                self.appearance,
            )
        {
            hits.menu_rows = self
                .menu
                .items
                .iter()
                .enumerate()
                .zip(rows)
                .filter(|((_, item), _)| !item.disabled)
                .map(|((idx, item), rect)| (idx, item.id, rect))
                .collect();
        }

        // Frosted modal Dialog overlay
        if self.dialog_open || self.dialog_anim.value() > 0.02 {
            let layout = draw_dialog(
                canvas,
                &mut a11y,
                &DialogSpec {
                    id: ID_DIALOG,
                    cancel_id: ID_DIALOG_CANCEL,
                    confirm_id: ID_DIALOG_CONFIRM,
                    title: &self.labels.dialog_title,
                    body: &self.labels.dialog_body,
                    cancel_label: &self.labels.btn_secondary,
                    confirm_label: &self.labels.dialog_confirm,
                    dangerous: true,
                    open_progress: self.dialog_anim.value(),
                    pointer: self.pointer_opt(),
                    cancel_state: ControlState {
                        hovered: self
                            .hit_areas
                            .borrow()
                            .dialog_cancel
                            .is_some_and(|r| r.contains(self.pointer.0, self.pointer.1)),
                        focused: self.focus.is_focused(ID_DIALOG_CANCEL),
                        pointer: self.pointer_opt(),
                        ..ControlState::default()
                    },
                    confirm_state: ControlState {
                        hovered: self
                            .hit_areas
                            .borrow()
                            .dialog_confirm
                            .is_some_and(|r| r.contains(self.pointer.0, self.pointer.1)),
                        focused: self.focus.is_focused(ID_DIALOG_CONFIRM),
                        pointer: self.pointer_opt(),
                        ..ControlState::default()
                    },
                },
                self.theme,
                self.appearance,
            );
            hits.dialog_cancel = Some(layout.cancel_rect);
            hits.dialog_confirm = Some(layout.confirm_rect);
        }

        (a11y, hits)
    }

    fn apply_locale(&mut self, locale: &str) {
        self.locale = locale.to_owned();
        let messages = Messages::new(locale);
        self.labels = CatalogLabels::from_messages(&messages);
    }

    fn toggle_theme(&mut self) {
        let next = if self.theme.is_dark() {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        };
        self.appearance.mode = next;
        self.theme = Theme::for_mode(next);
    }

    fn set_reduced_motion(&mut self, enabled: bool) {
        self.switch_checked = enabled;
        self.appearance.reduced_transparency = enabled;
        self.appearance.reduced_motion = enabled;
        self.motion_switch_anim
            .set_target(if enabled { 1.0 } else { 0.0 }, enabled);
        if enabled {
            self.snap_all_animations();
        }
    }

    fn toggle_dialog(&mut self, open: bool) {
        self.dialog_open = open;
        self.dialog_anim
            .set_target(if open { 1.0 } else { 0.0 }, self.appearance.reduced_motion);
        if open {
            self.focus.push_trap(
                vec![(ID_DIALOG_CANCEL, true), (ID_DIALOG_CONFIRM, true)],
                Some(ID_DIALOG_CANCEL),
            );
        } else {
            self.focus.pop_trap();
        }
    }

    fn update_hover_targets(&mut self) -> bool {
        let (x, y) = self.pointer;
        let reduced = self.appearance.reduced_motion;
        let hits = self.hit_areas.borrow();
        let hero_rects = hits.hero_pills;
        let hero_frame = hits.hero_frame;
        let open_dlg_rect = hits.open_dialog;
        let select_rect = hits.select;
        let theme_badge = hits.theme_badge;
        let close_rect = hits.close;
        let menu_hover_idx = if self.menu.open {
            hits.menu_rows
                .iter()
                .find(|(_, _, r)| r.contains(x, y))
                .map(|(idx, _, _)| *idx)
        } else {
            None
        };
        drop(hits);

        let mut changed = false;
        for (idx, rect) in hero_rects.into_iter().enumerate() {
            let target = if rect.is_some_and(|r| r.contains(x, y)) {
                1.0
            } else {
                0.0
            };
            if (self.hero_hover[idx].target() - target).abs() > 1e-4 {
                changed = true;
            }
            self.hero_hover[idx].set_target(target, 90.0, reduced);
        }
        let open_target = if open_dlg_rect.is_some_and(|r| r.contains(x, y)) {
            1.0
        } else {
            0.0
        };
        if (self.open_dialog_hover.target() - open_target).abs() > 1e-4 {
            changed = true;
        }
        self.open_dialog_hover
            .set_target(open_target, 90.0, reduced);

        let select_target = if select_rect.is_some_and(|r| r.contains(x, y)) {
            1.0
        } else {
            0.0
        };
        if (self.select_hover.target() - select_target).abs() > 1e-4 {
            changed = true;
        }
        self.select_hover.set_target(select_target, 90.0, reduced);

        if let Some(idx) = menu_hover_idx
            && self.menu.highlighted != Some(idx)
        {
            self.menu.set_highlighted(Some(idx), reduced);
            changed = true;
        }

        let in_interactive_glass = self.menu.open
            || self.dialog_open
            || hero_frame.is_some_and(|r| r.contains(x, y))
            || open_dlg_rect.is_some_and(|r| r.contains(x, y))
            || select_rect.is_some_and(|r| r.contains(x, y))
            || theme_badge.is_some_and(|r| r.contains(x, y))
            || close_rect.is_some_and(|r| r.contains(x, y));

        changed || in_interactive_glass
    }
}

impl App for CatalogApp {
    type Message = ();

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(w, h) => {
                self.size = (w, h);
                self.action_for_state()
            }
            Event::Focus(false) => {
                self.pass_input.on_blur();
                self.revealed_input.on_blur();
                self.action_for_state()
            }
            Event::Focus(true) => self.action_for_state(),
            Event::Paste(text) => {
                if self.focus.is_focused(ID_INPUT_HOST) {
                    self.host_input.paste(&text);
                } else if self.focus.is_focused(ID_INPUT_ERR) {
                    self.err_input.paste(&text);
                } else if self.focus.is_focused(ID_INPUT_PASS) {
                    self.pass_input.paste(&text);
                }
                self.action_for_state()
            }
            Event::Pointer(Pointer::Move, x, y) => {
                self.pointer = (x, y);
                self.menu.pointer = Some((x, y));
                let needs_redraw = self.update_hover_targets();
                if self.has_active_animations() {
                    Action::Animate
                } else if needs_redraw {
                    Action::Redraw
                } else {
                    Action::Ignore
                }
            }
            Event::Pointer(Pointer::Leave, _, _) => {
                self.pointer = (-1, -1);
                self.menu.pointer = None;
                self.update_hover_targets();
                self.action_for_state()
            }
            Event::Pointer(Pointer::Press, x, y) => {
                self.pointer = (x, y);
                self.pressed = true;
                self.menu.pointer = Some((x, y));
                let reduced = self.appearance.reduced_motion;
                let hits = self.hit_areas.borrow();
                if hits.close.is_some_and(|r| r.contains(x, y)) {
                    return Action::Close;
                }
                for (idx, rect) in hits.hero_pills.into_iter().enumerate() {
                    let over = rect.is_some_and(|r| r.contains(x, y));
                    self.hero_press[idx].set_target(if over { 1.0 } else { 0.0 }, reduced);
                }
                if self.dialog_open {
                    let close_dialog = hits.dialog_cancel.is_some_and(|r| r.contains(x, y))
                        || hits.dialog_confirm.is_some_and(|r| r.contains(x, y));
                    drop(hits);
                    if close_dialog {
                        self.toggle_dialog(false);
                    }
                    return self.action_for_state();
                }
                if self.menu.open {
                    let mut picked = None;
                    for (_, id, row) in &hits.menu_rows {
                        if row.contains(x, y) {
                            picked = Some(*id);
                            break;
                        }
                    }
                    drop(hits);
                    if let Some(id) = picked {
                        match id {
                            1 => self.apply_locale("en"),
                            2 => self.apply_locale("uk"),
                            3 => self.apply_locale("ru"),
                            _ => {}
                        }
                    }
                    self.menu.close_with_motion(reduced);
                    return self.action_for_state();
                }
                let theme_hit = hits.theme_badge.is_some_and(|r| r.contains(x, y));
                let open_dialog = hits.open_dialog.is_some_and(|r| r.contains(x, y));
                let seg_pick = hits.segmented.iter().position(|r| r.contains(x, y));
                let select_anchor = hits.select.filter(|r| r.contains(x, y));
                let pass_rev = hits.pass_reveal.is_some_and(|r| r.contains(x, y));
                let rev_toggle = hits.revealed_toggle.is_some_and(|r| r.contains(x, y));
                let host_hit = hits.host_field.is_some_and(|r| r.contains(x, y));
                let err_hit = hits.err_field.is_some_and(|r| r.contains(x, y));
                let pass_hit = hits.pass_field.is_some_and(|r| r.contains(x, y));
                let rev_hit = hits.revealed_field.is_some_and(|r| r.contains(x, y));
                let r1_hit = hits.radio_1.is_some_and(|r| r.contains(x, y));
                let r2_hit = hits.radio_2.is_some_and(|r| r.contains(x, y));
                let cb_hit = hits.checkbox.is_some_and(|r| r.contains(x, y));
                let hero_sw_hit = hits.hero_switch.is_some_and(|r| r.contains(x, y));
                let sw_hit = hits.switch.is_some_and(|r| r.contains(x, y));
                drop(hits);

                if theme_hit {
                    self.toggle_theme();
                } else if open_dialog {
                    self.toggle_dialog(true);
                } else if let Some(idx) = seg_pick {
                    self.selected_segment = idx;
                    self.segmented_anim.set_target(idx as f32, reduced);
                } else if let Some(anchor) = select_anchor {
                    self.focus.focus(ID_SELECT_LANG);
                    self.open_language_menu(anchor);
                    if reduced {
                        self.menu.tick(0.0, true);
                    }
                } else if pass_rev {
                    self.pass_input.toggle_reveal();
                } else if rev_toggle {
                    self.revealed_input.toggle_reveal();
                } else if host_hit {
                    self.focus.focus(ID_INPUT_HOST);
                } else if err_hit {
                    self.focus.focus(ID_INPUT_ERR);
                } else if pass_hit {
                    self.focus.focus(ID_INPUT_PASS);
                } else if rev_hit {
                    self.focus.focus(ID_INPUT_REVEALED);
                } else if r1_hit {
                    self.selected_radio = 0;
                    self.radio_anim[0].set_target(1.0, 90.0, reduced);
                    self.radio_anim[1].set_target(0.0, 90.0, reduced);
                    self.focus.focus(ID_RADIO_1);
                } else if r2_hit {
                    self.selected_radio = 1;
                    self.radio_anim[0].set_target(0.0, 90.0, reduced);
                    self.radio_anim[1].set_target(1.0, 90.0, reduced);
                    self.focus.focus(ID_RADIO_2);
                } else if cb_hit {
                    self.checkbox_checked = !self.checkbox_checked;
                    self.checkbox_anim.set_target(
                        if self.checkbox_checked { 1.0 } else { 0.0 },
                        90.0,
                        reduced,
                    );
                    self.focus.focus(ID_CHECKBOX);
                } else if hero_sw_hit {
                    self.held_switch = Some(1);
                    self.hero_switch_lift.set_target(1.0, reduced);
                } else if sw_hit {
                    self.held_switch = Some(2);
                    self.motion_switch_lift.set_target(1.0, reduced);
                    self.focus.focus(ID_SWITCH_MOTION);
                } else if y < 56 {
                    return Action::Move;
                }
                self.action_for_state()
            }
            Event::Pointer(Pointer::Release, _, _) => {
                self.pressed = false;
                let reduced = self.appearance.reduced_motion;
                for press in &mut self.hero_press {
                    press.set_target(0.0, reduced);
                }
                match self.held_switch.take() {
                    Some(1) => {
                        self.hero_switch_checked = !self.hero_switch_checked;
                        self.hero_switch_anim
                            .set_target(if self.hero_switch_checked { 1.0 } else { 0.0 }, reduced);
                        self.hero_switch_lift.set_target(0.0, reduced);
                    }
                    Some(2) => {
                        let next = !self.switch_checked;
                        self.set_reduced_motion(next);
                        self.motion_switch_lift
                            .set_target(0.0, self.appearance.reduced_motion);
                    }
                    _ => {}
                }
                self.action_for_state()
            }
            Event::Pointer(Pointer::Scroll(_), _, _) => Action::Ignore,
            Event::Key(key, mods) => {
                if key.keysym == Keysym::Escape {
                    if self.dialog_open {
                        self.toggle_dialog(false);
                        return self.action_for_state();
                    }
                    if self.menu.open {
                        self.menu.close_with_motion(self.appearance.reduced_motion);
                        return self.action_for_state();
                    }
                    return Action::Close;
                }
                if key.keysym == Keysym::Tab {
                    if mods.shift {
                        self.focus.tab_prev();
                    } else {
                        self.focus.tab_next();
                    }
                    return self.action_for_state();
                }
                if self.menu.open {
                    match key.keysym {
                        Keysym::Down => {
                            self.menu.move_down();
                            if self.appearance.reduced_motion {
                                self.menu.tick(0.0, true);
                            }
                        }
                        Keysym::Up => {
                            self.menu.move_up();
                            if self.appearance.reduced_motion {
                                self.menu.tick(0.0, true);
                            }
                        }
                        Keysym::Return => {
                            if let Some(id) = self.menu.selected_item().map(|i| i.id) {
                                match id {
                                    1 => self.apply_locale("en"),
                                    2 => self.apply_locale("uk"),
                                    3 => self.apply_locale("ru"),
                                    _ => {}
                                }
                            }
                            self.menu.close_with_motion(self.appearance.reduced_motion);
                        }
                        _ => {}
                    }
                    return self.action_for_state();
                }

                let focused = self.focus.current();
                let res = if focused == Some(ID_INPUT_HOST) {
                    self.host_input.handle_key(&key, mods)
                } else if focused == Some(ID_INPUT_ERR) {
                    self.err_input.handle_key(&key, mods)
                } else if focused == Some(ID_INPUT_PASS) {
                    self.pass_input.handle_key(&key, mods)
                } else if focused == Some(ID_INPUT_REVEALED) {
                    self.revealed_input.handle_key(&key, mods)
                } else {
                    TextKeyResult::Ignored
                };
                match res {
                    TextKeyResult::Changed | TextKeyResult::CursorMoved => {
                        return self.action_for_state();
                    }
                    TextKeyResult::Copy(Some(text)) => return Action::Copy(text),
                    TextKeyResult::Copy(None) => return Action::Ignore,
                    TextKeyResult::RequestPaste => return Action::Paste,
                    TextKeyResult::Ignored => {}
                }

                if key.keysym == Keysym::Return || key.keysym == Keysym::space {
                    let reduced = self.appearance.reduced_motion;
                    if self.dialog_open {
                        self.toggle_dialog(false);
                    } else if focused == Some(ID_BTN_DIALOG) {
                        self.toggle_dialog(true);
                    } else if focused == Some(ID_CHECKBOX) {
                        self.checkbox_checked = !self.checkbox_checked;
                        self.checkbox_anim.set_target(
                            if self.checkbox_checked { 1.0 } else { 0.0 },
                            90.0,
                            reduced,
                        );
                    } else if focused == Some(ID_SWITCH_MOTION) {
                        let next = !self.switch_checked;
                        self.set_reduced_motion(next);
                    } else if focused == Some(ID_SELECT_LANG) {
                        let anchor = self.hit_areas.borrow().select;
                        if let Some(anchor) = anchor {
                            self.open_language_menu(anchor);
                            if reduced {
                                self.menu.tick(0.0, true);
                            }
                        }
                    } else if focused == Some(ID_SEGMENTED) {
                        self.selected_segment = (self.selected_segment + 1) % 2;
                        self.segmented_anim
                            .set_target(self.selected_segment as f32, reduced);
                    }
                    return self.action_for_state();
                }
                Action::Ignore
            }
            Event::Tick(dt) => {
                let reduced = self.appearance.reduced_motion;
                if reduced {
                    self.snap_all_animations();
                    return Action::Redraw;
                }
                self.hero_switch_anim.advance(dt);
                self.hero_switch_lift.advance(dt);
                self.motion_switch_anim.advance(dt);
                self.motion_switch_lift.advance(dt);
                self.checkbox_anim.advance(dt);
                self.radio_anim[0].advance(dt);
                self.radio_anim[1].advance(dt);
                self.segmented_anim.advance(dt);
                self.dialog_anim.advance(dt);
                self.open_dialog_hover.advance(dt);
                self.select_hover.advance(dt);
                for h in &mut self.hero_hover {
                    h.advance(dt);
                }
                for p in &mut self.hero_press {
                    p.advance(dt);
                }
                self.menu.tick(dt, false);
                self.spinner_phase = (self.spinner_phase + dt) % 10.0;
                self.action_for_state()
            }
            Event::AppearanceChanged(appearance) => {
                self.appearance = appearance;
                self.theme = Theme::for_mode(appearance.mode);
                Action::Redraw
            }
            Event::Pointer(Pointer::SecondaryPress | Pointer::SecondaryRelease, _, _) => {
                Action::Ignore
            }
            Event::Message(()) => Action::Ignore,
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let (_a11y, hits) = self.render(canvas);
        *self.hit_areas.borrow_mut() = hits;
    }
}

fn parse_size(spec: &str) -> Result<(i32, i32), String> {
    let (w, h) = spec
        .split_once('x')
        .ok_or_else(|| format!("expected WxH size, got {spec}"))?;
    let width: i32 = w.parse().map_err(|_| format!("invalid width: {w}"))?;
    let height: i32 = h.parse().map_err(|_| format!("invalid height: {h}"))?;
    if width < 400 || height < 320 {
        return Err("minimum catalog size is 400x320".to_owned());
    }
    Ok((width, height))
}

fn parse_point(spec: &str) -> Result<(i32, i32), String> {
    let (x, y) = spec
        .split_once(',')
        .ok_or_else(|| format!("expected X,Y pointer coords, got {spec}"))?;
    let px: i32 = x.parse().map_err(|_| format!("invalid pointer x: {x}"))?;
    let py: i32 = y.parse().map_err(|_| format!("invalid pointer y: {y}"))?;
    Ok((px, py))
}

fn main() -> ExitCode {
    let mut mode = Appearance::current().mode;
    let mut locale = String::from("en");
    let mut scale = 1i32;
    let mut size = (1024, 768);
    let mut dialog_open = false;
    let mut mid_anim = false;
    let mut press_hero = false;
    let mut bench = false;
    let mut playground = false;
    let mut entry = None;
    let mut gallery_snapshot = None;
    let mut pointer: Option<(i32, i32)> = None;
    let mut snapshot: Option<PathBuf> = None;
    let mut password_snapshot = None;
    let mut session_screen_snapshot = None;
    let mut centers_snapshot: Option<PathBuf> = None;
    let mut stage4_snapshot: Option<PathBuf> = None;
    let mut panel_snapshot: Option<PathBuf> = None;
    let mut status_icons_snapshot: Option<PathBuf> = None;
    let mut dock_snapshot: Option<PathBuf> = None;
    let mut launcher_snapshot: Option<PathBuf> = None;

    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--theme" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing --theme value");
                    return ExitCode::FAILURE;
                };
                mode = match val.as_str() {
                    "light" => ThemeMode::Light,
                    "dark" => ThemeMode::Dark,
                    other => {
                        eprintln!("unsupported theme: {other}");
                        return ExitCode::FAILURE;
                    }
                };
                i += 2;
            }
            "--locale" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing --locale value");
                    return ExitCode::FAILURE;
                };
                locale = val.clone();
                i += 2;
            }
            "--scale" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing --scale value");
                    return ExitCode::FAILURE;
                };
                scale = match val.parse::<i32>() {
                    Ok(s) if (1..=4).contains(&s) => s,
                    _ => {
                        eprintln!("invalid --scale: {val}");
                        return ExitCode::FAILURE;
                    }
                };
                i += 2;
            }
            "--size" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing --size value");
                    return ExitCode::FAILURE;
                };
                match parse_size(val) {
                    Ok(parsed) => size = parsed,
                    Err(err) => {
                        eprintln!("{err}");
                        return ExitCode::FAILURE;
                    }
                }
                i += 2;
            }
            "--entry" => {
                let Some(id) = args.get(i + 1) else {
                    eprintln!("missing --entry ID");
                    return ExitCode::FAILURE;
                };
                entry = Some(id.as_str());
                i += 2;
            }
            "--gallery-snapshot" => {
                let Some(path) = args.get(i + 1) else {
                    eprintln!("missing --gallery-snapshot path");
                    return ExitCode::FAILURE;
                };
                gallery_snapshot = Some(PathBuf::from(path));
                i += 2;
            }
            "--list" => {
                catalog::list();
                return ExitCode::SUCCESS;
            }
            "--playground" => {
                playground = true;
                i += 1;
            }
            "--dialog" => {
                dialog_open = true;
                i += 1;
            }
            "--mid-anim" => {
                mid_anim = true;
                i += 1;
            }
            "--press-hero" => {
                press_hero = true;
                i += 1;
            }
            "--bench" => {
                bench = true;
                i += 1;
            }
            "--pointer" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing --pointer X,Y value");
                    return ExitCode::FAILURE;
                };
                match parse_point(val) {
                    Ok(pt) => pointer = Some(pt),
                    Err(err) => {
                        eprintln!("{err}");
                        return ExitCode::FAILURE;
                    }
                }
                i += 2;
            }
            "--snapshot" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing --snapshot path");
                    return ExitCode::FAILURE;
                };
                snapshot = Some(PathBuf::from(val));
                i += 2;
            }
            "--password-snapshot" => {
                let (Some(state), Some(path)) = (args.get(i + 1), args.get(i + 2)) else {
                    eprintln!("expected --password-snapshot empty|filled|revealed|error|busy PATH");
                    return ExitCode::FAILURE;
                };
                if !matches!(
                    state.as_str(),
                    "empty" | "filled" | "revealed" | "error" | "busy"
                ) {
                    eprintln!("unknown password dialog state: {state}");
                    return ExitCode::FAILURE;
                }
                password_snapshot = Some((state.as_str(), PathBuf::from(path)));
                i += 3;
            }
            "--centers-snapshot" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing --centers-snapshot path");
                    return ExitCode::FAILURE;
                };
                centers_snapshot = Some(PathBuf::from(val));
                i += 2;
            }
            "--session-screen-snapshot" => {
                let (Some(kind), Some(state), Some(path)) =
                    (args.get(i + 1), args.get(i + 2), args.get(i + 3))
                else {
                    eprintln!(
                        "expected --session-screen-snapshot sign-in|locked ready|revealed|error|busy PATH"
                    );
                    return ExitCode::FAILURE;
                };
                if !matches!(kind.as_str(), "sign-in" | "locked")
                    || !matches!(state.as_str(), "ready" | "revealed" | "error" | "busy")
                {
                    eprintln!("unknown session screen preview: {kind} {state}");
                    return ExitCode::FAILURE;
                }
                session_screen_snapshot =
                    Some((kind == "locked", state.as_str(), PathBuf::from(path)));
                i += 4;
            }
            "--stage4-snapshot" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing --stage4-snapshot path");
                    return ExitCode::FAILURE;
                };
                stage4_snapshot = Some(PathBuf::from(val));
                i += 2;
            }
            "--panel-snapshot" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing --panel-snapshot path");
                    return ExitCode::FAILURE;
                };
                panel_snapshot = Some(PathBuf::from(val));
                i += 2;
            }
            "--status-icons-snapshot" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing --status-icons-snapshot path");
                    return ExitCode::FAILURE;
                };
                status_icons_snapshot = Some(PathBuf::from(val));
                i += 2;
            }
            "--dock-snapshot" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing --dock-snapshot path");
                    return ExitCode::FAILURE;
                };
                dock_snapshot = Some(PathBuf::from(val));
                i += 2;
            }
            "--launcher-snapshot" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing --launcher-snapshot path");
                    return ExitCode::FAILURE;
                };
                launcher_snapshot = Some(PathBuf::from(val));
                i += 2;
            }
            "-h" | "--help" => {
                println!(
                    "astra-ui-catalog [--entry ID] [--gallery-snapshot PATH.png] [--list] [--playground]"
                );
                println!(
                    "astra-ui-catalog [--theme light|dark] [--locale en|uk|ru] [--scale 1|2|3|4] [--size WxH] [--dialog] [--mid-anim] [--press-hero] [--bench] [--pointer X,Y] [--snapshot PATH.png] [--stage4-snapshot PATH.png] [--centers-snapshot PATH.png] [--password-snapshot STATE PATH.png] [--panel-snapshot PATH.png] [--status-icons-snapshot PATH.png] [--dock-snapshot PATH.png] [--launcher-snapshot PATH.png]"
                );
                println!(
                    "    --session-screen-snapshot sign-in|locked ready|revealed|error|busy PATH.png"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown flag: {other}");
                return ExitCode::FAILURE;
            }
        }
    }

    if let Some(path) = gallery_snapshot.or_else(|| entry.and(snapshot.clone())) {
        if let Err(err) = catalog::snapshot(&path, entry, mode, &locale, size, scale) {
            eprintln!("astra-ui-catalog: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    if let Some((locked, state, path)) = session_screen_snapshot {
        let result = render_session_screen_catalog(size, scale, mode, &locale, locked, state)
            .and_then(|surface| surface.save_png(&path));
        if let Err(err) = result {
            eprintln!("session screen catalog snapshot failed: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    if let Some(path) = launcher_snapshot {
        if let Err(err) = render_launcher_catalog(scale, mode, &locale)
            .and_then(|surface| surface.save_png(&path))
        {
            eprintln!("launcher catalog snapshot failed: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    if let Some(path) = dock_snapshot {
        if let Err(err) =
            render_dock_catalog(scale, mode, &locale).and_then(|surface| surface.save_png(&path))
        {
            eprintln!("dock catalog snapshot failed: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    if let Some(path) = panel_snapshot {
        if let Err(err) =
            render_panel_catalog(scale, mode, &locale).and_then(|surface| surface.save_png(&path))
        {
            eprintln!("panel catalog snapshot failed: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    if let Some(path) = status_icons_snapshot {
        if let Err(error) =
            render_status_icons_catalog(scale, mode).and_then(|surface| surface.save_png(&path))
        {
            eprintln!("status icon catalog snapshot failed: {error}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    if let Some((state, path)) = password_snapshot {
        let result = render_password_catalog(size, scale, mode, &locale, state, pointer)
            .and_then(|surface| surface.save_png(&path));
        if let Err(err) = result {
            eprintln!("password dialog snapshot failed: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    if let Some(path) = centers_snapshot {
        if let Err(err) = render_centers_catalog(size, scale, mode, &locale)
            .and_then(|surface| surface.save_png(&path))
        {
            eprintln!("desktop centers catalog snapshot failed: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    if let Some(path) = stage4_snapshot {
        let surface = match render_stage4_catalog(size, scale, mode, &locale) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("stage4 catalog render failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(err) = surface.save_png(&path) {
            eprintln!("failed writing {}: {err}", path.display());
            return ExitCode::FAILURE;
        }
        println!(
            "Saved Stage 4 catalog {} ({}x{})",
            path.display(),
            surface.width,
            surface.height
        );
        return ExitCode::SUCCESS;
    }

    if !(playground
        || dialog_open
        || mid_anim
        || press_hero
        || bench
        || pointer.is_some()
        || snapshot.is_some())
    {
        if let Err(err) = catalog::open(entry, mode, &locale, size) {
            eprintln!("astra-ui-catalog: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    let mut app = CatalogApp::new(size, mode, locale, dialog_open, snapshot.is_some() || bench);
    if mid_anim {
        app.hero_switch_anim.snap(0.5);
        app.hero_switch_lift.snap(1.0);
        app.segmented_anim.snap(0.45);
        app.menu.set_anim_preview(1.0, 22.0);
    }
    if press_hero {
        app.hero_press[0].snap(1.0);
        app.hero_switch_lift.snap(1.0);
        app.pressed = true;
    }
    if let Some(pt) = pointer {
        app.pointer = pt;
        app.menu.pointer = Some(pt);
    }
    if bench {
        let mut cache = match FrameCache::new() {
            Ok(c) => c,
            Err(err) => {
                eprintln!("bench init failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        let mut pixels = vec![0u8; (size.0 * scale) as usize * (size.1 * scale) as usize * 4];
        // Warm wallpaper cache once
        cache.render_into(&mut pixels, size.0, size.1, scale, |canvas| {
            let (_a11y, _hits) = app.render(canvas);
        });
        let frames = 60u32;
        let t0 = Instant::now();
        for f in 0..frames {
            app.spinner_phase = f as f32 / 60.0;
            cache.render_into(&mut pixels, size.0, size.1, scale, |canvas| {
                let (a11y, _hits) = app.render(canvas);
                assert!(!a11y.nodes().is_empty());
            });
        }
        let total_ms = t0.elapsed().as_secs_f64() * 1000.0;
        let avg_ms = total_ms / f64::from(frames);
        let fps = 1000.0 / avg_ms;
        println!("Bench @{scale}x ({frames} frames): {avg_ms:.2} ms/frame ({fps:.1} FPS)");
        return ExitCode::SUCCESS;
    }
    if let Some(path) = snapshot {
        if pointer.is_some() {
            // Prime hit_areas once so hover states evaluate cleanly for snapshot.
            let _ = render_offscreen(size.0, size.1, 1, |canvas| {
                let (_a11y, hits) = app.render(canvas);
                *app.hit_areas.borrow_mut() = hits;
            });
            app.update_hover_targets();
            app.snap_all_animations();
            if mid_anim {
                app.hero_switch_anim.snap(0.5);
                app.hero_switch_lift.snap(1.0);
                app.segmented_anim.snap(0.45);
                app.menu.set_anim_preview(1.0, 22.0);
            }
            if press_hero {
                app.hero_press[0].snap(1.0);
                app.hero_switch_lift.snap(1.0);
                app.pressed = true;
            }
        }
        let surface = match render_offscreen(size.0, size.1, scale, |canvas| {
            let (a11y, _hits) = app.render(canvas);
            assert!(!a11y.nodes().is_empty());
        }) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("offscreen render failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(err) = surface.save_png(&path) {
            eprintln!("failed writing {}: {err}", path.display());
            return ExitCode::FAILURE;
        }
        println!(
            "Saved {} ({}x{})",
            path.display(),
            surface.width,
            surface.height
        );
        return ExitCode::SUCCESS;
    }

    let title = app.labels.title.clone();
    let (_sender, receiver) = channel::channel();
    if let Err(err) = run(
        WindowOptions {
            title: &title,
            app_id: "org.astraos.Catalog",
            size,
            minimum: (640, 480),
            fullscreen: false,
        },
        app,
        receiver,
    ) {
        eprintln!("astra-ui-catalog: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn render_password_catalog(
    size: (i32, i32),
    scale: i32,
    mode: ThemeMode,
    locale: &str,
    state: &str,
    pointer: Option<(i32, i32)>,
) -> Result<OffscreenSurface, Box<dyn std::error::Error>> {
    let m = Messages::new(locale);
    let theme = Theme::for_mode(mode);
    let appearance = Appearance {
        mode,
        ..Default::default()
    };
    let mut input = TextInputState::new(
        if state == "empty" {
            ""
        } else {
            "Test Wi-Fi 42"
        },
        true,
    );
    input.revealed = state == "revealed";
    let busy = state == "busy";
    let error = (state == "error").then(|| m.get("shell-wifi-retry"));
    render_offscreen(size.0, size.1, scale, |canvas| {
        canvas.fill(Rect(0, 0, size.0, size.1), theme.background);
        astra_ui::widgets::draw_input_dialog(
            canvas,
            &mut A11yTree::default(),
            &DialogSpec {
                id: WidgetId(1),
                cancel_id: WidgetId(2),
                confirm_id: WidgetId(3),
                title: &m.get("shell-wifi-join"),
                body: "Astra Lab",
                cancel_label: &m.get(if busy {
                    "shell-wifi-hide"
                } else {
                    "shell-wifi-cancel"
                }),
                confirm_label: &m.get(if busy {
                    "shell-wifi-connecting"
                } else {
                    "settings-net-connect"
                }),
                dangerous: false,
                open_progress: 1.0,
                pointer,
                cancel_state: ControlState::default(),
                confirm_state: ControlState {
                    disabled: busy || input.text().is_empty(),
                    ..Default::default()
                },
            },
            &input,
            &TextFieldSpec {
                id: WidgetId(4),
                label: &m.get("settings-net-password"),
                placeholder: &m.get("greeter-placeholder-password"),
                error: error.as_deref(),
                size: ControlSize::Large,
                focused: !busy,
                disabled: busy,
                reveal_hovered: input.revealed,
            },
            theme,
            appearance,
        );
    })
}

fn render_session_screen_catalog(
    size: (i32, i32),
    scale: i32,
    mode: ThemeMode,
    locale: &str,
    locked: bool,
    state: &str,
) -> Result<OffscreenSurface, Box<dyn std::error::Error>> {
    let appearance = Appearance {
        mode,
        ..Appearance::default()
    };
    let theme = Theme::for_mode(mode);
    let messages = Messages::new(locale);
    let date = astra_i18n::format_date_parts(locale, 5, 11, 12);
    let username = TextInputState::new("danylo", false);
    let sample = if matches!(state, "revealed" | "busy") {
        "AstraDemo"
    } else {
        ""
    };
    let mut password = TextInputState::new(sample, true);
    if state == "revealed" {
        password.toggle_reveal();
    }
    let (language, layout) = match locale {
        "uk" => ("Українська", "us,ua"),
        "ru" => ("Русский", "us,ru"),
        _ => ("English", "us"),
    };
    let (action, pending, invalid) = if locked {
        (
            "shell-lock-unlock",
            "shell-lock-checking",
            "shell-lock-invalid",
        )
    } else {
        (
            "greeter-btn-signin",
            "greeter-btn-signing-in",
            "greeter-err-auth-failed",
        )
    };
    let error = (state == "error").then(|| messages.get(invalid));
    let busy = state == "busy";
    let status = messages.get("shell-lock-title");
    let username_placeholder = messages.get("greeter-placeholder-username");
    render_offscreen(size.0, size.1, scale, |canvas| {
        draw_session_screen(
            canvas,
            &mut A11yTree::default(),
            &SessionScreenSpec {
                time: "08:32",
                date: &date,
                account: if locked {
                    SessionAccount::Locked {
                        username: "danylo",
                        status: &status,
                    }
                } else {
                    SessionAccount::SignIn {
                        username: &username,
                        placeholder: &username_placeholder,
                    }
                },
                password: &password,
                password_placeholder: &messages.get("greeter-label-password"),
                action: &messages.get(action),
                pending_action: &messages.get(pending),
                error: error.as_deref(),
                language,
                layout,
                reboot: &messages.get("greeter-btn-reboot"),
                poweroff: &messages.get("greeter-btn-poweroff"),
                busy,
                pointer: None,
                wallpaper: None,
            },
            theme,
            appearance,
            |id, _| ControlState {
                focused: !busy && id == session_ids::PASSWORD,
                disabled: busy,
                ..Default::default()
            },
        );
    })
}

fn render_dock_catalog(
    scale: i32,
    mode: ThemeMode,
    locale: &str,
) -> Result<OffscreenSurface, Box<dyn std::error::Error>> {
    let messages = Messages::new(locale);
    let labels = [
        "shell-apps",
        "shell-app-files",
        "shell-app-terminal",
        "shell-app-settings",
        "files-trash",
    ]
    .map(|label| messages.get(label));
    let appearance = Appearance {
        mode,
        ..Appearance::default()
    };
    let icons = [
        UiIcon::Apps,
        UiIcon::Folder,
        UiIcon::Terminal,
        UiIcon::Settings,
        UiIcon::Trash,
    ];
    let indicators = [
        DockIndicator::None,
        DockIndicator::Focused,
        DockIndicator::Minimized,
        DockIndicator::Running,
        DockIndicator::None,
    ];
    let items: [DockItem<'_>; 5] = std::array::from_fn(|i| DockItem {
        id: WidgetId(i as u64),
        name: &labels[i],
        icon: icons[i],
        badge: None,
        icon_image: None,
        indicator: indicators[i],
        separate_before: i == 4,
        state: ControlState {
            hovered: i == 2,
            focused: i == 3,
            ..ControlState::default()
        },
    });
    let docked_cfg = DockConfig {
        style: DockStyle::Docked,
        ..DockConfig::default()
    };
    let mag_cfg = DockConfig {
        magnification: 75,
        ..DockConfig::default()
    };
    let (mw, mh) = mag_cfg.surface_size(items.len(), 1);
    let total_w = (mw as i32 + 56).max(600);
    let bottom_pad = 18;
    let total_h = DOCK_SURFACE_HEIGHT * 2 + mh as i32 + 56 + bottom_pad;
    render_offscreen(total_w, total_h, scale, |canvas| {
        let mut a11y = A11yTree::default();
        canvas.showcase_wallpaper(Rect(0, 0, total_w, total_h), 0);
        let top = Rect(0, 12, total_w, DOCK_SURFACE_HEIGHT);
        draw_dock(canvas, &mut a11y, top, &items, appearance);
        let mid = Rect(0, DOCK_SURFACE_HEIGHT + 32, total_w, DOCK_SURFACE_HEIGHT);
        draw_dock_with_config(canvas, &mut a11y, mid, &items, appearance, docked_cfg);
        let bottom = Rect(0, DOCK_SURFACE_HEIGHT * 2 + 52, total_w, mh as i32);
        draw_dock_with_motion(
            canvas,
            &mut a11y,
            bottom,
            &items,
            appearance,
            mag_cfg,
            DockMotion {
                pointer_axis: Some((total_w / 2) as f32),
                strength: 1.0,
                ..DockMotion::default()
            },
        );
    })
}

fn render_panel_catalog(
    scale: i32,
    mode: ThemeMode,
    locale: &str,
) -> Result<OffscreenSurface, Box<dyn std::error::Error>> {
    let messages = Messages::new(locale);
    let clock_label = format!(
        "{}  10:18",
        astra_i18n::format_date_parts(locale, 1, 14, 12)
    );
    let clock_name = messages.get("shell-notification-center");
    let app_name = messages.get("shell-app-files");
    let names = [
        messages.get("shell-system-menu"),
        app_name.clone(),
        messages.get("shell-layout"),
        messages.get("shell-wired-network"),
        messages.get("shell-network"),
        messages.get("shell-wifi-off"),
        messages.get("shell-volume"),
        messages.get("shell-muted"),
        messages.get("shell-battery"),
        messages.get("shell-battery-charging"),
        messages.get("shell-control-center"),
        clock_name,
    ];
    render_offscreen(740, 224, scale, |canvas| {
        let mut a11y = A11yTree::default();
        for (index, (left_bg, right_bg, reduced_transparency, dnd, badge_count, full_bat)) in [
            (
                Color(24, 33, 48),
                Color(24, 33, 48),
                false,
                false,
                3usize,
                true,
            ),
            (
                Color(245, 241, 234),
                Color(245, 241, 234),
                false,
                true,
                0usize,
                false,
            ),
            (
                Color(245, 241, 234),
                Color(24, 33, 48),
                false,
                false,
                2usize,
                true,
            ),
            (
                Color(110, 124, 143),
                Color(110, 124, 143),
                true,
                false,
                0usize,
                false,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let y = index as i32 * 56;
            if left_bg == right_bg {
                canvas.fill(Rect(0, y, 740, 56), left_bg);
            } else {
                canvas.fill(Rect(0, y, 370, 56), left_bg);
                canvas.fill(Rect(370, y, 370, 56), right_bg);
            }
            let row = Rect(16, y + 13, 708, PANEL_HEIGHT);
            let appearance = Appearance {
                mode,
                reduced_transparency,
                ..Appearance::default()
            };
            let mean = Color(
                ((u16::from(left_bg.0) + u16::from(right_bg.0)) / 2) as u8,
                ((u16::from(left_bg.1) + u16::from(right_bg.1)) / 2) as u8,
                ((u16::from(left_bg.2) + u16::from(right_bg.2)) / 2) as u8,
            );
            let prefers_white = 1.05 / (mean.relative_luminance() + 0.05) >= 3.0;
            let bar_style = PanelStyle::for_bar(appearance, mean, prefers_white);
            bar_style.draw_background(canvas, row);
            let mut x = row.0 + Metrics::SPACE_SM;
            type PanelPreviewItem<'a> =
                (Option<&'a str>, Option<UiIcon>, bool, bool, bool, ControlState);
            let specs: [PanelPreviewItem<'_>; 11] = [
                (
                    None,
                    Some(UiIcon::AstraMark),
                    false,
                    false,
                    false,
                    ControlState::default(),
                ),
                (
                    Some(app_name.as_str()),
                    None,
                    false,
                    false,
                    true,
                    ControlState::default(),
                ),
                (Some("EN"), None, false, true, false, ControlState::default()),
                (
                    None,
                    Some(UiIcon::Ethernet),
                    false,
                    false,
                    false,
                    ControlState::default(),
                ),
                (
                    None,
                    Some(UiIcon::WifiSignal(3)),
                    true,
                    false,
                    false,
                    ControlState::default(),
                ),
                (
                    None,
                    Some(UiIcon::WifiSignal(1)),
                    false,
                    false,
                    false,
                    ControlState {
                        hovered: true,
                        ..ControlState::default()
                    },
                ),
                (
                    None,
                    Some(UiIcon::Volume),
                    false,
                    false,
                    false,
                    ControlState {
                        pressed: true,
                        ..ControlState::default()
                    },
                ),
                (
                    None,
                    Some(UiIcon::VolumeMute),
                    false,
                    false,
                    false,
                    ControlState::default(),
                ),
                (
                    None,
                    Some(if full_bat {
                        UiIcon::BatteryWithLevel(100, false)
                    } else {
                        UiIcon::BatteryWithLevel(12, false)
                    }),
                    false,
                    false,
                    false,
                    ControlState::default(),
                ),
                (
                    None,
                    Some(UiIcon::BatteryWithLevel(67, true)),
                    false,
                    false,
                    false,
                    ControlState::default(),
                ),
                (
                    None,
                    Some(UiIcon::ControlCenter),
                    false,
                    false,
                    false,
                    ControlState {
                        focused: true,
                        ..ControlState::default()
                    },
                ),
            ];
            for (i, (label, icon, active, badge_label, bold, state)) in specs.into_iter().enumerate() {
                let width =
                    astra_ui::panel_item_width_full(canvas, label, icon, badge_label, bold, false, 0);
                draw_panel_item(
                    canvas,
                    &mut a11y,
                    Rect(x, row.1, width, PANEL_HEIGHT),
                    &PanelItemSpec {
                        id: WidgetId(1 + (index * names.len() + i) as u64),
                        name: &names[i],
                        label,
                        icon,
                        icon_image: None,
                        active,
                        label_before_icon: false,
                        badge_label,
                        bold,
                        dnd: false,
                        badge_count: 0,
                        indicator_color: None,
                        state,
                    },
                    bar_style,
                );
                x += width + PanelStyle::STATUS_GAP;
            }
            let clock_w = astra_ui::panel_item_width_full(
                canvas,
                Some(&clock_label),
                None,
                false,
                false,
                dnd,
                badge_count,
            );
            draw_panel_item(
                canvas,
                &mut a11y,
                Rect(
                    row.0 + row.2 - Metrics::SPACE_SM - clock_w,
                    row.1,
                    clock_w,
                    PANEL_HEIGHT,
                ),
                &PanelItemSpec {
                    id: WidgetId(1 + (index * names.len() + 11) as u64),
                    name: &names[11],
                    label: Some(&clock_label),
                    icon: None,
                    icon_image: None,
                    active: false,
                    label_before_icon: false,
                    badge_label: false,
                    bold: false,
                    dnd,
                    badge_count,
                    indicator_color: None,
                    state: ControlState::default(),
                },
                bar_style,
            );
        }
    })
}

fn render_status_icons_catalog(
    scale: i32,
    mode: ThemeMode,
) -> Result<OffscreenSurface, Box<dyn std::error::Error>> {
    let theme = Theme::for_mode(mode);
    let icons = [
        ("wifi-0", UiIcon::WifiSignal(0)),
        ("wifi-1", UiIcon::WifiSignal(1)),
        ("wifi-2", UiIcon::WifiSignal(2)),
        ("wifi-3", UiIcon::WifiSignal(3)),
        ("wifi-off", UiIcon::WifiOff),
        ("wifi-alert", UiIcon::WifiAlert),
        ("ethernet", UiIcon::Ethernet),
        ("bluetooth", UiIcon::Bluetooth),
        ("battery 0%", UiIcon::Battery(0, false)),
        ("battery 12%", UiIcon::Battery(12, false)),
        ("battery 58%", UiIcon::Battery(58, false)),
        ("battery 100%", UiIcon::Battery(100, false)),
        ("charging 80%", UiIcon::Battery(80, true)),
        ("battery-low-power", UiIcon::BatteryLow),
        ("input", UiIcon::InputMenu),
        ("volume-mute", UiIcon::VolumeMute),
        ("volume-zero", UiIcon::VolumeZero),
        ("volume-low", UiIcon::VolumeLow),
        ("volume-medium", UiIcon::VolumeMid),
        ("volume-high", UiIcon::Volume),
        ("control-center", UiIcon::ControlCenter),
        ("sliders", UiIcon::Sliders),
        ("lock", UiIcon::Lock),
        ("brightness-low", UiIcon::SunSmall),
        ("brightness", UiIcon::Sun),
        ("focus", UiIcon::Moon),
        ("contrast", UiIcon::Contrast),
        ("display-mirror", UiIcon::ScreenMirror),
        ("overview", UiIcon::Overview),
        ("screenshot", UiIcon::Screenshot),
        ("audio-cast", UiIcon::AudioCast),
        ("media-prev", UiIcon::MediaPrev),
        ("media-play", UiIcon::MediaPlay),
        ("media-pause", UiIcon::MediaPause),
        ("media-next", UiIcon::MediaNext),
        ("astra-mark", UiIcon::AstraMark),
        ("settings", UiIcon::Settings),
        ("info", UiIcon::Info),
        ("power", UiIcon::Power),
        ("reboot", UiIcon::Reboot),
        ("logout", UiIcon::Logout),
    ];
    const COLUMNS: usize = 7;
    const CELL: (i32, i32) = (116, 57);
    const PAD: i32 = 16;
    let width = PAD * 2 + CELL.0 * COLUMNS as i32;
    let height = PAD * 2 + CELL.1 * icons.len().div_ceil(COLUMNS) as i32;
    render_offscreen(width, height, scale, |canvas| {
        canvas.fill(Rect(0, 0, width, height), theme.background);
        for (i, (name, icon)) in icons.into_iter().enumerate() {
            let x = PAD + (i % COLUMNS) as i32 * CELL.0;
            let y = PAD + (i / COLUMNS) as i32 * CELL.1;
            canvas.icon(Rect(x, y, CELL.0, 32), icon, theme.text);
            canvas.text_centered(
                Rect(x, y + 31, CELL.0, 18),
                name,
                Face::Interface,
                Metrics::FONT_CAPTION,
                theme.secondary,
            );
        }
    })
}

fn render_stage4_catalog(
    size: (i32, i32),
    scale: i32,
    mode: ThemeMode,
    locale: &str,
) -> Result<OffscreenSurface, Box<dyn std::error::Error>> {
    let theme = Theme::for_mode(mode);
    let appearance = Appearance {
        mode,
        ..Appearance::default()
    };
    let (home_lbl, docs_lbl, trash_lbl, vol_lbl, sheet_lbl, new_tab_lbl) = match locale {
        "uk" => (
            "Домівка",
            "Документи",
            "Кошик",
            "Гучність",
            "Швидкі налаштування",
            "Термінал",
        ),
        "ru" => (
            "Домашняя",
            "Документы",
            "Корзина",
            "Громкость",
            "Быстрые настройки",
            "Терминал",
        ),
        _ => (
            "Home",
            "Documents",
            "Trash",
            "Volume",
            "Quick Settings",
            "Terminal",
        ),
    };
    render_offscreen(size.0, size.1, scale, |canvas| {
        canvas.window_chrome(
            size.0,
            size.1,
            52,
            Some(astra_ui::WindowSidebar {
                width: 240,
                toolbar_scrolled: true,
            }),
            theme,
            appearance,
        );
        let mut a11y = A11yTree::default();
        let sb_items = [
            SidebarItem {
                id: WidgetId(501),
                label: home_lbl,
                icon: UiIcon::Home,
                icon_color: Some(theme.accent),
                badge: Some("18"),
                active: true,
                disabled: false,
            },
            SidebarItem {
                id: WidgetId(502),
                label: docs_lbl,
                icon: UiIcon::Folder,
                icon_color: Some(Color(52, 168, 255)),
                badge: Some("4"),
                active: false,
                disabled: false,
            },
            SidebarItem {
                id: WidgetId(503),
                label: trash_lbl,
                icon: UiIcon::Trash,
                icon_color: Some(theme.danger),
                badge: None,
                active: false,
                disabled: false,
            },
        ];
        let sys_items = [
            SidebarItem {
                id: WidgetId(504),
                label: "Wi-Fi",
                icon: UiIcon::Wifi,
                icon_color: Some(theme.accent),
                badge: None,
                active: false,
                disabled: false,
            },
            SidebarItem {
                id: WidgetId(505),
                label: vol_lbl,
                icon: UiIcon::Volume,
                icon_color: Some(theme.danger),
                badge: Some("68%"),
                active: false,
                disabled: false,
            },
        ];
        let groups = [
            SidebarGroup {
                title: Some("Places"),
                items: &sb_items,
            },
            SidebarGroup {
                title: Some("System"),
                items: &sys_items,
            },
        ];
        draw_sidebar(
            canvas,
            &mut a11y,
            Rect(4, 0, 232, size.1),
            &SidebarSpec {
                id: WidgetId(500),
                title: Some("AstraOS"),
                groups: &groups,
                hovered: Some(WidgetId(502)),
                focused: Some(WidgetId(501)),
                collapsed: false,
                top_inset: 40,
                style: SidebarStyle::Integrated {
                    window_focused: true,
                },
            },
            theme,
            appearance,
        );
        draw_window_controls(
            canvas,
            &mut a11y,
            (22, 23),
            &WindowControlsSpec {
                close_id: WidgetId(497),
                close_label: "Close",
                minimize_id: Some(WidgetId(498)),
                minimize_label: "Minimize",
                maximize_id: Some(WidgetId(499)),
                maximize_label: "Zoom",
                window_focused: true,
                pointer: Some((26, 30)),
                pressed: false,
            },
            theme,
            appearance,
        );
        // Window control state matrix in sidebar footer (both Glass Plates and Colored Traffic Lights).
        struct ControlSample {
            name: &'static str,
            colored: bool,
            focused: bool,
            hover_first: bool,
            pressed: bool,
            enable_all: bool,
        }
        let states = [
            ControlSample {
                name: "Plate",
                colored: false,
                focused: true,
                hover_first: false,
                pressed: false,
                enable_all: true,
            },
            ControlSample {
                name: "Plate Hvr",
                colored: false,
                focused: true,
                hover_first: true,
                pressed: false,
                enable_all: true,
            },
            ControlSample {
                name: "Plate Prs",
                colored: false,
                focused: true,
                hover_first: true,
                pressed: true,
                enable_all: true,
            },
            ControlSample {
                name: "Plate Off",
                colored: false,
                focused: false,
                hover_first: false,
                pressed: false,
                enable_all: true,
            },
            ControlSample {
                name: "Traffic",
                colored: true,
                focused: true,
                hover_first: false,
                pressed: false,
                enable_all: true,
            },
            ControlSample {
                name: "Hover",
                colored: true,
                focused: true,
                hover_first: true,
                pressed: false,
                enable_all: true,
            },
            ControlSample {
                name: "Pressed",
                colored: true,
                focused: true,
                hover_first: true,
                pressed: true,
                enable_all: true,
            },
            ControlSample {
                name: "Inactive",
                colored: true,
                focused: false,
                hover_first: false,
                pressed: false,
                enable_all: true,
            },
            ControlSample {
                name: "Disabled",
                colored: true,
                focused: true,
                hover_first: false,
                pressed: false,
                enable_all: false,
            },
        ];
        for (idx, s) in states.into_iter().enumerate() {
            let y = 376 + idx as i32 * 34;
            canvas.label(Rect(24, y - 2, 74, 18), s.name, 12, theme.secondary);
            draw_window_controls(
                canvas,
                &mut a11y,
                (108, y),
                &WindowControlsSpec {
                    close_id: WidgetId(600 + idx as u64 * 3),
                    close_label: "Close",
                    minimize_id: s.enable_all.then_some(WidgetId(601 + idx as u64 * 3)),
                    minimize_label: "Minimize",
                    maximize_id: s.enable_all.then_some(WidgetId(602 + idx as u64 * 3)),
                    maximize_label: "Zoom",
                    window_focused: s.focused,
                    pointer: s.hover_first.then_some((114, y + 7)),
                    pressed: s.pressed,
                },
                theme,
                Appearance {
                    colored_window_controls: s.colored,
                    ..appearance
                },
            );
        }

        let rx = 252;
        let rw = (size.0 - rx - 20).max(400);
        let (nav_r, _) = draw_toolbar_group(
            canvas,
            &mut a11y,
            (rx, 16),
            &[
                ToolbarItemSpec {
                    id: WidgetId(510),
                    label: "Back",
                    show_label: false,
                    icon: Some(UiIcon::ChevronLeft),
                    active: false,
                    state: ControlState {
                        hovered: true,
                        ..Default::default()
                    },
                },
                ToolbarItemSpec {
                    id: WidgetId(511),
                    label: "Forward",
                    show_label: false,
                    icon: Some(UiIcon::ChevronRight),
                    active: false,
                    state: ControlState {
                        disabled: true,
                        ..Default::default()
                    },
                },
            ],
            theme,
            appearance,
            None,
        );
        draw_toolbar_title(
            canvas,
            Rect(nav_r.0 + nav_r.2 + 12, 16, 170, 36),
            home_lbl,
            Some("18 items"),
            theme,
        );
        let (view_r, _) = draw_toolbar_group(
            canvas,
            &mut a11y,
            (rx + 280, 16),
            &[
                ToolbarItemSpec {
                    id: WidgetId(512),
                    label: "List",
                    show_label: false,
                    icon: Some(UiIcon::List),
                    active: true,
                    state: ControlState::default(),
                },
                ToolbarItemSpec {
                    id: WidgetId(513),
                    label: "Grid",
                    show_label: false,
                    icon: Some(UiIcon::Grid),
                    active: false,
                    state: ControlState::default(),
                },
            ],
            theme,
            appearance,
            None,
        );
        let search_state = TextInputState::new("", false);
        draw_search_field(
            canvas,
            &mut a11y,
            Rect(view_r.0 + view_r.2 + 10, 18, 180, 32),
            &search_state,
            &SearchFieldSpec {
                id: WidgetId(514),
                placeholder: "Search",
                keycap: Some("/"),
                size: ControlSize::Default,
                focused: false,
            },
            theme,
            appearance,
        );
        draw_scroll_edge(canvas, Rect(rx, 60, rw, 8), true, theme);

        let tabs = [
            TabItem {
                id: WidgetId(520),
                label: new_tab_lbl,
                closable: true,
            },
            TabItem {
                id: WidgetId(521),
                label: "~/Документи/Проєкт",
                closable: true,
            },
            TabItem {
                id: WidgetId(522),
                label: "build.sh",
                closable: true,
            },
        ];
        draw_tab_bar(
            canvas,
            &mut a11y,
            Rect(rx, 88, rw.min(520), 38),
            &TabBarSpec {
                id: WidgetId(519),
                tabs: &tabs,
                active: 0,
                hovered_tab: Some(1),
                hovered_close: Some(2),
                focused: false,
                show_add: true,
                add_hovered: false,
                lens_x: None,
            },
            theme,
            appearance,
        );

        // Slider states (resting, dragged lens, focused, disabled)
        canvas.label(
            Rect(rx, 134, 240, 20),
            vol_lbl,
            Metrics::FONT_BODY,
            theme.text,
        );
        draw_slider(
            canvas,
            &mut a11y,
            Rect(rx, 160, 280, 40),
            &SliderSpec {
                id: WidgetId(530),
                label: vol_lbl,
                value: 0.68,
                value_text: Some("68%"),
                state: ControlState::default(),
                pointer: None,
            },
            theme,
            appearance,
        );
        draw_slider(
            canvas,
            &mut a11y,
            Rect(rx, 212, 280, 40),
            &SliderSpec {
                id: WidgetId(531),
                label: "Dragging",
                value: 0.45,
                value_text: Some("45%"),
                state: ControlState {
                    pressed: true,
                    ..Default::default()
                },
                pointer: Some((rx + 128, 232)),
            },
            theme,
            appearance,
        );
        draw_slider(
            canvas,
            &mut a11y,
            Rect(rx, 264, 280, 40),
            &SliderSpec {
                id: WidgetId(532),
                label: "Focused",
                value: 0.85,
                value_text: Some("85%"),
                state: ControlState {
                    focused: true,
                    ..Default::default()
                },
                pointer: None,
            },
            theme,
            appearance,
        );
        draw_slider(
            canvas,
            &mut a11y,
            Rect(rx, 316, 280, 40),
            &SliderSpec {
                id: WidgetId(533),
                label: "Disabled",
                value: 0.30,
                value_text: Some("30%"),
                state: ControlState {
                    disabled: true,
                    ..Default::default()
                },
                pointer: None,
            },
            theme,
            appearance,
        );

        // Sheet showcase on the right
        let sheet_rect = Rect(rx + 320, 140, 340, 240);
        let inner = draw_sheet(
            canvas,
            &mut a11y,
            sheet_rect,
            &SheetSpec {
                id: WidgetId(540),
                title: sheet_lbl,
                show_handle: true,
                pointer: None,
            },
            theme,
            appearance,
        );
        draw_switch(
            canvas,
            &mut a11y,
            Rect(inner.0, inner.1 + 8, inner.2, 32),
            &ToggleSpec {
                id: WidgetId(541),
                label: "Wi-Fi",
                checked: true,
                indeterminate: false,
                state: ControlState::default(),
                progress: Some(1.0),
                lift: Some(0.0),
            },
            theme,
        );
        draw_slider(
            canvas,
            &mut a11y,
            Rect(inner.0, inner.1 + 56, inner.2, 40),
            &SliderSpec {
                id: WidgetId(542),
                label: vol_lbl,
                value: 0.72,
                value_text: Some("72%"),
                state: ControlState::default(),
                pointer: None,
            },
            theme,
            appearance,
        );
        draw_button(
            canvas,
            &mut a11y,
            Rect(inner.0, inner.1 + 112, inner.2, 36),
            &ButtonSpec {
                id: WidgetId(543),
                label: "Lock",
                variant: ButtonVariant::Glass,
                size: ControlSize::Default,
                icon: Some(UiIcon::Lock),
                state: ControlState::default(),
                spinner_tick: 0,
            },
            theme,
            appearance,
        );

        // Settings card + large sculpted icons + Path Bar showcase below
        let messages = Messages::new(locale);
        let transparency_lbl = messages.get("settings-appearance-transparency");
        let transparency_desc = messages.get("settings-appearance-transparency-desc");
        let scroll_box = Rect(rx, 404, 340, 200);
        draw_settings_card(canvas, scroll_box, theme, appearance);
        draw_switch_row(
            canvas,
            &mut a11y,
            Rect(scroll_box.0 + 14, scroll_box.1 + 10, scroll_box.2 - 28, 44),
            &transparency_lbl,
            Some(&transparency_desc),
            &ToggleSpec {
                id: WidgetId(549),
                label: &transparency_lbl,
                checked: false,
                indeterminate: false,
                progress: Some(0.0),
                lift: Some(0.0),
                state: ControlState::default(),
            },
            theme,
        );
        canvas.large_icon(
            Rect(scroll_box.0 + 24, scroll_box.1 + 78, 52, 52),
            UiIcon::Folder,
            Color(54, 162, 255),
            theme,
        );
        canvas.large_icon(
            Rect(scroll_box.0 + 96, scroll_box.1 + 78, 52, 52),
            UiIcon::File,
            theme.secondary,
            theme,
        );
        canvas.large_icon(
            Rect(scroll_box.0 + 168, scroll_box.1 + 78, 52, 52),
            UiIcon::Terminal,
            Color(46, 52, 64),
            theme,
        );
        draw_path_bar(
            canvas,
            &mut a11y,
            Rect(scroll_box.0 + 8, scroll_box.1 + 164, scroll_box.2 - 16, 28),
            WidgetId(552),
            &[
                PathBarItem {
                    label: home_lbl,
                    icon: UiIcon::Home,
                    icon_color: Some(theme.accent),
                },
                PathBarItem {
                    label: docs_lbl,
                    icon: UiIcon::Folder,
                    icon_color: Some(Color(54, 162, 255)),
                },
            ],
            Some(1),
            theme,
        );
        draw_scrollbar(
            canvas,
            &mut a11y,
            WidgetId(550),
            scroll_box,
            ScrollState {
                offset: 120,
                content_size: 720,
                viewport_size: 200,
            },
            theme,
        );
        draw_tooltip(
            canvas,
            &mut a11y,
            WidgetId(551),
            nav_r,
            "Back",
            Some("Alt+Left"),
            theme,
            appearance,
        );
        let mut ctx_menu = MenuState::default();
        ctx_menu.open_at(
            Rect(rx + 360, 380, 200, 10),
            vec![
                MenuItem {
                    id: 1,
                    label: "Open".to_owned(),
                    shortcut: Some("Enter".to_owned()),
                    icon: None,
                    checked: false,
                    disabled: false,
                    separator_before: false,
                },
                MenuItem {
                    id: 2,
                    label: "Open terminal here".to_owned(),
                    shortcut: None,
                    icon: None,
                    checked: false,
                    disabled: false,
                    separator_before: false,
                },
                MenuItem {
                    id: 3,
                    label: "Rename".to_owned(),
                    shortcut: Some("F2".to_owned()),
                    icon: None,
                    checked: false,
                    disabled: false,
                    separator_before: true,
                },
                MenuItem {
                    id: 4,
                    label: trash_lbl.to_owned(),
                    shortcut: Some("Del".to_owned()),
                    icon: None,
                    checked: false,
                    disabled: false,
                    separator_before: true,
                },
            ],
        );
        ctx_menu.set_anim_preview(1.0, 0.0);
        draw_menu(
            canvas,
            &mut a11y,
            WidgetId(560),
            &ctx_menu,
            theme,
            appearance,
        );
    })
}

fn render_launcher_catalog(
    scale: i32,
    mode: ThemeMode,
    locale: &str,
) -> Result<OffscreenSurface, Box<dyn std::error::Error>> {
    let messages = Messages::new(locale);
    let appearance = Appearance {
        mode,
        ..Appearance::default()
    };
    let theme = Theme::for_mode(mode);
    let items = [
        LauncherItem {
            name: "Files",
            badge: AppBadgeKind::Files,
            icon_image: None,
            initial: 'F',
            category_label: "Utilities",
            pinned: true,
            pinnable: false,
        },
        LauncherItem {
            name: "Terminal",
            badge: AppBadgeKind::Terminal,
            icon_image: None,
            initial: 'T',
            category_label: "Development",
            pinned: true,
            pinnable: false,
        },
        LauncherItem {
            name: "Settings",
            badge: AppBadgeKind::Settings,
            icon_image: None,
            initial: 'S',
            category_label: "Utilities",
            pinned: true,
            pinnable: false,
        },
        LauncherItem {
            name: "Install AstraOS",
            badge: AppBadgeKind::Installer,
            icon_image: None,
            initial: 'I',
            category_label: "Utilities",
            pinned: false,
            pinnable: false,
        },
        LauncherItem {
            name: "3D Studio",
            badge: AppBadgeKind::Graphics,
            icon_image: None,
            initial: '3',
            category_label: "Creativity",
            pinned: false,
            pinnable: true,
        },
        LauncherItem {
            name: "Web Browser",
            badge: AppBadgeKind::Browser,
            icon_image: None,
            initial: 'W',
            category_label: "Internet",
            pinned: true,
            pinnable: true,
        },
        LauncherItem {
            name: "Messages",
            badge: AppBadgeKind::Chat,
            icon_image: None,
            initial: 'M',
            category_label: "Internet",
            pinned: false,
            pinnable: true,
        },
        LauncherItem {
            name: "Code Editor",
            badge: AppBadgeKind::Code,
            icon_image: None,
            initial: 'C',
            category_label: "Development",
            pinned: false,
            pinnable: true,
        },
        LauncherItem {
            name: "Assistant",
            badge: AppBadgeKind::Assistant,
            icon_image: None,
            initial: 'A',
            category_label: "Productivity",
            pinned: false,
            pinnable: true,
        },
        LauncherItem {
            name: "Media Player",
            badge: AppBadgeKind::Media,
            icon_image: None,
            initial: 'M',
            category_label: "Creativity",
            pinned: false,
            pinnable: true,
        },
        LauncherItem {
            name: "Screenshot",
            badge: AppBadgeKind::Camera,
            icon_image: None,
            initial: 'S',
            category_label: "Utilities",
            pinned: false,
            pinnable: true,
        },
        LauncherItem {
            name: "Calculator",
            badge: AppBadgeKind::Calculator,
            icon_image: None,
            initial: 'C',
            category_label: "Productivity",
            pinned: false,
            pinnable: true,
        },
        LauncherItem {
            name: "Calendar",
            badge: AppBadgeKind::Calendar,
            icon_image: None,
            initial: 'C',
            category_label: "Productivity",
            pinned: false,
            pinnable: true,
        },
        LauncherItem {
            name: "Clock",
            badge: AppBadgeKind::Clock,
            icon_image: None,
            initial: 'C',
            category_label: "Utilities",
            pinned: false,
            pinnable: true,
        },
        LauncherItem {
            name: "System Monitor",
            badge: AppBadgeKind::Monitor,
            icon_image: None,
            initial: 'S',
            category_label: "Utilities",
            pinned: false,
            pinnable: true,
        },
        LauncherItem {
            name: "Disks",
            badge: AppBadgeKind::Disk,
            icon_image: None,
            initial: 'D',
            category_label: "Utilities",
            pinned: false,
            pinnable: true,
        },
        LauncherItem {
            name: "App Store",
            badge: AppBadgeKind::Store,
            icon_image: None,
            initial: 'A',
            category_label: "Utilities",
            pinned: false,
            pinnable: true,
        },
        LauncherItem {
            name: "Hardware Locality",
            badge: AppBadgeKind::Generic(2),
            icon_image: None,
            initial: 'H',
            category_label: "Other",
            pinned: false,
            pinnable: true,
        },
    ];
    let suggested = [
        (0, items[0].clone()),
        (1, items[1].clone()),
        (4, items[4].clone()),
        (5, items[5].clone()),
    ];
    let categories = [
        LauncherCategoryChip {
            category: LauncherCategory::All,
            label: "All",
        },
        LauncherCategoryChip {
            category: LauncherCategory::Utilities,
            label: "Utilities",
        },
        LauncherCategoryChip {
            category: LauncherCategory::Productivity,
            label: "Productivity",
        },
        LauncherCategoryChip {
            category: LauncherCategory::Internet,
            label: "Internet",
        },
        LauncherCategoryChip {
            category: LauncherCategory::Creativity,
            label: "Creativity",
        },
        LauncherCategoryChip {
            category: LauncherCategory::Development,
            label: "Development",
        },
    ];
    let query = TextInputState::new("", false);
    let placeholder = messages.get("shell-search-apps");
    let empty = messages.get("shell-no-apps");
    render_offscreen(1280, 800, scale, |canvas| {
        canvas.fill(Rect(0, 0, 1280, 800), Color(20, 36, 62));
        let mut a11y = A11yTree::default();
        draw_launcher(
            canvas,
            &mut a11y,
            &LauncherSpec {
                items: &items,
                suggested: &suggested,
                suggested_label: "Suggested",
                categories: &categories,
                active_category: LauncherCategory::All,
                view: LauncherView::Grid,
                sort: LauncherSort::Suggested,
                sort_label: "Suggested",
                query: &query,
                placeholder: &placeholder,
                empty_message: &empty,
                page: 0,
                page_offset: 0.0,
                list_scroll: 0.0,
                hovered: Some(4),
                pressed: Some(6),
                selected: Some(0),
                hovered_suggested: None,
                pressed_suggested: None,
                hovered_pin: None,
                keyboard_nav: true,
                open_progress: 1.0,
                pointer: None,
                top_margin: PANEL_HEIGHT,
                bottom_margin: 96,
            },
            theme,
            appearance,
        );
    })
}

fn render_centers_catalog(
    size: (i32, i32),
    scale: i32,
    mode: ThemeMode,
    locale: &str,
) -> Result<OffscreenSurface, Box<dyn std::error::Error>> {
    use astra_ui::{
        CenterTileSpec, NOTIFICATION_ACTION_HEIGHT, NotificationCardSpec, NotificationHeaderSpec,
        NotificationWidgetsSpec, POPOVER_HEADER_HEIGHT, PopoverRowSpec, PopoverSpec,
        draw_center_tile, draw_dock_menu, draw_notification_card, draw_notification_group_header,
        draw_notification_header, draw_notification_stack_depth, draw_notification_widgets,
        draw_popover, draw_popover_header, draw_popover_row, notification_action_bounds,
    };

    const CARD_H: i32 = 76;

    let theme = Theme::for_mode(mode);
    let appearance = Appearance {
        mode,
        ..Appearance::default()
    };
    let messages = Messages::new(locale);
    let label = messages.get("shell-do-not-disturb");
    let on = messages.get("shell-control-on");
    let off = messages.get("shell-control-off");
    let unavailable = messages.get("shell-control-unavailable");
    let dismiss = messages.get("shell-notification-dismiss");
    let collapse = messages.get("shell-notification-collapse");
    let title = messages.get("shell-notification-history");
    let clear = messages.get("shell-notification-clear");
    let summary = messages.get("shell-wifi-lost");
    let body = messages.get("shell-wifi-retry");

    render_offscreen(size.0, size.1, scale, |canvas| {
        canvas.showcase_wallpaper(Rect(0, 0, size.0, size.1), 0);
        let mut a11y = A11yTree::default();
        for (i, state) in [
            ControlState::default(),
            ControlState {
                hovered: true,
                ..ControlState::default()
            },
            ControlState {
                hovered: true,
                pressed: true,
                ..ControlState::default()
            },
            ControlState {
                focused: true,
                ..ControlState::default()
            },
            ControlState {
                disabled: true,
                ..ControlState::default()
            },
        ]
        .into_iter()
        .enumerate()
        {
            let y = 20 + i as i32 * 136;
            let checked = i % 2 != 0;
            draw_center_tile(
                canvas,
                &mut a11y,
                Rect(20, y, 188, 49),
                &CenterTileSpec {
                    id: WidgetId(i as u64 + 1),
                    label: &label,
                    subtitle: if state.disabled {
                        &unavailable
                    } else if checked {
                        &on
                    } else {
                        &off
                    },
                    icon: UiIcon::Moon,
                    checked,
                    state,
                },
                theme,
                appearance,
            );
            let width = (size.0 - 244).min(356);
            let _ = draw_notification_header(
                canvas,
                &mut a11y,
                Rect(228, y, width, 32),
                &NotificationHeaderSpec {
                    title: &title,
                    clear: Some((WidgetId(20 + i as u64), &clear, state)),
                },
                theme,
                appearance,
            );
            draw_notification_card(
                canvas,
                &mut a11y,
                Rect(228, y + 38, width, CARD_H),
                &NotificationCardSpec {
                    id: WidgetId(i as u64 + 6),
                    app: "Wi-Fi",
                    summary: &summary,
                    body: &body,
                    timestamp: Some("10:18"),
                    icon: Some(UiIcon::Wifi),
                    badge: None,
                    icon_image: None,
                    floating: true,
                    expanded: false,
                    compositor_glass: false,
                    dismiss_label: &dismiss,
                    dismiss_visible: true,
                    colorful_icon: true,
                    trailing_width: 0,
                    dismiss_state: state,
                },
                theme,
                appearance,
            );
        }
        if size.0 >= 1000 && size.1 >= 672 {
            let rx = 620;
            for (i, reduced_transparency) in [false, true].into_iter().enumerate() {
                let title = messages.get("shell-sound");
                let inner = draw_popover(
                    canvas,
                    &mut a11y,
                    Rect(rx, 20 + 114 * i as i32, 356, 100),
                    &PopoverSpec {
                        id: WidgetId(60 + i as u64),
                        name: &title,
                        pointer: None,
                    },
                    theme,
                    Appearance {
                        reduced_transparency,
                        ..appearance
                    },
                );
                let (header, rows) = inner.split_top(POPOVER_HEADER_HEIGHT, 6);
                draw_popover_header(canvas, header, &title, Some("72%"), theme);
                draw_popover_row(
                    canvas,
                    &mut a11y,
                    Rect(rows.0, rows.1, rows.2, 34),
                    &PopoverRowSpec {
                        id: WidgetId(62 + i as u64),
                        label: &messages.get("shell-sound-settings"),
                        icon: Some(UiIcon::Settings),
                        badge_text: None,
                        badge_active: false,
                        badge_warning: false,
                        trailing_icon: None,
                        trailing_text: None,
                        muted: false,
                        state: ControlState {
                            focused: i == 0,
                            hovered: i == 1,
                            ..ControlState::default()
                        },
                    },
                    theme,
                );
            }

            // Liquid Glass BubbleShape dock context menu cleanly below the popovers
            let mut dock_menu = MenuState::default();
            dock_menu.open_context_at(
                Rect(rx + 150, 396, 54, 16),
                [
                    "shell-dock-show",
                    "shell-dock-new-window",
                    "shell-dock-close-windows",
                ]
                .into_iter()
                .enumerate()
                .map(|(row, key)| MenuItem {
                    id: row as u32,
                    label: messages.get(key),
                    shortcut: None,
                    icon: None,
                    checked: false,
                    disabled: false,
                    separator_before: row == 2,
                })
                .collect(),
                astra_ui::MenuPlacement::Above,
                true,
            );
            dock_menu.highlighted = Some(1);
            draw_dock_menu(
                canvas,
                &mut a11y,
                WidgetId(40),
                &dock_menu,
                theme,
                appearance,
            );

            // Floating macOS group header ("Show Less" + ×) + 2-layer stacked notification card
            draw_notification_group_header(
                canvas,
                &mut a11y,
                Rect(rx, 424, 356, 28),
                "Wi-Fi",
                (WidgetId(29), &collapse, ControlState::default()),
                Some((WidgetId(30), &dismiss, ControlState::default())),
                theme,
                appearance,
            );
            let card = Rect(rx, 458, 356, CARD_H + NOTIFICATION_ACTION_HEIGHT);
            draw_notification_stack_depth(canvas, card, 2, theme, appearance);
            draw_notification_card(
                canvas,
                &mut a11y,
                card,
                &NotificationCardSpec {
                    id: WidgetId(31),
                    app: "Wi-Fi",
                    summary: &summary,
                    body: &body,
                    timestamp: Some("10:18"),
                    icon: Some(UiIcon::Wifi),
                    badge: None,
                    icon_image: None,
                    floating: true,
                    expanded: true,
                    compositor_glass: false,
                    dismiss_label: &dismiss,
                    dismiss_visible: true,
                    colorful_icon: true,
                    trailing_width: 0,
                    dismiss_state: ControlState::default(),
                },
                theme,
                appearance,
            );
            for (index, label) in ["shell-wifi-settings", "shell-wifi-hide"]
                .iter()
                .enumerate()
            {
                draw_button(
                    canvas,
                    &mut a11y,
                    notification_action_bounds(card, 2, index as i32),
                    &ButtonSpec {
                        id: WidgetId(32 + index as u64),
                        label: &messages.get(label),
                        variant: ButtonVariant::Secondary,
                        size: ControlSize::Compact,
                        icon: None,
                        state: ControlState {
                            focused: index == 0,
                            ..ControlState::default()
                        },
                        spinner_tick: 0,
                    },
                    theme,
                    appearance,
                );
            }
        }
        if size.0 >= 1000 && size.1 >= 790 {
            draw_notification_widgets(
                canvas,
                Rect(620, 614, 356, 168),
                &NotificationWidgetsSpec {
                    time: "10:18",
                    date: &astra_i18n::format_date_parts(locale, 2, 8, 12),
                    time_label: &messages.get("shell-notification-local-time"),
                    date_label: &messages.get("shell-notification-today"),
                    year: 2026,
                    month: 12,
                    day: 8,
                    hour: 10,
                    minute: 18,
                    locale,
                    compositor_glass: false,
                },
                theme,
                appearance,
            );
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_animations_tick_and_settle_to_idle() {
        let mut app = CatalogApp::new((1024, 768), ThemeMode::Dark, "en".to_owned(), false, false);
        let _ = render_offscreen(1024, 768, 1, |canvas| {
            let (_a11y, hits) = app.render(canvas);
            *app.hit_areas.borrow_mut() = hits;
        })
        .unwrap();

        let sw = app.hit_areas.borrow().hero_switch.unwrap();
        let action = app.event(Event::Pointer(Pointer::Press, sw.0 + 10, sw.1 + 10));
        assert!(matches!(action, Action::Animate));
        let mut lift_frames = 0;
        while matches!(app.event(Event::Tick(1.0 / 60.0)), Action::Animate) {
            lift_frames += 1;
            assert!(lift_frames < 120, "hero switch lift did not settle");
        }
        assert!(lift_frames > 2);

        let release = app.event(Event::Pointer(Pointer::Release, sw.0 + 10, sw.1 + 10));
        assert!(matches!(release, Action::Animate));
        let mut slide_frames = 0;
        while matches!(app.event(Event::Tick(1.0 / 60.0)), Action::Animate) {
            slide_frames += 1;
            assert!(slide_frames < 120, "hero switch slide did not settle");
        }
        assert!(slide_frames > 2);
        assert!(matches!(app.event(Event::Tick(1.0 / 60.0)), Action::Redraw));

        app.set_reduced_motion(true);
        assert!(matches!(
            app.event(Event::Pointer(Pointer::Move, 395, 104)),
            Action::Redraw
        ));
    }
}
