use std::collections::HashMap;

use astra_ui::UiIcon;
use zbus::{
    blocking::{Connection, Proxy},
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct BluetoothAdapterState {
    pub available: bool,
    pub adapter_path: String,
    pub alias: String,
    pub powered: bool,
    pub discovering: bool,
    pub devices: Vec<BluetoothDevice>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawAdapter {
    pub path: String,
    pub alias: String,
    pub powered: bool,
    pub discovering: bool,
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

pub fn build_adapter_state(
    adapters: &[RawAdapter],
    raw_devices: &[RawDevice],
) -> BluetoothAdapterState {
    let mut sorted = adapters.to_vec();
    sorted.sort_by(|a, b| (!a.powered, &a.path).cmp(&(!b.powered, &b.path)));
    let Some(adapter) = sorted.into_iter().next() else {
        return BluetoothAdapterState::default();
    };

    let mut devices: Vec<BluetoothDevice> = raw_devices
        .iter()
        .filter(|d| d.adapter == adapter.path)
        .filter_map(|d| {
            let clean_name = d
                .name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_owned);
            let clean_alias = d
                .alias
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty() && !is_mac_like_alias(s, &d.address))
                .map(str::to_owned);
            let display = if d.paired || d.connected {
                clean_name
                    .or(clean_alias)
                    .unwrap_or_else(|| d.address.clone())
            } else {
                clean_name.or(clean_alias)?
            };
            Some(BluetoothDevice {
                object_path: d.path.clone(),
                address: d.address.clone(),
                name: display,
                icon: d.icon.clone(),
                paired: d.paired,
                trusted: d.trusted,
                connected: d.connected,
                battery_pct: d.battery_pct,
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

    BluetoothAdapterState {
        available: true,
        adapter_path: adapter.path,
        alias: adapter.alias,
        powered: adapter.powered,
        discovering: adapter.discovering,
        devices,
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

pub fn probe_bluetooth() -> BluetoothAdapterState {
    let Ok(conn) = Connection::system() else {
        return BluetoothAdapterState::default();
    };
    let Ok(proxy) = Proxy::new(
        &conn,
        "org.bluez",
        "/",
        "org.freedesktop.DBus.ObjectManager",
    ) else {
        return BluetoothAdapterState::default();
    };
    let Ok(objects) = proxy.call::<_, _, ManagedObjects>("GetManagedObjects", &()) else {
        return BluetoothAdapterState::default();
    };
    let mut adapters = Vec::new();
    let mut devices = Vec::new();
    for (path, ifaces) in &objects {
        if let Some(props) = ifaces.get("org.bluez.Adapter1") {
            adapters.push(RawAdapter {
                path: path.to_string(),
                alias: prop_string(props, "Alias")
                    .or_else(|| prop_string(props, "Name"))
                    .unwrap_or_else(|| "Bluetooth".to_owned()),
                powered: prop_bool(props, "Powered"),
                discovering: prop_bool(props, "Discovering"),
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
    build_adapter_state(&adapters, &devices)
}

pub fn set_powered(adapter_path: &str, powered: bool) -> Result<(), String> {
    let conn = Connection::system().map_err(|e| e.to_string())?;
    let proxy = Proxy::new(
        &conn,
        "org.bluez",
        adapter_path,
        "org.freedesktop.DBus.Properties",
    )
    .map_err(|e| e.to_string())?;
    proxy
        .call::<_, _, ()>(
            "Set",
            &("org.bluez.Adapter1", "Powered", Value::Bool(powered)),
        )
        .map_err(|e| e.to_string())
}

pub fn set_discovery(adapter_path: &str, enable: bool) -> Result<(), String> {
    let conn = Connection::system().map_err(|e| e.to_string())?;
    let proxy = Proxy::new(&conn, "org.bluez", adapter_path, "org.bluez.Adapter1")
        .map_err(|e| e.to_string())?;
    let method = if enable {
        "StartDiscovery"
    } else {
        "StopDiscovery"
    };
    proxy
        .call::<_, _, ()>(method, &())
        .map_err(|e| e.to_string())
}

pub fn connect_device(device_path: &str) -> Result<(), String> {
    let conn = Connection::system().map_err(|e| e.to_string())?;
    let proxy = Proxy::new(&conn, "org.bluez", device_path, "org.bluez.Device1")
        .map_err(|e| e.to_string())?;
    proxy
        .call::<_, _, ()>("Connect", &())
        .map_err(|e| e.to_string())
}

pub fn disconnect_device(device_path: &str) -> Result<(), String> {
    let conn = Connection::system().map_err(|e| e.to_string())?;
    let proxy = Proxy::new(&conn, "org.bluez", device_path, "org.bluez.Device1")
        .map_err(|e| e.to_string())?;
    proxy
        .call::<_, _, ()>("Disconnect", &())
        .map_err(|e| e.to_string())
}

pub fn pair_and_connect(device_path: &str) -> Result<(), String> {
    let conn = Connection::system().map_err(|e| e.to_string())?;
    let dev = Proxy::new(&conn, "org.bluez", device_path, "org.bluez.Device1")
        .map_err(|e| e.to_string())?;
    dev.call::<_, _, ()>("Pair", &())
        .map_err(|e| e.to_string())?;
    if let Ok(props) = Proxy::new(
        &conn,
        "org.bluez",
        device_path,
        "org.freedesktop.DBus.Properties",
    ) {
        let _ = props.call::<_, _, ()>("Set", &("org.bluez.Device1", "Trusted", Value::Bool(true)));
    }
    dev.call::<_, _, ()>("Connect", &())
        .map_err(|e| e.to_string())
}

pub fn remove_device(adapter_path: &str, device_path: &str) -> Result<(), String> {
    let conn = Connection::system().map_err(|e| e.to_string())?;
    let adapter = Proxy::new(&conn, "org.bluez", adapter_path, "org.bluez.Adapter1")
        .map_err(|e| e.to_string())?;
    let dev_obj = ObjectPath::try_from(device_path).map_err(|e| e.to_string())?;
    adapter
        .call::<_, _, ()>("RemoveDevice", &(dev_obj,))
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_mac_only_unpaired_devices_and_sorts_connected_first() {
        let adapters = vec![RawAdapter {
            path: "/org/bluez/hci0".into(),
            alias: "AstraBook".into(),
            powered: true,
            discovering: false,
        }];
        let devices = vec![
            RawDevice {
                path: "/org/bluez/hci0/dev_1".into(),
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
                path: "/org/bluez/hci0/dev_2".into(),
                adapter: "/org/bluez/hci0".into(),
                address: "AA:BB:CC:DD:EE:02".into(),
                name: Some("MX Master 3".into()),
                alias: None,
                icon: "input-mouse".into(),
                paired: false,
                trusted: false,
                connected: false,
                battery_pct: None,
            },
            RawDevice {
                path: "/org/bluez/hci0/dev_3".into(),
                adapter: "/org/bluez/hci0".into(),
                address: "AA:BB:CC:DD:EE:03".into(),
                name: Some("Keychron K3".into()),
                alias: None,
                icon: "input-keyboard".into(),
                paired: true,
                trusted: true,
                connected: false,
                battery_pct: Some(70),
            },
            RawDevice {
                path: "/org/bluez/hci0/dev_4".into(),
                adapter: "/org/bluez/hci0".into(),
                address: "AA:BB:CC:DD:EE:04".into(),
                name: Some("Studio Buds".into()),
                alias: None,
                icon: "audio-headset".into(),
                paired: true,
                trusted: true,
                connected: true,
                battery_pct: Some(88),
            },
        ];

        let state = build_adapter_state(&adapters, &devices);
        assert!(state.available);
        assert_eq!(state.alias, "AstraBook");
        assert_eq!(state.devices.len(), 3);
        assert_eq!(state.devices[0].name, "Studio Buds");
        assert_eq!(state.devices[0].ui_icon(), UiIcon::AudioCast);
        assert_eq!(state.devices[1].name, "Keychron K3");
        assert_eq!(state.devices[1].ui_icon(), UiIcon::Keyboard);
        assert_eq!(state.devices[2].name, "MX Master 3");
        assert_eq!(state.devices[2].ui_icon(), UiIcon::Bluetooth);
    }
}
