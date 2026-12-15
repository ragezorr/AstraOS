use std::{collections::HashMap, process::Command};

use astra_ui::UiIcon;
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BluetoothSummary {
    pub available: bool,
    pub powered: bool,
    pub connected_device: Option<String>,
    pub connected_count: usize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BluetoothDevice {
    pub object_path: String,
    pub address: String,
    pub name: String,
    pub icon: String,
    pub paired: bool,
    pub trusted: bool,
    pub connected: bool,
    pub battery_pct: Option<u8>,
}

impl BluetoothDevice {
    pub fn ui_icon(&self) -> UiIcon {
        icon_for_bluez_name(&self.icon)
    }
}

pub fn icon_for_bluez_name(icon: &str) -> UiIcon {
    if icon.starts_with("audio") {
        UiIcon::AudioCast
    } else if icon.contains("keyboard") {
        UiIcon::Keyboard
    } else if icon.contains("phone") || icon.contains("computer") {
        UiIcon::Display
    } else {
        UiIcon::Bluetooth
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawAdapter {
    pub path: String,
    pub powered: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawDevice {
    pub path: String,
    pub adapter: String,
    pub address: String,
    pub name: Option<String>,
    pub alias: Option<String>,
    pub icon: String,
    pub paired: bool,
    pub trusted: bool,
    pub connected: bool,
    pub battery_pct: Option<u8>,
}

fn is_mac_like_alias(alias: &str, address: &str) -> bool {
    let norm_alias: String = alias
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    let norm_addr: String = address
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_lowercase())
        .collect();
    !norm_addr.is_empty() && norm_alias == norm_addr
}

pub fn normalize_devices(
    adapters: &[RawAdapter],
    raw_devices: &[RawDevice],
) -> (Option<RawAdapter>, Vec<BluetoothDevice>) {
    let mut sorted_adapters = adapters.to_vec();
    sorted_adapters.sort_by(|a, b| (!a.powered, &a.path).cmp(&(!b.powered, &b.path)));
    let Some(adapter) = sorted_adapters.into_iter().next() else {
        return (None, Vec::new());
    };

    let mut devices: Vec<BluetoothDevice> = raw_devices
        .iter()
        .filter(|dev| dev.adapter == adapter.path)
        .filter_map(|dev| {
            let clean_name = dev
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let clean_alias = dev
                .alias
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !is_mac_like_alias(s, &dev.address))
                .map(str::to_owned);
            let display_name = if dev.paired || dev.connected {
                clean_name
                    .or(clean_alias)
                    .unwrap_or_else(|| dev.address.clone())
            } else {
                clean_name.or(clean_alias)?
            };
            Some(BluetoothDevice {
                object_path: dev.path.clone(),
                address: dev.address.clone(),
                name: display_name,
                icon: dev.icon.clone(),
                paired: dev.paired,
                trusted: dev.trusted,
                connected: dev.connected,
                battery_pct: dev.battery_pct,
            })
        })
        .collect();

    devices.sort_by(|a, b| {
        (
            !a.connected,
            !a.paired,
            a.name.to_lowercase(),
            a.address.as_str(),
        )
            .cmp(&(
                !b.connected,
                !b.paired,
                b.name.to_lowercase(),
                b.address.as_str(),
            ))
    });
    (Some(adapter), devices)
}

pub fn summarize_devices(adapter: Option<&RawAdapter>, devices: &[BluetoothDevice]) -> BluetoothSummary {
    let Some(adapter) = adapter else {
        return BluetoothSummary::default();
    };
    let connected: Vec<&BluetoothDevice> = devices.iter().filter(|d| d.connected).collect();
    BluetoothSummary {
        available: true,
        powered: adapter.powered,
        connected_device: connected.first().map(|d| d.name.clone()),
        connected_count: connected.len(),
    }
}

fn prop_bool(props: &HashMap<String, OwnedValue>, key: &str) -> bool {
    props
        .get(key)
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}

fn prop_string(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    props
        .get(key)
        .and_then(|v| <&str>::try_from(v).ok())
        .map(str::to_owned)
}

fn prop_path(props: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    props
        .get(key)
        .and_then(|v| <&ObjectPath<'_>>::try_from(v).ok())
        .map(|p| p.to_string())
}

fn prop_u8(props: &HashMap<String, OwnedValue>, key: &str) -> Option<u8> {
    props.get(key).and_then(|v| u8::try_from(v).ok())
}

fn query_bluez_objects() -> Option<(Option<RawAdapter>, Vec<BluetoothDevice>)> {
    let conn = Connection::system().ok()?;
    let proxy = Proxy::new(
        &conn,
        "org.bluez",
        "/",
        "org.freedesktop.DBus.ObjectManager",
    )
    .ok()?;
    let objects: ManagedObjects = proxy.call("GetManagedObjects", &()).ok()?;
    let mut adapters = Vec::new();
    let mut devices = Vec::new();
    for (path, ifaces) in &objects {
        if let Some(props) = ifaces.get("org.bluez.Adapter1") {
            adapters.push(RawAdapter {
                path: path.to_string(),
                powered: prop_bool(props, "Powered"),
            });
        }
        if let Some(props) = ifaces.get("org.bluez.Device1") {
            let battery_pct = ifaces
                .get("org.bluez.Battery1")
                .and_then(|b| prop_u8(b, "Percentage"));
            devices.push(RawDevice {
                path: path.to_string(),
                adapter: prop_path(props, "Adapter").unwrap_or_default(),
                address: prop_string(props, "Address").unwrap_or_default(),
                name: prop_string(props, "Name"),
                alias: prop_string(props, "Alias"),
                icon: prop_string(props, "Icon").unwrap_or_default(),
                paired: prop_bool(props, "Paired"),
                trusted: prop_bool(props, "Trusted"),
                connected: prop_bool(props, "Connected"),
                battery_pct,
            });
        }
    }
    Some(normalize_devices(&adapters, &devices))
}

pub fn probe_bluetooth_devices() -> (BluetoothSummary, Vec<BluetoothDevice>) {
    if let Some((adapter, devices)) = query_bluez_objects() {
        let summary = summarize_devices(adapter.as_ref(), &devices);
        return (summary, devices);
    }
    (probe_bluetooth_cli_fallback(), Vec::new())
}

pub fn probe_bluetooth() -> BluetoothSummary {
    probe_bluetooth_devices().0
}

fn probe_bluetooth_cli_fallback() -> BluetoothSummary {
    let Ok(out) = Command::new("bluetoothctl").arg("show").output() else {
        return BluetoothSummary::default();
    };
    if !out.status.success() {
        return BluetoothSummary::default();
    }
    let text = String::from_utf8_lossy(&out.stdout);
    if !text.contains("Controller ") {
        return BluetoothSummary::default();
    }
    let powered = text
        .lines()
        .any(|line| line.trim().eq_ignore_ascii_case("Powered: yes"));
    BluetoothSummary {
        available: true,
        powered,
        connected_device: None,
        connected_count: 0,
    }
}

pub fn set_bluetooth_enabled(enable: bool) -> bool {
    if let Some((Some(adapter), _)) = query_bluez_objects()
        && let Ok(conn) = Connection::system()
        && let Ok(proxy) = Proxy::new(
            &conn,
            "org.bluez",
            adapter.path.as_str(),
            "org.freedesktop.DBus.Properties",
        )
        && proxy
            .call::<_, _, ()>("Set", &("org.bluez.Adapter1", "Powered", Value::Bool(enable)))
            .is_ok()
    {
        return true;
    }
    Command::new("bluetoothctl")
        .args(["power", if enable { "on" } else { "off" }])
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

pub fn connect_bluetooth_device(object_path: &str) -> Result<(), String> {
    let conn = Connection::system().map_err(|e| e.to_string())?;
    let proxy = Proxy::new(&conn, "org.bluez", object_path, "org.bluez.Device1")
        .map_err(|e| e.to_string())?;
    proxy
        .call::<_, _, ()>("Connect", &())
        .map_err(|e| e.to_string())
}

pub fn disconnect_bluetooth_device(object_path: &str) -> Result<(), String> {
    let conn = Connection::system().map_err(|e| e.to_string())?;
    let proxy = Proxy::new(&conn, "org.bluez", object_path, "org.bluez.Device1")
        .map_err(|e| e.to_string())?;
    proxy
        .call::<_, _, ()>("Disconnect", &())
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_sorts_and_summarizes_bluez_devices() {
        let adapters = vec![RawAdapter {
            path: "/org/bluez/hci0".into(),
            powered: true,
        }];
        let raw = vec![
            RawDevice {
                path: "/org/bluez/hci0/dev_AA_BB_CC_DD_EE_01".into(),
                adapter: "/org/bluez/hci0".into(),
                address: "AA:BB:CC:DD:EE:01".into(),
                name: None,
                alias: Some("AA-BB-CC-DD-EE-01".into()),
                icon: String::new(),
                paired: false,
                trusted: false,
                connected: false,
                battery_pct: None,
            },
            RawDevice {
                path: "/org/bluez/hci0/dev_11_22_33_44_55_66".into(),
                adapter: "/org/bluez/hci0".into(),
                address: "11:22:33:44:55:66".into(),
                name: Some("Keychron K3".into()),
                alias: None,
                icon: "input-keyboard".into(),
                paired: true,
                trusted: true,
                connected: false,
                battery_pct: Some(74),
            },
            RawDevice {
                path: "/org/bluez/hci0/dev_77_88_99_AA_BB_CC".into(),
                adapter: "/org/bluez/hci0".into(),
                address: "77:88:99:AA:BB:CC".into(),
                name: Some("Studio Buds".into()),
                alias: None,
                icon: "audio-headset".into(),
                paired: true,
                trusted: true,
                connected: true,
                battery_pct: Some(90),
            },
        ];

        let (adapter, devices) = normalize_devices(&adapters, &raw);
        assert_eq!(devices.len(), 2, "unpaired MAC-only beacons must be skipped");
        assert_eq!(devices[0].name, "Studio Buds");
        assert_eq!(devices[0].ui_icon(), UiIcon::AudioCast);
        assert_eq!(devices[1].name, "Keychron K3");
        assert_eq!(devices[1].ui_icon(), UiIcon::Keyboard);

        let summary = summarize_devices(adapter.as_ref(), &devices);
        assert!(summary.available);
        assert!(summary.powered);
        assert_eq!(summary.connected_device.as_deref(), Some("Studio Buds"));
        assert_eq!(summary.connected_count, 1);
    }
}
