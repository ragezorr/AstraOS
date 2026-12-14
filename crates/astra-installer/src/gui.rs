use std::{
    cell::{Cell, RefCell},
    fs,
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    thread,
    time::Duration,
};

use astra_i18n::Messages;
use astra_install_core::{
    ALONGSIDE_PLAN_VERSION, AlongsideLayout, AlongsidePlan, DiskInfo, DiskWriteState, InstallPlan,
    InstallPreview, InstallSecrets, InstallStage, MIN_ALONGSIDE_GIB, MountedPartition,
    SecretString, TargetDiskSpec, UserSpec, WorkerEvent, WorkerRequest, check_disk_eligibility,
    default_console_keymap, default_keymap_for_language, default_locale_for_language,
    discover_disks, encode_worker_request, format_size_gib, parse_worker_event, plan::PLAN_VERSION,
    validate_password, validate_plan,
};
use astra_ui::{
    A11yTree, Action, AlertKind, AnimatedValue, App, Appearance, ButtonSpec, ButtonVariant, Canvas,
    ControlSize, ControlState, DialogSpec, Event, Face, FocusManager, Keysym, MenuItem, MenuState,
    Metrics, Pointer, ProgressSpec, Rect, SelectSpec, StepItem, StepState, TextFieldSpec,
    TextInputState, TextKeyResult, Theme, ThemeMode, ToggleSpec, WidgetId, WindowControlsSpec,
    WindowOptions, channel, draw_alert, draw_button, draw_checkbox, draw_compact_steps,
    draw_dialog, draw_menu, draw_progress, draw_radio, draw_select, draw_step_sidebar,
    draw_text_field, draw_window_controls, render_offscreen,
};

use crate::{
    alongside_warning, disk_state_label, format_validation_error, reject_reason_label, stage_label,
};

const DEFAULT_SIZE: (i32, i32) = (900, 640);
const MIN_SIZE: (u32, u32) = (680, 500);
const HEADER_H: i32 = 46;
const FOOTER_H: i32 = 64;
const SIDEBAR_W: i32 = 216;
const NARROW_BREAKPOINT: i32 = 760;

const LANGUAGES: &[(&str, &str)] = &[("en", "English"), ("uk", "Українська"), ("ru", "Русский")];

const KEYMAPS: &[(&str, &str)] = &[
    ("us", "installer-keymap-us"),
    ("us,ua", "installer-keymap-us-ua"),
    ("us,ru", "installer-keymap-us-ru"),
    ("ua", "installer-keymap-ua"),
    ("ru", "installer-keymap-ru"),
];

const CANDIDATE_TIMEZONES: &[&str] = &[
    "UTC",
    "Europe/Kyiv",
    "Europe/Moscow",
    "Europe/Warsaw",
    "Europe/Berlin",
    "Europe/London",
    "America/New_York",
    "America/Los_Angeles",
    "Asia/Tokyo",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Language = 0,
    Region = 1,
    Disk = 2,
    User = 3,
    Confirm = 4,
    Installing = 5,
    Complete = 6,
}

impl Step {
    const ALL: [Step; 7] = [
        Step::Language,
        Step::Region,
        Step::Disk,
        Step::User,
        Step::Confirm,
        Step::Installing,
        Step::Complete,
    ];

    fn from_num(num: usize) -> Self {
        match num {
            2 => Step::Region,
            3 => Step::Disk,
            4 => Step::User,
            5 => Step::Confirm,
            6 => Step::Installing,
            7 => Step::Complete,
            _ => Step::Language,
        }
    }
}

#[derive(Clone, Debug)]
enum GuiMessage {
    Worker(WorkerEvent),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenMenu {
    None,
    Keymap,
    Timezone,
}

#[derive(Clone, Copy, Debug, Default)]
struct HitRegions {
    close_btn: Rect,
    minimize_btn: Rect,
    maximize_btn: Rect,
    back_btn: Rect,
    next_btn: Rect,
    lang_rows: [Rect; 3],
    keymap_select: Rect,
    timezone_select: Rect,
    disk_rows: [Option<Rect>; 6],
    refresh_btn: Rect,
    alongside_check: Rect,
    alongside_size: Rect,
    full_name_rect: Rect,
    username_rect: Rect,
    hostname_rect: Rect,
    password_rect: Rect,
    password_reveal: Option<Rect>,
    password_confirm_rect: Rect,
    password_confirm_reveal: Option<Rect>,
    admin_check: Rect,
    dialog_cancel: Option<Rect>,
    dialog_confirm: Option<Rect>,
    reboot_btn: Rect,
    return_live_btn: Rect,
    menu_bounds: Option<Rect>,
    menu_rows: [Option<Rect>; 12],
}

mod ids {
    use astra_ui::WidgetId;

    pub const CLOSE: WidgetId = WidgetId(1);
    pub const BACK: WidgetId = WidgetId(2);
    pub const NEXT: WidgetId = WidgetId(3);
    pub const MINIMIZE: WidgetId = WidgetId(4);
    pub const MAXIMIZE: WidgetId = WidgetId(5);
    pub const LANG_EN: WidgetId = WidgetId(10);
    pub const LANG_UK: WidgetId = WidgetId(11);
    pub const LANG_RU: WidgetId = WidgetId(12);
    pub const KEYMAP: WidgetId = WidgetId(20);
    pub const TIMEZONE: WidgetId = WidgetId(21);
    pub const REFRESH_DISKS: WidgetId = WidgetId(30);
    pub const ALONGSIDE: WidgetId = WidgetId(31);
    pub const ALONGSIDE_SIZE: WidgetId = WidgetId(32);
    pub const DISK_BASE: u64 = 40;
    pub const FULL_NAME: WidgetId = WidgetId(60);
    pub const USERNAME: WidgetId = WidgetId(61);
    pub const HOSTNAME: WidgetId = WidgetId(62);
    pub const PASSWORD: WidgetId = WidgetId(63);
    pub const PASSWORD_CONFIRM: WidgetId = WidgetId(64);
    pub const ADMIN_CHECK: WidgetId = WidgetId(65);
    pub const DIALOG: WidgetId = WidgetId(80);
    pub const DIALOG_CANCEL: WidgetId = WidgetId(81);
    pub const DIALOG_CONFIRM: WidgetId = WidgetId(82);
    pub const PROGRESS: WidgetId = WidgetId(90);
    pub const ALERT: WidgetId = WidgetId(91);
    pub const MENU: WidgetId = WidgetId(95);
    pub const REBOOT: WidgetId = WidgetId(100);
    pub const RETURN_LIVE: WidgetId = WidgetId(101);
}

pub fn run_cli(args: &[String]) -> ExitCode {
    let mut locale_override: Option<String> = None;
    let mut theme_override: Option<ThemeMode> = None;
    let mut mock_disks = false;
    let mut snapshot: Option<PathBuf> = None;
    let mut initial_step: usize = 1;
    let mut confirm_dialog = false;
    let mut size = DEFAULT_SIZE;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--locale" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing value for --locale");
                    return ExitCode::from(1);
                };
                locale_override = Some(val.clone());
                i += 2;
            }
            "--theme" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing value for --theme");
                    return ExitCode::from(1);
                };
                theme_override = match val.as_str() {
                    "light" => Some(ThemeMode::Light),
                    "dark" => Some(ThemeMode::Dark),
                    other => {
                        eprintln!("unsupported theme: {other}");
                        return ExitCode::from(1);
                    }
                };
                i += 2;
            }
            "--mock-disks" => {
                mock_disks = true;
                i += 1;
            }
            "--snapshot" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing value for --snapshot");
                    return ExitCode::from(1);
                };
                snapshot = Some(PathBuf::from(val));
                i += 2;
            }
            "--step" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing value for --step");
                    return ExitCode::from(1);
                };
                initial_step = val.parse().unwrap_or(1);
                i += 2;
            }
            "--confirm-dialog" => {
                confirm_dialog = true;
                i += 1;
            }
            "--size" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing value for --size");
                    return ExitCode::from(1);
                };
                let Some((w, h)) = val.split_once('x') else {
                    eprintln!("invalid --size format (expected WxH): {val}");
                    return ExitCode::from(1);
                };
                size = (
                    w.parse().unwrap_or(DEFAULT_SIZE.0),
                    h.parse().unwrap_or(DEFAULT_SIZE.1),
                );
                i += 2;
            }
            other => {
                eprintln!("unknown installer GUI option: {other}");
                return ExitCode::from(1);
            }
        }
    }

    let (sender, receiver) = channel::channel();
    let mut app = InstallerGui::new(
        locale_override.as_deref(),
        theme_override,
        mock_disks,
        sender,
    );
    app.size = size;
    if snapshot.is_some() {
        app.prepare_snapshot_state(initial_step, confirm_dialog);
    }

    if let Some(path) = snapshot {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = fs::create_dir_all(parent);
        }
        let surface = match render_offscreen(size.0, size.1, 1, |canvas| app.draw(canvas)) {
            Ok(surface) => surface,
            Err(err) => {
                eprintln!("astra-installer snapshot failed: {err}");
                return ExitCode::from(1);
            }
        };
        if let Err(err) = surface.save_png(&path) {
            eprintln!(
                "astra-installer failed saving PNG {}: {err}",
                path.display()
            );
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    let title = app.messages.get("installer-title");
    match astra_ui::run(
        WindowOptions {
            title: &title,
            app_id: "org.astraos.Installer",
            size,
            minimum: MIN_SIZE,
            fullscreen: false,
        },
        app,
        receiver,
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("astra-installer: {err}");
            ExitCode::from(1)
        }
    }
}

pub fn mock_disk_inventory() -> Vec<DiskInfo> {
    vec![
        DiskInfo {
            device_path: "/dev/vda".to_owned(),
            disk_id: "virtio-ASTRA-TARGET-01".to_owned(),
            model: "QEMU HARDDISK".to_owned(),
            serial: Some("ASTRA-TARGET-01".to_owned()),
            size_bytes: 12 * 1024 * 1024 * 1024,
            transport: "virtio".to_owned(),
            removable: false,
            read_only: false,
            is_live_media: false,
            mounted_partitions: Vec::new(),
            existing_partitions: Vec::new(),
        },
        DiskInfo {
            device_path: "/dev/vdb".to_owned(),
            disk_id: "virtio-ASTRA-SMALL-03".to_owned(),
            model: "QEMU SMALL".to_owned(),
            serial: Some("ASTRA-SMALL-03".to_owned()),
            size_bytes: 2 * 1024 * 1024 * 1024,
            transport: "virtio".to_owned(),
            removable: false,
            read_only: false,
            is_live_media: false,
            mounted_partitions: Vec::new(),
            existing_partitions: Vec::new(),
        },
        DiskInfo {
            device_path: "/dev/sda".to_owned(),
            disk_id: "usb-ASTRAOS-LIVE".to_owned(),
            model: "USB Live Media".to_owned(),
            serial: Some("LIVE-USB".to_owned()),
            size_bytes: 4 * 1024 * 1024 * 1024,
            transport: "usb".to_owned(),
            removable: true,
            read_only: true,
            is_live_media: true,
            mounted_partitions: vec![MountedPartition {
                device: "/dev/sda1".to_owned(),
                mountpoint: "/run/archiso/bootmnt".to_owned(),
            }],
            existing_partitions: Vec::new(),
        },
    ]
}

struct InstallerGui {
    size: (i32, i32),
    appearance: Appearance,
    theme: Theme,
    step: Step,
    language: String,
    keymap: String,
    timezone: String,
    region_customized: bool,
    timezones: Vec<String>,
    messages: Messages,
    step_labels: [String; 7],

    disks: Vec<DiskInfo>,
    selected_disk: Option<usize>,
    mock_disks: bool,
    alongside_layout: Option<AlongsideLayout>,
    alongside_selected: bool,
    alongside_size: TextInputState,

    full_name: TextInputState,
    username: TextInputState,
    hostname: TextInputState,
    password: TextInputState,
    password_confirm: TextInputState,
    admin: bool,

    field_error: Option<(WidgetId, String)>,
    banner_error: Option<String>,
    preview: Option<InstallPreview>,
    confirm_dialog_open: bool,
    confirm_dialog_anim: AnimatedValue,

    install_percent: u8,
    install_anim: AnimatedValue,
    install_stage: InstallStage,
    install_error: Option<(InstallStage, DiskWriteState, String)>,
    completed_device: Option<String>,
    completed_disk_state: Option<DiskWriteState>,

    menu: MenuState,
    open_menu: OpenMenu,
    focus: RefCell<FocusManager>,
    a11y: RefCell<A11yTree>,
    hits: RefCell<HitRegions>,
    pointer: Option<(i32, i32)>,
    pressed_widget: Option<WidgetId>,
    window_focused: bool,
    last_title_click: Option<std::time::Instant>,
    ready_announced: Cell<bool>,
    sender: channel::Sender<GuiMessage>,
}

impl InstallerGui {
    fn new(
        locale_override: Option<&str>,
        theme_override: Option<ThemeMode>,
        mock_disks: bool,
        sender: channel::Sender<GuiMessage>,
    ) -> Self {
        let mut appearance = Appearance::current();
        if let Some(mode) = theme_override {
            appearance.mode = mode;
        }
        let theme = Theme::for_mode(appearance.mode);

        let initial_lang = locale_override
            .map(normalize_language)
            .or_else(|| {
                ["LC_ALL", "LC_MESSAGES", "LANG"]
                    .iter()
                    .find_map(|k| std::env::var(k).ok())
                    .map(|val| normalize_language(&val))
            })
            .unwrap_or("en")
            .to_owned();

        let timezones = discover_timezones(mock_disks);
        let default_tz = default_timezone_for_language(&initial_lang, &timezones);
        let default_km = default_keymap_for_language(&initial_lang).to_owned();
        let messages = Messages::new(&initial_lang);
        let step_labels = load_step_labels(&messages);

        let mut app = Self {
            size: DEFAULT_SIZE,
            appearance,
            theme,
            step: Step::Language,
            language: initial_lang,
            keymap: default_km,
            timezone: default_tz,
            region_customized: false,
            timezones,
            messages,
            step_labels,
            disks: Vec::new(),
            selected_disk: None,
            mock_disks,
            alongside_layout: None,
            alongside_selected: false,
            alongside_size: TextInputState::new("", false),
            full_name: TextInputState::new("", false),
            username: TextInputState::new("", false),
            hostname: TextInputState::new("astraos", false),
            password: TextInputState::new("", true),
            password_confirm: TextInputState::new("", true),
            admin: true,
            field_error: None,
            banner_error: None,
            preview: None,
            confirm_dialog_open: false,
            confirm_dialog_anim: AnimatedValue::new(0.0),
            install_percent: 0,
            install_anim: AnimatedValue::new(0.0),
            install_stage: InstallStage::Preflight,
            install_error: None,
            completed_device: None,
            completed_disk_state: None,
            menu: MenuState::default(),
            open_menu: OpenMenu::None,
            focus: RefCell::new(FocusManager::default()),
            a11y: RefCell::new(A11yTree::default()),
            hits: RefCell::new(HitRegions::default()),
            pointer: None,
            pressed_widget: None,
            window_focused: true,
            last_title_click: None,
            ready_announced: Cell::new(false),
            sender,
        };
        app.refresh_disks();
        app.sync_focus_for_step();
        app
    }

    fn prepare_snapshot_state(&mut self, step_num: usize, confirm_dialog: bool) {
        self.full_name.set_text("Danylo Test");
        self.username.set_text("danylo");
        self.hostname.set_text("astra-test");
        self.password.set_text("AstraPass42");
        self.password_confirm.set_text("AstraPass42");
        self.step = Step::from_num(step_num);
        if matches!(self.step, Step::Confirm | Step::Installing | Step::Complete) {
            let _ = self.rebuild_preview();
        }
        if self.step == Step::Installing {
            self.install_stage = InstallStage::Extract;
            self.install_percent = 45;
            self.install_anim.snap(45.0);
        } else if self.step == Step::Complete {
            self.completed_device = self
                .disks
                .get(self.selected_disk.unwrap_or(0))
                .map(|d| d.device_path.clone())
                .or_else(|| Some("/dev/vda".to_owned()));
            self.completed_disk_state = Some(DiskWriteState::Installed);
        }
        if confirm_dialog {
            self.step = Step::Confirm;
            let _ = self.rebuild_preview();
            self.open_confirm_dialog(true);
        } else {
            self.sync_focus_for_step();
        }
    }

    fn set_language(&mut self, lang: &str) {
        self.language = lang.to_owned();
        self.messages = Messages::new(lang);
        self.step_labels = load_step_labels(&self.messages);
        if !self.region_customized {
            self.keymap = default_keymap_for_language(lang).to_owned();
            self.timezone = default_timezone_for_language(lang, &self.timezones);
        }
    }

    fn refresh_disks(&mut self) {
        let previous = self.selected_disk().cloned();
        self.disks = if self.mock_disks {
            mock_disk_inventory()
        } else {
            discover_disks().unwrap_or_default()
        };
        self.selected_disk = previous
            .and_then(|old| {
                self.disks.iter().position(|disk| {
                    disk.device_path == old.device_path
                        && disk.disk_id == old.disk_id
                        && check_disk_eligibility(disk).is_eligible()
                })
            })
            .or_else(|| {
                if self.alongside_selected {
                    None
                } else {
                    self.disks
                        .iter()
                        .position(|disk| check_disk_eligibility(disk).is_eligible())
                }
            });
        self.refresh_alongside_layout();
        self.banner_error = None;
    }

    fn refresh_alongside_layout(&mut self) {
        self.alongside_layout = self
            .selected_disk()
            .and_then(|disk| {
                if self.mock_disks {
                    let efi = astra_install_core::alongside::PartitionIdentity {
                        uuid: "2026-1206".to_owned(),
                        part_uuid: "a".to_owned(),
                        start: 2048,
                        sectors: 1048576,
                    };
                    let mut existing = efi.clone();
                    existing.part_uuid = "b".to_owned();
                    existing.start = 1050624;
                    existing.sectors = disk.size_bytes / 512 - existing.start - 2048;
                    Some(AlongsideLayout {
                        disk_uuid: "c".to_owned(),
                        efi,
                        existing,
                    })
                } else if disk.existing_partitions.len() == 2 {
                    AlongsideLayout::inspect(&disk.device_path)
                } else {
                    None
                }
            })
            .filter(|layout| layout.max_gib() >= MIN_ALONGSIDE_GIB);
    }

    fn alongside_plan(&self) -> Result<Option<AlongsidePlan>, String> {
        if !self.alongside_selected {
            return Ok(None);
        }
        let layout = self
            .alongside_layout
            .clone()
            .ok_or_else(|| self.messages.get("installer-alongside-unavailable"))?;
        let size_gib = self.alongside_size.text().trim().parse().ok();
        if let Some(size_gib) = size_gib
            && (MIN_ALONGSIDE_GIB..=layout.max_gib()).contains(&size_gib)
        {
            return Ok(Some(AlongsidePlan { size_gib, layout }));
        }
        Err(self.messages.get_with_args(
            "installer-alongside-size-range",
            &[
                ("min", &MIN_ALONGSIDE_GIB.to_string()),
                ("max", &layout.max_gib().to_string()),
            ],
        ))
    }

    fn selected_disk(&self) -> Option<&DiskInfo> {
        self.selected_disk.and_then(|idx| self.disks.get(idx))
    }

    fn zoneinfo_dir(&self) -> PathBuf {
        PathBuf::from("/usr/share/zoneinfo")
    }

    fn build_plan(&self) -> Result<InstallPlan, String> {
        let Some(disk) = self.selected_disk() else {
            return Err(self.messages.get("installer-err-no-disk"));
        };
        let alongside = self.alongside_plan()?;
        Ok(InstallPlan {
            version: if alongside.is_some() {
                ALONGSIDE_PLAN_VERSION
            } else {
                PLAN_VERSION
            },
            language: self.language.clone(),
            locale: default_locale_for_language(&self.language).to_owned(),
            keymap: self.keymap.clone(),
            console_keymap: default_console_keymap(&self.keymap).to_owned(),
            timezone: self.timezone.clone(),
            hostname: self.hostname.text().trim().to_owned(),
            disk: TargetDiskSpec {
                device_path: disk.device_path.clone(),
                expected_disk_id: disk.disk_id.clone(),
                expected_size_bytes: disk.size_bytes,
                expected_model: disk.model.clone(),
            },
            user: UserSpec {
                username: self.username.text().trim().to_owned(),
                full_name: self.full_name.text().trim().to_owned(),
                admin: self.admin,
            },
            source_image: None,
            alongside,
        })
    }

    fn rebuild_preview(&mut self) -> Result<(), (WidgetId, String)> {
        let plan = self
            .build_plan()
            .map_err(|msg| (WidgetId(ids::DISK_BASE), msg))?;
        if self.mock_disks
            && (plan.alongside.is_some() || !self.zoneinfo_dir().join(&self.timezone).is_file())
        {
            let disk = self
                .selected_disk()
                .expect("build_plan requires a selected disk");
            self.preview = Some(astra_install_core::plan::preview_plan(&plan, disk));
            return Ok(());
        }
        match validate_plan(&plan, &self.disks, &self.zoneinfo_dir()) {
            Ok(preview) => {
                self.preview = Some(preview);
                Ok(())
            }
            Err(errors) => {
                let first = &errors[0];
                let field_id = match first {
                    astra_install_core::ValidationError::InvalidFullName => ids::FULL_NAME,
                    astra_install_core::ValidationError::InvalidUsername(_) => ids::USERNAME,
                    astra_install_core::ValidationError::InvalidHostname(_) => ids::HOSTNAME,
                    _ => ids::NEXT,
                };
                Err((field_id, format_validation_error(&self.messages, first)))
            }
        }
    }

    fn validate_user_step(&mut self) -> Result<(), (WidgetId, String)> {
        let p1 = SecretString::new(self.password.text().to_owned());
        let p2 = SecretString::new(self.password_confirm.text().to_owned());
        if p1.expose().is_empty() {
            return Err((
                ids::PASSWORD,
                self.messages.get("installer-err-empty-password"),
            ));
        }
        if validate_password(&p1).is_err() {
            return Err((
                ids::PASSWORD,
                self.messages.get("installer-err-password-short"),
            ));
        }
        if p1.expose() != p2.expose() {
            return Err((
                ids::PASSWORD_CONFIRM,
                self.messages.get("installer-err-password-mismatch"),
            ));
        }
        self.rebuild_preview()
    }

    fn sync_focus_for_step(&mut self) {
        self.field_error = None;
        self.banner_error = None;
        let target = match self.step {
            Step::Language => match self.language.as_str() {
                "uk" => ids::LANG_UK,
                "ru" => ids::LANG_RU,
                _ => ids::LANG_EN,
            },
            Step::Region => ids::KEYMAP,
            Step::Disk => self
                .selected_disk
                .map(|i| WidgetId(ids::DISK_BASE + i as u64))
                .unwrap_or(ids::REFRESH_DISKS),
            Step::User => ids::FULL_NAME,
            Step::Confirm => ids::NEXT,
            Step::Installing => ids::BACK,
            Step::Complete => ids::REBOOT,
        };
        self.focus.borrow_mut().focus(target);
    }

    fn blur_passwords(&mut self, next_focus: Option<WidgetId>) {
        if next_focus != Some(ids::PASSWORD) {
            self.password.on_blur();
        }
        if next_focus != Some(ids::PASSWORD_CONFIRM) {
            self.password_confirm.on_blur();
        }
    }

    fn open_confirm_dialog(&mut self, settled: bool) {
        self.confirm_dialog_open = true;
        if settled || self.appearance.reduced_motion {
            self.confirm_dialog_anim.snap(1.0);
        } else {
            self.confirm_dialog_anim.snap(0.0);
            self.confirm_dialog_anim.set_target(1.0, 220.0, false);
        }
        self.focus.borrow_mut().push_trap(
            vec![(ids::DIALOG_CANCEL, true), (ids::DIALOG_CONFIRM, true)],
            Some(ids::DIALOG_CANCEL),
        );
    }

    fn close_confirm_dialog(&mut self) {
        self.confirm_dialog_open = false;
        self.confirm_dialog_anim
            .set_target(0.0, 180.0, self.appearance.reduced_motion);
        self.focus.borrow_mut().pop_trap();
    }

    fn start_installation(&mut self) {
        self.close_confirm_dialog();
        self.blur_passwords(None);
        let plan = match self.build_plan() {
            Ok(plan) => plan,
            Err(err) => {
                self.banner_error = Some(err);
                return;
            }
        };
        let secrets = InstallSecrets {
            user_password: SecretString::new(self.password.text().to_owned()),
        };
        self.password.clear_secret();
        self.password_confirm.clear_secret();

        let request = WorkerRequest {
            plan: plan.clone(),
            secrets,
        };
        let encoded = encode_worker_request(&request);
        drop(request);

        self.step = Step::Installing;
        self.install_stage = InstallStage::Preflight;
        self.install_percent = 2;
        self.install_anim
            .set_target(2.0, 260.0, self.appearance.reduced_motion);
        self.install_error = None;
        self.banner_error = None;
        self.sync_focus_for_step();

        let sender = self.sender.clone();
        thread::spawn(move || {
            run_worker_thread(plan, encoded, sender);
        });
    }

    fn open_keymap_menu(&mut self) {
        let anchor = self.hits.borrow().keymap_select;
        let items = KEYMAPS
            .iter()
            .enumerate()
            .map(|(idx, &(km, msg_key))| MenuItem {
                id: idx as u32,
                label: self.messages.get(msg_key),
                shortcut: None,
                icon: None,
                disabled: false,
                checked: self.keymap == km,
                separator_before: false,
            })
            .collect();
        self.open_menu = OpenMenu::Keymap;
        self.menu.open_at(anchor, items);
    }

    fn open_timezone_menu(&mut self) {
        let anchor = self.hits.borrow().timezone_select;
        let items = self
            .timezones
            .iter()
            .enumerate()
            .map(|(idx, tz)| MenuItem {
                id: idx as u32,
                label: tz.clone(),
                shortcut: None,
                icon: None,
                disabled: false,
                checked: self.timezone == *tz,
                separator_before: false,
            })
            .collect();
        self.open_menu = OpenMenu::Timezone;
        self.menu.open_at(anchor, items);
    }

    fn activate_menu_index(&mut self, idx: usize) {
        match self.open_menu {
            OpenMenu::Keymap => {
                if let Some(&(km, _)) = KEYMAPS.get(idx) {
                    self.keymap = km.to_owned();
                    self.region_customized = true;
                    notify_compositor_xkb(km);
                }
            }
            OpenMenu::Timezone => {
                if let Some(tz) = self.timezones.get(idx) {
                    self.timezone = tz.clone();
                    self.region_customized = true;
                }
            }
            OpenMenu::None => {}
        }
        self.open_menu = OpenMenu::None;
        self.menu.close();
    }

    fn go_next(&mut self) -> Action {
        match self.step {
            Step::Language => {
                self.step = Step::Region;
                self.sync_focus_for_step();
            }
            Step::Region => {
                self.step = Step::Disk;
                self.sync_focus_for_step();
            }
            Step::Disk => {
                if self.selected_disk().is_none() {
                    self.banner_error = Some(self.messages.get("installer-err-no-disk"));
                    return Action::Redraw;
                }
                if let Err(message) = self.alongside_plan() {
                    self.banner_error = Some(message);
                    self.focus.borrow_mut().focus(ids::ALONGSIDE_SIZE);
                    return Action::Redraw;
                }
                self.step = Step::User;
                self.sync_focus_for_step();
            }
            Step::User => {
                self.blur_passwords(None);
                match self.validate_user_step() {
                    Ok(()) => {
                        self.step = Step::Confirm;
                        self.sync_focus_for_step();
                    }
                    Err((id, msg)) => {
                        self.field_error = Some((id, msg.clone()));
                        self.banner_error = Some(msg);
                        self.focus.borrow_mut().focus(id);
                    }
                }
            }
            Step::Confirm => {
                self.open_confirm_dialog(false);
                return Action::Animate;
            }
            Step::Installing => {}
            Step::Complete => {
                if let Err(err) = trigger_reboot() {
                    self.banner_error = Some(err);
                }
            }
        }
        Action::Redraw
    }

    fn go_back(&mut self) -> Action {
        self.banner_error = None;
        self.field_error = None;
        self.open_menu = OpenMenu::None;
        self.menu.close();
        match self.step {
            Step::Language => {}
            Step::Region => {
                self.step = Step::Language;
                self.sync_focus_for_step();
            }
            Step::Disk => {
                self.step = Step::Region;
                self.sync_focus_for_step();
            }
            Step::User => {
                self.blur_passwords(None);
                self.step = Step::Disk;
                self.sync_focus_for_step();
            }
            Step::Confirm => {
                self.step = Step::User;
                self.sync_focus_for_step();
            }
            Step::Installing if self.install_error.is_some() => {
                self.install_error = None;
                self.step = Step::Confirm;
                self.sync_focus_for_step();
            }
            Step::Installing | Step::Complete => {}
        }
        Action::Redraw
    }

    fn active_text_mut(&mut self) -> Option<&mut TextInputState> {
        if self.confirm_dialog_open || self.open_menu != OpenMenu::None {
            return None;
        }
        if self.step == Step::Disk
            && self.alongside_selected
            && self.focus.borrow().is_focused(ids::ALONGSIDE_SIZE)
        {
            return Some(&mut self.alongside_size);
        }
        if self.step != Step::User {
            return None;
        }
        match self.focus.borrow().current() {
            Some(id) if id == ids::FULL_NAME => Some(&mut self.full_name),
            Some(id) if id == ids::USERNAME => Some(&mut self.username),
            Some(id) if id == ids::HOSTNAME => Some(&mut self.hostname),
            Some(id) if id == ids::PASSWORD => Some(&mut self.password),
            Some(id) if id == ids::PASSWORD_CONFIRM => Some(&mut self.password_confirm),
            _ => None,
        }
    }

    fn control_state(&self, id: WidgetId, rect: Rect, disabled: bool) -> ControlState {
        let hovered = self.pointer.is_some_and(|(px, py)| rect.contains(px, py));
        ControlState {
            hovered: hovered && !disabled,
            pressed: self.pressed_widget == Some(id) && hovered && !disabled,
            focused: self.focus.borrow().is_focused(id) && self.window_focused,
            disabled,
            loading: false,
            hover_t: None,
            press_t: None,
            pointer: self.pointer,
        }
    }

    fn widget_at(&self, x: i32, y: i32) -> Option<WidgetId> {
        let h = self.hits.borrow();
        if self.confirm_dialog_open {
            if h.dialog_cancel.is_some_and(|r| r.contains(x, y)) {
                return Some(ids::DIALOG_CANCEL);
            }
            if h.dialog_confirm.is_some_and(|r| r.contains(x, y)) {
                return Some(ids::DIALOG_CONFIRM);
            }
            return None;
        }
        if self.menu.is_visible() && h.menu_bounds.is_some_and(|r| r.contains(x, y)) {
            return Some(ids::MENU);
        }
        if h.close_btn.contains(x, y) {
            return Some(ids::CLOSE);
        }
        if h.minimize_btn.contains(x, y) {
            return Some(ids::MINIMIZE);
        }
        if h.maximize_btn.contains(x, y) {
            return Some(ids::MAXIMIZE);
        }
        if h.back_btn.2 > 0 && h.back_btn.contains(x, y) {
            return Some(ids::BACK);
        }
        if h.next_btn.2 > 0 && h.next_btn.contains(x, y) {
            return Some(ids::NEXT);
        }
        match self.step {
            Step::Language => {
                let lang_ids = [ids::LANG_EN, ids::LANG_UK, ids::LANG_RU];
                for (i, r) in h.lang_rows.iter().enumerate() {
                    if r.contains(x, y) {
                        return Some(lang_ids[i]);
                    }
                }
            }
            Step::Region => {
                if h.keymap_select.contains(x, y) {
                    return Some(ids::KEYMAP);
                }
                if h.timezone_select.contains(x, y) {
                    return Some(ids::TIMEZONE);
                }
            }
            Step::Disk => {
                if h.alongside_check.contains(x, y) {
                    return Some(ids::ALONGSIDE);
                }
                if h.alongside_size.contains(x, y) {
                    return Some(ids::ALONGSIDE_SIZE);
                }
                if h.refresh_btn.contains(x, y) {
                    return Some(ids::REFRESH_DISKS);
                }
                for (idx, row) in h.disk_rows.iter().enumerate() {
                    if row.is_some_and(|r| r.contains(x, y)) {
                        return Some(WidgetId(ids::DISK_BASE + idx as u64));
                    }
                }
            }
            Step::User => {
                if h.full_name_rect.contains(x, y) {
                    return Some(ids::FULL_NAME);
                }
                if h.username_rect.contains(x, y) {
                    return Some(ids::USERNAME);
                }
                if h.hostname_rect.contains(x, y) {
                    return Some(ids::HOSTNAME);
                }
                if h.password_rect.contains(x, y) {
                    return Some(ids::PASSWORD);
                }
                if h.password_confirm_rect.contains(x, y) {
                    return Some(ids::PASSWORD_CONFIRM);
                }
                if h.admin_check.contains(x, y) {
                    return Some(ids::ADMIN_CHECK);
                }
            }
            Step::Confirm => {}
            Step::Installing => {
                if self.install_error.is_some() && h.return_live_btn.contains(x, y) {
                    return Some(ids::RETURN_LIVE);
                }
            }
            Step::Complete => {
                if h.reboot_btn.contains(x, y) {
                    return Some(ids::REBOOT);
                }
                if h.return_live_btn.contains(x, y) {
                    return Some(ids::RETURN_LIVE);
                }
            }
        }
        None
    }

    fn activate_widget(&mut self, id: WidgetId, x: i32, y: i32) -> Action {
        if id == ids::CLOSE {
            if self.step == Step::Installing && self.install_error.is_none() {
                self.banner_error = Some(self.messages.get("installer-cannot-close-installing"));
                return Action::Redraw;
            }
            return Action::Close;
        }
        if id == ids::MINIMIZE {
            return Action::Minimize;
        }
        if id == ids::MAXIMIZE {
            return Action::ToggleMaximize;
        }
        if id == ids::DIALOG_CANCEL {
            self.close_confirm_dialog();
            return Action::Animate;
        }
        if id == ids::DIALOG_CONFIRM {
            self.start_installation();
            return Action::Animate;
        }
        if id == ids::BACK {
            return self.go_back();
        }
        if id == ids::NEXT {
            return self.go_next();
        }
        if id == ids::REBOOT {
            if let Err(err) = trigger_reboot() {
                self.banner_error = Some(err);
                return Action::Redraw;
            }
            return Action::Redraw;
        }
        if id == ids::RETURN_LIVE {
            return Action::Close;
        }
        if id == ids::LANG_EN {
            self.set_language("en");
            self.focus.borrow_mut().focus(id);
            return Action::Redraw;
        }
        if id == ids::LANG_UK {
            self.set_language("uk");
            self.focus.borrow_mut().focus(id);
            return Action::Redraw;
        }
        if id == ids::LANG_RU {
            self.set_language("ru");
            self.focus.borrow_mut().focus(id);
            return Action::Redraw;
        }
        if id == ids::KEYMAP {
            self.focus.borrow_mut().focus(id);
            if self.open_menu == OpenMenu::Keymap {
                self.open_menu = OpenMenu::None;
                self.menu.close_with_motion(self.appearance.reduced_motion);
            } else {
                self.open_keymap_menu();
            }
            return Action::Animate;
        }
        if id == ids::TIMEZONE {
            self.focus.borrow_mut().focus(id);
            if self.open_menu == OpenMenu::Timezone {
                self.open_menu = OpenMenu::None;
                self.menu.close_with_motion(self.appearance.reduced_motion);
            } else {
                self.open_timezone_menu();
            }
            return Action::Animate;
        }
        if id == ids::ALONGSIDE {
            if self.alongside_selected || self.alongside_layout.is_some() {
                self.alongside_selected = !self.alongside_selected;
                self.banner_error = None;
                if self.alongside_selected {
                    self.focus.borrow_mut().focus(ids::ALONGSIDE_SIZE);
                } else {
                    self.focus.borrow_mut().focus(ids::ALONGSIDE);
                }
            }
            return Action::Redraw;
        }
        if id == ids::ALONGSIDE_SIZE {
            self.focus.borrow_mut().focus(id);
            return Action::Redraw;
        }
        if id == ids::REFRESH_DISKS {
            self.refresh_disks();
            return Action::Redraw;
        }
        if id.0 >= ids::DISK_BASE && id.0 < ids::DISK_BASE + 16 {
            let idx = (id.0 - ids::DISK_BASE) as usize;
            if let Some(disk) = self.disks.get(idx)
                && check_disk_eligibility(disk).is_eligible()
            {
                self.selected_disk = Some(idx);
                self.refresh_alongside_layout();
                self.banner_error = None;
                self.focus.borrow_mut().focus(id);
            }
            return Action::Redraw;
        }
        if id == ids::PASSWORD {
            if self
                .hits
                .borrow()
                .password_reveal
                .is_some_and(|r| r.contains(x, y))
            {
                self.password.toggle_reveal();
            }
            self.blur_passwords(Some(ids::PASSWORD));
            self.focus.borrow_mut().focus(ids::PASSWORD);
            return Action::Redraw;
        }
        if id == ids::PASSWORD_CONFIRM {
            if self
                .hits
                .borrow()
                .password_confirm_reveal
                .is_some_and(|r| r.contains(x, y))
            {
                self.password_confirm.toggle_reveal();
            }
            self.blur_passwords(Some(ids::PASSWORD_CONFIRM));
            self.focus.borrow_mut().focus(ids::PASSWORD_CONFIRM);
            return Action::Redraw;
        }
        if matches!(id, ids::FULL_NAME | ids::USERNAME | ids::HOSTNAME) {
            self.blur_passwords(Some(id));
            self.focus.borrow_mut().focus(id);
            return Action::Redraw;
        }
        if id == ids::ADMIN_CHECK {
            self.admin = !self.admin;
            self.focus.borrow_mut().focus(id);
            return Action::Redraw;
        }
        Action::Redraw
    }

    fn keymap_display(&self) -> String {
        KEYMAPS
            .iter()
            .find(|&&(km, _)| km == self.keymap)
            .map(|&(_, key)| self.messages.get(key))
            .unwrap_or_else(|| self.keymap.clone())
    }
}

impl App for InstallerGui {
    type Message = GuiMessage;

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(w, h) => {
                self.size = (w, h);
                Action::Redraw
            }
            Event::Focus(focused) => {
                self.window_focused = focused;
                if !focused {
                    self.password.on_blur();
                    self.password_confirm.on_blur();
                    self.pressed_widget = None;
                }
                Action::Redraw
            }
            Event::Paste(text) => {
                if let Some(field) = self.active_text_mut() {
                    field.paste(&text);
                    Action::Redraw
                } else {
                    Action::Ignore
                }
            }
            Event::Message(GuiMessage::Worker(worker_event)) => {
                match worker_event {
                    WorkerEvent::StageStarted { stage, percent }
                    | WorkerEvent::StageCompleted { stage, percent } => {
                        self.install_stage = stage;
                        self.install_percent = percent;
                        self.install_anim.set_target(
                            f32::from(percent),
                            240.0,
                            self.appearance.reduced_motion,
                        );
                    }
                    WorkerEvent::Completed {
                        disk,
                        root_uuid: _,
                        efi_uuid: _,
                        machine_id: _,
                    } => {
                        self.install_percent = 100;
                        self.install_anim.snap(100.0);
                        self.completed_device = Some(disk);
                        self.completed_disk_state = Some(DiskWriteState::Installed);
                        self.step = Step::Complete;
                        self.sync_focus_for_step();
                    }
                    WorkerEvent::Failed {
                        stage,
                        disk_state,
                        message,
                    } => {
                        self.install_error = Some((stage, disk_state, message));
                        self.sync_focus_for_step();
                    }
                }
                Action::Animate
            }
            Event::Tick(dt) => {
                let d_anim = self.confirm_dialog_anim.advance(dt);
                let p_anim = self.install_anim.advance(dt);
                let m_anim = self.menu.tick(dt, self.appearance.reduced_motion);
                if d_anim || p_anim || m_anim {
                    Action::Animate
                } else {
                    Action::Redraw
                }
            }
            Event::Pointer(pointer, x, y) => {
                self.pointer = match pointer {
                    Pointer::Leave => None,
                    _ => Some((x, y)),
                };
                if self.menu.is_visible() {
                    self.menu.pointer = self.pointer;
                    let menu_rows = self.hits.borrow().menu_rows;
                    if let Some(idx) = menu_rows
                        .iter()
                        .position(|r| r.is_some_and(|r| r.contains(x, y)))
                        && self.menu.highlighted != Some(idx)
                    {
                        self.menu
                            .set_highlighted(Some(idx), self.appearance.reduced_motion);
                        return Action::Animate;
                    }
                }
                match pointer {
                    Pointer::Move => Action::Redraw,
                    Pointer::Leave => {
                        self.pressed_widget = None;
                        Action::Redraw
                    }
                    Pointer::Press => {
                        if self.menu.is_visible() {
                            let h = *self.hits.borrow();
                            if let Some(idx) = h
                                .menu_rows
                                .iter()
                                .position(|r| r.is_some_and(|rect| rect.contains(x, y)))
                            {
                                self.activate_menu_index(idx);
                                return Action::Redraw;
                            }
                            if h.menu_bounds.is_none_or(|b| !b.contains(x, y))
                                && !h.keymap_select.contains(x, y)
                                && !h.timezone_select.contains(x, y)
                            {
                                self.open_menu = OpenMenu::None;
                                self.menu.close();
                                return Action::Redraw;
                            }
                        }

                        let header_h = *self.hits.borrow();
                        if !self.confirm_dialog_open
                            && (0..HEADER_H).contains(&y)
                            && !header_h.close_btn.contains(x, y)
                            && !header_h.minimize_btn.contains(x, y)
                            && !header_h.maximize_btn.contains(x, y)
                        {
                            let now = std::time::Instant::now();
                            if self
                                .last_title_click
                                .is_some_and(|prev| now.duration_since(prev).as_millis() <= 400)
                            {
                                self.last_title_click = None;
                                return Action::ToggleMaximize;
                            }
                            self.last_title_click = Some(now);
                            return Action::Move;
                        }
                        self.pressed_widget = self.widget_at(x, y);
                        Action::Redraw
                    }
                    Pointer::Release => {
                        let released = self.widget_at(x, y);
                        let pressed = self.pressed_widget.take();
                        if let Some(id) = pressed
                            && released == Some(id)
                        {
                            return self.activate_widget(id, x, y);
                        }
                        Action::Redraw
                    }
                    Pointer::SecondaryPress => {
                        if self.menu.is_visible() {
                            self.open_menu = OpenMenu::None;
                            self.menu.close();
                            return Action::Redraw;
                        }
                        Action::Ignore
                    }
                    Pointer::Scroll(_) | Pointer::SecondaryRelease => Action::Ignore,
                }
            }
            Event::AppearanceChanged(appearance) => {
                self.appearance = appearance;
                self.theme = Theme::for_mode(appearance.mode);
                Action::Redraw
            }
            Event::Key(key, mods) => {
                if self.confirm_dialog_open {
                    return match key.keysym {
                        Keysym::Escape => {
                            self.close_confirm_dialog();
                            Action::Animate
                        }
                        Keysym::Tab => {
                            if mods.shift {
                                self.focus.borrow_mut().tab_prev();
                            } else {
                                self.focus.borrow_mut().tab_next();
                            }
                            Action::Redraw
                        }
                        Keysym::Left | Keysym::Right => {
                            self.focus.borrow_mut().tab_next();
                            Action::Redraw
                        }
                        Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                            let cur = self.focus.borrow().current();
                            match cur {
                                Some(id) if id == ids::DIALOG_CONFIRM => {
                                    self.start_installation();
                                    Action::Animate
                                }
                                _ => {
                                    self.close_confirm_dialog();
                                    Action::Animate
                                }
                            }
                        }
                        _ => Action::Ignore,
                    };
                }

                if self.menu.is_visible() {
                    return match key.keysym {
                        Keysym::Escape => {
                            self.open_menu = OpenMenu::None;
                            self.menu.close();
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
                        Keysym::Up | Keysym::ISO_Left_Tab => {
                            self.menu.move_up();
                            Action::Redraw
                        }
                        Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                            if let Some(idx) = self.menu.highlighted {
                                self.activate_menu_index(idx);
                            }
                            Action::Redraw
                        }
                        _ => Action::Ignore,
                    };
                }

                if let Some(field) = self.active_text_mut() {
                    match field.handle_key(&key, mods) {
                        TextKeyResult::Changed | TextKeyResult::CursorMoved => {
                            return Action::Redraw;
                        }
                        TextKeyResult::Copy(Some(text)) => return Action::Copy(text),
                        TextKeyResult::Copy(None) => return Action::Ignore,
                        TextKeyResult::RequestPaste => return Action::Paste,
                        TextKeyResult::Ignored => {}
                    }
                }

                match key.keysym {
                    Keysym::Tab => {
                        let next = {
                            let mut focus = self.focus.borrow_mut();
                            if mods.shift {
                                focus.tab_prev()
                            } else {
                                focus.tab_next()
                            }
                        };
                        self.blur_passwords(next);
                        Action::Redraw
                    }
                    Keysym::Up | Keysym::Down if self.step == Step::Language => {
                        let order = [ids::LANG_EN, ids::LANG_UK, ids::LANG_RU];
                        let cur = {
                            let focus = self.focus.borrow();
                            order
                                .iter()
                                .position(|id| focus.is_focused(*id))
                                .unwrap_or(0)
                        };
                        let next = if key.keysym == Keysym::Down {
                            (cur + 1) % order.len()
                        } else {
                            (cur + order.len() - 1) % order.len()
                        };
                        let code = LANGUAGES[next].0;
                        self.set_language(code);
                        self.focus.borrow_mut().focus(order[next]);
                        Action::Redraw
                    }
                    Keysym::Up | Keysym::Down
                        if self.step == Step::Disk && !self.disks.is_empty() =>
                    {
                        let eligible: Vec<usize> = self
                            .disks
                            .iter()
                            .enumerate()
                            .filter_map(|(idx, d)| {
                                check_disk_eligibility(d).is_eligible().then_some(idx)
                            })
                            .collect();
                        if !eligible.is_empty() {
                            let pos = self
                                .selected_disk
                                .and_then(|cur| eligible.iter().position(|i| *i == cur))
                                .unwrap_or(0);
                            let next = if key.keysym == Keysym::Down {
                                eligible[(pos + 1) % eligible.len()]
                            } else {
                                eligible[(pos + eligible.len() - 1) % eligible.len()]
                            };
                            self.selected_disk = Some(next);
                            self.refresh_alongside_layout();
                            self.focus
                                .borrow_mut()
                                .focus(WidgetId(ids::DISK_BASE + next as u64));
                        }
                        Action::Redraw
                    }
                    Keysym::space => {
                        let cur = self.focus.borrow().current();
                        if let Some(focused) = cur {
                            self.activate_widget(focused, 0, 0)
                        } else {
                            Action::Ignore
                        }
                    }
                    Keysym::Return | Keysym::KP_Enter => {
                        let cur = self.focus.borrow().current();
                        if let Some(focused) = cur {
                            if matches!(
                                focused,
                                ids::KEYMAP
                                    | ids::TIMEZONE
                                    | ids::REFRESH_DISKS
                                    | ids::ALONGSIDE
                                    | ids::BACK
                                    | ids::REBOOT
                                    | ids::RETURN_LIVE
                                    | ids::CLOSE
                            ) {
                                return self.activate_widget(focused, 0, 0);
                            }
                            if self.step == Step::User
                                && matches!(
                                    focused,
                                    ids::FULL_NAME | ids::USERNAME | ids::HOSTNAME | ids::PASSWORD
                                )
                            {
                                let next = self.focus.borrow_mut().tab_next();
                                self.blur_passwords(next);
                                return Action::Redraw;
                            }
                        }
                        self.go_next()
                    }
                    _ => Action::Ignore,
                }
            }
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        if !self.ready_announced.replace(true) {
            println!("AstraOS Installer ready");
        }
        let (win_w, win_h) = canvas.logical_size();
        let theme = self.theme;
        let appearance = self.appearance;
        let mut a11y = self.a11y.borrow_mut();
        a11y.begin_frame();
        self.focus.borrow_mut().begin_frame();

        let mut hits = HitRegions::default();
        canvas.window_chrome(win_w, win_h, HEADER_H, None, theme, appearance);

        let wc = draw_window_controls(
            canvas,
            &mut a11y,
            (14, (HEADER_H - 14) / 2),
            &WindowControlsSpec {
                close_id: ids::CLOSE,
                close_label: "Close",
                minimize_id: Some(ids::MINIMIZE),
                minimize_label: "Minimize",
                maximize_id: Some(ids::MAXIMIZE),
                maximize_label: "Zoom",
                window_focused: self.window_focused,
                pointer: self.pointer,
                pressed: self.pressed_widget.is_some_and(|id| {
                    id == ids::CLOSE || id == ids::MINIMIZE || id == ids::MAXIMIZE
                }),
            },
            theme,
            appearance,
        );
        let title = self.messages.get("installer-title");
        let title_x = wc.group_rect.0 + wc.group_rect.2 + 12;
        canvas.label(
            Rect(title_x, 0, (win_w - title_x - 20).max(80), HEADER_H),
            &title,
            Metrics::FONT_BODY,
            theme.text,
        );
        hits.close_btn = wc.close_rect;
        hits.minimize_btn = wc.minimize_rect.unwrap_or_default();
        hits.maximize_btn = wc.maximize_rect.unwrap_or_default();

        let narrow = win_w < NARROW_BREAKPOINT;
        let step_items: Vec<StepItem<'_>> = Step::ALL
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let state = if i < (self.step as usize) {
                    StepState::Completed
                } else if *s == self.step {
                    StepState::Active
                } else {
                    StepState::Upcoming
                };
                StepItem {
                    id: WidgetId(200 + i as u64),
                    label: &self.step_labels[i],
                    state,
                }
            })
            .collect();

        let content_bounds = if narrow {
            let compact = Rect(20, HEADER_H + 10, (win_w - 40).max(200), 42);
            draw_compact_steps(canvas, compact, &step_items, theme);
            Rect(
                20,
                compact.1 + compact.3 + 12,
                (win_w - 40).max(200),
                (win_h - (compact.1 + compact.3 + 12) - FOOTER_H).max(160),
            )
        } else {
            let sidebar = Rect(
                1,
                HEADER_H,
                (SIDEBAR_W - 1).max(0),
                (win_h - HEADER_H - 1).max(0),
            );
            let sidebar_tint = theme.background.mix(
                theme.sidebar,
                appearance.effective_glass_alpha(if theme.is_dark() { 215 } else { 225 }),
            );
            let inner_bounds = Rect(1, 1, (win_w - 2).max(0), (win_h - 2).max(0));
            canvas.with_clip(sidebar, |c| {
                c.rounded(
                    inner_bounds,
                    (Metrics::RADIUS_WINDOW - 1).max(0),
                    sidebar_tint,
                );
            });
            canvas.fill(
                Rect(SIDEBAR_W, HEADER_H, 1, (win_h - HEADER_H - 1).max(0)),
                theme.border,
            );
            canvas.label(
                Rect(16, HEADER_H + 14, SIDEBAR_W - 28, 20),
                &self.messages.get("installer-sidebar-heading"),
                Metrics::FONT_CAPTION,
                theme.secondary,
            );
            draw_step_sidebar(
                canvas,
                &mut a11y,
                Rect(
                    12,
                    HEADER_H + 42,
                    SIDEBAR_W - 24,
                    (win_h - HEADER_H - 54).max(120),
                ),
                &step_items,
                theme,
                appearance,
            );
            Rect(
                SIDEBAR_W + 28,
                HEADER_H + 20,
                (win_w - SIDEBAR_W - 56).max(240),
                (win_h - HEADER_H - FOOTER_H - 28).max(160),
            )
        };

        let (heading_key, subtitle_key) = match self.step {
            Step::Language => ("installer-heading-language", "installer-subtitle-language"),
            Step::Region => ("installer-heading-region", "installer-subtitle-region"),
            Step::Disk if self.alongside_layout.is_some() || self.alongside_selected => (
                "installer-heading-disk",
                "installer-alongside-disk-subtitle",
            ),
            Step::Disk => ("installer-heading-disk", "installer-subtitle-disk"),
            Step::User => ("installer-heading-user", "installer-subtitle-user"),
            Step::Confirm => ("installer-heading-confirm", "installer-subtitle-confirm"),
            Step::Installing if self.install_error.is_some() => {
                ("installer-heading-install", "installer-failure-subtitle")
            }
            Step::Installing => ("installer-heading-install", "installer-installing-subtitle"),
            Step::Complete if self.alongside_selected => {
                ("installer-heading-complete", "installer-alongside-complete")
            }
            Step::Complete => ("installer-heading-complete", "installer-complete-subtitle"),
        };
        canvas.label(
            Rect(content_bounds.0, content_bounds.1, content_bounds.2, 28),
            &self.messages.get(heading_key),
            Metrics::FONT_TITLE,
            theme.text,
        );
        let subtitle_lines = canvas.wrap_text(
            &self.messages.get(subtitle_key),
            content_bounds.2,
            Face::Interface,
            Metrics::FONT_SECONDARY,
        );
        let subtitle_h = (subtitle_lines.len().max(1) as i32) * 18 + 6;
        canvas.wrapped_text(
            Rect(
                content_bounds.0,
                content_bounds.1 + 32,
                content_bounds.2,
                subtitle_h,
            ),
            &self.messages.get(subtitle_key),
            Metrics::FONT_SECONDARY,
            18,
            theme.secondary,
        );
        let body = Rect(
            content_bounds.0,
            content_bounds.1 + 38 + subtitle_h,
            content_bounds.2,
            (content_bounds.3 - 38 - subtitle_h).max(100),
        );

        match self.step {
            Step::Language => {
                let lang_ids = [ids::LANG_EN, ids::LANG_UK, ids::LANG_RU];
                let mut y = body.1 + 8;
                for (idx, &(code, native_name)) in LANGUAGES.iter().enumerate() {
                    let row = Rect(body.0, y, body.2.min(460), 48);
                    let id = lang_ids[idx];
                    self.focus.borrow_mut().register(id, true);
                    canvas.card(
                        row,
                        Metrics::RADIUS_CARD,
                        theme,
                        false,
                        appearance.reduced_transparency,
                    );
                    if self.language == code {
                        canvas.stroke_rounded(row, Metrics::RADIUS_CARD, 2, theme.accent);
                    }
                    let radio_rect = Rect(row.0 + 16, row.1 + 6, row.2 - 32, row.3 - 12);
                    draw_radio(
                        canvas,
                        &mut a11y,
                        radio_rect,
                        &ToggleSpec {
                            id,
                            label: native_name,
                            checked: self.language == code,
                            indeterminate: false,
                            progress: None,
                            lift: None,
                            state: self.control_state(id, row, false),
                        },
                        theme,
                    );
                    hits.lang_rows[idx] = row;
                    y += 58;
                }
            }
            Step::Region => {
                let field_w = body.2.min(460);
                let km_rect = Rect(body.0, body.1 + 6, field_w, 64);
                self.focus.borrow_mut().register(ids::KEYMAP, true);
                let km_box = draw_select(
                    canvas,
                    &mut a11y,
                    km_rect,
                    &SelectSpec {
                        id: ids::KEYMAP,
                        label: &self.messages.get("installer-label-keymap"),
                        value: &self.keymap_display(),
                        size: ControlSize::Large,
                        state: self.control_state(ids::KEYMAP, km_rect, false),
                        open: self.open_menu == OpenMenu::Keymap,
                    },
                    theme,
                    appearance,
                );
                hits.keymap_select = km_box;

                let tz_rect = Rect(body.0, body.1 + 88, field_w, 64);
                self.focus.borrow_mut().register(ids::TIMEZONE, true);
                let tz_box = draw_select(
                    canvas,
                    &mut a11y,
                    tz_rect,
                    &SelectSpec {
                        id: ids::TIMEZONE,
                        label: &self.messages.get("installer-label-timezone"),
                        value: &self.timezone,
                        size: ControlSize::Large,
                        state: self.control_state(ids::TIMEZONE, tz_rect, false),
                        open: self.open_menu == OpenMenu::Timezone,
                    },
                    theme,
                    appearance,
                );
                hits.timezone_select = tz_box;
            }
            Step::Disk => {
                let refresh_w = 176.min(body.2 / 3).max(132);
                let refresh_rect = Rect(
                    body.0 + body.2 - refresh_w,
                    body.1,
                    refresh_w,
                    Metrics::CONTROL_DEFAULT,
                );
                self.focus.borrow_mut().register(ids::REFRESH_DISKS, true);
                draw_button(
                    canvas,
                    &mut a11y,
                    refresh_rect,
                    &ButtonSpec {
                        id: ids::REFRESH_DISKS,
                        label: &self.messages.get("installer-btn-refresh"),
                        variant: ButtonVariant::Secondary,
                        size: ControlSize::Default,
                        icon: None,
                        state: self.control_state(ids::REFRESH_DISKS, refresh_rect, false),
                        spinner_tick: 0,
                    },
                    theme,
                    appearance,
                );
                hits.refresh_btn = refresh_rect;

                if self.alongside_selected || self.alongside_layout.is_some() {
                    let check = Rect(body.0, body.1, body.2 - refresh_w - 8, 36);
                    self.focus.borrow_mut().register(ids::ALONGSIDE, true);
                    draw_checkbox(
                        canvas,
                        &mut a11y,
                        check,
                        &ToggleSpec {
                            id: ids::ALONGSIDE,
                            label: &self.messages.get("installer-alongside-option"),
                            checked: self.alongside_selected,
                            indeterminate: false,
                            progress: None,
                            lift: None,
                            state: self.control_state(ids::ALONGSIDE, check, false),
                        },
                        theme,
                    );
                    hits.alongside_check = check;
                }
                let mut disk_y = body.1 + 44;
                if self.alongside_selected {
                    let size = Rect(body.0, disk_y, body.2.min(350), 62);
                    self.focus.borrow_mut().register(ids::ALONGSIDE_SIZE, true);
                    draw_text_field(
                        canvas,
                        &mut a11y,
                        size,
                        &self.alongside_size,
                        &TextFieldSpec {
                            id: ids::ALONGSIDE_SIZE,
                            label: &self.messages.get("installer-alongside-size"),
                            placeholder: "",
                            error: None,
                            size: ControlSize::Default,
                            focused: self.focus.borrow().is_focused(ids::ALONGSIDE_SIZE)
                                && self.window_focused,
                            disabled: false,
                            reveal_hovered: false,
                        },
                        theme,
                        appearance,
                    );
                    hits.alongside_size = size;
                    disk_y += 66;
                }

                if self.disks.is_empty() {
                    draw_alert(
                        canvas,
                        &mut a11y,
                        Rect(body.0, body.1 + 48, body.2, 68),
                        ids::ALERT,
                        AlertKind::Warning,
                        &self.messages.get("installer-label-no-disks"),
                        theme,
                    );
                } else {
                    let mut y = disk_y;
                    for (idx, disk) in self.disks.iter().take(hits.disk_rows.len()).enumerate() {
                        let eligibility = check_disk_eligibility(disk);
                        let eligible = eligibility.is_eligible();
                        let selected = self.selected_disk == Some(idx);
                        let row = Rect(body.0, y, body.2, 68);
                        let id = WidgetId(ids::DISK_BASE + idx as u64);
                        self.focus.borrow_mut().register(id, eligible);
                        canvas.card(
                            row,
                            Metrics::RADIUS_CARD,
                            theme,
                            selected,
                            appearance.reduced_transparency,
                        );
                        if selected && eligible {
                            canvas.stroke_rounded(row, Metrics::RADIUS_CARD, 2, theme.accent);
                        }

                        let headline = self.messages.get_with_args(
                            "installer-disk-entry",
                            &[
                                ("device", &disk.device_path),
                                ("model", &disk.model),
                                ("size", &format_size_gib(disk.size_bytes)),
                            ],
                        );
                        let badge_text = if eligible {
                            self.messages.get("installer-label-eligible")
                        } else {
                            eligibility
                                .reasons()
                                .first()
                                .map(|r| reject_reason_label(&self.messages, r))
                                .unwrap_or_else(|| self.messages.get("installer-label-ineligible"))
                        };

                        draw_radio(
                            canvas,
                            &mut a11y,
                            Rect(row.0 + 16, row.1 + 8, (row.2 - 170).max(160), 26),
                            &ToggleSpec {
                                id,
                                label: &headline,
                                checked: selected,
                                indeterminate: false,
                                progress: None,
                                lift: None,
                                state: self.control_state(id, row, !eligible),
                            },
                            theme,
                        );
                        let meta = self.messages.get_with_args(
                            "installer-disk-meta",
                            &[("disk-id", &disk.disk_id), ("transport", &disk.transport)],
                        );
                        canvas.label(
                            Rect(row.0 + 44, row.1 + 38, (row.2 - 220).max(120), 20),
                            &meta,
                            Metrics::FONT_CAPTION,
                            theme.secondary,
                        );
                        let badge_tone = if eligible {
                            theme.success
                        } else {
                            theme.warning
                        };
                        let badge_w = canvas
                            .measure_text(&badge_text, Face::Interface, Metrics::FONT_CAPTION)
                            .min(row.2 / 2 - 16);
                        canvas.label(
                            Rect(row.0 + row.2 - badge_w - 16, row.1 + 38, badge_w, 20),
                            &badge_text,
                            Metrics::FONT_CAPTION,
                            badge_tone,
                        );
                        hits.disk_rows[idx] = Some(row);
                        y += 76;
                    }
                }
            }
            Step::User => {
                let col_w = ((body.2 - 16) / 2).max(200);
                let left_x = body.0;
                let right_x = body.0 + col_w + 16;

                let fn_rect = Rect(left_x, body.1, col_w, 74);
                let un_rect = Rect(right_x, body.1, col_w, 74);
                let host_rect = Rect(left_x, body.1 + 86, body.2, 74);
                let pw_rect = Rect(left_x, body.1 + 172, col_w, 74);
                let pw2_rect = Rect(right_x, body.1 + 172, col_w, 74);
                let admin_rect = Rect(left_x, body.1 + 256, body.2, 28);

                for id in [
                    ids::FULL_NAME,
                    ids::USERNAME,
                    ids::HOSTNAME,
                    ids::PASSWORD,
                    ids::PASSWORD_CONFIRM,
                    ids::ADMIN_CHECK,
                ] {
                    self.focus.borrow_mut().register(id, true);
                }

                let err_for = |target: WidgetId| -> Option<&str> {
                    self.field_error
                        .as_ref()
                        .and_then(|(id, msg)| (*id == target).then_some(msg.as_str()))
                };

                draw_text_field(
                    canvas,
                    &mut a11y,
                    fn_rect,
                    &self.full_name,
                    &TextFieldSpec {
                        id: ids::FULL_NAME,
                        label: &self.messages.get("installer-label-fullname"),
                        placeholder: &self.messages.get("installer-placeholder-fullname"),
                        error: err_for(ids::FULL_NAME),
                        size: ControlSize::Default,
                        focused: self.focus.borrow().is_focused(ids::FULL_NAME)
                            && self.window_focused,
                        disabled: false,
                        reveal_hovered: false,
                    },
                    theme,
                    appearance,
                );
                draw_text_field(
                    canvas,
                    &mut a11y,
                    un_rect,
                    &self.username,
                    &TextFieldSpec {
                        id: ids::USERNAME,
                        label: &self.messages.get("installer-label-username"),
                        placeholder: &self.messages.get("installer-placeholder-username"),
                        error: err_for(ids::USERNAME),
                        size: ControlSize::Default,
                        focused: self.focus.borrow().is_focused(ids::USERNAME)
                            && self.window_focused,
                        disabled: false,
                        reveal_hovered: false,
                    },
                    theme,
                    appearance,
                );
                draw_text_field(
                    canvas,
                    &mut a11y,
                    host_rect,
                    &self.hostname,
                    &TextFieldSpec {
                        id: ids::HOSTNAME,
                        label: &self.messages.get("installer-label-hostname"),
                        placeholder: &self.messages.get("installer-placeholder-hostname"),
                        error: err_for(ids::HOSTNAME),
                        size: ControlSize::Default,
                        focused: self.focus.borrow().is_focused(ids::HOSTNAME)
                            && self.window_focused,
                        disabled: false,
                        reveal_hovered: false,
                    },
                    theme,
                    appearance,
                );

                let pw_rev = draw_text_field(
                    canvas,
                    &mut a11y,
                    pw_rect,
                    &self.password,
                    &TextFieldSpec {
                        id: ids::PASSWORD,
                        label: &self.messages.get("installer-label-password"),
                        placeholder: &self.messages.get("installer-placeholder-password"),
                        error: err_for(ids::PASSWORD),
                        size: ControlSize::Default,
                        focused: self.focus.borrow().is_focused(ids::PASSWORD)
                            && self.window_focused,
                        disabled: false,
                        reveal_hovered: self.hits.borrow().password_reveal.is_some_and(|r| {
                            self.pointer.is_some_and(|(px, py)| r.contains(px, py))
                        }),
                    },
                    theme,
                    appearance,
                );
                let pw2_rev = draw_text_field(
                    canvas,
                    &mut a11y,
                    pw2_rect,
                    &self.password_confirm,
                    &TextFieldSpec {
                        id: ids::PASSWORD_CONFIRM,
                        label: &self.messages.get("installer-label-password-confirm"),
                        placeholder: &self.messages.get("installer-placeholder-password-confirm"),
                        error: err_for(ids::PASSWORD_CONFIRM),
                        size: ControlSize::Default,
                        focused: self.focus.borrow().is_focused(ids::PASSWORD_CONFIRM)
                            && self.window_focused,
                        disabled: false,
                        reveal_hovered: self.hits.borrow().password_confirm_reveal.is_some_and(
                            |r| self.pointer.is_some_and(|(px, py)| r.contains(px, py)),
                        ),
                    },
                    theme,
                    appearance,
                );
                draw_checkbox(
                    canvas,
                    &mut a11y,
                    admin_rect,
                    &ToggleSpec {
                        id: ids::ADMIN_CHECK,
                        label: &self.messages.get("installer-label-admin"),
                        checked: self.admin,
                        indeterminate: false,
                        progress: None,
                        lift: None,
                        state: self.control_state(ids::ADMIN_CHECK, admin_rect, false),
                    },
                    theme,
                );

                hits.full_name_rect = fn_rect;
                hits.username_rect = un_rect;
                hits.hostname_rect = host_rect;
                hits.password_rect = pw_rect;
                hits.password_reveal = pw_rev;
                hits.password_confirm_rect = pw2_rect;
                hits.password_confirm_reveal = pw2_rev;
                hits.admin_check = admin_rect;
            }
            Step::Confirm => {
                let summary_card = Rect(body.0, body.1, body.2, 232);
                canvas.card(
                    summary_card,
                    Metrics::RADIUS_CARD,
                    theme,
                    false,
                    appearance.reduced_transparency,
                );

                let lang_name = LANGUAGES
                    .iter()
                    .find(|&&(c, _)| c == self.language)
                    .map_or("English", |&(_, name)| name);
                let lang_val = format!(
                    "{lang_name} ({})",
                    default_locale_for_language(&self.language)
                );
                let km_val = format!("{} ({})", self.keymap, default_console_keymap(&self.keymap));
                let user_val = format!(
                    "{} <{}> @ {}",
                    self.full_name.text().trim(),
                    self.username.text().trim(),
                    self.hostname.text().trim()
                );

                let mut rows = vec![
                    (self.messages.get("installer-summary-language"), lang_val),
                    (self.messages.get("installer-summary-keymap"), km_val),
                    (
                        self.messages.get("installer-summary-timezone"),
                        self.timezone.clone(),
                    ),
                    (self.messages.get("installer-summary-account"), user_val),
                ];
                if let Some(preview) = &self.preview {
                    let disk_line = format!(
                        "{} ({}, {}, ID: {})",
                        preview.target.device_path,
                        preview.target.model,
                        preview.summary_size,
                        preview.target.disk_id
                    );
                    rows.push((self.messages.get("installer-step-disk"), disk_line));
                    if let Some(alongside) = &preview.alongside {
                        rows.push((
                            self.messages.get("installer-alongside-option"),
                            self.messages.get_with_args(
                                "installer-alongside-summary",
                                &[("size", &alongside.size_gib.to_string())],
                            ),
                        ));
                    } else {
                        rows.push((
                            self.messages.get("installer-partitions-header"),
                            self.messages.get("installer-partition-efi"),
                        ));
                        rows.push((String::new(), self.messages.get("installer-partition-root")));
                    }
                }

                let mut ry = summary_card.1 + 12;
                for (label, value) in rows {
                    if !label.is_empty() {
                        canvas.label(
                            Rect(summary_card.0 + 16, ry, 180, 22),
                            &label,
                            Metrics::FONT_CAPTION,
                            theme.secondary,
                        );
                    }
                    canvas.label(
                        Rect(
                            summary_card.0 + 202,
                            ry,
                            (summary_card.2 - 218).max(120),
                            22,
                        ),
                        &value,
                        Metrics::FONT_SECONDARY,
                        theme.text,
                    );
                    ry += 29;
                }

                let warning_text = if let Some(preview) = &self.preview {
                    alongside_warning(&self.messages, preview).unwrap_or_else(|| {
                        self.messages.get_with_args(
                            "installer-erase-warning",
                            &[
                                ("device", &preview.target.device_path),
                                ("model", &preview.target.model),
                                ("size", &preview.summary_size),
                                ("disk-id", &preview.target.disk_id),
                            ],
                        )
                    })
                } else {
                    self.messages.get("installer-err-no-disk")
                };
                draw_alert(
                    canvas,
                    &mut a11y,
                    Rect(body.0, summary_card.1 + summary_card.3 + 12, body.2, 74),
                    ids::ALERT,
                    AlertKind::Error,
                    &warning_text,
                    theme,
                );
            }
            Step::Installing => {
                let stage_msg = self
                    .messages
                    .get(&format!("installer-stage-{}", self.install_stage.as_slug()));
                let progress_rect = Rect(body.0, body.1 + 12, body.2, 42);
                draw_progress(
                    canvas,
                    &mut a11y,
                    progress_rect,
                    &ProgressSpec {
                        id: ids::PROGRESS,
                        label: &stage_msg,
                        percent: self.install_anim.value().round().clamp(0.0, 100.0) as u8,
                        indeterminate_tick: None,
                    },
                    theme,
                );

                if let Some((failed_stage, disk_state, err_msg)) = &self.install_error {
                    let stage_name = stage_label(&self.messages, *failed_stage);
                    let state_name = disk_state_label(&self.messages, *disk_state);
                    let full_err = self.messages.get_with_args(
                        "installer-failed",
                        &[
                            ("stage", &stage_name),
                            ("error", err_msg),
                            ("state", &state_name),
                        ],
                    );
                    draw_alert(
                        canvas,
                        &mut a11y,
                        Rect(body.0, body.1 + 78, body.2, 92),
                        ids::ALERT,
                        AlertKind::Error,
                        &full_err,
                        theme,
                    );
                    let ret_rect = Rect(
                        body.0,
                        body.1 + 188,
                        240.min(body.2),
                        Metrics::CONTROL_LARGE,
                    );
                    self.focus.borrow_mut().register(ids::RETURN_LIVE, true);
                    draw_button(
                        canvas,
                        &mut a11y,
                        ret_rect,
                        &ButtonSpec {
                            id: ids::RETURN_LIVE,
                            label: &self.messages.get("installer-btn-return-live"),
                            variant: ButtonVariant::Secondary,
                            size: ControlSize::Large,
                            icon: None,
                            state: self.control_state(ids::RETURN_LIVE, ret_rect, false),
                            spinner_tick: 0,
                        },
                        theme,
                        appearance,
                    );
                    hits.return_live_btn = ret_rect;
                }
            }
            Step::Complete => {
                let device = self
                    .completed_device
                    .as_deref()
                    .or_else(|| self.selected_disk().map(|d| d.device_path.as_str()))
                    .unwrap_or("/dev/vda");
                let state_str = disk_state_label(
                    &self.messages,
                    self.completed_disk_state
                        .unwrap_or(DiskWriteState::Installed),
                );
                let ok_msg = self.messages.get_with_args(
                    "installer-completed",
                    &[("device", device), ("state", &state_str)],
                );
                draw_alert(
                    canvas,
                    &mut a11y,
                    Rect(body.0, body.1 + 12, body.2, 82),
                    ids::ALERT,
                    AlertKind::Success,
                    &ok_msg,
                    theme,
                );
                let reboot_w = 220.min(body.2);
                let reboot_rect = Rect(body.0, body.1 + 114, reboot_w, Metrics::CONTROL_LARGE);
                self.focus.borrow_mut().register(ids::REBOOT, true);
                draw_button(
                    canvas,
                    &mut a11y,
                    reboot_rect,
                    &ButtonSpec {
                        id: ids::REBOOT,
                        label: &self.messages.get("installer-btn-reboot"),
                        variant: ButtonVariant::Primary,
                        size: ControlSize::Large,
                        icon: None,
                        state: self.control_state(ids::REBOOT, reboot_rect, false),
                        spinner_tick: 0,
                    },
                    theme,
                    appearance,
                );
                hits.reboot_btn = reboot_rect;

                let live_rect = Rect(
                    body.0 + reboot_w + 12,
                    body.1 + 114,
                    240.min((body.2 - reboot_w - 12).max(120)),
                    Metrics::CONTROL_LARGE,
                );
                self.focus.borrow_mut().register(ids::RETURN_LIVE, true);
                draw_button(
                    canvas,
                    &mut a11y,
                    live_rect,
                    &ButtonSpec {
                        id: ids::RETURN_LIVE,
                        label: &self.messages.get("installer-btn-return-live"),
                        variant: ButtonVariant::Secondary,
                        size: ControlSize::Large,
                        icon: None,
                        state: self.control_state(ids::RETURN_LIVE, live_rect, false),
                        spinner_tick: 0,
                    },
                    theme,
                    appearance,
                );
                hits.return_live_btn = live_rect;
            }
        }

        if let Some(err) = &self.banner_error
            && self.step != Step::Installing
        {
            draw_alert(
                canvas,
                &mut a11y,
                Rect(
                    content_bounds.0,
                    win_h - FOOTER_H - 58,
                    content_bounds.2,
                    48,
                ),
                ids::ALERT,
                AlertKind::Error,
                err,
                theme,
            );
        }

        let footer_top = win_h - FOOTER_H;
        canvas.fill(
            Rect(if narrow { 0 } else { SIDEBAR_W + 1 }, footer_top, win_w, 1),
            theme.border,
        );
        let btn_y = footer_top + (FOOTER_H - Metrics::CONTROL_LARGE) / 2;
        let show_back = match self.step {
            Step::Region | Step::Disk | Step::User | Step::Confirm => true,
            Step::Installing => self.install_error.is_some(),
            Step::Language | Step::Complete => false,
        };
        if show_back {
            let back_rect = Rect(content_bounds.0, btn_y, 132, Metrics::CONTROL_LARGE);
            self.focus.borrow_mut().register(ids::BACK, true);
            draw_button(
                canvas,
                &mut a11y,
                back_rect,
                &ButtonSpec {
                    id: ids::BACK,
                    label: &self.messages.get("installer-btn-back"),
                    variant: ButtonVariant::Secondary,
                    size: ControlSize::Large,
                    icon: None,
                    state: self.control_state(ids::BACK, back_rect, false),
                    spinner_tick: 0,
                },
                theme,
                appearance,
            );
            hits.back_btn = back_rect;
        }

        if matches!(
            self.step,
            Step::Language | Step::Region | Step::Disk | Step::User | Step::Confirm
        ) {
            let next_w = if self.step == Step::Confirm { 196 } else { 156 };
            let next_rect = Rect(
                content_bounds.0 + content_bounds.2 - next_w,
                btn_y,
                next_w,
                Metrics::CONTROL_LARGE,
            );
            let next_disabled = self.step == Step::Disk && self.selected_disk().is_none();
            let (next_label, next_variant) = if self.step == Step::Confirm {
                (
                    self.messages.get("installer-btn-install"),
                    ButtonVariant::Danger,
                )
            } else {
                (
                    self.messages.get("installer-btn-next"),
                    ButtonVariant::Primary,
                )
            };
            self.focus.borrow_mut().register(ids::NEXT, !next_disabled);
            draw_button(
                canvas,
                &mut a11y,
                next_rect,
                &ButtonSpec {
                    id: ids::NEXT,
                    label: &next_label,
                    variant: next_variant,
                    size: ControlSize::Large,
                    icon: None,
                    state: self.control_state(ids::NEXT, next_rect, next_disabled),
                    spinner_tick: 0,
                },
                theme,
                appearance,
            );
            hits.next_btn = next_rect;
        }

        if self.menu.is_visible()
            && let Some((bounds, rows)) =
                draw_menu(canvas, &mut a11y, ids::MENU, &self.menu, theme, appearance)
        {
            hits.menu_bounds = Some(bounds);
            for (idx, row) in rows.into_iter().take(hits.menu_rows.len()).enumerate() {
                hits.menu_rows[idx] = Some(row);
            }
        }

        if self.confirm_dialog_open || self.confirm_dialog_anim.value() > 0.01 {
            let alongside = self
                .preview
                .as_ref()
                .is_some_and(|preview| preview.alongside.is_some());
            let body_msg = if let Some(preview) = &self.preview {
                alongside_warning(&self.messages, preview).unwrap_or_else(|| {
                    self.messages.get_with_args(
                        "installer-dialog-erase-body",
                        &[
                            ("device", &preview.target.device_path),
                            ("model", &preview.target.model),
                            ("size", &preview.summary_size),
                            ("disk-id", &preview.target.disk_id),
                        ],
                    )
                })
            } else {
                self.messages.get("installer-err-no-disk")
            };
            let layout = draw_dialog(
                canvas,
                &mut a11y,
                &DialogSpec {
                    id: ids::DIALOG,
                    cancel_id: ids::DIALOG_CANCEL,
                    confirm_id: ids::DIALOG_CONFIRM,
                    title: &self.messages.get(if alongside {
                        "installer-dialog-alongside-title"
                    } else {
                        "installer-dialog-erase-title"
                    }),
                    body: &body_msg,
                    cancel_label: &self.messages.get("installer-btn-cancel"),
                    confirm_label: &self.messages.get(if alongside {
                        "installer-btn-alongside-confirm"
                    } else {
                        "installer-btn-erase-confirm"
                    }),
                    dangerous: true,
                    open_progress: self.confirm_dialog_anim.value(),
                    pointer: self.pointer,
                    cancel_state: self.control_state(
                        ids::DIALOG_CANCEL,
                        hits.dialog_cancel.unwrap_or_default(),
                        false,
                    ),
                    confirm_state: self.control_state(
                        ids::DIALOG_CONFIRM,
                        hits.dialog_confirm.unwrap_or_default(),
                        false,
                    ),
                },
                theme,
                appearance,
            );
            hits.dialog_cancel = Some(layout.cancel_rect);
            hits.dialog_confirm = Some(layout.confirm_rect);
        }

        *self.hits.borrow_mut() = hits;
    }
}

fn load_step_labels(messages: &Messages) -> [String; 7] {
    [
        messages.get("installer-step-language"),
        messages.get("installer-step-region"),
        messages.get("installer-step-disk"),
        messages.get("installer-step-user"),
        messages.get("installer-step-confirm"),
        messages.get("installer-step-install"),
        messages.get("installer-step-complete"),
    ]
}

fn normalize_language(raw: &str) -> &'static str {
    match raw.split(['_', '-', '.', '@']).next() {
        Some("uk") => "uk",
        Some("ru") => "ru",
        _ => "en",
    }
}

fn discover_timezones(mock: bool) -> Vec<String> {
    let zoneinfo = Path::new("/usr/share/zoneinfo");
    let available: Vec<String> = CANDIDATE_TIMEZONES
        .iter()
        .filter(|&&tz| mock || zoneinfo.join(tz).is_file())
        .map(|&tz| tz.to_owned())
        .collect();
    if available.is_empty() {
        vec!["UTC".to_owned()]
    } else {
        available
    }
}

fn default_timezone_for_language(lang: &str, available: &[String]) -> String {
    let preferred = match lang {
        "uk" => "Europe/Kyiv",
        "ru" => "Europe/Moscow",
        _ => "UTC",
    };
    if available.iter().any(|tz| tz == preferred) {
        preferred.to_owned()
    } else {
        available
            .first()
            .cloned()
            .unwrap_or_else(|| "UTC".to_owned())
    }
}

fn notify_compositor_xkb(layout: &str) {
    let Some(path) = std::env::var_os("ASTRA_COMPOSITOR_CTL") else {
        return;
    };
    if let Ok(mut stream) = UnixStream::connect(path) {
        let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
        let _ = writeln!(stream, "set-xkb {layout}");
    }
}

fn trigger_reboot() -> Result<(), String> {
    let output = Command::new("systemctl")
        .args(["reboot", "--no-block"])
        .output()
        .map_err(|err| format!("reboot failed: {err}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        let detail = if stderr.is_empty() {
            format!("exit {}", output.status)
        } else {
            stderr
        };
        return Err(format!("reboot failed: {detail}"));
    }
    Ok(())
}

fn run_worker_thread(
    plan: InstallPlan,
    mut encoded_request: String,
    sender: channel::Sender<GuiMessage>,
) {
    let mut cmd = if let Ok(custom) = std::env::var("ASTRA_INSTALL_WORKER")
        && !custom.is_empty()
    {
        Command::new(custom)
    } else if unsafe { libc::geteuid() } == 0 {
        Command::new("/usr/bin/astra-install-worker")
    } else {
        let mut sudo = Command::new("sudo");
        sudo.args(["-n", "/usr/bin/astra-install-worker"]);
        sudo
    };

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            wipe_string(&mut encoded_request);
            let _ = sender.send(GuiMessage::Worker(WorkerEvent::Failed {
                stage: InstallStage::Preflight,
                disk_state: DiskWriteState::Untouched,
                message: format!("failed starting worker: {err}"),
            }));
            return;
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(encoded_request.as_bytes());
        drop(stdin);
    }
    wipe_string(&mut encoded_request);

    let mut final_event = None;
    let mut reached_destructive_stage = false;
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if let Some(event) = parse_worker_event(&line) {
                match &event {
                    WorkerEvent::StageStarted { stage, .. } => {
                        if *stage != InstallStage::Preflight {
                            reached_destructive_stage = true;
                        }
                    }
                    WorkerEvent::Completed { .. } | WorkerEvent::Failed { .. } => {
                        final_event = Some(event.clone());
                    }
                    _ => {}
                }
                let _ = sender.send(GuiMessage::Worker(event));
            }
        }
    }

    let status = child.wait();
    if final_event.is_none() {
        let code = status.map_or(1, |s| s.code().unwrap_or(1));
        let disk_state = if reached_destructive_stage {
            DiskWriteState::ModifiedIncomplete
        } else {
            DiskWriteState::Untouched
        };
        let _ = sender.send(GuiMessage::Worker(WorkerEvent::Failed {
            stage: InstallStage::Preflight,
            disk_state,
            message: format!(
                "installer worker terminated unexpectedly on {} (exit {code})",
                plan.disk.device_path
            ),
        }));
    }
}

fn wipe_string(secret: &mut str) {
    unsafe {
        for byte in secret.as_bytes_mut() {
            std::ptr::write_volatile(byte, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app(locale: &str) -> InstallerGui {
        let (sender, _rx) = channel::channel();
        InstallerGui::new(Some(locale), Some(ThemeMode::Light), true, sender)
    }

    #[test]
    fn switches_language_live_and_preserves_independent_region_edits() {
        let mut app = test_app("en");
        assert_eq!(app.language, "en");
        assert_eq!(app.keymap, "us");

        app.set_language("uk");
        assert_eq!(app.language, "uk");
        assert_eq!(app.keymap, "us,ua");
        assert_eq!(app.messages.get("installer-step-disk"), "Цільовий диск");

        app.region_customized = true;
        app.keymap = "us".to_owned();
        app.timezone = "UTC".to_owned();
        app.set_language("ru");
        assert_eq!(app.keymap, "us");
        assert_eq!(app.timezone, "UTC");
        assert_eq!(app.messages.get("installer-step-disk"), "Целевой диск");
    }

    #[test]
    fn blurs_and_remasks_password_and_focuses_invalid_user_field() {
        let mut app = test_app("en");
        app.step = Step::User;
        app.password.set_text("Secret42");
        app.password.revealed = true;
        app.password_confirm.set_text("Different");
        app.password_confirm.revealed = true;
        app.full_name.set_text("Alex Novak");
        app.username.set_text("alex");

        let _ = app.event(Event::Focus(false));
        assert!(!app.password.revealed);
        assert!(!app.password_confirm.revealed);

        let _ = app.go_next();
        assert_eq!(app.step, Step::User);
        assert_eq!(app.focus.borrow().current(), Some(ids::PASSWORD_CONFIRM));
        assert_eq!(app.username.text(), "alex");
    }

    #[test]
    fn destructive_confirmation_dialog_focuses_cancel_first() {
        let mut app = test_app("uk");
        app.prepare_snapshot_state(5, true);
        assert!(app.confirm_dialog_open);
        assert_eq!(app.focus.borrow().current(), Some(ids::DIALOG_CANCEL));
    }

    #[test]
    fn renders_offscreen_snapshots_in_three_languages() {
        for lang in ["en", "uk", "ru"] {
            let mut app = test_app(lang);
            app.prepare_snapshot_state(5, false);
            let surface = render_offscreen(900, 640, 1, |canvas| app.draw(canvas)).unwrap();
            assert_eq!(surface.width, 900);
            assert_eq!(surface.height, 640);
            // All four outer window corners must stay transparently rounded (sidebar must not overwrite bottom-left).
            for (cx, cy) in [(0, 0), (899, 0), (0, 639), (899, 639)] {
                let alpha = surface.pixels[((cy * surface.width + cx) * 4 + 3) as usize];
                assert_eq!(alpha, 0, "corner ({cx}, {cy}) must stay transparent");
            }
        }
    }

    #[test]
    fn alongside_requires_a_supported_disk_and_an_explicit_size() {
        let mut app = test_app("en");
        app.prepare_snapshot_state(3, false);
        assert!(app.build_plan().unwrap().alongside.is_none());

        let _ = app.activate_widget(ids::ALONGSIDE, 0, 0);
        let _ = app.go_next();
        assert_eq!(app.step, Step::Disk);
        assert_eq!(app.focus.borrow().current(), Some(ids::ALONGSIDE_SIZE));
        app.alongside_size.set_text("8");
        let plan = app.build_plan().unwrap();
        assert_eq!(plan.version, ALONGSIDE_PLAN_VERSION);
        assert_eq!(plan.alongside.unwrap().size_gib, 8);
        app.alongside_layout = None;
        assert!(app.build_plan().is_err());
    }

    #[test]
    fn alongside_controls_render_in_all_locales_and_themes() {
        let output_dir = std::env::var_os("ASTRA_INSTALLER_TEST_SCREENSHOTS").map(PathBuf::from);
        for lang in ["en", "uk", "ru"] {
            for (appearance_name, mode) in [("light", ThemeMode::Light), ("dark", ThemeMode::Dark)]
            {
                let (sender, _rx) = channel::channel();
                let mut app = InstallerGui::new(Some(lang), Some(mode), true, sender);
                app.alongside_selected = true;
                app.alongside_size.set_text("8");
                app.prepare_snapshot_state(3, false);
                let disk = render_offscreen(900, 640, 1, |canvas| app.draw(canvas)).unwrap();
                assert!(app.hits.borrow().alongside_size.2 > 0);
                app.prepare_snapshot_state(5, true);
                let confirm = render_offscreen(900, 640, 1, |canvas| app.draw(canvas)).unwrap();
                assert_eq!(app.focus.borrow().current(), Some(ids::DIALOG_CANCEL));
                if let Some(dir) = &output_dir {
                    disk.save_png(
                        &dir.join(format!("alongside-disk-{lang}-{appearance_name}.png")),
                    )
                    .unwrap();
                    confirm
                        .save_png(
                            &dir.join(format!("alongside-confirm-{lang}-{appearance_name}.png")),
                        )
                        .unwrap();
                }
            }
        }
    }

    #[test]
    fn window_controls_support_minimize_and_maximize() {
        let mut app = test_app("en");
        let _ = render_offscreen(900, 640, 1, |canvas| app.draw(canvas)).unwrap();
        let hits = *app.hits.borrow();
        assert!(hits.minimize_btn.2 > 0 && hits.maximize_btn.2 > 0);

        let min_c = (
            hits.minimize_btn.0 + hits.minimize_btn.2 / 2,
            hits.minimize_btn.1 + hits.minimize_btn.3 / 2,
        );
        let _ = app.event(Event::Pointer(Pointer::Press, min_c.0, min_c.1));
        assert!(matches!(
            app.event(Event::Pointer(Pointer::Release, min_c.0, min_c.1)),
            Action::Minimize
        ));

        let max_c = (
            hits.maximize_btn.0 + hits.maximize_btn.2 / 2,
            hits.maximize_btn.1 + hits.maximize_btn.3 / 2,
        );
        let _ = app.event(Event::Pointer(Pointer::Press, max_c.0, max_c.1));
        assert!(matches!(
            app.event(Event::Pointer(Pointer::Release, max_c.0, max_c.1)),
            Action::ToggleMaximize
        ));
    }
}
