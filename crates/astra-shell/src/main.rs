mod battery;
mod centers;
mod control_center;
mod dock;
mod launcher;
mod notification_center;
mod notifications;
mod panel;
mod status_popup;
mod sys;
mod system_menu;

use std::{cell::RefCell, path::PathBuf, process::ExitCode};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, AlertKind, App, Appearance, ButtonSpec, ButtonVariant, Canvas, Color,
    ControlSize, ControlState, Event, Face, GlassStyle, Keysym, MenuItem, MenuState, Pointer, Rect,
    SelectSpec, ShadowLevel, TextFieldSpec, TextInputState, TextKeyResult, Theme, ThemeMode,
    UiIcon, WidgetId, channel, draw_alert, draw_button, draw_lock_clock, draw_menu, draw_select,
    draw_text_field, render_offscreen, run_lock,
};
use sys::{
    current_username, is_live_session, power_action, probe_clock, probe_date, send_ctl,
    verify_user_password,
};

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
    DockMenu(system_menu::DockMenu),
    About,
    ControlCenter,
    Notifications(bool),
    StatusPopup(status_popup::StatusKind, i32),
    Lock,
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
                cli.mode = Mode::DockMenu(system_menu::DockMenu::parse(&args[i + 1..])?);
                i += 8;
            }
            "--system-menu" => {
                cli.mode = Mode::SystemMenu;
                i += 1;
            }
            "--about" => {
                cli.mode = Mode::About;
                i += 1;
            }
            "--control-center" | "--quick-settings" => {
                cli.mode = Mode::ControlCenter;
                i += 1;
            }
            "--notification-center" | "--notification-banner" => {
                cli.mode = Mode::Notifications(args[i] == "--notification-banner");
                i += 1;
            }
            "--status-popup" => {
                let kind = match args.get(i + 1).map(String::as_str) {
                    Some("wifi") => status_popup::StatusKind::Wifi,
                    Some("battery") => status_popup::StatusKind::Battery,
                    Some("sound") => status_popup::StatusKind::Sound,
                    Some("input") => status_popup::StatusKind::Input,
                    _ => {
                        return Err(
                            "expected --status-popup wifi|battery|sound|input ANCHOR_X".into()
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
        Mode::About => system_menu::run_about(appearance, &locale, cli.snapshot),
        Mode::ControlCenter => {
            control_center::run_control_center(appearance, &locale, cli.snapshot)
        }
        Mode::Notifications(banner) => {
            notification_center::run_notifications(appearance, &locale, banner, cli.snapshot)
        }
        Mode::StatusPopup(kind, right) => {
            status_popup::run_status_popup(kind, right, appearance, &locale, cli.snapshot)
        }
        Mode::Lock => run_lock_screen(appearance, &locale, cli.mock_password, cli.snapshot),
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
    AuthResult(bool),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum LockMenu {
    None,
    Language,
    Layout,
}

#[derive(Default, Clone)]
struct LockHits {
    password_field: Rect,
    reveal_btn: Rect,
    unlock_btn: Rect,
    lang_btn: Rect,
    layout_btn: Rect,
    reboot_btn: Rect,
    power_btn: Rect,
    menu_rows: Vec<Rect>,
}

struct LockApp {
    size: (i32, i32),
    appearance: Appearance,
    theme: Theme,
    locale: String,
    layout_idx: usize,
    messages: Messages,
    clock: String,
    date: String,
    username: String,
    password: TextInputState,
    checking: bool,
    error: Option<String>,
    mock_password: Option<String>,
    tx: channel::Sender<LockMsg>,
    open_menu: LockMenu,
    menu: MenuState,
    pointer: Option<(i32, i32)>,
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
        let layout_idx = match lang_code.as_str() {
            "uk" => 1,
            "ru" => 2,
            _ => 0,
        };
        Self {
            size: (1280, 800),
            theme: Theme::for_mode(appearance.mode),
            appearance,
            locale: lang_code.clone(),
            layout_idx,
            messages: Messages::new(&lang_code),
            clock: probe_clock(),
            date: probe_date(&lang_code),
            username: current_username(),
            password: TextInputState::new("", true),
            checking: false,
            error: None,
            mock_password,
            tx,
            open_menu: LockMenu::None,
            menu: MenuState::default(),
            pointer: None,
            hits: RefCell::new(LockHits::default()),
            announced: RefCell::new(false),
        }
    }

    fn submit_unlock(&mut self) -> Action {
        if self.checking {
            return Action::Ignore;
        }
        let pass = self.password.text().to_owned();
        let user = self.username.clone();
        let mock = self.mock_password.clone();
        let tx = self.tx.clone();
        self.checking = true;
        self.error = None;
        std::thread::spawn(move || {
            let ok = verify_user_password(&user, &pass, mock.as_deref());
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
                    self.date = probe_date(code);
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
}

impl App for LockApp {
    type Message = LockMsg;

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::Resize(w, h) => {
                self.size = (w, h);
                Action::Redraw
            }
            Event::AppearanceChanged(a) => {
                self.appearance = a;
                self.theme = Theme::for_mode(a.mode);
                Action::Redraw
            }
            Event::Message(LockMsg::AuthResult(ok)) => {
                self.checking = false;
                if ok {
                    println!("AstraOS Lock unlocked");
                    Action::Close
                } else {
                    self.password.set_text("");
                    self.password.on_blur();
                    self.error = Some(self.messages.get("shell-lock-invalid"));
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
                    self.menu.set_highlighted(hit, true);
                    return Action::Redraw;
                }
                Action::Redraw
            }
            Event::Pointer(Pointer::Press | Pointer::SecondaryPress, x, y) => {
                let h = self.hits.borrow().clone();
                if self.menu.is_visible() {
                    if let Some(idx) = h.menu_rows.iter().position(|r| r.contains(x, y)) {
                        self.apply_menu_choice(idx);
                    } else {
                        self.open_menu = LockMenu::None;
                        self.menu.close();
                    }
                    return Action::Redraw;
                }
                if h.reveal_btn.contains(x, y) {
                    self.password.toggle_reveal();
                    return Action::Redraw;
                }
                if h.unlock_btn.contains(x, y) {
                    return self.submit_unlock();
                }
                if h.lang_btn.contains(x, y) {
                    self.open_selector(LockMenu::Language, h.lang_btn);
                    return Action::Redraw;
                }
                if h.layout_btn.contains(x, y) {
                    self.open_selector(LockMenu::Layout, h.layout_btn);
                    return Action::Redraw;
                }
                if h.reboot_btn.contains(x, y) {
                    power_action("reboot");
                    return Action::Redraw;
                }
                if h.power_btn.contains(x, y) {
                    power_action("poweroff");
                    return Action::Redraw;
                }
                if !h.password_field.contains(x, y) {
                    self.password.on_blur();
                }
                Action::Redraw
            }
            Event::Key(key, mods) => {
                if self.menu.is_visible() {
                    return match key.keysym {
                        Keysym::Escape => {
                            self.open_menu = LockMenu::None;
                            self.menu.close();
                            Action::Redraw
                        }
                        Keysym::Up | Keysym::ISO_Left_Tab => {
                            self.menu.move_up();
                            Action::Redraw
                        }
                        Keysym::Down | Keysym::Tab => {
                            self.menu.move_down();
                            Action::Redraw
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
                if matches!(key.keysym, Keysym::Return | Keysym::KP_Enter) {
                    return self.submit_unlock();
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
            Event::Paste(text) => {
                self.password.insert_str(&text);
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
        let (w, h) = self.size;
        let theme = self.theme;
        let appearance = self.appearance;
        let dark = theme.is_dark();
        let mut a11y = A11yTree::default();
        let hovered = |r: Rect| self.pointer.is_some_and(|(x, y)| r.contains(x, y));

        canvas.showcase_wallpaper(Rect(0, 0, w, h), 0);
        // Lock Screen large clock & date in upper third
        draw_lock_clock(canvas, Rect(0, 52, w, 108), &self.clock, &self.date, theme);

        let card_w = 400.min(w - 32);
        let err_h = if self.error.is_some() { 50 } else { 0 };
        let card_h = 360 + err_h;
        let card = Rect((w - card_w) / 2, (h - card_h) / 2, card_w, card_h);
        canvas.glass_surface(
            card,
            GlassStyle {
                radius: 26,
                tint: if dark {
                    Color(28, 30, 38)
                } else {
                    Color(250, 251, 255)
                },
                alpha: if dark { 218 } else { 224 },
                blur: 14,
                elevated: true,
                reduced_transparency: appearance.reduced_transparency,
                refraction: true,
                pointer: self.pointer,
                shadow: ShadowLevel::Overlay,
                sheen_intensity: 85,
            }
            .with_appearance(appearance),
            theme,
        );

        let ix = card.0 + 24;
        let iw = card.2 - 48;
        let mut y = card.1 + 24;

        // Top lock emblem + title + user
        canvas.icon(
            Rect(card.0 + (card.2 - 20) / 2, y, 20, 20),
            UiIcon::Lock,
            theme.accent,
        );
        y += 28;
        let title = self.messages.get("shell-lock-title");
        let tw = canvas.measure_text(&title, Face::Interface, 18);
        canvas.text(
            Rect(card.0 + (card.2 - tw) / 2, y, tw + 4, 24),
            &title,
            Face::Interface,
            18,
            theme.text,
        );
        y += 26;
        let uw = canvas.measure_text(&self.username, Face::Interface, 14);
        canvas.text(
            Rect(card.0 + (card.2 - uw) / 2, y, uw + 4, 20),
            &self.username,
            Face::Interface,
            14,
            theme.secondary,
        );
        y += 30;

        // Language + Layout row above password (54px height includes top label + 32px pill)
        let half = (iw - 8) / 2;
        let lang_r = Rect(ix, y, half, 54);
        let layout_r = Rect(ix + half + 8, y, half, 54);
        let lang_title = self.messages.get("shell-lock-language");
        let layout_title = self.messages.get("shell-lock-layout");
        let lang_lbl = LANGUAGES
            .iter()
            .find(|(c, _)| *c == self.locale)
            .map(|(_, l)| *l)
            .unwrap_or("English");
        let layout_lbl = LAYOUTS[self.layout_idx].1;
        draw_select(
            canvas,
            &mut a11y,
            lang_r,
            &SelectSpec {
                id: WidgetId(60),
                label: &lang_title,
                value: lang_lbl,
                size: ControlSize::Default,
                open: self.open_menu == LockMenu::Language,
                state: ControlState {
                    hovered: hovered(lang_r),
                    ..Default::default()
                },
            },
            theme,
            appearance,
        );
        draw_select(
            canvas,
            &mut a11y,
            layout_r,
            &SelectSpec {
                id: WidgetId(61),
                label: &layout_title,
                value: layout_lbl,
                size: ControlSize::Default,
                open: self.open_menu == LockMenu::Layout,
                state: ControlState {
                    hovered: hovered(layout_r),
                    ..Default::default()
                },
            },
            theme,
            appearance,
        );
        y += 66;

        // Password field
        let pass_r = Rect(ix, y, iw, 40);
        let reveal_r = Rect(pass_r.0 + pass_r.2 - 36, pass_r.1 + 4, 32, 32);
        let pass_ph = self.messages.get("shell-lock-password");
        draw_text_field(
            canvas,
            &mut a11y,
            pass_r,
            &self.password,
            &TextFieldSpec {
                id: WidgetId(62),
                label: "",
                placeholder: &pass_ph,
                error: None,
                size: ControlSize::Large,
                focused: !self.menu.is_visible(),
                disabled: self.checking,
                reveal_hovered: hovered(reveal_r),
            },
            theme,
            appearance,
        );
        y += 52;

        if let Some(err) = &self.error {
            draw_alert(
                canvas,
                &mut a11y,
                Rect(ix, y, iw, 40),
                WidgetId(63),
                AlertKind::Error,
                err,
                theme,
            );
            y += 50;
        }

        let unlock_r = Rect(ix, y, iw, 40);
        let btn_lbl = if self.checking {
            self.messages.get("shell-lock-checking")
        } else {
            self.messages.get("shell-lock-unlock")
        };
        draw_button(
            canvas,
            &mut a11y,
            unlock_r,
            &ButtonSpec {
                id: WidgetId(64),
                label: &btn_lbl,
                variant: ButtonVariant::Primary,
                size: ControlSize::Large,
                icon: None,
                state: ControlState {
                    hovered: hovered(unlock_r),
                    loading: self.checking,
                    ..Default::default()
                },
                spinner_tick: 0,
            },
            theme,
            appearance,
        );

        // Corner power controls (bottom-right)
        let reboot_lbl = self.messages.get("shell-reboot");
        let power_lbl = self.messages.get("shell-poweroff");
        let rw = (canvas.measure_text(&reboot_lbl, Face::Interface, 14) + 60).max(124);
        let pw = (canvas.measure_text(&power_lbl, Face::Interface, 14) + 60).max(124);
        let power_r = Rect(w - pw - 20, h - 52, pw, 36);
        let reboot_r = Rect(power_r.0 - rw - 10, h - 52, rw, 36);
        draw_button(
            canvas,
            &mut a11y,
            reboot_r,
            &ButtonSpec {
                id: WidgetId(65),
                label: &reboot_lbl,
                variant: ButtonVariant::GlassOnDark,
                size: ControlSize::Default,
                icon: Some(UiIcon::Reboot),
                state: ControlState {
                    hovered: hovered(reboot_r),
                    ..Default::default()
                },
                spinner_tick: 0,
            },
            theme,
            appearance,
        );
        draw_button(
            canvas,
            &mut a11y,
            power_r,
            &ButtonSpec {
                id: WidgetId(66),
                label: &power_lbl,
                variant: ButtonVariant::GlassOnDark,
                size: ControlSize::Default,
                icon: Some(UiIcon::Power),
                state: ControlState {
                    hovered: hovered(power_r),
                    ..Default::default()
                },
                spinner_tick: 0,
            },
            theme,
            appearance,
        );

        let menu_rows = if self.menu.is_visible() {
            draw_menu(
                canvas,
                &mut a11y,
                WidgetId(70),
                &self.menu,
                theme,
                appearance,
            )
            .map(|(_, rows)| rows)
            .unwrap_or_default()
        } else {
            Vec::new()
        };

        *self.hits.borrow_mut() = LockHits {
            password_field: pass_r,
            reveal_btn: reveal_r,
            unlock_btn: unlock_r,
            lang_btn: lang_r,
            layout_btn: layout_r,
            reboot_btn: reboot_r,
            power_btn: power_r,
            menu_rows,
        };
    }
}

fn run_lock_screen(
    appearance: Appearance,
    locale: &str,
    mock_password: Option<String>,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let (tx, rx) = channel::channel();
    let app = LockApp::new(appearance, locale, mock_password, tx);
    if let Some(path) = snapshot {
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
    match run_lock(app, rx) {
        Ok(()) => ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("astra-shell lock: {err}");
            ExitCode::FAILURE
        }
    }
}

fn draw_astra_wallpaper(canvas: &mut Canvas<'_>, w: i32, h: i32) {
    canvas.gradient(Rect(0, 0, w, h), 0, Color(14, 24, 42), Color(34, 58, 86));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_all_shell_modes_across_locales_and_themes() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let appearance = Appearance {
                mode,
                reduced_motion: false,
                reduced_transparency: false,
                glass_intensity: 50,
                colored_window_controls: false,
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
