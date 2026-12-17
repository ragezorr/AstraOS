use std::{
    cell::RefCell,
    collections::HashMap,
    io::{BufRead, BufReader, Read, Write},
    path::PathBuf,
    process::{Child, Command, ExitCode, Stdio},
    sync::{Arc, Condvar, Mutex},
};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Anchor, App, Appearance, ButtonSpec, ButtonVariant, Canvas, ControlSize,
    ControlState, Event, FocusManager, KeyboardInteractivity, Keysym, Layer, LayerOptions,
    ModalSpec, Pointer, Rect, TextFieldSpec, TextInputState, TextKeyResult, Theme, UiIcon,
    WidgetId, channel, draw_button, draw_modal, draw_text_field, render_offscreen, run_layer,
};
use zbus::{
    DBusError,
    blocking::{Connection, Proxy, connection::Builder},
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

const AUTHORITY_BUS: &str = "org.freedesktop.PolicyKit1";
const AUTHORITY_PATH: &str = "/org/freedesktop/PolicyKit1/Authority";
const AUTHORITY_IFACE: &str = "org.freedesktop.PolicyKit1.Authority";
const AGENT_PATH: &str = "/org/astraos/PolicyKit1/AuthenticationAgent";
const HELPER_PATH: &str = "/usr/lib/polkit-1/polkit-agent-helper-1";

const ID_PASSWORD: WidgetId = WidgetId(0x9001);
const ID_CANCEL: WidgetId = WidgetId(0x9002);
const ID_SUBMIT: WidgetId = WidgetId(0x9003);
const ID_CLOSE: WidgetId = WidgetId(0x9004);

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum PolkitError {
    #[zbus(error)]
    ZBus(zbus::Error),
    Failed(String),
    Cancelled(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolkitPromptRequest {
    pub username: String,
    pub action_id: String,
    pub message: String,
    pub cookie: String,
}

fn hex_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.as_bytes() {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn hex_decode(hex: &str) -> Option<String> {
    let hex = hex.trim();
    if !hex.len().is_multiple_of(2) {
        return None;
    }
    let mut bytes = Vec::with_capacity(hex.len() / 2);
    for pair in hex.as_bytes().as_chunks::<2>().0 {
        let s = std::str::from_utf8(pair).ok()?;
        bytes.push(u8::from_str_radix(s, 16).ok()?);
    }
    String::from_utf8(bytes).ok()
}

pub fn encode_prompt_request(req: &PolkitPromptRequest) -> String {
    format!(
        "{}\t{}\t{}\t{}\n",
        hex_encode(&req.username),
        hex_encode(&req.action_id),
        hex_encode(&req.message),
        hex_encode(&req.cookie),
    )
}

pub fn decode_prompt_request(raw: &str) -> Option<PolkitPromptRequest> {
    let line = raw.lines().find(|l| !l.trim().is_empty())?;
    let mut parts = line.split('\t');
    let username = hex_decode(parts.next()?)?;
    let action_id = hex_decode(parts.next()?)?;
    let message = hex_decode(parts.next()?)?;
    let cookie = hex_decode(parts.next()?)?;
    if username.is_empty() || cookie.is_empty() {
        return None;
    }
    Some(PolkitPromptRequest {
        username,
        action_id,
        message,
        cookie,
    })
}

fn username_for_uid_in_passwd(uid: u32, passwd: &str) -> Option<String> {
    for line in passwd.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut fields = trimmed.split(':');
        let name = fields.next()?;
        let _pw = fields.next()?;
        let parsed_uid = fields.next()?.parse::<u32>().ok()?;
        if parsed_uid == uid && !name.is_empty() {
            return Some(name.to_owned());
        }
    }
    None
}

pub fn select_identity_username(
    identities: &[(String, HashMap<String, OwnedValue>)],
    preferred_user: Option<&str>,
    passwd: &str,
) -> Option<String> {
    let mut candidates = Vec::new();
    for (kind, details) in identities {
        if kind != "unix-user" {
            continue;
        }
        let Some(val) = details.get("uid") else {
            continue;
        };
        let uid = u32::try_from(val)
            .ok()
            .or_else(|| i32::try_from(val).ok().and_then(|v| u32::try_from(v).ok()));
        if let Some(uid) = uid
            && let Some(name) = username_for_uid_in_passwd(uid, passwd)
        {
            candidates.push(name);
        }
    }
    if let Some(preferred) = preferred_user
        && let Some(found) = candidates.iter().find(|c| c.as_str() == preferred)
    {
        return Some(found.clone());
    }
    candidates.into_iter().next()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HelperLine {
    PromptEchoOff,
    PromptEchoOn,
    ErrorMsg(String),
    TextInfo(String),
    Success,
    Failure,
    Unknown,
}

pub fn parse_helper_line(line: &str) -> HelperLine {
    let trimmed = line.trim();
    if trimmed == "SUCCESS" {
        HelperLine::Success
    } else if trimmed == "FAILURE" {
        HelperLine::Failure
    } else if trimmed.starts_with("PAM_PROMPT_ECHO_OFF") {
        HelperLine::PromptEchoOff
    } else if trimmed.starts_with("PAM_PROMPT_ECHO_ON") {
        HelperLine::PromptEchoOn
    } else if let Some(msg) = trimmed.strip_prefix("PAM_ERROR_MSG") {
        HelperLine::ErrorMsg(msg.trim().to_owned())
    } else if let Some(msg) = trimmed.strip_prefix("PAM_TEXT_INFO") {
        HelperLine::TextInfo(msg.trim().to_owned())
    } else {
        HelperLine::Unknown
    }
}

fn read_proc_start_time() -> Option<u64> {
    let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
    let after_comm = stat.rsplit_once(") ")?.1;
    let fields: Vec<&str> = after_comm.split_whitespace().collect();
    // Field 22 in /proc/<pid>/stat (1-based), minus 2 for pid and comm = index 19.
    fields.get(19)?.parse::<u64>().ok()
}

fn resolve_subject(connection: &Connection) -> (String, HashMap<String, Value<'static>>) {
    let sid_env = std::env::var("XDG_SESSION_ID")
        .ok()
        .filter(|s| !s.trim().is_empty());
    let sid = sid_env.or_else(|| {
        let mgr = Proxy::new(
            connection,
            "org.freedesktop.login1",
            "/org/freedesktop/login1",
            "org.freedesktop.login1.Manager",
        )
        .ok()?;
        let session_path: OwnedObjectPath =
            mgr.call("GetSessionByPID", &(std::process::id(),)).ok()?;
        let sess = Proxy::new(
            connection,
            "org.freedesktop.login1",
            session_path.as_str(),
            "org.freedesktop.login1.Session",
        )
        .ok()?;
        sess.get_property::<String>("Id").ok()
    });
    if let Some(session_id) = sid {
        let mut details = HashMap::new();
        details.insert("session-id".to_owned(), Value::from(session_id));
        return ("unix-session".to_owned(), details);
    }

    let mut details = HashMap::new();
    details.insert("pid".to_owned(), Value::from(std::process::id()));
    details.insert(
        "start-time".to_owned(),
        Value::from(read_proc_start_time().unwrap_or(0)),
    );
    ("unix-process".to_owned(), details)
}

#[derive(Default)]
struct AgentState {
    active: HashMap<String, Arc<Mutex<ActiveAuth>>>,
}

struct ActiveAuth {
    child: Option<Child>,
    cancelled: bool,
}

struct PolkitAgent {
    state: Arc<Mutex<AgentState>>,
    gate: Arc<(Mutex<()>, Condvar)>,
}

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl PolkitAgent {
    #[zbus(name = "BeginAuthentication")]
    fn begin_authentication(
        &self,
        action_id: String,
        message: String,
        _icon_name: String,
        _details: HashMap<String, String>,
        cookie: String,
        identities: Vec<(String, HashMap<String, OwnedValue>)>,
    ) -> Result<(), PolkitError> {
        let _queue_guard = self.gate.0.lock().unwrap();
        let passwd = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let current_user = crate::sys::current_username();
        let username = select_identity_username(&identities, Some(&current_user), &passwd)
            .ok_or_else(|| PolkitError::Failed("No valid authentication identity".into()))?;

        let payload = encode_prompt_request(&PolkitPromptRequest {
            username,
            action_id,
            message,
            cookie: cookie.clone(),
        });

        let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("astra-shell"));
        let mut child = Command::new(exe)
            .arg("--polkit-prompt")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .spawn()
            .map_err(|err| PolkitError::Failed(format!("Could not launch prompt: {err}")))?;

        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(payload.as_bytes());
        }

        let auth = Arc::new(Mutex::new(ActiveAuth {
            child: Some(child),
            cancelled: false,
        }));
        self.state
            .lock()
            .unwrap()
            .active
            .insert(cookie.clone(), auth.clone());

        let status = loop {
            let res = {
                let mut guard = auth.lock().unwrap();
                match guard.child.as_mut() {
                    Some(c) => c.try_wait(),
                    None => break None,
                }
            };
            match res {
                Ok(Some(status)) => break Some(status),
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(40)),
                Err(_) => break None,
            }
        };

        self.state.lock().unwrap().active.remove(&cookie);
        let cancelled = auth.lock().unwrap().cancelled;
        if cancelled {
            return Err(PolkitError::Cancelled(
                "Authentication was cancelled".into(),
            ));
        }
        if status.is_some_and(|s| s.success()) {
            Ok(())
        } else {
            Err(PolkitError::Cancelled(
                "Authentication dismissed or failed".into(),
            ))
        }
    }

    #[zbus(name = "CancelAuthentication")]
    fn cancel_authentication(&self, cookie: String) -> Result<(), PolkitError> {
        let entry = self.state.lock().unwrap().active.get(&cookie).cloned();
        if let Some(auth) = entry {
            let mut guard = auth.lock().unwrap();
            guard.cancelled = true;
            if let Some(child) = guard.child.as_mut() {
                let _ = child.kill();
            }
        }
        Ok(())
    }
}

pub fn start_agent(locale: String) {
    if std::env::var_os("ASTRA_DISABLE_POLKIT_AGENT").is_some() {
        return;
    }
    std::thread::Builder::new()
        .name("astra-polkit-agent".into())
        .spawn(move || {
            if let Err(err) = run_agent_loop(&locale) {
                eprintln!("astra-shell polkit agent disabled: {err}");
            }
        })
        .ok();
}

fn run_agent_loop(locale: &str) -> zbus::Result<()> {
    let state = Arc::new(Mutex::new(AgentState::default()));
    let gate = Arc::new((Mutex::new(()), Condvar::new()));
    let connection = Builder::system()?
        .serve_at(AGENT_PATH, PolkitAgent { state, gate })?
        .build()?;

    let subject = resolve_subject(&connection);
    let authority = Proxy::new(&connection, AUTHORITY_BUS, AUTHORITY_PATH, AUTHORITY_IFACE)?;
    let _: () = authority.call(
        "RegisterAuthenticationAgent",
        &(subject.clone(), locale, AGENT_PATH),
    )?;

    struct Unregister<'a> {
        authority: Proxy<'a>,
        subject: (String, HashMap<String, Value<'static>>),
    }
    impl Drop for Unregister<'_> {
        fn drop(&mut self) {
            let _ = self.authority.call::<_, _, ()>(
                "UnregisterAuthenticationAgent",
                &(self.subject.clone(), AGENT_PATH),
            );
        }
    }
    let _guard = Unregister { authority, subject };
    loop {
        std::thread::park();
    }
}

fn zeroize_string(mut s: String) {
    // SAFETY: overwrite UTF-8 backing bytes with zeros before dropping.
    unsafe {
        for byte in s.as_bytes_mut() {
            std::ptr::write_volatile(byte, 0);
        }
    }
    drop(s);
}

fn authenticate_with_helper(
    username: &str,
    cookie: &str,
    password: String,
) -> Result<(), Option<String>> {
    let mut child = match Command::new(HELPER_PATH)
        .arg(username)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => {
            zeroize_string(password);
            return Err(Some(err.to_string()));
        }
    };

    let mut stdin = child.stdin.take();
    if let Some(ref mut input) = stdin
        && writeln!(input, "{cookie}").is_err()
    {
        zeroize_string(password);
        let _ = child.kill();
        let _ = child.wait();
        return Err(None);
    }

    let stdout = child.stdout.take();
    let mut password_opt = Some(password);
    let mut err_msg: Option<String> = None;
    let mut succeeded = false;

    if let Some(out) = stdout {
        for line in BufReader::new(out).lines().map_while(Result::ok) {
            match parse_helper_line(&line) {
                HelperLine::PromptEchoOff => {
                    if let (Some(pw), Some(input)) = (password_opt.take(), stdin.as_mut()) {
                        let _ = writeln!(input, "{pw}");
                        let _ = input.flush();
                        zeroize_string(pw);
                    }
                }
                HelperLine::PromptEchoOn => {
                    if let Some(input) = stdin.as_mut() {
                        let _ = writeln!(input);
                        let _ = input.flush();
                    }
                }
                HelperLine::ErrorMsg(msg) => {
                    if !msg.is_empty() {
                        err_msg = Some(msg);
                    }
                }
                HelperLine::Success => {
                    succeeded = true;
                }
                HelperLine::Failure => {
                    succeeded = false;
                }
                HelperLine::TextInfo(_) | HelperLine::Unknown => {}
            }
        }
    }
    if let Some(pw) = password_opt.take() {
        zeroize_string(pw);
    }
    drop(stdin);
    let status = child.wait();
    if succeeded && status.is_ok_and(|s| s.success()) {
        Ok(())
    } else {
        Err(err_msg)
    }
}

enum PromptMsg {
    AuthResult(Result<(), Option<String>>),
}

struct PolkitPromptApp {
    request: PolkitPromptRequest,
    appearance: Appearance,
    theme: Theme,
    messages: Messages,
    password: TextInputState,
    error: Option<String>,
    verifying: bool,
    succeeded: bool,
    pointer_pos: Option<(i32, i32)>,
    pressed_at: Option<(i32, i32)>,
    focus: RefCell<FocusManager>,
    field_rect: RefCell<Rect>,
    reveal_rect: RefCell<Option<Rect>>,
    cancel_rect: RefCell<Rect>,
    submit_rect: RefCell<Rect>,
    close_rect: RefCell<Rect>,
    tx: channel::Sender<PromptMsg>,
}

impl PolkitPromptApp {
    fn new(
        request: PolkitPromptRequest,
        appearance: Appearance,
        locale: &str,
        tx: channel::Sender<PromptMsg>,
    ) -> Self {
        let mut focus = FocusManager::default();
        focus.focus(ID_PASSWORD);
        Self {
            request,
            appearance,
            theme: Theme::for_mode(appearance.mode),
            messages: Messages::new(locale),
            password: TextInputState::new("", true),
            error: None,
            verifying: false,
            succeeded: false,
            pointer_pos: None,
            pressed_at: None,
            focus: RefCell::new(focus),
            field_rect: RefCell::new(Rect::default()),
            reveal_rect: RefCell::new(None),
            cancel_rect: RefCell::new(Rect::default()),
            submit_rect: RefCell::new(Rect::default()),
            close_rect: RefCell::new(Rect::default()),
            tx,
        }
    }

    fn hovered(&self, rect: Rect) -> bool {
        self.pointer_pos.is_some_and(|(x, y)| rect.contains(x, y))
    }

    fn pressed(&self, rect: Rect) -> bool {
        self.pressed_at.is_some_and(|(x, y)| rect.contains(x, y)) && self.hovered(rect)
    }

    fn submit(&mut self) {
        if self.verifying {
            return;
        }
        if self.password.text().is_empty() {
            self.error = Some(self.messages.get("shell-polkit-empty-password"));
            return;
        }
        self.verifying = true;
        self.error = None;
        let pw = self.password.text().to_owned();
        self.password.set_text("");
        self.password.revealed = false;
        let username = self.request.username.clone();
        let cookie = self.request.cookie.clone();
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = authenticate_with_helper(&username, &cookie, pw);
            let _ = tx.send(PromptMsg::AuthResult(result));
        });
    }
}

impl App for PolkitPromptApp {
    type Message = PromptMsg;

    fn event(&mut self, event: Event<Self::Message>) -> Action {
        match event {
            Event::AppearanceChanged(a) => {
                self.appearance = a;
                self.theme = Theme::for_mode(a.mode);
                Action::Redraw
            }
            Event::Pointer(Pointer::Move, x, y) => {
                self.pointer_pos = Some((x, y));
                Action::Redraw
            }
            Event::Pointer(Pointer::Leave, _, _) => {
                self.pointer_pos = None;
                self.pressed_at = None;
                Action::Redraw
            }
            Event::Pointer(Pointer::Press, x, y) => {
                self.pointer_pos = Some((x, y));
                self.pressed_at = Some((x, y));
                Action::Redraw
            }
            Event::Pointer(Pointer::Release, x, y) => {
                let start = self.pressed_at.take();
                self.pointer_pos = Some((x, y));
                let clicked_in = |rect: Rect| {
                    rect.contains(x, y) && start.is_some_and(|(sx, sy)| rect.contains(sx, sy))
                };
                if clicked_in(*self.close_rect.borrow()) || clicked_in(*self.cancel_rect.borrow()) {
                    return Action::Close;
                }
                if clicked_in(*self.submit_rect.borrow()) {
                    self.submit();
                } else if self.reveal_rect.borrow().is_some_and(clicked_in) {
                    self.password.toggle_reveal();
                    self.focus.borrow_mut().focus(ID_PASSWORD);
                } else if clicked_in(*self.field_rect.borrow()) {
                    self.focus.borrow_mut().focus(ID_PASSWORD);
                }
                Action::Redraw
            }
            Event::Key(key, mods) => {
                if key.keysym == Keysym::Escape {
                    return Action::Close;
                }
                if matches!(key.keysym, Keysym::Tab | Keysym::ISO_Left_Tab) {
                    let reverse = mods.shift || key.keysym == Keysym::ISO_Left_Tab;
                    let mut focus = self.focus.borrow_mut();
                    if reverse {
                        focus.tab_prev();
                    } else {
                        focus.tab_next();
                    }
                    if focus.current() != Some(ID_PASSWORD) {
                        self.password.revealed = false;
                    }
                    return Action::Redraw;
                }
                let focused = self.focus.borrow().current();
                if matches!(key.keysym, Keysym::Return | Keysym::KP_Enter) {
                    match focused {
                        Some(ID_CANCEL) | Some(ID_CLOSE) => return Action::Close,
                        _ => {
                            self.submit();
                            return Action::Redraw;
                        }
                    }
                }
                if focused == Some(ID_PASSWORD) && !self.verifying {
                    match self.password.handle_key(&key, mods) {
                        TextKeyResult::Changed => {
                            self.error = None;
                            return Action::Redraw;
                        }
                        TextKeyResult::CursorMoved => return Action::Redraw,
                        TextKeyResult::Copy(Some(text)) => return Action::Copy(text),
                        TextKeyResult::RequestPaste => return Action::Paste,
                        TextKeyResult::Copy(None) | TextKeyResult::Ignored => {}
                    }
                }
                Action::Ignore
            }
            Event::Message(PromptMsg::AuthResult(res)) => {
                self.verifying = false;
                match res {
                    Ok(()) => {
                        self.succeeded = true;
                        Action::Close
                    }
                    Err(msg) => {
                        self.error =
                            Some(msg.unwrap_or_else(|| self.messages.get("shell-polkit-failed")));
                        self.focus.borrow_mut().focus(ID_PASSWORD);
                        Action::Redraw
                    }
                }
            }
            _ => Action::Ignore,
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let mut a11y = A11yTree::default();
        a11y.begin_frame();
        let title = self.messages.get("shell-polkit-title");
        let close_hovered = self.hovered(*self.close_rect.borrow());
        let modal = draw_modal(
            canvas,
            &mut a11y,
            &ModalSpec {
                id: WidgetId(0x9000),
                close_id: ID_CLOSE,
                title: &title,
                subtitle: Some(&self.request.message),
                width: 440,
                height: 318,
                pointer: self.pointer_pos,
                close_hovered,
            },
            self.theme,
            self.appearance,
        );
        *self.close_rect.borrow_mut() = modal.close_rect;

        let body = modal.body_rect;
        let (meta_row, rest) = body.split_top(30, 10);
        let meta_bg = if self.theme.is_dark() {
            astra_ui::Color(52, 56, 66)
        } else {
            astra_ui::Color(232, 236, 244)
        };
        canvas.rounded(meta_row, 10, meta_bg);
        let user_text = self
            .messages
            .get_with_args("shell-polkit-user", &[("user", &self.request.username)]);
        let icon_rect = Rect(meta_row.0 + 10, meta_row.1 + 7, 16, 16);
        canvas.icon(icon_rect, UiIcon::Lock, self.theme.accent);
        canvas.label(
            Rect(
                meta_row.0 + 32,
                meta_row.1,
                (meta_row.2 - 42).max(40),
                meta_row.3,
            ),
            &user_text,
            astra_ui::Metrics::FONT_SECONDARY,
            self.theme.text,
        );

        let (field_area, action_area) = rest.split_top(68, 6);
        *self.field_rect.borrow_mut() = field_area;
        let ph = self.messages.get("shell-polkit-password-placeholder");
        let reveal_hovered = self.reveal_rect.borrow().is_some_and(|r| self.hovered(r));
        let field_focused = self.focus.borrow().is_focused(ID_PASSWORD);
        let reveal = draw_text_field(
            canvas,
            &mut a11y,
            field_area,
            &self.password,
            &TextFieldSpec {
                id: ID_PASSWORD,
                label: "",
                placeholder: &ph,
                error: self.error.as_deref(),
                size: ControlSize::Large,
                focused: field_focused,
                disabled: self.verifying,
                reveal_hovered,
            },
            self.theme,
            self.appearance,
        );
        *self.reveal_rect.borrow_mut() = reveal;

        let action_caption = if self.verifying {
            self.messages.get("shell-polkit-verifying")
        } else {
            self.messages.get_with_args(
                "shell-polkit-action",
                &[("action", &self.request.action_id)],
            )
        };
        canvas.label(
            action_area,
            &action_caption,
            astra_ui::Metrics::FONT_CAPTION,
            self.theme.secondary,
        );

        let footer = modal.footer_rect;
        let btn_w = ((footer.2 - 12) / 2).max(110);
        let cancel_rect = Rect(footer.0, footer.1, btn_w, footer.3);
        let submit_rect = Rect(footer.0 + footer.2 - btn_w, footer.1, btn_w, footer.3);
        *self.cancel_rect.borrow_mut() = cancel_rect;
        *self.submit_rect.borrow_mut() = submit_rect;

        let focus_cur = self.focus.borrow().current();
        let cancel_lbl = self.messages.get("shell-polkit-cancel");
        draw_button(
            canvas,
            &mut a11y,
            cancel_rect,
            &ButtonSpec {
                id: ID_CANCEL,
                label: &cancel_lbl,
                variant: ButtonVariant::Secondary,
                size: ControlSize::Large,
                icon: None,
                state: ControlState {
                    hovered: self.hovered(cancel_rect),
                    pressed: self.pressed(cancel_rect),
                    focused: focus_cur == Some(ID_CANCEL),
                    disabled: false,
                    loading: false,
                    hover_t: None,
                    press_t: None,
                    pointer: self.pointer_pos,
                },
                spinner_tick: 0,
            },
            self.theme,
            self.appearance,
        );

        let submit_lbl = self.messages.get("shell-polkit-authenticate");
        draw_button(
            canvas,
            &mut a11y,
            submit_rect,
            &ButtonSpec {
                id: ID_SUBMIT,
                label: &submit_lbl,
                variant: ButtonVariant::Primary,
                size: ControlSize::Large,
                icon: None,
                state: ControlState {
                    hovered: self.hovered(submit_rect),
                    pressed: self.pressed(submit_rect),
                    focused: focus_cur == Some(ID_SUBMIT),
                    disabled: self.verifying,
                    loading: self.verifying,
                    hover_t: None,
                    press_t: None,
                    pointer: self.pointer_pos,
                },
                spinner_tick: 0,
            },
            self.theme,
            self.appearance,
        );

        let mut focus = self.focus.borrow_mut();
        focus.begin_frame();
        focus.register(ID_PASSWORD, !self.verifying);
        focus.register(ID_CANCEL, true);
        focus.register(ID_SUBMIT, !self.verifying);
    }
}

pub(super) fn run_polkit_prompt(
    appearance: Appearance,
    locale: &str,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    if let Some(path) = snapshot {
        let req = PolkitPromptRequest {
            username: "astra".to_owned(),
            action_id: "org.archlinux.pkexec.pacman".to_owned(),
            message: "Authentication is required to install or update system packages".to_owned(),
            cookie: "snapshot-cookie".to_owned(),
        };
        let (tx, _rx) = channel::channel();
        let mut app = PolkitPromptApp::new(req, appearance, locale, tx);
        app.password.set_text("sample");
        let surface = match render_offscreen(1280, 800, 1, |c| {
            super::draw_astra_wallpaper(c, 1280, 800);
            app.draw(c);
        }) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("astra-shell polkit snapshot failed: {err}");
                return ExitCode::FAILURE;
            }
        };
        if let Err(err) = surface.save_png(&path) {
            eprintln!("astra-shell failed saving {}: {err}", path.display());
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }

    let mut raw = String::new();
    if std::io::stdin().read_to_string(&mut raw).is_err() {
        return ExitCode::FAILURE;
    }
    let Some(req) = decode_prompt_request(&raw) else {
        eprintln!("astra-shell: invalid polkit prompt request");
        return ExitCode::FAILURE;
    };

    let (tx, rx) = channel::channel();
    let app = PolkitPromptApp::new(req, appearance, locale, tx);
    let succeeded = Arc::new(std::sync::atomic::AtomicBool::new(false));
    struct TrackedApp {
        inner: PolkitPromptApp,
        succeeded: Arc<std::sync::atomic::AtomicBool>,
    }
    impl App for TrackedApp {
        type Message = PromptMsg;
        fn event(&mut self, event: Event<Self::Message>) -> Action {
            let act = self.inner.event(event);
            if self.inner.succeeded {
                self.succeeded
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            act
        }
        fn draw(&self, canvas: &mut Canvas<'_>) {
            self.inner.draw(canvas);
        }
    }

    let tracked = TrackedApp {
        inner: app,
        succeeded: succeeded.clone(),
    };
    let options = LayerOptions {
        namespace: "astra-polkit",
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        size: (0, 0),
        exclusive_zone: -1,
        margin: (0, 0, 0, 0),
        keyboard: KeyboardInteractivity::Exclusive,
        transparent: true,
    };
    if let Err(err) = run_layer(options, tracked, rx) {
        eprintln!("astra-shell polkit prompt failed: {err}");
        return ExitCode::FAILURE;
    }
    if succeeded.load(std::sync::atomic::Ordering::Relaxed) {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use astra_ui::ThemeMode;

    #[test]
    fn encodes_and_decodes_polkit_prompt_payload_cleanly() {
        let req = PolkitPromptRequest {
            username: "ivan".to_owned(),
            action_id: "org.freedesktop.policykit.exec".to_owned(),
            message: "Authentication is required\nLine 2".to_owned(),
            cookie: "cookie-123-abc".to_owned(),
        };
        let encoded = encode_prompt_request(&req);
        assert!(!encoded.contains("cookie-123-abc"));
        assert_eq!(decode_prompt_request(&encoded), Some(req));
        assert_eq!(decode_prompt_request("bad"), None);
    }

    #[test]
    fn selects_preferred_unix_user_identity_from_passwd() {
        let passwd = "root:x:0:0:root:/root:/bin/bash\nastra:x:1000:1000::/home/astra:/bin/bash\n";
        let mut root_map = HashMap::new();
        root_map.insert("uid".to_owned(), OwnedValue::from(0u32));
        let mut astra_map = HashMap::new();
        astra_map.insert("uid".to_owned(), OwnedValue::from(1000u32));
        let identities = vec![
            ("unix-user".to_owned(), root_map),
            ("unix-user".to_owned(), astra_map),
        ];

        assert_eq!(
            select_identity_username(&identities, Some("astra"), passwd),
            Some("astra".to_owned())
        );
        assert_eq!(
            select_identity_username(&identities, Some("other"), passwd),
            Some("root".to_owned())
        );
    }

    #[test]
    fn parses_polkit_helper_protocol_lines() {
        assert_eq!(
            parse_helper_line("PAM_PROMPT_ECHO_OFF Password: "),
            HelperLine::PromptEchoOff
        );
        assert_eq!(
            parse_helper_line("PAM_ERROR_MSG Incorrect password"),
            HelperLine::ErrorMsg("Incorrect password".to_owned())
        );
        assert_eq!(parse_helper_line("SUCCESS"), HelperLine::Success);
        assert_eq!(parse_helper_line("FAILURE"), HelperLine::Failure);
    }

    #[test]
    fn renders_polkit_prompt_across_themes_and_locales() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let appearance = Appearance {
                mode,
                ..Appearance::default()
            };
            for locale in ["en", "uk", "ru"] {
                let (tx, _rx) = channel::channel();
                let mut app = PolkitPromptApp::new(
                    PolkitPromptRequest {
                        username: "astra".to_owned(),
                        action_id: "org.archlinux.pkexec.pacman".to_owned(),
                        message: "Authentication is required to update system packages".to_owned(),
                        cookie: "test-cookie".to_owned(),
                    },
                    appearance,
                    locale,
                    tx,
                );
                app.error = Some(app.messages.get("shell-polkit-failed"));
                let surface = render_offscreen(1280, 800, 1, |c| app.draw(c)).unwrap();
                assert_eq!(surface.width, 1280);
                assert_eq!(surface.height, 800);
            }
        }
    }
}
