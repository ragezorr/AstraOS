use std::{fs, path::Path, process::Command};

use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{OwnedValue, Value},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum PowerProfile {
    PowerSaver,
    #[default]
    Balanced,
    Performance,
}

impl PowerProfile {
    pub const ALL: [Self; 3] = [Self::PowerSaver, Self::Balanced, Self::Performance];

    pub const fn as_ppd_str(self) -> &'static str {
        match self {
            Self::PowerSaver => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    pub const fn as_acpi_str(self) -> &'static str {
        match self {
            Self::PowerSaver => "low-power",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "power-saver" | "low-power" | "quiet" => Some(Self::PowerSaver),
            "balanced" => Some(Self::Balanced),
            "performance" => Some(Self::Performance),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PowerProfileState {
    pub available: bool,
    pub active: PowerProfile,
    pub available_profiles: Vec<PowerProfile>,
    pub backend: &'static str,
}

impl Default for PowerProfileState {
    fn default() -> Self {
        Self {
            available: false,
            active: PowerProfile::Balanced,
            available_profiles: PowerProfile::ALL.to_vec(),
            backend: "none",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BatterySummary {
    pub present: bool,
    pub percent: u8,
    pub charging: bool,
}

pub fn probe_battery() -> BatterySummary {
    probe_battery_in(Path::new("/sys/class/power_supply"))
}

pub fn probe_battery_in(dir: &Path) -> BatterySummary {
    let Ok(entries) = fs::read_dir(dir) else {
        return BatterySummary::default();
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let kind = fs::read_to_string(path.join("type")).unwrap_or_default();
        if kind.trim() != "Battery" {
            continue;
        }
        let scope = fs::read_to_string(path.join("scope")).unwrap_or_default();
        if scope.trim().eq_ignore_ascii_case("Device") {
            continue;
        }
        let Some(pct) = fs::read_to_string(path.join("capacity"))
            .ok()
            .and_then(|s| s.trim().parse::<u8>().ok())
        else {
            continue;
        };
        let status = fs::read_to_string(path.join("status")).unwrap_or_default();
        return BatterySummary {
            present: true,
            percent: pct.min(100),
            charging: status.trim().eq_ignore_ascii_case("Charging"),
        };
    }
    BatterySummary::default()
}

fn probe_ppd_dbus(dest: &str, obj_path: &str, iface: &str) -> Option<PowerProfileState> {
    let conn = Connection::system().ok()?;
    let proxy = Proxy::new(&conn, dest, obj_path, iface).ok()?;
    let active_raw: String = proxy.get_property("ActiveProfile").ok()?;
    let active = PowerProfile::parse(&active_raw)?;
    let mut available_profiles = Vec::new();
    if let Ok(list) = proxy.get_property::<Vec<HashMapVal>>("Profiles") {
        for item in list {
            if let Some(val) = item.get("Profile")
                && let Ok(name) = <&str>::try_from(val)
                && let Some(p) = PowerProfile::parse(name)
                && !available_profiles.contains(&p)
            {
                available_profiles.push(p);
            }
        }
    }
    if available_profiles.is_empty() {
        available_profiles = PowerProfile::ALL.to_vec();
    }
    Some(PowerProfileState {
        available: true,
        active,
        available_profiles,
        backend: "ppd-dbus",
    })
}

type HashMapVal = std::collections::HashMap<String, OwnedValue>;

fn set_ppd_dbus(dest: &str, obj_path: &str, iface: &str, profile: PowerProfile) -> Result<(), String> {
    let conn = Connection::system().map_err(|e| e.to_string())?;
    let proxy = Proxy::new(&conn, dest, obj_path, "org.freedesktop.DBus.Properties")
        .map_err(|e| e.to_string())?;
    proxy
        .call::<_, _, ()>("Set", &(iface, "ActiveProfile", Value::from(profile.as_ppd_str())))
        .map_err(|e| e.to_string())
}

pub fn probe_acpi_in(dir: &Path) -> Option<PowerProfileState> {
    let active_raw = fs::read_to_string(dir.join("platform_profile")).ok()?;
    let active = PowerProfile::parse(&active_raw)?;
    let choices_raw = fs::read_to_string(dir.join("platform_profile_choices")).unwrap_or_default();
    let mut available_profiles: Vec<PowerProfile> = choices_raw
        .split_whitespace()
        .filter_map(PowerProfile::parse)
        .collect();
    if available_profiles.is_empty() {
        available_profiles = PowerProfile::ALL.to_vec();
    }
    Some(PowerProfileState {
        available: true,
        active,
        available_profiles,
        backend: "acpi",
    })
}

pub fn set_acpi_in(dir: &Path, profile: PowerProfile) -> Result<(), String> {
    fs::write(dir.join("platform_profile"), profile.as_acpi_str()).map_err(|e| e.to_string())
}

pub fn probe_power_profiles() -> PowerProfileState {
    if let Some(state) = probe_ppd_dbus(
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
        "org.freedesktop.UPower.PowerProfiles",
    ) {
        return state;
    }
    if let Some(state) = probe_ppd_dbus(
        "net.hadess.PowerProfiles",
        "/net/hadess/PowerProfiles",
        "net.hadess.PowerProfiles",
    ) {
        return state;
    }
    if let Some(out) = Command::new("powerprofilesctl")
        .arg("get")
        .output()
        .ok()
        .filter(|o| o.status.success())
        && let Some(active) = PowerProfile::parse(&String::from_utf8_lossy(&out.stdout))
    {
        return PowerProfileState {
            available: true,
            active,
            available_profiles: PowerProfile::ALL.to_vec(),
            backend: "powerprofilesctl",
        };
    }
    if let Some(state) = probe_acpi_in(Path::new("/sys/firmware/acpi")) {
        return state;
    }
    PowerProfileState::default()
}

pub fn set_power_profile(profile: PowerProfile) -> Result<(), String> {
    if set_ppd_dbus(
        "org.freedesktop.UPower.PowerProfiles",
        "/org/freedesktop/UPower/PowerProfiles",
        "org.freedesktop.UPower.PowerProfiles",
        profile,
    )
    .is_ok()
    {
        return Ok(());
    }
    if set_ppd_dbus(
        "net.hadess.PowerProfiles",
        "/net/hadess/PowerProfiles",
        "net.hadess.PowerProfiles",
        profile,
    )
    .is_ok()
    {
        return Ok(());
    }
    if let Ok(out) = Command::new("powerprofilesctl")
        .args(["set", profile.as_ppd_str()])
        .output()
    {
        if out.status.success() {
            return Ok(());
        }
        let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        if !err.is_empty() {
            return Err(err);
        }
    }
    set_acpi_in(Path::new("/sys/firmware/acpi"), profile)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_and_writes_acpi_platform_profile_fallback() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("platform_profile"), "balanced\n").unwrap();
        fs::write(
            dir.path().join("platform_profile_choices"),
            "low-power balanced performance\n",
        )
        .unwrap();

        let state = probe_acpi_in(dir.path()).unwrap();
        assert!(state.available);
        assert_eq!(state.active, PowerProfile::Balanced);
        assert_eq!(state.available_profiles, PowerProfile::ALL);
        assert_eq!(state.backend, "acpi");

        set_acpi_in(dir.path(), PowerProfile::PowerSaver).unwrap();
        assert_eq!(
            probe_acpi_in(dir.path()).unwrap().active,
            PowerProfile::PowerSaver
        );
    }

    #[test]
    fn probes_main_battery_and_skips_peripheral_devices() {
        let dir = tempfile::tempdir().unwrap();
        let mouse = dir.path().join("hidpp_battery_0");
        fs::create_dir_all(&mouse).unwrap();
        fs::write(mouse.join("type"), "Battery\n").unwrap();
        fs::write(mouse.join("scope"), "Device\n").unwrap();
        fs::write(mouse.join("capacity"), "30\n").unwrap();

        let bat = dir.path().join("BAT0");
        fs::create_dir_all(&bat).unwrap();
        fs::write(bat.join("type"), "Battery\n").unwrap();
        fs::write(bat.join("scope"), "System\n").unwrap();
        fs::write(bat.join("capacity"), "84\n").unwrap();
        fs::write(bat.join("status"), "Charging\n").unwrap();

        let summary = probe_battery_in(dir.path());
        assert!(summary.present);
        assert_eq!(summary.percent, 84);
        assert!(summary.charging);
    }
}
