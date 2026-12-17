mod battery;
mod centers;
mod control_center;
mod dock;
mod launcher;
mod notification_center;
mod notifications;
mod panel;
mod polkit;
mod portal;
mod screenshot;
mod status_popup;
mod sys;
mod system_menu;
mod tray;

use std::{cell::RefCell, path::PathBuf, process::ExitCode};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, App, Appearance, Canvas, ControlState, Event, FocusManager, Keysym, MenuItem,
    MenuState, Pointer, Rect, SessionAccount, SessionClock, SessionScreenHits, SessionScreenSpec,
    TextInputState, TextKeyResult, Theme, ThemeMode, WidgetId, channel, draw_menu,
    draw_session_screen, render_offscreen, run_lock, session_ids as ids,
};
use sys::{current_username, is_live_session, power_action, send_ctl, verify_user_password};

use launcher::run_launcher;
use panel::run_panel;

const LANGUAGES: [(&str, &str); 3] = [("en", "English"), ("uk", "Українська"), ("ru", "Русский")];
const LAYOUTS: [(&str, &str); 3] = [
    ("us", "English (US)"),
    ("us,ua", "Українська (UA + US)"),
    ("us,ru", "Русский (RU + US)"),
];

enum Mode {
    Panel,
    Dock,
    Launcher,
    SystemMenu,
    AppMenu(String, i32),
    TrayMenu(String, String, i32),
    DockMenu(system_menu::DockMenu),
    About,
    ControlCenter,
    Notifications { banner: bool, expanded: bool },
    Screenshot(Option<String>),
    ScreenshotPreview(PathBuf),
    StatusPopup(status_popup::StatusKind, i32),
    Lock,
    PolkitPrompt,
    Ctl(String),
    HardwareKey(String),
}

struct Cli {
    mode: Mode,
    theme: Option<ThemeMode>,
    locale: Option<String>,
    live_override: Option<bool>,
    mock_password: Option<String>,
    snapshot: Option<PathBuf>,
}

fn parse_cli() -> Result<Cli, String> {
    let mut cli = Cli {
        mode: Mode::Panel,
        theme: None,
        locale: None,
        live_override: None,
        mock_password: None,
        snapshot: None,
    };
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--panel" => {
                cli.mode = Mode::Panel;
                i += 1;
            }
            "--dock" => {
                cli.mode = Mode::Dock;
                i += 1;
            }
            "--launcher" => {
                cli.mode = Mode::Launcher;
                i += 1;
            }
            "--dock-menu" => {
                let (menu, consumed) = system_menu::DockMenu::parse(&args[i + 1..])?;
                cli.mode = Mode::DockMenu(menu);
                i += 1 + consumed;
            }
            "--system-menu" => {
                cli.mode = Mode::SystemMenu;
                i += 1;
            }
            "--app-menu" => {
                let key = args
                    .get(i + 1)
                    .cloned()
                    .ok_or("missing --app-menu key")?;
                let anchor_x = args
                    .get(i + 2)
                    .and_then(|value| value.parse().ok())
                    .ok_or("missing --app-menu anchor x")?;
                cli.mode = Mode::AppMenu(key, anchor_x);
                i += 3;
            }
            "--tray-menu" => {
                let service = args
                    .get(i + 1)
                    .cloned()
                    .ok_or("missing --tray-menu service")?;
                let menu_path = args
                    .get(i + 2)
                    .cloned()
                    .ok_or("missing --tray-menu path")?;
                let anchor_x = args
                    .get(i + 3)
                    .and_then(|value| value.parse().ok())
                    .ok_or("missing --tray-menu anchor x")?;
                cli.mode = Mode::TrayMenu(service, menu_path, anchor_x);
                i += 4;
            }
            "--about" => {
                cli.mode = Mode::About;
                i += 1;
            }
            "--control-center" | "--quick-settings" => {
                cli.mode = Mode::ControlCenter;
                i += 1;
            }
            "--notification-center"
            | "--notification-banner"
            | "--notification-center-expanded" => {
                cli.mode = Mode::Notifications {
                    banner: args[i] == "--notification-banner",
                    expanded: args[i] == "--notification-center-expanded",
                };
                i += 1;
            }
            "--screenshot" => {
                let next = args
                    .get(i + 1)
                    .filter(|arg| {
                        matches!(
                            arg.as_str(),
                            "full" | "window" | "selection" | "options" | "full-now"
                        )
                    })
                    .cloned();
                i += if next.is_some() { 2 } else { 1 };
                cli.mode = Mode::Screenshot(next);
            }
            "--screenshot-preview" => {
                let path = args.get(i + 1).ok_or("missing --screenshot-preview path")?;
                cli.mode = Mode::ScreenshotPreview(PathBuf::from(path));
                i += 2;
            }
            "--status-popup" => {
                let kind = match args.get(i + 1).map(String::as_str) {
                    Some("wifi") => status_popup::StatusKind::Wifi,
                    Some("bluetooth") => status_popup::StatusKind::Bluetooth,
                    Some("battery") => status_popup::StatusKind::Battery,
                    Some("sound") => status_popup::StatusKind::Sound,
                    Some("input") => status_popup::StatusKind::Input,
                    _ => {
                        return Err(
                            "expected --status-popup wifi|bluetooth|battery|sound|input ANCHOR_X"
                                .into(),
                        );
                    }
                };
                let anchor_x = args
                    .get(i + 2)
                    .and_then(|value| value.parse().ok())
                    .ok_or("missing status popup anchor x")?;
                cli.mode = Mode::StatusPopup(kind, anchor_x);
                i += 3;
            }
            "--lock" => {
                cli.mode = Mode::Lock;
                i += 1;
            }
            "--polkit-prompt" => {
                cli.mode = Mode::PolkitPrompt;
                i += 1;
            }
            "--hardware-key" => {
                let action = args.get(i + 1).ok_or("missing --hardware-key action")?;
                cli.mode = Mode::HardwareKey(action.clone());
                i += 2;
            }
            "--ctl" => {
                let cmd = args.get(i + 1).ok_or("missing --ctl command")?.clone();
                cli.mode = Mode::Ctl(cmd);
                i += 2;
            }
            "--live" => {
                cli.live_override = Some(true);
                i += 1;
            }
            "--theme" => {
                let v = args.get(i + 1).ok_or("missing --theme value")?;
                cli.theme = Some(match v.as_str() {
                    "dark" => ThemeMode::Dark,
                    "light" => ThemeMode::Light,
                    other => return Err(format!("unsupported theme: {other}")),
                });
                i += 2;
            }
            "--locale" => {
                let v = args.get(i + 1).ok_or("missing --locale value")?;
                cli.locale = Some(v.clone());
                i += 2;
            }
            "--mock-password" => {
                let v = args.get(i + 1).ok_or("missing --mock-password value")?;
                cli.mock_password = Some(v.clone());
                i += 2;
            }
            "--snapshot" => {
                let v = args.get(i + 1).ok_or("missing --snapshot path")?;
                cli.snapshot = Some(PathBuf::from(v));
                i += 2;
            }
            other => return Err(format!("unknown flag: {other}")),
        }
    }
    Ok(cli)
}

fn active_locale(override_loc: Option<&str>) -> String {
    override_loc
        .map(str::to_owned)
        .or_else(|| {
            ["LC_ALL", "LC_MESSAGES", "LANG"]
                .iter()
                .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
        })
        .unwrap_or_else(|| "en".to_owned())
}

fn main() -> ExitCode {
    let cli = match parse_cli() {
        Ok(c) => c,
        Err(err) => {
            eprintln!("astra-shell: {err}");
            return ExitCode::FAILURE;
        }
    };
    let mut appearance = Appearance::current();
    if let Some(m) = cli.theme {
        appearance.mode = m;
    }
    let locale = active_locale(cli.locale.as_deref());
    let live = cli.live_override.unwrap_or_else(is_live_session);

    match cli.mode {
        Mode::Panel => run_panel(appearance, &locale, live, cli.snapshot),
        Mode::Dock => dock::run_dock(appearance, &locale, cli.snapshot),
        Mode::Launcher => run_launcher(appearance, &locale, live, cli.snapshot),
        Mode::DockMenu(request) => {
            system_menu::run_dock_menu(request, appearance, &locale, cli.snapshot)
        }
        Mode::SystemMenu => system_menu::run_system_menu(appearance, &locale, cli.snapshot),
        Mode::AppMenu(key, anchor_x) => {
            system_menu::run_app_menu(&key, anchor_x, appearance, &locale, cli.snapshot)
        }
        Mode::TrayMenu(service, menu_path, anchor_x) => {
            system_menu::run_tray_menu(&service, &menu_path, anchor_x, appearance, &locale, cli.snapshot)
        }
        Mode::About => system_menu::run_about(appearance, &locale, cli.snapshot),
        Mode::ControlCenter => {
            control_center::run_control_center(appearance, &locale, cli.snapshot)
        }
        Mode::Notifications { banner, expanded } => notification_center::run_notifications(
            appearance,
            &locale,
            banner,
            expanded,
            cli.snapshot,
        ),
        Mode::Screenshot(mode) => {
            screenshot::run_screenshot(mode.as_deref(), appearance, &locale, cli.snapshot)
        }
        Mode::ScreenshotPreview(path) => {
            screenshot::run_screenshot_preview(path, appearance, &locale, cli.snapshot)
        }
        Mode::StatusPopup(kind, right) => {
            status_popup::run_status_popup(kind, right, appearance, &locale, cli.snapshot)
        }
        Mode::Lock => run_lock_screen(appearance, &locale, cli.mock_password, cli.snapshot),
        Mode::PolkitPrompt => polkit::run_polkit_prompt(appearance, &locale, cli.snapshot),
        Mode::HardwareKey(action) => {
            if sys::apply_hardware_key(&action) {
                ExitCode::SUCCESS
            } else {
                eprintln!("astra-shell: could not apply hardware key '{action}'");
                ExitCode::FAILURE
            }
        }
        Mode::Ctl(cmd) => {
            if send_ctl(&cmd) {
                ExitCode::SUCCESS
            } else {
                eprintln!("astra-shell: failed sending ctl command '{cmd}'");
                ExitCode::FAILURE
            }
        }
    }
}

// ---------------------------------------------------------------------------
// 4. SESSION LOCK SCREEN (ext-session-lock-v1 via astra_ui::run_lock)
// ---------------------------------------------------------------------------

enum LockMsg {
    Clock(SessionClock),
    AuthResult(bool),
    Wallpaper(Option<astra_ui::wallpaper::WallpaperImage>),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LockMenu {
    None,
    Language,
    Layout,
}

#[derive(Default)]
struct LockHits {
    screen: SessionScreenHits,
    menu_rows: Vec<Rect>,
}

struct LockApp {
    appearance: Appearance,
    theme: Theme,
    locale: String,
    layout_idx: usize,
    messages: Messages,
    clock: SessionClock,
    username: String,
    password: TextInputState,
    checking: bool,
    error: Option<String>,
    mock_password: Option<String>,
    wallpaper: Option<astra_ui::wallpaper::WallpaperImage>,
    tx: channel::Sender<LockMsg>,
    open_menu: LockMenu,
    menu: MenuState,
    pointer: Option<(i32, i32)>,
    pressed_widget: Option<WidgetId>,
    window_focused: bool,
    focus: RefCell<FocusManager>,
    hits: RefCell<LockHits>,
    announced: RefCell<bool>,
}

impl LockApp {
    fn new(
        appearance: Appearance,
        locale: &str,
        mock_password: Option<String>,
        tx: channel::Sender<LockMsg>,
    ) -> Self {
        let lang_code = locale
            .split(['_', '-', '.'])
            .next()
            .unwrap_or("en")
            .to_owned();
        let default_layout = match lang_code.as_str() {
            "uk" => 1,
            "ru" => 2,
            _ => 0,
        };
        let layout_idx = sys::query_ctl("get-xkb")
            .or_else(|| std::env::var("XKB_DEFAULT_LAYOUT").ok())
            .and_then(|active| LAYOUTS.iter().position(|(code, _)| *code == active.trim()))
            .unwrap_or(default_layout);
        let mut focus = FocusManager::default();
        focus.focus(ids::PASSWORD);
        Self {
            theme: Theme::for_mode(appearance.mode),
            appearance,
            locale: lang_code.clone(),
            layout_idx,
            messages: Messages::new(&lang_code),
            clock: SessionClock::read(),
            username: current_username(),
            password: TextInputState::new("", true),
            checking: false,
            error: None,
            mock_password,
            wallpaper: None,
            tx,
            open_menu: LockMenu::None,
            menu: MenuState::default(),
            pointer: None,
            pressed_widget: None,
            window_focused: true,
            focus: RefCell::new(focus),
            hits: RefCell::new(LockHits::default()),
            announced: RefCell::new(false),
        }
    }

    fn submit_unlock(&mut self) -> Action {
        if self.checking {
            return Action::Ignore;
        }
        self.password.on_blur();
        let mut pass = self.password.text().to_owned();
        let user = self.username.clone();
        let mock = self.mock_password.clone();
        let tx = self.tx.clone();
        self.checking = true;
        self.error = None;
        std::thread::spawn(move || {
            let ok = verify_user_password(&user, &pass, mock.as_deref());
            // SAFETY: zeroing UTF-8 bytes with 0x00 before immediate clear/drop.
            unsafe {
                for byte in pass.as_bytes_mut() {
                    std::ptr::write_volatile(byte, 0);
                }
            }
            std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
            pass.clear();
            let _ = tx.send(LockMsg::AuthResult(ok));
        });
        Action::Redraw
    }

    fn open_selector(&mut self, which: LockMenu, anchor: Rect) {
        self.open_menu = which;
        let items: Vec<MenuItem> = match which {
            LockMenu::Language => LANGUAGES
                .iter()
                .enumerate()
                .map(|(i, (code, label))| MenuItem {
                    id: i as u32,
                    label: (*label).to_owned(),
                    shortcut: None,
                    icon: None,
                    checked: *code == self.locale,
                    disabled: false,
                    separator_before: false,
                })
                .collect(),
            LockMenu::Layout => LAYOUTS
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
            LockMenu::None => Vec::new(),
        };
        self.menu.open_at(anchor, items);
    }

    fn apply_menu_choice(&mut self, idx: usize) {
        match self.open_menu {
            LockMenu::Language => {
                if let Some((code, _)) = LANGUAGES.get(idx) {
                    self.locale = (*code).to_owned();
                    self.messages = Messages::new(code);
                }
            }
            LockMenu::Layout => {
                if let Some((xkb, _)) = LAYOUTS.get(idx) {
                    self.layout_idx = idx;
                    send_ctl(&format!("set-xkb {xkb}"));
                }
            }
            LockMenu::None => {}
        }
        self.open_menu = LockMenu::None;
        self.menu.close();
    }

    fn activate_widget(&mut self, id: WidgetId) -> Action {
        let screen = self.hits.borrow().screen;
        match id {
            ids::LANGUAGE => {
                self.open_selector(LockMenu::Language, screen.language);
                return Action::Animate;
            }
            ids::LAYOUT => {
                self.open_selector(LockMenu::Layout, screen.layout);
                return Action::Animate;
            }
            ids::PASSWORD | ids::SUBMIT => return self.submit_unlock(),
            ids::REBOOT => power_action("reboot"),
            ids::POWEROFF => power_action("poweroff"),
            _ => return Action::Ignore,
        }
        Action::Redraw
    }

    fn set_focus(&mut self, id: Option<WidgetId>) {
        if let Some(id) = id {
            self.focus.borrow_mut().focus(id);
        }
        if id != Some(ids::PASSWORD) {
            self.password.on_blur();
        }
    }
}

impl App for LockApp {
    type Message = LockMsg;

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(..) => Action::Redraw,
            Event::Focus(focused) => {
                self.window_focused = focused;
                if !focused {
                    self.password.on_blur();
                    self.pressed_widget = None;
                }
                Action::Redraw
            }
            Event::AppearanceChanged(a) => {
                self.appearance = a;
                self.theme = Theme::for_mode(a.mode);
                Action::Redraw
            }
            Event::Message(LockMsg::Clock(clock)) => {
                self.clock = clock;
                Action::Redraw
            }
            Event::Message(LockMsg::Wallpaper(wallpaper)) => {
                self.wallpaper = wallpaper;
                Action::Redraw
            }
            Event::Message(LockMsg::AuthResult(ok)) => {
                self.checking = false;
                if ok {
                    println!("AstraOS Lock unlocked");
                    Action::Close
                } else {
                    self.password.clear_secret();
                    self.password.on_blur();
                    self.error = Some(self.messages.get("shell-lock-invalid"));
                    self.set_focus(Some(ids::PASSWORD));
                    Action::Redraw
                }
            }
            Event::Pointer(Pointer::Move, x, y) => {
                self.pointer = Some((x, y));
                if self.menu.is_visible() {
                    let hit = self
                        .hits
                        .borrow()
                        .menu_rows
                        .iter()
                        .position(|r| r.contains(x, y));
                    self.menu
                        .set_highlighted(hit, self.appearance.reduced_motion);
                    return Action::Animate;
                }
                Action::Redraw
            }
            Event::Pointer(Pointer::Leave, ..) => {
                self.pointer = None;
                self.pressed_widget = None;
                Action::Redraw
            }
            Event::Pointer(Pointer::Press, x, y) if !self.checking => {
                if self.menu.is_visible() {
                    let row = self
                        .hits
                        .borrow()
                        .menu_rows
                        .iter()
                        .position(|r| r.contains(x, y));
                    if let Some(idx) = row {
                        self.apply_menu_choice(idx);
                    } else {
                        self.open_menu = LockMenu::None;
                        self.menu.close();
                    }
                    return Action::Redraw;
                }
                let id = self.hits.borrow().screen.widget_at(x, y);
                self.pressed_widget = id;
                self.set_focus(id);
                Action::Redraw
            }
            Event::Pointer(Pointer::Release, x, y) if !self.checking => {
                let screen = self.hits.borrow().screen;
                let pressed = self.pressed_widget.take();
                if let Some(id) = pressed
                    && screen.widget_at(x, y) == Some(id)
                {
                    if id != ids::PASSWORD {
                        return self.activate_widget(id);
                    }
                    if screen.reveal.is_some_and(|r| r.contains(x, y)) {
                        self.password.toggle_reveal();
                    }
                }
                Action::Redraw
            }
            Event::Key(key, mods) if !self.checking => {
                if self.menu.is_visible() {
                    return match key.keysym {
                        Keysym::Escape => {
                            self.open_menu = LockMenu::None;
                            self.menu.close();
                            Action::Redraw
                        }
                        Keysym::Up | Keysym::ISO_Left_Tab => {
                            self.menu.move_up();
                            Action::Animate
                        }
                        Keysym::Down | Keysym::Tab => {
                            if mods.shift && key.keysym == Keysym::Tab {
                                self.menu.move_up();
                            } else {
                                self.menu.move_down();
                            }
                            Action::Animate
                        }
                        Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                            if let Some(idx) = self.menu.highlighted {
                                self.apply_menu_choice(idx);
                            }
                            Action::Redraw
                        }
                        _ => Action::Ignore,
                    };
                }
                if matches!(key.keysym, Keysym::Tab | Keysym::ISO_Left_Tab) {
                    let next = if mods.shift || key.keysym == Keysym::ISO_Left_Tab {
                        self.focus.borrow_mut().tab_prev()
                    } else {
                        self.focus.borrow_mut().tab_next()
                    };
                    self.set_focus(next);
                    return Action::Redraw;
                }
                let focused = self.focus.borrow().current();
                if let Some(id) = focused
                    && (matches!(key.keysym, Keysym::Return | Keysym::KP_Enter)
                        || (key.keysym == Keysym::space && id != ids::PASSWORD))
                {
                    return self.activate_widget(id);
                }
                if focused != Some(ids::PASSWORD) {
                    return Action::Ignore;
                }
                match self.password.handle_key(&key, mods) {
                    TextKeyResult::Changed => {
                        self.error = None;
                        Action::Redraw
                    }
                    TextKeyResult::CursorMoved => Action::Redraw,
                    TextKeyResult::RequestPaste => Action::Paste,
                    _ => Action::Ignore,
                }
            }
            Event::Paste(text)
                if !self.checking && self.focus.borrow().is_focused(ids::PASSWORD) =>
            {
                self.password.paste(&text);
                self.error = None;
                Action::Redraw
            }
            Event::Tick(dt) => {
                if self.menu.tick(dt, self.appearance.reduced_motion) {
                    Action::Animate
                } else {
                    Action::Redraw
                }
            }
            _ => Action::Ignore,
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        if !self.announced.replace(true) {
            println!("AstraOS Lock ready");
        }
        let theme = self.theme;
        let appearance = self.appearance;
        let mut a11y = A11yTree::default();
        {
            let mut focus = self.focus.borrow_mut();
            focus.begin_frame();
            for id in [
                ids::PASSWORD,
                ids::SUBMIT,
                ids::LANGUAGE,
                ids::LAYOUT,
                ids::REBOOT,
                ids::POWEROFF,
            ] {
                focus.register(id, !self.checking);
            }
        }
        let lang = LANGUAGES
            .iter()
            .find(|(code, _)| *code == self.locale)
            .map_or("English", |(_, label)| *label);
        let screen = draw_session_screen(
            canvas,
            &mut a11y,
            &SessionScreenSpec {
                time: &self.clock.time,
                date: &self.clock.date(&self.locale),
                account: SessionAccount::Locked {
                    username: &self.username,
                    status: &self.messages.get("shell-lock-title"),
                },
                password: &self.password,
                password_placeholder: &self.messages.get("shell-lock-password"),
                action: &self.messages.get("shell-lock-unlock"),
                pending_action: &self.messages.get("shell-lock-checking"),
                error: self.error.as_deref(),
                language: lang,
                layout: LAYOUTS[self.layout_idx].1,
                reboot: &self.messages.get("shell-reboot"),
                poweroff: &self.messages.get("shell-poweroff"),
                busy: self.checking,
                pointer: self.pointer,
                wallpaper: self.wallpaper.as_ref(),
            },
            theme,
            appearance,
            |id, rect| {
                let hovered = self.pointer.is_some_and(|(x, y)| rect.contains(x, y));
                ControlState {
                    hovered,
                    pressed: hovered && self.pressed_widget == Some(id),
                    focused: self.window_focused && self.focus.borrow().is_focused(id),
                    disabled: self.checking,
                    pointer: self.pointer,
                    ..Default::default()
                }
            },
        );
        let menu_rows = if self.menu.is_visible() {
            draw_menu(canvas, &mut a11y, ids::MENU, &self.menu, theme, appearance)
                .map_or_else(Vec::new, |(_, rows)| rows)
        } else {
            Vec::new()
        };
        *self.hits.borrow_mut() = LockHits { screen, menu_rows };
    }
}

fn run_lock_screen(
    appearance: Appearance,
    locale: &str,
    mock_password: Option<String>,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let (tx, rx) = channel::channel();
    let mut app = LockApp::new(appearance, locale, mock_password, tx);
    if let Some(path) = snapshot {
        app.wallpaper = astra_ui::wallpaper::load_for_size(1280, 800).ok().flatten();
        let surface = match render_offscreen(1280, 800, 1, |c| app.draw(c)) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("astra-shell lock snapshot failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        let _ = surface.save_png(&path);
        return ExitCode::SUCCESS;
    }
    let wp_tx = app.tx.clone();
    std::thread::spawn(move || {
        let img = astra_ui::wallpaper::load_for_size(1280, 800).ok().flatten();
        let _ = wp_tx.send(LockMsg::Wallpaper(img));
    });
    SessionClock::watch(app.tx.clone(), LockMsg::Clock);
    match run_lock(app, rx) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("astra-shell lock: {err}");
            ExitCode::FAILURE
        }
    }
}

fn draw_astra_wallpaper(canvas: &mut Canvas<'_>, w: i32, h: i32) {
    canvas.showcase_wallpaper(Rect(0, 0, w, h), 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use astra_ui::{KeyEvent, Modifiers};

    #[test]
    fn lock_keyboard_focus_remasks_password_and_reaches_language_menu() {
        let (tx, _rx) = channel::channel();
        let mut lock = LockApp::new(Appearance::default(), "en", None, tx);
        render_offscreen(640, 480, 1, |canvas| lock.draw(canvas)).unwrap();

        let key = |keysym| {
            Event::Key(
                KeyEvent {
                    raw_code: 0,
                    keysym,
                    utf8: None,
                    time: 0,
                },
                Modifiers::default(),
            )
        };
        assert_eq!(lock.focus.borrow().current(), Some(ids::PASSWORD));
        lock.password.set_text("sample");
        lock.password.toggle_reveal();
        lock.event(key(Keysym::Tab));
        assert_eq!(lock.focus.borrow().current(), Some(ids::SUBMIT));
        assert!(!lock.password.revealed);
        lock.event(Event::Paste("ignored".to_owned()));
        assert_eq!(lock.password.text(), "sample");

        lock.event(key(Keysym::Tab));
        assert_eq!(lock.focus.borrow().current(), Some(ids::LANGUAGE));
        lock.event(key(Keysym::Return));
        assert!(lock.menu.is_visible());
        lock.event(key(Keysym::Down));
        lock.event(key(Keysym::Down));
        lock.event(key(Keysym::Return));
        assert_eq!(lock.locale, "uk");
        assert!(!lock.menu.is_visible());

        lock.event(key(Keysym::ISO_Left_Tab));
        lock.event(key(Keysym::ISO_Left_Tab));
        assert_eq!(lock.focus.borrow().current(), Some(ids::PASSWORD));
        lock.event(Event::Message(LockMsg::AuthResult(false)));
        assert!(lock.error.is_some());
        assert!(lock.password.text().is_empty());
        assert!(matches!(
            lock.event(Event::Message(LockMsg::AuthResult(true))),
            Action::Close
        ));
    }

    #[test]
    fn renders_all_shell_modes_across_locales_and_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let appearance = Appearance {
                mode,
                ..Appearance::default()
            };
            for locale in ["en", "uk", "ru"] {
                let launcher = launcher::LauncherApp::new(appearance, locale, true, true);
                let s2 = render_offscreen(1280, 800, 1, |c| launcher.draw(c)).unwrap();
                assert_eq!(s2.width, 1280);

                let (tx, _rx) = channel::channel();
                let mut lock = LockApp::new(appearance, locale, Some("secret".to_owned()), tx);
                lock.error = Some(lock.messages.get("shell-lock-invalid"));
                let s4 = render_offscreen(1280, 800, 1, |c| lock.draw(c)).unwrap();
                assert_eq!(s4.width, 1280);
            }
        }
    }
}
