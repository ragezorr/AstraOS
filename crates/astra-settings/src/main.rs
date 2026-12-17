mod appearance_page;
mod backend;
mod bluetooth_backend;
mod bluetooth_page;
mod input_page;
mod menubar_page;
mod power_backend;
mod power_page;
mod updates_page;
mod wallpaper_page;

use std::{cell::RefCell, path::PathBuf, process::ExitCode};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, AlertKind, App, Appearance, ButtonSpec, ButtonVariant, Canvas, Color,
    ControlSize, ControlState, DOCK_ICON_MAX, DOCK_ICON_MIN, DockConfig, DockPosition, DockStyle,
    Event, Face, InputConfig, KeyEvent, Keysym, MenuItem, MenuState, Metrics, Modifiers, Pointer,
    PowerConfig, Rect, ScrollState, SearchFieldSpec, SegmentedSpec, SelectSpec, SidebarGroup,
    SidebarItem, SidebarSpec, SidebarStyle, SliderSpec, SpringValue, TextInputState, TextKeyResult,
    Theme, ThemeMode, ToggleSpec, ToolbarItemSpec, UiIcon, UpdateCache, UpdateCheckResult,
    UpdatesConfig, WidgetId, WindowControlsSpec, WindowOptions, WindowSidebar, XKB_TOGGLE_OPTIONS,
    channel, check_system_updates, draw_alert, draw_button, draw_menu, draw_preference_group, draw_preference_heading,
    draw_scrollbar, draw_search_field, draw_segmented_control, draw_select, draw_settings_divider,
    draw_sidebar, draw_slider, draw_switch_row, draw_toolbar_group, draw_window_controls,
    render_offscreen, slider_key_step, slider_value_from_x,
};
use backend::{
    AudioDevice, AudioState, NetworkState, OutputInfo, SessionLocaleConfig,
    load_session_locale_from, probe_audio, probe_network, probe_output, save_session_locale_to,
    send_ctl, session_env_path, set_audio_mute, set_audio_volume, set_default_audio_device,
    set_mic_mute, set_mic_volume, set_wifi_radio, toggle_device_connection,
};

use wallpaper_page::{
    Change as WallpaperChange, LoadedState as WallpaperLoadedState, PageHits as WallpaperHits,
    PageView as WallpaperView, PreviewState, WallpaperPage,
};

const HEADER: i32 = 54;
const WIDTH: i32 = 840;
const HEIGHT: i32 = 642;
const CONTENT_PADDING: i32 = 20;
const DOCK_HEIGHT: i32 = 534;
const LANGUAGE_HEIGHT: i32 = 240;
const DISPLAY_HEIGHT: i32 = 240;
const SOUND_HEIGHT: i32 = 552;
const NETWORK_STATUS_HEIGHT: i32 = 112;
const DEVICES_TOP: i32 = 154;
const DEVICE_ROW: i32 = 42;

const LANGUAGES: [(&str, &str, &str); 3] = [
    ("en", "en_US.UTF-8", "English"),
    ("uk", "uk_UA.UTF-8", "Українська"),
    ("ru", "ru_RU.UTF-8", "Русский"),
];

const LAYOUTS: [(&str, &str); 3] = [
    ("us", "English (US)"),
    ("us,ua", "Українська (UA + US)"),
    ("us,ru", "Русский (RU + US)"),
];

const ROTATIONS: [&str; 4] = ["normal", "90", "180", "270"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Section {
    Appearance,
    Wallpaper,
    Dock,
    MenuBar,
    Language,
    Display,
    Network,
    Bluetooth,
    Sound,
    Input,
    Power,
    Updates,
}

impl Section {
    const ALL: [Self; 12] = [
        Self::Appearance,
        Self::Wallpaper,
        Self::Dock,
        Self::MenuBar,
        Self::Display,
        Self::Network,
        Self::Bluetooth,
        Self::Sound,
        Self::Input,
        Self::Power,
        Self::Language,
        Self::Updates,
    ];

    fn personalization(self) -> bool {
        matches!(
            self,
            Self::Appearance | Self::Wallpaper | Self::Dock | Self::MenuBar
        )
    }

    fn id(self) -> WidgetId {
        WidgetId(100 + self as u64)
    }

    fn label_key(self) -> &'static str {
        match self {
            Self::Appearance => "settings-nav-appearance",
            Self::Wallpaper => "settings-nav-wallpaper",
            Self::Dock => "settings-nav-dock",
            Self::MenuBar => "settings-nav-menubar",
            Self::Language => "settings-nav-language",
            Self::Display => "settings-nav-display",
            Self::Network => "settings-nav-network",
            Self::Bluetooth => "settings-nav-bluetooth",
            Self::Sound => "settings-nav-sound",
            Self::Input => "settings-nav-input",
            Self::Power => "settings-nav-power",
            Self::Updates => "settings-nav-updates",
        }
    }

    fn icon(self) -> UiIcon {
        match self {
            Self::Appearance => UiIcon::Palette,
            Self::Wallpaper => UiIcon::Image,
            Self::Dock => UiIcon::Dock,
            Self::MenuBar => UiIcon::ControlCenter,
            Self::Language => UiIcon::Globe,
            Self::Display => UiIcon::Display,
            Self::Network => UiIcon::Wifi,
            Self::Bluetooth => UiIcon::Bluetooth,
            Self::Sound => UiIcon::Volume,
            Self::Input => UiIcon::Keyboard,
            Self::Power => UiIcon::Power,
            Self::Updates => UiIcon::Download,
        }
    }

    fn icon_color(self) -> Color {
        match self {
            Self::Appearance => Color(128, 92, 255),
            Self::Wallpaper => Color(25, 157, 122),
            Self::Dock => Color(46, 128, 255),
            Self::MenuBar => Color(98, 118, 146),
            Self::Language => Color(0, 136, 255),
            Self::Display => Color(30, 178, 214),
            Self::Network => Color(10, 132, 255),
            Self::Bluetooth => Color(10, 132, 255),
            Self::Sound => Color(255, 69, 96),
            Self::Input => Color(98, 118, 146),
            Self::Power => Color(52, 199, 89),
            Self::Updates => Color(48, 176, 199),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenMenu {
    None,
    Language,
    Layout,
    PowerScreenOff,
    PowerAutoLock,
    PowerSuspend,
    PowerLid,
    AudioOutput,
    AudioInput,
    InputLayout,
    InputToggle,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum AppearanceField {
    Light,
    Dark,
    GlassIntensity,
    WindowButtons,
    Motion,
    Transparency,
}

impl AppearanceField {
    const ALL: [Self; 6] = [
        Self::Light,
        Self::Dark,
        Self::GlassIntensity,
        Self::WindowButtons,
        Self::Motion,
        Self::Transparency,
    ];

    fn id(self) -> WidgetId {
        WidgetId(200 + self as u64)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MenuBarField {
    Background,
    BatteryPercentage,
    Sound,
    Input,
}

impl MenuBarField {
    const ALL: [Self; 4] = [
        Self::Background,
        Self::BatteryPercentage,
        Self::Sound,
        Self::Input,
    ];

    fn id(self) -> WidgetId {
        WidgetId(240 + self as u64)
    }
}

#[derive(Default, Clone)]
struct SettingsHits {
    sidebar_items: Vec<(WidgetId, Rect)>,
    search_field: Rect,
    close_btn: Rect,
    minimize_btn: Option<Rect>,
    maximize_btn: Option<Rect>,
    history_buttons: Vec<(WidgetId, Rect)>,
    content_viewport: Rect,
    scroll: ScrollState,
    appearance: Vec<(AppearanceField, Rect)>,
    menubar: Vec<(MenuBarField, Rect)>,
    glass_intensity_slider: Option<Rect>,
    wallpaper: WallpaperHits,
    // Dock
    dock_size_slider: Option<Rect>,
    dock_mag_slider: Option<Rect>,
    dock_pos_seg: Option<Rect>,
    dock_style_seg: Option<Rect>,
    dock_autohide_switch: Option<Rect>,
    dock_trash_switch: Option<Rect>,
    dock_indicators_switch: Option<Rect>,
    // Language
    lang_select: Option<Rect>,
    layout_select: Option<Rect>,
    lang_save_btn: Option<Rect>,
    // Display
    scale_seg: Option<Rect>,
    rot_seg: Option<Rect>,
    // Network
    wifi_switch: Option<Rect>,
    net_refresh_btn: Option<Rect>,
    net_device_btns: Vec<(String, bool, Rect)>,
    // Bluetooth
    bluetooth: bluetooth_page::BluetoothHits,
    // Sound
    audio_output_select: Option<Rect>,
    vol_slider: Option<Rect>,
    mute_switch: Option<Rect>,
    audio_input_select: Option<Rect>,
    mic_slider: Option<Rect>,
    mic_mute_switch: Option<Rect>,
    // Power
    input: input_page::InputHits,
    power: power_page::PowerHits,
    // Updates
    updates: updates_page::UpdatesHits,
    // Open dropdown menu
    menu_rows: Vec<Rect>,
}

struct Cli {
    section: Section,
    theme: Option<ThemeMode>,
    glass_intensity: Option<u8>,
    locale: Option<String>,
    snapshot: Option<PathBuf>,
    wallpaper_state: Option<PreviewState>,
    appearance_focus: bool,
}

fn parse_cli() -> Result<Cli, String> {
    let mut cli = Cli {
        section: Section::Appearance,
        theme: None,
        glass_intensity: None,
        locale: None,
        snapshot: None,
        wallpaper_state: None,
        appearance_focus: false,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--section" => {
                let v = args.get(i + 1).ok_or("missing --section value")?;
                cli.section = match v.as_str() {
                    "appearance" => Section::Appearance,
                    "wallpaper" => Section::Wallpaper,
                    "dock" => Section::Dock,
                    "menubar" | "menu-bar" => Section::MenuBar,
                    "language" => Section::Language,
                    "display" => Section::Display,
                    "network" => Section::Network,
                    "bluetooth" => Section::Bluetooth,
                    "sound" => Section::Sound,
                    "input" | "mouse" | "keyboard" => Section::Input,
                    "power" => Section::Power,
                    "updates" => Section::Updates,
                    other => return Err(format!("unknown section: {other}")),
                };
                i += 2;
            }
            "--theme" => {
                let v = args.get(i + 1).ok_or("missing --theme value")?;
                cli.theme = Some(match v.as_str() {
                    "dark" => ThemeMode::Dark,
                    "light" => ThemeMode::Light,
                    other => return Err(format!("unknown theme: {other}")),
                });
                i += 2;
            }
            "--glass-intensity" => {
                let v = args.get(i + 1).ok_or("missing --glass-intensity value")?;
                let parsed: u8 = v
                    .parse()
                    .map_err(|_| format!("invalid --glass-intensity: {v}"))?;
                cli.glass_intensity = Some(parsed.min(100));
                i += 2;
            }
            "--locale" => {
                let v = args.get(i + 1).ok_or("missing --locale value")?;
                cli.locale = Some(v.clone());
                i += 2;
            }
            "--snapshot" => {
                let v = args.get(i + 1).ok_or("missing --snapshot path")?;
                cli.snapshot = Some(PathBuf::from(v));
                i += 2;
            }
            "--wallpaper-state" => {
                let state = args.get(i + 1).ok_or("missing --wallpaper-state value")?;
                cli.wallpaper_state = Some(match state.as_str() {
                    "custom" => PreviewState::Custom,
                    "picker" => PreviewState::Picker,
                    "error" => PreviewState::Error,
                    other => return Err(format!("unknown wallpaper state: {other}")),
                });
                i += 2;
            }
            "--appearance-focus" => {
                cli.appearance_focus = true;
                i += 1;
            }
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if cli.wallpaper_state.is_some()
        && (cli.snapshot.is_none() || cli.section != Section::Wallpaper)
    {
        return Err("--wallpaper-state requires --section wallpaper and --snapshot".to_owned());
    }
    if cli.appearance_focus && (cli.snapshot.is_none() || cli.section != Section::Appearance) {
        return Err("--appearance-focus requires an appearance snapshot".to_owned());
    }
    Ok(cli)
}

fn main() -> ExitCode {
    let cli = match parse_cli() {
        Ok(c) => c,
        Err(err) => {
            eprintln!("astra-settings: {err}");
            return ExitCode::FAILURE;
        }
    };
    let mut appearance = Appearance::current();
    if let Some(m) = cli.theme {
        appearance.mode = m;
    }
    if let Some(intensity) = cli.glass_intensity {
        appearance.glass_intensity = intensity;
    }
    let locale = cli.locale.unwrap_or_else(|| {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
            .unwrap_or_else(|| "en".to_owned())
    });

    let (tx, rx) = channel::channel();
    let mut app = if cli.snapshot.is_some() {
        SettingsApp::new(appearance, &locale)
    } else {
        SettingsApp::new_async(appearance, &locale, tx)
    };
    app.section = cli.section;
    if cli.appearance_focus {
        app.appearance_focus = Some(match appearance.mode {
            ThemeMode::Light => AppearanceField::Light,
            ThemeMode::Dark => AppearanceField::Dark,
        });
    }
    if cli.section == Section::Wallpaper {
        if let Some(state) = cli.wallpaper_state {
            app.wallpaper.set_preview_state(state);
        } else {
            app.wallpaper.finish(WallpaperChange::Load.run());
        }
    }
    if cli.section == Section::Bluetooth && cli.snapshot.is_some() && !app.bluetooth.available {
        app.bluetooth = bluetooth_page::snapshot_mock_state();
        app.bt_anim
            .snap(if app.bluetooth.powered { 1.0 } else { 0.0 });
    }
    if cli.section == Section::Power && cli.snapshot.is_some() {
        let (mock_profiles, mock_battery) = power_page::snapshot_mock();
        if !app.power_profiles.available {
            app.power_profiles = mock_profiles;
            app.power_profile_anim.snap(1.0);
        }
        if !app.battery.present {
            app.battery = mock_battery;
        }
    }
    if cli.section == Section::Sound && cli.snapshot.is_some() && !app.audio.available {
        app.audio = AudioState {
            available: true,
            volume_pct: 72,
            muted: false,
            sink_name: "Built-in Speakers".to_owned(),
            sinks: vec![
                AudioDevice {
                    id: 52,
                    name: "Built-in Speakers".to_owned(),
                    active: true,
                },
                AudioDevice {
                    id: 58,
                    name: "Studio Headphones".to_owned(),
                    active: false,
                },
            ],
            mic_available: true,
            mic_volume_pct: 84,
            mic_muted: false,
            source_name: "Built-in Microphone".to_owned(),
            sources: vec![
                AudioDevice {
                    id: 60,
                    name: "Built-in Microphone".to_owned(),
                    active: true,
                },
                AudioDevice {
                    id: 61,
                    name: "USB Headset Mic".to_owned(),
                    active: false,
                },
            ],
        };
        app.mute_anim.snap(0.0);
        app.mic_mute_anim.snap(0.0);
    }
    if cli.section == Section::Updates && cli.snapshot.is_some() {
        app.updates_cache = updates_page::snapshot_mock_cache();
        app.updates_checking = false;
    }

    if let Some(path) = cli.snapshot {
        let surface = match render_offscreen(WIDTH, HEIGHT, 1, |c| app.draw(c)) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("astra-settings snapshot failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(err) = surface.save_png(&path) {
            eprintln!("astra-settings failed saving {}: {err}", path.display());
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    let title = app.messages.get("settings-title");
    match astra_ui::run(
        WindowOptions {
            title: &title,
            app_id: "org.astraos.Settings",
            size: (WIDTH, HEIGHT),
            minimum: (640, 460),
            fullscreen: false,
        },
        app,
        rx,
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("astra-settings: {err}");
            ExitCode::FAILURE
        }
    }
}

enum SettingsMsg {
    Network(NetworkState),
    Bluetooth(bluetooth_backend::BluetoothAdapterState),
    BluetoothDone(
        Result<(), String>,
        bluetooth_backend::BluetoothAdapterState,
    ),
    Audio(AudioState),
    Power(
        power_backend::PowerProfileState,
        power_backend::BatterySummary,
    ),
    Updates(UpdateCheckResult),
    Output(OutputInfo),
    CommandError(String),
    Wallpaper(std::io::Result<WallpaperLoadedState>),
    PickerPreview(
        PathBuf,
        Option<(astra_ui::wallpaper::WallpaperImage, u32, u32)>,
    ),
}

struct SettingsApp {
    size: (i32, i32),
    window_focused: bool,
    appearance: Appearance,
    theme: Theme,
    messages: Messages,
    tx: Option<channel::Sender<SettingsMsg>>,
    section: Section,
    back: Vec<Section>,
    forward: Vec<Section>,
    scroll_offset: i32,
    sidebar_focused: bool,
    appearance_focus: Option<AppearanceField>,
    menubar_focus: Option<MenuBarField>,
    search: TextInputState,
    search_focused: bool,
    wallpaper: WallpaperPage,

    lang_idx: usize,
    layout_idx: usize,
    dock: DockConfig,
    output: OutputInfo,
    network: NetworkState,
    bluetooth: bluetooth_backend::BluetoothAdapterState,
    bt_busy_path: Option<String>,
    bt_scanning: std::sync::Arc<std::sync::atomic::AtomicBool>,
    power_config: PowerConfig,
    input_config: InputConfig,
    power_profiles: power_backend::PowerProfileState,
    battery: power_backend::BatterySummary,
    updates_config: UpdatesConfig,
    updates_cache: UpdateCache,
    updates_checking: bool,
    audio: AudioState,
    dragging_vol: bool,
    dragging_vol_unmuted: bool,
    dragging_mic_vol: bool,
    dragging_mic_unmuted: bool,
    dragging_pointer_speed: bool,
    dragging_dock_size: bool,
    dragging_dock_mag: bool,
    dragging_glass_intensity: bool,

    motion_anim: SpringValue,
    transp_anim: SpringValue,
    colored_controls_anim: SpringValue,
    menubar_bg_anim: SpringValue,
    battery_pct_anim: SpringValue,
    menubar_sound_anim: SpringValue,
    menubar_input_anim: SpringValue,
    dock_pos_anim: SpringValue,
    dock_style_anim: SpringValue,
    dock_autohide_anim: SpringValue,
    dock_trash_anim: SpringValue,
    dock_indicators_anim: SpringValue,
    wifi_anim: SpringValue,
    bt_anim: SpringValue,
    mute_anim: SpringValue,
    mic_mute_anim: SpringValue,
    power_profile_anim: SpringValue,
    lock_on_suspend_anim: SpringValue,
    tap_click_anim: SpringValue,
    natural_scroll_anim: SpringValue,
    dwt_anim: SpringValue,
    updates_auto_anim: SpringValue,

    banner: Option<(AlertKind, String)>,
    open_menu: OpenMenu,
    menu: MenuState,
    pointer: Option<(i32, i32)>,
    hits: RefCell<SettingsHits>,
}

impl SettingsApp {
    fn new(appearance: Appearance, locale: &str) -> Self {
        let mut app = Self::new_base(appearance, locale, None);
        app.network = probe_network();
        app.bluetooth = bluetooth_backend::probe_bluetooth();
        app.power_profiles = power_backend::probe_power_profiles();
        app.battery = power_backend::probe_battery();
        app.audio = probe_audio();
        app.output = probe_output();
        app.wifi_anim
            .snap(if app.network.wifi_enabled { 1.0 } else { 0.0 });
        app.bt_anim
            .snap(if app.bluetooth.powered { 1.0 } else { 0.0 });
        app.power_profile_anim.snap(
            power_backend::PowerProfile::ALL
                .iter()
                .position(|p| *p == app.power_profiles.active)
                .unwrap_or(1) as f32,
        );
        app.mute_anim.snap(if app.audio.muted { 1.0 } else { 0.0 });
        app.mic_mute_anim
            .snap(if app.audio.mic_muted { 1.0 } else { 0.0 });
        app
    }

    fn new_async(appearance: Appearance, locale: &str, tx: channel::Sender<SettingsMsg>) -> Self {
        let app = Self::new_base(appearance, locale, Some(tx));
        app.probe_all_async();
        app
    }

    fn new_base(
        appearance: Appearance,
        locale: &str,
        tx: Option<channel::Sender<SettingsMsg>>,
    ) -> Self {
        let session_cfg = session_env_path()
            .as_deref()
            .map(load_session_locale_from)
            .unwrap_or_default();
        let short = locale.split(['_', '-', '.']).next().unwrap_or("en");
        let lang_idx = LANGUAGES
            .iter()
            .position(|(code, _, _)| *code == short)
            .or_else(|| {
                LANGUAGES
                    .iter()
                    .position(|(_, full, _)| *full == session_cfg.lang)
            })
            .unwrap_or(0);
        let layout_idx = LAYOUTS
            .iter()
            .position(|(xkb, _)| *xkb == session_cfg.xkb_layout)
            .unwrap_or(0);
        let dock = DockConfig::current();
        let network = NetworkState::default();
        let bluetooth = bluetooth_backend::BluetoothAdapterState::default();
        let power_config = PowerConfig::current();
        let input_config = InputConfig::current();
        let power_profiles = power_backend::PowerProfileState::default();
        let battery = power_backend::BatterySummary::default();
        let updates_config = UpdatesConfig::load();
        let updates_cache = UpdateCache::load();
        let audio = AudioState::default();

        Self {
            size: (WIDTH, HEIGHT),
            window_focused: true,
            theme: Theme::for_settings(appearance.mode),
            appearance,
            messages: Messages::new(LANGUAGES[lang_idx].0),
            tx,
            section: Section::Appearance,
            back: Vec::new(),
            forward: Vec::new(),
            scroll_offset: 0,
            sidebar_focused: false,
            appearance_focus: None,
            menubar_focus: None,
            search: TextInputState::new("", false),
            search_focused: false,
            wallpaper: WallpaperPage::default(),
            lang_idx,
            layout_idx,
            dock,
            output: OutputInfo::default(),
            motion_anim: SpringValue::gentle(if appearance.reduced_motion { 1.0 } else { 0.0 }),
            transp_anim: SpringValue::gentle(if appearance.reduced_transparency {
                1.0
            } else {
                0.0
            }),
            colored_controls_anim: SpringValue::gentle(if appearance.colored_window_controls {
                1.0
            } else {
                0.0
            }),
            menubar_bg_anim: SpringValue::gentle(if appearance.menu_bar_background {
                1.0
            } else {
                0.0
            }),
            battery_pct_anim: SpringValue::gentle(if appearance.show_battery_percentage {
                1.0
            } else {
                0.0
            }),
            menubar_sound_anim: SpringValue::gentle(if appearance.show_menu_bar_sound {
                1.0
            } else {
                0.0
            }),
            menubar_input_anim: SpringValue::gentle(if appearance.show_menu_bar_input {
                1.0
            } else {
                0.0
            }),
            dock_pos_anim: SpringValue::snappy(dock_pos_index(dock.position) as f32),
            dock_style_anim: SpringValue::snappy(
                usize::from(dock.style == DockStyle::Docked) as f32
            ),
            dock_autohide_anim: SpringValue::gentle(if dock.auto_hide { 1.0 } else { 0.0 }),
            dock_trash_anim: SpringValue::gentle(if dock.show_trash { 1.0 } else { 0.0 }),
            dock_indicators_anim: SpringValue::gentle(if dock.show_indicators { 1.0 } else { 0.0 }),
            wifi_anim: SpringValue::gentle(0.0),
            bt_anim: SpringValue::gentle(0.0),
            mute_anim: SpringValue::gentle(0.0),
            mic_mute_anim: SpringValue::gentle(0.0),
            power_profile_anim: SpringValue::snappy(1.0),
            lock_on_suspend_anim: SpringValue::gentle(if power_config.lock_on_suspend {
                1.0
            } else {
                0.0
            }),
            tap_click_anim: SpringValue::gentle(if input_config.tap_to_click { 1.0 } else { 0.0 }),
            natural_scroll_anim: SpringValue::gentle(if input_config.natural_scroll {
                1.0
            } else {
                0.0
            }),
            dwt_anim: SpringValue::gentle(if input_config.disable_while_typing {
                1.0
            } else {
                0.0
            }),
            updates_auto_anim: SpringValue::gentle(if updates_config.auto_check {
                1.0
            } else {
                0.0
            }),
            network,
            bluetooth,
            bt_busy_path: None,
            bt_scanning: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            power_config,
            input_config,
            power_profiles,
            battery,
            updates_config,
            updates_cache,
            updates_checking: false,
            audio,
            dragging_vol: false,
            dragging_vol_unmuted: false,
            dragging_mic_vol: false,
            dragging_mic_unmuted: false,
            dragging_pointer_speed: false,
            dragging_dock_size: false,
            dragging_dock_mag: false,
            dragging_glass_intensity: false,
            banner: None,
            open_menu: OpenMenu::None,
            menu: MenuState::default(),
            pointer: None,
            hits: RefCell::new(SettingsHits::default()),
        }
    }

    fn select_section(&mut self, section: Section) {
        if self.section != section {
            self.back.push(self.section);
            self.forward.clear();
        }
        self.search.set_text("");
        self.search_focused = false;
        self.show_section(section);
    }

    fn go_history(&mut self, backward: bool) -> Action {
        let (from, to) = if backward {
            (&mut self.back, &mut self.forward)
        } else {
            (&mut self.forward, &mut self.back)
        };
        let Some(section) = from.pop() else {
            return Action::Ignore;
        };
        to.push(self.section);
        self.search_focused = false;
        self.search.set_text("");
        self.show_section(section);
        Action::Redraw
    }

    fn show_section(&mut self, section: Section) {
        if self.section != section {
            if self.section == Section::Bluetooth {
                self.stop_bluetooth_scan_if_active();
            }
            self.wallpaper.leave();
            self.banner = None;
            self.scroll_offset = 0;
            self.appearance_focus = None;
            self.menubar_focus = None;
            self.section = section;
        }
        match section {
            Section::Wallpaper => {
                let change = self.wallpaper.begin_load();
                self.wallpaper_change(change);
            }
            Section::Dock => {
                self.dock = DockConfig::current();
                self.sync_dock_springs();
            }
            Section::Display => self.refresh_output_async(),
            Section::Network => self.refresh_network_async(),
            Section::Bluetooth => self.refresh_bluetooth_async(),
            Section::Sound => self.refresh_audio_async(),
            Section::Power => self.refresh_power_async(),
            Section::Input => {
                self.input_config = InputConfig::current();
                self.tap_click_anim
                    .snap(if self.input_config.tap_to_click { 1.0 } else { 0.0 });
                self.natural_scroll_anim
                    .snap(if self.input_config.natural_scroll {
                        1.0
                    } else {
                        0.0
                    });
                self.dwt_anim
                    .snap(if self.input_config.disable_while_typing {
                        1.0
                    } else {
                        0.0
                    });
            }
            Section::Updates => {
                if self.tx.is_some()
                    && self
                        .updates_cache
                        .is_stale(astra_ui::now_epoch_secs(), 1)
                {
                    self.refresh_updates_async();
                }
            }
            Section::Appearance | Section::MenuBar | Section::Language => {}
        }
    }

    fn wallpaper_change(&mut self, change: Option<WallpaperChange>) {
        if let Some(change) = change {
            if let Some(tx) = self.tx.clone() {
                std::thread::spawn(move || {
                    let _ = tx.send(SettingsMsg::Wallpaper(change.run()));
                });
            } else {
                self.wallpaper.finish(change.run());
            }
        }
        self.maybe_load_picker_preview();
    }

    fn maybe_load_picker_preview(&mut self) {
        let Some(path) = self.wallpaper.pending_picker_preview() else {
            return;
        };
        let load = |path: &PathBuf| {
            astra_ui::wallpaper::WallpaperImage::load(path)
                .ok()
                .map(|image| {
                    let (w, h) = image.size();
                    (image.thumbnail(), w, h)
                })
        };
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || {
                let preview = load(&path);
                let _ = tx.send(SettingsMsg::PickerPreview(path, preview));
            });
        } else {
            let preview = load(&path);
            self.wallpaper.finish_picker_preview(path, preview);
        }
    }

    fn probe_all_async(&self) {
        let Some(tx) = self.tx.clone() else {
            return;
        };
        std::thread::spawn(move || {
            let tx_net = tx.clone();
            let tx_aud = tx.clone();
            std::thread::scope(|s| {
                s.spawn(move || {
                    let _ = tx_net.send(SettingsMsg::Network(probe_network()));
                });
                let tx_bt = tx.clone();
                s.spawn(move || {
                    let _ = tx_bt.send(SettingsMsg::Bluetooth(bluetooth_backend::probe_bluetooth()));
                });
                s.spawn(move || {
                    let _ = tx_aud.send(SettingsMsg::Audio(probe_audio()));
                });
                let tx_pwr = tx.clone();
                s.spawn(move || {
                    let _ = tx_pwr.send(SettingsMsg::Power(
                        power_backend::probe_power_profiles(),
                        power_backend::probe_battery(),
                    ));
                });
                let _ = tx.send(SettingsMsg::Output(probe_output()));
            });
        });
    }

    fn refresh_power_async(&mut self) {
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || {
                let _ = tx.send(SettingsMsg::Power(
                    power_backend::probe_power_profiles(),
                    power_backend::probe_battery(),
                ));
            });
        } else {
            self.power_profiles = power_backend::probe_power_profiles();
            self.battery = power_backend::probe_battery();
            self.power_profile_anim.snap(
                power_backend::PowerProfile::ALL
                    .iter()
                    .position(|p| *p == self.power_profiles.active)
                    .unwrap_or(1) as f32,
            );
        }
    }

    fn save_power(&mut self) {
        match self.power_config.save_user() {
            Ok(()) => {
                self.banner = None;
                send_ctl("reload-power");
            }
            Err(err) => {
                let msg = self
                    .messages
                    .get_with_args("settings-err-command", &[("detail", &err.to_string())]);
                self.banner = Some((AlertKind::Error, msg));
            }
        }
    }

    fn save_input(&mut self, update_xkb: bool) {
        match self.input_config.save_user() {
            Ok(()) => {
                self.banner = None;
                if update_xkb {
                    let (_, full_lang, _) = LANGUAGES[self.lang_idx];
                    let (xkb, _) = LAYOUTS[self.layout_idx];
                    if let Some(path) = session_env_path() {
                        let cfg = SessionLocaleConfig {
                            lang: full_lang.to_owned(),
                            xkb_layout: xkb.to_owned(),
                            xkb_options: self.input_config.xkb_toggle.clone(),
                        };
                        let _ = save_session_locale_to(&path, &cfg);
                    }
                    send_ctl("reload-input");
                    send_ctl(&format!("set-xkb {xkb}"));
                } else {
                    send_ctl("reload-input");
                }
            }
            Err(err) => {
                let msg = self
                    .messages
                    .get_with_args("settings-err-command", &[("detail", &err.to_string())]);
                self.banner = Some((AlertKind::Error, msg));
            }
        }
    }

    fn refresh_updates_async(&mut self) {
        if self.updates_checking {
            return;
        }
        if let Some(tx) = self.tx.clone() {
            self.updates_checking = true;
            std::thread::spawn(move || {
                let res = check_system_updates();
                let mut cache = UpdateCache::load();
                cache.result = res.clone();
                let _ = cache.save();
                let _ = tx.send(SettingsMsg::Updates(res));
            });
        } else {
            let res = check_system_updates();
            self.updates_cache.result = res;
        }
    }

    fn install_updates(&mut self) {
        let done_msg = self.messages.get("settings-updates-terminal-done");
        let spawn = std::process::Command::new("astra-terminal")
            .args([
                "-e",
                "/bin/sh",
                "-c",
                "sudo pacman -Syu; printf '\\n%s\\n' \"$1\"; read -r _",
                "astra-update",
                &done_msg,
            ])
            .spawn();
        if let Err(err) = spawn {
            let msg = self
                .messages
                .get_with_args("settings-err-command", &[("detail", &err.to_string())]);
            self.banner = Some((AlertKind::Error, msg));
        }
    }

    fn refresh_bluetooth_async(&mut self) {
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || {
                let _ = tx.send(SettingsMsg::Bluetooth(bluetooth_backend::probe_bluetooth()));
            });
        } else {
            self.bluetooth = bluetooth_backend::probe_bluetooth();
            self.bt_anim
                .snap(if self.bluetooth.powered { 1.0 } else { 0.0 });
        }
    }

    fn stop_bluetooth_scan_if_active(&mut self) {
        use std::sync::atomic::Ordering;
        let was_scanning = self.bt_scanning.swap(false, Ordering::SeqCst);
        if (was_scanning || self.bluetooth.discovering) && !self.bluetooth.adapter_path.is_empty() {
            self.bluetooth.discovering = false;
            let adapter = self.bluetooth.adapter_path.clone();
            if let Some(tx) = self.tx.clone() {
                std::thread::spawn(move || {
                    let _ = bluetooth_backend::set_discovery(&adapter, false);
                    let _ = tx.send(SettingsMsg::Bluetooth(bluetooth_backend::probe_bluetooth()));
                });
            } else {
                let _ = bluetooth_backend::set_discovery(&adapter, false);
            }
        }
    }

    fn start_bluetooth_poll_while_scanning(&self) {
        use std::sync::atomic::Ordering;
        if self.bt_scanning.swap(true, Ordering::SeqCst) {
            return;
        }
        let Some(tx) = self.tx.clone() else {
            self.bt_scanning.store(false, Ordering::SeqCst);
            return;
        };
        let active = self.bt_scanning.clone();
        std::thread::spawn(move || {
            for _ in 0..30 {
                std::thread::sleep(std::time::Duration::from_secs(2));
                if !active.load(Ordering::SeqCst) {
                    break;
                }
                let state = bluetooth_backend::probe_bluetooth();
                let still_scanning = state.powered && state.discovering;
                if tx.send(SettingsMsg::Bluetooth(state)).is_err() || !still_scanning {
                    active.store(false, Ordering::SeqCst);
                    break;
                }
            }
            active.store(false, Ordering::SeqCst);
        });
    }

    fn refresh_network_async(&mut self) {
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || {
                let _ = tx.send(SettingsMsg::Network(probe_network()));
            });
        } else {
            self.network = probe_network();
            self.wifi_anim
                .snap(if self.network.wifi_enabled { 1.0 } else { 0.0 });
        }
    }

    fn refresh_audio_async(&mut self) {
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || {
                let _ = tx.send(SettingsMsg::Audio(probe_audio()));
            });
        } else {
            self.audio = probe_audio();
            self.mute_anim
                .snap(if self.audio.muted { 1.0 } else { 0.0 });
            self.mic_mute_anim
                .snap(if self.audio.mic_muted { 1.0 } else { 0.0 });
        }
    }

    fn refresh_output_async(&mut self) {
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || {
                let _ = tx.send(SettingsMsg::Output(probe_output()));
            });
        } else {
            self.output = probe_output();
        }
    }

    fn apply_volume_async(&self, pct: u8, unmute: bool) {
        let available = self.audio.available;
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || {
                if unmute {
                    let _ = set_audio_mute(false);
                }
                if let Err(err) = set_audio_volume(pct)
                    && available
                {
                    let _ = tx.send(SettingsMsg::CommandError(err));
                }
            });
        } else {
            if unmute {
                let _ = set_audio_mute(false);
            }
            let _ = set_audio_volume(pct);
        }
    }

    fn select_audio_device_async(&self, id: u32) {
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || {
                if let Err(err) = set_default_audio_device(id) {
                    let _ = tx.send(SettingsMsg::CommandError(err));
                } else {
                    let _ = tx.send(SettingsMsg::Audio(probe_audio()));
                }
            });
        } else {
            let _ = set_default_audio_device(id);
        }
    }

    fn apply_mic_volume_async(&self, pct: u8, unmute: bool) {
        let available = self.audio.mic_available;
        if let Some(tx) = self.tx.clone() {
            std::thread::spawn(move || {
                if unmute {
                    let _ = set_mic_mute(false);
                }
                if let Err(err) = set_mic_volume(pct)
                    && available
                {
                    let _ = tx.send(SettingsMsg::CommandError(err));
                }
            });
        } else {
            if unmute {
                let _ = set_mic_mute(false);
            }
            let _ = set_mic_volume(pct);
        }
    }

    fn has_active_animations(&self) -> bool {
        self.menu.is_animating()
            || self.motion_anim.is_active()
            || self.transp_anim.is_active()
            || self.colored_controls_anim.is_active()
            || self.menubar_bg_anim.is_active()
            || self.battery_pct_anim.is_active()
            || self.menubar_sound_anim.is_active()
            || self.menubar_input_anim.is_active()
            || self.dock_pos_anim.is_active()
            || self.dock_style_anim.is_active()
            || self.dock_autohide_anim.is_active()
            || self.dock_trash_anim.is_active()
            || self.dock_indicators_anim.is_active()
            || self.wifi_anim.is_active()
            || self.bt_anim.is_active()
            || self.mute_anim.is_active()
            || self.mic_mute_anim.is_active()
            || self.power_profile_anim.is_active()
            || self.lock_on_suspend_anim.is_active()
            || self.tap_click_anim.is_active()
            || self.natural_scroll_anim.is_active()
            || self.dwt_anim.is_active()
            || self.updates_auto_anim.is_active()
    }

    fn action_for_state(&self) -> Action {
        if self.has_active_animations() {
            Action::Animate
        } else {
            Action::Redraw
        }
    }

    fn filtered_sections(&self) -> Vec<Section> {
        let q = self.search.text().trim().to_lowercase();
        if q.is_empty() {
            return Section::ALL.to_vec();
        }
        Section::ALL
            .into_iter()
            .filter(|sec| {
                self.messages
                    .get(sec.label_key())
                    .to_lowercase()
                    .contains(&q)
            })
            .collect()
    }

    fn activate_appearance(&mut self, field: AppearanceField) -> Action {
        match field {
            AppearanceField::Light | AppearanceField::Dark => {
                let mode = if field == AppearanceField::Dark {
                    ThemeMode::Dark
                } else {
                    ThemeMode::Light
                };
                if self.appearance.mode == mode {
                    return Action::Redraw;
                }
                self.appearance.mode = mode;
            }
            AppearanceField::GlassIntensity => return Action::Redraw,
            AppearanceField::WindowButtons => {
                self.appearance.colored_window_controls = !self.appearance.colored_window_controls;
                self.colored_controls_anim.set_target(
                    f32::from(u8::from(self.appearance.colored_window_controls)),
                    self.appearance.reduced_motion,
                );
            }
            AppearanceField::Motion => {
                self.appearance.reduced_motion = !self.appearance.reduced_motion;
                self.motion_anim.set_target(
                    f32::from(u8::from(self.appearance.reduced_motion)),
                    self.appearance.reduced_motion,
                );
            }
            AppearanceField::Transparency => {
                self.appearance.reduced_transparency = !self.appearance.reduced_transparency;
                self.transp_anim.set_target(
                    f32::from(u8::from(self.appearance.reduced_transparency)),
                    self.appearance.reduced_motion,
                );
            }
        }
        self.save_appearance();
        self.action_for_state()
    }

    fn activate_menubar(&mut self, field: MenuBarField) -> Action {
        match field {
            MenuBarField::Background => {
                self.appearance.menu_bar_background = !self.appearance.menu_bar_background;
                self.menubar_bg_anim.set_target(
                    f32::from(u8::from(self.appearance.menu_bar_background)),
                    self.appearance.reduced_motion,
                );
            }
            MenuBarField::BatteryPercentage => {
                self.appearance.show_battery_percentage = !self.appearance.show_battery_percentage;
                self.battery_pct_anim.set_target(
                    f32::from(u8::from(self.appearance.show_battery_percentage)),
                    self.appearance.reduced_motion,
                );
            }
            MenuBarField::Sound => {
                self.appearance.show_menu_bar_sound = !self.appearance.show_menu_bar_sound;
                self.menubar_sound_anim.set_target(
                    f32::from(u8::from(self.appearance.show_menu_bar_sound)),
                    self.appearance.reduced_motion,
                );
            }
            MenuBarField::Input => {
                self.appearance.show_menu_bar_input = !self.appearance.show_menu_bar_input;
                self.menubar_input_anim.set_target(
                    f32::from(u8::from(self.appearance.show_menu_bar_input)),
                    self.appearance.reduced_motion,
                );
            }
        }
        self.save_appearance();
        self.action_for_state()
    }

    fn network_devices_height(&self) -> i32 {
        16 + DEVICE_ROW * self.network.devices.len().max(1) as i32
    }

    fn content_height(&self) -> i32 {
        let page = match self.section {
            Section::Appearance => appearance_page::HEIGHT,
            Section::Wallpaper => {
                let sidebar_w = (self.size.0 / 4 + 12).clamp(192, 252);
                let main_w = (self.size.0 - sidebar_w - 1 - 2 * CONTENT_PADDING).max(200);
                self.wallpaper.content_height(main_w)
            }
            Section::Dock => DOCK_HEIGHT,
            Section::MenuBar => menubar_page::HEIGHT,
            Section::Language => LANGUAGE_HEIGHT,
            Section::Display => DISPLAY_HEIGHT,
            Section::Network if self.network.available => {
                DEVICES_TOP + self.network_devices_height()
            }
            Section::Network => 44,
            Section::Bluetooth => bluetooth_page::content_height(&self.bluetooth),
            Section::Sound => SOUND_HEIGHT + if self.audio.available { 0 } else { 56 },
            Section::Input => input_page::HEIGHT,
            Section::Power => power_page::HEIGHT,
            Section::Updates => updates_page::content_height(&self.updates_cache.result),
        };
        2 * CONTENT_PADDING + page + if self.banner.is_some() { 54 } else { 0 }
    }

    fn scroll_content(&mut self, delta: i32) -> Action {
        let mut scroll = self.hits.borrow().scroll;
        if scroll.scroll_by(delta) {
            self.scroll_offset = scroll.offset;
            Action::Redraw
        } else {
            Action::Ignore
        }
    }

    fn save_appearance(&mut self) {
        self.theme = Theme::for_settings(self.appearance.mode);
        match self.appearance.save_user() {
            Ok(()) => self.banner = None,
            Err(err) => {
                let msg = self
                    .messages
                    .get_with_args("settings-err-command", &[("detail", &err.to_string())]);
                self.banner = Some((AlertKind::Error, msg));
            }
        }
    }

    fn save_dock(&mut self) {
        match self.dock.save_user() {
            Ok(()) => {
                self.banner = Some((AlertKind::Success, self.messages.get("settings-dock-saved")));
            }
            Err(err) => {
                let msg = self
                    .messages
                    .get_with_args("settings-err-command", &[("detail", &err.to_string())]);
                self.banner = Some((AlertKind::Error, msg));
            }
        }
    }

    fn sync_dock_springs(&mut self) {
        self.dock_pos_anim
            .snap(dock_pos_index(self.dock.position) as f32);
        self.dock_style_anim
            .snap(usize::from(self.dock.style == DockStyle::Docked) as f32);
        self.dock_autohide_anim
            .snap(if self.dock.auto_hide { 1.0 } else { 0.0 });
        self.dock_trash_anim
            .snap(if self.dock.show_trash { 1.0 } else { 0.0 });
        self.dock_indicators_anim
            .snap(if self.dock.show_indicators { 1.0 } else { 0.0 });
    }

    fn save_language_and_layout(&mut self) {
        let (code, full_lang, _) = LANGUAGES[self.lang_idx];
        let (xkb, _) = LAYOUTS[self.layout_idx];
        self.messages = Messages::new(code);
        send_ctl(&format!("set-xkb {xkb}"));
        if let Some(path) = session_env_path() {
            let cfg = SessionLocaleConfig {
                lang: full_lang.to_owned(),
                xkb_layout: xkb.to_owned(),
                xkb_options: self.input_config.xkb_toggle.clone(),
            };
            match save_session_locale_to(&path, &cfg) {
                Ok(()) => {
                    self.banner = Some((
                        AlertKind::Success,
                        self.messages.get("settings-lang-relogin"),
                    ));
                }
                Err(err) => {
                    let msg = self
                        .messages
                        .get_with_args("settings-err-command", &[("detail", &err.to_string())]);
                    self.banner = Some((AlertKind::Error, msg));
                }
            }
        }
    }

    fn open_dropdown(&mut self, which: OpenMenu, anchor: Rect) {
        self.open_menu = which;
        let items: Vec<MenuItem> = match which {
            OpenMenu::Language => LANGUAGES
                .iter()
                .enumerate()
                .map(|(i, (_, _, label))| MenuItem {
                    id: i as u32,
                    label: (*label).to_owned(),
                    shortcut: None,
                    icon: None,
                    checked: i == self.lang_idx,
                    disabled: false,
                    separator_before: false,
                })
                .collect(),
            OpenMenu::Layout => LAYOUTS
                .iter()
                .enumerate()
                .map(|(i, (_, label))| MenuItem {
                    id: i as u32,
                    label: (*label).to_owned(),
                    shortcut: None,
                    icon: None,
                    checked: i == self.layout_idx,
                    disabled: false,
                    separator_before: false,
                })
                .collect(),
            OpenMenu::PowerScreenOff => power_page::SCREEN_OFF_SECS
                .iter()
                .enumerate()
                .map(|(i, &secs)| MenuItem {
                    id: i as u32,
                    label: power_page::timeout_label(&self.messages, secs),
                    shortcut: None,
                    icon: None,
                    checked: secs == self.power_config.screen_off_secs,
                    disabled: false,
                    separator_before: false,
                })
                .collect(),
            OpenMenu::PowerAutoLock => power_page::AUTO_LOCK_SECS
                .iter()
                .enumerate()
                .map(|(i, &secs)| MenuItem {
                    id: i as u32,
                    label: power_page::timeout_label(&self.messages, secs),
                    shortcut: None,
                    icon: None,
                    checked: secs == self.power_config.auto_lock_secs,
                    disabled: false,
                    separator_before: false,
                })
                .collect(),
            OpenMenu::PowerSuspend => power_page::SUSPEND_SECS
                .iter()
                .enumerate()
                .map(|(i, &secs)| MenuItem {
                    id: i as u32,
                    label: power_page::timeout_label(&self.messages, secs),
                    shortcut: None,
                    icon: None,
                    checked: secs == self.power_config.suspend_secs,
                    disabled: false,
                    separator_before: false,
                })
                .collect(),
            OpenMenu::PowerLid => power_page::LID_ACTIONS
                .iter()
                .enumerate()
                .map(|(i, &action)| MenuItem {
                    id: i as u32,
                    label: power_page::lid_action_label(&self.messages, action),
                    shortcut: None,
                    icon: None,
                    checked: action == self.power_config.lid_close_action,
                    disabled: false,
                    separator_before: false,
                })
                .collect(),
            OpenMenu::AudioOutput => self
                .audio
                .sinks
                .iter()
                .enumerate()
                .map(|(i, sink)| MenuItem {
                    id: i as u32,
                    label: sink.name.clone(),
                    shortcut: None,
                    icon: None,
                    checked: sink.active,
                    disabled: false,
                    separator_before: false,
                })
                .collect(),
            OpenMenu::AudioInput => self
                .audio
                .sources
                .iter()
                .enumerate()
                .map(|(i, src)| MenuItem {
                    id: i as u32,
                    label: src.name.clone(),
                    shortcut: None,
                    icon: None,
                    checked: src.active,
                    disabled: false,
                    separator_before: false,
                })
                .collect(),
            OpenMenu::InputLayout => LAYOUTS
                .iter()
                .enumerate()
                .map(|(i, (_, label))| MenuItem {
                    id: 520 + i as u32,
                    label: (*label).to_owned(),
                    shortcut: None,
                    icon: None,
                    checked: i == self.layout_idx,
                    disabled: false,
                    separator_before: false,
                })
                .collect(),
            OpenMenu::InputToggle => XKB_TOGGLE_OPTIONS
                .iter()
                .enumerate()
                .map(|(i, opt)| MenuItem {
                    id: 530 + i as u32,
                    label: input_page::toggle_label(&self.messages, opt),
                    shortcut: None,
                    icon: None,
                    checked: self.input_config.xkb_toggle == *opt,
                    disabled: false,
                    separator_before: false,
                })
                .collect(),
            OpenMenu::None => Vec::new(),
        };
        self.menu.open_at(anchor, items);
    }

    fn apply_dropdown(&mut self, idx: usize) {
        match self.open_menu {
            OpenMenu::Language if idx < LANGUAGES.len() => {
                self.lang_idx = idx;
                self.messages = Messages::new(LANGUAGES[idx].0);
            }
            OpenMenu::Layout if idx < LAYOUTS.len() => {
                self.layout_idx = idx;
                send_ctl(&format!("set-xkb {}", LAYOUTS[idx].0));
            }
            OpenMenu::PowerScreenOff if idx < power_page::SCREEN_OFF_SECS.len() => {
                self.power_config.screen_off_secs = power_page::SCREEN_OFF_SECS[idx];
                self.save_power();
            }
            OpenMenu::PowerAutoLock if idx < power_page::AUTO_LOCK_SECS.len() => {
                self.power_config.auto_lock_secs = power_page::AUTO_LOCK_SECS[idx];
                self.save_power();
            }
            OpenMenu::PowerSuspend if idx < power_page::SUSPEND_SECS.len() => {
                self.power_config.suspend_secs = power_page::SUSPEND_SECS[idx];
                self.save_power();
            }
            OpenMenu::PowerLid if idx < power_page::LID_ACTIONS.len() => {
                self.power_config.lid_close_action = power_page::LID_ACTIONS[idx];
                self.save_power();
            }
            OpenMenu::AudioOutput if idx < self.audio.sinks.len() => {
                let id = self.audio.sinks[idx].id;
                let name = self.audio.sinks[idx].name.clone();
                for (i, s) in self.audio.sinks.iter_mut().enumerate() {
                    s.active = i == idx;
                }
                self.audio.sink_name = name;
                self.select_audio_device_async(id);
            }
            OpenMenu::AudioInput if idx < self.audio.sources.len() => {
                let id = self.audio.sources[idx].id;
                let name = self.audio.sources[idx].name.clone();
                for (i, s) in self.audio.sources.iter_mut().enumerate() {
                    s.active = i == idx;
                }
                self.audio.source_name = name;
                self.select_audio_device_async(id);
            }
            OpenMenu::InputLayout if idx < LAYOUTS.len() => {
                self.layout_idx = idx;
                self.save_input(true);
            }
            OpenMenu::InputToggle if idx < XKB_TOGGLE_OPTIONS.len() => {
                self.input_config.xkb_toggle = XKB_TOGGLE_OPTIONS[idx].to_owned();
                self.save_input(true);
            }
            _ => {}
        }
        self.open_menu = OpenMenu::None;
        self.menu.close();
    }

    fn handle_key(&mut self, key: KeyEvent, mods: Modifiers) -> Action {
        if self.menu.is_visible() {
            return match key.keysym {
                Keysym::Escape => {
                    self.open_menu = OpenMenu::None;
                    self.menu.close();
                    Action::Redraw
                }
                Keysym::Up | Keysym::ISO_Left_Tab => {
                    self.menu.move_up();
                    Action::Redraw
                }
                Keysym::Down | Keysym::Tab => {
                    if mods.shift && key.keysym == Keysym::Tab {
                        self.menu.move_up();
                    } else {
                        self.menu.move_down();
                    }
                    Action::Redraw
                }
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    if let Some(idx) = self.menu.highlighted {
                        self.apply_dropdown(idx);
                    }
                    Action::Redraw
                }
                _ => Action::Ignore,
            };
        }

        if mods.alt && matches!(key.keysym, Keysym::Left | Keysym::Right) {
            return self.go_history(key.keysym == Keysym::Left);
        }

        if (mods.ctrl && matches!(key.keysym, Keysym::f | Keysym::F))
            || (!self.search_focused && key.keysym == Keysym::slash)
        {
            self.search_focused = true;
            return Action::Redraw;
        }

        if self.search_focused {
            if key.keysym == Keysym::Escape {
                if !self.search.text().is_empty() {
                    self.search.set_text("");
                }
                self.search_focused = false;
                return Action::Redraw;
            }
            if matches!(key.keysym, Keysym::Return | Keysym::KP_Enter) {
                let matches = self.filtered_sections();
                if let Some(&first) = matches.first() {
                    self.select_section(first);
                }
                self.search_focused = false;
                return Action::Redraw;
            }
            match self.search.handle_key(&key, mods) {
                TextKeyResult::Changed => return Action::Redraw,
                TextKeyResult::CursorMoved => return Action::Redraw,
                TextKeyResult::Copy(Some(text)) => return Action::Copy(text),
                TextKeyResult::RequestPaste => return Action::Paste,
                _ => {}
            }
        }

        if self.section == Section::Wallpaper && !self.search_focused {
            let handled = self
                .wallpaper
                .key(key.keysym, mods.shift, &self.hits.borrow().wallpaper);
            if let Some(change) = handled {
                self.wallpaper_change(change);
                return Action::Redraw;
            }
        }

        if !self.search_focused && matches!(key.keysym, Keysym::Page_Up | Keysym::Page_Down) {
            let page = (self.hits.borrow().content_viewport.3 - 36).max(32);
            return self.scroll_content(if key.keysym == Keysym::Page_Up {
                -page
            } else {
                page
            });
        }

        if self.section == Section::Appearance && !self.search_focused {
            let fields = AppearanceField::ALL;
            match key.keysym {
                Keysym::Tab | Keysym::ISO_Left_Tab => {
                    let backward = mods.shift || key.keysym == Keysym::ISO_Left_Tab;
                    let current = fields
                        .iter()
                        .position(|field| Some(*field) == self.appearance_focus);
                    let next = match (current, backward) {
                        (Some(index), false) => (index + 1) % fields.len(),
                        (Some(index), true) => (index + fields.len() - 1) % fields.len(),
                        (None, false) => 0,
                        (None, true) => fields.len() - 1,
                    };
                    self.appearance_focus = Some(fields[next]);
                    self.sidebar_focused = false;
                    let hits = self.hits.borrow();
                    if let Some((_, rect)) = hits
                        .appearance
                        .iter()
                        .find(|(field, _)| *field == fields[next])
                    {
                        let mut scroll = hits.scroll;
                        let top = rect.1 - hits.content_viewport.1 + scroll.offset;
                        scroll.scroll_to_reveal(top - 4, rect.3 + 8);
                        self.scroll_offset = scroll.offset;
                    }
                    return Action::Redraw;
                }
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    if let Some(field) = self.appearance_focus {
                        return self.activate_appearance(field);
                    }
                }
                Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End
                    if self.appearance_focus == Some(AppearanceField::GlassIntensity)
                        && !self.appearance.reduced_transparency =>
                {
                    let cur = f32::from(self.appearance.glass_intensity.min(100)) / 100.0;
                    if let Some(next) = slider_key_step(cur, key.keysym, 0.05) {
                        let intensity = (next * 100.0).round().clamp(0.0, 100.0) as u8;
                        if intensity != self.appearance.glass_intensity {
                            self.appearance.glass_intensity = intensity;
                            self.save_appearance();
                        }
                        return self.action_for_state();
                    }
                }
                Keysym::Escape if self.appearance_focus.take().is_some() => return Action::Redraw,
                _ => {}
            }
        }

        if self.section == Section::MenuBar && !self.search_focused {
            let fields = MenuBarField::ALL;
            match key.keysym {
                Keysym::Tab | Keysym::ISO_Left_Tab => {
                    let backward = mods.shift || key.keysym == Keysym::ISO_Left_Tab;
                    let current = fields
                        .iter()
                        .position(|field| Some(*field) == self.menubar_focus);
                    let next = match (current, backward) {
                        (Some(index), false) => (index + 1) % fields.len(),
                        (Some(index), true) => (index + fields.len() - 1) % fields.len(),
                        (None, false) => 0,
                        (None, true) => fields.len() - 1,
                    };
                    self.menubar_focus = Some(fields[next]);
                    self.sidebar_focused = false;
                    let hits = self.hits.borrow();
                    if let Some((_, rect)) =
                        hits.menubar.iter().find(|(field, _)| *field == fields[next])
                    {
                        let mut scroll = hits.scroll;
                        let top = rect.1 - hits.content_viewport.1 + scroll.offset;
                        scroll.scroll_to_reveal(top - 4, rect.3 + 8);
                        self.scroll_offset = scroll.offset;
                    }
                    return Action::Redraw;
                }
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    if let Some(field) = self.menubar_focus {
                        return self.activate_menubar(field);
                    }
                }
                Keysym::Escape if self.menubar_focus.take().is_some() => return Action::Redraw,
                _ => {}
            }
        }

        if self.section == Section::Dock
            && matches!(
                key.keysym,
                Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End
            )
        {
            let cur = dock_size_to_norm(self.dock.icon_size);
            let step = 2.0 / f32::from(DOCK_ICON_MAX - DOCK_ICON_MIN);
            if let Some(next) = slider_key_step(cur, key.keysym, step) {
                let px = dock_size_from_norm(next);
                if px != self.dock.icon_size {
                    self.dock.icon_size = px;
                    self.save_dock();
                }
                return self.action_for_state();
            }
        }

        if self.section == Section::Sound
            && matches!(
                key.keysym,
                Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End
            )
        {
            let cur = f32::from(self.audio.volume_pct) / 100.0;
            if let Some(next) = slider_key_step(cur, key.keysym, 0.05) {
                let pct = (next * 100.0).round() as u8;
                let was_muted = self.audio.muted;
                self.audio.volume_pct = pct;
                self.audio.muted = false;
                self.mute_anim
                    .set_target(0.0, self.appearance.reduced_motion);
                self.apply_volume_async(pct, was_muted);
                return self.action_for_state();
            }
        }

        if self.section == Section::Input
            && matches!(
                key.keysym,
                Keysym::Left | Keysym::Right | Keysym::Home | Keysym::End
            )
        {
            let cur = input_page::speed_to_norm(self.input_config.pointer_speed);
            if let Some(next) = slider_key_step(cur, key.keysym, 0.05) {
                let speed = input_page::speed_from_norm(next);
                if (speed - self.input_config.pointer_speed).abs() > f32::EPSILON {
                    self.input_config.pointer_speed = speed;
                    self.save_input(false);
                }
                return self.action_for_state();
            }
        }

        let visible = self.filtered_sections();
        if visible.is_empty() {
            return Action::Ignore;
        }
        match key.keysym {
            Keysym::Up => {
                self.sidebar_focused = true;
                let idx = visible.iter().position(|s| *s == self.section).unwrap_or(0);
                self.select_section(visible[idx.saturating_sub(1)]);
                self.banner = None;
                Action::Redraw
            }
            Keysym::Down => {
                self.sidebar_focused = true;
                let idx = visible.iter().position(|s| *s == self.section).unwrap_or(0);
                self.select_section(visible[(idx + 1).min(visible.len() - 1)]);
                self.banner = None;
                Action::Redraw
            }
            _ => Action::Ignore,
        }
    }

    fn handle_pointer(&mut self, pointer: Pointer, x: i32, y: i32) -> Action {
        self.pointer = (!matches!(pointer, Pointer::Leave)).then_some((x, y));
        let h = self.hits.borrow().clone();
        let reduced = self.appearance.reduced_motion;
        match pointer {
            Pointer::Move => {
                if self.menu.is_visible() {
                    let hit = h.menu_rows.iter().position(|r| r.contains(x, y));
                    self.menu.set_highlighted(hit, reduced);
                    return self.action_for_state();
                }
                if self.dragging_glass_intensity
                    && let Some(sr) = h.glass_intensity_slider
                {
                    let val = (slider_value_from_x(sr, x) * 100.0).round().clamp(0.0, 100.0) as u8;
                    if val != self.appearance.glass_intensity {
                        self.appearance.glass_intensity = val;
                    }
                }
                if self.dragging_dock_size
                    && let Some(sr) = h.dock_size_slider
                {
                    let px = dock_size_from_norm(slider_value_from_x(sr, x));
                    if px != self.dock.icon_size {
                        self.dock.icon_size = px;
                    }
                }
                if self.dragging_dock_mag
                    && let Some(sr) = h.dock_mag_slider
                {
                    let val = (slider_value_from_x(sr, x) * 100.0).round() as u8;
                    let snapped = if val < 5 { 0 } else { val };
                    if snapped != self.dock.magnification {
                        self.dock.magnification = snapped;
                    }
                }
                if self.dragging_vol
                    && let Some(sr) = h.vol_slider
                {
                    let pct = (slider_value_from_x(sr, x) * 100.0).round() as u8;
                    if pct != self.audio.volume_pct {
                        if self.audio.muted {
                            self.dragging_vol_unmuted = true;
                        }
                        self.audio.volume_pct = pct;
                        self.audio.muted = false;
                        self.mute_anim.set_target(0.0, reduced);
                    }
                }
                if self.dragging_mic_vol
                    && let Some(sr) = h.mic_slider
                {
                    let pct = (slider_value_from_x(sr, x) * 100.0).round() as u8;
                    if pct != self.audio.mic_volume_pct {
                        if self.audio.mic_muted {
                            self.dragging_mic_unmuted = true;
                        }
                        self.audio.mic_volume_pct = pct;
                        self.audio.mic_muted = false;
                        self.mic_mute_anim.set_target(0.0, reduced);
                    }
                }
                if self.dragging_pointer_speed
                    && let Some(sr) = h.input.speed_slider
                {
                    self.input_config.pointer_speed =
                        input_page::speed_from_norm(slider_value_from_x(sr, x));
                }
                self.action_for_state()
            }
            Pointer::Release => {
                if self.dragging_glass_intensity {
                    self.dragging_glass_intensity = false;
                    self.save_appearance();
                }
                if self.dragging_dock_size {
                    self.dragging_dock_size = false;
                    self.save_dock();
                }
                if self.dragging_dock_mag {
                    self.dragging_dock_mag = false;
                    self.save_dock();
                }
                if self.dragging_vol {
                    self.dragging_vol = false;
                    let unmute = std::mem::take(&mut self.dragging_vol_unmuted);
                    self.apply_volume_async(self.audio.volume_pct, unmute);
                }
                if self.dragging_mic_vol {
                    self.dragging_mic_vol = false;
                    let unmute = std::mem::take(&mut self.dragging_mic_unmuted);
                    self.apply_mic_volume_async(self.audio.mic_volume_pct, unmute);
                }
                if self.dragging_pointer_speed {
                    self.dragging_pointer_speed = false;
                    self.save_input(false);
                }
                self.action_for_state()
            }
            Pointer::Press | Pointer::SecondaryPress => {
                if self.menu.open {
                    if pointer == Pointer::Press
                        && let Some(idx) = h.menu_rows.iter().position(|r| r.contains(x, y))
                    {
                        self.apply_dropdown(idx);
                    } else {
                        self.open_menu = OpenMenu::None;
                        self.menu.close();
                    }
                    return Action::Redraw;
                }
                if pointer == Pointer::SecondaryPress {
                    return Action::Ignore;
                }

                if h.close_btn.contains(x, y) {
                    return Action::Close;
                }
                if h.minimize_btn.is_some_and(|r| r.contains(x, y)) {
                    return Action::Minimize;
                }
                if h.maximize_btn.is_some_and(|r| r.contains(x, y)) {
                    return Action::ToggleMaximize;
                }

                if let Some((id, _)) = h
                    .history_buttons
                    .iter()
                    .find(|(_, rect)| rect.contains(x, y))
                {
                    return self.go_history(*id == WidgetId(6));
                }
                self.sidebar_focused = false;
                self.appearance_focus = None;
                self.menubar_focus = None;
                if h.search_field.contains(x, y) {
                    self.search_focused = true;
                    return Action::Redraw;
                }
                self.search_focused = false;

                for (id, r) in &h.sidebar_items {
                    if r.contains(x, y)
                        && let Some(sec) = Section::ALL.iter().copied().find(|s| s.id() == *id)
                    {
                        self.select_section(sec);
                        return Action::Redraw;
                    }
                }

                if y < HEADER {
                    return Action::Move;
                }

                if !h.content_viewport.contains(x, y) {
                    return Action::Redraw;
                }
                if self.section == Section::Wallpaper
                    && let Some(change) = self.wallpaper.pointer(pointer, x, y, &h.wallpaper)
                {
                    self.wallpaper_change(change);
                    return Action::Redraw;
                }

                // Section-specific controls
                if let Some(sr) = h.glass_intensity_slider
                    && sr.contains(x, y)
                    && !self.appearance.reduced_transparency
                {
                    self.dragging_glass_intensity = true;
                    self.appearance_focus = Some(AppearanceField::GlassIntensity);
                    let val = (slider_value_from_x(sr, x) * 100.0).round().clamp(0.0, 100.0) as u8;
                    if val != self.appearance.glass_intensity {
                        self.appearance.glass_intensity = val;
                        self.save_appearance();
                    }
                    return self.action_for_state();
                }
                if let Some((field, _)) = h.appearance.iter().find(|(_, rect)| rect.contains(x, y))
                {
                    return self.activate_appearance(*field);
                }
                if let Some((field, _)) = h.menubar.iter().find(|(_, rect)| rect.contains(x, y)) {
                    self.menubar_focus = Some(*field);
                    return self.activate_menubar(*field);
                }
                if let Some(sr) = h.dock_size_slider
                    && sr.contains(x, y)
                {
                    self.dragging_dock_size = true;
                    let px = dock_size_from_norm(slider_value_from_x(sr, x));
                    if px != self.dock.icon_size {
                        self.dock.icon_size = px;
                        let _ = self.dock.save_user();
                    }
                    return self.action_for_state();
                }
                if let Some(sr) = h.dock_mag_slider
                    && sr.contains(x, y)
                {
                    self.dragging_dock_mag = true;
                    let val = (slider_value_from_x(sr, x) * 100.0).round() as u8;
                    let snapped = if val < 5 { 0 } else { val };
                    if snapped != self.dock.magnification {
                        self.dock.magnification = snapped;
                        let _ = self.dock.save_user();
                    }
                    return self.action_for_state();
                }
                if let Some(r) = h.dock_pos_seg
                    && r.contains(x, y)
                {
                    let seg_w = (r.2 / 3).max(1);
                    let idx = ((x - r.0) / seg_w).clamp(0, 2) as usize;
                    let next = match idx {
                        0 => DockPosition::Left,
                        1 => DockPosition::Bottom,
                        _ => DockPosition::Right,
                    };
                    self.dock.position = next;
                    self.dock_pos_anim.set_target(idx as f32, reduced);
                    self.save_dock();
                    return self.action_for_state();
                }
                if let Some(r) = h.dock_style_seg
                    && r.contains(x, y)
                {
                    let docked = x >= r.0 + r.2 / 2;
                    self.dock.style = if docked {
                        DockStyle::Docked
                    } else {
                        DockStyle::Floating
                    };
                    self.dock_style_anim
                        .set_target(if docked { 1.0 } else { 0.0 }, reduced);
                    self.save_dock();
                    return self.action_for_state();
                }
                if h.dock_autohide_switch.is_some_and(|r| r.contains(x, y)) {
                    self.dock.auto_hide = !self.dock.auto_hide;
                    self.dock_autohide_anim
                        .set_target(if self.dock.auto_hide { 1.0 } else { 0.0 }, reduced);
                    self.save_dock();
                    return self.action_for_state();
                }
                if h.dock_trash_switch.is_some_and(|r| r.contains(x, y)) {
                    self.dock.show_trash = !self.dock.show_trash;
                    self.dock_trash_anim
                        .set_target(if self.dock.show_trash { 1.0 } else { 0.0 }, reduced);
                    self.save_dock();
                    return self.action_for_state();
                }
                if h.dock_indicators_switch.is_some_and(|r| r.contains(x, y)) {
                    self.dock.show_indicators = !self.dock.show_indicators;
                    self.dock_indicators_anim
                        .set_target(if self.dock.show_indicators { 1.0 } else { 0.0 }, reduced);
                    self.save_dock();
                    return self.action_for_state();
                }
                if let Some(r) = h.lang_select
                    && r.contains(x, y)
                {
                    self.open_dropdown(OpenMenu::Language, r);
                    return Action::Animate;
                }
                if let Some(r) = h.layout_select
                    && r.contains(x, y)
                {
                    self.open_dropdown(OpenMenu::Layout, r);
                    return Action::Animate;
                }
                if h.lang_save_btn.is_some_and(|r| r.contains(x, y)) {
                    self.save_language_and_layout();
                    return Action::Redraw;
                }
                if let Some(r) = h.scale_seg
                    && r.contains(x, y)
                {
                    let scale = if x < r.0 + r.2 / 2 { 1 } else { 2 };
                    self.output.scale = scale;
                    send_ctl(&format!("set-scale {scale}"));
                    self.banner = Some((
                        AlertKind::Success,
                        self.messages.get("settings-display-applied"),
                    ));
                    return Action::Redraw;
                }
                if let Some(r) = h.rot_seg
                    && r.contains(x, y)
                {
                    let seg_w = (r.2 / 4).max(1);
                    let idx = ((x - r.0) / seg_w).clamp(0, 3) as usize;
                    self.output.transform = ROTATIONS[idx].to_owned();
                    send_ctl(&format!("set-transform {}", ROTATIONS[idx]));
                    self.banner = Some((
                        AlertKind::Success,
                        self.messages.get("settings-display-applied"),
                    ));
                    return Action::Redraw;
                }
                if h.wifi_switch.is_some_and(|r| r.contains(x, y)) {
                    let next = !self.network.wifi_enabled;
                    self.network.wifi_enabled = next;
                    self.wifi_anim
                        .set_target(if next { 1.0 } else { 0.0 }, reduced);
                    self.banner = None;
                    if let Some(tx) = self.tx.clone() {
                        std::thread::spawn(move || {
                            if let Err(err) = set_wifi_radio(next) {
                                let _ = tx.send(SettingsMsg::CommandError(err));
                            }
                            let _ = tx.send(SettingsMsg::Network(probe_network()));
                        });
                    } else if let Err(err) = set_wifi_radio(next) {
                        let msg = self
                            .messages
                            .get_with_args("settings-err-command", &[("detail", &err)]);
                        self.banner = Some((AlertKind::Error, msg));
                    }
                    return self.action_for_state();
                }
                if h.net_refresh_btn.is_some_and(|r| r.contains(x, y)) {
                    self.refresh_network_async();
                    return Action::Redraw;
                }
                for (dev, is_conn, rect) in &h.net_device_btns {
                    if rect.contains(x, y) {
                        if !is_conn
                            && self
                                .network
                                .devices
                                .iter()
                                .any(|d| d.device == *dev && d.kind == "wifi")
                            && send_ctl("status-popup wifi 0")
                        {
                            self.banner = None;
                            return Action::Redraw;
                        }
                        self.banner = None;
                        let dev_owned = dev.clone();
                        let conn_flag = *is_conn;
                        if let Some(tx) = self.tx.clone() {
                            std::thread::spawn(move || {
                                if let Err(err) = toggle_device_connection(&dev_owned, conn_flag) {
                                    let _ = tx.send(SettingsMsg::CommandError(err));
                                }
                                let _ = tx.send(SettingsMsg::Network(probe_network()));
                            });
                        } else if let Err(err) = toggle_device_connection(&dev_owned, conn_flag) {
                            let msg = self
                                .messages
                                .get_with_args("settings-err-command", &[("detail", &err)]);
                            self.banner = Some((AlertKind::Error, msg));
                        }
                        return Action::Redraw;
                    }
                }
                if h.bluetooth.power_switch.is_some_and(|r| r.contains(x, y)) {
                    let next = !self.bluetooth.powered;
                    self.bluetooth.powered = next;
                    if !next {
                        self.bluetooth.discovering = false;
                        self.bt_scanning.store(false, std::sync::atomic::Ordering::SeqCst);
                    }
                    self.bt_anim
                        .set_target(if next { 1.0 } else { 0.0 }, reduced);
                    self.banner = None;
                    let adapter = self.bluetooth.adapter_path.clone();
                    if let Some(tx) = self.tx.clone() {
                        std::thread::spawn(move || {
                            let res = bluetooth_backend::set_powered(&adapter, next);
                            let _ = tx.send(SettingsMsg::BluetoothDone(
                                res,
                                bluetooth_backend::probe_bluetooth(),
                            ));
                        });
                    } else if let Err(err) = bluetooth_backend::set_powered(&adapter, next) {
                        let msg = self
                            .messages
                            .get_with_args("settings-err-command", &[("detail", &err)]);
                        self.banner = Some((AlertKind::Error, msg));
                    }
                    return self.action_for_state();
                }
                if h.bluetooth.scan_btn.is_some_and(|r| r.contains(x, y)) && self.bluetooth.powered {
                    let target = !self.bluetooth.discovering;
                    self.bluetooth.discovering = target;
                    self.banner = None;
                    let adapter = self.bluetooth.adapter_path.clone();
                    if let Some(tx) = self.tx.clone() {
                        std::thread::spawn(move || {
                            let res = bluetooth_backend::set_discovery(&adapter, target);
                            let _ = tx.send(SettingsMsg::BluetoothDone(
                                res,
                                bluetooth_backend::probe_bluetooth(),
                            ));
                        });
                        if target {
                            self.start_bluetooth_poll_while_scanning();
                        } else {
                            self.bt_scanning.store(false, std::sync::atomic::Ordering::SeqCst);
                        }
                    } else if let Err(err) = bluetooth_backend::set_discovery(&adapter, target) {
                        let msg = self
                            .messages
                            .get_with_args("settings-err-command", &[("detail", &err)]);
                        self.banner = Some((AlertKind::Error, msg));
                    }
                    return Action::Redraw;
                }
                for (path, is_conn, rect) in &h.bluetooth.connect_btns {
                    if rect.contains(x, y) && self.bt_busy_path.is_none() {
                        self.banner = None;
                        self.bt_busy_path = Some(path.clone());
                        let path_owned = path.clone();
                        let conn_flag = *is_conn;
                        if let Some(tx) = self.tx.clone() {
                            std::thread::spawn(move || {
                                let res = if conn_flag {
                                    bluetooth_backend::disconnect_device(&path_owned)
                                } else {
                                    bluetooth_backend::connect_device(&path_owned)
                                };
                                let _ = tx.send(SettingsMsg::BluetoothDone(
                                    res,
                                    bluetooth_backend::probe_bluetooth(),
                                ));
                            });
                        } else {
                            let res = if conn_flag {
                                bluetooth_backend::disconnect_device(&path_owned)
                            } else {
                                bluetooth_backend::connect_device(&path_owned)
                            };
                            self.bt_busy_path = None;
                            if let Err(err) = res {
                                let msg = self
                                    .messages
                                    .get_with_args("settings-err-command", &[("detail", &err)]);
                                self.banner = Some((AlertKind::Error, msg));
                            }
                        }
                        return Action::Redraw;
                    }
                }
                for (path, rect) in &h.bluetooth.forget_btns {
                    if rect.contains(x, y) && self.bt_busy_path.is_none() {
                        self.banner = None;
                        self.bt_busy_path = Some(path.clone());
                        let adapter = self.bluetooth.adapter_path.clone();
                        let path_owned = path.clone();
                        if let Some(tx) = self.tx.clone() {
                            std::thread::spawn(move || {
                                let res = bluetooth_backend::remove_device(&adapter, &path_owned);
                                let _ = tx.send(SettingsMsg::BluetoothDone(
                                    res,
                                    bluetooth_backend::probe_bluetooth(),
                                ));
                            });
                        } else {
                            self.bt_busy_path = None;
                            if let Err(err) = bluetooth_backend::remove_device(&adapter, &path_owned) {
                                let msg = self
                                    .messages
                                    .get_with_args("settings-err-command", &[("detail", &err)]);
                                self.banner = Some((AlertKind::Error, msg));
                            }
                        }
                        return Action::Redraw;
                    }
                }
                for (path, rect) in &h.bluetooth.pair_btns {
                    if rect.contains(x, y) && self.bt_busy_path.is_none() {
                        self.banner = None;
                        self.bt_busy_path = Some(path.clone());
                        let path_owned = path.clone();
                        if let Some(tx) = self.tx.clone() {
                            std::thread::spawn(move || {
                                let res = bluetooth_backend::pair_and_connect(&path_owned);
                                let _ = tx.send(SettingsMsg::BluetoothDone(
                                    res,
                                    bluetooth_backend::probe_bluetooth(),
                                ));
                            });
                        } else {
                            self.bt_busy_path = None;
                            if let Err(err) = bluetooth_backend::pair_and_connect(&path_owned) {
                                let msg = self
                                    .messages
                                    .get_with_args("settings-err-command", &[("detail", &err)]);
                                self.banner = Some((AlertKind::Error, msg));
                            }
                        }
                        return Action::Redraw;
                    }
                }
                if let Some(r) = h.audio_output_select
                    && r.contains(x, y)
                    && !self.audio.sinks.is_empty()
                {
                    self.open_dropdown(OpenMenu::AudioOutput, r);
                    return Action::Animate;
                }
                if let Some(r) = h.audio_input_select
                    && r.contains(x, y)
                    && !self.audio.sources.is_empty()
                {
                    self.open_dropdown(OpenMenu::AudioInput, r);
                    return Action::Animate;
                }
                if let Some(sr) = h.vol_slider
                    && sr.contains(x, y)
                {
                    self.dragging_vol = true;
                    let pct = (slider_value_from_x(sr, x) * 100.0).round() as u8;
                    let was_muted = self.audio.muted;
                    self.dragging_vol_unmuted = was_muted;
                    self.audio.volume_pct = pct;
                    self.audio.muted = false;
                    self.mute_anim.set_target(0.0, reduced);
                    self.apply_volume_async(pct, was_muted);
                    return self.action_for_state();
                }
                if h.mute_switch.is_some_and(|r| r.contains(x, y)) {
                    let next = !self.audio.muted;
                    let available = self.audio.available;
                    self.audio.muted = next;
                    self.mute_anim
                        .set_target(if next { 1.0 } else { 0.0 }, reduced);
                    if let Some(tx) = self.tx.clone() {
                        std::thread::spawn(move || {
                            if let Err(err) = set_audio_mute(next)
                                && available
                            {
                                let _ = tx.send(SettingsMsg::CommandError(err));
                            }
                        });
                    } else if let Err(err) = set_audio_mute(next)
                        && available
                    {
                        let msg = self
                            .messages
                            .get_with_args("settings-err-command", &[("detail", &err)]);
                        self.banner = Some((AlertKind::Error, msg));
                    }
                    return self.action_for_state();
                }
                if let Some(sr) = h.mic_slider
                    && sr.contains(x, y)
                {
                    self.dragging_mic_vol = true;
                    let pct = (slider_value_from_x(sr, x) * 100.0).round() as u8;
                    let was_muted = self.audio.mic_muted;
                    self.dragging_mic_unmuted = was_muted;
                    self.audio.mic_volume_pct = pct;
                    self.audio.mic_muted = false;
                    self.mic_mute_anim.set_target(0.0, reduced);
                    self.apply_mic_volume_async(pct, was_muted);
                    return self.action_for_state();
                }
                if h.mic_mute_switch.is_some_and(|r| r.contains(x, y)) {
                    let next = !self.audio.mic_muted;
                    let available = self.audio.mic_available;
                    self.audio.mic_muted = next;
                    self.mic_mute_anim
                        .set_target(if next { 1.0 } else { 0.0 }, reduced);
                    if let Some(tx) = self.tx.clone() {
                        std::thread::spawn(move || {
                            if let Err(err) = set_mic_mute(next)
                                && available
                            {
                                let _ = tx.send(SettingsMsg::CommandError(err));
                            }
                        });
                    } else if let Err(err) = set_mic_mute(next)
                        && available
                    {
                        let msg = self
                            .messages
                            .get_with_args("settings-err-command", &[("detail", &err)]);
                        self.banner = Some((AlertKind::Error, msg));
                    }
                    return self.action_for_state();
                }

                if let Some(r) = h.power.profile_seg
                    && r.contains(x, y)
                {
                    let seg_w = (r.2 / 3).max(1);
                    let idx = ((x - r.0) / seg_w).clamp(0, 2) as usize;
                    let target = power_backend::PowerProfile::ALL[idx];
                    self.power_profiles.active = target;
                    self.power_profile_anim.set_target(idx as f32, reduced);
                    self.banner = None;
                    if let Some(tx) = self.tx.clone() {
                        std::thread::spawn(move || {
                            if let Err(err) = power_backend::set_power_profile(target) {
                                let _ = tx.send(SettingsMsg::CommandError(err));
                            }
                            let _ = tx.send(SettingsMsg::Power(
                                power_backend::probe_power_profiles(),
                                power_backend::probe_battery(),
                            ));
                        });
                    } else if let Err(err) = power_backend::set_power_profile(target) {
                        let msg = self
                            .messages
                            .get_with_args("settings-err-command", &[("detail", &err)]);
                        self.banner = Some((AlertKind::Error, msg));
                    }
                    return self.action_for_state();
                }
                if let Some(r) = h.power.screen_off_select
                    && r.contains(x, y)
                {
                    self.open_dropdown(OpenMenu::PowerScreenOff, r);
                    return Action::Animate;
                }
                if let Some(r) = h.power.auto_lock_select
                    && r.contains(x, y)
                {
                    self.open_dropdown(OpenMenu::PowerAutoLock, r);
                    return Action::Animate;
                }
                if let Some(r) = h.power.suspend_select
                    && r.contains(x, y)
                {
                    self.open_dropdown(OpenMenu::PowerSuspend, r);
                    return Action::Animate;
                }
                if h.power.lock_on_suspend_switch.is_some_and(|r| r.contains(x, y)) {
                    self.power_config.lock_on_suspend = !self.power_config.lock_on_suspend;
                    self.lock_on_suspend_anim.set_target(
                        if self.power_config.lock_on_suspend {
                            1.0
                        } else {
                            0.0
                        },
                        reduced,
                    );
                    self.save_power();
                    return self.action_for_state();
                }
                if let Some(r) = h.power.lid_select
                    && r.contains(x, y)
                {
                    self.open_dropdown(OpenMenu::PowerLid, r);
                    return Action::Animate;
                }
                if h.input.tap_switch.is_some_and(|r| r.contains(x, y)) {
                    self.input_config.tap_to_click = !self.input_config.tap_to_click;
                    self.tap_click_anim.set_target(
                        if self.input_config.tap_to_click { 1.0 } else { 0.0 },
                        reduced,
                    );
                    self.save_input(false);
                    return self.action_for_state();
                }
                if h.input.natural_scroll_switch.is_some_and(|r| r.contains(x, y)) {
                    self.input_config.natural_scroll = !self.input_config.natural_scroll;
                    self.natural_scroll_anim.set_target(
                        if self.input_config.natural_scroll { 1.0 } else { 0.0 },
                        reduced,
                    );
                    self.save_input(false);
                    return self.action_for_state();
                }
                if h.input.dwt_switch.is_some_and(|r| r.contains(x, y)) {
                    self.input_config.disable_while_typing =
                        !self.input_config.disable_while_typing;
                    self.dwt_anim.set_target(
                        if self.input_config.disable_while_typing {
                            1.0
                        } else {
                            0.0
                        },
                        reduced,
                    );
                    self.save_input(false);
                    return self.action_for_state();
                }
                if let Some(sr) = h.input.speed_slider
                    && sr.contains(x, y)
                {
                    self.dragging_pointer_speed = true;
                    self.input_config.pointer_speed =
                        input_page::speed_from_norm(slider_value_from_x(sr, x));
                    return self.action_for_state();
                }
                if let Some(r) = h.input.layout_select
                    && r.contains(x, y)
                {
                    self.open_dropdown(OpenMenu::InputLayout, r);
                    return Action::Animate;
                }
                if let Some(r) = h.input.toggle_select
                    && r.contains(x, y)
                {
                    self.open_dropdown(OpenMenu::InputToggle, r);
                    return Action::Animate;
                }
                if h.updates.check_btn.is_some_and(|r| r.contains(x, y)) && !self.updates_checking
                {
                    self.refresh_updates_async();
                    return Action::Redraw;
                }
                if h.updates.install_btn.is_some_and(|r| r.contains(x, y))
                    && !self.updates_checking
                    && self.updates_cache.result.total_count() > 0
                {
                    self.install_updates();
                    return Action::Redraw;
                }
                if h.updates.auto_check_switch.is_some_and(|r| r.contains(x, y)) {
                    self.updates_config.auto_check = !self.updates_config.auto_check;
                    self.updates_auto_anim.set_target(
                        if self.updates_config.auto_check {
                            1.0
                        } else {
                            0.0
                        },
                        reduced,
                    );
                    if let Err(err) = self.updates_config.save() {
                        let msg = self
                            .messages
                            .get_with_args("settings-err-command", &[("detail", &err.to_string())]);
                        self.banner = Some((AlertKind::Error, msg));
                    }
                    return self.action_for_state();
                }

                self.action_for_state()
            }
            Pointer::Scroll(delta)
                if h.content_viewport.contains(x, y) && !self.menu.is_visible() =>
            {
                if self.section == Section::Wallpaper
                    && let Some(change) = self.wallpaper.pointer(pointer, x, y, &h.wallpaper)
                {
                    self.wallpaper_change(change);
                    return Action::Redraw;
                }
                self.scroll_content(delta.ceil() as i32)
            }
            _ => Action::Ignore,
        }
    }
}

impl App for SettingsApp {
    type Message = SettingsMsg;

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Message(msg) => match msg {
                SettingsMsg::Network(net) => {
                    self.network = net;
                    self.wifi_anim.set_target(
                        if self.network.wifi_enabled { 1.0 } else { 0.0 },
                        self.appearance.reduced_motion,
                    );
                    self.action_for_state()
                }
                SettingsMsg::Bluetooth(bt) => {
                    self.bluetooth = bt;
                    self.bt_anim.set_target(
                        if self.bluetooth.powered { 1.0 } else { 0.0 },
                        self.appearance.reduced_motion,
                    );
                    if self.bluetooth.powered && self.bluetooth.discovering && self.section == Section::Bluetooth {
                        self.start_bluetooth_poll_while_scanning();
                    }
                    self.action_for_state()
                }
                SettingsMsg::BluetoothDone(res, bt) => {
                    self.bt_busy_path = None;
                    self.bluetooth = bt;
                    self.bt_anim.set_target(
                        if self.bluetooth.powered { 1.0 } else { 0.0 },
                        self.appearance.reduced_motion,
                    );
                    if let Err(err) = res {
                        let msg = self
                            .messages
                            .get_with_args("settings-err-command", &[("detail", &err)]);
                        self.banner = Some((AlertKind::Error, msg));
                    }
                    self.action_for_state()
                }
                SettingsMsg::Audio(audio) => {
                    if !self.dragging_vol && !self.dragging_mic_vol {
                        self.audio = audio;
                        self.mute_anim.set_target(
                            if self.audio.muted { 1.0 } else { 0.0 },
                            self.appearance.reduced_motion,
                        );
                        self.mic_mute_anim.set_target(
                            if self.audio.mic_muted { 1.0 } else { 0.0 },
                            self.appearance.reduced_motion,
                        );
                    }
                    self.action_for_state()
                }
                SettingsMsg::Power(profiles, battery) => {
                    self.power_profiles = profiles;
                    self.battery = battery;
                    let idx = power_backend::PowerProfile::ALL
                        .iter()
                        .position(|p| *p == self.power_profiles.active)
                        .unwrap_or(1) as f32;
                    self.power_profile_anim
                        .set_target(idx, self.appearance.reduced_motion);
                    self.action_for_state()
                }
                SettingsMsg::Updates(result) => {
                    self.updates_checking = false;
                    self.updates_cache.result = result;
                    self.action_for_state()
                }
                SettingsMsg::Output(output) => {
                    self.output = output;
                    Action::Redraw
                }
                SettingsMsg::Wallpaper(result) => {
                    self.wallpaper.finish(result);
                    self.maybe_load_picker_preview();
                    Action::Redraw
                }
                SettingsMsg::PickerPreview(path, preview) => {
                    self.wallpaper.finish_picker_preview(path, preview);
                    Action::Redraw
                }
                SettingsMsg::CommandError(err) => {
                    let msg = self
                        .messages
                        .get_with_args("settings-err-command", &[("detail", &err)]);
                    self.banner = Some((AlertKind::Error, msg));
                    Action::Redraw
                }
            },
            Event::Resize(w, h) => {
                self.size = (w, h);
                Action::Redraw
            }
            Event::Focus(focused) => {
                if focused && !self.window_focused {
                    if self.section == Section::Network {
                        self.refresh_network_async();
                    } else if self.section == Section::Bluetooth {
                        self.refresh_bluetooth_async();
                    } else if self.section == Section::Power {
                        self.refresh_power_async();
                    } else if self.section == Section::Updates {
                        self.refresh_updates_async();
                    }
                }
                self.window_focused = focused;
                Action::Redraw
            }
            Event::Paste(text) if self.search_focused => {
                self.search.paste(&text);
                Action::Redraw
            }
            Event::AppearanceChanged(a) => {
                self.appearance = a;
                self.theme = Theme::for_settings(a.mode);
                self.motion_anim
                    .set_target(if a.reduced_motion { 1.0 } else { 0.0 }, a.reduced_motion);
                self.transp_anim.set_target(
                    if a.reduced_transparency { 1.0 } else { 0.0 },
                    a.reduced_motion,
                );
                self.colored_controls_anim.set_target(
                    if a.colored_window_controls { 1.0 } else { 0.0 },
                    a.reduced_motion,
                );
                self.menubar_bg_anim.set_target(
                    if a.menu_bar_background { 1.0 } else { 0.0 },
                    a.reduced_motion,
                );
                self.battery_pct_anim.set_target(
                    if a.show_battery_percentage { 1.0 } else { 0.0 },
                    a.reduced_motion,
                );
                self.menubar_sound_anim.set_target(
                    if a.show_menu_bar_sound { 1.0 } else { 0.0 },
                    a.reduced_motion,
                );
                self.menubar_input_anim.set_target(
                    if a.show_menu_bar_input { 1.0 } else { 0.0 },
                    a.reduced_motion,
                );
                self.action_for_state()
            }
            Event::Key(k, mods) => self.handle_key(k, mods),
            Event::Pointer(p, x, y) => self.handle_pointer(p, x, y),
            Event::Tick(dt) => {
                let reduced = self.appearance.reduced_motion;
                if reduced {
                    self.motion_anim.snap(if self.appearance.reduced_motion {
                        1.0
                    } else {
                        0.0
                    });
                    self.transp_anim
                        .snap(if self.appearance.reduced_transparency {
                            1.0
                        } else {
                            0.0
                        });
                    self.colored_controls_anim
                        .snap(if self.appearance.colored_window_controls {
                            1.0
                        } else {
                            0.0
                        });
                    self.menubar_bg_anim
                        .snap(if self.appearance.menu_bar_background {
                            1.0
                        } else {
                            0.0
                        });
                    self.battery_pct_anim
                        .snap(if self.appearance.show_battery_percentage {
                            1.0
                        } else {
                            0.0
                        });
                    self.menubar_sound_anim
                        .snap(if self.appearance.show_menu_bar_sound {
                            1.0
                        } else {
                            0.0
                        });
                    self.menubar_input_anim
                        .snap(if self.appearance.show_menu_bar_input {
                            1.0
                        } else {
                            0.0
                        });
                    self.sync_dock_springs();
                    self.wifi_anim
                        .snap(if self.network.wifi_enabled { 1.0 } else { 0.0 });
                    self.bt_anim
                        .snap(if self.bluetooth.powered { 1.0 } else { 0.0 });
                    self.mute_anim
                        .snap(if self.audio.muted { 1.0 } else { 0.0 });
                    self.power_profile_anim.snap(
                        power_backend::PowerProfile::ALL
                            .iter()
                            .position(|p| *p == self.power_profiles.active)
                            .unwrap_or(1) as f32,
                    );
                    self.lock_on_suspend_anim.snap(
                        if self.power_config.lock_on_suspend {
                            1.0
                        } else {
                            0.0
                        },
                    );
                    self.tap_click_anim.snap(if self.input_config.tap_to_click {
                        1.0
                    } else {
                        0.0
                    });
                    self.natural_scroll_anim
                        .snap(if self.input_config.natural_scroll {
                            1.0
                        } else {
                            0.0
                        });
                    self.dwt_anim
                        .snap(if self.input_config.disable_while_typing {
                            1.0
                        } else {
                            0.0
                        });
                    self.updates_auto_anim.snap(
                        if self.updates_config.auto_check {
                            1.0
                        } else {
                            0.0
                        },
                    );
                    self.menu.tick(dt, true);
                    return Action::Redraw;
                }
                self.motion_anim.advance(dt);
                self.transp_anim.advance(dt);
                self.colored_controls_anim.advance(dt);
                self.menubar_bg_anim.advance(dt);
                self.battery_pct_anim.advance(dt);
                self.menubar_sound_anim.advance(dt);
                self.menubar_input_anim.advance(dt);
                self.dock_pos_anim.advance(dt);
                self.dock_style_anim.advance(dt);
                self.dock_autohide_anim.advance(dt);
                self.dock_trash_anim.advance(dt);
                self.dock_indicators_anim.advance(dt);
                self.wifi_anim.advance(dt);
                self.bt_anim.advance(dt);
                self.mute_anim.advance(dt);
                self.mic_mute_anim.advance(dt);
                self.power_profile_anim.advance(dt);
                self.lock_on_suspend_anim.advance(dt);
                self.tap_click_anim.advance(dt);
                self.natural_scroll_anim.advance(dt);
                self.dwt_anim.advance(dt);
                self.updates_auto_anim.advance(dt);
                self.menu.tick(dt, false);
                self.action_for_state()
            }
            _ => Action::Ignore,
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let (width, height) = self.size;
        let theme = self.theme;
        let appearance = self.appearance;
        let sidebar_w = (width / 4 + 12).clamp(192, 252);
        let viewport = Rect(
            sidebar_w + 1,
            HEADER + 1,
            width - sidebar_w - 1,
            height - HEADER - 2,
        );
        let mut scroll = ScrollState {
            offset: self.scroll_offset,
            content_size: self.content_height(),
            viewport_size: viewport.3,
        };
        scroll.clamp();
        canvas.window_chrome(
            width,
            height,
            if scroll.offset > 0 { HEADER } else { 0 },
            Some(WindowSidebar {
                width: sidebar_w,
                toolbar_scrolled: scroll.offset > 0,
            }),
            theme,
            appearance,
        );

        let mut a11y = A11yTree::default();
        let prev = self.hits.borrow();
        let hovered = |r: Rect| self.pointer.is_some_and(|(x, y)| r.contains(x, y));

        let visible_sections = self.filtered_sections();
        let updates_count = self.updates_cache.result.total_count();
        let updates_badge = (updates_count > 0).then(|| updates_count.to_string());
        let nav_labels: Vec<_> = visible_sections
            .iter()
            .map(|section| self.messages.get(section.label_key()))
            .collect();
        let nav_items: Vec<_> = visible_sections
            .iter()
            .zip(&nav_labels)
            .map(|(section, label)| SidebarItem {
                id: section.id(),
                label,
                icon: section.icon(),
                icon_color: Some(section.icon_color()),
                badge: (*section == Section::Updates)
                    .then_some(updates_badge.as_deref())
                    .flatten(),
                active: *section == self.section,
                disabled: false,
            })
            .collect();
        let boundary = visible_sections
            .iter()
            .take_while(|section| section.personalization())
            .count();
        let personalization = self.messages.get("settings-group-personalization");
        let system = self.messages.get("settings-group-system");
        let mut groups = Vec::with_capacity(2);
        if boundary > 0 {
            groups.push(SidebarGroup {
                title: Some(&personalization),
                items: &nav_items[..boundary],
            });
        }
        if boundary < nav_items.len() {
            groups.push(SidebarGroup {
                title: Some(&system),
                items: &nav_items[boundary..],
            });
        }

        let sidebar_rect = Rect(4, 0, sidebar_w - 8, height);
        let sb_layout = draw_sidebar(
            canvas,
            &mut a11y,
            sidebar_rect,
            &SidebarSpec {
                id: WidgetId(1),
                title: None,
                groups: &groups,
                hovered: prev
                    .sidebar_items
                    .iter()
                    .find(|(_, r)| hovered(*r))
                    .map(|(id, _)| *id),
                focused: (self.window_focused && self.sidebar_focused && !self.search_focused)
                    .then_some(self.section.id()),
                collapsed: false,
                top_inset: 84,
                style: SidebarStyle::Preferences {
                    window_focused: self.window_focused,
                },
            },
            theme,
            appearance,
        );
        if nav_items.is_empty() {
            canvas.label(
                Rect(16, 96, sidebar_w - 32, 26),
                &self.messages.get("settings-search-no-results"),
                Metrics::FONT_SECONDARY,
                theme.secondary,
            );
        }
        let close_label = self.messages.get("settings-window-close");
        let minimize_label = self.messages.get("settings-window-minimize");
        let maximize_label = self.messages.get("settings-window-maximize");
        let wc = draw_window_controls(
            canvas,
            &mut a11y,
            (14, 19),
            &WindowControlsSpec {
                close_id: WidgetId(2),
                close_label: &close_label,
                minimize_id: Some(WidgetId(3)),
                minimize_label: &minimize_label,
                maximize_id: Some(WidgetId(4)),
                maximize_label: &maximize_label,
                window_focused: self.window_focused,
                pointer: self.pointer,
                pressed: false,
            },
            theme,
            appearance,
        );
        let title = self.messages.get("settings-title");
        let title_x = wc.group_rect.0 + wc.group_rect.2 + 12;
        canvas.text(
            Rect(title_x, 14, sidebar_w - title_x - 12, 25),
            &title,
            Face::InterfaceSemibold,
            Metrics::FONT_BODY,
            theme.text,
        );
        let search_r = Rect(14, HEADER - 2, sidebar_w - 28, 30);
        let search_ph = self.messages.get("settings-search-placeholder");
        draw_search_field(
            canvas,
            &mut a11y,
            search_r,
            &self.search,
            &SearchFieldSpec {
                id: WidgetId(5),
                placeholder: &search_ph,
                keycap: Some("/"),
                size: ControlSize::Compact,
                focused: self.window_focused && self.search_focused,
            },
            theme,
            appearance,
        );

        let main_w = (viewport.2 - 2 * CONTENT_PADDING).clamp(1, 680);
        let main_x = viewport.0 + (viewport.2 - main_w) / 2;
        let back_label = self.messages.get("settings-nav-back");
        let forward_label = self.messages.get("settings-nav-forward");
        let history = [
            (
                WidgetId(6),
                UiIcon::ChevronLeft,
                &back_label,
                self.back.is_empty(),
            ),
            (
                WidgetId(7),
                UiIcon::ChevronRight,
                &forward_label,
                self.forward.is_empty(),
            ),
        ]
        .map(|(id, icon, label, disabled)| ToolbarItemSpec {
            id,
            label,
            show_label: false,
            icon: Some(icon),
            active: false,
            state: ControlState {
                hovered: prev
                    .history_buttons
                    .iter()
                    .any(|(item, rect)| *item == id && hovered(*rect)),
                disabled,
                ..Default::default()
            },
        });
        let (history_group, history_buttons) = draw_toolbar_group(
            canvas,
            &mut a11y,
            (main_x, 9),
            &history,
            theme,
            appearance,
            self.pointer,
        );
        let title_x = history_group.0 + history_group.2 + 14;
        canvas.text(
            Rect(title_x, 9, main_x + main_w - title_x, 36),
            &self.messages.get(self.section.label_key()),
            Face::InterfaceSemibold,
            Metrics::FONT_TITLE,
            theme.text,
        );

        let mut hits = SettingsHits {
            sidebar_items: sb_layout.item_rects,
            search_field: search_r,
            close_btn: wc.close_rect,
            minimize_btn: wc.minimize_rect,
            maximize_btn: wc.maximize_rect,
            history_buttons,
            content_viewport: viewport,
            scroll,
            ..Default::default()
        };
        drop(prev);

        let content_top = viewport.1 + CONTENT_PADDING - scroll.offset;
        canvas.with_clip(viewport, |canvas| {
            self.draw_content(
                canvas,
                &mut a11y,
                &mut hits,
                Rect(main_x, content_top, main_w, height - content_top),
            );
        });

        draw_scrollbar(canvas, &mut a11y, WidgetId(8), viewport, scroll, theme);

        if self.menu.is_visible() {
            hits.menu_rows = draw_menu(
                canvas,
                &mut a11y,
                WidgetId(300),
                &self.menu,
                theme,
                appearance,
            )
            .map(|(_, rows)| rows)
            .unwrap_or_default();
        }

        *self.hits.borrow_mut() = hits;
    }
}

impl Drop for SettingsApp {
    fn drop(&mut self) {
        self.stop_bluetooth_scan_if_active();
    }
}

impl SettingsApp {
    fn draw_content(
        &self,
        canvas: &mut Canvas<'_>,
        a11y: &mut A11yTree,
        hits: &mut SettingsHits,
        bounds: Rect,
    ) {
        let Rect(main_x, mut y, main_w, available) = bounds;
        let height = y + available;
        let theme = self.theme;
        let appearance = self.appearance;
        let hovered = |rect: Rect| self.pointer.is_some_and(|(x, y)| rect.contains(x, y));
        if let Some((kind, msg)) = &self.banner {
            draw_alert(
                canvas,
                a11y,
                Rect(main_x, y, main_w, 42),
                WidgetId(9),
                *kind,
                msg,
                theme,
            );
            y += 54;
        }

        match self.section {
            Section::Wallpaper => {
                hits.wallpaper = self.wallpaper.draw(
                    &mut WallpaperView {
                        canvas,
                        a11y,
                        messages: &self.messages,
                        theme,
                        appearance,
                        pointer: self.pointer,
                        focused: self.window_focused && !self.search_focused,
                    },
                    Rect(main_x, y, main_w, height - y - 16),
                );
            }
            Section::Appearance => {
                self.draw_appearance(canvas, a11y, hits, Rect(main_x, y, main_w, 0));
            }
            Section::MenuBar => {
                self.draw_menubar(canvas, a11y, hits, Rect(main_x, y, main_w, 0));
            }
            Section::Dock => {
                let card = Rect(main_x, y, main_w, 276);
                draw_preference_group(canvas, card, theme);
                let ix = card.0 + 18;
                let iw = card.2 - 36;
                let mut cy = card.1 + 12;
                let seg_w = 264.min((iw * 3 / 5).max(180)).min(iw);

                // Row 1: Dock icon size slider
                let size_title = self.messages.get("settings-dock-size");
                let size_txt = format!("{} px", self.dock.icon_size);
                canvas.label(
                    Rect(ix, cy, iw - 70, 20),
                    &size_title,
                    Metrics::FONT_BODY,
                    theme.text,
                );
                cy += 20;
                let size_r = Rect(ix, cy, iw, 32);
                draw_slider(
                    canvas,
                    a11y,
                    size_r,
                    &SliderSpec {
                        id: WidgetId(260),
                        label: &size_title,
                        value: dock_size_to_norm(self.dock.icon_size),
                        value_text: Some(&size_txt),
                        state: ControlState {
                            pressed: self.dragging_dock_size,
                            hovered: hovered(size_r),
                            ..Default::default()
                        },
                        pointer: self.pointer,
                    },
                    theme,
                    appearance,
                );
                hits.dock_size_slider = Some(size_r);
                let small_lbl = self.messages.get("settings-dock-size-small");
                let large_lbl = self.messages.get("settings-dock-size-large");
                let lw =
                    canvas.measure_text(&large_lbl, Face::Interface, Metrics::FONT_CAPTION) + 4;
                canvas.label(
                    Rect(ix, cy + 30, iw / 2, 16),
                    &small_lbl,
                    Metrics::FONT_CAPTION,
                    theme.secondary,
                );
                canvas.label(
                    Rect(ix + iw - lw, cy + 30, lw, 16),
                    &large_lbl,
                    Metrics::FONT_CAPTION,
                    theme.secondary,
                );
                cy += 50;
                draw_settings_divider(canvas, Rect(ix, cy, iw, 1), theme);
                cy += 10;

                // Row 2: Dock magnification slider (0 = Off, 1..=100 = 1.1x..1.65x)
                let mag_title = self.messages.get("settings-dock-magnification");
                let mag_off_lbl = self.messages.get("settings-dock-mag-off");
                let mag_max_lbl = self.messages.get("settings-dock-mag-max");
                let mag_txt = if self.dock.magnification == 0 {
                    mag_off_lbl.clone()
                } else {
                    format!("{:.1}×", self.dock.magnification_scale())
                };
                canvas.label(
                    Rect(ix, cy, iw - 70, 20),
                    &mag_title,
                    Metrics::FONT_BODY,
                    theme.text,
                );
                cy += 20;
                let mag_r = Rect(ix, cy, iw, 32);
                draw_slider(
                    canvas,
                    a11y,
                    mag_r,
                    &SliderSpec {
                        id: WidgetId(266),
                        label: &mag_title,
                        value: f32::from(self.dock.magnification.min(100)) / 100.0,
                        value_text: Some(&mag_txt),
                        state: ControlState {
                            pressed: self.dragging_dock_mag,
                            hovered: hovered(mag_r),
                            ..Default::default()
                        },
                        pointer: self.pointer,
                    },
                    theme,
                    appearance,
                );
                hits.dock_mag_slider = Some(mag_r);
                let mw =
                    canvas.measure_text(&mag_max_lbl, Face::Interface, Metrics::FONT_CAPTION) + 4;
                canvas.label(
                    Rect(ix, cy + 30, iw / 2, 16),
                    &mag_off_lbl,
                    Metrics::FONT_CAPTION,
                    theme.secondary,
                );
                canvas.label(
                    Rect(ix + iw - mw, cy + 30, mw, 16),
                    &mag_max_lbl,
                    Metrics::FONT_CAPTION,
                    theme.secondary,
                );
                cy += 50;
                draw_settings_divider(canvas, Rect(ix, cy, iw, 1), theme);
                cy += 10;

                // Row 3: Position on screen (Left | Bottom | Right)
                canvas.label(
                    Rect(ix, cy + 6, (iw - seg_w - 12).max(80), 22),
                    &self.messages.get("settings-dock-position"),
                    Metrics::FONT_BODY,
                    theme.text,
                );
                let pos_r = Rect(ix + iw - seg_w, cy, seg_w, 34);
                let pos_l = self.messages.get("settings-dock-pos-left");
                let pos_b = self.messages.get("settings-dock-pos-bottom");
                let pos_rt = self.messages.get("settings-dock-pos-right");
                let pos_opts = [pos_l.as_str(), pos_b.as_str(), pos_rt.as_str()];
                draw_segmented_control(
                    canvas,
                    a11y,
                    pos_r,
                    &SegmentedSpec {
                        id: WidgetId(261),
                        labels: &pos_opts,
                        selected: dock_pos_index(self.dock.position),
                        focused: false,
                        animated_index: Some(self.dock_pos_anim.value()),
                        pointer: self.pointer,
                    },
                    theme,
                    appearance,
                );
                hits.dock_pos_seg = Some(pos_r);
                cy += 44;
                draw_settings_divider(canvas, Rect(ix, cy, iw, 1), theme);
                cy += 10;

                // Row 4: Style (Floating | Docked)
                canvas.label(
                    Rect(ix, cy + 6, (iw - seg_w - 12).max(80), 22),
                    &self.messages.get("settings-dock-style"),
                    Metrics::FONT_BODY,
                    theme.text,
                );
                let style_r = Rect(ix + iw - seg_w, cy, seg_w, 34);
                let st_float = self.messages.get("settings-dock-style-floating");
                let st_dock = self.messages.get("settings-dock-style-docked");
                let style_opts = [st_float.as_str(), st_dock.as_str()];
                draw_segmented_control(
                    canvas,
                    a11y,
                    style_r,
                    &SegmentedSpec {
                        id: WidgetId(262),
                        labels: &style_opts,
                        selected: usize::from(self.dock.style == DockStyle::Docked),
                        focused: false,
                        animated_index: Some(self.dock_style_anim.value()),
                        pointer: self.pointer,
                    },
                    theme,
                    appearance,
                );
                hits.dock_style_seg = Some(style_r);

                let heading_y = y + 294;
                draw_preference_heading(
                    canvas,
                    Rect(main_x + 2, heading_y, main_w - 4, 24),
                    &self.messages.get("settings-group-dock-behavior"),
                    theme,
                );
                let behavior = Rect(main_x, heading_y + 28, main_w, DOCK_HEIGHT - 322);
                draw_preference_group(canvas, behavior, theme);
                cy = behavior.1 + 10;

                // Row 5: Auto-hide Dock
                let ah_r = Rect(ix, cy, iw, 58);
                let ah_title = self.messages.get("settings-dock-autohide");
                let ah_desc = self.messages.get("settings-dock-autohide-desc");
                draw_switch_row(
                    canvas,
                    a11y,
                    ah_r,
                    &ah_title,
                    Some(&ah_desc),
                    &ToggleSpec {
                        id: WidgetId(263),
                        label: &ah_title,
                        checked: self.dock.auto_hide,
                        indeterminate: false,
                        state: ControlState {
                            hovered: hovered(ah_r),
                            ..Default::default()
                        },
                        progress: Some(self.dock_autohide_anim.value()),
                        lift: None,
                    },
                    theme,
                );
                hits.dock_autohide_switch = Some(ah_r);
                cy += 62;
                draw_settings_divider(canvas, Rect(ix, cy, iw, 1), theme);
                cy += 4;

                // Row 6: Show Trash
                let tr_r = Rect(ix, cy, iw, 58);
                let tr_title = self.messages.get("settings-dock-trash");
                let tr_desc = self.messages.get("settings-dock-trash-desc");
                draw_switch_row(
                    canvas,
                    a11y,
                    tr_r,
                    &tr_title,
                    Some(&tr_desc),
                    &ToggleSpec {
                        id: WidgetId(264),
                        label: &tr_title,
                        checked: self.dock.show_trash,
                        indeterminate: false,
                        state: ControlState {
                            hovered: hovered(tr_r),
                            ..Default::default()
                        },
                        progress: Some(self.dock_trash_anim.value()),
                        lift: None,
                    },
                    theme,
                );
                hits.dock_trash_switch = Some(tr_r);
                cy += 62;
                draw_settings_divider(canvas, Rect(ix, cy, iw, 1), theme);
                cy += 4;

                // Row 7: Open app indicators
                let ind_r = Rect(ix, cy, iw, 58);
                let ind_title = self.messages.get("settings-dock-indicators");
                let ind_desc = self.messages.get("settings-dock-indicators-desc");
                draw_switch_row(
                    canvas,
                    a11y,
                    ind_r,
                    &ind_title,
                    Some(&ind_desc),
                    &ToggleSpec {
                        id: WidgetId(265),
                        label: &ind_title,
                        checked: self.dock.show_indicators,
                        indeterminate: false,
                        state: ControlState {
                            hovered: hovered(ind_r),
                            ..Default::default()
                        },
                        progress: Some(self.dock_indicators_anim.value()),
                        lift: None,
                    },
                    theme,
                );
                hits.dock_indicators_switch = Some(ind_r);
            }
            Section::Language => {
                let card = Rect(main_x, y, main_w, LANGUAGE_HEIGHT);
                draw_preference_group(canvas, card, theme);
                let ix = card.0 + 18;
                let iw = card.2 - 36;
                let mut cy = card.1 + 18;

                let lang_r = Rect(ix, cy, iw.min(360), 58);
                let lang_title = self.messages.get("settings-lang-interface");
                draw_select(
                    canvas,
                    a11y,
                    lang_r,
                    &SelectSpec {
                        id: WidgetId(210),
                        label: &lang_title,
                        value: LANGUAGES[self.lang_idx].2,
                        size: ControlSize::Default,
                        open: self.open_menu == OpenMenu::Language,
                        state: ControlState {
                            hovered: hovered(lang_r),
                            ..Default::default()
                        },
                    },
                    theme,
                    appearance,
                );
                hits.lang_select = Some(lang_r);
                cy += 74;

                let lay_r = Rect(ix, cy, iw.min(360), 58);
                let lay_title = self.messages.get("settings-lang-layout");
                draw_select(
                    canvas,
                    a11y,
                    lay_r,
                    &SelectSpec {
                        id: WidgetId(211),
                        label: &lay_title,
                        value: LAYOUTS[self.layout_idx].1,
                        size: ControlSize::Default,
                        open: self.open_menu == OpenMenu::Layout,
                        state: ControlState {
                            hovered: hovered(lay_r),
                            ..Default::default()
                        },
                    },
                    theme,
                    appearance,
                );
                hits.layout_select = Some(lay_r);
                cy += 78;

                let save_lbl = self.messages.get("settings-lang-apply");
                let bw = (canvas.measure_text(&save_lbl, Face::Interface, 14) + 44).max(200);
                let save_r = Rect(ix + iw - bw.min(iw), cy, bw.min(iw), 38);
                draw_button(
                    canvas,
                    a11y,
                    save_r,
                    &ButtonSpec {
                        id: WidgetId(212),
                        label: &save_lbl,
                        variant: ButtonVariant::Primary,
                        size: ControlSize::Large,
                        icon: None,
                        state: ControlState {
                            hovered: hovered(save_r),
                            ..Default::default()
                        },
                        spinner_tick: 0,
                    },
                    theme,
                    appearance,
                );
                hits.lang_save_btn = Some(save_r);
            }
            Section::Display => {
                let card = Rect(main_x, y, main_w, DISPLAY_HEIGHT);
                draw_preference_group(canvas, card, theme);
                let ix = card.0 + 18;
                let iw = card.2 - 36;
                let mut cy = card.1 + 18;

                let name = self.messages.get("settings-display-output");
                let name = if self.output.name.is_empty() {
                    &name
                } else {
                    &self.output.name
                };
                let mode = format!("{} · {} Hz", self.output.resolution, self.output.refresh_hz);
                canvas.alpha_rounded(Rect(ix, cy, 38, 38), 10, theme.accent, 32);
                canvas.icon(Rect(ix + 9, cy + 9, 20, 20), UiIcon::Display, theme.accent);
                canvas.text(
                    Rect(ix + 50, cy, iw - 50, 20),
                    name,
                    Face::InterfaceSemibold,
                    Metrics::FONT_BODY,
                    theme.text,
                );
                canvas.label(
                    Rect(ix + 50, cy + 20, iw - 50, 18),
                    &mode,
                    Metrics::FONT_CAPTION,
                    theme.secondary,
                );
                cy += 51;
                draw_settings_divider(canvas, Rect(ix, cy, iw, 1), theme);
                cy += 12;

                canvas.label(
                    Rect(ix, cy, iw, 20),
                    &self.messages.get("settings-display-scale"),
                    Metrics::FONT_SECONDARY,
                    theme.secondary,
                );
                cy += 24;
                let scale_r = Rect(ix, cy, iw.min(260), 36);
                let scale_opts = ["100%", "200%"];
                draw_segmented_control(
                    canvas,
                    a11y,
                    scale_r,
                    &SegmentedSpec {
                        id: WidgetId(220),
                        labels: &scale_opts,
                        selected: usize::from(self.output.scale >= 2),
                        focused: false,
                        animated_index: None,
                        pointer: self.pointer,
                    },
                    theme,
                    appearance,
                );
                hits.scale_seg = Some(scale_r);
                cy += 54;

                canvas.label(
                    Rect(ix, cy, iw, 20),
                    &self.messages.get("settings-display-rotation"),
                    Metrics::FONT_SECONDARY,
                    theme.secondary,
                );
                cy += 24;
                let rot_r = Rect(ix, cy, iw.min(400), 36);
                let r0 = self.messages.get("settings-display-rot-normal");
                let r1 = self.messages.get("settings-display-rot-90");
                let r2 = self.messages.get("settings-display-rot-180");
                let r3 = self.messages.get("settings-display-rot-270");
                let rot_opts = [r0.as_str(), r1.as_str(), r2.as_str(), r3.as_str()];
                let rot_idx = ROTATIONS
                    .iter()
                    .position(|t| *t == self.output.transform)
                    .unwrap_or(0);
                draw_segmented_control(
                    canvas,
                    a11y,
                    rot_r,
                    &SegmentedSpec {
                        id: WidgetId(221),
                        labels: &rot_opts,
                        selected: rot_idx,
                        focused: false,
                        animated_index: None,
                        pointer: self.pointer,
                    },
                    theme,
                    appearance,
                );
                hits.rot_seg = Some(rot_r);
            }
            Section::Network => {
                if !self.network.available {
                    draw_alert(
                        canvas,
                        a11y,
                        Rect(main_x, y, main_w, 44),
                        WidgetId(230),
                        AlertKind::Warning,
                        &self.messages.get("settings-net-unavailable"),
                        theme,
                    );
                } else {
                    let card = Rect(main_x, y, main_w, NETWORK_STATUS_HEIGHT);
                    draw_preference_group(canvas, card, theme);
                    let ix = card.0 + 18;
                    let iw = card.2 - 36;
                    let mut cy = card.1 + 16;

                    let state_label = |state: &str| match state {
                        "connected" => self.messages.get("shell-network-connected"),
                        "disconnected" => self.messages.get("shell-network-disconnected"),
                        "connecting" => self.messages.get("shell-wifi-connecting"),
                        "unavailable" => self.messages.get("shell-control-unavailable"),
                        _ => state.to_owned(),
                    };
                    let status_line = format!(
                        "{}: {}",
                        self.messages.get("settings-net-status"),
                        state_label(&self.network.state)
                    );
                    let ref_lbl = self.messages.get("settings-net-refresh");
                    let rw = (canvas.measure_text(&ref_lbl, Face::Interface, Metrics::FONT_BODY)
                        + 64)
                        .max(110);
                    canvas.label(
                        Rect(ix, cy, iw - rw - 8, 28),
                        &status_line,
                        Metrics::FONT_BODY,
                        theme.text,
                    );
                    let ref_r = Rect(ix + iw - rw, cy - 2, rw, 32);
                    draw_button(
                        canvas,
                        a11y,
                        ref_r,
                        &ButtonSpec {
                            id: WidgetId(231),
                            label: &ref_lbl,
                            variant: ButtonVariant::Glass,
                            size: ControlSize::Default,
                            icon: Some(UiIcon::Refresh),
                            state: ControlState {
                                hovered: hovered(ref_r),
                                ..Default::default()
                            },
                            spinner_tick: 0,
                        },
                        theme,
                        appearance,
                    );
                    hits.net_refresh_btn = Some(ref_r);
                    cy += 42;

                    let wifi_r = Rect(ix, cy, iw, 36);
                    let wifi_lbl = self.messages.get("settings-net-wifi");
                    draw_switch_row(
                        canvas,
                        a11y,
                        wifi_r,
                        &wifi_lbl,
                        None,
                        &ToggleSpec {
                            id: WidgetId(232),
                            label: &wifi_lbl,
                            checked: self.network.wifi_enabled,
                            indeterminate: false,
                            state: ControlState {
                                hovered: hovered(wifi_r),
                                ..Default::default()
                            },
                            progress: Some(self.wifi_anim.value()),
                            lift: None,
                        },
                        theme,
                    );
                    hits.wifi_switch = Some(wifi_r);
                    let devices = Rect(
                        main_x,
                        y + DEVICES_TOP,
                        main_w,
                        self.network_devices_height(),
                    );
                    draw_preference_heading(
                        canvas,
                        Rect(main_x + 2, devices.1 - 31, main_w - 4, 24),
                        &self.messages.get("settings-net-devices"),
                        theme,
                    );
                    draw_preference_group(canvas, devices, theme);
                    cy = devices.1 + 8;

                    if self.network.devices.is_empty() {
                        canvas.text(
                            Rect(ix, cy, iw, 22),
                            &self.messages.get("settings-net-no-devices"),
                            Face::Interface,
                            13,
                            theme.secondary,
                        );
                    } else {
                        for (i, dev) in self.network.devices.iter().enumerate() {
                            let is_conn = dev.state.starts_with("connected");
                            let state = state_label(&dev.state);
                            let info = if dev.connection.is_empty() {
                                format!("{} ({}) · {state}", dev.device, dev.kind)
                            } else {
                                format!("{} · {} ({state})", dev.device, dev.connection)
                            };
                            canvas.text(
                                Rect(ix, cy, iw - 140, 32),
                                &info,
                                Face::Interface,
                                13,
                                theme.text,
                            );
                            let act_lbl = if is_conn {
                                self.messages.get("settings-net-disconnect")
                            } else {
                                self.messages.get("settings-net-connect")
                            };
                            let bw =
                                (canvas.measure_text(&act_lbl, Face::Interface, 13) + 28).max(110);
                            let br = Rect(ix + iw - bw, cy, bw, 32);
                            draw_button(
                                canvas,
                                a11y,
                                br,
                                &ButtonSpec {
                                    id: WidgetId(240 + i as u64),
                                    label: &act_lbl,
                                    variant: ButtonVariant::Glass,
                                    size: ControlSize::Default,
                                    icon: None,
                                    state: ControlState {
                                        hovered: hovered(br),
                                        ..Default::default()
                                    },
                                    spinner_tick: 0,
                                },
                                theme,
                                appearance,
                            );
                            hits.net_device_btns.push((dev.device.clone(), is_conn, br));
                            cy += DEVICE_ROW;
                        }
                    }
                }
            }
            Section::Bluetooth => {
                self.draw_bluetooth(canvas, a11y, hits, Rect(main_x, y, main_w, 0));
            }
            Section::Sound => {
                if !self.audio.available {
                    draw_alert(
                        canvas,
                        a11y,
                        Rect(main_x, y, main_w, 44),
                        WidgetId(250),
                        AlertKind::Warning,
                        &self.messages.get("settings-sound-unavailable"),
                        theme,
                    );
                    y += 56;
                }

                // Group 1: Output
                draw_preference_heading(
                    canvas,
                    Rect(main_x + 2, y, main_w - 4, 24),
                    &self.messages.get("settings-sound-output-group"),
                    theme,
                );
                y += 30;
                let out_card = Rect(main_x, y, main_w, 236);
                draw_preference_group(canvas, out_card, theme);
                let ix = out_card.0 + 18;
                let iw = out_card.2 - 36;
                let mut cy = out_card.1 + 16;

                let out_sel_r = Rect(ix, cy, iw, 58);
                let out_dev_lbl = self.messages.get("settings-sound-device");
                draw_select(
                    canvas,
                    a11y,
                    out_sel_r,
                    &SelectSpec {
                        id: WidgetId(253),
                        label: &out_dev_lbl,
                        value: &self.audio.sink_name,
                        size: ControlSize::Default,
                        open: self.open_menu == OpenMenu::AudioOutput,
                        state: ControlState {
                            hovered: hovered(out_sel_r) && !self.audio.sinks.is_empty(),
                            disabled: self.audio.sinks.is_empty(),
                            ..Default::default()
                        },
                    },
                    theme,
                    appearance,
                );
                hits.audio_output_select = Some(out_sel_r);
                cy += 72;

                draw_settings_divider(canvas, Rect(ix, cy - 6, iw, 1), theme);
                let vol_lbl = self.messages.get("settings-sound-output");
                canvas.label(
                    Rect(ix, cy + 4, iw - 80, 20),
                    &vol_lbl,
                    Metrics::FONT_SECONDARY,
                    theme.secondary,
                );
                cy += 26;
                let pct_txt = format!("{}%", self.audio.volume_pct);
                let slider_r = Rect(ix, cy, iw.min(420), 40);
                draw_slider(
                    canvas,
                    a11y,
                    slider_r,
                    &SliderSpec {
                        id: WidgetId(251),
                        label: &vol_lbl,
                        value: if self.audio.muted {
                            0.0
                        } else {
                            f32::from(self.audio.volume_pct) / 100.0
                        },
                        value_text: Some(&pct_txt),
                        state: ControlState {
                            pressed: self.dragging_vol,
                            hovered: hovered(slider_r),
                            ..Default::default()
                        },
                        pointer: self.pointer,
                    },
                    theme,
                    appearance,
                );
                hits.vol_slider = Some(slider_r);
                cy += 54;

                draw_settings_divider(canvas, Rect(ix, cy - 6, iw, 1), theme);
                let mute_r = Rect(ix, cy + 4, iw, 36);
                let mute_lbl = self.messages.get("settings-sound-mute");
                draw_switch_row(
                    canvas,
                    a11y,
                    mute_r,
                    &mute_lbl,
                    None,
                    &ToggleSpec {
                        id: WidgetId(252),
                        label: &mute_lbl,
                        checked: self.audio.muted,
                        indeterminate: false,
                        state: ControlState {
                            hovered: hovered(mute_r),
                            ..Default::default()
                        },
                        progress: Some(self.mute_anim.value()),
                        lift: None,
                    },
                    theme,
                );
                hits.mute_switch = Some(mute_r);

                // Group 2: Input / Microphone
                y = out_card.1 + out_card.3 + 20;
                draw_preference_heading(
                    canvas,
                    Rect(main_x + 2, y, main_w - 4, 24),
                    &self.messages.get("settings-sound-input-group"),
                    theme,
                );
                y += 30;
                let in_card = Rect(main_x, y, main_w, 236);
                draw_preference_group(canvas, in_card, theme);
                let mut iy = in_card.1 + 16;

                let in_sel_r = Rect(ix, iy, iw, 58);
                let in_dev_lbl = self.messages.get("settings-sound-input-device");
                let in_val = if self.audio.mic_available || !self.audio.sources.is_empty() {
                    self.audio.source_name.clone()
                } else {
                    self.messages.get("settings-sound-mic-unavailable")
                };
                draw_select(
                    canvas,
                    a11y,
                    in_sel_r,
                    &SelectSpec {
                        id: WidgetId(254),
                        label: &in_dev_lbl,
                        value: &in_val,
                        size: ControlSize::Default,
                        open: self.open_menu == OpenMenu::AudioInput,
                        state: ControlState {
                            hovered: hovered(in_sel_r) && !self.audio.sources.is_empty(),
                            disabled: self.audio.sources.is_empty(),
                            ..Default::default()
                        },
                    },
                    theme,
                    appearance,
                );
                hits.audio_input_select = Some(in_sel_r);
                iy += 72;

                draw_settings_divider(canvas, Rect(ix, iy - 6, iw, 1), theme);
                let mic_lbl = self.messages.get("settings-sound-mic-volume");
                canvas.label(
                    Rect(ix, iy + 4, iw - 80, 20),
                    &mic_lbl,
                    Metrics::FONT_SECONDARY,
                    theme.secondary,
                );
                iy += 26;
                let mic_pct_txt = format!("{}%", self.audio.mic_volume_pct);
                let mic_slider_r = Rect(ix, iy, iw.min(420), 40);
                draw_slider(
                    canvas,
                    a11y,
                    mic_slider_r,
                    &SliderSpec {
                        id: WidgetId(255),
                        label: &mic_lbl,
                        value: if self.audio.mic_muted {
                            0.0
                        } else {
                            f32::from(self.audio.mic_volume_pct) / 100.0
                        },
                        value_text: Some(&mic_pct_txt),
                        state: ControlState {
                            pressed: self.dragging_mic_vol,
                            hovered: hovered(mic_slider_r),
                            disabled: !self.audio.mic_available,
                            ..Default::default()
                        },
                        pointer: self.pointer,
                    },
                    theme,
                    appearance,
                );
                hits.mic_slider = Some(mic_slider_r);
                iy += 54;

                draw_settings_divider(canvas, Rect(ix, iy - 6, iw, 1), theme);
                let mic_mute_r = Rect(ix, iy + 4, iw, 36);
                let mic_mute_lbl = self.messages.get("settings-sound-mic-mute");
                draw_switch_row(
                    canvas,
                    a11y,
                    mic_mute_r,
                    &mic_mute_lbl,
                    None,
                    &ToggleSpec {
                        id: WidgetId(256),
                        label: &mic_mute_lbl,
                        checked: self.audio.mic_muted,
                        indeterminate: false,
                        state: ControlState {
                            hovered: hovered(mic_mute_r),
                            disabled: !self.audio.mic_available,
                            ..Default::default()
                        },
                        progress: Some(self.mic_mute_anim.value()),
                        lift: None,
                    },
                    theme,
                );
                hits.mic_mute_switch = Some(mic_mute_r);
            }
            Section::Power => {
                self.draw_power(canvas, a11y, hits, Rect(main_x, y, main_w, 0));
            }
            Section::Input => {
                self.draw_input(canvas, a11y, hits, Rect(main_x, y, main_w, 0));
            }
            Section::Updates => {
                self.draw_updates(canvas, a11y, hits, Rect(main_x, y, main_w, 0));
            }
        }
    }
}

fn dock_pos_index(pos: DockPosition) -> usize {
    match pos {
        DockPosition::Left => 0,
        DockPosition::Bottom => 1,
        DockPosition::Right => 2,
    }
}

fn dock_size_to_norm(size: u8) -> f32 {
    let clamped = size.clamp(DOCK_ICON_MIN, DOCK_ICON_MAX);
    f32::from(clamped - DOCK_ICON_MIN) / f32::from(DOCK_ICON_MAX - DOCK_ICON_MIN)
}

fn dock_size_from_norm(value: f32) -> u8 {
    let span = f32::from(DOCK_ICON_MAX - DOCK_ICON_MIN);
    (f32::from(DOCK_ICON_MIN) + value.clamp(0.0, 1.0) * span)
        .round()
        .clamp(f32::from(DOCK_ICON_MIN), f32::from(DOCK_ICON_MAX)) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_preserves_history_until_a_different_section_is_selected() {
        let mut app = SettingsApp::new_base(Appearance::default(), "en", None);
        app.select_section(Section::Language);
        app.select_section(Section::Language);
        assert_eq!(app.back, [Section::Appearance]);
        app.go_history(true);
        assert_eq!(app.section, Section::Appearance);
        assert_eq!(app.forward, [Section::Language]);
        app.go_history(false);
        app.go_history(true);
        app.select_section(Section::Dock);
        assert!(app.forward.is_empty());
        assert_eq!(app.back, [Section::Appearance]);
    }

    #[test]
    fn short_settings_window_can_reveal_the_last_dock_control() {
        let mut app = SettingsApp::new_base(Appearance::default(), "uk", None);
        app.section = Section::Dock;
        app.size = (640, 460);
        let draw = |app: &SettingsApp| {
            render_offscreen(640, 460, 1, |canvas| app.draw(canvas)).unwrap();
        };
        draw(&app);
        {
            let hits = app.hits.borrow();
            let last = hits.dock_indicators_switch.unwrap();
            assert!(!hits.content_viewport.contains(last.0, last.1));
            assert!(hits.scroll.max_offset() > 0);
        }
        app.scroll_content(2000);
        draw(&app);
        let hits = app.hits.borrow();
        let last = hits.dock_indicators_switch.unwrap();
        assert_eq!(last.intersection(hits.content_viewport), last);
    }

    #[test]
    fn renders_all_settings_sections_across_locales_and_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let appearance = Appearance {
                mode,
                ..Appearance::default()
            };
            for locale in ["en", "uk", "ru"] {
                let mut app = SettingsApp::new(appearance, locale);
                app.network.available = true;
                app.network.state = "connected".to_owned();
                app.audio.available = true;
                for sec in Section::ALL {
                    app.section = sec;
                    let surface = render_offscreen(WIDTH, HEIGHT, 1, |c| app.draw(c)).unwrap();
                    assert_eq!(surface.width, WIDTH);
                }
                app.search.set_text("dock");
                assert_eq!(app.filtered_sections(), vec![Section::Dock]);
                app.search.set_text("sound");
                if locale == "en" {
                    assert_eq!(app.filtered_sections(), vec![Section::Sound]);
                }
            }
        }
    }
}
