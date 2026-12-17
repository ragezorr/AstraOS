pub mod anim;
mod canvas;
mod cursor;
mod dock;
#[cfg(feature = "icon-loader")]
mod icon_loader;
mod input;
mod launcher;
mod power;
mod screenshot;
mod session_screen;
mod updates;
pub mod wallpaper;
mod wayland;
pub mod widgets;

pub use anim::{AnimatedValue, SpringValue, ease_out_cubic, lerp, mix_color};
pub use canvas::dock_glass::{DOCK_RIM_STRENGTH, menu_glass_tint};
pub use canvas::{
    AppBadgeKind, AppIconImage, Appearance, Canvas, Color, Face, FrameCache, GlassStyle, Metrics,
    OffscreenSurface, Rect, ShadowLevel, Theme, ThemeMode, ToolbarIcon, UiIcon, WindowSidebar,
    render_offscreen, save_png_bgra, save_png_rgba,
};
pub use cursor::{CursorShape, CursorSprite};
pub use dock::{
    DOCK_BOUNCE_FALL_MS, DOCK_BOUNCE_RISE_MS, DOCK_BOUNCE_TOTAL_MS, DOCK_HEIGHT, DOCK_ICON_DEFAULT,
    DOCK_ICON_MAX, DOCK_ICON_MIN, DOCK_MARGIN, DOCK_SURFACE_HEIGHT, DockConfig, DockIndicator,
    DockItem, DockLayout, DockMagnification, DockMagnifier, DockMetrics, DockMotion, DockPosition,
    DockStyle, dock_bounce_lift, draw_dock, draw_dock_with_config, draw_dock_with_motion,
};
#[cfg(feature = "icon-loader")]
pub use icon_loader::{
    astraos_brand_icon, load_desktop_icon, load_desktop_icon_with_theme_path, load_icon_from_path,
    load_png_image, load_svg_icon_bytes, resolve_icon_path, save_rgba_png,
};
pub use input::{InputConfig, XKB_TOGGLE_OPTIONS, sanitize_xkb_toggle};
pub use launcher::{
    LauncherCategory, LauncherCategoryChip, LauncherDir, LauncherItem, LauncherLayout,
    LauncherMetrics, LauncherSort, LauncherSpec, LauncherView, classify_app_category,
    draw_launcher, move_launcher_selection,
};
pub use power::{LidCloseAction, PowerConfig};
pub use screenshot::{
    SCREENSHOT_THUMBNAIL_RADIUS, SCREENSHOT_TOOLBAR_RADIUS, ScreenshotHandle, ScreenshotMode,
    ScreenshotThumbnailHits, ScreenshotThumbnailSpec, ScreenshotToolbarHits, ScreenshotToolbarSpec,
    draw_screenshot_countdown, draw_screenshot_full_highlight, draw_screenshot_selection,
    draw_screenshot_thumbnail, draw_screenshot_toolbar, draw_screenshot_window_highlight,
    screenshot_handle_at, screenshot_toolbar_bounds,
};
pub use session_screen::{
    SessionAccount, SessionClock, SessionScreenHits, SessionScreenSpec, draw_session_screen,
    session_ids,
};
pub use updates::{
    PackageUpdate, UpdateCache, UpdateCheckResult, UpdatesConfig, check_system_updates,
    classify_updates, is_reboot_package, now_epoch_secs, parse_checkupdates_lines, parse_repo_map,
    update_signature,
};
pub use smithay_client_toolkit::seat::keyboard::{KeyEvent, Keysym, Modifiers};
pub use wayland::{
    Anchor, KeyboardInteractivity, Layer, LayerOptions, LayerPlacement, WindowOptions, run,
    run_layer, run_lock,
};
pub use widgets::{
    A11yNode, A11yTree, AlertKind, ButtonSpec, ButtonVariant, CcCircleSpec, CenterTileSpec,
    ControlSize, ControlState, DialogLayout, DialogSpec, DockMenuArrow, DockMenuArrowEdge,
    DockMenuLayout, FocusManager, MenuItem, MenuPlacement, MenuState, ModalLayout, ModalSpec,
    NOTIFICATION_ACTION_HEIGHT, NOTIFICATION_CARD_RADIUS, NOTIFICATION_WIDGET_RADIUS,
    NotificationCardSpec, NotificationHeaderSpec, NotificationWidgetsSpec, PANEL_HEIGHT,
    PANEL_POPOVER_MARGIN, PANEL_POPOVER_TOP, POPOVER_HEADER_HEIGHT, POPOVER_PADDING,
    POPOVER_RADIUS, PanelItemSpec, PanelStyle, PathBarItem, PillSliderSpec, PopoverRowSpec,
    PopoverSpec, ProgressSpec, Role, SSD_TITLEBAR_HEIGHT, ScrollState, SearchFieldSpec,
    SegmentedSpec, SelectSpec, SheetSpec, SidebarGroup, SidebarItem, SidebarLayout, SidebarSpec,
    SidebarStyle, SliderSpec, SsdTitlebarSpec, StepItem, StepState, TabBarLayout, TabBarSpec,
    TabItem, TextFieldSpec, TextInputState, TextKeyResult, ThemeChoiceSpec, ToggleSpec,
    ToolbarItemSpec, WallpaperTileSpec, WidgetId, WindowControlsLayout, WindowControlsSpec,
    draw_alert, draw_button, draw_cc_card, draw_cc_circle_button, draw_cc_pill_tile,
    draw_cc_surface, draw_cc_surface_glass, draw_center_tile, draw_checkbox, draw_compact_steps,
    draw_dialog, draw_dock_menu, draw_dock_menu_with_glass, draw_glass_preview, draw_lock_clock,
    draw_menu, draw_modal, draw_named_icon_button, draw_notification_card,
    draw_notification_group_header, draw_notification_header, draw_notification_stack,
    draw_notification_stack_depth, draw_notification_surface, draw_notification_surface_glass,
    draw_notification_widgets, draw_panel_item, draw_panel_menu, draw_panel_menu_with_glass,
    draw_path_bar, draw_pill_slider, draw_popover, draw_popover_divider, draw_popover_glass,
    draw_popover_header, draw_popover_row, draw_popover_section, draw_popover_switch,
    draw_preference_group, draw_preference_heading, draw_progress, draw_radio, draw_scroll_edge,
    draw_scrollbar, draw_search_field, draw_segmented_control, draw_select, draw_settings_card,
    draw_settings_divider, draw_sheet, draw_sidebar, draw_slider, draw_ssd_titlebar,
    draw_step_sidebar, draw_switch, draw_switch_row, draw_tab_bar, draw_text_field,
    draw_theme_choice, draw_toolbar_group, draw_toolbar_title, draw_tooltip, draw_wallpaper_tile,
    draw_window_controls, menu_bounds, notification_action_bounds,
    notification_clear_bounds, notification_dismiss_bounds, notification_widget_rects,
    panel_item_plate_rect, panel_item_width, panel_item_width_ex, panel_item_width_full,
    panel_item_width_with_image, pill_slider_track,
    pill_slider_value_from_x, slider_key_step, slider_value_from_x, ssd_controls_layout,
};

type Error = Box<dyn std::error::Error>;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointer {
    Move,
    Press,
    Release,
    SecondaryPress,
    SecondaryRelease,
    Leave,
    Scroll(f64),
}

pub enum Event<M> {
    Resize(i32, i32),
    Focus(bool),
    Key(KeyEvent, Modifiers),
    Pointer(Pointer, i32, i32),
    Paste(String),
    AppearanceChanged(Appearance),
    Message(M),
    Tick(f32),
}

#[derive(Default)]
pub enum Action {
    #[default]
    Redraw,
    Animate,
    Ignore,
    Close,
    Minimize,
    ToggleMaximize,
    Move,
    Copy(String),
    Paste,
}

pub trait App {
    type Message: Send + 'static;

    fn event(&mut self, event: Event<Self::Message>) -> Action;
    fn draw(&self, canvas: &mut Canvas<'_>);

    fn input_region(&self) -> Option<Rect> {
        None
    }

    fn layer_exclusive_zone(&self) -> Option<i32> {
        None
    }

    fn layer_placement(&self) -> Option<LayerPlacement> {
        None
    }

    fn cursor(&self) -> CursorShape {
        CursorShape::Default
    }

    fn wants_animation(&self) -> bool {
        false
    }
}

pub use smithay_client_toolkit::reexports::calloop::channel;
