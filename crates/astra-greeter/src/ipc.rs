use std::{
    collections::BTreeMap,
    fmt::Write as _,
    io::{Read, Write},
    os::unix::net::UnixStream,
};

const MAX_IPC_FRAME_BYTES: usize = 64 * 1024;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Request {
    CreateSession { username: String },
    PostAuthMessageResponse { response: Option<String> },
    StartSession { cmd: Vec<String>, env: Vec<String> },
    CancelSession,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthMessageType {
    Visible,
    Secret,
    Info,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ErrorType {
    AuthError,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Response {
    Success,
    Error {
        error_type: ErrorType,
        description: String,
    },
    AuthMessage {
        auth_message_type: AuthMessageType,
        auth_message: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AuthOutcome {
    Started,
    AuthFailed(String),
    ServiceError(String),
}

pub trait GreetdTransport {
    fn round_trip(&mut self, request: &Request) -> Result<Response, String>;
}

const GREETD_IO_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(30);
const MAX_AUTH_STEPS: usize = 16;

fn zeroize_string(s: &mut String) {
    // SAFETY: zero bytes preserve valid UTF-8 and `clear()` immediately resets len to 0.
    unsafe {
        for byte in s.as_bytes_mut() {
            std::ptr::write_volatile(byte, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    s.clear();
}

pub struct UnixGreetdTransport {
    stream: UnixStream,
}

impl UnixGreetdTransport {
    pub fn connect_from_env() -> Result<Self, String> {
        let sock = std::env::var("GREETD_SOCK")
            .ok()
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "GREETD_SOCK is not set".to_owned())?;
        let stream = UnixStream::connect(&sock)
            .map_err(|err| format!("failed to connect to {sock}: {err}"))?;
        let _ = stream.set_read_timeout(Some(GREETD_IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(GREETD_IO_TIMEOUT));
        Ok(Self { stream })
    }
}

impl GreetdTransport for UnixGreetdTransport {
    fn round_trip(&mut self, request: &Request) -> Result<Response, String> {
        let mut payload = encode_request(request);
        let write_result = (|| -> Result<(), String> {
            let bytes = payload.as_bytes();
            let len = u32::try_from(bytes.len()).map_err(|_| "IPC payload too large".to_owned())?;
            self.stream
                .write_all(&len.to_le_bytes())
                .and_then(|()| self.stream.write_all(bytes))
                .map_err(|err| format!("greetd write failed: {err}"))
        })();
        zeroize_string(&mut payload);
        write_result?;

        let mut header = [0u8; 4];
        self.stream
            .read_exact(&mut header)
            .map_err(|err| format!("greetd read length failed: {err}"))?;
        let resp_len = u32::from_le_bytes(header) as usize;
        if resp_len == 0 || resp_len > MAX_IPC_FRAME_BYTES {
            return Err(format!("invalid greetd IPC frame size: {resp_len}"));
        }
        let mut buf = vec![0u8; resp_len];
        self.stream
            .read_exact(&mut buf)
            .map_err(|err| format!("greetd read payload failed: {err}"))?;
        let text =
            std::str::from_utf8(&buf).map_err(|err| format!("invalid UTF-8 from greetd: {err}"))?;
        decode_response(text)
    }
}

pub fn authenticate_and_start<T: GreetdTransport>(
    transport: &mut T,
    username: &str,
    password: &str,
    cmd: &[String],
    env: &[String],
) -> AuthOutcome {
    let mut next = match transport.round_trip(&Request::CreateSession {
        username: username.to_owned(),
    }) {
        Ok(resp) => resp,
        Err(err) => return AuthOutcome::ServiceError(err),
    };

    let mut sent_secret = false;
    let mut steps = 0usize;
    loop {
        steps += 1;
        if steps > MAX_AUTH_STEPS {
            let _ = transport.round_trip(&Request::CancelSession);
            return AuthOutcome::ServiceError("too many authentication prompts".to_owned());
        }
        match next {
            Response::Success => break,
            Response::Error {
                error_type,
                description,
            } => {
                let _ = transport.round_trip(&Request::CancelSession);
                return match error_type {
                    ErrorType::AuthError => AuthOutcome::AuthFailed(description),
                    ErrorType::Other => AuthOutcome::ServiceError(description),
                };
            }
            Response::AuthMessage {
                auth_message_type,
                auth_message: _,
            } => {
                let reply = match auth_message_type {
                    AuthMessageType::Secret | AuthMessageType::Visible => {
                        if sent_secret {
                            let _ = transport.round_trip(&Request::CancelSession);
                            return AuthOutcome::AuthFailed("authentication rejected".to_owned());
                        }
                        sent_secret = true;
                        Some(password.to_owned())
                    }
                    AuthMessageType::Info | AuthMessageType::Error => None,
                };
                let mut req = Request::PostAuthMessageResponse { response: reply };
                let result = transport.round_trip(&req);
                if let Request::PostAuthMessageResponse {
                    response: Some(ref mut s),
                } = req
                {
                    zeroize_string(s);
                }
                next = match result {
                    Ok(resp) => resp,
                    Err(err) => return AuthOutcome::ServiceError(err),
                };
            }
        }
    }

    match transport.round_trip(&Request::StartSession {
        cmd: cmd.to_vec(),
        env: env.to_vec(),
    }) {
        Ok(Response::Success) => AuthOutcome::Started,
        Ok(Response::Error {
            error_type: ErrorType::AuthError,
            description,
        }) => {
            let _ = transport.round_trip(&Request::CancelSession);
            AuthOutcome::AuthFailed(description)
        }
        Ok(Response::Error { description, .. }) => {
            let _ = transport.round_trip(&Request::CancelSession);
            AuthOutcome::ServiceError(description)
        }
        Ok(other) => {
            let _ = transport.round_trip(&Request::CancelSession);
            AuthOutcome::ServiceError(format!("unexpected start_session reply: {other:?}"))
        }
        Err(err) => AuthOutcome::ServiceError(err),
    }
}

pub fn encode_request(request: &Request) -> String {
    let mut out = String::new();
    match request {
        Request::CreateSession { username } => {
            let _ = write!(
                out,
                "{{\"type\":\"create_session\",\"username\":{}}}",
                json_quote(username)
            );
        }
        Request::PostAuthMessageResponse { response } => {
            out.push_str("{\"type\":\"post_auth_message_response\"");
            if let Some(val) = response {
                let _ = write!(out, ",\"response\":{}", json_quote(val));
            } else {
                out.push_str(",\"response\":null");
            }
            out.push('}');
        }
        Request::StartSession { cmd, env } => {
            out.push_str("{\"type\":\"start_session\",\"cmd\":[");
            for (idx, arg) in cmd.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&json_quote(arg));
            }
            out.push_str("],\"env\":[");
            for (idx, item) in env.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                out.push_str(&json_quote(item));
            }
            out.push_str("]}");
        }
        Request::CancelSession => out.push_str("{\"type\":\"cancel_session\"}"),
    }
    out
}

pub fn decode_response(input: &str) -> Result<Response, String> {
    let fields = parse_flat_json_object(input)?;
    let kind = fields
        .get("type")
        .and_then(|v| v.as_deref())
        .ok_or_else(|| "missing greetd response type".to_owned())?;
    match kind {
        "success" => Ok(Response::Success),
        "error" => {
            let error_type = match fields.get("error_type").and_then(|v| v.as_deref()) {
                Some("auth_error") => ErrorType::AuthError,
                _ => ErrorType::Other,
            };
            let description = fields
                .get("description")
                .and_then(|v| v.as_deref())
                .unwrap_or("unknown error")
                .to_owned();
            Ok(Response::Error {
                error_type,
                description,
            })
        }
        "auth_message" => {
            let auth_message_type = match fields.get("auth_message_type").and_then(|v| v.as_deref())
            {
                Some("visible") => AuthMessageType::Visible,
                Some("secret") => AuthMessageType::Secret,
                Some("info") => AuthMessageType::Info,
                Some("error") => AuthMessageType::Error,
                other => {
                    return Err(format!("unsupported auth_message_type: {other:?}"));
                }
            };
            let auth_message = fields
                .get("auth_message")
                .and_then(|v| v.as_deref())
                .unwrap_or("")
                .to_owned();
            Ok(Response::AuthMessage {
                auth_message_type,
                auth_message,
            })
        }
        other => Err(format!("unsupported greetd response type: {other}")),
    }
}

fn json_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn parse_flat_json_object(input: &str) -> Result<BTreeMap<String, Option<String>>, String> {
    let mut chars = input.trim().chars().peekable();
    if chars.next() != Some('{') {
        return Err("expected JSON object".to_owned());
    }
    let mut map = BTreeMap::new();
    loop {
        skip_ws(&mut chars);
        if chars.peek() == Some(&'}') {
            chars.next();
            break;
        }
        let key = parse_json_string(&mut chars)?;
        skip_ws(&mut chars);
        if chars.next() != Some(':') {
            return Err("expected ':' after JSON key".to_owned());
        }
        skip_ws(&mut chars);
        let value = match chars.peek() {
            Some('"') => Some(parse_json_string(&mut chars)?),
            Some('n') => {
                consume_literal(&mut chars, "null")?;
                None
            }
            _ => return Err("unexpected JSON value".to_owned()),
        };
        map.insert(key, value);
        skip_ws(&mut chars);
        match chars.peek() {
            Some(',') => {
                chars.next();
            }
            Some('}') => {
                chars.next();
                break;
            }
            other => return Err(format!("expected ',' or '}}', found {other:?}")),
        }
    }
    Ok(map)
}

fn skip_ws<I: Iterator<Item = char>>(chars: &mut std::iter::Peekable<I>) {
    while chars.peek().is_some_and(|c| c.is_ascii_whitespace()) {
        chars.next();
    }
}

fn consume_literal<I: Iterator<Item = char>>(
    chars: &mut std::iter::Peekable<I>,
    expected: &str,
) -> Result<(), String> {
    for want in expected.chars() {
        if chars.next() != Some(want) {
            return Err(format!("expected {expected}"));
        }
    }
    Ok(())
}

fn parse_json_string<I: Iterator<Item = char>>(
    chars: &mut std::iter::Peekable<I>,
) -> Result<String, String> {
    if chars.next() != Some('"') {
        return Err("expected JSON string".to_owned());
    }
    let mut out = String::new();
    while let Some(ch) = chars.next() {
        match ch {
            '"' => return Ok(out),
            '\\' => match chars.next() {
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some('/') => out.push('/'),
                Some('b') => out.push('\u{0008}'),
                Some('f') => out.push('\u{000c}'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('t') => out.push('\t'),
                Some('u') => {
                    let mut hex = String::with_capacity(4);
                    for _ in 0..4 {
                        hex.push(
                            chars
                                .next()
                                .ok_or_else(|| "truncated \\u escape".to_owned())?,
                        );
                    }
                    let code = u32::from_str_radix(&hex, 16)
                        .map_err(|_| format!("invalid \\u escape: {hex}"))?;
                    if let Some(decoded) = char::from_u32(code) {
                        out.push(decoded);
                    }
                }
                other => return Err(format!("unsupported JSON escape: {other:?}")),
            },
            c => out.push(c),
        }
    }
    Err("unterminated JSON string".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;

    struct MockTransport {
        sent: Vec<Request>,
        replies: VecDeque<Response>,
    }

    impl GreetdTransport for MockTransport {
        fn round_trip(&mut self, request: &Request) -> Result<Response, String> {
            self.sent.push(request.clone());
            self.replies
                .pop_front()
                .ok_or_else(|| "unexpected extra IPC request".to_owned())
        }
    }

    #[test]
    fn encodes_requests_and_escapes_special_characters() {
        let req = Request::PostAuthMessageResponse {
            response: Some("pa\"ss\\w\n".to_owned()),
        };
        assert_eq!(
            encode_request(&req),
            r#"{"type":"post_auth_message_response","response":"pa\"ss\\w\n"}"#
        );
        let start = Request::StartSession {
            cmd: vec!["/usr/bin/astra-session".to_owned()],
            env: vec!["LANG=uk_UA.UTF-8".to_owned()],
        };
        assert_eq!(
            encode_request(&start),
            r#"{"type":"start_session","cmd":["/usr/bin/astra-session"],"env":["LANG=uk_UA.UTF-8"]}"#
        );
    }

    #[test]
    fn decodes_all_greetd_response_variants() {
        assert_eq!(
            decode_response(r#"{"type":"success"}"#).unwrap(),
            Response::Success
        );
        assert_eq!(
            decode_response(
                r#"{"type":"auth_message","auth_message_type":"secret","auth_message":"Password: "}"#
            )
            .unwrap(),
            Response::AuthMessage {
                auth_message_type: AuthMessageType::Secret,
                auth_message: "Password: ".to_owned(),
            }
        );
        assert_eq!(
            decode_response(
                r#"{"type":"error","error_type":"auth_error","description":"pam failed"}"#
            )
            .unwrap(),
            Response::Error {
                error_type: ErrorType::AuthError,
                description: "pam failed".to_owned(),
            }
        );
    }

    #[test]
    fn authenticates_and_starts_session_on_valid_password() {
        let mut mock = MockTransport {
            sent: Vec::new(),
            replies: VecDeque::from([
                Response::AuthMessage {
                    auth_message_type: AuthMessageType::Secret,
                    auth_message: "Password:".to_owned(),
                },
                Response::Success,
                Response::Success,
            ]),
        };
        let outcome = authenticate_and_start(
            &mut mock,
            "danylo",
            "AstraPass42",
            &["/usr/bin/astra-session".to_owned()],
            &[],
        );
        assert_eq!(outcome, AuthOutcome::Started);
        assert_eq!(mock.sent.len(), 3);
        assert!(matches!(mock.sent[0], Request::CreateSession { .. }));
        assert!(matches!(
            mock.sent[1],
            Request::PostAuthMessageResponse { .. }
        ));
        assert!(matches!(mock.sent[2], Request::StartSession { .. }));
    }

    #[test]
    fn cancels_session_and_reports_auth_failed_on_wrong_password() {
        let mut mock = MockTransport {
            sent: Vec::new(),
            replies: VecDeque::from([
                Response::AuthMessage {
                    auth_message_type: AuthMessageType::Secret,
                    auth_message: "Password:".to_owned(),
                },
                Response::Error {
                    error_type: ErrorType::AuthError,
                    description: "Authentication failure".to_owned(),
                },
                Response::Success,
            ]),
        };
        let outcome = authenticate_and_start(
            &mut mock,
            "danylo",
            "Wrong",
            &["/usr/bin/astra-session".to_owned()],
            &[],
        );
        assert_eq!(
            outcome,
            AuthOutcome::AuthFailed("Authentication failure".to_owned())
        );
        assert!(matches!(mock.sent.last(), Some(Request::CancelSession)));
    }
}
