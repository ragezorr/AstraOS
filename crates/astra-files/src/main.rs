mod drives;
mod open_with;
mod ops;
mod preview;

use std::{
    cell::{Cell, RefCell},
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::ExitCode,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Instant,
};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, AlertKind, App, Appearance, ButtonSpec, ButtonVariant, Canvas, Color,
    ControlSize, ControlState, DialogSpec, Event, Face, KeyEvent, Keysym, MenuItem, MenuPlacement,
    MenuState, Metrics, ModalSpec, Modifiers, PathBarItem, Pointer, ProgressSpec, Rect,
    ScrollState, SearchFieldSpec, SidebarGroup, SidebarItem, SidebarSpec, SidebarStyle,
    TextFieldSpec, TextInputState, TextKeyResult, Theme, ThemeMode, ToggleSpec, ToolbarItemSpec,
    UiIcon, WidgetId, WindowControlsSpec, WindowOptions, WindowSidebar,
    channel::{self, Sender},
    draw_alert, draw_button, draw_checkbox, draw_dialog, draw_menu, draw_modal, draw_path_bar,
    draw_preference_group, draw_progress, draw_scroll_edge, draw_scrollbar, draw_search_field,
    draw_sidebar, draw_text_field, draw_toolbar_group, draw_toolbar_title, draw_window_controls,
    render_offscreen,
};
use ops::{
    ArchiveFormat, ConflictPolicy, ExecutableFormat, FileEntry, NameError, OpError,
    compress_paths_to_archive, copy_paths_with_progress, create_folder, empty_trash_in,
    extract_archive_to_dir, format_size, is_archive_path, list_directory, move_to_trash_in,
    program_command, rename_entry, restore_from_trash_in, search_directory_recursive,
    set_executable, sniff_executable_format, terminal_command_for_dir,
    terminal_command_for_program, trash_files_dir, trash_root,
};

const HEADER: i32 = 52;
const LIST_HEADER_HEIGHT: i32 = 30;
const GRID_INSET: i32 = 6;
const COLUMN_INSET: i32 = 4;
const WIDTH: i32 = 960;
const HEIGHT: i32 = 620;
const ROW_H: i32 = 34;
const GRID_CELL_W: i32 = 124;
const GRID_CELL_H: i32 = 104;
const PATH_BAR_H: i32 = 28;

mod ids {
    use astra_ui::WidgetId;
    pub const SIDEBAR: WidgetId = WidgetId(1);
    pub const PLACE_BASE: u64 = 100;
    pub const PATH_CRUMB_BASE: WidgetId = WidgetId(300);
    pub const BACK: WidgetId = WidgetId(10);
    pub const FORWARD: WidgetId = WidgetId(11);
    pub const PATH_FIELD: WidgetId = WidgetId(12);
    pub const VIEW_LIST: WidgetId = WidgetId(13);
    pub const VIEW_GRID: WidgetId = WidgetId(14);
    pub const VIEW_COLUMNS: WidgetId = WidgetId(23);
    pub const SEARCH: WidgetId = WidgetId(15);
    pub const MENU_BTN: WidgetId = WidgetId(16);
    pub const CLOSE_BTN: WidgetId = WidgetId(17);
    pub const MINIMIZE_BTN: WidgetId = WidgetId(24);
    pub const MAXIMIZE_BTN: WidgetId = WidgetId(25);
    pub const SCROLLBAR: WidgetId = WidgetId(18);
    pub const CLEAR_SEARCH: WidgetId = WidgetId(19);
    pub const ALERT: WidgetId = WidgetId(20);
    pub const PROGRESS: WidgetId = WidgetId(21);
    pub const CANCEL_OP: WidgetId = WidgetId(22);
    pub const CTX_MENU: WidgetId = WidgetId(30);
    pub const DIALOG: WidgetId = WidgetId(40);
    pub const DIALOG_INPUT: WidgetId = WidgetId(41);
    pub const DIALOG_CANCEL: WidgetId = WidgetId(42);
    pub const DIALOG_CONFIRM: WidgetId = WidgetId(43);
    pub const DIALOG_KEEP_BOTH: WidgetId = WidgetId(44);
    pub const MODAL_CLOSE: WidgetId = WidgetId(45);
    pub const QUICK_LOOK_OPEN: WidgetId = WidgetId(46);
    pub const OPEN_WITH_ALWAYS: WidgetId = WidgetId(47);
}

const ACT_OPEN: u32 = 1;
const ACT_TERMINAL: u32 = 2;
const ACT_COPY: u32 = 3;
const ACT_PASTE: u32 = 4;
const ACT_RENAME: u32 = 5;
const ACT_NEW_FOLDER: u32 = 6;
const ACT_TRASH: u32 = 7;
const ACT_RESTORE: u32 = 8;
const ACT_DELETE_PERM: u32 = 9;
const ACT_EMPTY_TRASH: u32 = 10;
const ACT_REFRESH: u32 = 11;
const ACT_HIDDEN: u32 = 12;
const ACT_FOLDER_TERMINAL: u32 = 13;
const ACT_OPEN_CONTAINING: u32 = 14;
const ACT_MOUNT_DRIVE: u32 = 15;
const ACT_EJECT_DRIVE: u32 = 16;
const ACT_RUN: u32 = 17;
const ACT_RUN_TERMINAL: u32 = 18;
const ACT_OPEN_DEFAULT: u32 = 19;
const ACT_TOGGLE_EXEC: u32 = 20;
const ACT_QUICK_LOOK: u32 = 21;
const ACT_OPEN_WITH: u32 = 22;
const ACT_EXTRACT_ARCHIVE: u32 = 23;
const ACT_COMPRESS_TAR_GZ: u32 = 24;
const ACT_COMPRESS_ZIP: u32 = 25;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    List,
    Grid,
    Columns,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FocusTarget {
    List,
    Search,
    Path,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilesMenu {
    Selection,
    Background,
    Toolbar,
    Drive(usize),
}

enum Modal {
    NewFolder {
        input: TextInputState,
        error: Option<String>,
    },
    Rename {
        target: PathBuf,
        original_name: String,
        input: TextInputState,
        error: Option<String>,
    },
    Conflict {
        name: String,
        sources: Vec<PathBuf>,
        dest: PathBuf,
        focus_btn: usize, // 0=Cancel, 1=KeepBoth, 2=Replace
    },
    EmptyTrash {
        focus_confirm: bool,
    },
    ConfirmRun {
        path: PathBuf,
        name: String,
        in_terminal: bool,
        focus_confirm: bool,
    },
    QuickLook {
        target: PathBuf,
        name: String,
        data: Option<preview::QuickLookData>,
        scroll: usize,
        loading: bool,
    },
    OpenWith {
        path: PathBuf,
        name: String,
        mime: String,
        apps: Vec<open_with::DesktopApp>,
        selected: usize,
        set_default: bool,
        scroll: usize,
    },
}

enum WorkerMsg {
    Progress {
        done: usize,
        total: usize,
        deleting: bool,
    },
    Finished {
        ok_msg: Option<String>,
    },
    Conflict {
        name: String,
        sources: Vec<PathBuf>,
        dest: PathBuf,
    },
    Cancelled,
    Failed(String),
    DrivesUpdated(Vec<drives::RemovableDrive>),
    DriveMounted {
        path: PathBuf,
    },
    DriveEjected {
        label: String,
    },
    SearchFinished {
        generation: u64,
        entries: Vec<FileEntry>,
        truncated: bool,
    },
    QuickLookLoaded {
        target: PathBuf,
        data: preview::QuickLookData,
    },
    ArchiveFinished {
        name: String,
        compressed: bool,
    },
}

struct ActiveOp {
    done: usize,
    total: usize,
    deleting: bool,
    cancel: Arc<AtomicBool>,
}

struct PlaceEntry {
    id: WidgetId,
    label: String,
    icon: UiIcon,
    icon_color: Color,
    path: PathBuf,
    is_trash: bool,
    drive_idx: Option<usize>,
}

#[derive(Default, Clone)]
struct HitState {
    sidebar_items: Vec<(WidgetId, Rect)>,
    drive_eject_btns: Vec<(usize, Rect)>,
    back: Rect,
    forward: Rect,
    path_bar: Rect,
    view_list: Rect,
    view_grid: Rect,
    view_columns: Rect,
    search: Rect,
    scope_this_folder: Option<Rect>,
    scope_subfolders: Option<Rect>,
    menu_btn: Rect,
    close_btn: Rect,
    minimize_btn: Option<Rect>,
    maximize_btn: Option<Rect>,
    content_rect: Rect,
    entry_rects: Vec<(usize, Rect)>,
    path_crumbs: Vec<(PathBuf, Rect)>,
    clear_search: Option<Rect>,
    cancel_op: Option<Rect>,
    menu_rows: Vec<Rect>,
    modal_cancel: Option<Rect>,
    modal_close: Option<Rect>,
    modal_confirm: Option<Rect>,
    modal_keep_both: Option<Rect>,
    open_with_rows: Vec<(usize, Rect)>,
    open_with_default_check: Option<Rect>,
    quick_look_open: Option<Rect>,
}

impl HitState {
    fn hover_target(&self, x: i32, y: i32) -> Option<(u8, usize)> {
        if let Some((idx, _)) = self.drive_eject_btns.iter().find(|(_, r)| r.contains(x, y)) {
            return Some((23, *idx));
        }
        if let Some((idx, _)) = self.entry_rects.iter().find(|(_, r)| r.contains(x, y)) {
            return Some((1, *idx));
        }
        if let Some((id, _)) = self.sidebar_items.iter().find(|(_, r)| r.contains(x, y)) {
            return Some((2, id.0 as usize));
        }
        if let Some(idx) = self.path_crumbs.iter().position(|(_, r)| r.contains(x, y)) {
            return Some((3, idx));
        }
        let fixed = [
            (4, self.back),
            (5, self.forward),
            (6, self.path_bar),
            (7, self.view_list),
            (8, self.view_grid),
            (9, self.view_columns),
            (10, self.search),
            (11, self.menu_btn),
            (12, self.close_btn),
        ];
        for (tag, rect) in fixed {
            if rect.contains(x, y) {
                return Some((tag, 0));
            }
        }
        let optional = [
            (13, self.minimize_btn),
            (14, self.maximize_btn),
            (15, self.clear_search),
            (16, self.cancel_op),
            (17, self.modal_cancel),
            (18, self.modal_close),
            (19, self.modal_confirm),
            (20, self.modal_keep_both),
            (21, self.scope_this_folder),
            (22, self.scope_subfolders),
        ];
        for (tag, rect) in optional {
            if rect.is_some_and(|r| r.contains(x, y)) {
                return Some((tag, 0));
            }
        }
        None
    }
}

fn spawn_detached(mut cmd: std::process::Command) -> std::io::Result<()> {
    let mut child = cmd
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

struct CliOptions {
    start_dir: Option<PathBuf>,
    snapshot: Option<PathBuf>,
    theme_override: Option<ThemeMode>,
    locale_override: Option<String>,
    view: ViewMode,
    open_context_menu: bool,
    open_trash: bool,
    confirm_empty_trash: bool,
    snapshot_dialog: Option<SnapshotDialog>,
}

enum SnapshotDialog {
    NewFolder,
    Rename,
    Conflict,
    EmptyTrash,
}

fn parse_cli<I: IntoIterator<Item = std::ffi::OsString>>(args: I) -> Result<CliOptions, String> {
    let mut iter = args.into_iter();
    let mut opts = CliOptions {
        start_dir: None,
        snapshot: None,
        theme_override: None,
        locale_override: None,
        view: ViewMode::List,
        open_context_menu: false,
        open_trash: false,
        confirm_empty_trash: false,
        snapshot_dialog: None,
    };
    while let Some(arg) = iter.next() {
        let Some(s) = arg.to_str() else {
            opts.start_dir = Some(PathBuf::from(arg));
            continue;
        };
        match s {
            "--snapshot" => {
                let p = iter
                    .next()
                    .ok_or_else(|| "missing path after --snapshot".to_owned())?;
                opts.snapshot = Some(PathBuf::from(p));
            }
            "--theme" => {
                let v = iter
                    .next()
                    .and_then(|x| x.into_string().ok())
                    .ok_or_else(|| "missing --theme value".to_owned())?;
                opts.theme_override = Some(match v.as_str() {
                    "dark" => ThemeMode::Dark,
                    "light" => ThemeMode::Light,
                    other => return Err(format!("unsupported theme: {other}")),
                });
            }
            "--locale" => {
                let v = iter
                    .next()
                    .and_then(|x| x.into_string().ok())
                    .ok_or_else(|| "missing --locale value".to_owned())?;
                opts.locale_override = Some(v);
            }
            "--view" => {
                let v = iter
                    .next()
                    .and_then(|x| x.into_string().ok())
                    .ok_or_else(|| "missing --view value".to_owned())?;
                opts.view = match v.as_str() {
                    "grid" => ViewMode::Grid,
                    "list" => ViewMode::List,
                    "columns" => ViewMode::Columns,
                    other => return Err(format!("unsupported view: {other}")),
                };
            }
            "--open-context-menu" => opts.open_context_menu = true,
            "--trash" => opts.open_trash = true,
            "--confirm-empty-trash" => {
                opts.open_trash = true;
                opts.confirm_empty_trash = true;
            }
            "--snapshot-dialog" => {
                let value = iter.next().and_then(|arg| arg.into_string().ok());
                opts.snapshot_dialog = Some(match value.as_deref() {
                    Some("new-folder") => SnapshotDialog::NewFolder,
                    Some("rename") => SnapshotDialog::Rename,
                    Some("conflict") => SnapshotDialog::Conflict,
                    Some("empty-trash") => SnapshotDialog::EmptyTrash,
                    _ => {
                        return Err(
                            "expected --snapshot-dialog new-folder|rename|conflict|empty-trash"
                                .to_owned(),
                        );
                    }
                });
            }
            path if !path.starts_with('-') => opts.start_dir = Some(PathBuf::from(path)),
            other => return Err(format!("unknown argument: {other}")),
        }
    }
    if opts.snapshot_dialog.is_some() && opts.snapshot.is_none() {
        return Err("--snapshot-dialog requires --snapshot".to_owned());
    }
    Ok(opts)
}

fn default_home() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_dir())
        .unwrap_or_else(|| PathBuf::from("/"))
}

fn main() -> ExitCode {
    let opts = match parse_cli(std::env::args_os().skip(1)) {
        Ok(o) => o,
        Err(err) => {
            eprintln!("astra-files: {err}");
            return ExitCode::FAILURE;
        }
    };
    let mut appearance = Appearance::current();
    if let Some(mode) = opts.theme_override {
        appearance.mode = mode;
    }
    let messages = match opts.locale_override.as_deref() {
        Some(loc) => Messages::new(loc),
        None => Messages::from_environment(),
    };
    let start = if opts.open_trash {
        trash_files_dir(&trash_root())
    } else {
        opts.start_dir
            .filter(|p| p.is_dir())
            .unwrap_or_else(default_home)
    };

    let (tx, rx) = channel::channel();
    let mut app = FilesApp::new(start, appearance, messages, tx);
    app.view = opts.view;
    if opts.confirm_empty_trash {
        app.execute_menu_action(ACT_EMPTY_TRASH);
    }

    if let Some(path) = opts.snapshot {
        if let Some(dialog) = opts.snapshot_dialog {
            app.prepare_snapshot_dialog(dialog);
        }
        if opts.open_context_menu {
            let item = app
                .entries
                .iter()
                .position(|entry| !entry.is_dir)
                .or(app.cursor);
            let target = if let Some(index) = item {
                app.select_entry(index, false);
                FilesMenu::Selection
            } else {
                FilesMenu::Background
            };
            app.open_menu(Rect(480, 210, 1, 1), target);
        }
        let surface = match render_offscreen(WIDTH, HEIGHT, 1, |c| app.draw(c)) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("astra-files snapshot failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(err) = surface.save_png(&path) {
            eprintln!("astra-files failed saving {}: {err}", path.display());
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    let title = app.messages.get("files-title");
    let tx_probe = app.tx.clone();
    std::thread::spawn(move || {
        let _ = tx_probe.send(WorkerMsg::DrivesUpdated(drives::probe_removable_drives()));
    });
    let tx_watch = app.tx.clone();
    drives::spawn_drive_watcher(move |drives| {
        let _ = tx_watch.send(WorkerMsg::DrivesUpdated(drives));
    });
    match astra_ui::run(
        WindowOptions {
            title: &title,
            app_id: "org.astraos.Files",
            size: (WIDTH, HEIGHT),
            minimum: (560, 380),
            fullscreen: false,
        },
        app,
        rx,
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("astra-files: {err}");
            ExitCode::FAILURE
        }
    }
}

struct FilesApp {
    size: (i32, i32),
    window_focused: bool,
    appearance: Appearance,
    theme: Theme,
    messages: Messages,
    tx: Sender<WorkerMsg>,

    cwd: PathBuf,
    trash_dir: PathBuf,
    history_back: Vec<PathBuf>,
    history_forward: Vec<PathBuf>,
    all_entries: Vec<FileEntry>,
    entries: Vec<FileEntry>,
    cached_places: (Vec<PlaceEntry>, Vec<PlaceEntry>),
    drives: Vec<drives::RemovableDrive>,
    columns_preview: RefCell<Option<(PathBuf, bool, Vec<FileEntry>)>>,
    selected: BTreeSet<usize>,
    cursor: Option<usize>,
    selection_anchor: Option<usize>,
    clipboard: Vec<PathBuf>,
    show_hidden: bool,
    view: ViewMode,

    focus: FocusTarget,
    search: TextInputState,
    recursive_search: bool,
    search_generation: u64,
    search_cancel: Option<Arc<AtomicBool>>,
    searching: bool,
    search_truncated: bool,
    path_input: TextInputState,
    scroll: Cell<ScrollState>,
    pointer: Option<(i32, i32)>,
    last_hover: Option<(u8, usize)>,
    last_click: Option<(usize, Instant)>,

    banner: Option<(AlertKind, String)>,
    active_op: Option<ActiveOp>,
    menu: MenuState,
    menu_drive_idx: Option<usize>,
    modal: Option<Modal>,
    hits: RefCell<HitState>,
}

impl FilesApp {
    fn prepare_snapshot_dialog(&mut self, dialog: SnapshotDialog) {
        match dialog {
            SnapshotDialog::NewFolder => self.open_new_folder_modal(),
            SnapshotDialog::Rename => {
                if let Some(index) = self
                    .entries
                    .iter()
                    .position(|entry| entry.name == "README.md")
                    .or_else(|| (!self.entries.is_empty()).then_some(0))
                {
                    self.select_entry(index, false);
                    self.open_rename_modal();
                }
            }
            SnapshotDialog::Conflict => {
                self.event(Event::Message(WorkerMsg::Conflict {
                    name: "README.md".to_owned(),
                    sources: Vec::new(),
                    dest: self.cwd.clone(),
                }));
            }
            SnapshotDialog::EmptyTrash => {
                self.show_empty_trash_confirmation();
            }
        }
    }

    fn new(
        start: PathBuf,
        appearance: Appearance,
        messages: Messages,
        tx: Sender<WorkerMsg>,
    ) -> Self {
        let trash_dir = trash_root();
        let mut app = Self {
            size: (WIDTH, HEIGHT),
            window_focused: true,
            theme: Theme::for_mode(appearance.mode),
            appearance,
            messages,
            tx,
            cwd: start,
            trash_dir,
            history_back: Vec::new(),
            history_forward: Vec::new(),
            all_entries: Vec::new(),
            entries: Vec::new(),
            cached_places: (Vec::new(), Vec::new()),
            drives: Vec::new(),
            columns_preview: RefCell::new(None),
            selected: BTreeSet::new(),
            cursor: None,
            selection_anchor: None,
            clipboard: Vec::new(),
            show_hidden: false,
            view: ViewMode::List,
            focus: FocusTarget::List,
            search: TextInputState::new("", false),
            recursive_search: true,
            search_generation: 0,
            search_cancel: None,
            searching: false,
            search_truncated: false,
            path_input: TextInputState::new("", false),
            scroll: Cell::default(),
            pointer: None,
            last_hover: None,
            last_click: None,
            banner: None,
            active_op: None,
            menu: MenuState::default(),
            menu_drive_idx: None,
            modal: None,
            hits: RefCell::new(HitState::default()),
        };
        app.reload_dir();
        app
    }

    fn is_in_trash(&self) -> bool {
        self.cwd == trash_files_dir(&self.trash_dir)
    }

    fn can_empty_trash(&self) -> bool {
        self.is_in_trash() && self.active_op.is_none() && astra_files::trash_has_items(&self.cwd)
    }

    fn show_empty_trash_confirmation(&mut self) {
        self.modal = Some(Modal::EmptyTrash {
            focus_confirm: false,
        });
    }

    fn places(&self) -> (Vec<PlaceEntry>, Vec<PlaceEntry>) {
        let home = default_home();
        let mut places = vec![PlaceEntry {
            id: WidgetId(ids::PLACE_BASE),
            label: self.messages.get("files-home"),
            icon: UiIcon::Home,
            icon_color: Color(0, 136, 255),
            path: home.clone(),
            is_trash: false,
            drive_idx: None,
        }];
        let candidates = [
            (
                "Desktop",
                "files-desktop",
                UiIcon::Display,
                Color(30, 178, 214),
            ),
            (
                "Documents",
                "files-documents",
                UiIcon::File,
                Color(94, 92, 230),
            ),
            (
                "Downloads",
                "files-downloads",
                UiIcon::Download,
                Color(48, 198, 92),
            ),
            (
                "Pictures",
                "files-pictures",
                UiIcon::Image,
                Color(255, 159, 10),
            ),
        ];
        let mut next_id = ids::PLACE_BASE + 1;
        for (sub, key, icon, icon_color) in candidates {
            let p = home.join(sub);
            if p.is_dir() {
                places.push(PlaceEntry {
                    id: WidgetId(next_id),
                    label: self.messages.get(key),
                    icon,
                    icon_color,
                    path: p,
                    is_trash: false,
                    drive_idx: None,
                });
                next_id += 1;
            }
        }
        places.push(PlaceEntry {
            id: WidgetId(next_id),
            label: self.messages.get("files-trash"),
            icon: UiIcon::Trash,
            icon_color: Color(255, 69, 96),
            path: trash_files_dir(&self.trash_dir),
            is_trash: true,
            drive_idx: None,
        });
        next_id += 1;

        let mut devices = vec![PlaceEntry {
            id: WidgetId(next_id),
            label: self.messages.get("files-root"),
            icon: UiIcon::Disk,
            icon_color: Color(138, 144, 158),
            path: PathBuf::from("/"),
            is_trash: false,
            drive_idx: None,
        }];
        next_id += 1;
        for (idx, drive) in self.drives.iter().enumerate() {
            let mounted = drive.mount_point.is_some();
            let label = if mounted {
                drive.label.clone()
            } else {
                format!("{} ({})", drive.label, drives::format_drive_size(drive.size_bytes))
            };
            devices.push(PlaceEntry {
                id: WidgetId(next_id),
                label,
                icon: UiIcon::Disk,
                icon_color: if mounted {
                    Color(255, 159, 10)
                } else {
                    Color(142, 142, 147)
                },
                path: drive.mount_point.clone().unwrap_or_default(),
                is_trash: false,
                drive_idx: Some(idx),
            });
            next_id += 1;
        }
        (places, devices)
    }

    fn path_components_chain(&self) -> Vec<(String, PathBuf, UiIcon)> {
        let mut out = Vec::new();
        let mut cur = PathBuf::new();
        for (idx, comp) in self.cwd.components().enumerate() {
            cur.push(comp.as_os_str());
            let label = if idx == 0 {
                self.messages.get("files-root")
            } else {
                comp.as_os_str().to_string_lossy().into_owned()
            };
            let icon = if idx == 0 {
                UiIcon::Disk
            } else if cur == default_home() {
                UiIcon::Home
            } else {
                UiIcon::Folder
            };
            out.push((label, cur.clone(), icon));
        }
        if out.len() > 5 {
            out.drain(1..out.len() - 4);
        }
        out
    }

    fn reload_dir(&mut self) {
        self.menu.close();
        if self.is_in_trash() {
            let _ = std::fs::create_dir_all(&self.cwd);
        }
        self.cached_places = self.places();
        self.columns_preview.borrow_mut().take();
        self.last_click = None;
        match list_directory(&self.cwd, self.show_hidden, "") {
            Ok(entries) => {
                self.all_entries = entries;
                self.apply_search_filter();
                if matches!(self.banner, Some((AlertKind::Error, _))) {
                    self.banner = None;
                }
            }
            Err(err) => {
                self.all_entries.clear();
                self.entries.clear();
                self.selected.clear();
                self.cursor = None;
                self.selection_anchor = None;
                let msg = self
                    .messages
                    .get_with_args("files-err-read-dir", &[("detail", &err.to_string())]);
                self.banner = Some((AlertKind::Error, msg));
            }
        }
    }

    fn cancel_search(&mut self) {
        if let Some(cancel) = self.search_cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.searching = false;
        self.search_truncated = false;
    }

    fn apply_search_filter(&mut self) {
        self.cancel_search();
        self.search_generation = self.search_generation.wrapping_add(1);
        let query = self.search.text().trim().to_owned();
        let needle = query.to_lowercase();
        if needle.is_empty() {
            self.entries = self.all_entries.clone();
        } else {
            self.entries = self
                .all_entries
                .iter()
                .filter(|e| e.name.to_lowercase().contains(&needle))
                .cloned()
                .collect();
            if self.recursive_search && !self.is_in_trash() {
                let cancel = Arc::new(AtomicBool::new(false));
                self.search_cancel = Some(cancel.clone());
                self.searching = true;
                self.search_truncated = false;
                let root = self.cwd.clone();
                let show_hidden = self.show_hidden;
                let generation = self.search_generation;
                let tx = self.tx.clone();
                std::thread::spawn(move || {
                    let (entries, truncated) =
                        search_directory_recursive(&root, &query, show_hidden, &cancel, 2000);
                    let _ = tx.send(WorkerMsg::SearchFinished {
                        generation,
                        entries,
                        truncated,
                    });
                });
            }
        }
        self.selected.clear();
        self.cursor = (!self.entries.is_empty()).then_some(0);
        self.selection_anchor = None;
        self.scroll.get_mut().offset = 0;
        self.columns_preview.borrow_mut().take();
    }

    fn start_mount_drive(&mut self, idx: usize) {
        let Some(drive) = self.drives.get(idx).cloned() else {
            return;
        };
        if let Some(mount_point) = drive.mount_point {
            self.navigate_to(mount_point, true);
            return;
        }
        if drive.object_path.is_empty() {
            return;
        }
        let tx = self.tx.clone();
        let obj_path = drive.object_path;
        std::thread::spawn(move || match drives::mount_drive(&obj_path) {
            Ok(path) => {
                let _ = tx.send(WorkerMsg::DrivesUpdated(drives::probe_removable_drives()));
                let _ = tx.send(WorkerMsg::DriveMounted { path });
            }
            Err(err) => {
                let _ = tx.send(WorkerMsg::Failed(err));
            }
        });
    }

    fn start_eject_drive(&mut self, idx: usize) {
        let Some(drive) = self.drives.get(idx).cloned() else {
            return;
        };
        if let Some(mp) = &drive.mount_point {
            if self.cwd == *mp || self.cwd.starts_with(mp) {
                self.navigate_to(default_home(), false);
            }
            self.history_back.retain(|p| !p.starts_with(mp));
            self.history_forward.retain(|p| !p.starts_with(mp));
        }
        let tx = self.tx.clone();
        std::thread::spawn(move || match drives::eject_drive(&drive) {
            Ok(()) => {
                let _ = tx.send(WorkerMsg::DrivesUpdated(drives::probe_removable_drives()));
                let _ = tx.send(WorkerMsg::DriveEjected { label: drive.label });
            }
            Err(err) => {
                let _ = tx.send(WorkerMsg::Failed(err));
            }
        });
    }

    fn open_containing_folder(&mut self) {
        let Some(entry) = self.single_entry().cloned() else {
            return;
        };
        let Some(parent) = entry.path.parent().map(Path::to_path_buf) else {
            return;
        };
        self.navigate_to(parent, true);
        if let Some(pos) = self.entries.iter().position(|item| item.path == entry.path) {
            self.select_entry(pos, false);
        }
    }

    fn navigate_to(&mut self, dest: PathBuf, push_history: bool) {
        if dest == self.cwd {
            self.reload_dir();
            return;
        }
        if push_history {
            self.history_back.push(self.cwd.clone());
            self.history_forward.clear();
        }
        self.cwd = dest;
        self.search.set_text("");
        self.focus = FocusTarget::List;
        self.banner = None;
        self.reload_dir();
    }

    fn go_back(&mut self) {
        if let Some(prev) = self.history_back.pop() {
            self.history_forward.push(self.cwd.clone());
            self.cwd = prev;
            self.search.set_text("");
            self.reload_dir();
        }
    }

    fn go_forward(&mut self) {
        if let Some(next) = self.history_forward.pop() {
            self.history_back.push(self.cwd.clone());
            self.cwd = next;
            self.search.set_text("");
            self.reload_dir();
        }
    }

    fn go_up(&mut self) {
        if let Some(parent) = self.cwd.parent().map(Path::to_path_buf) {
            self.navigate_to(parent, true);
        }
    }

    fn select_entry(&mut self, index: usize, extend: bool) {
        let anchor = if extend {
            self.selection_anchor.or(self.cursor).unwrap_or(index)
        } else {
            index
        };
        self.selection_anchor = Some(anchor);
        self.cursor = Some(index);
        self.selected = (anchor.min(index)..=anchor.max(index)).collect();
    }

    fn single_entry(&self) -> Option<&FileEntry> {
        if self.selected.len() > 1 {
            return None;
        }
        self.entries
            .get(self.selected.first().copied().or(self.cursor)?)
    }

    fn selected_entries(&self) -> Vec<FileEntry> {
        let mut out = Vec::new();
        for &idx in &self.selected {
            if let Some(e) = self.entries.get(idx) {
                out.push(e.clone());
            }
        }
        if out.is_empty()
            && let Some(idx) = self.cursor
            && let Some(e) = self.entries.get(idx)
        {
            out.push(e.clone());
        }
        out
    }

    fn open_selected(&mut self) {
        let Some(first) = self.single_entry().cloned() else {
            return;
        };
        if first.is_dir {
            self.navigate_to(first.path, true);
            return;
        }
        match sniff_executable_format(&first.path) {
            ExecutableFormat::ElfBinary => {
                if first.is_executable {
                    self.launch_program(&first.path, &first.name, false);
                } else {
                    self.modal = Some(Modal::ConfirmRun {
                        path: first.path,
                        name: first.name,
                        in_terminal: false,
                        focus_confirm: true,
                    });
                }
            }
            ExecutableFormat::ShebangScript if first.is_executable => {
                self.launch_program(&first.path, &first.name, false);
            }
            _ => {
                self.open_with_default(&first.path, &first.name);
            }
        }
    }

    fn launch_program(&mut self, path: &Path, name: &str, in_terminal: bool) {
        let cmd = if in_terminal {
            let prompt = self.messages.get("files-terminal-exit-prompt");
            terminal_command_for_program(path, &prompt)
        } else {
            program_command(path)
        };
        if let Err(err) = spawn_detached(cmd) {
            let detail = err.to_string();
            let msg = self
                .messages
                .get_with_args("files-err-launch", &[("name", name), ("detail", &detail)]);
            self.banner = Some((AlertKind::Error, msg));
        }
    }

    fn open_with_default(&mut self, path: &Path, name: &str) {
        let mut cmd = std::process::Command::new("xdg-open");
        cmd.arg(path);
        if let Err(err) = spawn_detached(cmd) {
            let detail = err.to_string();
            let msg = self
                .messages
                .get_with_args("files-err-launch", &[("name", name), ("detail", &detail)]);
            self.banner = Some((AlertKind::Error, msg));
        }
    }

    fn run_selected(&mut self, in_terminal: bool) {
        let Some(first) = self.single_entry().cloned() else {
            return;
        };
        if first.is_dir {
            return;
        }
        if !first.is_executable {
            if let Err(err) = set_executable(&first.path, true) {
                let msg = self
                    .messages
                    .get_with_args("files-err-operation", &[("detail", &err.to_string())]);
                self.banner = Some((AlertKind::Error, msg));
                return;
            }
            self.reload_dir();
        }
        self.launch_program(&first.path, &first.name, in_terminal);
    }

    fn toggle_selected_executable(&mut self) {
        let Some(first) = self.single_entry().cloned() else {
            return;
        };
        if first.is_dir {
            return;
        }
        if let Err(err) = set_executable(&first.path, !first.is_executable) {
            let msg = self
                .messages
                .get_with_args("files-err-operation", &[("detail", &err.to_string())]);
            self.banner = Some((AlertKind::Error, msg));
            return;
        }
        self.reload_dir();
    }

    fn entry_kind_label(&self, entry: &FileEntry) -> String {
        if entry.is_symlink {
            self.messages.get("files-kind-link")
        } else if entry.is_dir {
            self.messages.get("files-kind-folder")
        } else if entry.is_executable && !is_document_or_media_extension(&entry.path) {
            self.messages.get("files-kind-program")
        } else {
            self.messages.get("files-kind-file")
        }
    }

    fn open_terminal_here(&mut self, in_selected_folder: bool) {
        let directory = if in_selected_folder {
            let Some(folder) = self.single_entry().filter(|entry| entry.is_dir) else {
                return;
            };
            folder.path.as_path()
        } else {
            self.cwd.as_path()
        };
        let cmd = terminal_command_for_dir(directory);
        if let Err(err) = spawn_detached(cmd) {
            let msg = self
                .messages
                .get_with_args("files-err-terminal", &[("detail", &err.to_string())]);
            self.banner = Some((AlertKind::Error, msg));
        }
    }

    fn copy_selected(&mut self) {
        let paths: Vec<PathBuf> = self
            .selected_entries()
            .into_iter()
            .map(|e| e.path)
            .collect();
        if paths.is_empty() {
            return;
        }
        let count = paths.len().to_string();
        self.clipboard = paths;
        let msg = self
            .messages
            .get_with_args("files-status-copied", &[("count", &count)]);
        self.banner = Some((AlertKind::Success, msg));
    }

    fn start_paste(&mut self, policy: ConflictPolicy) {
        if self.clipboard.is_empty() || self.active_op.is_some() {
            return;
        }
        self.spawn_copy_job(self.clipboard.clone(), self.cwd.clone(), policy);
    }

    fn spawn_copy_job(&mut self, sources: Vec<PathBuf>, dest: PathBuf, policy: ConflictPolicy) {
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let tx = self.tx.clone();
        self.active_op = Some(ActiveOp {
            done: 0,
            total: sources.len().max(1),
            deleting: false,
            cancel,
        });
        std::thread::spawn(move || {
            let res =
                copy_paths_with_progress(&sources, &dest, policy, &cancel_bg, |done, total| {
                    let _ = tx.send(WorkerMsg::Progress {
                        done,
                        total,
                        deleting: false,
                    });
                });
            match res {
                Ok(_) => {
                    let _ = tx.send(WorkerMsg::Finished { ok_msg: None });
                }
                Err(OpError::Conflict(name)) => {
                    let _ = tx.send(WorkerMsg::Conflict {
                        name,
                        sources,
                        dest,
                    });
                }
                Err(OpError::Cancelled) => {
                    let _ = tx.send(WorkerMsg::Cancelled);
                }
                Err(err) => {
                    let _ = tx.send(WorkerMsg::Failed(err.to_string()));
                }
            }
        });
    }

    fn trash_selected(&mut self) {
        let items = self.selected_entries();
        if items.is_empty() {
            return;
        }
        for item in items {
            let res = if self.is_in_trash() {
                if item.is_dir && !item.is_symlink {
                    std::fs::remove_dir_all(&item.path).map_err(OpError::from)
                } else {
                    std::fs::remove_file(&item.path).map_err(OpError::from)
                }
            } else {
                move_to_trash_in(&item.path, &self.trash_dir).map(|_| ())
            };
            if let Err(err) = res {
                let msg = self
                    .messages
                    .get_with_args("files-err-operation", &[("detail", &err.to_string())]);
                self.banner = Some((AlertKind::Error, msg));
                break;
            }
        }
        self.reload_dir();
    }

    fn restore_selected(&mut self) {
        if !self.is_in_trash() {
            return;
        }
        for item in self.selected_entries() {
            if let Err(err) = restore_from_trash_in(&item.path, &self.trash_dir) {
                let msg = self
                    .messages
                    .get_with_args("files-err-operation", &[("detail", &err.to_string())]);
                self.banner = Some((AlertKind::Error, msg));
                break;
            }
        }
        self.reload_dir();
    }

    fn start_empty_trash(&mut self) {
        if self.active_op.is_some() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_bg = Arc::clone(&cancel);
        let root = self.trash_dir.clone();
        let tx = self.tx.clone();
        self.active_op = Some(ActiveOp {
            done: 0,
            total: 1,
            deleting: true,
            cancel,
        });
        std::thread::spawn(move || {
            let res = empty_trash_in(&root, &cancel_bg, |done, total| {
                let _ = tx.send(WorkerMsg::Progress {
                    done,
                    total,
                    deleting: true,
                });
            });
            match res {
                Ok(()) => {
                    let _ = tx.send(WorkerMsg::Finished { ok_msg: None });
                }
                Err(OpError::Cancelled) => {
                    let _ = tx.send(WorkerMsg::Cancelled);
                }
                Err(err) => {
                    let _ = tx.send(WorkerMsg::Failed(err.to_string()));
                }
            }
        });
    }

    fn open_new_folder_modal(&mut self) {
        self.modal = Some(Modal::NewFolder {
            input: TextInputState::new("", false),
            error: None,
        });
    }

    fn open_rename_modal(&mut self) {
        let Some(entry) = self.single_entry() else {
            return;
        };
        let mut input = TextInputState::new(&entry.name, false);
        input.select_all();
        self.modal = Some(Modal::Rename {
            target: entry.path.clone(),
            original_name: entry.name.clone(),
            input,
            error: None,
        });
    }

    fn toggle_quick_look(&mut self) {
        if matches!(self.modal, Some(Modal::QuickLook { .. })) {
            self.modal = None;
            return;
        }
        let Some(entry) = self.single_entry().cloned() else {
            return;
        };
        self.modal = Some(Modal::QuickLook {
            target: entry.path.clone(),
            name: entry.name,
            data: None,
            scroll: 0,
            loading: true,
        });
        let tx = self.tx.clone();
        let target = entry.path;
        std::thread::spawn(move || {
            let data = preview::load_quick_look(&target);
            let _ = tx.send(WorkerMsg::QuickLookLoaded { target, data });
        });
    }

    fn open_with_modal(&mut self) {
        let Some(entry) = self.single_entry().cloned() else {
            return;
        };
        if entry.is_dir {
            return;
        }
        let mime = open_with::guess_mime_type(&entry.path);
        let dirs = open_with::default_application_dirs();
        let apps = open_with::discover_apps_for_file(&entry.path, &dirs);
        self.modal = Some(Modal::OpenWith {
            path: entry.path,
            name: entry.name,
            mime,
            apps,
            selected: 0,
            set_default: false,
            scroll: 0,
        });
    }

    fn start_extract_archive(&mut self, archive: PathBuf) {
        if self.active_op.is_some() {
            return;
        }
        let dest = archive
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(&self.cwd)
            .to_path_buf();
        let tx = self.tx.clone();
        self.active_op = Some(ActiveOp {
            done: 0,
            total: 1,
            deleting: false,
            cancel: Arc::new(AtomicBool::new(false)),
        });
        std::thread::spawn(move || {
            match extract_archive_to_dir(&archive, &dest) {
                Ok(out_path) => {
                    let name = out_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("archive")
                        .to_owned();
                    let _ = tx.send(WorkerMsg::ArchiveFinished {
                        name,
                        compressed: false,
                    });
                }
                Err(err) => {
                    let _ = tx.send(WorkerMsg::Failed(err.to_string()));
                }
            }
        });
    }

    fn start_compress(&mut self, format: ArchiveFormat) {
        if self.active_op.is_some() {
            return;
        }
        let paths: Vec<PathBuf> = self
            .selected_entries()
            .into_iter()
            .map(|e| e.path)
            .collect();
        if paths.is_empty() {
            return;
        }
        let dest = self.cwd.clone();
        let tx = self.tx.clone();
        self.active_op = Some(ActiveOp {
            done: 0,
            total: paths.len(),
            deleting: false,
            cancel: Arc::new(AtomicBool::new(false)),
        });
        std::thread::spawn(move || {
            match compress_paths_to_archive(&paths, &dest, format) {
                Ok(out_path) => {
                    let name = out_path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .unwrap_or("archive")
                        .to_owned();
                    let _ = tx.send(WorkerMsg::ArchiveFinished {
                        name,
                        compressed: true,
                    });
                }
                Err(err) => {
                    let _ = tx.send(WorkerMsg::Failed(err.to_string()));
                }
            }
        });
    }

    fn open_menu(&mut self, anchor: Rect, target: FilesMenu) {
        let in_trash = self.is_in_trash();
        let toolbar = target == FilesMenu::Toolbar;
        let item = |id, label, shortcut: Option<&str>, separator_before| MenuItem {
            id,
            label: self.messages.get(label),
            shortcut: shortcut.filter(|_| toolbar).map(str::to_owned),
            icon: None,
            checked: false,
            disabled: false,
            separator_before,
        };

        let mut items = Vec::new();
        if let FilesMenu::Drive(idx) = target {
            if let Some(drive) = self.drives.get(idx) {
                self.menu_drive_idx = Some(idx);
                let open_key = if drive.mount_point.is_some() {
                    "files-action-open"
                } else {
                    "files-action-mount"
                };
                items.push(item(ACT_MOUNT_DRIVE, open_key, None, false));
                if drive.mount_point.is_some() || drive.ejectable || drive.can_power_off {
                    items.push(item(ACT_EJECT_DRIVE, "files-action-eject", None, true));
                }
            }
            if !items.is_empty() {
                self.menu.open_context_at(
                    anchor,
                    items,
                    MenuPlacement::Auto,
                    self.appearance.reduced_motion,
                );
            }
            return;
        }
        self.menu_drive_idx = None;
        let with_selection =
            target == FilesMenu::Selection || (toolbar && !self.selected.is_empty());
        if with_selection {
            if in_trash {
                items.push(item(ACT_RESTORE, "files-action-restore", None, false));
            } else {
                let single = self.single_entry();
                if let Some(entry) = single {
                    if entry.is_dir {
                        items.push(item(ACT_OPEN, "files-action-open", Some("Enter"), false));
                    } else {
                        match sniff_executable_format(&entry.path) {
                            ExecutableFormat::ElfBinary => {
                                let run_key = if entry.is_executable {
                                    "files-action-run"
                                } else {
                                    "files-action-run-as-program"
                                };
                                items.push(item(ACT_RUN, run_key, Some("Enter"), false));
                                items.push(item(
                                    ACT_RUN_TERMINAL,
                                    "files-action-run-terminal",
                                    None,
                                    false,
                                ));
                                items.push(MenuItem {
                                    checked: entry.is_executable,
                                    ..item(
                                        ACT_TOGGLE_EXEC,
                                        "files-action-executable",
                                        None,
                                        false,
                                    )
                                });
                            }
                            ExecutableFormat::ShebangScript => {
                                if entry.is_executable {
                                    items.push(item(
                                        ACT_RUN,
                                        "files-action-run",
                                        Some("Enter"),
                                        false,
                                    ));
                                    items.push(item(
                                        ACT_RUN_TERMINAL,
                                        "files-action-run-terminal",
                                        None,
                                        false,
                                    ));
                                    items.push(item(
                                        ACT_OPEN_DEFAULT,
                                        "files-action-open",
                                        None,
                                        false,
                                    ));
                                } else {
                                    items.push(item(
                                        ACT_OPEN,
                                        "files-action-open",
                                        Some("Enter"),
                                        false,
                                    ));
                                    items.push(item(
                                        ACT_RUN,
                                        "files-action-run-as-program",
                                        None,
                                        false,
                                    ));
                                    items.push(item(
                                        ACT_RUN_TERMINAL,
                                        "files-action-run-terminal",
                                        None,
                                        false,
                                    ));
                                }
                                items.push(MenuItem {
                                    checked: entry.is_executable,
                                    ..item(
                                        ACT_TOGGLE_EXEC,
                                        "files-action-executable",
                                        None,
                                        false,
                                    )
                                });
                            }
                            ExecutableFormat::Other => {
                                items.push(item(
                                    ACT_OPEN,
                                    "files-action-open",
                                    Some("Enter"),
                                    false,
                                ));
                                if entry.is_executable {
                                    items.push(item(
                                        ACT_RUN,
                                        "files-action-run-as-program",
                                        None,
                                        false,
                                    ));
                                    items.push(item(
                                        ACT_RUN_TERMINAL,
                                        "files-action-run-terminal",
                                        None,
                                        false,
                                    ));
                                    items.push(MenuItem {
                                        checked: true,
                                        ..item(
                                            ACT_TOGGLE_EXEC,
                                            "files-action-executable",
                                            None,
                                            false,
                                        )
                                    });
                                }
                            }
                        }
                    }
                    if !entry.is_dir {
                        items.push(item(ACT_OPEN_WITH, "files-action-open-with", None, false));
                    }
                    items.push(item(
                        ACT_QUICK_LOOK,
                        "files-action-quick-look",
                        Some("Space"),
                        false,
                    ));
                    if !entry.is_dir && is_archive_path(&entry.path) {
                        items.push(item(
                            ACT_EXTRACT_ARCHIVE,
                            "files-action-extract",
                            None,
                            false,
                        ));
                    }
                    if !self.search.text().trim().is_empty()
                        && !toolbar
                        && entry
                            .relative_dir
                            .as_deref()
                            .is_some_and(|dir| !dir.is_empty())
                    {
                        items.push(item(
                            ACT_OPEN_CONTAINING,
                            "files-action-open-containing",
                            None,
                            false,
                        ));
                    }
                    if entry.is_dir && !toolbar {
                        items.push(item(
                            ACT_FOLDER_TERMINAL,
                            "files-action-terminal",
                            None,
                            false,
                        ));
                    }
                }
                items.push(item(
                    ACT_COPY,
                    "files-action-copy",
                    Some("Ctrl+C"),
                    single.is_some(),
                ));
                if single.is_some() {
                    items.push(item(ACT_RENAME, "files-action-rename", Some("F2"), false));
                }
                items.push(item(
                    ACT_COMPRESS_TAR_GZ,
                    "files-action-compress-tar",
                    None,
                    true,
                ));
                items.push(item(
                    ACT_COMPRESS_ZIP,
                    "files-action-compress-zip",
                    None,
                    false,
                ));
            }
        }

        if target != FilesMenu::Selection {
            let separate = !items.is_empty();
            if in_trash {
                items.push(item(
                    ACT_REFRESH,
                    "files-action-refresh",
                    Some("F5"),
                    separate,
                ));
                items.push(MenuItem {
                    disabled: !self.can_empty_trash(),
                    ..item(ACT_EMPTY_TRASH, "files-action-empty-trash", None, true)
                });
            } else {
                items.extend([
                    item(
                        ACT_NEW_FOLDER,
                        "files-action-new-folder",
                        Some("Ctrl+Shift+N"),
                        separate,
                    ),
                    MenuItem {
                        disabled: self.clipboard.is_empty() || self.active_op.is_some(),
                        ..item(ACT_PASTE, "files-action-paste", Some("Ctrl+V"), false)
                    },
                    item(ACT_TERMINAL, "files-action-terminal", None, true),
                    item(ACT_REFRESH, "files-action-refresh", Some("F5"), false),
                    MenuItem {
                        checked: self.show_hidden,
                        ..item(ACT_HIDDEN, "files-action-hidden", Some("Ctrl+H"), true)
                    },
                ]);
            }
        }

        if with_selection {
            items.push(if in_trash {
                item(
                    ACT_DELETE_PERM,
                    "files-action-delete-perm",
                    Some("Del"),
                    !toolbar,
                )
            } else {
                item(ACT_TRASH, "files-action-trash", Some("Del"), true)
            });
        }

        if toolbar {
            self.menu.open_at(anchor, items);
        } else {
            self.menu.open_context_at(
                anchor,
                items,
                MenuPlacement::Auto,
                self.appearance.reduced_motion,
            );
        }
    }

    fn execute_menu_action(&mut self, action_id: u32) -> Action {
        self.menu.close();
        match action_id {
            ACT_OPEN => self.open_selected(),
            ACT_RUN => self.run_selected(false),
            ACT_RUN_TERMINAL => self.run_selected(true),
            ACT_OPEN_DEFAULT => {
                if let Some(first) = self.single_entry().cloned() {
                    self.open_with_default(&first.path, &first.name);
                }
            }
            ACT_TOGGLE_EXEC => self.toggle_selected_executable(),
            ACT_QUICK_LOOK => self.toggle_quick_look(),
            ACT_OPEN_WITH => self.open_with_modal(),
            ACT_EXTRACT_ARCHIVE => {
                if let Some(first) = self.single_entry().cloned() {
                    self.start_extract_archive(first.path);
                }
            }
            ACT_COMPRESS_TAR_GZ => self.start_compress(ArchiveFormat::TarGz),
            ACT_COMPRESS_ZIP => self.start_compress(ArchiveFormat::Zip),
            ACT_OPEN_CONTAINING => self.open_containing_folder(),
            ACT_MOUNT_DRIVE => {
                if let Some(idx) = self.menu_drive_idx.take() {
                    self.start_mount_drive(idx);
                }
            }
            ACT_EJECT_DRIVE => {
                if let Some(idx) = self.menu_drive_idx.take() {
                    self.start_eject_drive(idx);
                }
            }
            ACT_TERMINAL => self.open_terminal_here(false),
            ACT_FOLDER_TERMINAL => self.open_terminal_here(true),
            ACT_COPY => self.copy_selected(),
            ACT_PASTE => self.start_paste(ConflictPolicy::Fail),
            ACT_RENAME => self.open_rename_modal(),
            ACT_NEW_FOLDER => self.open_new_folder_modal(),
            ACT_TRASH | ACT_DELETE_PERM => self.trash_selected(),
            ACT_RESTORE => self.restore_selected(),
            ACT_EMPTY_TRASH if self.can_empty_trash() => self.show_empty_trash_confirmation(),
            ACT_REFRESH => self.reload_dir(),
            ACT_HIDDEN => {
                self.show_hidden = !self.show_hidden;
                self.reload_dir();
            }
            _ => {}
        }
        if self.menu.is_animating() {
            Action::Animate
        } else {
            Action::Redraw
        }
    }

    fn submit_modal(&mut self) {
        let Some(modal) = self.modal.take() else {
            return;
        };
        match modal {
            Modal::NewFolder { input, .. } => match create_folder(&self.cwd, input.text()) {
                Ok(_) => self.reload_dir(),
                Err(OpError::InvalidName(e)) => {
                    let msg = self.name_error_text(e);
                    self.modal = Some(Modal::NewFolder {
                        input,
                        error: Some(msg),
                    });
                }
                Err(err) => {
                    self.modal = Some(Modal::NewFolder {
                        input,
                        error: Some(err.to_string()),
                    });
                }
            },
            Modal::Rename {
                target,
                original_name,
                input,
                ..
            } => match rename_entry(&target, input.text()) {
                Ok(_) => self.reload_dir(),
                Err(OpError::InvalidName(e)) => {
                    let msg = self.name_error_text(e);
                    self.modal = Some(Modal::Rename {
                        target,
                        original_name,
                        input,
                        error: Some(msg),
                    });
                }
                Err(err) => {
                    self.modal = Some(Modal::Rename {
                        target,
                        original_name,
                        input,
                        error: Some(err.to_string()),
                    });
                }
            },
            Modal::Conflict {
                sources,
                dest,
                focus_btn,
                ..
            } => match focus_btn {
                1 => self.spawn_copy_job(sources, dest, ConflictPolicy::KeepBoth),
                2 => self.spawn_copy_job(sources, dest, ConflictPolicy::Replace),
                _ => {}
            },
            Modal::EmptyTrash { focus_confirm } => {
                if focus_confirm {
                    self.start_empty_trash();
                }
            }
            Modal::ConfirmRun {
                path,
                name,
                in_terminal,
                focus_confirm,
            } => {
                if focus_confirm {
                    if let Err(err) = set_executable(&path, true) {
                        let msg = self
                            .messages
                            .get_with_args("files-err-operation", &[("detail", &err.to_string())]);
                        self.banner = Some((AlertKind::Error, msg));
                    } else {
                        self.reload_dir();
                        self.launch_program(&path, &name, in_terminal);
                    }
                }
            }
            Modal::QuickLook { target, name, .. } => {
                if target.is_dir() {
                    self.navigate_to(target, true);
                } else {
                    self.open_with_default(&target, &name);
                }
            }
            Modal::OpenWith {
                path,
                name,
                mime,
                apps,
                selected,
                set_default,
                ..
            } => {
                if let Some(app) = apps.get(selected) {
                    if set_default {
                        let _ = open_with::set_default_desktop_app(&app.desktop_id, &mime);
                    }
                    if let Err(detail) = open_with::launch_with_desktop_app(app, &path) {
                        let msg = self
                            .messages
                            .get_with_args("files-err-launch", &[("name", &name), ("detail", &detail)]);
                        self.banner = Some((AlertKind::Error, msg));
                    }
                }
            }
        }
    }

    fn name_error_text(&self, err: NameError) -> String {
        match err {
            NameError::Empty => self.messages.get("files-err-empty-name"),
            NameError::InvalidSlash => self.messages.get("files-err-invalid-name"),
            NameError::AlreadyExists => self.messages.get("files-err-exists"),
        }
    }

    fn handle_modal_key(&mut self, key: KeyEvent, mods: Modifiers) -> Action {
        if key.keysym == Keysym::Escape {
            self.modal = None;
            return Action::Redraw;
        }
        match self.modal.as_mut() {
            Some(Modal::NewFolder { input, error }) | Some(Modal::Rename { input, error, .. }) => {
                if matches!(key.keysym, Keysym::Return | Keysym::KP_Enter) {
                    self.submit_modal();
                    return Action::Redraw;
                }
                match input.handle_key(&key, mods) {
                    TextKeyResult::Changed => {
                        *error = None;
                        Action::Redraw
                    }
                    TextKeyResult::CursorMoved => Action::Redraw,
                    TextKeyResult::Copy(Some(t)) => Action::Copy(t),
                    TextKeyResult::RequestPaste => Action::Paste,
                    _ => Action::Ignore,
                }
            }
            Some(Modal::Conflict { focus_btn, .. }) => match key.keysym {
                Keysym::Tab | Keysym::Right => {
                    *focus_btn = (*focus_btn + 1) % 3;
                    Action::Redraw
                }
                Keysym::Left => {
                    *focus_btn = (*focus_btn + 2) % 3;
                    Action::Redraw
                }
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    self.submit_modal();
                    Action::Redraw
                }
                _ => Action::Ignore,
            },
            Some(Modal::EmptyTrash { focus_confirm } | Modal::ConfirmRun { focus_confirm, .. }) => {
                match key.keysym {
                    Keysym::Tab | Keysym::Left | Keysym::Right => {
                        *focus_confirm = !*focus_confirm;
                        Action::Redraw
                    }
                    Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                        self.submit_modal();
                        Action::Redraw
                    }
                    _ => Action::Ignore,
                }
            }
            Some(Modal::QuickLook { data, scroll, .. }) => match key.keysym {
                Keysym::space => {
                    self.modal = None;
                    Action::Redraw
                }
                Keysym::Return | Keysym::KP_Enter => {
                    self.submit_modal();
                    Action::Redraw
                }
                Keysym::Down | Keysym::Page_Down => {
                    let max_scroll = quick_look_max_scroll(data.as_ref());
                    let step = if key.keysym == Keysym::Page_Down { 10 } else { 1 };
                    *scroll = (*scroll + step).min(max_scroll);
                    Action::Redraw
                }
                Keysym::Up | Keysym::Page_Up => {
                    let step = if key.keysym == Keysym::Page_Up { 10 } else { 1 };
                    *scroll = scroll.saturating_sub(step);
                    Action::Redraw
                }
                _ => Action::Ignore,
            },
            Some(Modal::OpenWith {
                apps,
                selected,
                set_default,
                scroll,
                ..
            }) => match key.keysym {
                Keysym::Up if !apps.is_empty() => {
                    *selected = selected.saturating_sub(1);
                    if *selected < *scroll {
                        *scroll = *selected;
                    }
                    Action::Redraw
                }
                Keysym::Down if !apps.is_empty() => {
                    *selected = (*selected + 1).min(apps.len() - 1);
                    if *selected >= *scroll + 6 {
                        *scroll = *selected - 5;
                    }
                    Action::Redraw
                }
                Keysym::space => {
                    *set_default = !*set_default;
                    Action::Redraw
                }
                Keysym::Return | Keysym::KP_Enter => {
                    self.submit_modal();
                    Action::Redraw
                }
                _ => Action::Ignore,
            },
            None => Action::Ignore,
        }
    }

    fn handle_key(&mut self, key: KeyEvent, mods: Modifiers) -> Action {
        if self.modal.is_some() {
            return self.handle_modal_key(key, mods);
        }
        if self.menu.is_visible() {
            return match key.keysym {
                Keysym::Escape => {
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
                    if let Some(item) = self.menu.selected_item() {
                        let id = item.id;
                        self.execute_menu_action(id)
                    } else {
                        self.menu.close();
                        Action::Redraw
                    }
                }
                _ => Action::Ignore,
            };
        }

        if mods.ctrl && matches!(key.keysym, Keysym::f | Keysym::F) {
            self.focus = FocusTarget::Search;
            self.search.select_all();
            return Action::Redraw;
        }
        if mods.ctrl && matches!(key.keysym, Keysym::l | Keysym::L) {
            self.focus = FocusTarget::Path;
            self.path_input.set_text(&self.cwd.to_string_lossy());
            self.path_input.select_all();
            return Action::Redraw;
        }

        if self.focus == FocusTarget::Search {
            if key.keysym == Keysym::Escape {
                if !self.search.text().is_empty() {
                    self.search.set_text("");
                    self.apply_search_filter();
                } else {
                    self.focus = FocusTarget::List;
                }
                return Action::Redraw;
            }
            return match self.search.handle_key(&key, mods) {
                TextKeyResult::Changed => {
                    self.apply_search_filter();
                    Action::Redraw
                }
                TextKeyResult::CursorMoved => Action::Redraw,
                TextKeyResult::Copy(Some(t)) => Action::Copy(t),
                TextKeyResult::RequestPaste => Action::Paste,
                _ => Action::Ignore,
            };
        }

        if self.focus == FocusTarget::Path {
            match key.keysym {
                Keysym::Escape => {
                    self.focus = FocusTarget::List;
                    return Action::Redraw;
                }
                Keysym::Return | Keysym::KP_Enter => {
                    let target = PathBuf::from(self.path_input.text().trim());
                    if target.is_dir() {
                        self.navigate_to(target, true);
                    } else {
                        let msg = self.messages.get_with_args(
                            "files-err-read-dir",
                            &[("detail", &target.to_string_lossy())],
                        );
                        self.banner = Some((AlertKind::Error, msg));
                    }
                    self.focus = FocusTarget::List;
                    return Action::Redraw;
                }
                _ => match self.path_input.handle_key(&key, mods) {
                    TextKeyResult::Changed | TextKeyResult::CursorMoved => return Action::Redraw,
                    TextKeyResult::Copy(Some(t)) => return Action::Copy(t),
                    TextKeyResult::RequestPaste => return Action::Paste,
                    _ => return Action::Ignore,
                },
            }
        }

        if mods.ctrl && mods.shift && matches!(key.keysym, Keysym::n | Keysym::N) {
            self.open_new_folder_modal();
            return Action::Redraw;
        }
        if mods.ctrl && matches!(key.keysym, Keysym::h | Keysym::H) {
            self.show_hidden = !self.show_hidden;
            self.reload_dir();
            return Action::Redraw;
        }

        // List / Grid navigation & shortcuts
        if (key.keysym == Keysym::F10 && mods.shift) || key.keysym == Keysym::Menu {
            if self.selected.is_empty()
                && let Some(cursor) = self.cursor
            {
                self.select_entry(cursor, false);
            }
            let (anchor, target) = {
                let hits = self.hits.borrow();
                let anchor = self.cursor.and_then(|cursor| {
                    hits.entry_rects
                        .iter()
                        .find(|(idx, _)| *idx == cursor)
                        .map(|(_, bounds)| Rect(bounds.0 + 24, bounds.1 + bounds.3 / 2, 1, 1))
                });
                (
                    anchor.unwrap_or(Rect(
                        hits.content_rect.0 + 24,
                        hits.content_rect.1 + 16,
                        1,
                        1,
                    )),
                    if self.cursor.is_some() {
                        FilesMenu::Selection
                    } else {
                        FilesMenu::Background
                    },
                )
            };
            self.open_menu(anchor, target);
            return Action::Redraw;
        }

        if mods.alt && key.keysym == Keysym::Left {
            self.go_back();
            return Action::Redraw;
        }
        if mods.alt && key.keysym == Keysym::Right {
            self.go_forward();
            return Action::Redraw;
        }
        if mods.ctrl && matches!(key.keysym, Keysym::c | Keysym::C) {
            self.copy_selected();
            return Action::Redraw;
        }
        if mods.ctrl && matches!(key.keysym, Keysym::v | Keysym::V) {
            self.start_paste(ConflictPolicy::Fail);
            return Action::Redraw;
        }
        if mods.ctrl && matches!(key.keysym, Keysym::a | Keysym::A) {
            self.selected = (0..self.entries.len()).collect();
            self.selection_anchor = self.cursor;
            return Action::Redraw;
        }

        match key.keysym {
            Keysym::F2 => {
                self.open_rename_modal();
                Action::Redraw
            }
            Keysym::F5 => {
                self.reload_dir();
                Action::Redraw
            }
            Keysym::Delete => {
                self.trash_selected();
                Action::Redraw
            }
            Keysym::BackSpace => {
                self.go_up();
                Action::Redraw
            }
            Keysym::Return | Keysym::KP_Enter => {
                self.open_selected();
                Action::Redraw
            }
            Keysym::space => {
                self.toggle_quick_look();
                Action::Redraw
            }
            Keysym::Up | Keysym::Down | Keysym::Left | Keysym::Right
                if !self.entries.is_empty() =>
            {
                if self.view == ViewMode::Columns && key.keysym == Keysym::Left {
                    self.go_up();
                    return Action::Redraw;
                }
                if self.view == ViewMode::Columns && key.keysym == Keysym::Right {
                    if self
                        .cursor
                        .and_then(|c| self.entries.get(c))
                        .is_some_and(|e| e.is_dir)
                    {
                        self.open_selected();
                        return Action::Redraw;
                    }
                    return Action::Ignore;
                }
                let cur = self.cursor.unwrap_or(0);
                let cols = grid_cols(self.hits.borrow().content_rect.2);
                let step: isize = match (self.view, key.keysym) {
                    (ViewMode::List | ViewMode::Columns, Keysym::Up) => -1,
                    (ViewMode::List | ViewMode::Columns, Keysym::Down) => 1,
                    (ViewMode::Grid, Keysym::Left) => -1,
                    (ViewMode::Grid, Keysym::Right) => 1,
                    (ViewMode::Grid, Keysym::Up) => -(cols as isize),
                    (ViewMode::Grid, Keysym::Down) => cols as isize,
                    _ => 0,
                };
                if step != 0 {
                    let next = (cur as isize + step)
                        .clamp(0, self.entries.len().saturating_sub(1) as isize)
                        as usize;
                    self.select_entry(next, mods.shift);
                    let (row_top, item_h) = match self.view {
                        ViewMode::List => (next as i32 * ROW_H, ROW_H),
                        ViewMode::Columns => (COLUMN_INSET + next as i32 * ROW_H, ROW_H),
                        ViewMode::Grid => {
                            (GRID_INSET + (next / cols) as i32 * GRID_CELL_H, GRID_CELL_H)
                        }
                    };
                    self.scroll.get_mut().scroll_to_reveal(row_top, item_h);
                    return Action::Redraw;
                }
                Action::Ignore
            }
            Keysym::slash if !mods.ctrl && !mods.alt => {
                self.focus = FocusTarget::Search;
                Action::Redraw
            }
            _ => Action::Ignore,
        }
    }

    fn handle_pointer(&mut self, pointer: Pointer, x: i32, y: i32) -> Action {
        self.pointer = (!matches!(pointer, Pointer::Leave)).then_some((x, y));

        if matches!(pointer, Pointer::Move) {
            let hits = self.hits.borrow();
            if self.menu.is_visible() {
                self.menu.pointer = Some((x, y));
                let hit = hits.menu_rows.iter().position(|r| r.contains(x, y));
                let prev = self.menu.highlighted;
                self.menu.set_highlighted(hit, true);
                return if prev != self.menu.highlighted {
                    Action::Redraw
                } else {
                    Action::Ignore
                };
            }
            let hover = hits.hover_target(x, y);
            if hover != self.last_hover {
                self.last_hover = hover;
                return Action::Redraw;
            }
            return Action::Ignore;
        }
        if matches!(pointer, Pointer::Leave) {
            let mut changed = self.last_hover.take().is_some();
            if self.menu.is_visible() {
                self.menu.pointer = None;
                self.menu
                    .set_highlighted(None, self.appearance.reduced_motion);
                changed = true;
            }
            return if changed {
                Action::Redraw
            } else {
                Action::Ignore
            };
        }

        let hits = self.hits.borrow().clone();

        match pointer {
            Pointer::Scroll(amount) => {
                if self.menu.is_visible() {
                    return Action::Ignore;
                }
                if let Some(modal) = &mut self.modal {
                    let step = if amount > 0.0 { 3 } else { -3 };
                    match modal {
                        Modal::QuickLook { data, scroll, .. } => {
                            let max_scroll = quick_look_max_scroll(data.as_ref());
                            let next = (*scroll as isize + step).clamp(0, max_scroll as isize) as usize;
                            if next != *scroll {
                                *scroll = next;
                                return Action::Redraw;
                            }
                        }
                        Modal::OpenWith { apps, scroll, .. } => {
                            let max_scroll = apps.len().saturating_sub(6);
                            let next = (*scroll as isize + step).clamp(0, max_scroll as isize) as usize;
                            if next != *scroll {
                                *scroll = next;
                                return Action::Redraw;
                            }
                        }
                        _ => {}
                    }
                    return Action::Ignore;
                }
                if self.modal.is_none()
                    && !self.menu.is_visible()
                    && hits.content_rect.contains(x, y)
                {
                    let delta = (amount * 2.5).round() as i32;
                    if self.scroll.get_mut().scroll_by(delta) {
                        return Action::Redraw;
                    }
                }
                Action::Ignore
            }
            Pointer::SecondaryPress => {
                if self.modal.is_some() {
                    return Action::Ignore;
                }
                let (ref places, ref devices) = self.cached_places;
                for (id, rect) in &hits.sidebar_items {
                    if rect.contains(x, y)
                        && let Some(p) = places
                            .iter()
                            .chain(devices.iter())
                            .find(|item| item.id == *id)
                        && let Some(drive_idx) = p.drive_idx
                    {
                        self.open_menu(Rect(x, y, 1, 1), FilesMenu::Drive(drive_idx));
                        return Action::Redraw;
                    }
                }
                if hits.content_rect.contains(x, y) {
                    self.focus = FocusTarget::List;
                    let target = if let Some((idx, _)) =
                        hits.entry_rects.iter().find(|(_, r)| r.contains(x, y))
                    {
                        if !self.selected.contains(idx) {
                            self.select_entry(*idx, false);
                        } else {
                            self.cursor = Some(*idx);
                        }
                        FilesMenu::Selection
                    } else {
                        FilesMenu::Background
                    };
                    self.open_menu(Rect(x, y, 1, 1), target);
                    return Action::Redraw;
                }
                Action::Ignore
            }
            Pointer::SecondaryRelease | Pointer::Move | Pointer::Leave => Action::Ignore,
            Pointer::Press => {
                if let Some(modal) = &mut self.modal {
                    if hits.modal_cancel.is_some_and(|r| r.contains(x, y))
                        || hits.modal_close.is_some_and(|r| r.contains(x, y))
                    {
                        self.modal = None;
                        return Action::Redraw;
                    }
                    if hits.open_with_default_check.is_some_and(|r| r.contains(x, y))
                        && let Modal::OpenWith { set_default, .. } = modal
                    {
                        *set_default = !*set_default;
                        return Action::Redraw;
                    }
                    if let Some((idx, _)) = hits.open_with_rows.iter().find(|(_, r)| r.contains(x, y))
                        && let Modal::OpenWith { selected, .. } = modal
                    {
                        *selected = *idx;
                        return Action::Redraw;
                    }
                    if hits.quick_look_open.is_some_and(|r| r.contains(x, y)) {
                        self.submit_modal();
                        return Action::Redraw;
                    }
                    if hits.modal_keep_both.is_some_and(|r| r.contains(x, y))
                        && let Modal::Conflict { focus_btn, .. } = modal
                    {
                        *focus_btn = 1;
                        self.submit_modal();
                        return Action::Redraw;
                    }
                    if hits.modal_confirm.is_some_and(|r| r.contains(x, y)) {
                        match modal {
                            Modal::Conflict { focus_btn, .. } => *focus_btn = 2,
                            Modal::EmptyTrash { focus_confirm }
                            | Modal::ConfirmRun { focus_confirm, .. } => *focus_confirm = true,
                            _ => {}
                        }
                        self.submit_modal();
                        return Action::Redraw;
                    }
                    return Action::Redraw;
                }

                if self.menu.open {
                    if let Some(idx) = hits.menu_rows.iter().position(|r| r.contains(x, y))
                        && let Some(item) = self.menu.items.get(idx)
                    {
                        return if item.disabled {
                            Action::Ignore
                        } else {
                            self.execute_menu_action(item.id)
                        };
                    }
                    self.menu.close();
                    return Action::Redraw;
                }

                if hits.close_btn.contains(x, y) {
                    return Action::Close;
                }
                if hits.minimize_btn.is_some_and(|r| r.contains(x, y)) {
                    return Action::Minimize;
                }
                if hits.maximize_btn.is_some_and(|r| r.contains(x, y)) {
                    return Action::ToggleMaximize;
                }
                if hits.back.contains(x, y) {
                    self.go_back();
                    return Action::Redraw;
                }
                if hits.forward.contains(x, y) {
                    self.go_forward();
                    return Action::Redraw;
                }
                if hits.view_list.contains(x, y) {
                    self.view = ViewMode::List;
                    return Action::Redraw;
                }
                if hits.view_grid.contains(x, y) {
                    self.view = ViewMode::Grid;
                    return Action::Redraw;
                }
                if hits.view_columns.contains(x, y) {
                    self.view = ViewMode::Columns;
                    return Action::Redraw;
                }
                for (crumb_path, crumb_rect) in &hits.path_crumbs {
                    if crumb_rect.contains(x, y) {
                        self.navigate_to(crumb_path.clone(), true);
                        return Action::Redraw;
                    }
                }
                if hits.menu_btn.contains(x, y) {
                    self.open_menu(hits.menu_btn, FilesMenu::Toolbar);
                    return Action::Redraw;
                }
                if hits.search.contains(x, y) {
                    self.focus = FocusTarget::Search;
                    return Action::Redraw;
                }
                if hits.path_bar.contains(x, y) {
                    self.focus = FocusTarget::Path;
                    self.path_input.set_text(&self.cwd.to_string_lossy());
                    self.path_input.select_all();
                    return Action::Redraw;
                }
                if hits.clear_search.is_some_and(|r| r.contains(x, y)) {
                    self.search.set_text("");
                    self.focus = FocusTarget::Search;
                    self.reload_dir();
                    return Action::Redraw;
                }
                if hits.cancel_op.is_some_and(|r| r.contains(x, y))
                    && let Some(op) = &self.active_op
                {
                    op.cancel.store(true, Ordering::Relaxed);
                    return Action::Redraw;
                }
                if hits.scope_this_folder.is_some_and(|r| r.contains(x, y)) {
                    if self.recursive_search {
                        self.recursive_search = false;
                        self.apply_search_filter();
                    }
                    return Action::Redraw;
                }
                if hits.scope_subfolders.is_some_and(|r| r.contains(x, y)) {
                    if !self.recursive_search {
                        self.recursive_search = true;
                        self.apply_search_filter();
                    }
                    return Action::Redraw;
                }

                // Inline drive eject button before row click
                for &(drive_idx, rect) in &hits.drive_eject_btns {
                    if rect.contains(x, y) {
                        self.start_eject_drive(drive_idx);
                        return Action::Redraw;
                    }
                }

                // Sidebar click
                let (ref places, ref devices) = self.cached_places;
                for (id, rect) in &hits.sidebar_items {
                    if rect.contains(x, y)
                        && let Some(p) = places
                            .iter()
                            .chain(devices.iter())
                            .find(|item| item.id == *id)
                    {
                        if let Some(drive_idx) = p.drive_idx {
                            self.start_mount_drive(drive_idx);
                        } else {
                            self.navigate_to(p.path.clone(), true);
                        }
                        return Action::Redraw;
                    }
                }

                // Window drag on empty header area
                if y < HEADER {
                    return Action::Move;
                }

                // Entry click / double-click
                if let Some((idx, _)) = hits.entry_rects.iter().find(|(_, r)| r.contains(x, y)) {
                    self.focus = FocusTarget::List;
                    let now = Instant::now();
                    let is_double = self.last_click.is_some_and(|(prev, t)| {
                        prev == *idx && now.duration_since(t).as_millis() < 420
                    });
                    self.select_entry(*idx, false);
                    self.last_click = Some((*idx, now));
                    if is_double {
                        self.open_selected();
                    }
                    return Action::Redraw;
                }

                self.focus = FocusTarget::List;
                self.selected.clear();
                self.selection_anchor = None;
                Action::Redraw
            }
            _ => Action::Ignore,
        }
    }
}

fn grid_cols(content_width: i32) -> usize {
    ((content_width - 18) / GRID_CELL_W).max(1) as usize
}

impl App for FilesApp {
    type Message = WorkerMsg;

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(w, h) => {
                self.size = (w, h);
                Action::Redraw
            }
            Event::Focus(focused) => {
                self.window_focused = focused;
                if !focused {
                    self.menu.close();
                }
                Action::Redraw
            }
            Event::Pointer(p, x, y) => self.handle_pointer(p, x, y),
            Event::Key(k, m) => self.handle_key(k, m),
            Event::Paste(text) => {
                if let Some(Modal::NewFolder { input, .. } | Modal::Rename { input, .. }) =
                    &mut self.modal
                {
                    input.insert_str(&text);
                    return Action::Redraw;
                }
                match self.focus {
                    FocusTarget::Search => {
                        self.search.insert_str(&text);
                        self.reload_dir();
                        Action::Redraw
                    }
                    FocusTarget::Path => {
                        self.path_input.insert_str(&text);
                        Action::Redraw
                    }
                    FocusTarget::List => {
                        self.start_paste(ConflictPolicy::Fail);
                        Action::Redraw
                    }
                }
            }
            Event::AppearanceChanged(appearance) => {
                self.appearance = appearance;
                self.theme = Theme::for_mode(appearance.mode);
                Action::Redraw
            }
            Event::Message(msg) => {
                match msg {
                    WorkerMsg::Progress {
                        done,
                        total,
                        deleting,
                    } => {
                        if let Some(op) = &mut self.active_op {
                            op.done = done;
                            op.total = total;
                            op.deleting = deleting;
                        }
                    }
                    WorkerMsg::Finished { ok_msg } => {
                        self.active_op = None;
                        if let Some(m) = ok_msg {
                            self.banner = Some((AlertKind::Success, m));
                        }
                        self.reload_dir();
                    }
                    WorkerMsg::Conflict {
                        name,
                        sources,
                        dest,
                    } => {
                        self.active_op = None;
                        self.modal = Some(Modal::Conflict {
                            name,
                            sources,
                            dest,
                            focus_btn: 0,
                        });
                    }
                    WorkerMsg::Cancelled => {
                        self.active_op = None;
                        self.banner = Some((
                            AlertKind::Warning,
                            self.messages.get("files-status-cancelled"),
                        ));
                        self.reload_dir();
                    }
                    WorkerMsg::Failed(detail) => {
                        self.active_op = None;
                        let msg = self
                            .messages
                            .get_with_args("files-err-operation", &[("detail", &detail)]);
                        self.banner = Some((AlertKind::Error, msg));
                        self.reload_dir();
                    }
                    WorkerMsg::DrivesUpdated(drives) => {
                        self.drives = drives;
                        self.cached_places = self.places();
                    }
                    WorkerMsg::DriveMounted { path } => {
                        self.navigate_to(path, true);
                    }
                    WorkerMsg::DriveEjected { label } => {
                        let msg = self
                            .messages
                            .get_with_args("files-status-ejected", &[("label", &label)]);
                        self.banner = Some((AlertKind::Success, msg));
                    }
                    WorkerMsg::SearchFinished {
                        generation,
                        entries,
                        truncated,
                    } => {
                        if generation == self.search_generation
                            && !self.search.text().trim().is_empty()
                        {
                            self.searching = false;
                            self.search_truncated = truncated;
                            self.entries = entries;
                            self.selected.clear();
                            self.cursor = (!self.entries.is_empty()).then_some(0);
                            self.selection_anchor = None;
                            self.scroll.get_mut().offset = 0;
                            self.columns_preview.borrow_mut().take();
                        }
                    }
                    WorkerMsg::QuickLookLoaded { target, data } => {
                        if let Some(Modal::QuickLook {
                            target: cur_target,
                            data: cur_data,
                            loading,
                            ..
                        }) = &mut self.modal
                            && *cur_target == target
                        {
                            *cur_data = Some(data);
                            *loading = false;
                        }
                    }
                    WorkerMsg::ArchiveFinished { name, compressed } => {
                        self.active_op = None;
                        let key = if compressed {
                            "files-status-compressed"
                        } else {
                            "files-status-extracted"
                        };
                        let msg = self.messages.get_with_args(key, &[("name", &name)]);
                        self.banner = Some((AlertKind::Success, msg));
                        self.reload_dir();
                    }
                }
                Action::Redraw
            }
            Event::Tick(dt) => {
                if self.menu.tick(dt, self.appearance.reduced_motion) {
                    Action::Animate
                } else {
                    Action::Redraw
                }
            }
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let (width, height) = self.size;
        let theme = self.theme;
        let appearance = self.appearance;
        let collapsed = width < 720;
        let sidebar_w = if collapsed { 100 } else { 220 };
        let main_x = sidebar_w + Metrics::SPACE_MD;
        let main_w = (width - main_x - 12).max(240);
        let search_bar_y = HEADER + 6;
        let show_scope_bar = !self.search.text().trim().is_empty();
        let progress_y = search_bar_y + if show_scope_bar { 38 } else { 0 };
        let alert_y = progress_y + if self.active_op.is_some() { 52 } else { 0 };
        let content_y = alert_y + if self.banner.is_some() { 48 } else { 0 };
        let content_rect = Rect(
            main_x,
            content_y,
            main_w,
            (height - content_y - PATH_BAR_H - 8).max(80),
        );
        let cols = grid_cols(main_w);
        let (content_size, viewport_size) = match self.view {
            ViewMode::List => (
                self.entries.len() as i32 * ROW_H,
                content_rect.3 - LIST_HEADER_HEIGHT,
            ),
            ViewMode::Grid => (
                GRID_INSET + self.entries.len().div_ceil(cols) as i32 * GRID_CELL_H,
                content_rect.3,
            ),
            ViewMode::Columns => (
                COLUMN_INSET + self.entries.len() as i32 * ROW_H,
                content_rect.3,
            ),
        };
        let mut scroll = ScrollState {
            offset: self.scroll.get().offset,
            content_size,
            viewport_size,
        };
        scroll.clamp();
        self.scroll.set(scroll);
        canvas.window_chrome(
            width,
            height,
            HEADER,
            Some(WindowSidebar {
                width: sidebar_w,
                toolbar_scrolled: scroll.offset > 0,
            }),
            theme,
            appearance,
        );

        let mut a11y = A11yTree::default();
        let prev_hits = self.hits.borrow().clone();
        let hovered = |rect: Rect| self.pointer.is_some_and(|(x, y)| rect.contains(x, y));

        let (ref places, ref devices) = self.cached_places;

        let place_items: Vec<SidebarItem<'_>> = places
            .iter()
            .map(|p| SidebarItem {
                id: p.id,
                label: &p.label,
                icon: p.icon,
                icon_color: Some(p.icon_color),
                badge: None,
                active: self.cwd == p.path || (p.is_trash && self.is_in_trash()),
                disabled: false,
            })
            .collect();
        let device_items: Vec<SidebarItem<'_>> = devices
            .iter()
            .map(|d| SidebarItem {
                id: d.id,
                label: &d.label,
                icon: d.icon,
                icon_color: Some(d.icon_color),
                badge: None,
                active: self.cwd == d.path,
                disabled: false,
            })
            .collect();
        let places_title = self.messages.get("files-places");
        let devices_title = self.messages.get("files-devices");
        let app_title = self.messages.get("files-title");
        let groups = [
            SidebarGroup {
                title: Some(&places_title),
                items: &place_items,
            },
            SidebarGroup {
                title: Some(&devices_title),
                items: &device_items,
            },
        ];

        let hovered_sb = prev_hits
            .sidebar_items
            .iter()
            .find(|(_, r)| hovered(*r))
            .map(|(id, _)| *id);
        let sidebar_rect = Rect(4, 0, sidebar_w - 8, height);
        let sb_layout = draw_sidebar(
            canvas,
            &mut a11y,
            sidebar_rect,
            &SidebarSpec {
                id: ids::SIDEBAR,
                title: None,
                groups: &groups,
                hovered: hovered_sb,
                focused: None,
                collapsed,
                top_inset: 38,
                style: SidebarStyle::Integrated {
                    window_focused: self.window_focused,
                },
            },
            theme,
            appearance,
        );
        let mut drive_eject_btns = Vec::new();
        if !collapsed {
            let dark = theme.is_dark();
            for &(id, rect) in &sb_layout.item_rects {
                let Some(place) = devices.iter().find(|d| d.id == id) else {
                    continue;
                };
                let Some(drive_idx) = place.drive_idx else {
                    continue;
                };
                let Some(drive) = self.drives.get(drive_idx) else {
                    continue;
                };
                if drive.mount_point.is_none() || rect.2 < 120 {
                    continue;
                }
                let btn = Rect(rect.0 + rect.2 - 26, rect.1 + (rect.3 - 20) / 2, 20, 20);
                if hovered(btn) {
                    let c = if dark {
                        Color(255, 255, 255)
                    } else {
                        Color(0, 0, 0)
                    };
                    canvas.alpha_rounded(btn, 6, c, if dark { 32 } else { 20 });
                }
                canvas.icon(
                    Rect(btn.0 + 3, btn.1 + 3, 14, 14),
                    UiIcon::Logout,
                    if hovered(btn) {
                        theme.text
                    } else {
                        theme.secondary
                    },
                );
                drive_eject_btns.push((drive_idx, btn));
            }
        }
        let wc = draw_window_controls(
            canvas,
            &mut a11y,
            (14, 19),
            &WindowControlsSpec {
                close_id: ids::CLOSE_BTN,
                close_label: &self.messages.get("files-close"),
                minimize_id: Some(ids::MINIMIZE_BTN),
                minimize_label: "Minimize",
                maximize_id: Some(ids::MAXIMIZE_BTN),
                maximize_label: "Zoom",
                window_focused: self.window_focused,
                pointer: self.pointer,
                pressed: false,
            },
            theme,
            appearance,
        );
        if !collapsed {
            let title_x = wc.group_rect.0 + wc.group_rect.2 + 12;
            let title_w = (sidebar_rect.0 + sidebar_rect.2 - title_x - 8).max(40);
            canvas.label(
                Rect(title_x, 16, title_w, 20),
                &app_title,
                Metrics::FONT_BODY,
                theme.text,
            );
        }

        // Top toolbar row (52px header, 36px toolbar capsules)
        let (nav_rect, nav_items) = draw_toolbar_group(
            canvas,
            &mut a11y,
            (main_x, 8),
            &[
                ToolbarItemSpec {
                    id: ids::BACK,
                    label: &self.messages.get("files-back"),
                    show_label: false,
                    icon: Some(UiIcon::ChevronLeft),
                    active: false,
                    state: ControlState {
                        hovered: hovered(prev_hits.back),
                        disabled: self.history_back.is_empty(),
                        ..Default::default()
                    },
                },
                ToolbarItemSpec {
                    id: ids::FORWARD,
                    label: &self.messages.get("files-forward"),
                    show_label: false,
                    icon: Some(UiIcon::ChevronRight),
                    active: false,
                    state: ControlState {
                        hovered: hovered(prev_hits.forward),
                        disabled: self.history_forward.is_empty(),
                        ..Default::default()
                    },
                },
            ],
            theme,
            appearance,
            self.pointer,
        );

        let menu_group_x = width - 48;
        let (_, right_items) = draw_toolbar_group(
            canvas,
            &mut a11y,
            (menu_group_x, 8),
            &[ToolbarItemSpec {
                id: ids::MENU_BTN,
                label: &self.messages.get("files-menu"),
                show_label: false,
                icon: Some(UiIcon::More),
                active: self.menu.is_visible() && self.menu.anchor == prev_hits.menu_btn,
                state: ControlState {
                    hovered: hovered(prev_hits.menu_btn),
                    ..Default::default()
                },
            }],
            theme,
            appearance,
            self.pointer,
        );

        let search_w = (main_w / 4).clamp(130, 196);
        let search_rect = Rect(menu_group_x - search_w - 10, 10, search_w, 32);
        let search_ph = self.messages.get("files-search-placeholder");
        draw_search_field(
            canvas,
            &mut a11y,
            search_rect,
            &self.search,
            &SearchFieldSpec {
                id: ids::SEARCH,
                placeholder: &search_ph,
                keycap: Some("/"),
                size: ControlSize::Default,
                focused: self.window_focused && self.focus == FocusTarget::Search,
            },
            theme,
            appearance,
        );

        let view_group_x = search_rect.0 - 122;
        let (_, view_items) = draw_toolbar_group(
            canvas,
            &mut a11y,
            (view_group_x, 8),
            &[
                ToolbarItemSpec {
                    id: ids::VIEW_LIST,
                    label: &self.messages.get("files-list-view"),
                    show_label: false,
                    icon: Some(UiIcon::List),
                    active: self.view == ViewMode::List,
                    state: ControlState {
                        hovered: hovered(prev_hits.view_list),
                        ..Default::default()
                    },
                },
                ToolbarItemSpec {
                    id: ids::VIEW_GRID,
                    label: &self.messages.get("files-grid-view"),
                    show_label: false,
                    icon: Some(UiIcon::Grid),
                    active: self.view == ViewMode::Grid,
                    state: ControlState {
                        hovered: hovered(prev_hits.view_grid),
                        ..Default::default()
                    },
                },
                ToolbarItemSpec {
                    id: ids::VIEW_COLUMNS,
                    label: &self.messages.get("files-columns-view"),
                    show_label: false,
                    icon: Some(UiIcon::Columns),
                    active: self.view == ViewMode::Columns,
                    state: ControlState {
                        hovered: hovered(prev_hits.view_columns),
                        ..Default::default()
                    },
                },
            ],
            theme,
            appearance,
            self.pointer,
        );

        // Path bar between nav_rect and view_group_x
        let path_x = nav_rect.0 + nav_rect.2 + 12;
        let path_w = (view_group_x - path_x - 10).max(0);
        let path_rect = Rect(path_x, 8, path_w, 36);
        if self.focus == FocusTarget::Path {
            draw_text_field(
                canvas,
                &mut a11y,
                Rect(path_rect.0, 10, path_rect.2, 32),
                &self.path_input,
                &TextFieldSpec {
                    id: ids::PATH_FIELD,
                    label: "",
                    placeholder: "/",
                    size: ControlSize::Default,
                    error: None,
                    focused: self.window_focused,
                    disabled: false,
                    reveal_hovered: false,
                },
                theme,
                appearance,
            );
        } else {
            let folder_title = if self.is_in_trash() {
                self.messages.get("files-trash")
            } else {
                self.cwd
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "/".to_owned())
            };
            let count_str = self.entries.len().to_string();
            let subtitle = self
                .messages
                .get_with_args("files-items-count", &[("count", &count_str)]);
            draw_toolbar_title(canvas, path_rect, &folder_title, Some(&subtitle), theme);
        }

        // Main content area
        let mut scope_this_folder_rect = None;
        let mut scope_subfolders_rect = None;
        if show_scope_bar {
            let dark = theme.is_dark();
            let this_lbl = self.messages.get("files-search-this-folder");
            let sub_lbl = self.messages.get("files-search-subfolders");
            let this_w = (canvas.measure_text(&this_lbl, Face::Interface, 12) + 20).max(80);
            let sub_w = (canvas.measure_text(&sub_lbl, Face::Interface, 12) + 20).max(100);
            let r_this = Rect(main_x, search_bar_y + 2, this_w, 28);
            let r_sub = Rect(main_x + this_w + 8, search_bar_y + 2, sub_w, 28);

            let draw_pill = |canvas: &mut Canvas<'_>, rect: Rect, active: bool, label: &str| {
                if active {
                    canvas.alpha_rounded(rect, 8, theme.accent, if dark { 75 } else { 42 });
                    canvas.stroke_rounded(rect, 8, 1, theme.accent);
                } else {
                    let c = if dark {
                        Color(255, 255, 255)
                    } else {
                        Color(0, 0, 0)
                    };
                    canvas.alpha_rounded(
                        rect,
                        8,
                        c,
                        if hovered(rect) {
                            if dark { 24 } else { 16 }
                        } else if dark {
                            12
                        } else {
                            8
                        },
                    );
                }
                let tw = canvas.measure_text(label, Face::Interface, 12).min(rect.2 - 12);
                canvas.label(
                    Rect(rect.0 + (rect.2 - tw) / 2, rect.1 + 5, rect.2 - 12, 18),
                    label,
                    12,
                    if active { theme.text } else { theme.secondary },
                );
            };

            draw_pill(canvas, r_this, !self.recursive_search, &this_lbl);
            draw_pill(canvas, r_sub, self.recursive_search, &sub_lbl);
            scope_this_folder_rect = Some(r_this);
            scope_subfolders_rect = Some(r_sub);

            let status_x = r_sub.0 + r_sub.2 + 12;
            let status_w = (main_x + main_w - status_x).max(0);
            if status_w > 60 {
                if self.searching {
                    let s_lbl = self.messages.get("files-search-searching");
                    canvas.label(
                        Rect(status_x, search_bar_y + 7, status_w, 18),
                        &s_lbl,
                        12,
                        theme.secondary,
                    );
                } else if self.search_truncated {
                    let t_lbl = self.messages.get("files-search-truncated");
                    canvas.label(
                        Rect(status_x, search_bar_y + 7, status_w, 18),
                        &t_lbl,
                        12,
                        theme.secondary,
                    );
                }
            }
        }

        let mut cancel_op_rect = None;
        if let Some(op) = &self.active_op {
            let bar = Rect(main_x, progress_y, main_w, 46);
            let done_s = op.done.to_string();
            let total_s = op.total.to_string();
            let key = if op.deleting {
                "files-progress-delete"
            } else {
                "files-progress-copy"
            };
            let stage = self
                .messages
                .get_with_args(key, &[("done", &done_s), ("total", &total_s)]);
            let pct = if op.total > 0 {
                ((op.done as f32 / op.total as f32) * 100.0)
                    .clamp(0.0, 100.0)
                    .round() as u8
            } else {
                0
            };
            draw_progress(
                canvas,
                &mut a11y,
                Rect(bar.0, bar.1 + 4, (bar.2 - 108).max(120), 36),
                &ProgressSpec {
                    id: ids::PROGRESS,
                    label: &stage,
                    percent: pct,
                    indeterminate_tick: None,
                },
                theme,
            );
            let c_rect = Rect(bar.0 + bar.2 - 96, bar.1 + 6, 96, 32);
            draw_button(
                canvas,
                &mut a11y,
                c_rect,
                &ButtonSpec {
                    id: ids::CANCEL_OP,
                    label: &self.messages.get("files-dialog-cancel"),
                    variant: ButtonVariant::Glass,
                    size: ControlSize::Default,
                    icon: None,
                    state: ControlState {
                        hovered: hovered(c_rect),
                        ..Default::default()
                    },
                    spinner_tick: 0,
                },
                theme,
                appearance,
            );
            cancel_op_rect = Some(c_rect);
        }

        if let Some((kind, msg)) = &self.banner {
            let alert_r = Rect(main_x, alert_y, main_w, 40);
            draw_alert(canvas, &mut a11y, alert_r, ids::ALERT, *kind, msg, theme);
        }
        let mut entry_rects = Vec::new();
        let mut clear_search_rect = None;

        if self.entries.is_empty() {
            let is_search = !self.search.text().is_empty();
            let empty_msg = if is_search {
                self.messages.get("files-empty-search")
            } else {
                self.messages.get("files-empty-folder")
            };
            let cx = content_rect.0 + content_rect.2 / 2;
            let cy = content_rect.1 + content_rect.3 / 2 - 20;
            canvas.icon(
                Rect(cx - 12, cy - 26, 24, 24),
                if is_search {
                    UiIcon::Search
                } else {
                    UiIcon::Folder
                },
                theme.secondary,
            );
            let mw = canvas.measure_text(&empty_msg, Face::Interface, 14);
            canvas.text(
                Rect(cx - mw / 2, cy + 4, mw + 4, 22),
                &empty_msg,
                Face::Interface,
                14,
                theme.secondary,
            );
            if is_search {
                let lbl = self.messages.get("files-clear-search");
                let bw = (canvas.measure_text(&lbl, Face::Interface, 13) + 32).max(120);
                let br = Rect(cx - bw / 2, cy + 36, bw, 32);
                draw_button(
                    canvas,
                    &mut a11y,
                    br,
                    &ButtonSpec {
                        id: ids::CLEAR_SEARCH,
                        label: &lbl,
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
                clear_search_rect = Some(br);
            }
        } else {
            let dark = theme.is_dark();
            match self.view {
                ViewMode::List => {
                    // Column headers
                    let hdr_y = content_rect.1 + 2;
                    let col_name = self.messages.get("files-col-name");
                    let col_size = self.messages.get("files-col-size");
                    let col_kind = self.messages.get("files-col-kind");
                    let size_col_x = content_rect.0 + content_rect.2 - 196;
                    let kind_col_x = content_rect.0 + content_rect.2 - 106;
                    canvas.text(
                        Rect(content_rect.0 + 36, hdr_y, 200, 22),
                        &col_name,
                        Face::Interface,
                        12,
                        theme.secondary,
                    );
                    canvas.text(
                        Rect(size_col_x, hdr_y, 84, 22),
                        &col_size,
                        Face::Interface,
                        12,
                        theme.secondary,
                    );
                    canvas.text(
                        Rect(kind_col_x, hdr_y, 90, 22),
                        &col_kind,
                        Face::Interface,
                        12,
                        theme.secondary,
                    );
                    let (sep_col, sep_a) = theme.separator_tint();
                    canvas.alpha_fill(
                        Rect(content_rect.0, hdr_y + 24, content_rect.2 - 12, 1),
                        sep_col,
                        sep_a,
                    );

                    let list_top = content_rect.1 + LIST_HEADER_HEIGHT;
                    let list_viewport = Rect(
                        content_rect.0,
                        list_top,
                        content_rect.2,
                        scroll.viewport_size,
                    );

                    canvas.with_clip(list_viewport, |canvas| {
                        for (idx, entry) in self.entries.iter().enumerate() {
                            let ry = list_top + idx as i32 * ROW_H - scroll.offset;
                            if ry + ROW_H < list_top || ry > content_rect.1 + content_rect.3 {
                                continue;
                            }
                            let row = Rect(content_rect.0, ry, content_rect.2 - 14, ROW_H - 2);
                            let is_sel = self.selected.contains(&idx);
                            let is_hov = hovered(row.intersection(list_viewport));
                            if is_sel {
                                canvas.alpha_rounded(
                                    row,
                                    8,
                                    theme.accent,
                                    if dark { 70 } else { 38 },
                                );
                                if self.window_focused
                                    && self.cursor == Some(idx)
                                    && self.focus == FocusTarget::List
                                {
                                    canvas.stroke_rounded(row, 8, 1, theme.accent);
                                }
                            } else if is_hov {
                                let c = if dark {
                                    Color(255, 255, 255)
                                } else {
                                    Color(0, 0, 0)
                                };
                                canvas.alpha_rounded(row, 8, c, if dark { 18 } else { 12 });
                            } else if idx % 2 == 1 {
                                let c = if dark {
                                    Color(255, 255, 255)
                                } else {
                                    Color(0, 0, 0)
                                };
                                canvas.alpha_rounded(row, 8, c, if dark { 10 } else { 8 });
                            }
                            let (icon, icon_col) = entry_icon_and_color(entry, theme);
                            canvas.icon(Rect(row.0 + 10, row.1 + 8, 16, 16), icon, icon_col);
                            let name_x = row.0 + 34;
                            let max_name_w = (size_col_x - name_x - 8).max(60);
                            if let Some(rel) = entry.relative_dir.as_deref().filter(|d| !d.is_empty())
                            {
                                let raw_name_w = canvas.measure_text(&entry.name, Face::Interface, 13);
                                let drawn_name_w = raw_name_w.min((max_name_w * 2) / 3);
                                canvas.label(
                                    Rect(name_x, row.1, drawn_name_w, row.3),
                                    &entry.name,
                                    13,
                                    theme.text,
                                );
                                let rem_w = max_name_w - drawn_name_w;
                                if rem_w > 32 {
                                    let rel_text = format!(" · {rel}");
                                    canvas.label(
                                        Rect(name_x + drawn_name_w + 4, row.1 + 1, rem_w - 4, row.3),
                                        &rel_text,
                                        12,
                                        theme.secondary,
                                    );
                                }
                            } else {
                                canvas.label(
                                    Rect(name_x, row.1, max_name_w, row.3),
                                    &entry.name,
                                    13,
                                    theme.text,
                                );
                            }
                            if !entry.is_dir {
                                let sz = format_size(entry.size);
                                canvas.text(
                                    Rect(size_col_x, row.1, 84, row.3),
                                    &sz,
                                    Face::Interface,
                                    12,
                                    theme.secondary,
                                );
                            }
                            let kind = self.entry_kind_label(entry);
                            canvas.text(
                                Rect(kind_col_x, row.1, 90, row.3),
                                &kind,
                                Face::Interface,
                                12,
                                theme.secondary,
                            );
                            entry_rects.push((idx, row.intersection(list_viewport)));
                        }
                    });
                    draw_scroll_edge(
                        canvas,
                        Rect(list_viewport.0, list_viewport.1, list_viewport.2, 8),
                        scroll.offset > 0,
                        theme,
                    );
                    draw_scrollbar(
                        canvas,
                        &mut a11y,
                        ids::SCROLLBAR,
                        list_viewport,
                        scroll,
                        theme,
                    );
                }
                ViewMode::Grid => {
                    canvas.with_clip(content_rect, |canvas| {
                        for (idx, entry) in self.entries.iter().enumerate() {
                            let col = (idx % cols) as i32;
                            let r = (idx / cols) as i32;
                            let cx = content_rect.0 + 4 + col * GRID_CELL_W;
                            let cy = content_rect.1 + GRID_INSET + r * GRID_CELL_H - scroll.offset;
                            if cy + GRID_CELL_H < content_rect.1
                                || cy > content_rect.1 + content_rect.3
                            {
                                continue;
                            }
                            let tile = Rect(cx, cy, GRID_CELL_W - 8, GRID_CELL_H - 8);
                            let is_sel = self.selected.contains(&idx);
                            if is_sel {
                                canvas.alpha_rounded(
                                    tile,
                                    12,
                                    theme.accent,
                                    if dark { 68 } else { 36 },
                                );
                                canvas.stroke_rounded(tile, 12, 1, theme.accent);
                            } else if hovered(tile.intersection(content_rect)) {
                                let c = if dark {
                                    Color(255, 255, 255)
                                } else {
                                    Color(0, 0, 0)
                                };
                                canvas.alpha_rounded(tile, 12, c, if dark { 18 } else { 12 });
                            }
                            let (icon, icon_col) = entry_icon_and_color(entry, theme);
                            canvas.large_icon(
                                Rect(tile.0 + (tile.2 - 48) / 2, tile.1 + 10, 48, 48),
                                icon,
                                icon_col,
                                theme,
                            );
                            let lw = canvas
                                .measure_text(&entry.name, Face::Interface, 12)
                                .min(tile.2 - 12);
                            canvas.label(
                                Rect(tile.0 + (tile.2 - lw) / 2, tile.1 + 64, tile.2 - 12, 22),
                                &entry.name,
                                12,
                                theme.text,
                            );
                            entry_rects.push((idx, tile.intersection(content_rect)));
                        }
                    });
                    draw_scroll_edge(
                        canvas,
                        Rect(content_rect.0, content_rect.1, content_rect.2, 8),
                        scroll.offset > 0,
                        theme,
                    );
                    draw_scrollbar(
                        canvas,
                        &mut a11y,
                        ids::SCROLLBAR,
                        content_rect,
                        scroll,
                        theme,
                    );
                }
                ViewMode::Columns => {
                    // Column view: left directory column + right preview/children column
                    let col_w = (content_rect.2 / 2).clamp(200, 320);
                    let left_col = Rect(content_rect.0, content_rect.1, col_w, content_rect.3);
                    let right_col = Rect(
                        content_rect.0 + col_w + 1,
                        content_rect.1,
                        (content_rect.2 - col_w - 1).max(120),
                        content_rect.3,
                    );
                    canvas.alpha_fill(
                        Rect(content_rect.0 + col_w, content_rect.1, 1, content_rect.3),
                        theme.border,
                        180,
                    );

                    canvas.with_clip(left_col, |canvas| {
                        for (idx, entry) in self.entries.iter().enumerate() {
                            let ry = left_col.1 + COLUMN_INSET + idx as i32 * ROW_H - scroll.offset;
                            if ry + ROW_H < left_col.1 || ry > left_col.1 + left_col.3 {
                                continue;
                            }
                            let row = Rect(left_col.0 + 4, ry, left_col.2 - 14, ROW_H - 2);
                            let is_sel = self.selected.contains(&idx) || self.cursor == Some(idx);
                            if is_sel {
                                canvas.alpha_rounded(
                                    row,
                                    8,
                                    theme.accent,
                                    if dark { 75 } else { 42 },
                                );
                            } else if hovered(row.intersection(left_col)) {
                                let c = if dark {
                                    Color(255, 255, 255)
                                } else {
                                    Color(0, 0, 0)
                                };
                                canvas.alpha_rounded(row, 8, c, if dark { 18 } else { 12 });
                            }
                            let (icon, icon_col) = entry_icon_and_color(entry, theme);
                            canvas.icon(Rect(row.0 + 8, row.1 + 8, 16, 16), icon, icon_col);
                            let label_w = (row.2 - 48).max(40);
                            canvas.label(
                                Rect(row.0 + 30, row.1, label_w, row.3),
                                &entry.name,
                                13,
                                theme.text,
                            );
                            if entry.is_dir {
                                canvas.icon(
                                    Rect(row.0 + row.2 - 18, row.1 + 9, 14, 14),
                                    UiIcon::ChevronRight,
                                    theme.secondary,
                                );
                            }
                            entry_rects.push((idx, row.intersection(left_col)));
                        }
                    });
                    draw_scroll_edge(
                        canvas,
                        Rect(left_col.0, left_col.1, left_col.2, 8),
                        scroll.offset > 0,
                        theme,
                    );
                    draw_scrollbar(canvas, &mut a11y, ids::SCROLLBAR, left_col, scroll, theme);

                    // Right column: child directory contents or file quick-look card
                    let preview_entry = self
                        .cursor
                        .and_then(|c| self.entries.get(c))
                        .or_else(|| self.entries.first());
                    if let Some(entry) = preview_entry {
                        if entry.is_dir {
                            let mut preview_cache = self.columns_preview.borrow_mut();
                            let needs_refresh = preview_cache
                                .as_ref()
                                .is_none_or(|(p, h, _)| *p != entry.path || *h != self.show_hidden);
                            if needs_refresh {
                                let children = list_directory(&entry.path, self.show_hidden, "")
                                    .unwrap_or_default();
                                *preview_cache =
                                    Some((entry.path.clone(), self.show_hidden, children));
                            }
                            let children = preview_cache
                                .as_ref()
                                .map(|(_, _, c)| c.as_slice())
                                .unwrap_or(&[]);
                            if children.is_empty() {
                                canvas.label(
                                    Rect(right_col.0 + 16, right_col.1 + 16, right_col.2 - 32, 22),
                                    &self.messages.get("files-empty-folder"),
                                    13,
                                    theme.secondary,
                                );
                            } else {
                                for (i, child) in children.iter().enumerate() {
                                    let cy = right_col.1 + 4 + i as i32 * ROW_H;
                                    if cy + ROW_H > right_col.1 + right_col.3 {
                                        break;
                                    }
                                    let crow =
                                        Rect(right_col.0 + 8, cy, right_col.2 - 16, ROW_H - 2);
                                    let (c_icon, c_col) = entry_icon_and_color(child, theme);
                                    canvas.icon(
                                        Rect(crow.0 + 8, crow.1 + 8, 16, 16),
                                        c_icon,
                                        c_col,
                                    );
                                    canvas.label(
                                        Rect(crow.0 + 30, crow.1, (crow.2 - 36).max(40), crow.3),
                                        &child.name,
                                        13,
                                        theme.text,
                                    );
                                }
                            }
                        } else {
                            let cx = right_col.0 + right_col.2 / 2;
                            let cy = right_col.1 + 44;
                            let (p_icon, p_col) = entry_icon_and_color(entry, theme);
                            canvas.large_icon(Rect(cx - 28, cy, 56, 56), p_icon, p_col, theme);
                            let nw = canvas
                                .measure_text(&entry.name, Face::Interface, 14)
                                .min(right_col.2 - 28);
                            canvas.label(
                                Rect(cx - nw / 2, cy + 68, right_col.2 - 28, 22),
                                &entry.name,
                                14,
                                theme.text,
                            );
                            let kind = self.entry_kind_label(entry);
                            let meta = format!("{} · {}", kind, format_size(entry.size));
                            let mw = canvas
                                .measure_text(&meta, Face::Interface, 12)
                                .min(right_col.2 - 28);
                            canvas.label(
                                Rect(cx - mw / 2, cy + 94, right_col.2 - 28, 18),
                                &meta,
                                12,
                                theme.secondary,
                            );
                        }
                    }
                }
            }
        }

        // Bottom Path Bar
        let crumbs_data = self.path_components_chain();
        let pb_items: Vec<PathBarItem<'_>> = crumbs_data
            .iter()
            .map(|(lbl, _, icon)| PathBarItem {
                label: lbl.as_str(),
                icon: *icon,
                icon_color: if *icon == UiIcon::Folder {
                    Some(Color(54, 162, 255))
                } else {
                    None
                },
            })
            .collect();
        let hovered_crumb = prev_hits.path_crumbs.iter().position(|(_, r)| hovered(*r));
        let path_bar_rect = Rect(main_x, height - PATH_BAR_H - 4, main_w, PATH_BAR_H);
        let crumb_hits_raw = draw_path_bar(
            canvas,
            &mut a11y,
            path_bar_rect,
            ids::PATH_CRUMB_BASE,
            &pb_items,
            hovered_crumb,
            theme,
        );
        let path_crumbs: Vec<(PathBuf, Rect)> = crumb_hits_raw
            .into_iter()
            .filter_map(|(idx, r)| crumbs_data.get(idx).map(|(_, p, _)| (p.clone(), r)))
            .collect();

        // Context / actions menu
        let menu_rows = if self.menu.is_visible() {
            draw_menu(
                canvas,
                &mut a11y,
                ids::CTX_MENU,
                &self.menu,
                theme,
                appearance,
            )
            .map(|(_, rows)| rows)
            .unwrap_or_default()
        } else {
            Vec::new()
        };

        // Modals
        let mut modal_cancel = None;
        let mut modal_close = None;
        let mut modal_confirm = None;
        let mut modal_keep_both = None;
        let mut open_with_rows = Vec::new();
        let mut open_with_default_check = None;
        let mut quick_look_open = None;

        if let Some(modal) = &self.modal {
            match modal {
                Modal::NewFolder { input, error } => {
                    let (_inp, cl, c, ok) = draw_input_modal(
                        canvas,
                        &mut a11y,
                        &self.messages.get("files-dialog-new-folder-title"),
                        &self.messages.get("files-dialog-new-folder-body"),
                        input,
                        error.as_deref(),
                        &self.messages.get("files-dialog-cancel"),
                        &self.messages.get("files-dialog-create"),
                        self.pointer,
                        theme,
                        appearance,
                    );
                    modal_close = Some(cl);
                    modal_cancel = Some(c);
                    modal_confirm = Some(ok);
                }
                Modal::Rename {
                    original_name,
                    input,
                    error,
                    ..
                } => {
                    let body = self
                        .messages
                        .get_with_args("files-dialog-rename-body", &[("name", original_name)]);
                    let (_inp, cl, c, ok) = draw_input_modal(
                        canvas,
                        &mut a11y,
                        &self.messages.get("files-dialog-rename-title"),
                        &body,
                        input,
                        error.as_deref(),
                        &self.messages.get("files-dialog-cancel"),
                        &self.messages.get("files-dialog-confirm"),
                        self.pointer,
                        theme,
                        appearance,
                    );
                    modal_close = Some(cl);
                    modal_cancel = Some(c);
                    modal_confirm = Some(ok);
                }
                Modal::Conflict {
                    name, focus_btn, ..
                } => {
                    let (cl, c, kb, rep) = draw_conflict_modal(
                        canvas,
                        &mut a11y,
                        &self.messages.get("files-dialog-conflict-title"),
                        &self
                            .messages
                            .get_with_args("files-dialog-conflict-body", &[("name", name)]),
                        &self.messages.get("files-dialog-cancel"),
                        &self.messages.get("files-dialog-conflict-keep-both"),
                        &self.messages.get("files-dialog-conflict-replace"),
                        *focus_btn,
                        self.pointer,
                        theme,
                        appearance,
                    );
                    modal_close = Some(cl);
                    modal_cancel = Some(c);
                    modal_keep_both = Some(kb);
                    modal_confirm = Some(rep);
                }
                Modal::EmptyTrash { focus_confirm } => {
                    let layout = draw_dialog(
                        canvas,
                        &mut a11y,
                        &DialogSpec {
                            id: ids::DIALOG,
                            title: &self.messages.get("files-dialog-empty-trash-title"),
                            body: &self.messages.get("files-dialog-empty-trash-body"),
                            cancel_id: ids::DIALOG_CANCEL,
                            cancel_label: &self.messages.get("files-dialog-cancel"),
                            confirm_id: ids::DIALOG_CONFIRM,
                            confirm_label: &self.messages.get("files-action-empty-trash"),
                            dangerous: true,
                            cancel_state: ControlState {
                                focused: !*focus_confirm,
                                ..Default::default()
                            },
                            confirm_state: ControlState {
                                focused: *focus_confirm,
                                ..Default::default()
                            },
                            open_progress: 1.0,
                            pointer: self.pointer,
                        },
                        theme,
                        appearance,
                    );
                    modal_cancel = Some(layout.cancel_rect);
                    modal_confirm = Some(layout.confirm_rect);
                }
                Modal::ConfirmRun {
                    name,
                    focus_confirm,
                    ..
                } => {
                    let title = self
                        .messages
                        .get_with_args("files-dialog-run-title", &[("name", name)]);
                    let body = self
                        .messages
                        .get_with_args("files-dialog-run-body", &[("name", name)]);
                    let layout = draw_dialog(
                        canvas,
                        &mut a11y,
                        &DialogSpec {
                            id: ids::DIALOG,
                            title: &title,
                            body: &body,
                            cancel_id: ids::DIALOG_CANCEL,
                            cancel_label: &self.messages.get("files-dialog-cancel"),
                            confirm_id: ids::DIALOG_CONFIRM,
                            confirm_label: &self.messages.get("files-dialog-run-confirm"),
                            dangerous: false,
                            cancel_state: ControlState {
                                focused: !*focus_confirm,
                                ..Default::default()
                            },
                            confirm_state: ControlState {
                                focused: *focus_confirm,
                                ..Default::default()
                            },
                            open_progress: 1.0,
                            pointer: self.pointer,
                        },
                        theme,
                        appearance,
                    );
                    modal_cancel = Some(layout.cancel_rect);
                    modal_confirm = Some(layout.confirm_rect);
                }
                Modal::QuickLook {
                    name,
                    data,
                    scroll,
                    loading,
                    ..
                } => {
                    let (cl, close_r, open_r) = draw_quick_look_modal(
                        canvas,
                        &mut a11y,
                        name,
                        data.as_ref(),
                        *scroll,
                        *loading,
                        &self.messages,
                        self.pointer,
                        theme,
                        appearance,
                    );
                    modal_close = Some(cl);
                    modal_cancel = Some(close_r);
                    quick_look_open = Some(open_r);
                }
                Modal::OpenWith {
                    name,
                    mime,
                    apps,
                    selected,
                    set_default,
                    scroll,
                    ..
                } => {
                    let (cl, c_r, ok_r, rows, check_r) = draw_open_with_modal(
                        canvas,
                        &mut a11y,
                        name,
                        mime,
                        apps,
                        *selected,
                        *set_default,
                        *scroll,
                        &self.messages,
                        self.pointer,
                        theme,
                        appearance,
                    );
                    modal_close = Some(cl);
                    modal_cancel = Some(c_r);
                    modal_confirm = ok_r;
                    open_with_rows = rows;
                    open_with_default_check = Some(check_r);
                }
            }
        }

        *self.hits.borrow_mut() = HitState {
            sidebar_items: sb_layout.item_rects,
            drive_eject_btns,
            back: nav_items[0].1,
            forward: nav_items[1].1,
            path_bar: path_rect,
            view_list: view_items[0].1,
            view_grid: view_items[1].1,
            view_columns: view_items[2].1,
            search: search_rect,
            scope_this_folder: scope_this_folder_rect,
            scope_subfolders: scope_subfolders_rect,
            menu_btn: right_items[0].1,
            close_btn: wc.close_rect,
            minimize_btn: wc.minimize_rect,
            maximize_btn: wc.maximize_rect,
            content_rect,
            entry_rects,
            path_crumbs,
            clear_search: clear_search_rect,
            cancel_op: cancel_op_rect,
            menu_rows,
            modal_cancel,
            modal_close,
            modal_confirm,
            modal_keep_both,
            open_with_rows,
            open_with_default_check,
            quick_look_open,
        };
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_input_modal(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    title: &str,
    body: &str,
    input: &TextInputState,
    error: Option<&str>,
    cancel_lbl: &str,
    confirm_lbl: &str,
    pointer: Option<(i32, i32)>,
    theme: Theme,
    appearance: Appearance,
) -> (Rect, Rect, Rect, Rect) {
    let ch = if error.is_some() { 232 } else { 208 };
    let close_hovered = false;
    let layout = draw_modal(
        canvas,
        a11y,
        &ModalSpec {
            id: ids::DIALOG,
            close_id: ids::MODAL_CLOSE,
            title,
            subtitle: Some(body),
            width: 420,
            height: ch,
            pointer,
            close_hovered,
        },
        theme,
        appearance,
    );
    let field_r = Rect(
        layout.body_rect.0,
        layout.body_rect.1,
        layout.body_rect.2,
        40,
    );
    draw_text_field(
        canvas,
        a11y,
        field_r,
        input,
        &TextFieldSpec {
            id: ids::DIALOG_INPUT,
            label: "",
            placeholder: "",
            size: ControlSize::Large,
            error,
            focused: true,
            disabled: false,
            reveal_hovered: false,
        },
        theme,
        appearance,
    );
    let bw = (layout.footer_rect.2 - 12) / 2;
    let c_rect = Rect(
        layout.footer_rect.0,
        layout.footer_rect.1,
        bw,
        layout.footer_rect.3,
    );
    let ok_rect = Rect(
        layout.footer_rect.0 + bw + 12,
        layout.footer_rect.1,
        bw,
        layout.footer_rect.3,
    );
    draw_button(
        canvas,
        a11y,
        c_rect,
        &ButtonSpec {
            id: ids::DIALOG_CANCEL,
            label: cancel_lbl,
            variant: ButtonVariant::Glass,
            size: ControlSize::Large,
            icon: None,
            state: ControlState {
                hovered: pointer.is_some_and(|(px, py)| c_rect.contains(px, py)),
                ..Default::default()
            },
            spinner_tick: 0,
        },
        theme,
        appearance,
    );
    draw_button(
        canvas,
        a11y,
        ok_rect,
        &ButtonSpec {
            id: ids::DIALOG_CONFIRM,
            label: confirm_lbl,
            variant: ButtonVariant::Primary,
            size: ControlSize::Large,
            icon: None,
            state: ControlState {
                hovered: pointer.is_some_and(|(px, py)| ok_rect.contains(px, py)),
                ..Default::default()
            },
            spinner_tick: 0,
        },
        theme,
        appearance,
    );
    (field_r, layout.close_rect, c_rect, ok_rect)
}

fn quick_look_max_scroll(data: Option<&preview::QuickLookData>) -> usize {
    match data.map(|d| &d.content) {
        Some(preview::PreviewContent::Text { lines, .. }) => lines.len().saturating_sub(14),
        Some(preview::PreviewContent::Archive { entries, .. }) => entries.len().saturating_sub(12),
        _ => 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_quick_look_modal(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    name: &str,
    data: Option<&preview::QuickLookData>,
    scroll: usize,
    loading: bool,
    messages: &Messages,
    pointer: Option<(i32, i32)>,
    theme: Theme,
    appearance: Appearance,
) -> (Rect, Rect, Rect) {
    let subtitle = if loading || data.is_none() {
        messages.get("files-quicklook-loading")
    } else if let Some(d) = data {
        format!("{} · {}", d.mime_hint, format_size(d.size))
    } else {
        String::new()
    };
    let layout = draw_modal(
        canvas,
        a11y,
        &ModalSpec {
            id: ids::DIALOG,
            close_id: ids::MODAL_CLOSE,
            title: name,
            subtitle: Some(&subtitle),
            width: 620,
            height: 450,
            pointer,
            close_hovered: false,
        },
        theme,
        appearance,
    );

    let body = layout.body_rect;
    draw_preference_group(canvas, body, theme);

    if loading || data.is_none() {
        let lbl = messages.get("files-quicklook-loading");
        canvas.text_centered(body, &lbl, Face::Interface, 13, theme.secondary);
    } else if let Some(d) = data {
        match &d.content {
            preview::PreviewContent::Image(img) => {
                let inset = Rect(
                    body.0 + 8,
                    body.1 + 8,
                    (body.2 - 16).max(1),
                    (body.3 - 16).max(1),
                );
                canvas.image_contain(inset, 8, img);
            }
            preview::PreviewContent::Text { lines, truncated } => {
                let line_h = 18;
                let max_lines = ((body.3 - 20) / line_h).max(1) as usize;
                let mut y = body.1 + 10;
                for line in lines.iter().skip(scroll).take(max_lines) {
                    canvas.label_with_face(
                        Rect(body.0 + 12, y, body.2 - 24, line_h),
                        line,
                        Face::Mono,
                        12,
                        theme.text,
                    );
                    y += line_h;
                }
                if *truncated && scroll + max_lines >= lines.len() {
                    let note = messages.get("files-quicklook-truncated");
                    canvas.label(
                        Rect(body.0 + 12, body.1 + body.3 - 22, body.2 - 24, 16),
                        &note,
                        11,
                        theme.secondary,
                    );
                }
            }
            preview::PreviewContent::Archive { entries, total } => {
                let count_s = total.to_string();
                let header =
                    messages.get_with_args("files-quicklook-archive-count", &[("count", &count_s)]);
                canvas.label_semibold(
                    Rect(body.0 + 12, body.1 + 10, body.2 - 24, 20),
                    &header,
                    12,
                    theme.secondary,
                );
                let line_h = 18;
                let max_lines = ((body.3 - 42) / line_h).max(1) as usize;
                let mut y = body.1 + 34;
                for entry in entries.iter().skip(scroll).take(max_lines) {
                    canvas.label_with_face(
                        Rect(body.0 + 12, y, body.2 - 24, line_h),
                        entry,
                        Face::Mono,
                        12,
                        theme.text,
                    );
                    y += line_h;
                }
            }
            preview::PreviewContent::Directory { item_count } => {
                let count_s = item_count.to_string();
                let lbl = messages.get_with_args("files-quicklook-folder", &[("count", &count_s)]);
                canvas.text_centered(body, &lbl, Face::Interface, 14, theme.text);
            }
            preview::PreviewContent::Binary => {
                let lbl = messages.get("files-quicklook-binary");
                canvas.text_centered(body, &lbl, Face::Interface, 13, theme.secondary);
            }
        }
    }

    let bw = ((layout.footer_rect.2 - 12) / 2).min(160);
    let open_r = Rect(
        layout.footer_rect.0 + layout.footer_rect.2 - bw,
        layout.footer_rect.1,
        bw,
        layout.footer_rect.3,
    );
    let close_r = Rect(
        open_r.0 - bw - 12,
        layout.footer_rect.1,
        bw,
        layout.footer_rect.3,
    );
    draw_button(
        canvas,
        a11y,
        close_r,
        &ButtonSpec {
            id: ids::DIALOG_CANCEL,
            label: &messages.get("files-dialog-close"),
            variant: ButtonVariant::Glass,
            size: ControlSize::Large,
            icon: None,
            state: ControlState {
                hovered: pointer.is_some_and(|(px, py)| close_r.contains(px, py)),
                ..Default::default()
            },
            spinner_tick: 0,
        },
        theme,
        appearance,
    );
    draw_button(
        canvas,
        a11y,
        open_r,
        &ButtonSpec {
            id: ids::QUICK_LOOK_OPEN,
            label: &messages.get("files-action-open"),
            variant: ButtonVariant::Primary,
            size: ControlSize::Large,
            icon: None,
            state: ControlState {
                hovered: pointer.is_some_and(|(px, py)| open_r.contains(px, py)),
                focused: true,
                ..Default::default()
            },
            spinner_tick: 0,
        },
        theme,
        appearance,
    );
    (layout.close_rect, close_r, open_r)
}

#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn draw_open_with_modal(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    name: &str,
    mime: &str,
    apps: &[open_with::DesktopApp],
    selected: usize,
    set_default: bool,
    scroll: usize,
    messages: &Messages,
    pointer: Option<(i32, i32)>,
    theme: Theme,
    appearance: Appearance,
) -> (Rect, Rect, Option<Rect>, Vec<(usize, Rect)>, Rect) {
    let title = messages.get_with_args("files-open-with-title", &[("name", name)]);
    let layout = draw_modal(
        canvas,
        a11y,
        &ModalSpec {
            id: ids::DIALOG,
            close_id: ids::MODAL_CLOSE,
            title: &title,
            subtitle: Some(mime),
            width: 460,
            height: 410,
            pointer,
            close_hovered: false,
        },
        theme,
        appearance,
    );

    let body = layout.body_rect;
    let check_h = 30;
    let list_r = Rect(body.0, body.1, body.2, (body.3 - check_h - 10).max(80));
    draw_preference_group(canvas, list_r, theme);

    let mut rows = Vec::new();
    if apps.is_empty() {
        let empty = messages.get("files-open-with-empty");
        canvas.text_centered(list_r, &empty, Face::Interface, 13, theme.secondary);
    } else {
        let row_h = 34;
        let visible = ((list_r.3 - 8) / row_h).max(1) as usize;
        let mut ry = list_r.1 + 4;
        for (idx, app) in apps.iter().enumerate().skip(scroll).take(visible) {
            let rr = Rect(list_r.0 + 6, ry, list_r.2 - 12, row_h - 2);
            let is_sel = idx == selected;
            let is_hov = pointer.is_some_and(|(px, py)| rr.contains(px, py));
            if is_sel {
                canvas.alpha_rounded(rr, 8, theme.accent, 38);
            } else if is_hov {
                canvas.alpha_rounded(rr, 8, theme.text, 16);
            }
            canvas.label_semibold(
                Rect(rr.0 + 12, rr.1 + 7, (rr.2 / 2).max(100), 18),
                &app.name,
                13,
                theme.text,
            );
            canvas.label(
                Rect(rr.0 + rr.2 / 2 + 6, rr.1 + 8, (rr.2 / 2 - 16).max(40), 16),
                &app.desktop_id,
                11,
                theme.secondary,
            );
            rows.push((idx, rr));
            ry += row_h;
        }
    }

    let check_r = Rect(body.0, body.1 + body.3 - check_h, body.2, check_h);
    let always_lbl = messages.get("files-open-with-always");
    draw_checkbox(
        canvas,
        a11y,
        check_r,
        &ToggleSpec {
            id: ids::OPEN_WITH_ALWAYS,
            label: &always_lbl,
            checked: set_default,
            indeterminate: false,
            state: ControlState {
                hovered: pointer.is_some_and(|(px, py)| check_r.contains(px, py)),
                ..Default::default()
            },
            progress: None,
            lift: None,
        },
        theme,
    );

    let bw = (layout.footer_rect.2 - 12) / 2;
    let c_rect = Rect(
        layout.footer_rect.0,
        layout.footer_rect.1,
        bw,
        layout.footer_rect.3,
    );
    let ok_rect = Rect(
        layout.footer_rect.0 + bw + 12,
        layout.footer_rect.1,
        bw,
        layout.footer_rect.3,
    );
    draw_button(
        canvas,
        a11y,
        c_rect,
        &ButtonSpec {
            id: ids::DIALOG_CANCEL,
            label: &messages.get("files-dialog-cancel"),
            variant: ButtonVariant::Glass,
            size: ControlSize::Large,
            icon: None,
            state: ControlState {
                hovered: pointer.is_some_and(|(px, py)| c_rect.contains(px, py)),
                ..Default::default()
            },
            spinner_tick: 0,
        },
        theme,
        appearance,
    );
    let can_open = !apps.is_empty();
    draw_button(
        canvas,
        a11y,
        ok_rect,
        &ButtonSpec {
            id: ids::DIALOG_CONFIRM,
            label: &messages.get("files-action-open"),
            variant: ButtonVariant::Primary,
            size: ControlSize::Large,
            icon: None,
            state: ControlState {
                hovered: can_open && pointer.is_some_and(|(px, py)| ok_rect.contains(px, py)),
                disabled: !can_open,
                focused: can_open,
                ..Default::default()
            },
            spinner_tick: 0,
        },
        theme,
        appearance,
    );
    (
        layout.close_rect,
        c_rect,
        can_open.then_some(ok_rect),
        rows,
        check_r,
    )
}

#[allow(clippy::too_many_arguments)]
fn draw_conflict_modal(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    title: &str,
    body: &str,
    cancel_lbl: &str,
    keep_lbl: &str,
    replace_lbl: &str,
    focus_btn: usize,
    pointer: Option<(i32, i32)>,
    theme: Theme,
    appearance: Appearance,
) -> (Rect, Rect, Rect, Rect) {
    let layout = draw_modal(
        canvas,
        a11y,
        &ModalSpec {
            id: ids::DIALOG,
            close_id: ids::MODAL_CLOSE,
            title,
            subtitle: Some(body),
            width: 468,
            height: 192,
            pointer,
            close_hovered: false,
        },
        theme,
        appearance,
    );
    let bw = (layout.footer_rect.2 - 20) / 3;
    let c_rect = Rect(layout.footer_rect.0, layout.footer_rect.1, bw, 36);
    let kb_rect = Rect(layout.footer_rect.0 + bw + 10, layout.footer_rect.1, bw, 36);
    let rep_rect = Rect(
        layout.footer_rect.0 + (bw + 10) * 2,
        layout.footer_rect.1,
        bw,
        36,
    );
    draw_button(
        canvas,
        a11y,
        c_rect,
        &ButtonSpec {
            id: ids::DIALOG_CANCEL,
            label: cancel_lbl,
            variant: ButtonVariant::Glass,
            size: ControlSize::Default,
            icon: None,
            state: ControlState {
                focused: focus_btn == 0,
                hovered: pointer.is_some_and(|(px, py)| c_rect.contains(px, py)),
                ..Default::default()
            },
            spinner_tick: 0,
        },
        theme,
        appearance,
    );
    draw_button(
        canvas,
        a11y,
        kb_rect,
        &ButtonSpec {
            id: ids::DIALOG_KEEP_BOTH,
            label: keep_lbl,
            variant: ButtonVariant::Primary,
            size: ControlSize::Default,
            icon: None,
            state: ControlState {
                focused: focus_btn == 1,
                hovered: pointer.is_some_and(|(px, py)| kb_rect.contains(px, py)),
                ..Default::default()
            },
            spinner_tick: 0,
        },
        theme,
        appearance,
    );
    draw_button(
        canvas,
        a11y,
        rep_rect,
        &ButtonSpec {
            id: ids::DIALOG_CONFIRM,
            label: replace_lbl,
            variant: ButtonVariant::Danger,
            size: ControlSize::Default,
            icon: None,
            state: ControlState {
                focused: focus_btn == 2,
                hovered: pointer.is_some_and(|(px, py)| rep_rect.contains(px, py)),
                ..Default::default()
            },
            spinner_tick: 0,
        },
        theme,
        appearance,
    );
    (layout.close_rect, c_rect, kb_rect, rep_rect)
}

fn is_document_or_media_extension(path: &Path) -> bool {
    let Some(ext) = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase)
    else {
        return false;
    };
    matches!(
        ext.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "webp"
            | "svg"
            | "gif"
            | "bmp"
            | "ico"
            | "md"
            | "txt"
            | "pdf"
            | "doc"
            | "docx"
            | "odt"
            | "rtf"
            | "log"
            | "zip"
            | "tar"
            | "gz"
            | "xz"
            | "zst"
            | "7z"
            | "iso"
    )
}

fn entry_icon_and_color(entry: &FileEntry, theme: Theme) -> (UiIcon, Color) {
    if entry.is_dir {
        return (UiIcon::Folder, Color(46, 152, 255));
    }
    let dark = theme.is_dark();
    if entry.is_executable && !is_document_or_media_extension(&entry.path) {
        return (
            UiIcon::Terminal,
            if dark {
                Color(98, 214, 148)
            } else {
                Color(34, 152, 86)
            },
        );
    }
    let ext = entry
        .path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png" | "jpg" | "jpeg" | "webp" | "svg" | "gif" | "bmp" | "ico") => {
            (UiIcon::Image, Color(242, 146, 36))
        }
        Some(
            "rs" | "py" | "toml" | "json" | "sh" | "c" | "h" | "cpp" | "glsl" | "ftl" | "yaml"
            | "yml" | "js" | "ts" | "css" | "html",
        ) => (
            UiIcon::File,
            if dark {
                Color(156, 140, 248)
            } else {
                Color(110, 92, 224)
            },
        ),
        Some("md" | "txt" | "pdf" | "doc" | "docx" | "odt" | "rtf" | "log") => (
            UiIcon::File,
            if dark {
                Color(132, 168, 242)
            } else {
                Color(64, 114, 218)
            },
        ),
        Some("zip" | "tar" | "gz" | "xz" | "zst" | "7z" | "iso") => (
            UiIcon::File,
            if dark {
                Color(242, 178, 92)
            } else {
                Color(212, 134, 28)
            },
        ),
        _ => (UiIcon::File, theme.secondary),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_trash_request_only_opens_confirmation_for_nonempty_trash() {
        let opts = parse_cli(["--confirm-empty-trash".into()]).unwrap();
        assert!(opts.open_trash && opts.confirm_empty_trash);

        let dir = tempfile::tempdir().unwrap();
        let (tx, _rx) = channel::channel();
        let mut app = FilesApp::new(
            dir.path().to_path_buf(),
            Appearance::default(),
            Messages::new("en"),
            tx,
        );
        app.trash_dir = dir.path().join("Trash");
        let trash = trash_files_dir(&app.trash_dir);
        std::fs::create_dir_all(&trash).unwrap();
        app.cwd = trash.clone();
        app.execute_menu_action(ACT_EMPTY_TRASH);
        assert!(app.modal.is_none());

        let item = trash.join(".hidden");
        std::fs::write(&item, b"test fixture").unwrap();
        app.execute_menu_action(ACT_EMPTY_TRASH);
        assert!(matches!(
            app.modal,
            Some(Modal::EmptyTrash {
                focus_confirm: false
            })
        ));
        app.submit_modal();
        assert!(app.modal.is_none() && app.active_op.is_none());
        assert!(item.is_file());

        app.cwd = dir.path().to_path_buf();
        app.execute_menu_action(ACT_EMPTY_TRASH);
        assert!(app.modal.is_none());
    }

    #[test]
    fn wheel_scroll_uses_rendered_viewport_and_keeps_rows_below_headers() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, _rx) = channel::channel();
        let mut app = FilesApp::new(
            dir.path().to_path_buf(),
            Appearance::default(),
            Messages::new("en"),
            tx,
        );
        app.entries = (0..50)
            .map(|i| FileEntry {
                name: format!("File {i}"),
                path: dir.path().join(format!("File {i}")),
                is_dir: false,
                is_symlink: false,
                is_executable: false,
                size: 0,
                hidden: false,
                relative_dir: None,
            })
            .collect();
        app.view = ViewMode::List;

        let first = render_offscreen(WIDTH, HEIGHT, 1, |canvas| app.draw(canvas)).unwrap();
        let Rect(_, y, _, _) = app.hits.borrow().content_rect;
        let rows_y = y + LIST_HEADER_HEIGHT;
        let action = app.handle_pointer(Pointer::Scroll(8.0), WIDTH - 48, rows_y + 48);
        assert!(matches!(action, Action::Redraw));
        assert_eq!(app.scroll.get().offset, 20);

        let scrolled = render_offscreen(WIDTH, HEIGHT, 1, |canvas| app.draw(canvas)).unwrap();
        let band = (y * WIDTH * 4) as usize..(rows_y * WIDTH * 4) as usize;
        assert!(first.pixels[band.clone()] == scrolled.pixels[band]);
        assert!(
            app.hits
                .borrow()
                .entry_rects
                .iter()
                .all(|(_, row)| row.1 >= rows_y)
        );
    }

    #[test]
    fn search_focus_outline_follows_window_activation() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, _rx) = channel::channel();
        let mut app = FilesApp::new(
            dir.path().to_path_buf(),
            Appearance::default(),
            Messages::new("en"),
            tx,
        );
        app.focus = FocusTarget::Search;
        let focused = render_offscreen(WIDTH, HEIGHT, 1, |c| app.draw(c)).unwrap();
        app.event(Event::Focus(false));
        let inactive = render_offscreen(WIDTH, HEIGHT, 1, |c| app.draw(c)).unwrap();
        app.event(Event::Focus(true));
        let returned = render_offscreen(WIDTH, HEIGHT, 1, |c| app.draw(c)).unwrap();

        let Rect(x, y, w, _) = app.hits.borrow().search;
        assert!((y - 4..y).any(|row| {
            let i = (row * WIDTH + x + w / 2) as usize * 4;
            focused.pixels[i..i + 4] != inactive.pixels[i..i + 4]
        }));
        assert_eq!(focused.pixels, returned.pixels);
    }

    #[test]
    fn search_focus_does_not_trash_or_navigate_on_delete_or_backspace() {
        let dir = tempfile::tempdir().unwrap();
        let subdir = dir.path().join("child");
        std::fs::create_dir(&subdir).unwrap();
        let file_path = subdir.join("important.txt");
        std::fs::write(&file_path, "keep me").unwrap();

        let (tx, _rx) = channel::channel();
        let mut app = FilesApp::new(
            subdir.clone(),
            Appearance::default(),
            Messages::new("en"),
            tx,
        );
        app.cursor = Some(0);
        app.selected.insert(0);
        app.focus = FocusTarget::Search;
        app.search.set_text("imp");

        let make_key = |keysym| KeyEvent {
            raw_code: 0,
            keysym,
            utf8: None,
            time: 0,
        };
        let no_mods = Modifiers::default();
        let ctrl_mods = Modifiers {
            ctrl: true,
            ..Modifiers::default()
        };

        // Delete at end of search text must never fall through to trash_selected().
        let action = app.handle_key(make_key(Keysym::Delete), no_mods);
        assert!(matches!(action, Action::Ignore));
        assert!(file_path.exists(), "Delete in Search must not trash files");

        // Ctrl+C with no search text selected must never fall through to copy_selected().
        let action = app.handle_key(make_key(Keysym::c), ctrl_mods);
        assert!(matches!(action, Action::Ignore));
        assert!(app.clipboard.is_empty());

        // BackSpace when search is empty must never fall through to go_up().
        app.search.set_text("");
        let action = app.handle_key(make_key(Keysym::BackSpace), no_mods);
        assert!(matches!(action, Action::Ignore));
        assert_eq!(app.cwd, subdir);

        // Return in search must not open_selected() behind the user's back.
        let action = app.handle_key(make_key(Keysym::Return), no_mods);
        assert!(matches!(action, Action::Ignore));
        assert_eq!(app.cwd, subdir);
    }

    #[test]
    fn files_menu_tracks_clicked_target_and_keyboard_selection() {
        let dir = tempfile::tempdir().unwrap();
        let (tx, _rx) = channel::channel();
        let mut app = FilesApp::new(
            dir.path().to_path_buf(),
            Appearance::default(),
            Messages::new("en"),
            tx,
        );
        app.entries = [("Folder", true), ("README.md", false)]
            .into_iter()
            .map(|(name, is_dir)| FileEntry {
                name: name.into(),
                path: dir.path().join(name),
                is_dir,
                is_symlink: false,
                is_executable: false,
                size: 0,
                hidden: false,
                relative_dir: None,
            })
            .collect();
        render_offscreen(WIDTH, HEIGHT, 1, |canvas| app.draw(canvas)).unwrap();
        let hits = app.hits.borrow().clone();
        let actions = |app: &FilesApp| {
            app.menu
                .items
                .iter()
                .map(|item| item.id)
                .collect::<Vec<_>>()
        };
        let key = |keysym| KeyEvent {
            raw_code: 0,
            keysym,
            utf8: None,
            time: 0,
        };

        let Rect(x, y, _, _) = hits.entry_rects[0].1;
        app.handle_pointer(Pointer::SecondaryPress, x + 2, y + 2);
        assert_eq!(
            actions(&app),
            [
                ACT_OPEN,
                ACT_QUICK_LOOK,
                ACT_FOLDER_TERMINAL,
                ACT_COPY,
                ACT_RENAME,
                ACT_COMPRESS_TAR_GZ,
                ACT_COMPRESS_ZIP,
                ACT_TRASH
            ]
        );
        app.handle_key(key(Keysym::Escape), Modifiers::default());
        assert!(!app.menu.is_visible());
        assert_eq!(app.selected, BTreeSet::from([0]));

        let Rect(x, y, _, _) = hits.entry_rects[1].1;
        app.handle_pointer(Pointer::SecondaryPress, x + 2, y + 2);
        assert_eq!(
            actions(&app),
            [
                ACT_OPEN,
                ACT_OPEN_WITH,
                ACT_QUICK_LOOK,
                ACT_COPY,
                ACT_RENAME,
                ACT_COMPRESS_TAR_GZ,
                ACT_COMPRESS_ZIP,
                ACT_TRASH
            ]
        );
        assert!(app.menu.items.iter().all(|item| item.shortcut.is_none()));
        app.handle_key(key(Keysym::Escape), Modifiers::default());

        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        app.handle_key(key(Keysym::Up), shift);
        app.handle_key(key(Keysym::F10), shift);
        assert_eq!(
            actions(&app),
            [ACT_COPY, ACT_COMPRESS_TAR_GZ, ACT_COMPRESS_ZIP, ACT_TRASH]
        );
        assert_eq!(app.selected, BTreeSet::from([0, 1]));
        app.handle_key(key(Keysym::Escape), Modifiers::default());
        app.handle_key(key(Keysym::Down), shift);
        assert_eq!(app.selected, BTreeSet::from([1]));

        let Rect(x, y, _, h) = hits.content_rect;
        app.handle_pointer(Pointer::SecondaryPress, x + 2, y + h - 6);
        assert_eq!(
            actions(&app),
            [
                ACT_NEW_FOLDER,
                ACT_PASTE,
                ACT_TERMINAL,
                ACT_REFRESH,
                ACT_HIDDEN
            ]
        );
        app.handle_key(key(Keysym::Down), Modifiers::default());
        app.handle_key(key(Keysym::Down), Modifiers::default());
        assert_eq!(
            app.menu.selected_item().map(|item| item.id),
            Some(ACT_TERMINAL)
        );
        app.handle_key(key(Keysym::Escape), Modifiers::default());

        let Rect(x, y, _, _) = hits.menu_btn;
        app.handle_pointer(Pointer::Press, x + 2, y + 2);
        assert!(
            app.menu
                .items
                .iter()
                .any(|item| item.id == ACT_RENAME && item.shortcut.as_deref() == Some("F2"))
        );
        assert_eq!(app.menu.items.last().map(|item| item.id), Some(ACT_TRASH));
    }

    #[test]
    fn search_scope_toggle_and_async_search_generation_filtering() {
        let dir = tempfile::tempdir().unwrap();
        let nested = dir.path().join("sub");
        std::fs::create_dir(&nested).unwrap();
        std::fs::write(dir.path().join("alpha.txt"), "top").unwrap();
        std::fs::write(nested.join("alpha-nested.txt"), "nested").unwrap();

        let (tx, _rx) = channel::channel();
        let mut app = FilesApp::new(
            dir.path().to_path_buf(),
            Appearance::default(),
            Messages::new("en"),
            tx,
        );
        assert!(app.recursive_search);
        app.search.set_text("alpha");
        app.apply_search_filter();
        let current_gen = app.search_generation;
        assert!(app.searching);

        // Stale generation result is ignored
        app.event(Event::Message(WorkerMsg::SearchFinished {
            generation: current_gen.wrapping_sub(1),
            entries: Vec::new(),
            truncated: true,
        }));
        assert!(app.searching);

        // Current generation finishes search and updates entries
        let found = vec![FileEntry {
            name: "alpha-nested.txt".into(),
            path: nested.join("alpha-nested.txt"),
            is_dir: false,
            is_symlink: false,
            is_executable: false,
            size: 6,
            hidden: false,
            relative_dir: Some("sub".into()),
        }];
        app.event(Event::Message(WorkerMsg::SearchFinished {
            generation: current_gen,
            entries: found,
            truncated: false,
        }));
        assert!(!app.searching);
        assert_eq!(app.entries.len(), 1);
        assert_eq!(app.entries[0].relative_dir.as_deref(), Some("sub"));

        // Selecting that entry opens "Open containing folder" in context menu
        app.select_entry(0, false);
        app.open_menu(Rect(200, 200, 1, 1), FilesMenu::Selection);
        assert!(app.menu.items.iter().any(|i| i.id == ACT_OPEN_CONTAINING));

        // Toggling to This folder filters all_entries synchronously without background search
        app.recursive_search = false;
        app.apply_search_filter();
        assert!(!app.searching);
        assert_eq!(app.entries.len(), 1);
        assert_eq!(app.entries[0].name, "alpha.txt");
    }

    #[test]
    fn renders_files_offscreen_list_grid_and_context_menu_across_locales_and_themes() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::create_dir(tmp.path().join("Документи Київ")).unwrap();
        std::fs::write(tmp.path().join("README.md"), "# AstraOS\n").unwrap();
        std::fs::write(tmp.path().join("Нотатки.txt"), "Привіт").unwrap();

        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for locale in ["en", "uk", "ru"] {
                let (tx, _rx) = channel::channel();
                let mut app = FilesApp::new(
                    tmp.path().to_path_buf(),
                    Appearance {
                        mode,
                        ..Appearance::default()
                    },
                    Messages::new(locale),
                    tx,
                );
                assert_eq!(app.entries.len(), 3);
                app.selected.insert(0);
                app.open_menu(Rect(480, 210, 1, 1), FilesMenu::Selection);
                app.menu.set_anim_preview(1.0, 0.0);
                let s_list = render_offscreen(WIDTH, HEIGHT, 1, |c| app.draw(c)).unwrap();
                assert_eq!(s_list.width, WIDTH);

                app.menu.close_with_motion(true);
                app.view = ViewMode::Grid;
                let s_grid = render_offscreen(WIDTH, HEIGHT, 1, |c| app.draw(c)).unwrap();
                assert_eq!(s_grid.width, WIDTH);

                app.view = ViewMode::Columns;
                let s_cols = render_offscreen(WIDTH, HEIGHT, 1, |c| app.draw(c)).unwrap();
                assert_eq!(s_cols.width, WIDTH);
            }
        }
    }

    #[test]
    fn open_selected_runs_executable_program_and_prompts_for_non_executable_elf() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let marker = tmp.path().join("ran.txt");
        let script = tmp.path().join("run-me");
        std::fs::write(&script, "#!/bin/sh\necho launched > ran.txt\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();

        let elf_nonexec = tmp.path().join("my-binary");
        let mut elf_bytes = vec![0u8; 20];
        elf_bytes[0..4].copy_from_slice(b"\x7fELF");
        elf_bytes[4] = 2;
        elf_bytes[5] = 1;
        elf_bytes[16..18].copy_from_slice(&2u16.to_le_bytes());
        std::fs::write(&elf_nonexec, elf_bytes).unwrap();
        std::fs::set_permissions(&elf_nonexec, std::fs::Permissions::from_mode(0o644)).unwrap();

        let (tx, _rx) = channel::channel();
        let mut app = FilesApp::new(
            tmp.path().to_path_buf(),
            Appearance::default(),
            Messages::new("en"),
            tx,
        );

        // Selecting and opening the executable script spawns it directly in its directory.
        let run_idx = app.entries.iter().position(|e| e.name == "run-me").unwrap();
        app.select_entry(run_idx, false);
        app.open_selected();
        assert!(app.modal.is_none());

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while !marker.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            std::fs::read_to_string(&marker).unwrap().trim(),
            "launched"
        );

        // Selecting and opening a non-executable ELF opens ConfirmRun modal.
        let elf_idx = app
            .entries
            .iter()
            .position(|e| e.name == "my-binary")
            .unwrap();
        app.select_entry(elf_idx, false);
        app.open_selected();
        assert!(matches!(
            app.modal,
            Some(Modal::ConfirmRun {
                focus_confirm: true,
                ..
            })
        ));
        app.submit_modal();
        assert!(app.modal.is_none());
        assert_ne!(
            std::fs::metadata(&elf_nonexec).unwrap().permissions().mode() & 0o111,
            0
        );
    }

    #[test]
    fn context_menu_exposes_program_actions_for_elf_binaries_and_keeps_regular_files_clean() {
        use std::os::unix::fs::PermissionsExt;

        let tmp = tempfile::tempdir().unwrap();
        let make_elf = || {
            let mut b = vec![0u8; 20];
            b[0..4].copy_from_slice(b"\x7fELF");
            b[4] = 2;
            b[5] = 1;
            b[16..18].copy_from_slice(&3u16.to_le_bytes()); // ET_DYN PIE
            b
        };
        let exec_bin = tmp.path().join("tool-exec");
        std::fs::write(&exec_bin, make_elf()).unwrap();
        std::fs::set_permissions(&exec_bin, std::fs::Permissions::from_mode(0o755)).unwrap();

        let nonexec_bin = tmp.path().join("tool-raw");
        std::fs::write(&nonexec_bin, make_elf()).unwrap();
        std::fs::set_permissions(&nonexec_bin, std::fs::Permissions::from_mode(0o644)).unwrap();

        std::fs::write(tmp.path().join("plain.txt"), "hello").unwrap();

        let (tx, _rx) = channel::channel();
        let mut app = FilesApp::new(
            tmp.path().to_path_buf(),
            Appearance::default(),
            Messages::new("en"),
            tx,
        );
        let actions = |app: &FilesApp| app.menu.items.iter().map(|i| i.id).collect::<Vec<_>>();

        let idx_exec = app
            .entries
            .iter()
            .position(|e| e.name == "tool-exec")
            .unwrap();
        app.select_entry(idx_exec, false);
        app.open_menu(Rect(100, 100, 1, 1), FilesMenu::Selection);
        assert_eq!(
            actions(&app),
            [
                ACT_RUN,
                ACT_RUN_TERMINAL,
                ACT_TOGGLE_EXEC,
                ACT_OPEN_WITH,
                ACT_QUICK_LOOK,
                ACT_COPY,
                ACT_RENAME,
                ACT_COMPRESS_TAR_GZ,
                ACT_COMPRESS_ZIP,
                ACT_TRASH
            ]
        );
        assert!(app.menu.items.iter().find(|i| i.id == ACT_TOGGLE_EXEC).unwrap().checked);

        let idx_nonexec = app
            .entries
            .iter()
            .position(|e| e.name == "tool-raw")
            .unwrap();
        app.select_entry(idx_nonexec, false);
        app.open_menu(Rect(100, 100, 1, 1), FilesMenu::Selection);
        assert_eq!(
            actions(&app),
            [
                ACT_RUN,
                ACT_RUN_TERMINAL,
                ACT_TOGGLE_EXEC,
                ACT_OPEN_WITH,
                ACT_QUICK_LOOK,
                ACT_COPY,
                ACT_RENAME,
                ACT_COMPRESS_TAR_GZ,
                ACT_COMPRESS_ZIP,
                ACT_TRASH
            ]
        );
        assert!(!app.menu.items.iter().find(|i| i.id == ACT_TOGGLE_EXEC).unwrap().checked);

        let idx_plain = app
            .entries
            .iter()
            .position(|e| e.name == "plain.txt")
            .unwrap();
        app.select_entry(idx_plain, false);
        app.open_menu(Rect(100, 100, 1, 1), FilesMenu::Selection);
        assert_eq!(
            actions(&app),
            [
                ACT_OPEN,
                ACT_OPEN_WITH,
                ACT_QUICK_LOOK,
                ACT_COPY,
                ACT_RENAME,
                ACT_COMPRESS_TAR_GZ,
                ACT_COMPRESS_ZIP,
                ACT_TRASH
            ]
        );
    }

    #[test]
    fn space_toggles_quick_look_and_zip_menu_offers_extract() {
        let tmp = tempfile::tempdir().unwrap();
        let note = tmp.path().join("readme.txt");
        std::fs::write(&note, "hello world").unwrap();
        let zip = compress_paths_to_archive(&[note], tmp.path(), ArchiveFormat::Zip).unwrap();

        let (tx, _rx) = channel::channel();
        let mut app = FilesApp::new(
            tmp.path().to_path_buf(),
            Appearance::default(),
            Messages::new("en"),
            tx,
        );

        let zip_idx = app
            .entries
            .iter()
            .position(|e| e.path == zip)
            .unwrap();
        app.select_entry(zip_idx, false);
        app.open_menu(Rect(100, 100, 1, 1), FilesMenu::Selection);
        assert!(app.menu.items.iter().any(|i| i.id == ACT_EXTRACT_ARCHIVE));
        assert!(app.menu.items.iter().any(|i| i.id == ACT_COMPRESS_TAR_GZ));
        app.menu.close();

        let key = |keysym| KeyEvent {
            raw_code: 0,
            keysym,
            utf8: None,
            time: 0,
        };
        let txt_idx = app
            .entries
            .iter()
            .position(|e| e.name == "readme.txt")
            .unwrap();
        app.select_entry(txt_idx, false);
        app.handle_key(key(Keysym::space), Modifiers::default());
        assert!(matches!(app.modal, Some(Modal::QuickLook { .. })));

        // Populate loaded preview and render both QuickLook and OpenWith modals offscreen.
        let txt_path = app.entries[txt_idx].path.clone();
        let ql_data = preview::load_quick_look(&txt_path);
        app.event(Event::Message(WorkerMsg::QuickLookLoaded {
            target: txt_path.clone(),
            data: ql_data,
        }));
        let ql_surface = render_offscreen(WIDTH, HEIGHT, 1, |canvas| app.draw(canvas)).unwrap();
        assert_eq!(ql_surface.width, WIDTH);

        app.handle_key(key(Keysym::space), Modifiers::default());
        assert!(app.modal.is_none());

        app.open_with_modal();
        assert!(matches!(app.modal, Some(Modal::OpenWith { .. })));
        let ow_surface = render_offscreen(WIDTH, HEIGHT, 1, |canvas| app.draw(canvas)).unwrap();
        assert_eq!(ow_surface.width, WIDTH);
    }
}
