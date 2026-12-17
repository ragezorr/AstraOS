use std::{
    env, fs,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::Duration,
};

use astra_i18n::Messages;
use astra_ui::{AppBadgeKind, AppIconImage, UiIcon, load_desktop_icon};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkSummary {
    pub available: bool,
    pub connected: bool,
    pub wifi_enabled: bool,
    pub wifi_connected: bool,
    pub wifi_signal: Option<u8>,
    pub wifi_ssid: Option<String>,
    pub wired_connected: bool,
    pub wired_name: Option<String>,
    pub label: String,
}

impl NetworkSummary {
    pub fn wifi_icon(&self) -> UiIcon {
        if !self.wifi_enabled {
            return UiIcon::WifiOff;
        }
        if !self.wifi_connected {
            return UiIcon::WifiSignal(0);
        }
        let bars = match self.wifi_signal.unwrap_or(100) {
            67..=u8::MAX => 3,
            34..=66 => 2,
            _ => 1,
        };
        UiIcon::WifiSignal(bars)
    }

    pub fn panel_icon(&self) -> UiIcon {
        if self.wired_connected && !self.wifi_connected {
            UiIcon::Ethernet
        } else {
            self.wifi_icon()
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub secured: bool,
    pub active: bool,
    pub known: bool,
}

impl WifiNetwork {
    pub fn signal_icon(&self) -> UiIcon {
        let bars = match self.signal {
            67..=u8::MAX => 3,
            34..=66 => 2,
            _ => 1,
        };
        UiIcon::WifiSignal(bars)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioSink {
    pub id: u32,
    pub name: String,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyboardLayoutOption {
    pub xkb: String,
    pub short: String,
    pub name: String,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioSummary {
    pub available: bool,
    pub volume_pct: u8,
    pub muted: bool,
}

impl Default for AudioSummary {
    fn default() -> Self {
        Self {
            available: false,
            volume_pct: 65,
            muted: false,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AppEntry {
    pub name: String,
    pub exec: String,
    pub args: Vec<String>,
    pub badge: AppBadgeKind,
    pub icon: Option<Arc<AppIconImage>>,
    pub categories: String,
    pub keywords: String,
    pub is_native: bool,
    pub desktop_id: Option<String>,
}

impl AppEntry {
    pub fn launch(&self) {
        let args: Vec<&str> = self.args.iter().map(String::as_str).collect();
        spawn_app(&self.exec, &args);
    }
}

#[derive(Clone, Debug)]
pub struct SystemInfo {
    pub version: String,
    pub os_base: String,
    pub kernel: String,
    pub cpu: String,
    pub memory: String,
    pub desktop: String,
}

pub fn probe_system_info() -> SystemInfo {
    let kernel = fs::read_to_string("/proc/version")
        .ok()
        .and_then(|s| s.split_whitespace().nth(2).map(str::to_owned))
        .unwrap_or_else(|| "Linux".to_owned());

    let cpu = fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split_once(':'))
                .map(|(_, v)| v.trim().to_owned())
        })
        .unwrap_or_else(|| "x86_64".to_owned());

    let memory = fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("MemTotal:"))
                .and_then(|l| l.split_whitespace().nth(1))
                .and_then(|kb| kb.parse::<u64>().ok())
                .map(|kb| format!("{:.1} GiB", kb as f64 / (1024.0 * 1024.0)))
        })
        .unwrap_or_else(|| "—".to_owned());

    SystemInfo {
        version: env!("CARGO_PKG_VERSION").to_owned(),
        os_base: "Arch Linux".to_owned(),
        kernel,
        cpu,
        memory,
        desktop: "AstraOS Wayland".to_owned(),
    }
}

pub fn is_live_session() -> bool {
    if std::env::var_os("ASTRA_LIVE_SESSION").is_some() {
        return true;
    }
    fs::read_to_string("/proc/cmdline")
        .map(|s| s.contains("archisobasedir=astraos"))
        .unwrap_or(false)
}

pub fn current_username() -> String {
    if let Ok(u) = std::env::var("USER")
        && !u.trim().is_empty()
    {
        return u;
    }
    if let Ok(status) = fs::read_to_string("/proc/self/status")
        && let Some(uid_str) = status
            .lines()
            .find(|l| l.starts_with("Uid:"))
            .and_then(|l| l.split_whitespace().nth(1))
        && let Ok(passwd) = fs::read_to_string("/etc/passwd")
    {
        for line in passwd.lines() {
            let mut parts = line.split(':');
            let Some(name) = parts.next() else {
                continue;
            };
            let _ = parts.next();
            if parts.next() == Some(uid_str) {
                return name.to_owned();
            }
        }
    }
    "user".to_owned()
}

pub fn send_ctl(command: &str) -> bool {
    if command.bytes().any(|b| matches!(b, b'\n' | b'\r' | 0)) {
        return false;
    }
    let Some(path) = std::env::var_os("ASTRA_COMPOSITOR_CTL") else {
        return false;
    };
    let Ok(mut stream) = UnixStream::connect(path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    writeln!(stream, "{command}").is_ok()
}

pub fn query_ctl(command: &str) -> Option<String> {
    query_ctl_timeout(command, Duration::from_millis(250))
}

pub fn query_ctl_timeout(command: &str, timeout: Duration) -> Option<String> {
    if command.bytes().any(|b| matches!(b, b'\n' | b'\r' | 0)) {
        return None;
    }
    let path = std::env::var_os("ASTRA_COMPOSITOR_CTL")?;
    let mut stream = UnixStream::connect(path).ok()?;
    let _ = stream.set_write_timeout(Some(timeout));
    let _ = stream.set_read_timeout(Some(timeout));
    writeln!(stream, "{command}").ok()?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut out = String::new();
    stream.read_to_string(&mut out).ok()?;
    Some(out)
}

pub fn connect_panel_watch() -> Option<UnixStream> {
    let path = std::env::var_os("ASTRA_COMPOSITOR_CTL")?;
    let mut stream = UnixStream::connect(path).ok()?;
    stream.write_all(b"watch-panel\n").ok()?;
    Some(stream)
}

pub fn spawn_app(program: &str, args: &[&str]) {
    let has_ipc_delim = |s: &str| s.bytes().any(|b| matches!(b, b'\t' | b'\n' | b'\r' | 0));
    if std::env::var_os("ASTRA_COMPOSITOR_CTL").is_some()
        && !has_ipc_delim(program)
        && !args.iter().any(|a| has_ipc_delim(a))
    {
        let mut cmd = format!("spawn\t{program}");
        for a in args {
            cmd.push('\t');
            cmd.push_str(a);
        }
        if send_ctl(&cmd) {
            return;
        }
    }
    let _ = Command::new(program).args(args).spawn();
}

pub fn probe_xkb_short() -> String {
    let raw = query_ctl("get-active-xkb")
        .filter(|s| !s.trim().is_empty())
        .or_else(|| query_ctl("get-xkb"))
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("XKB_DEFAULT_LAYOUT").ok())
        .unwrap_or_else(|| "us".to_owned());
    let first = raw.split(',').next().unwrap_or("us").trim();
    match first {
        "ua" | "uk" => "UK".to_owned(),
        "ru" => "RU".to_owned(),
        "us" | "en" => "EN".to_owned(),
        other => other.chars().take(2).collect::<String>().to_uppercase(),
    }
}

pub fn probe_panel_clock(locale: &str) -> (String, String) {
    probe_local_clock(locale, true)
}

pub struct LocalCalendar {
    pub time: String,
    pub date: String,
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
}

impl Default for LocalCalendar {
    fn default() -> Self {
        Self {
            time: "--:--".to_owned(),
            date: String::new(),
            year: 2026,
            month: 1,
            day: 1,
            hour: 10,
            minute: 10,
        }
    }
}

pub fn probe_local_calendar(locale: &str) -> LocalCalendar {
    let Ok(output) = Command::new("date")
        .arg("+%H:%M %w %d %m %Y %H %M")
        .output()
    else {
        return LocalCalendar::default();
    };
    let raw = String::from_utf8_lossy(&output.stdout);
    let mut parts = raw.split_whitespace();
    let time = parts.next().unwrap_or("--:--").to_owned();
    let weekday = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1);
    let day = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1);
    let month = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(1);
    let year = parts
        .next()
        .and_then(|s| s.parse::<i32>().ok())
        .unwrap_or(2026);
    let hour = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(10);
    let minute = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(10);
    let date = astra_i18n::format_date_parts(locale, weekday as usize, day, month as usize);
    LocalCalendar {
        time,
        date,
        year,
        month,
        day,
        hour,
        minute,
    }
}

pub fn probe_local_clock(locale: &str, compact: bool) -> (String, String) {
    let Ok(output) = Command::new("date").arg("+%H:%M %w %d %m").output() else {
        return (
            "--:--".to_owned(),
            if compact {
                String::new()
            } else {
                "AstraOS".to_owned()
            },
        );
    };
    let raw = String::from_utf8_lossy(&output.stdout);
    let mut parts = raw.split_whitespace();
    let time = parts.next().unwrap_or("--:--").to_owned();
    let date = (|| {
        let weekday = parts.next()?.parse().ok()?;
        let day = parts.next()?.parse().ok()?;
        let month = parts.next()?.parse().ok()?;
        Some(if compact {
            astra_i18n::format_panel_date_parts(locale, weekday, day, month)
        } else {
            astra_i18n::format_date_parts(locale, weekday, day, month)
        })
    })();
    (
        time,
        date.unwrap_or_else(|| {
            if compact {
                String::new()
            } else {
                "AstraOS".to_owned()
            }
        }),
    )
}

pub fn parse_wired_connection(device_status: &str) -> Option<String> {
    for line in device_status.lines() {
        let Some((kind, rest)) = line.split_once(':') else {
            continue;
        };
        let Some((state, connection)) = rest.split_once(':') else {
            continue;
        };
        let kind = kind.trim();
        let state = state.trim();
        if matches!(kind, "ethernet" | "802-3-ethernet")
            && (state == "connected" || state.starts_with("connected "))
        {
            let name = connection.trim();
            return Some(if name.is_empty() || name == "--" {
                "Ethernet".to_owned()
            } else {
                name.to_owned()
            });
        }
    }
    None
}

pub fn probe_network() -> NetworkSummary {
    let radio_out = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(["-t", "-f", "WIFI", "radio"])
        .output();
    let Ok(out) = radio_out else {
        return NetworkSummary::default();
    };
    if !out.status.success() {
        return NetworkSummary::default();
    }
    let wifi_enabled = String::from_utf8_lossy(&out.stdout)
        .trim()
        .eq_ignore_ascii_case("enabled");

    let (wifi_ssid, wifi_signal) = if wifi_enabled {
        active_wifi_details().unwrap_or((None, None))
    } else {
        (None, None)
    };
    let wifi_connected = wifi_ssid.is_some();
    let wired_name = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(["-t", "-e", "no", "-f", "TYPE,STATE,CONNECTION", "device", "status"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_wired_connection(&String::from_utf8_lossy(&o.stdout)));
    let wired_connected = wired_name.is_some();

    NetworkSummary {
        available: true,
        connected: wifi_connected || wired_connected,
        wifi_enabled,
        wifi_connected,
        wifi_signal,
        wifi_ssid,
        wired_connected,
        wired_name,
        label: String::new(),
    }
}

pub fn set_wifi_enabled(enable: bool) -> bool {
    let ok = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(["radio", "wifi", if enable { "on" } else { "off" }])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        send_ctl("panel-refresh");
    }
    ok
}

pub(crate) fn active_wifi_details() -> Option<(Option<String>, Option<u8>)> {
    let out = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args([
            "-t",
            "-e",
            "no",
            "-f",
            "IN-USE,SSID,SIGNAL",
            "device",
            "wifi",
            "list",
            "--rescan",
            "no",
        ])
        .output()
        .ok()
        .filter(|out| out.status.success())?;
    for line in String::from_utf8_lossy(&out.stdout).lines() {
        let Some(rest) = line.strip_prefix("*:") else {
            continue;
        };
        if let Some((ssid, sig)) = rest.rsplit_once(':')
            && !ssid.is_empty()
        {
            return Some((Some(ssid.to_owned()), sig.trim().parse::<u8>().ok()));
        }
    }
    None
}

pub fn parse_wifi_networks(wifi_list: &str, saved_connections: &str) -> Vec<WifiNetwork> {
    let mut known_names = std::collections::HashSet::new();
    for line in saved_connections.lines() {
        // NetworkManager can leave a profile behind after an unsuccessful first join.
        if let Some((timestamp, rest)) = line.split_once(':')
            && timestamp.parse::<u64>().is_ok_and(|t| t > 0)
            && let Some((name, kind)) = rest.rsplit_once(':')
            && kind.trim() == "802-11-wireless"
            && !name.trim().is_empty()
        {
            known_names.insert(name.to_owned());
        }
    }

    let mut by_ssid: std::collections::HashMap<String, WifiNetwork> =
        std::collections::HashMap::new();
    for line in wifi_list.lines() {
        let Some((in_use, rest)) = line.split_once(':') else {
            continue;
        };
        let Some((ssid_and_sig, security)) = rest.rsplit_once(':') else {
            continue;
        };
        let Some((ssid, signal_str)) = ssid_and_sig.rsplit_once(':') else {
            continue;
        };
        if ssid.is_empty() || ssid == "--" {
            continue;
        }
        let active = in_use.trim() == "*";
        let signal = signal_str.trim().parse::<u8>().unwrap_or(0).min(100);
        let sec = security.trim();
        let secured = !matches!(sec, "" | "--" | "OWE" | "OWE-TM");
        let known = active || known_names.contains(ssid);

        by_ssid
            .entry(ssid.to_owned())
            .and_modify(|existing| {
                existing.active |= active;
                existing.known |= known;
                existing.secured |= secured;
                existing.signal = existing.signal.max(signal);
            })
            .or_insert(WifiNetwork {
                ssid: ssid.to_owned(),
                signal,
                secured,
                active,
                known,
            });
    }

    let mut list: Vec<WifiNetwork> = by_ssid.into_values().collect();
    list.sort_by(|a, b| {
        b.active
            .cmp(&a.active)
            .then(b.known.cmp(&a.known))
            .then(b.signal.cmp(&a.signal))
            .then_with(|| a.ssid.cmp(&b.ssid))
    });
    list
}

pub fn probe_wifi_networks(rescan: bool) -> Vec<WifiNetwork> {
    let mut args = vec![
        "-t",
        "-e",
        "no",
        "-f",
        "IN-USE,SSID,SIGNAL,SECURITY",
        "device",
        "wifi",
        "list",
    ];
    if !rescan {
        args.extend(["--rescan", "no"]);
    }
    let list_out = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(args)
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    let saved_out = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args([
            "-t",
            "-e",
            "no",
            "-f",
            "TIMESTAMP,NAME,TYPE",
            "connection",
            "show",
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).into_owned())
        .unwrap_or_default();
    parse_wifi_networks(&list_out, &saved_out)
}

mod wifi;
pub(crate) use wifi::WifiError;

pub fn connect_wifi_network(ssid: &str, password: Option<&str>) -> Result<(), WifiError> {
    wifi::connect(ssid, password)?;
    send_ctl("panel-refresh");
    Ok(())
}

pub fn parse_wpctl_volume(output: &str) -> Option<(u8, bool)> {
    // Expected: "Volume: 0.65" or "Volume: 0.65 [MUTED]"
    let muted = output.contains("[MUTED]");
    let num_str = output.split_whitespace().nth(1)?;
    let val: f32 = num_str.parse().ok()?;
    let pct = (val * 100.0).round().clamp(0.0, 100.0) as u8;
    Some((pct, muted))
}

fn parse_wpctl_section(output: &str, header: &str) -> Vec<AudioSink> {
    let mut in_audio = false;
    let mut in_target = false;
    let mut items = Vec::new();
    for raw in output.lines() {
        let trimmed = raw.trim();
        if trimmed == "Audio" {
            in_audio = true;
            in_target = false;
            continue;
        }
        if !in_audio {
            continue;
        }
        if trimmed == "Video" || trimmed == "Settings" {
            break;
        }
        let clean = trimmed.trim_start_matches(['│', '├', '└', '─', ' ']).trim();
        if clean == header {
            in_target = true;
            continue;
        }
        if in_target && clean.ends_with(':') {
            break;
        }
        if !in_target || clean.is_empty() {
            continue;
        }
        let (active, rest) = if let Some(after) = clean.strip_prefix('*') {
            (true, after.trim())
        } else {
            (false, clean)
        };
        let Some((id_str, tail)) = rest.split_once('.') else {
            continue;
        };
        let Ok(id) = id_str.trim().parse::<u32>() else {
            continue;
        };
        let name = tail.split("[vol:").next().unwrap_or(tail).trim().to_owned();
        if !name.is_empty() {
            items.push(AudioSink { id, name, active });
        }
    }
    items
}

pub fn parse_wpctl_sinks(output: &str) -> Vec<AudioSink> {
    parse_wpctl_section(output, "Sinks:")
}

pub fn parse_wpctl_sources(output: &str) -> Vec<AudioSink> {
    parse_wpctl_section(output, "Sources:")
}

pub fn probe_audio_sinks() -> Vec<AudioSink> {
    Command::new("wpctl")
        .arg("status")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_wpctl_sinks(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

pub fn probe_audio_sources() -> Vec<AudioSink> {
    Command::new("wpctl")
        .arg("status")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_wpctl_sources(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default()
}

pub fn probe_mic_audio() -> AudioSummary {
    let Ok(out) = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SOURCE@"])
        .output()
    else {
        return AudioSummary::default();
    };
    if !out.status.success() {
        return AudioSummary::default();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    match parse_wpctl_volume(&text) {
        Some((volume_pct, muted)) => AudioSummary {
            available: true,
            volume_pct,
            muted,
        },
        None => AudioSummary::default(),
    }
}

pub fn set_mic_mute(mute: bool) -> bool {
    let ok = Command::new("wpctl")
        .args([
            "set-mute",
            "@DEFAULT_AUDIO_SOURCE@",
            if mute { "1" } else { "0" },
        ])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        send_ctl("panel-refresh");
    }
    ok
}

pub fn set_default_audio_sink(id: u32) -> bool {
    let ok = Command::new("wpctl")
        .args(["set-default", &id.to_string()])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        send_ctl("panel-refresh");
    }
    ok
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DeviceUsage {
    pub camera: bool,
    pub microphone: bool,
}

pub fn parse_wpctl_device_usage(output: &str) -> DeviceUsage {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Domain {
        None,
        Audio,
        Video,
    }
    let mut domain = Domain::None;
    let mut in_streams = false;
    let mut usage = DeviceUsage::default();
    for raw in output.lines() {
        let trimmed = raw.trim();
        if trimmed == "Audio" {
            domain = Domain::Audio;
            in_streams = false;
            continue;
        }
        if trimmed == "Video" {
            domain = Domain::Video;
            in_streams = false;
            continue;
        }
        if trimmed == "Settings" {
            domain = Domain::None;
            in_streams = false;
            continue;
        }
        if trimmed.contains("Streams:") {
            in_streams = true;
            continue;
        }
        if trimmed.contains("Devices:") || trimmed.contains("Sinks:") || trimmed.contains("Sources:")
        {
            in_streams = false;
            continue;
        }
        if in_streams && trimmed.contains("[active]") {
            match domain {
                Domain::Audio if trimmed.contains('<') || trimmed.contains("capture") => {
                    usage.microphone = true;
                }
                Domain::Video => {
                    usage.camera = true;
                }
                _ => {}
            }
        }
    }
    usage
}

pub fn probe_device_usage() -> DeviceUsage {
    let Ok(out) = Command::new("wpctl").arg("status").output() else {
        return DeviceUsage::default();
    };
    if !out.status.success() {
        return DeviceUsage::default();
    }
    parse_wpctl_device_usage(&String::from_utf8_lossy(&out.stdout))
}

pub fn probe_audio() -> AudioSummary {
    let Ok(out) = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .output()
    else {
        return AudioSummary::default();
    };
    if !out.status.success() {
        return AudioSummary::default();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    match parse_wpctl_volume(&text) {
        Some((volume_pct, muted)) => AudioSummary {
            available: true,
            volume_pct,
            muted,
        },
        None => AudioSummary::default(),
    }
}

pub fn set_audio_volume(pct: u8) -> bool {
    let fraction = f32::from(pct.min(100)) / 100.0;
    change_audio_volume(&format!("{fraction:.2}"))
}

fn change_audio_volume(value: &str) -> bool {
    let ok = Command::new("wpctl")
        .args([
            "set-volume",
            "--limit",
            "1.0",
            "@DEFAULT_AUDIO_SINK@",
            value,
        ])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        send_ctl("panel-refresh");
    }
    ok
}

pub fn apply_hardware_key(action: &str) -> bool {
    match action {
        "volume-up" => change_audio_volume("5%+"),
        "volume-down" => change_audio_volume("5%-"),
        "volume-mute" => toggle_audio_mute(),
        "brightness-up" => probe_backlight().is_some_and(|pct| set_backlight_pct(pct + 5)),
        "brightness-down" => {
            probe_backlight().is_some_and(|pct| set_backlight_pct(pct.saturating_sub(5)))
        }
        _ => false,
    }
}

pub fn toggle_audio_mute() -> bool {
    let ok = Command::new("wpctl")
        .args(["set-mute", "@DEFAULT_AUDIO_SINK@", "toggle"])
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    if ok {
        send_ctl("panel-refresh");
    }
    ok
}

mod bluetooth;
pub use bluetooth::{
    BluetoothDevice, BluetoothSummary, connect_bluetooth_device, disconnect_bluetooth_device,
    probe_bluetooth, probe_bluetooth_devices, set_bluetooth_enabled,
};

pub fn probe_backlight() -> Option<u8> {
    probe_backlight_in(Path::new("/sys/class/backlight"))
}

pub fn set_backlight_pct(pct: u8) -> bool {
    set_backlight_pct_in(
        Path::new("/sys/class/backlight"),
        pct,
        set_backlight_via_logind,
    )
}

fn backlight_entries(dir: &Path) -> Vec<PathBuf> {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut entries: Vec<PathBuf> = read_dir
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| path.join("max_brightness").is_file())
        .collect();
    entries.sort_by_key(|path| {
        let rank = match fs::read_to_string(path.join("type"))
            .unwrap_or_default()
            .trim()
        {
            "raw" => 0u8,
            "platform" => 1,
            "firmware" => 2,
            _ => 3,
        };
        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or_default()
            .to_owned();
        (rank, name)
    });
    entries
}

fn probe_backlight_in(dir: &Path) -> Option<u8> {
    for p in backlight_entries(dir) {
        let Some(cur) = fs::read_to_string(p.join("brightness"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
        else {
            continue;
        };
        let Some(max) = fs::read_to_string(p.join("max_brightness"))
            .ok()
            .and_then(|s| s.trim().parse::<u64>().ok())
            .filter(|&m| m > 0)
        else {
            continue;
        };
        return Some(((cur * 100 + max / 2) / max).min(100) as u8);
    }
    None
}

fn set_backlight_pct_in(
    dir: &Path,
    pct: u8,
    mut logind_fallback: impl FnMut(&str, u32) -> bool,
) -> bool {
    let clamped = u64::from(pct.clamp(5, 100));
    for p in backlight_entries(dir) {
        let Ok(max_s) = fs::read_to_string(p.join("max_brightness")) else {
            continue;
        };
        let Ok(max) = max_s.trim().parse::<u64>() else {
            continue;
        };
        if max == 0 {
            continue;
        }
        let target = (max * clamped / 100).max(1).min(max);
        if fs::write(p.join("brightness"), target.to_string()).is_ok() {
            return true;
        }
        if let Some(name) = p.file_name().and_then(|n| n.to_str())
            && let Ok(target_u32) = u32::try_from(target)
            && logind_fallback(name, target_u32)
        {
            return true;
        }
    }
    false
}

fn set_backlight_via_logind(name: &str, brightness: u32) -> bool {
    let Ok(conn) = zbus::blocking::Connection::system() else {
        return false;
    };
    let session_path = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .ok()
    .and_then(|mgr| {
        mgr.call::<_, _, zbus::zvariant::OwnedObjectPath>("GetSessionByPID", &(std::process::id(),))
            .ok()
    })
    .unwrap_or_else(|| {
        zbus::zvariant::OwnedObjectPath::try_from("/org/freedesktop/login1/session/auto")
            .expect("valid static logind session path")
    });
    let Ok(session) = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.login1",
        session_path,
        "org.freedesktop.login1.Session",
    ) else {
        return false;
    };
    session
        .call::<_, _, ()>("SetBrightness", &("backlight", name, brightness))
        .is_ok()
}

pub fn probe_low_power() -> Option<bool> {
    if let Some(out) = Command::new("powerprofilesctl")
        .arg("get")
        .output()
        .ok()
        .filter(|o| o.status.success())
    {
        let mode = String::from_utf8_lossy(&out.stdout).trim().to_lowercase();
        if !mode.is_empty() {
            return Some(mode == "power-saver");
        }
    }
    let acpi = fs::read_to_string("/sys/firmware/acpi/platform_profile").ok()?;
    let mode = acpi.trim().to_ascii_lowercase();
    if mode.is_empty() {
        None
    } else {
        Some(mode == "low-power")
    }
}

pub fn set_low_power(enable: bool) -> bool {
    if Command::new("powerprofilesctl")
        .args(["set", if enable { "power-saver" } else { "balanced" }])
        .status()
        .is_ok_and(|s| s.success())
    {
        return true;
    }
    let target = if enable { "low-power" } else { "balanced" };
    fs::write("/sys/firmware/acpi/platform_profile", target).is_ok()
}

pub fn acquire_lid_inhibitor() -> Option<zbus::zvariant::OwnedFd> {
    let conn = zbus::blocking::Connection::system().ok()?;
    let proxy = zbus::blocking::Proxy::new(
        &conn,
        "org.freedesktop.login1",
        "/org/freedesktop/login1",
        "org.freedesktop.login1.Manager",
    )
    .ok()?;
    proxy
        .call::<_, _, zbus::zvariant::OwnedFd>(
            "Inhibit",
            &(
                "handle-lid-switch",
                "AstraOS",
                "Managed by AstraOS power settings",
                "block",
            ),
        )
        .ok()
}

pub fn layout_short_and_name(code: &str) -> (String, String) {
    match code.trim().to_ascii_lowercase().as_str() {
        "us" | "en" => ("EN".to_owned(), "English (US)".to_owned()),
        "ua" | "uk" => ("UK".to_owned(), "Українська".to_owned()),
        "ru" => ("RU".to_owned(), "Русский".to_owned()),
        other => {
            let short = other.chars().take(2).collect::<String>().to_uppercase();
            (short.clone(), short)
        }
    }
}

pub fn probe_keyboard_layouts() -> Vec<KeyboardLayoutOption> {
    let configured = query_ctl("get-xkb")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .or_else(|| env::var("XKB_DEFAULT_LAYOUT").ok())
        .unwrap_or_else(|| "us,ua,ru".to_owned());
    let active_raw = query_ctl("get-active-xkb")
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| configured.split(',').next().unwrap_or("us").to_owned());

    let mut codes: Vec<String> = configured
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect();
    if codes.len() < 2 {
        for fallback in ["us", "ua", "ru"] {
            if !codes.iter().any(|c| c == fallback) {
                codes.push(fallback.to_owned());
            }
        }
    }
    codes
        .into_iter()
        .map(|xkb| {
            let (short, name) = layout_short_and_name(&xkb);
            let active = xkb.eq_ignore_ascii_case(&active_raw);
            KeyboardLayoutOption {
                xkb,
                short,
                name,
                active,
            }
        })
        .collect()
}

pub fn select_keyboard_layout(xkb: &str) -> bool {
    send_ctl(&format!("set-xkb-active {xkb}"))
}

pub fn power_action(action: &str) {
    match action {
        "logout" => {
            send_ctl("logout");
        }
        "suspend" => {
            let _ = Command::new("systemctl").arg("suspend").spawn();
        }
        "reboot" => {
            let _ = Command::new("systemctl").arg("reboot").spawn();
        }
        "poweroff" => {
            let _ = Command::new("systemctl").arg("poweroff").spawn();
        }
        _ => {}
    }
}

/// Verifies the logged-in user's password via PAM helper `/usr/bin/unix_chkpwd`
/// without placing the password in argv or logs.
pub fn verify_user_password(username: &str, password: &str, mock: Option<&str>) -> bool {
    if let Some(expected) = mock {
        return password == expected;
    }
    let helper = Path::new("/usr/bin/unix_chkpwd");
    if !helper.exists() {
        return false;
    }
    let Ok(mut child) = Command::new(helper)
        .args([username, "nullok"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(password.as_bytes());
        let _ = stdin.write_all(&[0]);
    }
    child.wait().map(|s| s.success()).unwrap_or(false)
}

fn parse_exec_line(raw: &str) -> Option<(String, Vec<String>)> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in raw.trim().chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if ch == '\\' && quote != Some('\'') {
            escaped = true;
            continue;
        }
        match quote {
            Some(q) if ch == q => quote = None,
            Some(_) => cur.push(ch),
            None if ch == '"' || ch == '\'' => quote = Some(ch),
            None if ch.is_whitespace() => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            None => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    let mut iter = tokens.into_iter();
    let exec = iter.next()?;
    let mut args: Vec<String> = iter
        .filter(|tok| {
            !(tok.starts_with('%')
                && tok.len() == 2
                && matches!(
                    tok.as_bytes()[1],
                    b'f' | b'F'
                        | b'u'
                        | b'U'
                        | b'i'
                        | b'c'
                        | b'k'
                        | b'd'
                        | b'D'
                        | b'n'
                        | b'N'
                        | b'v'
                        | b'm'
                ))
        })
        .collect();
    while args.last().is_some_and(|a| a == "--") {
        args.pop();
    }
    Some((exec, args))
}

fn core_astra_apps(messages: &Messages, live: bool) -> Vec<AppEntry> {
    let mut core = vec![
        AppEntry {
            name: messages.get("shell-app-files"),
            exec: "astra-files".to_owned(),
            args: Vec::new(),
            badge: AppBadgeKind::Files,
            icon: None,
            categories: "system;filemanager;".to_owned(),
            keywords: "files folder manager файли файловий менеджер файлы файловый менеджер"
                .to_owned(),
            is_native: true,
            desktop_id: None,
        },
        AppEntry {
            name: messages.get("shell-app-terminal"),
            exec: "astra-terminal".to_owned(),
            args: Vec::new(),
            badge: AppBadgeKind::Terminal,
            icon: None,
            categories: "system;terminalemulator;".to_owned(),
            keywords: "terminal console shell термінал терминал".to_owned(),
            is_native: true,
            desktop_id: None,
        },
        AppEntry {
            name: messages.get("shell-app-settings"),
            exec: "astra-settings".to_owned(),
            args: Vec::new(),
            badge: AppBadgeKind::Settings,
            icon: None,
            categories: "settings;system;".to_owned(),
            keywords: "settings wifi audio display language theme dock налаштування настройки"
                .to_owned(),
            is_native: true,
            desktop_id: None,
        },
    ];
    if live {
        core.push(AppEntry {
            name: messages.get("shell-app-installer"),
            exec: "astra-installer".to_owned(),
            args: Vec::new(),
            badge: AppBadgeKind::Installer,
            icon: None,
            categories: "system;".to_owned(),
            keywords: "install installer astraos встановити установить".to_owned(),
            is_native: true,
            desktop_id: None,
        });
    }
    core
}

fn desktop_application_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(xdg) = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
    {
        dirs.push(xdg.join("applications"));
    }
    let system = env::var_os("XDG_DATA_DIRS")
        .filter(|paths| !paths.is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".into());
    for base in env::split_paths(&system).filter(|path| path.is_absolute()) {
        let directory = base.join("applications");
        if !dirs.contains(&directory) {
            dirs.push(directory);
        }
    }
    dirs
}

fn desktop_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<_> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "desktop"))
        .collect();
    files.sort();
    files
}

pub fn valid_desktop_id(id: &str) -> bool {
    id.ends_with(".desktop")
        && !id.chars().any(char::is_control)
        && Path::new(id).file_name().is_some_and(|name| name == id)
}

pub fn desktop_app_by_id(id: &str, locale: &str) -> Option<AppEntry> {
    if !valid_desktop_id(id) {
        return None;
    }
    let path = desktop_application_dirs()
        .into_iter()
        .map(|dir| dir.join(id))
        .find(|path| path.is_file())?;
    let mut entry = parse_desktop_entry(&fs::read_to_string(&path).ok()?, locale, true)?;
    entry.desktop_id = Some(id.to_owned());
    Some(entry)
}

fn sanitize_dock_key(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.trim().chars() {
        if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_') {
            out.push(ch.to_ascii_lowercase());
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed = out.trim_matches('-');
    if trimmed.is_empty() {
        "app".to_owned()
    } else {
        trimmed.to_owned()
    }
}

pub fn app_dock_pin(app: &AppEntry) -> Option<(String, String)> {
    if app.is_native {
        return None;
    }
    let desktop_id = app.desktop_id.as_ref()?.clone();
    if !valid_desktop_id(&desktop_id) {
        return None;
    }
    let stem = desktop_id.strip_suffix(".desktop").unwrap_or(&desktop_id);
    let key = sanitize_dock_key(stem);
    if crate::dock::is_builtin(&key) {
        return None;
    }
    Some((key, desktop_id))
}

pub fn dock_desktop_id(key: &str, locale: &str) -> Option<String> {
    let mut seen = std::collections::HashSet::new();
    let mut fallback = None;
    for dir in desktop_application_dirs() {
        for path in desktop_files(&dir) {
            let Some(id) = path.file_name().and_then(|name| name.to_str()) else {
                continue;
            };
            if !seen.insert(id.to_owned()) {
                continue;
            }
            let exact = id
                .strip_suffix(".desktop")
                .is_some_and(|stem| stem.eq_ignore_ascii_case(key));
            if !exact && fallback.is_some() {
                continue;
            }
            let Ok(content) = fs::read_to_string(&path) else {
                continue;
            };
            if (exact || desktop_entry_matches(&content, key))
                && parse_desktop_entry(&content, locale, exact).is_some()
            {
                if exact {
                    return Some(id.to_owned());
                }
                fallback = Some(id.to_owned());
            }
        }
    }
    fallback
}

fn desktop_entry_matches(content: &str, key: &str) -> bool {
    content
        .lines()
        .map(str::trim)
        .skip_while(|line| *line != "[Desktop Entry]")
        .skip(1)
        .take_while(|line| !line.starts_with('['))
        .any(|line| {
            line.strip_prefix("StartupWMClass=")
                .is_some_and(|class| class.trim().eq_ignore_ascii_case(key))
                || line
                    .strip_prefix("Exec=")
                    .and_then(parse_exec_line)
                    .is_some_and(|(exec, _)| {
                        Path::new(&exec)
                            .file_name()
                            .and_then(|name| name.to_str())
                            .is_some_and(|name| name.eq_ignore_ascii_case(key))
                    })
        })
}

pub fn discover_apps(messages: &Messages, locale: &str, live: bool) -> Vec<AppEntry> {
    let mut apps = core_astra_apps(messages, live);
    let mut seen_bins: Vec<String> = apps
        .iter()
        .map(|a| {
            Path::new(&a.exec)
                .file_name()
                .and_then(|n| n.to_str())
                .unwrap_or(&a.exec)
                .to_lowercase()
        })
        .collect();

    let mut external = Vec::new();
    for dir in desktop_application_dirs() {
        for path in desktop_files(&dir) {
            if let Ok(text) = fs::read_to_string(&path)
                && let Some(mut app) = parse_desktop_entry(&text, locale, false)
            {
                if app.exec.contains("astra-installer") && !live {
                    continue;
                }
                let bin = Path::new(&app.exec)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&app.exec)
                    .to_lowercase();
                if seen_bins.contains(&bin) {
                    continue;
                }
                seen_bins.push(bin);
                app.desktop_id = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .filter(|id| valid_desktop_id(id))
                    .map(str::to_owned);
                external.push(app);
            }
        }
    }
    external.sort_by_key(|a| a.name.to_lowercase());
    apps.extend(external);
    apps
}

/// Resolves a running window's Wayland `app_id` (e.g. `org.example.editor`,
fn normalize_app_key(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn extract_exec_binary(exec_val: &str) -> String {
    let mut tokens = exec_val.split_whitespace();
    let Some(first) = tokens.next() else {
        return String::new();
    };
    let clean = first.trim_matches('"');
    let chosen = if Path::new(clean)
        .file_name()
        .and_then(|n| n.to_str())
        .is_some_and(|n| n == "env")
    {
        tokens
            .map(|t| t.trim_matches('"'))
            .find(|t| !t.is_empty() && !t.starts_with('-') && !t.contains('='))
            .unwrap_or(clean)
    } else {
        clean
    };
    Path::new(chosen)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(chosen)
        .to_owned()
}

/// Resolves an application identifier, display name, icon name, or path (such as `Google Chrome`,
/// `google-chrome`, `org.telegram.desktop`, `file:///...`) to its real desktop icon as `AppIconImage`.
pub fn load_app_icon_by_id(app_id: &str) -> Option<Arc<AppIconImage>> {
    let raw = app_id.trim();
    if raw.is_empty() {
        return None;
    }
    if raw.starts_with('/') || raw.starts_with("file://") {
        return load_desktop_icon(raw).map(Arc::new);
    }

    let key = raw.strip_suffix(".desktop").unwrap_or(raw);
    let key_lower = key.to_lowercase();
    let key_norm = normalize_app_key(key);

    for dir in desktop_application_dirs() {
        for path in desktop_files(&dir) {
            let stem = path
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or_default();
            let stem_matches = stem.eq_ignore_ascii_case(key)
                || (!key_norm.is_empty() && normalize_app_key(stem) == key_norm);
            let Ok(text) = fs::read_to_string(&path) else {
                continue;
            };
            let mut in_entry = false;
            let mut icon_name = String::new();
            let mut wm_class = String::new();
            let mut exec_bin = String::new();
            let mut names = Vec::new();
            for raw_line in text.lines() {
                let line = raw_line.trim();
                if line.starts_with('[') {
                    in_entry = line == "[Desktop Entry]";
                    continue;
                }
                if !in_entry {
                    continue;
                }
                if let Some(v) = line.strip_prefix("Icon=") {
                    icon_name = v.trim().to_owned();
                } else if let Some(v) = line.strip_prefix("StartupWMClass=") {
                    wm_class = v.trim().to_owned();
                } else if let Some(v) = line.strip_prefix("Exec=") {
                    exec_bin = extract_exec_binary(v);
                } else if let Some(v) = line.strip_prefix("Name=") {
                    let trimmed = v.trim();
                    if !trimmed.is_empty() {
                        names.push(trimmed.to_owned());
                    }
                } else if line.starts_with("Name[")
                    && let Some((_, v)) = line.split_once("]=")
                {
                    let trimmed = v.trim();
                    if !trimmed.is_empty() {
                        names.push(trimmed.to_owned());
                    }
                }
            }
            if icon_name.is_empty() {
                continue;
            }
            let matches_field = |field: &str| -> bool {
                !field.is_empty()
                    && (field.eq_ignore_ascii_case(key)
                        || (!key_norm.is_empty() && normalize_app_key(field) == key_norm))
            };
            let matched = stem_matches
                || matches_field(&wm_class)
                || matches_field(&exec_bin)
                || names.iter().any(|n| matches_field(n));
            if matched && let Some(img) = load_desktop_icon(&icon_name) {
                return Some(Arc::new(img));
            }
        }
    }

    let hyphenated = key_lower.replace(' ', "-");
    load_desktop_icon(key)
        .or_else(|| {
            (key_lower != key)
                .then(|| load_desktop_icon(&key_lower))
                .flatten()
        })
        .or_else(|| {
            (hyphenated != key_lower)
                .then(|| load_desktop_icon(&hyphenated))
                .flatten()
        })
        .map(Arc::new)
}

fn parse_desktop_entry(text: &str, locale: &str, include_no_display: bool) -> Option<AppEntry> {
    let lang = locale.split(['_', '-', '.']).next().unwrap_or("en");
    let localized_key = format!("Name[{lang}]=");
    let mut in_entry = false;
    let mut name_default: Option<String> = None;
    let mut name_local: Option<String> = None;
    let mut exec_parsed: Option<(String, Vec<String>)> = None;
    let mut icon_name = String::new();
    let mut categories = String::new();
    let mut keywords = String::new();
    let mut no_display = false;
    let mut is_app = true;

    for raw in text.lines() {
        let line = raw.trim();
        if line.starts_with('[') {
            in_entry = line == "[Desktop Entry]";
            continue;
        }
        if !in_entry {
            continue;
        }
        if line == "Hidden=true" {
            return None;
        } else if line == "NoDisplay=true" {
            no_display = true;
        } else if let Some(v) = line.strip_prefix("Type=") {
            is_app = v.trim() == "Application";
        } else if let Some(v) = line.strip_prefix(&localized_key) {
            name_local = Some(v.trim().to_owned());
        } else if let Some(v) = line.strip_prefix("Name=") {
            name_default = Some(v.trim().to_owned());
        } else if let Some(v) = line.strip_prefix("Exec=") {
            exec_parsed = parse_exec_line(v);
        } else if let Some(v) = line.strip_prefix("Icon=") {
            icon_name = v.trim().to_owned();
        } else if let Some(v) = line.strip_prefix("Categories=") {
            categories = v.trim().to_lowercase();
        } else if let Some(v) = line.strip_prefix("Keywords=") {
            keywords = v.trim().to_lowercase();
        }
    }
    if (no_display && !include_no_display) || !is_app {
        return None;
    }
    let name = name_local.or(name_default)?;
    let (exec, args) = exec_parsed?;
    let exe_name = Path::new(&exec)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(&exec);
    let is_native = matches!(
        exe_name,
        "astra-files" | "astra-terminal" | "astra-settings" | "astra-installer"
    );
    let badge = AppBadgeKind::from_desktop(&exec, &icon_name, &categories, &name);
    let icon = (!is_native && !icon_name.is_empty())
        .then(|| load_desktop_icon(&icon_name))
        .flatten()
        .map(Arc::new);
    Some(AppEntry {
        name,
        exec,
        args,
        badge,
        icon,
        categories,
        keywords,
        is_native,
        desktop_id: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_can_reopen_an_exact_desktop_entry_marked_no_display() {
        let entry = "[Desktop Entry]\nName=Browser\nType=Application\nNoDisplay=true\nExec=/usr/bin/browser %U\nStartupWMClass=BrowserClass\n[Desktop Action Example]\nStartupWMClass=Other\n";
        assert!(parse_desktop_entry(entry, "en", false).is_none());
        assert!(parse_desktop_entry(entry, "en", true).is_some());
        let deleted = entry.replace("NoDisplay=true", "Hidden=true");
        assert!(parse_desktop_entry(&deleted, "en", true).is_none());
        assert!(desktop_entry_matches(entry, "browserclass"));
        assert!(!desktop_entry_matches(entry, "other"));
    }

    #[test]
    fn parses_wpctl_volume_and_muted_states() {
        assert_eq!(parse_wpctl_volume("Volume: 0.65\n"), Some((65, false)));
        assert_eq!(
            parse_wpctl_volume("Volume: 0.42 [MUTED]\n"),
            Some((42, true))
        );
        assert_eq!(parse_wpctl_volume("Volume: 1.25\n"), Some((100, false)));
        assert_eq!(parse_wpctl_volume("invalid"), None);
    }

    #[test]
    fn parses_localized_desktop_entries_and_respects_no_display() {
        let desktop = "[Desktop Entry]\nType=Application\nName=Files\nName[uk]=Файли\nName[ru]=Файлы\nExec=/usr/bin/astra-files %u\nIcon=astra-files\nKeywords=folder;manager;\n";
        let uk = parse_desktop_entry(desktop, "uk_UA.UTF-8", false).unwrap();
        assert_eq!(uk.name, "Файли");
        assert_eq!(uk.exec, "/usr/bin/astra-files");
        assert_eq!(uk.badge, AppBadgeKind::Files);

        let hidden = "[Desktop Entry]\nName=Secret\nExec=/bin/true\nNoDisplay=true\n";
        assert!(parse_desktop_entry(hidden, "en", false).is_none());
    }

    #[test]
    fn verifies_mock_password_for_lock_screen_tests() {
        assert!(verify_user_password(
            "astra",
            "Astra123!",
            Some("Astra123!")
        ));
        assert!(!verify_user_password("astra", "wrong", Some("Astra123!")));
    }

    #[test]
    fn enhanced_open_does_not_ask_for_a_passphrase_or_trim_the_ssid() {
        let list = parse_wifi_networks(
            " : Cafe :62:OWE\n :Lab:2:77:WPA3",
            "1: Cafe :802-11-wireless\n0:Lab:2:802-11-wireless",
        );
        assert_eq!(list[0].ssid, " Cafe ");
        assert!(list[0].known && !list[0].secured);
        assert_eq!(list[1].ssid, "Lab:2");
        assert!(list[1].secured && !list[1].known);
    }

    #[test]
    fn parses_wifi_networks_into_known_and_other_deduplicated_by_signal() {
        let wifi = "*:Astra Home:88:WPA2\n :Astra Home:42:WPA2\n :Office 5G:71:WPA2 WPA3\n :Cafe Free:50:--\n :--:90:WPA2\n";
        let saved =
            "1:Astra Home:802-11-wireless\n2:Office 5G:802-11-wireless\n3:eth0:802-3-ethernet\n";
        let list = parse_wifi_networks(wifi, saved);
        assert_eq!(list.len(), 3);
        assert_eq!(list[0].ssid, "Astra Home");
        assert!(list[0].active && list[0].known && list[0].secured);
        assert_eq!(list[0].signal, 88);
        assert_eq!(list[1].ssid, "Office 5G");
        assert!(!list[1].active && list[1].known && list[1].secured);
        assert_eq!(list[2].ssid, "Cafe Free");
        assert!(!list[2].known && !list[2].secured);
    }

    #[test]
    fn parses_wpctl_status_sinks() {
        let status = "\
PipeWire 'pipewire-0' [1.2.0]
Audio
 ├─ Devices:
 │      44. Built-in Audio                      [alsa]
 ├─ Sinks:
 │  *   52. Built-in Audio Analog Stereo        [vol: 0.65]
 │      58. HDMI / DisplayPort Output           [vol: 1.00]
 ├─ Sources:
 │  *   60. Built-in Microphone                 [vol: 0.90]
Video
";
        let sinks = parse_wpctl_sinks(status);
        assert_eq!(sinks.len(), 2);
        assert_eq!(sinks[0].id, 52);
        assert_eq!(sinks[0].name, "Built-in Audio Analog Stereo");
        assert!(sinks[0].active);
        assert_eq!(sinks[1].id, 58);
        assert!(!sinks[1].active);

        let sources = parse_wpctl_sources(status);
        assert_eq!(sources.len(), 1);
        assert_eq!(sources[0].id, 60);
        assert_eq!(sources[0].name, "Built-in Microphone");
        assert!(sources[0].active);
    }

    #[test]
    fn parses_wpctl_device_usage_for_mic_and_camera() {
        let playback_only = "\
Audio
 ├─ Sinks:
 │  *   52. Speaker [vol: 0.65]
 └─ Streams:
        75. Music
             76. output_FL > Speaker:playback_FL [active]
Video
 └─ Streams:
";
        assert_eq!(parse_wpctl_device_usage(playback_only), DeviceUsage::default());

        let mic_and_cam = "\
Audio
 └─ Streams:
        81. Call
             82. input_FL < Built-in Mic:capture_FL [active]
Video
 └─ Streams:
        90. CameraApp
             91. input_1 < Integrated Camera:capture_1 [active]
";
        assert_eq!(
            parse_wpctl_device_usage(mic_and_cam),
            DeviceUsage {
                camera: true,
                microphone: true,
            }
        );
    }

    #[test]
    fn backlight_prefers_raw_device_and_falls_back_to_logind_when_unwritable() {
        let root = env::temp_dir().join(format!("astra-backlight-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let fw = root.join("acpi_video0");
        let raw = root.join("intel_backlight");
        fs::create_dir_all(&fw).unwrap();
        fs::create_dir_all(&raw).unwrap();

        fs::write(fw.join("type"), "firmware\n").unwrap();
        fs::write(fw.join("brightness"), "10\n").unwrap();
        fs::write(fw.join("max_brightness"), "100\n").unwrap();

        fs::write(raw.join("type"), "raw\n").unwrap();
        fs::write(raw.join("brightness"), "500\n").unwrap();
        fs::write(raw.join("max_brightness"), "1000\n").unwrap();

        assert_eq!(probe_backlight_in(&root), Some(50));

        assert!(set_backlight_pct_in(&root, 75, |_, _| panic!(
            "should write directly"
        )));
        assert_eq!(fs::read_to_string(raw.join("brightness")).unwrap(), "750");

        // Replacing the file with a directory forces fs::write to fail even when tests run as root in CI.
        fs::remove_file(raw.join("brightness")).unwrap();
        fs::create_dir(raw.join("brightness")).unwrap();

        let mut called = None;
        assert!(set_backlight_pct_in(&root, 40, |name, value| {
            called = Some((name.to_owned(), value));
            true
        }));
        assert_eq!(called, Some(("intel_backlight".to_owned(), 400)));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_wired_ethernet_for_panel_icon_when_wifi_is_off() {
        assert_eq!(
            parse_wired_connection("wifi:disconnected:--\nethernet:connected:Wired connection 1\n"),
            Some("Wired connection 1".to_owned())
        );
        assert_eq!(
            parse_wired_connection("ethernet:unavailable:--\n"),
            None
        );

        let net = NetworkSummary {
            available: true,
            connected: true,
            wifi_enabled: false,
            wifi_connected: false,
            wired_connected: true,
            wired_name: Some("Wired connection 1".to_owned()),
            ..Default::default()
        };
        assert_eq!(net.panel_icon(), UiIcon::Ethernet);
        assert_eq!(net.wifi_icon(), UiIcon::WifiOff);
    }
}
