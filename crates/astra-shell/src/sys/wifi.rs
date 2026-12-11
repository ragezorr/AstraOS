//! NetworkManager activation runs on the popup worker, outside the Wayland event loop.
use std::{
    collections::HashMap,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{OwnedObjectPath as Path, OwnedValue, Str},
};

const NM: &str = "org.freedesktop.NetworkManager";
const ROOT: &str = "/org/freedesktop/NetworkManager";
const PROFILE: &str = "org.freedesktop.NetworkManager.Settings.Connection";
const WIFI: &str = "802-11-wireless";
const SECURITY: &str = "802-11-wireless-security";
type Fields = HashMap<String, OwnedValue>;
type Settings = HashMap<String, Fields>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum WifiError {
    Authentication,
    InvalidKey,
    Timeout,
    Unavailable,
    Unsupported,
    Permission,
    Failed,
}

impl WifiError {
    pub fn label(self) -> &'static str {
        match self {
            Self::Authentication => "shell-wifi-retry",
            Self::InvalidKey => "shell-wifi-key-length",
            Self::Timeout => "shell-wifi-timeout",
            Self::Unavailable => "shell-wifi-unavailable",
            Self::Unsupported => "shell-wifi-unsupported",
            Self::Permission => "shell-wifi-denied",
            Self::Failed => "shell-wifi-failed",
        }
    }
}

impl From<zbus::Error> for WifiError {
    fn from(error: zbus::Error) -> Self {
        // Method error details can contain connection data. Never display or log them.
        if let zbus::Error::MethodError(name, ..) = error {
            if name.ends_with(".PermissionDenied") || name.ends_with(".AccessDenied") {
                return Self::Permission;
            }
            if name.ends_with(".NoSecrets") {
                return Self::Authentication;
            }
        }
        Self::Failed
    }
}

pub(super) fn connect(ssid: &str, password: Option<&str>) -> Result<(), WifiError> {
    if let Some(key) = password {
        return activate(&Connection::system()?, ssid, key);
    }
    // Open networks and saved profiles can be activated without supplying a secret.
    let status = Command::new("nmcli")
        .args(["--wait", "35", "device", "wifi", "connect", ssid])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map_err(|_| WifiError::Failed)?;
    match status.code() {
        Some(0) => Ok(()),
        Some(3) => Err(WifiError::Timeout),
        Some(8 | 10) => Err(WifiError::Unavailable),
        _ => Err(WifiError::Failed),
    }
}

fn text(value: &str) -> OwnedValue {
    Str::from(value.to_owned()).into()
}

fn security(flags: u32, key: &str) -> Result<Fields, WifiError> {
    // NM80211ApSecurityFlags. Prefer PSK on transition networks, SAE on WPA3-only APs.
    let method = if flags & 0x100 != 0 {
        "wpa-psk"
    } else if flags & 0x400 != 0 {
        "sae"
    } else {
        return Err(WifiError::Unsupported);
    };
    let hex = key.len() == 64 && key.bytes().all(|b| b.is_ascii_hexdigit());
    if key.is_empty()
        || key.contains('\0')
        || (method == "wpa-psk" && !hex && !(8..=63).contains(&key.len()))
    {
        return Err(WifiError::InvalidKey);
    }
    Ok(Fields::from([
        ("key-mgmt".into(), text(method)),
        ("psk".into(), text(key)),
    ]))
}

fn access_point(
    bus: &Connection,
    manager: &Proxy<'_>,
    ssid: &str,
) -> Result<(Path, Path, u32), WifiError> {
    let devices: Vec<Path> = manager.call("GetDevices", &())?;
    let mut best: Option<(u8, Path, Path, u32)> = None;
    for device in devices {
        let dev = Proxy::new(bus, NM, &*device, "org.freedesktop.NetworkManager.Device")?;
        if dev.get_property::<u32>("DeviceType")? != 2 {
            continue;
        }
        let radio = Proxy::new(
            bus,
            NM,
            &*device,
            "org.freedesktop.NetworkManager.Device.Wireless",
        )?;
        let aps: Vec<Path> = radio.call("GetAllAccessPoints", &())?;
        for ap in aps {
            let info = Proxy::new(bus, NM, &*ap, "org.freedesktop.NetworkManager.AccessPoint")?;
            if info.get_property::<Vec<u8>>("Ssid").ok().as_deref() != Some(ssid.as_bytes()) {
                continue;
            }
            let flags =
                info.get_property::<u32>("RsnFlags")? | info.get_property::<u32>("WpaFlags")?;
            let strength = info.get_property::<u8>("Strength")?;
            if best.as_ref().is_none_or(|&(prev, ..)| strength > prev) {
                best = Some((strength, device.clone(), ap.clone(), flags));
            }
        }
    }
    best.map(|(_, device, ap, flags)| (device, ap, flags))
        .ok_or(WifiError::Unavailable)
}

fn personal_profile(settings: &Settings, ssid: &str) -> bool {
    let name = settings
        .get(WIFI)
        .and_then(|s| s.get("ssid"))
        .and_then(|v| Vec::<u8>::try_from(v.clone()).ok());
    let method = settings
        .get(SECURITY)
        .and_then(|s| s.get("key-mgmt"))
        .and_then(|v| <&str>::try_from(v).ok());
    name.as_deref() == Some(ssid.as_bytes()) && matches!(method, Some("wpa-psk" | "sae"))
}

fn saved_profile(
    bus: &Connection,
    device: &Path,
    ssid: &str,
) -> Result<Option<(Path, Settings)>, WifiError> {
    let dev = Proxy::new(bus, NM, &**device, "org.freedesktop.NetworkManager.Device")?;
    let profiles: Vec<Path> = dev.get_property("AvailableConnections")?;
    for path in profiles {
        let profile = Proxy::new(bus, NM, &*path, PROFILE)?;
        let Ok(settings) = profile.call::<_, _, Settings>("GetSettings", &()) else {
            continue;
        };
        if personal_profile(&settings, ssid) {
            return Ok(Some((path.clone(), settings)));
        }
    }
    Ok(None)
}

fn activate(bus: &Connection, ssid: &str, key: &str) -> Result<(), WifiError> {
    let manager = Proxy::new(bus, NM, ROOT, NM)?;
    let (device, ap, flags) = access_point(bus, &manager, ssid)?;
    let credentials = security(flags, key)?;
    // Never rely on an interactive nmcli prompt: a saved profile may skip it or prefill
    // an old key. Supply the exact new key before requesting activation.
    let (profile, active) = if let Some((path, mut settings)) = saved_profile(bus, &device, ssid)? {
        let security = settings.get_mut(SECURITY).ok_or(WifiError::Unsupported)?;
        security.extend(credentials);
        let profile = Proxy::new(bus, NM, &*path, PROFILE)?;
        profile.call::<_, _, ()>("UpdateUnsaved", &(settings,))?;
        let active: Path = manager.call("ActivateConnection", &(&path, &device, &ap))?;
        (path.clone(), active)
    } else {
        // NetworkManager fills in SSID, device and IP defaults from the selected AP.
        // An unsuccessful attempt must not leave a broken saved profile.
        let settings = Settings::from([(SECURITY.to_owned(), credentials)]);
        let options = Fields::from([("persist".to_owned(), text("volatile"))]);
        let (path, active, _): (Path, Path, Fields) = manager.call(
            "AddAndActivateConnection2",
            &(settings, &device, &ap, options),
        )?;
        (path, active)
    };
    // A failed active connection can disappear without a final property signal.
    let active_conn = zbus::blocking::proxy::Builder::<Proxy>::new(bus)
        .destination(NM)?
        .path(&*active)?
        .interface("org.freedesktop.NetworkManager.Connection.Active")?
        .cache_properties(zbus::proxy::CacheProperties::No)
        .build()?;
    let deadline = Instant::now() + Duration::from_secs(35);
    loop {
        match active_conn.get_property::<u32>("State") {
            Ok(2) => break,
            Ok(0 | 1) if Instant::now() < deadline => {
                std::thread::sleep(Duration::from_millis(200))
            }
            Ok(0 | 1) => return Err(WifiError::Timeout),
            _ => {
                let dev = Proxy::new(bus, NM, &*device, "org.freedesktop.NetworkManager.Device")?;
                return Err(match dev.get_property::<(u32, u32)>("StateReason") {
                    Ok((_, 7 | 8)) => WifiError::Authentication,
                    Ok((_, 11)) => WifiError::Timeout,
                    Ok((_, 53)) => WifiError::Unavailable,
                    _ => WifiError::Failed,
                });
            }
        }
    }
    let saved = Proxy::new(bus, NM, &*profile, PROFILE)?;
    saved.call::<_, _, ()>("Save", &())?;
    Ok(())
}

#[cfg(test)]
mod tests;
