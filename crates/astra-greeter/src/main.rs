mod ipc;

use std::{
    cell::{Cell, RefCell},
    fs,
    io::Write,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command, ExitCode},
    thread,
    time::Duration,
};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, AlertKind, App, Appearance, ButtonSpec, ButtonVariant, Canvas, Color,
    ControlSize, ControlState, Event, Face, FocusManager, GlassStyle, Keysym, MenuItem, MenuState,
    Metrics, Pointer, Rect, SelectSpec, ShadowLevel, TextFieldSpec, TextInputState, TextKeyResult,
    Theme, ThemeMode, WidgetId, WindowOptions, channel, draw_alert, draw_button, draw_lock_clock,
    draw_menu, draw_select, draw_text_field, render_offscreen,
};
use ipc::{AuthOutcome, UnixGreetdTransport, authenticate_and_start};

const DEFAULT_SIZE: (i32, i32) = (1280, 800);
const DEFAULT_SESSION_CMD: &str = "/usr/bin/astra-session";

const LANGUAGES: &[(&str, &str)] = &[("en", "English"), ("uk", "Українська"), ("ru", "Русский")];

const KEYMAPS: &[&str] = &["us", "us,ua", "us,ru", "ua", "ru"];

#[derive(Clone, Debug)]
enum GreeterMessage {
    AuthFinished(AuthOutcome),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum OpenMenu {
    None,
    Language,
    Layout,
}

#[derive(Clone, Copy, Debug, Default)]
struct HitRegions {
    language_select: Rect,
    layout_select: Rect,
    username_rect: Rect,
    password_rect: Rect,
    password_reveal: Option<Rect>,
    signin_btn: Rect,
    reboot_btn: Rect,
    poweroff_btn: Rect,
    menu_bounds: Option<Rect>,
    menu_rows: [Option<Rect>; 8],
}

mod ids {
    use astra_ui::WidgetId;

    pub const LANGUAGE: WidgetId = WidgetId(1);
    pub const LAYOUT: WidgetId = WidgetId(2);
    pub const USERNAME: WidgetId = WidgetId(3);
    pub const PASSWORD: WidgetId = WidgetId(4);
    pub const SIGNIN: WidgetId = WidgetId(5);
    pub const REBOOT: WidgetId = WidgetId(6);
    pub const POWEROFF: WidgetId = WidgetId(7);
    pub const ALERT: WidgetId = WidgetId(8);
    pub const MENU: WidgetId = WidgetId(9);
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut locale_override: Option<String> = None;
    let mut theme_override: Option<ThemeMode> = None;
    let mut snapshot: Option<PathBuf> = None;
    let mut show_error = false;
    let mut size = DEFAULT_SIZE;
    let mut session_cmd = DEFAULT_SESSION_CMD.to_owned();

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
            "--snapshot" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing value for --snapshot");
                    return ExitCode::from(1);
                };
                snapshot = Some(PathBuf::from(val));
                i += 2;
            }
            "--error" => {
                show_error = true;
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
            "--session-cmd" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing value for --session-cmd");
                    return ExitCode::from(1);
                };
                session_cmd = val.clone();
                i += 2;
            }
            "-h" | "--help" => {
                println!(
                    "astra-greeter [--locale en|uk|ru] [--theme light|dark] [--snapshot FILE] [--error] [--size WxH] [--session-cmd CMD]"
                );
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown greeter argument: {other}");
                return ExitCode::from(1);
            }
        }
    }

    let (sender, receiver) = channel::channel();
    let mut app = GreeterApp::new(
        locale_override.as_deref(),
        theme_override,
        session_cmd,
        sender,
    );
    app.size = size;
    if show_error {
        app.username.set_text("danylo");
        app.error_message = Some(app.messages.get("greeter-err-auth-failed"));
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
                eprintln!("astra-greeter snapshot failed: {err}");
                return ExitCode::from(1);
            }
        };
        if let Err(err) = surface.save_png(&path) {
            eprintln!("astra-greeter failed saving PNG {}: {err}", path.display());
            return ExitCode::from(1);
        }
        return ExitCode::SUCCESS;
    }

    let title = app.messages.get("greeter-title");
    match astra_ui::run(
        WindowOptions {
            title: &title,
            app_id: "org.astraos.Greeter",
            size,
            minimum: (640, 480),
            fullscreen: true,
        },
        app,
        receiver,
    ) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("astra-greeter: {err}");
            ExitCode::from(1)
        }
    }
}

struct SystemDefaults {
    language: String,
    keymap: String,
}

impl SystemDefaults {
    fn load() -> Self {
        let mut language = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|k| std::env::var(k).ok())
            .map(|val| normalize_language(&val).to_owned());
        let mut keymap = std::env::var("XKB_DEFAULT_LAYOUT")
            .ok()
            .filter(|s| !s.trim().is_empty());

        if let Ok(text) = fs::read_to_string("/etc/astraos/system.toml") {
            if language.is_none()
                && let Some(lang) = parse_toml_string(&text, "language")
            {
                language = Some(normalize_language(&lang).to_owned());
            }
            if keymap.is_none()
                && let Some(km) = parse_toml_string(&text, "xkb_layout")
            {
                keymap = Some(km);
            }
        }
        if language.is_none()
            && let Ok(text) = fs::read_to_string("/etc/locale.conf")
            && let Some(lang) = text.lines().find_map(|l| l.trim().strip_prefix("LANG="))
        {
            language = Some(normalize_language(lang).to_owned());
        }

        let language = language.unwrap_or_else(|| "en".to_owned());
        let keymap = keymap.unwrap_or_else(|| match language.as_str() {
            "uk" => "us,ua".to_owned(),
            "ru" => "us,ru".to_owned(),
            _ => "us".to_owned(),
        });
        Self { language, keymap }
    }
}

struct GreeterApp {
    size: (i32, i32),
    appearance: Appearance,
    theme: Theme,
    language: String,
    language_changed: bool,
    keymap: String,
    keymap_changed: bool,
    messages: Messages,
    clock: String,
    date: String,
    session_cmd: String,

    username: TextInputState,
    password: TextInputState,
    error_message: Option<String>,
    signing_in: bool,
    close_on_next_redraw: bool,

    menu: MenuState,
    open_menu: OpenMenu,
    focus: RefCell<FocusManager>,
    a11y: RefCell<A11yTree>,
    hits: RefCell<HitRegions>,
    pointer: Option<(i32, i32)>,
    pressed_widget: Option<WidgetId>,
    window_focused: bool,
    ready_announced: Cell<bool>,
    sender: channel::Sender<GreeterMessage>,
}

impl GreeterApp {
    fn new(
        locale_override: Option<&str>,
        theme_override: Option<ThemeMode>,
        session_cmd: String,
        sender: channel::Sender<GreeterMessage>,
    ) -> Self {
        let mut appearance = Appearance::current();
        if let Some(mode) = theme_override {
            appearance.mode = mode;
        }
        let theme = Theme::for_mode(appearance.mode);
        let defaults = SystemDefaults::load();
        let initial_lang = locale_override
            .map(|l| normalize_language(l).to_owned())
            .unwrap_or(defaults.language);
        let messages = Messages::new(&initial_lang);

        let users = discover_regular_users(Path::new("/etc/passwd"));
        let prefill = users.first().cloned().unwrap_or_default();
        let has_prefill = !prefill.is_empty();

        notify_compositor_xkb(&defaults.keymap);

        let date = probe_localized_date(&initial_lang);
        let focus = FocusManager::default();
        let app = Self {
            size: DEFAULT_SIZE,
            appearance,
            theme,
            language: initial_lang,
            language_changed: false,
            keymap: defaults.keymap,
            keymap_changed: false,
            messages,
            clock: probe_clock_str("+%H:%M", "12:00"),
            date,
            session_cmd,
            username: TextInputState::new(&prefill, false),
            password: TextInputState::new("", true),
            error_message: None,
            signing_in: false,
            close_on_next_redraw: false,
            menu: MenuState::default(),
            open_menu: OpenMenu::None,
            focus: RefCell::new(focus),
            a11y: RefCell::new(A11yTree::default()),
            hits: RefCell::new(HitRegions::default()),
            pointer: None,
            pressed_widget: None,
            window_focused: true,
            ready_announced: Cell::new(false),
            sender,
        };
        app.focus.borrow_mut().focus(if has_prefill {
            ids::PASSWORD
        } else {
            ids::USERNAME
        });
        app
    }

    fn set_language(&mut self, lang: &str) {
        self.language = lang.to_owned();
        self.language_changed = true;
        self.messages = Messages::new(lang);
        self.date = probe_localized_date(lang);
    }

    fn set_keymap(&mut self, km: &str) {
        self.keymap = km.to_owned();
        self.keymap_changed = true;
        notify_compositor_xkb(km);
    }

    fn language_display(&self) -> &'static str {
        LANGUAGES
            .iter()
            .find(|&&(c, _)| c == self.language)
            .map_or("English", |&(_, name)| name)
    }

    fn blur_password(&mut self, next_focus: Option<WidgetId>) {
        if next_focus != Some(ids::PASSWORD) {
            self.password.on_blur();
        }
    }

    fn open_language_menu(&mut self) {
        let anchor = self.hits.borrow().language_select;
        let items = LANGUAGES
            .iter()
            .enumerate()
            .map(|(idx, &(code, label))| MenuItem {
                id: idx as u32,
                label: label.to_owned(),
                shortcut: None,
                icon: None,
                disabled: false,
                checked: self.language == code,
                separator_before: false,
            })
            .collect();
        self.open_menu = OpenMenu::Language;
        self.menu.open_at(anchor, items);
    }

    fn open_layout_menu(&mut self) {
        let anchor = self.hits.borrow().layout_select;
        let items = KEYMAPS
            .iter()
            .enumerate()
            .map(|(idx, &km)| MenuItem {
                id: idx as u32,
                label: km.to_owned(),
                shortcut: None,
                icon: None,
                disabled: false,
                checked: self.keymap == km,
                separator_before: false,
            })
            .collect();
        self.open_menu = OpenMenu::Layout;
        self.menu.open_at(anchor, items);
    }

    fn activate_menu_index(&mut self, idx: usize) {
        match self.open_menu {
            OpenMenu::Language => {
                if let Some(&(code, _)) = LANGUAGES.get(idx) {
                    self.set_language(code);
                }
            }
            OpenMenu::Layout => {
                if let Some(&km) = KEYMAPS.get(idx) {
                    self.set_keymap(km);
                }
            }
            OpenMenu::None => {}
        }
        self.open_menu = OpenMenu::None;
        self.menu.close();
    }

    fn submit_signin(&mut self) -> Action {
        if self.signing_in {
            return Action::Ignore;
        }
        let user = self.username.text().trim().to_owned();
        if user.is_empty() {
            self.error_message = Some(self.messages.get("greeter-err-empty-username"));
            self.focus.borrow_mut().focus(ids::USERNAME);
            return Action::Redraw;
        }
        let pass = self.password.text().to_owned();
        if pass.is_empty() {
            self.error_message = Some(self.messages.get("greeter-err-empty-password"));
            self.focus.borrow_mut().focus(ids::PASSWORD);
            return Action::Redraw;
        }

        self.password.on_blur();
        self.error_message = None;
        self.signing_in = true;

        let cmd = vec![self.session_cmd.clone()];
        let mut env = Vec::new();
        if self.language_changed {
            let locale = match self.language.as_str() {
                "uk" => "uk_UA.UTF-8",
                "ru" => "ru_RU.UTF-8",
                _ => "en_US.UTF-8",
            };
            env.push(format!("LANG={locale}"));
        }
        if self.keymap_changed {
            env.push(format!("XKB_DEFAULT_LAYOUT={}", self.keymap));
            if self.keymap.contains(',') {
                env.push("XKB_DEFAULT_OPTIONS=grp:alt_shift_toggle".to_owned());
            }
        }

        let sender = self.sender.clone();
        thread::spawn(move || {
            let outcome = match UnixGreetdTransport::connect_from_env() {
                Ok(mut transport) => {
                    authenticate_and_start(&mut transport, &user, &pass, &cmd, &env)
                }
                Err(err) => AuthOutcome::ServiceError(err),
            };
            drop(pass);
            let _ = sender.send(GreeterMessage::AuthFinished(outcome));
        });
        Action::Redraw
    }

    fn active_text_mut(&mut self) -> Option<&mut TextInputState> {
        if self.signing_in || self.open_menu != OpenMenu::None {
            return None;
        }
        match self.focus.borrow().current() {
            Some(id) if id == ids::USERNAME => Some(&mut self.username),
            Some(id) if id == ids::PASSWORD => Some(&mut self.password),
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
            loading: id == ids::SIGNIN && self.signing_in,
            hover_t: None,
            press_t: None,
            pointer: self.pointer,
        }
    }

    fn widget_at(&self, x: i32, y: i32) -> Option<WidgetId> {
        let h = self.hits.borrow();
        if self.menu.is_visible() && h.menu_bounds.is_some_and(|r| r.contains(x, y)) {
            return Some(ids::MENU);
        }
        if h.language_select.contains(x, y) {
            return Some(ids::LANGUAGE);
        }
        if h.layout_select.contains(x, y) {
            return Some(ids::LAYOUT);
        }
        if h.username_rect.contains(x, y) {
            return Some(ids::USERNAME);
        }
        if h.password_rect.contains(x, y) {
            return Some(ids::PASSWORD);
        }
        if h.signin_btn.contains(x, y) {
            return Some(ids::SIGNIN);
        }
        if h.reboot_btn.contains(x, y) {
            return Some(ids::REBOOT);
        }
        if h.poweroff_btn.contains(x, y) {
            return Some(ids::POWEROFF);
        }
        None
    }

    fn activate_widget(&mut self, id: WidgetId, x: i32, y: i32) -> Action {
        if id == ids::LANGUAGE {
            self.focus.borrow_mut().focus(id);
            if self.open_menu == OpenMenu::Language {
                self.open_menu = OpenMenu::None;
                self.menu.close_with_motion(self.appearance.reduced_motion);
            } else {
                self.open_language_menu();
            }
            return Action::Animate;
        }
        if id == ids::LAYOUT {
            self.focus.borrow_mut().focus(id);
            if self.open_menu == OpenMenu::Layout {
                self.open_menu = OpenMenu::None;
                self.menu.close_with_motion(self.appearance.reduced_motion);
            } else {
                self.open_layout_menu();
            }
            return Action::Animate;
        }
        if id == ids::USERNAME {
            self.blur_password(Some(ids::USERNAME));
            self.focus.borrow_mut().focus(ids::USERNAME);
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
            self.focus.borrow_mut().focus(ids::PASSWORD);
            return Action::Redraw;
        }
        if id == ids::SIGNIN {
            return self.submit_signin();
        }
        if id == ids::REBOOT {
            if let Err(err) = run_power_action("reboot") {
                self.error_message = Some(
                    self.messages
                        .get_with_args("greeter-power-err", &[("error", &err)]),
                );
            }
            return Action::Redraw;
        }
        if id == ids::POWEROFF {
            if let Err(err) = run_power_action("poweroff") {
                self.error_message = Some(
                    self.messages
                        .get_with_args("greeter-power-err", &[("error", &err)]),
                );
            }
            return Action::Redraw;
        }
        Action::Redraw
    }
}

impl App for GreeterApp {
    type Message = GreeterMessage;

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        if self.close_on_next_redraw {
            return Action::Close;
        }
        match event {
            Event::Resize(w, h) => {
                self.size = (w, h);
                Action::Redraw
            }
            Event::Focus(focused) => {
                self.window_focused = focused;
                if !focused {
                    self.password.on_blur();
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
            Event::Message(GreeterMessage::AuthFinished(outcome)) => {
                self.signing_in = false;
                self.password.set_text("");
                self.password.on_blur();
                match outcome {
                    AuthOutcome::Started => {
                        self.close_on_next_redraw = true;
                        Action::Close
                    }
                    AuthOutcome::AuthFailed(_) => {
                        self.error_message = Some(self.messages.get("greeter-err-auth-failed"));
                        self.focus.borrow_mut().focus(ids::PASSWORD);
                        Action::Redraw
                    }
                    AuthOutcome::ServiceError(err) => {
                        self.error_message = Some(
                            self.messages
                                .get_with_args("greeter-err-unavailable", &[("error", &err)]),
                        );
                        self.focus.borrow_mut().focus(ids::PASSWORD);
                        Action::Redraw
                    }
                }
            }
            Event::Tick(dt) => {
                if self.menu.tick(dt, self.appearance.reduced_motion) {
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
                    let rows = self.hits.borrow().menu_rows;
                    if let Some(idx) = rows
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
                                && !h.language_select.contains(x, y)
                                && !h.layout_select.contains(x, y)
                            {
                                self.open_menu = OpenMenu::None;
                                self.menu.close();
                                return Action::Redraw;
                            }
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
                        self.blur_password(next);
                        Action::Redraw
                    }
                    Keysym::Return | Keysym::KP_Enter => {
                        let cur = self.focus.borrow().current();
                        if cur == Some(ids::USERNAME) {
                            self.blur_password(Some(ids::PASSWORD));
                            self.focus.borrow_mut().focus(ids::PASSWORD);
                            return Action::Redraw;
                        }
                        if matches!(
                            cur,
                            Some(ids::LANGUAGE | ids::LAYOUT | ids::REBOOT | ids::POWEROFF)
                        ) && let Some(id) = cur
                        {
                            return self.activate_widget(id, 0, 0);
                        }
                        self.submit_signin()
                    }
                    Keysym::space => {
                        let cur = self.focus.borrow().current();
                        if let Some(id) = cur {
                            self.activate_widget(id, 0, 0)
                        } else {
                            Action::Ignore
                        }
                    }
                    _ => Action::Ignore,
                }
            }
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        if !self.ready_announced.replace(true) {
            println!("AstraOS Greeter ready");
        }
        let (win_w, win_h) = canvas.logical_size();
        let theme = self.theme;
        let appearance = self.appearance;
        let mut a11y = self.a11y.borrow_mut();
        a11y.begin_frame();
        self.focus.borrow_mut().begin_frame();

        let mut hits = HitRegions::default();
        canvas.showcase_wallpaper(Rect(0, 0, win_w, win_h), 0);
        draw_lock_clock(
            canvas,
            Rect(0, 44, win_w, 108),
            &self.clock,
            &self.date,
            theme,
        );

        let card_w = 388.min((win_w - 32).max(320));
        let inner_w = (card_w - 48).max(200);
        let err_lines = self.error_message.as_ref().map_or(0, |err| {
            canvas
                .wrap_text(
                    err,
                    (inner_w - 58).max(40),
                    Face::Interface,
                    Metrics::FONT_SECONDARY,
                )
                .len()
        });
        let err_box_h = if err_lines > 0 {
            (err_lines as i32) * 18 + 24
        } else {
            0
        };
        let err_extra = if err_box_h > 0 { err_box_h + 12 } else { 0 };
        let card_h = 378 + err_extra;
        let card = Rect(0, 0, win_w, win_h).center_in(card_w, card_h);

        let card_tint = if theme.is_dark() {
            Color(28, 28, 32)
        } else {
            Color(250, 250, 252)
        };
        canvas.glass_surface(
            card,
            GlassStyle {
                radius: Metrics::RADIUS_DIALOG,
                tint: card_tint,
                alpha: 224,
                blur: 16,
                elevated: true,
                reduced_transparency: appearance.reduced_transparency,
                refraction: true,
                pointer: self.pointer,
                shadow: ShadowLevel::Overlay,
                sheen_intensity: 75,
            }
            .with_appearance(appearance),
            theme,
        );

        let inner = Rect(
            card.0 + 24,
            card.1 + 24,
            (card.2 - 48).max(200),
            (card.3 - 48).max(200),
        );
        canvas.label(
            Rect(inner.0, inner.1, inner.2, 26),
            &self.messages.get("greeter-title"),
            Metrics::FONT_TITLE,
            theme.text,
        );
        canvas.label(
            Rect(inner.0, inner.1 + 28, inner.2, 20),
            &self.messages.get("greeter-subtitle"),
            Metrics::FONT_SECONDARY,
            theme.secondary,
        );

        // Pre-password selectors: Language + XKB layout
        let sel_w = (inner.2 - 12) / 2;
        let lang_rect = Rect(inner.0, inner.1 + 58, sel_w, 60);
        let lay_rect = Rect(inner.0 + sel_w + 12, inner.1 + 58, sel_w, 60);
        self.focus
            .borrow_mut()
            .register(ids::LANGUAGE, !self.signing_in);
        self.focus
            .borrow_mut()
            .register(ids::LAYOUT, !self.signing_in);

        hits.language_select = draw_select(
            canvas,
            &mut a11y,
            lang_rect,
            &SelectSpec {
                id: ids::LANGUAGE,
                label: &self.messages.get("greeter-label-language"),
                value: self.language_display(),
                size: ControlSize::Default,
                state: self.control_state(ids::LANGUAGE, lang_rect, self.signing_in),
                open: self.open_menu == OpenMenu::Language,
            },
            theme,
            appearance,
        );
        hits.layout_select = draw_select(
            canvas,
            &mut a11y,
            lay_rect,
            &SelectSpec {
                id: ids::LAYOUT,
                label: &self.messages.get("greeter-label-layout"),
                value: &self.keymap,
                size: ControlSize::Default,
                state: self.control_state(ids::LAYOUT, lay_rect, self.signing_in),
                open: self.open_menu == OpenMenu::Layout,
            },
            theme,
            appearance,
        );

        // Fixed order: username -> password -> primary Sign In -> error
        let user_rect = Rect(inner.0, inner.1 + 132, inner.2, 68);
        let pass_rect = Rect(inner.0, inner.1 + 210, inner.2, 68);
        let signin_rect = Rect(inner.0, inner.1 + 290, inner.2, Metrics::CONTROL_LARGE);

        for id in [ids::USERNAME, ids::PASSWORD, ids::SIGNIN] {
            self.focus.borrow_mut().register(id, !self.signing_in);
        }

        draw_text_field(
            canvas,
            &mut a11y,
            user_rect,
            &self.username,
            &TextFieldSpec {
                id: ids::USERNAME,
                label: &self.messages.get("greeter-label-username"),
                placeholder: &self.messages.get("greeter-placeholder-username"),
                error: None,
                size: ControlSize::Default,
                focused: self.focus.borrow().is_focused(ids::USERNAME) && self.window_focused,
                disabled: self.signing_in,
                reveal_hovered: false,
            },
            theme,
            appearance,
        );
        let pass_rev = draw_text_field(
            canvas,
            &mut a11y,
            pass_rect,
            &self.password,
            &TextFieldSpec {
                id: ids::PASSWORD,
                label: &self.messages.get("greeter-label-password"),
                placeholder: &self.messages.get("greeter-placeholder-password"),
                error: None,
                size: ControlSize::Default,
                focused: self.focus.borrow().is_focused(ids::PASSWORD) && self.window_focused,
                disabled: self.signing_in,
                reveal_hovered: self
                    .hits
                    .borrow()
                    .password_reveal
                    .is_some_and(|r| self.pointer.is_some_and(|(px, py)| r.contains(px, py))),
            },
            theme,
            appearance,
        );

        let btn_label = if self.signing_in {
            self.messages.get("greeter-btn-signing-in")
        } else {
            self.messages.get("greeter-btn-signin")
        };
        draw_button(
            canvas,
            &mut a11y,
            signin_rect,
            &ButtonSpec {
                id: ids::SIGNIN,
                label: &btn_label,
                variant: ButtonVariant::Primary,
                size: ControlSize::Large,
                icon: None,
                state: self.control_state(ids::SIGNIN, signin_rect, self.signing_in),
                spinner_tick: 0,
            },
            theme,
            appearance,
        );

        if let Some(err) = &self.error_message {
            draw_alert(
                canvas,
                &mut a11y,
                Rect(
                    inner.0,
                    signin_rect.1 + signin_rect.3 + 12,
                    inner.2,
                    err_box_h.max(48),
                ),
                ids::ALERT,
                AlertKind::Error,
                err,
                theme,
            );
        }

        hits.username_rect = user_rect;
        hits.password_rect = pass_rect;
        hits.password_reveal = pass_rev;
        hits.signin_btn = signin_rect;

        // Corner power actions (bottom-right, over wallpaper)
        let reboot_label = self.messages.get("greeter-btn-reboot");
        let poweroff_label = self.messages.get("greeter-btn-poweroff");
        let rb_w = (canvas.measure_text(&reboot_label, Face::Interface, Metrics::FONT_SECONDARY)
            + 34)
            .max(112);
        let po_w = (canvas.measure_text(&poweroff_label, Face::Interface, Metrics::FONT_SECONDARY)
            + 34)
            .max(112);
        let p_y = win_h - 20 - Metrics::CONTROL_DEFAULT;
        let po_rect = Rect(win_w - 20 - po_w, p_y, po_w, Metrics::CONTROL_DEFAULT);
        let rb_rect = Rect(po_rect.0 - 10 - rb_w, p_y, rb_w, Metrics::CONTROL_DEFAULT);

        self.focus
            .borrow_mut()
            .register(ids::REBOOT, !self.signing_in);
        self.focus
            .borrow_mut()
            .register(ids::POWEROFF, !self.signing_in);

        draw_button(
            canvas,
            &mut a11y,
            rb_rect,
            &ButtonSpec {
                id: ids::REBOOT,
                label: &reboot_label,
                variant: ButtonVariant::GlassOnDark,
                size: ControlSize::Default,
                icon: None,
                state: self.control_state(ids::REBOOT, rb_rect, self.signing_in),
                spinner_tick: 0,
            },
            theme,
            appearance,
        );
        draw_button(
            canvas,
            &mut a11y,
            po_rect,
            &ButtonSpec {
                id: ids::POWEROFF,
                label: &poweroff_label,
                variant: ButtonVariant::GlassOnDark,
                size: ControlSize::Default,
                icon: None,
                state: self.control_state(ids::POWEROFF, po_rect, self.signing_in),
                spinner_tick: 0,
            },
            theme,
            appearance,
        );
        hits.reboot_btn = rb_rect;
        hits.poweroff_btn = po_rect;

        if self.menu.is_visible()
            && let Some((bounds, rows)) =
                draw_menu(canvas, &mut a11y, ids::MENU, &self.menu, theme, appearance)
        {
            hits.menu_bounds = Some(bounds);
            for (idx, row) in rows.into_iter().take(hits.menu_rows.len()).enumerate() {
                hits.menu_rows[idx] = Some(row);
            }
        }

        *self.hits.borrow_mut() = hits;
    }
}

fn normalize_language(raw: &str) -> &'static str {
    match raw.split(['_', '-', '.', '@']).next() {
        Some("uk") => "uk",
        Some("ru") => "ru",
        _ => "en",
    }
}

fn parse_toml_string(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix(key) {
            let value = rest.trim_start().strip_prefix('=')?.trim();
            if let Some(unquoted) = value.strip_prefix('"').and_then(|v| v.strip_suffix('"'))
                && !unquoted.trim().is_empty()
            {
                return Some(unquoted.trim().to_owned());
            }
        }
    }
    None
}

fn discover_regular_users(passwd_path: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(passwd_path) else {
        return Vec::new();
    };
    parse_regular_users(&text)
}

fn parse_regular_users(passwd_content: &str) -> Vec<String> {
    let mut users = Vec::new();
    for line in passwd_content.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() < 7 {
            continue;
        }
        let Ok(uid) = fields[2].parse::<u32>() else {
            continue;
        };
        let shell = fields[6].trim();
        let valid_shell =
            !shell.is_empty() && !shell.ends_with("/nologin") && !shell.ends_with("/false");
        if (1000..60000).contains(&uid) && valid_shell && fields[0] != "astra" {
            users.push(fields[0].to_owned());
        }
    }
    users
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

fn run_power_action(verb: &str) -> Result<(), String> {
    let output = Command::new("systemctl")
        .args([verb, "--no-block"])
        .output()
        .map_err(|err| err.to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_owned();
        return Err(if stderr.is_empty() {
            format!("exit {}", output.status)
        } else {
            stderr
        });
    }
    Ok(())
}

fn probe_clock_str(fmt: &str, fallback: &str) -> String {
    Command::new("date")
        .arg(fmt)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| fallback.to_owned())
}

fn probe_localized_date(locale: &str) -> String {
    Command::new("date")
        .arg("+%w %d %m")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| {
            let text = String::from_utf8_lossy(&o.stdout);
            let mut parts = text.split_whitespace();
            let wd: usize = parts.next()?.parse().ok()?;
            let day: u32 = parts.next()?.parse().ok()?;
            let mo: usize = parts.next()?.parse().ok()?;
            Some(astra_i18n::format_date_parts(locale, wd, day, mo))
        })
        .unwrap_or_else(|| "AstraOS".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app(locale: &str) -> GreeterApp {
        let (tx, _rx) = channel::channel();
        GreeterApp::new(
            Some(locale),
            Some(ThemeMode::Light),
            DEFAULT_SESSION_CMD.to_owned(),
            tx,
        )
    }

    #[test]
    fn parses_regular_users_and_skips_system_accounts() {
        let passwd = "\
root:x:0:0::/root:/bin/bash
greeter:x:970:970:Greeter:/var/lib/greetd:/usr/bin/nologin
nobody:x:65534:65534:Nobody:/:/usr/bin/nologin
astra:x:1000:1000:Astra Live:/home/astra:/bin/bash
danylo:x:1001:1001:Danylo Test:/home/danylo:/bin/bash
";
        assert_eq!(parse_regular_users(passwd), vec!["danylo"]);
    }

    #[test]
    fn switches_language_live_and_remasks_password_on_blur() {
        let mut app = test_app("en");
        assert_eq!(app.messages.get("greeter-btn-signin"), "Sign in");
        app.set_language("uk");
        assert_eq!(app.messages.get("greeter-btn-signin"), "Увійти");
        app.password.set_text("Secret");
        app.password.revealed = true;
        let _ = app.event(Event::Focus(false));
        assert!(!app.password.revealed);
    }

    #[test]
    fn renders_offscreen_greeter_matrix_in_three_languages() {
        for lang in ["en", "uk", "ru"] {
            let mut app = test_app(lang);
            app.username.set_text("danylo");
            app.error_message = Some(app.messages.get("greeter-err-auth-failed"));
            let surface = render_offscreen(1280, 800, 1, |canvas| app.draw(canvas)).unwrap();
            assert_eq!(surface.width, 1280);
            assert_eq!(surface.height, 800);
        }
    }
}
