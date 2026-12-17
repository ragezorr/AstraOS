use std::{
    fs,
    io::{Read, Write},
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionLocaleConfig {
    pub lang: String,        // e.g. "en_US.UTF-8", "uk_UA.UTF-8", "ru_RU.UTF-8"
    pub xkb_layout: String,  // e.g. "us", "us,ua", "us,ru"
    pub xkb_options: String, // e.g. "grp:alt_shift_toggle"
}

impl Default for SessionLocaleConfig {
    fn default() -> Self {
        Self {
            lang: "en_US.UTF-8".to_owned(),
            xkb_layout: "us".to_owned(),
            xkb_options: "grp:alt_shift_toggle".to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OutputInfo {
    pub name: String,
    pub resolution: String,
    pub refresh_hz: u32,
    pub scale: i32,
    pub transform: String,
    pub modes: Vec<String>,
}

impl Default for OutputInfo {
    fn default() -> Self {
        Self {
            name: "AstraOS-DRM".to_owned(),
            resolution: "1280x800".to_owned(),
            refresh_hz: 60,
            scale: 1,
            transform: "normal".to_owned(),
            modes: vec!["1280x800@60".to_owned(), "1920x1080@60".to_owned()],
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NetDevice {
    pub device: String,
    pub kind: String,
    pub state: String,
    pub connection: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WifiNetwork {
    pub active: bool,
    pub ssid: String,
    pub signal: u8,
    pub security: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetworkState {
    pub available: bool,
    pub state: String,
    pub wifi_enabled: bool,
    pub devices: Vec<NetDevice>,
    pub networks: Vec<WifiNetwork>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDevice {
    pub id: u32,
    pub name: String,
    pub active: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioState {
    pub available: bool,
    pub volume_pct: u8,
    pub muted: bool,
    pub sink_name: String,
    pub sinks: Vec<AudioDevice>,
    pub mic_available: bool,
    pub mic_volume_pct: u8,
    pub mic_muted: bool,
    pub source_name: String,
    pub sources: Vec<AudioDevice>,
}

impl Default for AudioState {
    fn default() -> Self {
        Self {
            available: false,
            volume_pct: 65,
            muted: false,
            sink_name: "Built-in Audio".to_owned(),
            sinks: Vec::new(),
            mic_available: false,
            mic_volume_pct: 80,
            mic_muted: false,
            source_name: "Built-in Microphone".to_owned(),
            sources: Vec::new(),
        }
    }
}

pub fn session_env_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .filter(|p| PathBuf::from(p).is_absolute())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("astraos/session.env"))
}

pub fn load_session_locale_from(path: &Path) -> SessionLocaleConfig {
    let mut cfg = SessionLocaleConfig {
        lang: std::env::var("LANG")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "en_US.UTF-8".to_owned()),
        xkb_layout: std::env::var("XKB_DEFAULT_LAYOUT")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "us".to_owned()),
        xkb_options: std::env::var("XKB_DEFAULT_OPTIONS")
            .ok()
            .map(|s| astra_ui::sanitize_xkb_toggle(&s).to_owned())
            .unwrap_or_else(|| "grp:alt_shift_toggle".to_owned()),
    };
    if let Ok(text) = fs::read_to_string(path) {
        for line in text.lines() {
            let t = line.trim();
            if let Some(v) = t.strip_prefix("LANG=") {
                cfg.lang = v.trim_matches('"').to_owned();
            } else if let Some(v) = t.strip_prefix("XKB_DEFAULT_LAYOUT=") {
                cfg.xkb_layout = v.trim_matches('"').to_owned();
            } else if let Some(v) = t.strip_prefix("XKB_DEFAULT_OPTIONS=") {
                cfg.xkb_options = astra_ui::sanitize_xkb_toggle(v.trim_matches('"')).to_owned();
            }
        }
    }
    cfg
}

pub fn save_session_locale_to(path: &Path, cfg: &SessionLocaleConfig) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let options = if cfg.xkb_layout.contains(',') {
        astra_ui::sanitize_xkb_toggle(&cfg.xkb_options)
    } else {
        ""
    };
    let mut content = format!(
        "LANG=\"{}\"\nXKB_DEFAULT_LAYOUT=\"{}\"\n",
        cfg.lang, cfg.xkb_layout
    );
    if !options.is_empty() {
        content.push_str(&format!("XKB_DEFAULT_OPTIONS=\"{options}\"\n"));
    }
    let tmp = path.with_extension("env.tmp");
    fs::write(&tmp, content)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn send_ctl(cmd: &str) -> bool {
    let Some(path) = std::env::var_os("ASTRA_COMPOSITOR_CTL") else {
        return false;
    };
    let Ok(mut stream) = UnixStream::connect(path) else {
        return false;
    };
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    writeln!(stream, "{cmd}").is_ok()
}

pub fn query_ctl(cmd: &str) -> Option<String> {
    let path = std::env::var_os("ASTRA_COMPOSITOR_CTL")?;
    let mut stream = UnixStream::connect(path).ok()?;
    let _ = stream.set_write_timeout(Some(Duration::from_millis(250)));
    let _ = stream.set_read_timeout(Some(Duration::from_millis(250)));
    writeln!(stream, "{cmd}").ok()?;
    let _ = stream.shutdown(std::net::Shutdown::Write);
    let mut out = String::new();
    let _ = stream.read_to_string(&mut out);
    Some(out)
}

pub fn parse_outputs_reply(reply: &str) -> Vec<OutputInfo> {
    let mut out = Vec::new();
    for line in reply.lines() {
        let parts: Vec<&str> = line.trim().split('|').collect();
        if parts.len() < 6 {
            continue;
        }
        let modes = parts[5]
            .split(',')
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        out.push(OutputInfo {
            name: parts[0].to_owned(),
            resolution: parts[1].to_owned(),
            refresh_hz: parts[2].parse().unwrap_or(60),
            scale: parts[3].parse().unwrap_or(1),
            transform: parts[4].to_owned(),
            modes,
        });
    }
    out
}

pub fn probe_output() -> OutputInfo {
    query_ctl("get-outputs")
        .map(|s| parse_outputs_reply(&s))
        .and_then(|v| v.into_iter().next())
        .unwrap_or_default()
}

pub fn parse_nmcli_devices(raw: &str) -> Vec<NetDevice> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() < 4 {
            continue;
        }
        if parts[1] == "loopback" || parts[0] == "lo" {
            continue;
        }
        out.push(NetDevice {
            device: parts[0].to_owned(),
            kind: parts[1].to_owned(),
            state: parts[2].to_owned(),
            connection: parts[3].to_owned(),
        });
    }
    out
}

#[cfg(test)]
pub fn parse_nmcli_wifi(raw: &str) -> Vec<WifiNetwork> {
    let mut out = Vec::new();
    for line in raw.lines() {
        let parts: Vec<&str> = line.split(':').collect();
        if parts.len() < 4 {
            continue;
        }
        let ssid = parts[1].trim();
        if ssid.is_empty() || out.iter().any(|n: &WifiNetwork| n.ssid == ssid) {
            continue;
        }
        out.push(WifiNetwork {
            active: parts[0].trim() == "*",
            ssid: ssid.to_owned(),
            signal: parts[2].trim().parse().unwrap_or(0),
            security: parts[3].trim().to_owned(),
        });
    }
    out
}

pub fn probe_network() -> NetworkState {
    let Ok(general) = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(["-t", "-f", "STATE", "general"])
        .output()
    else {
        return NetworkState::default();
    };
    if !general.status.success() {
        return NetworkState::default();
    }
    let state = String::from_utf8_lossy(&general.stdout).trim().to_owned();
    let wifi_enabled = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(["-t", "-f", "WIFI", "radio"])
        .output()
        .ok()
        .map(|o| {
            String::from_utf8_lossy(&o.stdout)
                .trim()
                .eq_ignore_ascii_case("enabled")
        })
        .unwrap_or(false);
    let devices = Command::new("nmcli")
        .env("LC_ALL", "C")
        .args(["-t", "-f", "DEVICE,TYPE,STATE,CONNECTION", "device"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_nmcli_devices(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();
    NetworkState {
        available: true,
        state,
        wifi_enabled,
        devices,
        networks: Vec::new(),
    }
}

pub fn set_wifi_radio(enable: bool) -> Result<(), String> {
    let out = Command::new("nmcli")
        .args(["radio", "wifi", if enable { "on" } else { "off" }])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

pub fn toggle_device_connection(device: &str, currently_connected: bool) -> Result<(), String> {
    let action = if currently_connected {
        "disconnect"
    } else {
        "connect"
    };
    let out = Command::new("nmcli")
        .args(["device", action, device])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

pub fn parse_wpctl_volume(raw: &str) -> Option<(u8, bool)> {
    let muted = raw.contains("[MUTED]");
    let val: f32 = raw.split_whitespace().nth(1)?.parse().ok()?;
    Some(((val * 100.0).round().clamp(0.0, 100.0) as u8, muted))
}

pub fn parse_wpctl_sink_name(raw: &str) -> Option<String> {
    for line in raw.lines() {
        if let Some(rest) = line.split("node.description =").nth(1) {
            let cleaned = rest.trim().trim_matches('"');
            if !cleaned.is_empty() {
                return Some(cleaned.to_owned());
            }
        }
    }
    None
}

pub fn parse_wpctl_audio_devices(raw: &str) -> (Vec<AudioDevice>, Vec<AudioDevice>) {
    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Section {
        None,
        Sinks,
        Sources,
        Other,
    }
    let mut in_audio = false;
    let mut section = Section::None;
    let mut sinks = Vec::new();
    let mut sources = Vec::new();

    for line in raw.lines() {
        let trimmed = line.trim();
        if trimmed == "Audio" {
            in_audio = true;
            section = Section::None;
            continue;
        }
        if !in_audio {
            continue;
        }
        if trimmed == "Video" || trimmed == "Settings" {
            break;
        }
        let clean = trimmed.trim_start_matches(['│', '├', '└', '─', ' ']).trim();
        if clean == "Sinks:" {
            section = Section::Sinks;
            continue;
        }
        if clean == "Sources:" {
            section = Section::Sources;
            continue;
        }
        if clean.ends_with(':') {
            section = Section::Other;
            continue;
        }
        if clean.is_empty() || !matches!(section, Section::Sinks | Section::Sources) {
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
        if name.is_empty() {
            continue;
        }
        let dev = AudioDevice { id, name, active };
        match section {
            Section::Sinks => sinks.push(dev),
            Section::Sources => sources.push(dev),
            Section::None | Section::Other => {}
        }
    }
    (sinks, sources)
}

pub fn probe_audio() -> AudioState {
    let Ok(out) = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SINK@"])
        .output()
    else {
        return AudioState::default();
    };
    if !out.status.success() {
        return AudioState::default();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let Some((volume_pct, muted)) = parse_wpctl_volume(&text) else {
        return AudioState::default();
    };
    let (sinks, sources) = Command::new("wpctl")
        .arg("status")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| parse_wpctl_audio_devices(&String::from_utf8_lossy(&o.stdout)))
        .unwrap_or_default();

    let sink_name = sinks
        .iter()
        .find(|s| s.active)
        .map(|s| s.name.clone())
        .or_else(|| {
            Command::new("wpctl")
                .args(["inspect", "@DEFAULT_AUDIO_SINK@"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| parse_wpctl_sink_name(&String::from_utf8_lossy(&o.stdout)))
        })
        .unwrap_or_else(|| "Default Audio Output".to_owned());

    let (mic_available, mic_volume_pct, mic_muted) = Command::new("wpctl")
        .args(["get-volume", "@DEFAULT_AUDIO_SOURCE@"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .and_then(|o| parse_wpctl_volume(&String::from_utf8_lossy(&o.stdout)))
        .map_or((false, 80, false), |(vol, m)| (true, vol, m));

    let source_name = sources
        .iter()
        .find(|s| s.active)
        .map(|s| s.name.clone())
        .or_else(|| {
            Command::new("wpctl")
                .args(["inspect", "@DEFAULT_AUDIO_SOURCE@"])
                .output()
                .ok()
                .filter(|o| o.status.success())
                .and_then(|o| parse_wpctl_sink_name(&String::from_utf8_lossy(&o.stdout)))
        })
        .unwrap_or_else(|| "Default Audio Input".to_owned());

    AudioState {
        available: true,
        volume_pct,
        muted,
        sink_name,
        sinks,
        mic_available,
        mic_volume_pct,
        mic_muted,
        source_name,
        sources,
    }
}

pub fn set_default_audio_device(id: u32) -> Result<(), String> {
    let out = Command::new("wpctl")
        .args(["set-default", &id.to_string()])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        send_ctl("panel-refresh");
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

pub fn set_audio_volume(pct: u8) -> Result<(), String> {
    let frac = format!("{:.2}", f32::from(pct.min(100)) / 100.0);
    let out = Command::new("wpctl")
        .args(["set-volume", "@DEFAULT_AUDIO_SINK@", &frac])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        send_ctl("panel-refresh");
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

pub fn set_audio_mute(mute: bool) -> Result<(), String> {
    let out = Command::new("wpctl")
        .args([
            "set-mute",
            "@DEFAULT_AUDIO_SINK@",
            if mute { "1" } else { "0" },
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        send_ctl("panel-refresh");
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

pub fn set_mic_volume(pct: u8) -> Result<(), String> {
    let frac = format!("{:.2}", f32::from(pct.min(100)) / 100.0);
    let out = Command::new("wpctl")
        .args(["set-volume", "@DEFAULT_AUDIO_SOURCE@", &frac])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        send_ctl("panel-refresh");
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

pub fn set_mic_mute(mute: bool) -> Result<(), String> {
    let out = Command::new("wpctl")
        .args([
            "set-mute",
            "@DEFAULT_AUDIO_SOURCE@",
            if mute { "1" } else { "0" },
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        send_ctl("panel-refresh");
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_session_env_locale_and_xkb() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("astraos/session.env");
        let cfg = SessionLocaleConfig {
            lang: "uk_UA.UTF-8".to_owned(),
            xkb_layout: "us,ua".to_owned(),
            xkb_options: "grp:win_space_toggle".to_owned(),
        };
        save_session_locale_to(&path, &cfg).unwrap();
        let loaded = load_session_locale_from(&path);
        assert_eq!(loaded, cfg);
        let text = fs::read_to_string(&path).unwrap();
        assert!(text.contains("grp:win_space_toggle"));
    }

    #[test]
    fn parses_compositor_outputs_nmcli_and_wpctl() {
        let outs = parse_outputs_reply("AstraOS-DRM|1920x1080|60|2|90|1920x1080@60,1280x800@60\n");
        assert_eq!(outs.len(), 1);
        assert_eq!(outs[0].scale, 2);
        assert_eq!(outs[0].transform, "90");
        assert_eq!(outs[0].modes.len(), 2);

        let devs = parse_nmcli_devices(
            "lo:loopback:unmanaged:\neth0:ethernet:connected:Wired connection 1\nwlan0:wifi:disconnected:\n",
        );
        assert_eq!(devs.len(), 2);
        assert_eq!(devs[0].device, "eth0");
        assert_eq!(devs[0].connection, "Wired connection 1");

        let nets = parse_nmcli_wifi("*:AstraHome:84:WPA2\n :Guest:55:WPA2\n :AstraHome:40:WPA2\n");
        assert_eq!(nets.len(), 2);
        assert!(nets[0].active);
        assert_eq!(nets[0].signal, 84);

        assert_eq!(
            parse_wpctl_volume("Volume: 0.75 [MUTED]\n"),
            Some((75, true))
        );
        assert_eq!(
            parse_wpctl_sink_name("  * node.description = \"Virtio Sound\"\n"),
            Some("Virtio Sound".to_owned())
        );

        let status = "\
Audio
 ├─ Devices:
 │      40. Built-in Audio
 ├─ Sinks:
 │  *   45. Built-in Speakers                   [vol: 0.65]
 │      52. WH-1000XM5 Bluetooth                [vol: 0.80]
 ├─ Sources:
 │  *   46. Built-in Microphone                 [vol: 0.85]
 │      53. USB Headset Mic                     [vol: 1.00]
Video
 └─ Devices:
";
        let (sinks, sources) = parse_wpctl_audio_devices(status);
        assert_eq!(sinks.len(), 2);
        assert!(sinks[0].active);
        assert_eq!(sinks[1].id, 52);
        assert_eq!(sinks[1].name, "WH-1000XM5 Bluetooth");
        assert_eq!(sources.len(), 2);
        assert!(sources[0].active);
        assert_eq!(sources[1].id, 53);
        assert_eq!(sources[1].name, "USB Headset Mic");
    }
}
