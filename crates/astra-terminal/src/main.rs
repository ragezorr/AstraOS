mod session;

use std::{cell::RefCell, path::PathBuf, process::ExitCode};

use alacritty_terminal::{
    event::Event as PtyEvent,
    grid::{Dimensions, Scroll},
    index::{Column, Line, Point, Side},
    selection::{Selection, SelectionType},
    term::{TermMode, cell::Flags},
    vte::ansi::{Color as Ansi, CursorShape, NamedColor, Rgb},
};
use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, App, Appearance, Canvas, Color, ControlState, CursorShape as PointerCursor,
    Event, Face, KeyEvent, Keysym, MenuItem, MenuState, Modifiers, Pointer, Rect, ScrollState,
    SpringValue, TabBarSpec, TabItem, Theme, ThemeMode, ToolbarItemSpec, UiIcon, WidgetId,
    WindowControlsSpec, WindowOptions,
    channel::{self, Sender},
    draw_menu, draw_scrollbar, draw_tab_bar, draw_toolbar_group, draw_tooltip,
    draw_window_controls, render_offscreen,
};
use session::{CELL_HEIGHT, CELL_WIDTH, Session, Size};

const HEADER: i32 = 52;
const TAB_BAR_H: i32 = 38;
const GRID_X: i32 = 16;
const GRID_Y: i32 = HEADER + 12;
const WIDTH: i32 = 770;
const HEIGHT: i32 = 470;

const ID_MENU_BTN: WidgetId = WidgetId(2);
const ID_CLOSE_BTN: WidgetId = WidgetId(3);
const ID_MINIMIZE_BTN: WidgetId = WidgetId(4);
const ID_MAXIMIZE_BTN: WidgetId = WidgetId(5);
const ID_TAB_BAR: WidgetId = WidgetId(10);
const ID_SCROLLBAR: WidgetId = WidgetId(11);
const ID_MENU: WidgetId = WidgetId(20);
const ID_TOOLTIP: WidgetId = WidgetId(21);

const ACT_COPY: u32 = 1;
const ACT_PASTE: u32 = 2;
const ACT_NEW_TAB: u32 = 3;
const ACT_CLOSE_TAB: u32 = 4;

struct CliOptions {
    directory: Option<PathBuf>,
    snapshot: Option<PathBuf>,
    theme_override: Option<ThemeMode>,
    locale_override: Option<String>,
    open_menu: bool,
    command: Option<Vec<String>>,
}

fn parse_cli<I: IntoIterator<Item = std::ffi::OsString>>(args: I) -> Result<CliOptions, String> {
    let mut iter = args.into_iter();
    let mut opts = CliOptions {
        directory: None,
        snapshot: None,
        theme_override: None,
        locale_override: None,
        open_menu: false,
        command: None,
    };
    while let Some(arg) = iter.next() {
        let Some(flag) = arg.to_str() else {
            return Err("invalid UTF-8 flag".to_owned());
        };
        match flag {
            "--working-directory" => {
                let path = iter
                    .next()
                    .ok_or_else(|| "missing path after --working-directory".to_owned())?;
                opts.directory = Some(PathBuf::from(path));
            }
            "--snapshot" => {
                let path = iter
                    .next()
                    .ok_or_else(|| "missing path after --snapshot".to_owned())?;
                opts.snapshot = Some(PathBuf::from(path));
            }
            "--theme" => {
                let val = iter
                    .next()
                    .and_then(|v| v.into_string().ok())
                    .ok_or_else(|| "missing --theme value".to_owned())?;
                opts.theme_override = Some(match val.as_str() {
                    "dark" => ThemeMode::Dark,
                    "light" => ThemeMode::Light,
                    other => return Err(format!("unsupported theme: {other}")),
                });
            }
            "--locale" => {
                let val = iter
                    .next()
                    .and_then(|v| v.into_string().ok())
                    .ok_or_else(|| "missing --locale value".to_owned())?;
                opts.locale_override = Some(val);
            }
            "--open-menu" => {
                opts.open_menu = true;
            }
            "-e" | "--command" => {
                let mut cmd = Vec::new();
                for rest in iter.by_ref() {
                    let s = rest
                        .into_string()
                        .map_err(|_| "invalid UTF-8 argument after -e/--command".to_owned())?;
                    cmd.push(s);
                }
                if cmd.is_empty() {
                    return Err(format!("missing command after {flag}"));
                }
                opts.command = Some(cmd);
                break;
            }
            other => {
                return Err(format!(
                    "Unknown argument {other}. Usage: astra-terminal [--working-directory PATH] [-e CMD...]"
                ));
            }
        }
    }
    Ok(opts)
}

fn main() -> ExitCode {
    let opts = match parse_cli(std::env::args_os().skip(1)) {
        Ok(opts) => opts,
        Err(err) => {
            eprintln!("{err}");
            return ExitCode::FAILURE;
        }
    };
    let mut appearance = Appearance::current();
    if let Some(mode) = opts.theme_override {
        appearance.mode = mode;
    }
    let labels = match opts.locale_override.as_deref() {
        Some(loc) => Labels::for_locale(loc),
        None => Labels::new(),
    };

    if let Some(path) = opts.snapshot {
        let (sender, _receiver) = channel::channel();
        let mut app = Terminal::new(sender, opts.directory, appearance, labels);
        app.sample_lines = vec![
            "astra@astraos:~$ uname -sr".to_owned(),
            "Linux 6.18.2-arch1-1".to_owned(),
            "astra@astraos:~$ ls ~/Документи".to_owned(),
            "README.md   Нотатки.txt   Проєкт/".to_owned(),
            "astra@astraos:~$ _".to_owned(),
        ];
        if opts.open_menu {
            app.open_menu_at(Rect(WIDTH - 92, 8, 36, 36));
            app.menu.set_anim_preview(1.0, 0.0);
        }
        let surface = match render_offscreen(WIDTH, HEIGHT, 1, |canvas| app.draw(canvas)) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("astra-terminal snapshot failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(err) = surface.save_png(&path) {
            eprintln!("astra-terminal: failed writing {}: {err}", path.display());
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    let (sender, receiver) = channel::channel();
    let mut app = Terminal::new(sender, opts.directory, appearance, labels);
    app.new_tab_with_command(opts.command.as_deref());
    let title = app.labels.title.clone();
    match astra_ui::run(
        WindowOptions {
            title: &title,
            app_id: "org.astraos.Terminal",
            size: (WIDTH, HEIGHT),
            minimum: (420, 260),
            fullscreen: false,
        },
        app,
        receiver,
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("astra-terminal: {error}");
            ExitCode::FAILURE
        }
    }
}

struct Labels {
    title: String,
    menu: String,
    new_tab: String,
    close: String,
    copy: String,
    paste: String,
    error: String,
}

impl Labels {
    fn new() -> Self {
        Self::from_messages(&Messages::from_environment())
    }

    fn for_locale(locale: &str) -> Self {
        Self::from_messages(&Messages::new(locale))
    }

    fn from_messages(messages: &Messages) -> Self {
        Self {
            title: messages.get("terminal-title"),
            menu: messages.get("terminal-menu"),
            new_tab: messages.get("new-tab"),
            close: messages.get("close-tab"),
            copy: messages.get("copy"),
            paste: messages.get("paste"),
            error: messages.get("launch-error"),
        }
    }
}

#[derive(Default, Clone)]
struct LayoutHits {
    new_btn: Option<Rect>,
    menu_btn: Rect,
    close_btn: Rect,
    minimize_btn: Option<Rect>,
    maximize_btn: Option<Rect>,
    tab_rects: Vec<Rect>,
    close_rects: Vec<Option<Rect>>,
    menu_rows: Vec<Rect>,
}

struct RenderCell {
    x: i32,
    y: i32,
    wide: i32,
    c: char,
    fg: Color,
    bg: Color,
    underline: bool,
    beam_cursor: bool,
    underline_cursor: bool,
    zerowidth: Option<Vec<char>>,
}

struct Terminal {
    tabs: Vec<Session>,
    active: usize,
    next_id: u64,
    sender: Sender<(u64, PtyEvent)>,
    directory: Option<PathBuf>,
    size: (i32, i32),
    last_grid: Size,
    appearance: Appearance,
    theme: Theme,
    labels: Labels,
    error: Option<String>,
    pointer: Option<(i32, i32)>,
    last_header_hover: Option<(u8, usize)>,
    scroll_accum: f64,
    pressed: bool,
    selecting: bool,
    focused: bool,
    tab_lens_x: SpringValue,
    tab_lens_ready: bool,
    menu: MenuState,
    hits: RefCell<LayoutHits>,
    render_cells: RefCell<Vec<RenderCell>>,
    sample_lines: Vec<String>,
}

impl Terminal {
    fn new(
        sender: Sender<(u64, PtyEvent)>,
        directory: Option<PathBuf>,
        appearance: Appearance,
        labels: Labels,
    ) -> Self {
        let initial_grid = Size {
            cols: ((WIDTH - 2 * GRID_X) / CELL_WIDTH).max(2) as usize,
            rows: ((HEIGHT - GRID_Y - 10) / CELL_HEIGHT).max(1) as usize,
        };
        Self {
            tabs: Vec::new(),
            active: 0,
            next_id: 0,
            sender,
            directory,
            size: (WIDTH, HEIGHT),
            last_grid: initial_grid,
            theme: Theme::for_mode(appearance.mode),
            appearance,
            labels,
            error: None,
            pointer: None,
            last_header_hover: None,
            scroll_accum: 0.0,
            pressed: false,
            selecting: false,
            focused: true,
            tab_lens_x: SpringValue::snappy(0.0),
            tab_lens_ready: false,
            menu: MenuState::default(),
            hits: RefCell::new(LayoutHits::default()),
            render_cells: RefCell::new(Vec::new()),
            sample_lines: Vec::new(),
        }
    }

    fn set_active_tab(&mut self, idx: usize) {
        self.active = idx;
        if let Some(tr) = self.hits.borrow().tab_rects.get(idx).copied() {
            if !self.tab_lens_ready || self.appearance.reduced_motion {
                self.tab_lens_x.snap(tr.0 as f32);
                self.tab_lens_ready = true;
            } else {
                self.tab_lens_x
                    .set_target(tr.0 as f32, self.appearance.reduced_motion);
            }
        } else {
            self.tab_lens_ready = false;
        }
    }

    fn action_for_state(&self) -> Action {
        if self.menu.is_animating() || self.tab_lens_x.is_active() {
            Action::Animate
        } else {
            Action::Redraw
        }
    }

    fn grid(&self) -> Size {
        Size {
            cols: ((self.size.0 - 2 * GRID_X) / CELL_WIDTH).max(2) as usize,
            rows: ((self.size.1 - GRID_Y - 10) / CELL_HEIGHT).max(1) as usize,
        }
    }

    fn new_tab(&mut self) {
        self.new_tab_with_command(None);
    }

    fn new_tab_with_command(&mut self, command: Option<&[String]>) {
        match Session::open(
            self.next_id,
            self.grid(),
            self.directory.as_deref(),
            command,
            self.sender.clone(),
        ) {
            Ok(session) => {
                self.next_id += 1;
                self.active = self.tabs.len();
                self.tabs.push(session);
                self.error = None;
            }
            Err(error) => self.error = Some(error.to_string()),
        }
    }

    fn close_tab(&mut self, index: usize) -> Action {
        if index < self.tabs.len() {
            self.tabs.remove(index);
            if index < self.active {
                self.active -= 1;
            }
            self.active = self.active.min(self.tabs.len().saturating_sub(1));
        }
        if self.tabs.is_empty() {
            Action::Close
        } else {
            Action::Redraw
        }
    }

    fn copy(&self) -> Action {
        self.tabs
            .get(self.active)
            .and_then(|tab| tab.terminal.lock().selection_to_string())
            .map_or(Action::Ignore, Action::Copy)
    }

    fn has_selection(&self) -> bool {
        self.tabs
            .get(self.active)
            .is_some_and(|tab| tab.terminal.lock().selection_to_string().is_some())
    }

    fn open_menu_at(&mut self, anchor: Rect) {
        let items = vec![
            MenuItem {
                id: ACT_COPY,
                label: self.labels.copy.clone(),
                shortcut: Some("Ctrl+Shift+C".to_owned()),
                icon: None,
                checked: false,
                disabled: !self.has_selection() && self.sample_lines.is_empty(),
                separator_before: false,
            },
            MenuItem {
                id: ACT_PASTE,
                label: self.labels.paste.clone(),
                shortcut: Some("Ctrl+Shift+V".to_owned()),
                icon: None,
                checked: false,
                disabled: false,
                separator_before: false,
            },
            MenuItem {
                id: ACT_NEW_TAB,
                label: self.labels.new_tab.clone(),
                shortcut: Some("Ctrl+Shift+T".to_owned()),
                icon: None,
                checked: false,
                disabled: false,
                separator_before: true,
            },
            MenuItem {
                id: ACT_CLOSE_TAB,
                label: self.labels.close.clone(),
                shortcut: Some("Ctrl+Shift+W".to_owned()),
                icon: None,
                checked: false,
                disabled: false,
                separator_before: false,
            },
        ];
        self.menu.open_at(anchor, items);
    }

    fn execute_menu_id(&mut self, id: u32) -> Action {
        self.menu.close();
        match id {
            ACT_COPY => self.copy(),
            ACT_PASTE => Action::Paste,
            ACT_NEW_TAB => {
                self.new_tab();
                Action::Redraw
            }
            ACT_CLOSE_TAB => self.close_tab(self.active),
            _ => Action::Redraw,
        }
    }

    fn handle_key(&mut self, event: KeyEvent, mods: Modifiers) -> Action {
        let key = event.keysym;
        if (key == Keysym::F10 && mods.shift) || key == Keysym::Menu {
            if self.menu.is_visible() {
                self.menu.close();
                return Action::Redraw;
            }
            let anchor = self.hits.borrow().menu_btn;
            self.open_menu_at(if anchor.2 > 0 {
                anchor
            } else {
                Rect(self.size.0 - 92, 8, 36, 36)
            });
            return Action::Redraw;
        }
        if self.menu.is_visible() {
            return match key {
                Keysym::Escape => {
                    self.menu.close();
                    Action::Redraw
                }
                Keysym::Up | Keysym::ISO_Left_Tab => {
                    self.menu.move_up();
                    Action::Redraw
                }
                Keysym::Down | Keysym::Tab => {
                    if mods.shift && key == Keysym::Tab {
                        self.menu.move_up();
                    } else {
                        self.menu.move_down();
                    }
                    Action::Redraw
                }
                Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                    if let Some(item) = self.menu.selected_item() {
                        let id = item.id;
                        self.execute_menu_id(id)
                    } else {
                        self.menu.close();
                        Action::Redraw
                    }
                }
                _ => Action::Ignore,
            };
        }

        if mods.ctrl && mods.shift {
            match key {
                Keysym::T | Keysym::t => {
                    self.new_tab();
                    return Action::Redraw;
                }
                Keysym::W | Keysym::w => return self.close_tab(self.active),
                Keysym::C | Keysym::c => return self.copy(),
                Keysym::V | Keysym::v => return Action::Paste,
                _ => (),
            }
        }
        if mods.ctrl && !self.tabs.is_empty() {
            match key {
                Keysym::Page_Up => {
                    let next = (self.active + self.tabs.len() - 1) % self.tabs.len();
                    self.set_active_tab(next);
                    return self.action_for_state();
                }
                Keysym::Page_Down => {
                    let next = (self.active + 1) % self.tabs.len();
                    self.set_active_tab(next);
                    return self.action_for_state();
                }
                _ => (),
            }
        }
        if let Some(tab) = self.tabs.get(self.active) {
            let mut terminal = tab.terminal.lock();
            if mods.shift && matches!(key, Keysym::Page_Up | Keysym::Page_Down) {
                terminal.scroll_display(if key == Keysym::Page_Up {
                    Scroll::PageUp
                } else {
                    Scroll::PageDown
                });
                return Action::Redraw;
            }
            let application_cursor = terminal.mode().contains(TermMode::APP_CURSOR);
            if let Some(bytes) = keyboard_bytes(event, mods, application_cursor) {
                terminal.scroll_display(Scroll::Bottom);
                drop(terminal);
                tab.input(bytes);
            }
        }
        Action::Ignore
    }

    fn point(&self, x: i32, y: i32, offset: usize) -> Point {
        let grid = self.grid();
        Point::new(
            Line(((y - GRID_Y) / CELL_HEIGHT).clamp(0, grid.rows as i32 - 1) - offset as i32),
            Column(((x - GRID_X) / CELL_WIDTH).clamp(0, grid.cols as i32 - 1) as usize),
        )
    }

    fn header_hover_target(hits: &LayoutHits, x: i32, y: i32) -> Option<(u8, usize)> {
        if y >= HEADER {
            return None;
        }
        if hits.close_btn.contains(x, y) {
            return Some((1, 0));
        }
        if hits.minimize_btn.is_some_and(|r| r.contains(x, y)) {
            return Some((2, 0));
        }
        if hits.maximize_btn.is_some_and(|r| r.contains(x, y)) {
            return Some((3, 0));
        }
        if hits.menu_btn.contains(x, y) {
            return Some((4, 0));
        }
        if hits.new_btn.is_some_and(|r| r.contains(x, y)) {
            return Some((5, 0));
        }
        if let Some(idx) = hits
            .close_rects
            .iter()
            .position(|cr| cr.is_some_and(|r| r.contains(x, y)))
        {
            return Some((6, idx));
        }
        if let Some(idx) = hits.tab_rects.iter().position(|r| r.contains(x, y)) {
            return Some((7, idx));
        }
        None
    }

    fn handle_pointer(&mut self, pointer: Pointer, x: i32, y: i32) -> Action {
        self.pointer = (!matches!(pointer, Pointer::Leave)).then_some((x, y));
        if matches!(pointer, Pointer::Move) {
            if self.menu.is_visible() {
                self.menu.pointer = Some((x, y));
                let hit = self
                    .hits
                    .borrow()
                    .menu_rows
                    .iter()
                    .position(|r| r.contains(x, y));
                let prev = self.menu.highlighted;
                self.menu.set_highlighted(hit, true);
                return if prev != self.menu.highlighted {
                    Action::Redraw
                } else {
                    Action::Ignore
                };
            }
            if self.selecting
                && let Some(tab) = self.tabs.get(self.active)
            {
                let mut terminal = tab.terminal.lock();
                let point = self.point(x, y, terminal.renderable_content().display_offset);
                if let Some(selection) = &mut terminal.selection {
                    selection.update(point, Side::Right);
                }
                return Action::Redraw;
            }
            let hover = {
                let hits = self.hits.borrow();
                Self::header_hover_target(&hits, x, y)
            };
            if hover != self.last_header_hover {
                self.last_header_hover = hover;
                return Action::Redraw;
            }
            return Action::Ignore;
        }
        if matches!(pointer, Pointer::Leave) {
            let mut changed = self.last_header_hover.take().is_some();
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
        if let Pointer::Scroll(amount) = pointer {
            if let Some(tab) = self.tabs.get(self.active) {
                self.scroll_accum += -amount / 7.0;
                let lines = self.scroll_accum.trunc() as i32;
                if lines != 0 {
                    self.scroll_accum -= lines as f64;
                    tab.terminal.lock().scroll_display(Scroll::Delta(lines));
                    return Action::Redraw;
                }
            }
            return Action::Ignore;
        }
        let hits = self.hits.borrow().clone();
        match pointer {
            Pointer::SecondaryPress => {
                self.open_menu_at(Rect(x, y, 1, 1));
                return Action::Redraw;
            }
            Pointer::SecondaryRelease => return Action::Ignore,
            Pointer::Press => {
                self.pressed = true;
                self.selecting = false;
                if self.menu.open {
                    if let Some(idx) = hits.menu_rows.iter().position(|r| r.contains(x, y))
                        && let Some(item) = self.menu.items.get(idx)
                        && !item.disabled
                    {
                        let id = item.id;
                        self.pressed = false;
                        return self.execute_menu_id(id);
                    }
                    self.menu.close();
                    self.pressed = false;
                    return Action::Redraw;
                }
                if y < HEADER {
                    let over_interactive = hits.close_btn.contains(x, y)
                        || hits.minimize_btn.is_some_and(|r| r.contains(x, y))
                        || hits.maximize_btn.is_some_and(|r| r.contains(x, y))
                        || hits.menu_btn.contains(x, y)
                        || hits.new_btn.is_some_and(|r| r.contains(x, y))
                        || hits.tab_rects.iter().any(|r| r.contains(x, y))
                        || hits
                            .close_rects
                            .iter()
                            .any(|cr| cr.is_some_and(|r| r.contains(x, y)));
                    if !over_interactive {
                        self.pressed = false;
                        return Action::Move;
                    }
                } else if y >= GRID_Y
                    && let Some(tab) = self.tabs.get(self.active)
                {
                    let mut terminal = tab.terminal.lock();
                    let point = self.point(x, y, terminal.renderable_content().display_offset);
                    terminal.selection =
                        Some(Selection::new(SelectionType::Simple, point, Side::Left));
                    self.selecting = true;
                }
            }
            Pointer::Release if std::mem::take(&mut self.pressed) => {
                if std::mem::take(&mut self.selecting) {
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
                if hits.new_btn.is_some_and(|r| r.contains(x, y)) {
                    self.new_tab();
                    self.tab_lens_ready = false;
                    return Action::Redraw;
                }
                if hits.menu_btn.contains(x, y) {
                    self.open_menu_at(hits.menu_btn);
                    return Action::Redraw;
                }
                for (idx, cr) in hits.close_rects.iter().enumerate() {
                    if cr.is_some_and(|r| r.contains(x, y)) {
                        self.tab_lens_ready = false;
                        return self.close_tab(idx);
                    }
                }
                for (idx, tr) in hits.tab_rects.iter().enumerate() {
                    if tr.contains(x, y) {
                        self.set_active_tab(idx);
                        return self.action_for_state();
                    }
                }
            }
            _ => (),
        }
        Action::Redraw
    }

    fn backend_message(&mut self, id: u64, event: PtyEvent) -> Action {
        let Some(index) = self.tabs.iter().position(|tab| tab.id == id) else {
            return Action::Ignore;
        };
        let tab = &mut self.tabs[index];
        match event {
            PtyEvent::ChildExit(_) | PtyEvent::Exit => return self.close_tab(index),
            PtyEvent::Wakeup => {
                // Keep wake_pending armed until `render_terminal()` actually reads the grid,
                // avoiding thousands of redundant wakeups during VSync wait or in inactive tabs.
            }
            PtyEvent::Title(title) => {
                tab.title = Some(title.chars().filter(|c| !c.is_control()).take(80).collect())
            }
            PtyEvent::ResetTitle => tab.title = None,
            PtyEvent::PtyWrite(text) => {
                tab.input(text.into_bytes());
                return Action::Ignore;
            }
            PtyEvent::ColorRequest(index, encode) => {
                let color = if index == NamedColor::Background as usize {
                    self.theme.background
                } else {
                    self.theme.text
                };
                tab.input(
                    encode(Rgb {
                        r: color.0,
                        g: color.1,
                        b: color.2,
                    })
                    .into_bytes(),
                );
                return Action::Ignore;
            }
            _ => return Action::Ignore,
        }
        if index == self.active {
            Action::Redraw
        } else {
            Action::Ignore
        }
    }

    fn render_terminal(&self, canvas: &mut Canvas<'_>, tab: &Session) -> (i32, i32, i32) {
        let mut cells = self.render_cells.borrow_mut();
        cells.clear();
        let (history, screen, display_offset) = {
            tab.acknowledge_wake();
            let terminal = tab.terminal.lock();
            let history = terminal.grid().history_size() as i32;
            let screen = terminal.grid().screen_lines() as i32;
            let content = terminal.renderable_content();
            let display_offset = content.display_offset as i32;
            for cell in content.display_iter {
                if cell
                    .flags
                    .intersects(Flags::WIDE_CHAR_SPACER | Flags::LEADING_WIDE_CHAR_SPACER)
                {
                    continue;
                }
                let is_cursor = self.focused
                    && cell.point == content.cursor.point
                    && content.cursor.shape != CursorShape::Hidden;
                let selected = content
                    .selection
                    .is_some_and(|selection| selection.contains(cell.point));
                let hidden = cell.flags.contains(Flags::HIDDEN);
                let underline = cell.flags.contains(Flags::UNDERLINE);
                let inverse = cell.flags.contains(Flags::INVERSE);
                let has_glyph = cell.c != ' ' && !hidden;

                let mut fg = ansi(cell.fg, self.theme, content.colors);
                let mut bg = ansi(cell.bg, self.theme, content.colors);
                if inverse {
                    std::mem::swap(&mut fg, &mut bg);
                }
                if selected {
                    fg = self.theme.on_accent;
                    bg = self.theme.accent_fill;
                }
                let mut beam_cursor = false;
                let mut underline_cursor = false;
                if is_cursor {
                    match content.cursor.shape {
                        CursorShape::Block => {
                            fg = self.theme.on_accent;
                            bg = self.theme.accent_fill;
                        }
                        CursorShape::Beam => beam_cursor = true,
                        CursorShape::Underline => underline_cursor = true,
                        _ => (),
                    }
                }
                if !has_glyph
                    && bg == self.theme.background
                    && !underline
                    && !beam_cursor
                    && !underline_cursor
                {
                    continue;
                }
                let x = GRID_X + cell.point.column.0 as i32 * CELL_WIDTH;
                let y = GRID_Y + (cell.point.line.0 + display_offset) * CELL_HEIGHT;
                let wide = if cell.flags.contains(Flags::WIDE_CHAR) {
                    2
                } else {
                    1
                };
                let zerowidth = has_glyph
                    .then(|| cell.zerowidth())
                    .flatten()
                    .filter(|zw| !zw.is_empty())
                    .map(|zw| zw.to_vec());
                cells.push(RenderCell {
                    x,
                    y,
                    wide,
                    c: if has_glyph { cell.c } else { ' ' },
                    fg,
                    bg,
                    underline,
                    beam_cursor,
                    underline_cursor,
                    zerowidth,
                });
            }
            (history, screen, display_offset)
        };

        // Render from snapshot after releasing `FairMutex` so PTY reader is never blocked.
        for cell in cells.iter() {
            let rect = Rect(cell.x, cell.y, CELL_WIDTH * cell.wide, CELL_HEIGHT);
            if cell.bg != self.theme.background {
                canvas.fill(rect, cell.bg);
            }
            if cell.c != ' ' {
                let mut glyph = [0; 4];
                canvas.text(
                    rect,
                    cell.c.encode_utf8(&mut glyph),
                    Face::Mono,
                    15,
                    cell.fg,
                );
                if let Some(zw) = &cell.zerowidth {
                    for character in zw {
                        canvas.text(
                            rect,
                            character.encode_utf8(&mut glyph),
                            Face::Mono,
                            15,
                            cell.fg,
                        );
                    }
                }
            }
            if cell.underline {
                canvas.fill(
                    Rect(cell.x, cell.y + 16, CELL_WIDTH * cell.wide, 1),
                    cell.fg,
                );
            }
            if cell.beam_cursor {
                canvas.fill(Rect(cell.x, cell.y, 2, CELL_HEIGHT), self.theme.accent);
            } else if cell.underline_cursor {
                canvas.fill(
                    Rect(cell.x, cell.y + CELL_HEIGHT - 2, CELL_WIDTH * cell.wide, 2),
                    self.theme.accent,
                );
            }
        }
        (history, screen, display_offset)
    }
}

impl App for Terminal {
    type Message = (u64, PtyEvent);

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(width, height) => {
                self.size = (width, height);
                let new_grid = self.grid();
                if new_grid != self.last_grid {
                    self.last_grid = new_grid;
                    for tab in &self.tabs {
                        tab.resize(new_grid);
                    }
                }
                Action::Redraw
            }
            Event::Focus(focused) => {
                self.focused = focused;
                Action::Redraw
            }
            Event::Pointer(pointer, x, y) => self.handle_pointer(pointer, x, y),
            Event::Key(key, mods) => self.handle_key(key, mods),
            Event::Paste(text) => {
                if let Some(tab) = self.tabs.get(self.active) {
                    tab.paste(text);
                }
                Action::Redraw
            }
            Event::AppearanceChanged(appearance) => {
                self.appearance = appearance;
                self.theme = Theme::for_mode(appearance.mode);
                Action::Redraw
            }
            Event::Message((id, event)) => self.backend_message(id, event),
            Event::Tick(dt) => {
                let menu_anim = self.menu.tick(dt, self.appearance.reduced_motion);
                let lens_anim = if self.appearance.reduced_motion {
                    false
                } else {
                    self.tab_lens_x.advance(dt)
                };
                if menu_anim || lens_anim {
                    Action::Animate
                } else {
                    Action::Redraw
                }
            }
        }
    }

    fn cursor(&self) -> PointerCursor {
        if !self.menu.open && self.pointer.is_some_and(|(_, y)| y >= HEADER) {
            PointerCursor::Text
        } else {
            PointerCursor::Default
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let (width, height) = self.size;
        let theme = self.theme;
        let appearance = self.appearance;
        canvas.window_chrome(width, height, HEADER, None, theme, appearance);

        let mut a11y = A11yTree::default();
        let prev_hits = self.hits.borrow().clone();
        let hovered = |rect: Rect| self.pointer.is_some_and(|(x, y)| rect.contains(x, y));

        let wc = draw_window_controls(
            canvas,
            &mut a11y,
            (14, 19),
            &WindowControlsSpec {
                close_id: ID_CLOSE_BTN,
                close_label: &self.labels.close,
                minimize_id: Some(ID_MINIMIZE_BTN),
                minimize_label: "Minimize",
                maximize_id: Some(ID_MAXIMIZE_BTN),
                maximize_label: "Zoom",
                window_focused: self.focused,
                pointer: self.pointer,
                pressed: self.pressed,
            },
            theme,
            appearance,
        );

        let right_origin_x = (width - 48).max(200);
        let (_right_group, right_items) = draw_toolbar_group(
            canvas,
            &mut a11y,
            (right_origin_x, 8),
            &[ToolbarItemSpec {
                id: ID_MENU_BTN,
                label: &self.labels.menu,
                show_label: false,
                icon: Some(UiIcon::More),
                active: self.menu.is_visible(),
                state: ControlState {
                    hovered: hovered(prev_hits.menu_btn),
                    ..Default::default()
                },
            }],
            theme,
            appearance,
            self.pointer,
        );

        let tab_labels: Vec<String> = if self.tabs.is_empty() && !self.sample_lines.is_empty() {
            vec![self.labels.title.clone(), "~/Документи".to_owned()]
        } else {
            self.tabs
                .iter()
                .map(|t| t.title.clone().unwrap_or_else(|| self.labels.title.clone()))
                .collect()
        };
        let tab_items: Vec<TabItem<'_>> = tab_labels
            .iter()
            .enumerate()
            .map(|(i, label)| TabItem {
                id: WidgetId(100 + i as u64),
                label: label.as_str(),
                closable: true,
            })
            .collect();

        let hovered_tab = prev_hits.tab_rects.iter().position(|r| hovered(*r));
        let hovered_close = prev_hits
            .close_rects
            .iter()
            .position(|r| r.is_some_and(hovered));
        let add_hovered = prev_hits.new_btn.is_some_and(hovered);

        let tab_bar_x = wc.group_rect.0 + wc.group_rect.2 + 10;
        let tab_bar_w = (right_origin_x - tab_bar_x - 10).max(140);
        let tab_layout = draw_tab_bar(
            canvas,
            &mut a11y,
            Rect(tab_bar_x, 7, tab_bar_w, TAB_BAR_H),
            &TabBarSpec {
                id: ID_TAB_BAR,
                tabs: &tab_items,
                active: self.active.min(tab_items.len().saturating_sub(1)),
                hovered_tab,
                hovered_close,
                focused: false,
                show_add: true,
                add_hovered,
                lens_x: self.tab_lens_ready.then_some(self.tab_lens_x.value()),
            },
            theme,
            appearance,
        );

        if let Some(error) = &self.error {
            canvas.text(
                Rect(GRID_X, GRID_Y, width - 2 * GRID_X, 22),
                &format!("{}: {error}", self.labels.error),
                Face::Interface,
                14,
                theme.danger,
            );
        } else if let Some(tab) = self.tabs.get(self.active) {
            let (history, screen, display_offset) = self.render_terminal(canvas, tab);
            if history > 0 {
                let viewport = Rect(0, HEADER + 4, width - 2, (height - HEADER - 8).max(20));
                let scroll = ScrollState {
                    offset: (history - display_offset).max(0) * CELL_HEIGHT,
                    content_size: (history + screen) * CELL_HEIGHT,
                    viewport_size: screen * CELL_HEIGHT,
                };
                draw_scrollbar(canvas, &mut a11y, ID_SCROLLBAR, viewport, scroll, theme);
            }
        } else if !self.sample_lines.is_empty() {
            for (idx, line) in self.sample_lines.iter().enumerate() {
                canvas.text(
                    Rect(
                        GRID_X,
                        GRID_Y + idx as i32 * CELL_HEIGHT,
                        width - 2 * GRID_X,
                        CELL_HEIGHT,
                    ),
                    line,
                    Face::Mono,
                    15,
                    theme.text,
                );
            }
        }

        let menu_rows = if self.menu.is_visible() {
            draw_menu(canvas, &mut a11y, ID_MENU, &self.menu, theme, appearance)
                .map(|(_, rows)| rows)
                .unwrap_or_default()
        } else {
            if let Some(add_r) = tab_layout.add_rect
                && hovered(add_r)
            {
                draw_tooltip(
                    canvas,
                    &mut a11y,
                    ID_TOOLTIP,
                    add_r,
                    &self.labels.new_tab,
                    Some("Ctrl+Shift+T"),
                    theme,
                    appearance,
                );
            } else if let Some(idx) = hovered_close
                && let Some(cr) = tab_layout.close_rects.get(idx).and_then(|r| *r)
            {
                draw_tooltip(
                    canvas,
                    &mut a11y,
                    ID_TOOLTIP,
                    cr,
                    &self.labels.close,
                    Some("Ctrl+Shift+W"),
                    theme,
                    appearance,
                );
            }
            Vec::new()
        };

        *self.hits.borrow_mut() = LayoutHits {
            new_btn: tab_layout.add_rect,
            menu_btn: right_items[0].1,
            close_btn: wc.close_rect,
            minimize_btn: wc.minimize_rect,
            maximize_btn: wc.maximize_rect,
            tab_rects: tab_layout.tab_rects,
            close_rects: tab_layout.close_rects,
            menu_rows,
        };
    }
}

fn keyboard_bytes(event: KeyEvent, mods: Modifiers, application_cursor: bool) -> Option<Vec<u8>> {
    let key = event.keysym;
    let direction = match key {
        Keysym::Up => Some("A"),
        Keysym::Down => Some("B"),
        Keysym::Right => Some("C"),
        Keysym::Left => Some("D"),
        Keysym::Home => Some("H"),
        Keysym::End => Some("F"),
        _ => None,
    };
    if let Some(direction) = direction {
        let modifier = u8::from(mods.shift) + 2 * u8::from(mods.alt) + 4 * u8::from(mods.ctrl);
        if modifier != 0 {
            return Some(format!("\x1b[1;{}{direction}", modifier + 1).into_bytes());
        }
        return Some(
            format!(
                "\x1b{}{direction}",
                if application_cursor { 'O' } else { '[' }
            )
            .into_bytes(),
        );
    }
    let sequence = match key {
        Keysym::Return | Keysym::KP_Enter => "\r",
        Keysym::BackSpace => "\x7f",
        Keysym::Escape => "\x1b",
        Keysym::Tab if mods.shift => "\x1b[Z",
        Keysym::Tab => "\t",
        Keysym::Delete => "\x1b[3~",
        Keysym::Insert => "\x1b[2~",
        Keysym::Page_Up => "\x1b[5~",
        Keysym::Page_Down => "\x1b[6~",
        Keysym::F1 => "\x1bOP",
        Keysym::F2 => "\x1bOQ",
        Keysym::F3 => "\x1bOR",
        Keysym::F4 => "\x1bOS",
        Keysym::F5 => "\x1b[15~",
        Keysym::F6 => "\x1b[17~",
        Keysym::F7 => "\x1b[18~",
        Keysym::F8 => "\x1b[19~",
        Keysym::F9 => "\x1b[20~",
        Keysym::F10 => "\x1b[21~",
        Keysym::F11 => "\x1b[23~",
        Keysym::F12 => "\x1b[24~",
        _ => "",
    };
    let mut bytes = if !sequence.is_empty() {
        sequence.as_bytes().to_vec()
    } else if mods.ctrl
        && let Some(character) = key.key_char().filter(char::is_ascii)
    {
        let code = character.to_ascii_uppercase() as u8;
        if (b'@'..=b'_').contains(&code) {
            vec![code & 31]
        } else {
            return None;
        }
    } else {
        event.utf8?.into_bytes()
    };
    if mods.alt {
        bytes.insert(0, 0x1b);
    }
    (!bytes.is_empty()).then_some(bytes)
}

fn ansi(color: Ansi, theme: Theme, palette: &alacritty_terminal::term::color::Colors) -> Color {
    const ANSI_LIGHT: [Color; 16] = [
        Color(26, 26, 26),    // black
        Color(194, 42, 46),   // red
        Color(24, 130, 56),   // green
        Color(148, 102, 0),   // yellow
        Color(0, 100, 212),   // blue
        Color(156, 46, 168),  // magenta
        Color(14, 122, 138),  // cyan
        Color(110, 110, 110), // white (readable on light bg)
        Color(102, 102, 102), // bright black
        Color(220, 50, 54),   // bright red
        Color(32, 148, 68),   // bright green
        Color(166, 114, 0),   // bright yellow
        Color(0, 114, 232),   // bright blue
        Color(178, 56, 192),  // bright magenta
        Color(18, 138, 156),  // bright cyan
        Color(72, 72, 72),    // bright white
    ];
    const ANSI_DARK: [Color; 16] = [
        Color(48, 48, 48),    // black
        Color(255, 82, 84),   // red
        Color(56, 209, 98),   // green
        Color(242, 194, 52),  // yellow
        Color(74, 164, 255),  // blue
        Color(214, 122, 238), // magenta
        Color(78, 206, 224),  // cyan
        Color(212, 212, 212), // white
        Color(132, 132, 132), // bright black
        Color(255, 118, 120), // bright red
        Color(102, 228, 134), // bright green
        Color(255, 218, 96),  // bright yellow
        Color(124, 190, 255), // bright blue
        Color(232, 158, 248), // bright magenta
        Color(122, 226, 240), // bright cyan
        Color(245, 245, 245), // bright white
    ];
    let base = if theme.is_dark() {
        &ANSI_DARK
    } else {
        &ANSI_LIGHT
    };
    let rgb = |Rgb { r, g, b }| Color(r, g, b);
    let index = match color {
        Ansi::Spec(value) => return rgb(value),
        Ansi::Named(name) => name as usize,
        Ansi::Indexed(index) => usize::from(index),
    };
    if let Some(color) = palette[index] {
        return rgb(color);
    }
    match index {
        0..=15 => base[index],
        16..=231 => {
            let i = index - 16;
            let channel = |step| if step == 0 { 0 } else { 55 + 40 * step as u8 };
            Color(channel(i / 36), channel(i / 6 % 6), channel(i % 6))
        }
        232..=255 => {
            let gray = 8 + (index - 232) as u8 * 10;
            Color(gray, gray, gray)
        }
        _ if index == NamedColor::Background as usize => theme.background,
        _ => theme.text,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::OsString;

    #[test]
    fn parses_working_directory_with_spaces_and_cyrillic() {
        let opts = parse_cli([
            OsString::from("--working-directory"),
            OsString::from("/tmp/Моя папка Київ"),
        ])
        .unwrap();
        assert_eq!(opts.directory, Some(PathBuf::from("/tmp/Моя папка Київ")));
    }

    #[test]
    fn parses_execute_command_flags_and_consumes_remaining_args() {
        let opts = parse_cli([
            OsString::from("--working-directory"),
            OsString::from("/tmp"),
            OsString::from("-e"),
            OsString::from("/bin/sh"),
            OsString::from("-c"),
            OsString::from("echo hi"),
        ])
        .unwrap();
        assert_eq!(opts.directory, Some(PathBuf::from("/tmp")));
        assert_eq!(
            opts.command,
            Some(vec![
                "/bin/sh".to_owned(),
                "-c".to_owned(),
                "echo hi".to_owned()
            ])
        );

        let opts2 = parse_cli([
            OsString::from("--command"),
            OsString::from("sudo"),
            OsString::from("pacman"),
            OsString::from("-Syu"),
        ])
        .unwrap();
        assert_eq!(
            opts2.command,
            Some(vec!["sudo".into(), "pacman".into(), "-Syu".into()])
        );

        assert!(parse_cli([OsString::from("-e")]).is_err());
    }

    #[test]
    fn renders_terminal_offscreen_in_three_locales_and_both_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for locale in ["en", "uk", "ru"] {
                let (sender, _rx) = channel::channel();
                let mut app = Terminal::new(
                    sender,
                    Some(PathBuf::from("/home/user/Документи")),
                    Appearance {
                        mode,
                        ..Appearance::default()
                    },
                    Labels::for_locale(locale),
                );
                app.sample_lines = vec!["astra@astraos:~$ echo Київ".to_owned()];
                app.open_menu_at(Rect(WIDTH - 92, 8, 36, 36));
                app.menu.set_anim_preview(1.0, 0.0);
                let surface = render_offscreen(WIDTH, HEIGHT, 1, |c| app.draw(c)).unwrap();
                assert_eq!(surface.width, WIDTH);
                // Terminal chrome (header and body) must remain completely opaque.
                let header_px = (26 * WIDTH + 200) as usize * 4;
                let body_px = (240 * WIDTH + 420) as usize * 4;
                assert_eq!(surface.pixels[header_px + 3], 255);
                assert_eq!(surface.pixels[body_px + 3], 255);
            }
        }
    }

    #[test]
    fn ansi_palettes_adapt_and_stay_legible_in_both_themes() {
        let palette = alacritty_terminal::term::color::Colors::default();
        let light = Theme::light();
        let dark = Theme::dark();
        for idx in 0u8..16 {
            let lcol = ansi(Ansi::Indexed(idx), light, &palette);
            let dcol = ansi(Ansi::Indexed(idx), dark, &palette);
            assert_ne!(lcol, dcol, "ANSI index {idx} should adapt between themes");
            assert!(
                lcol.contrast_ratio(light.background) >= 3.8,
                "light ANSI index {idx} ({lcol:?}) lacks contrast"
            );
            if idx >= 1 {
                assert!(
                    dcol.contrast_ratio(dark.background) >= 4.4,
                    "dark ANSI index {idx} ({dcol:?}) lacks contrast"
                );
            }
        }
    }
}
