use std::{
    collections::HashMap,
    ffi::OsStr,
    fs,
    os::unix::ffi::OsStrExt,
    path::{Path, PathBuf},
};

use zbus::{
    blocking::{Connection, MessageIterator, Proxy},
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

type ManagedObjects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovableDrive {
    pub object_path: String,
    pub drive_path: String,
    pub device_node: String,
    pub label: String,
    pub size_bytes: u64,
    pub mount_point: Option<PathBuf>,
    pub ejectable: bool,
    pub can_power_off: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawDriveInfo {
    pub path: String,
    pub model: String,
    pub connection_bus: String,
    pub removable: bool,
    pub ejectable: bool,
    pub can_power_off: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawBlockInfo {
    pub path: String,
    pub drive: String,
    pub device_node: String,
    pub id_label: String,
    pub size_bytes: u64,
    pub hint_ignore: bool,
    pub has_filesystem: bool,
    pub mount_points: Vec<PathBuf>,
}

pub fn format_drive_size(bytes: u64) -> String {
    const GB: f64 = 1_000_000_000.0;
    const MB: f64 = 1_000_000.0;
    if bytes as f64 >= GB {
        format!("{:.1} GB", bytes as f64 / GB)
    } else if bytes as f64 >= MB {
        format!("{:.0} MB", bytes as f64 / MB)
    } else if bytes > 0 {
        format!("{} KB", (bytes / 1000).max(1))
    } else {
        "USB".to_owned()
    }
}

pub fn decode_mount_point_bytes(raw: &[u8]) -> Option<PathBuf> {
    let trimmed = raw.strip_suffix(&[0]).unwrap_or(raw);
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(OsStr::from_bytes(trimmed)))
}

fn decode_mount_points_value(val: &OwnedValue) -> Vec<PathBuf> {
    let Ok(items) = Vec::<Vec<u8>>::try_from(val.try_clone().unwrap_or_else(|_| val.to_owned()))
    else {
        return Vec::new();
    };
    items
        .iter()
        .filter_map(|raw| decode_mount_point_bytes(raw))
        .collect()
}

fn decode_cstr_bytes(val: &OwnedValue) -> String {
    let Ok(raw) = Vec::<u8>::try_from(val.try_clone().unwrap_or_else(|_| val.to_owned())) else {
        return String::new();
    };
    let trimmed = raw.strip_suffix(&[0]).unwrap_or(&raw);
    String::from_utf8_lossy(trimmed).trim().to_owned()
}

pub fn build_removable_drives(
    drives: &[RawDriveInfo],
    blocks: &[RawBlockInfo],
) -> Vec<RemovableDrive> {
    let drive_map: HashMap<&str, &RawDriveInfo> =
        drives.iter().map(|d| (d.path.as_str(), d)).collect();
    let mut out = Vec::new();
    for block in blocks {
        if !block.has_filesystem || block.hint_ignore {
            continue;
        }
        if block.mount_points.iter().any(|p| p == Path::new("/")) {
            continue;
        }
        let Some(drive) = drive_map.get(block.drive.as_str()) else {
            continue;
        };
        let removable_bus = matches!(
            drive.connection_bus.as_str(),
            "usb" | "sdio" | "ieee1394"
        );
        if !drive.removable && !drive.ejectable && !removable_bus {
            continue;
        }
        let label = if !block.id_label.trim().is_empty() {
            block.id_label.trim().to_owned()
        } else if !drive.model.trim().is_empty() {
            drive.model.trim().to_owned()
        } else {
            format_drive_size(block.size_bytes)
        };
        out.push(RemovableDrive {
            object_path: block.path.clone(),
            drive_path: drive.path.clone(),
            device_node: block.device_node.clone(),
            label,
            size_bytes: block.size_bytes,
            mount_point: block.mount_points.first().cloned(),
            ejectable: drive.ejectable,
            can_power_off: drive.can_power_off,
        });
    }
    out.sort_by(|a, b| {
        (
            a.mount_point.is_none(),
            a.label.to_lowercase(),
            a.object_path.as_str(),
        )
            .cmp(&(
                b.mount_point.is_none(),
                b.label.to_lowercase(),
                b.object_path.as_str(),
            ))
    });
    out
}

fn prop_bool(props: &HashMap<String, OwnedValue>, key: &str) -> bool {
    props
        .get(key)
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}

fn prop_u64(props: &HashMap<String, OwnedValue>, key: &str) -> u64 {
    props
        .get(key)
        .and_then(|v| u64::try_from(v).ok())
        .unwrap_or(0)
}

fn prop_string(props: &HashMap<String, OwnedValue>, key: &str) -> String {
    props
        .get(key)
        .and_then(|v| <&str>::try_from(v).ok())
        .unwrap_or_default()
        .to_owned()
}

fn prop_path(props: &HashMap<String, OwnedValue>, key: &str) -> String {
    props
        .get(key)
        .and_then(|v| <&ObjectPath<'_>>::try_from(v).ok())
        .map(|p| p.to_string())
        .unwrap_or_default()
}

fn probe_udisks2() -> Option<Vec<RemovableDrive>> {
    let conn = Connection::system().ok()?;
    let proxy = Proxy::new(
        &conn,
        "org.freedesktop.UDisks2",
        "/org/freedesktop/UDisks2",
        "org.freedesktop.DBus.ObjectManager",
    )
    .ok()?;
    let objects: ManagedObjects = proxy.call("GetManagedObjects", &()).ok()?;
    let mut drives = Vec::new();
    let mut blocks = Vec::new();
    for (path, ifaces) in &objects {
        if let Some(props) = ifaces.get("org.freedesktop.UDisks2.Drive") {
            drives.push(RawDriveInfo {
                path: path.to_string(),
                model: prop_string(props, "Model"),
                connection_bus: prop_string(props, "ConnectionBus"),
                removable: prop_bool(props, "Removable"),
                ejectable: prop_bool(props, "Ejectable"),
                can_power_off: prop_bool(props, "CanPowerOff"),
            });
        }
        if let Some(props) = ifaces.get("org.freedesktop.UDisks2.Block") {
            let fs_props = ifaces.get("org.freedesktop.UDisks2.Filesystem");
            let mount_points = fs_props
                .and_then(|fp| fp.get("MountPoints"))
                .map(decode_mount_points_value)
                .unwrap_or_default();
            blocks.push(RawBlockInfo {
                path: path.to_string(),
                drive: prop_path(props, "Drive"),
                device_node: props
                    .get("Device")
                    .map(decode_cstr_bytes)
                    .unwrap_or_default(),
                id_label: prop_string(props, "IdLabel"),
                size_bytes: prop_u64(props, "Size"),
                hint_ignore: prop_bool(props, "HintIgnore"),
                has_filesystem: fs_props.is_some(),
                mount_points,
            });
        }
    }
    Some(build_removable_drives(&drives, &blocks))
}

pub fn probe_fallback_mounts() -> Vec<RemovableDrive> {
    let mut out = Vec::new();
    let mut roots = vec![PathBuf::from("/mnt")];
    if let Ok(read) = fs::read_dir("/run/media") {
        for user_dir in read.flatten() {
            if user_dir.path().is_dir() {
                roots.push(user_dir.path());
            }
        }
    }
    for base in roots {
        if let Ok(read) = fs::read_dir(&base) {
            for entry in read.flatten().take(8) {
                let path = entry.path();
                if path.is_dir() {
                    let label = entry.file_name().to_string_lossy().into_owned();
                    out.push(RemovableDrive {
                        object_path: String::new(),
                        drive_path: String::new(),
                        device_node: String::new(),
                        label,
                        size_bytes: 0,
                        mount_point: Some(path),
                        ejectable: false,
                        can_power_off: false,
                    });
                }
            }
        }
    }
    out
}

pub fn probe_removable_drives() -> Vec<RemovableDrive> {
    probe_udisks2().unwrap_or_else(probe_fallback_mounts)
}

pub fn mount_drive(object_path: &str) -> Result<PathBuf, String> {
    let conn = Connection::system().map_err(|e| e.to_string())?;
    let proxy = Proxy::new(
        &conn,
        "org.freedesktop.UDisks2",
        object_path,
        "org.freedesktop.UDisks2.Filesystem",
    )
    .map_err(|e| e.to_string())?;
    let opts: HashMap<&str, Value<'_>> = HashMap::new();
    let mount_path: String = proxy.call("Mount", &(opts,)).map_err(|e| e.to_string())?;
    Ok(PathBuf::from(mount_path))
}

pub fn eject_drive(drive: &RemovableDrive) -> Result<(), String> {
    let conn = Connection::system().map_err(|e| e.to_string())?;
    let opts: HashMap<&str, Value<'_>> = HashMap::new();
    if drive.mount_point.is_some() && !drive.object_path.is_empty() {
        let fs_proxy = Proxy::new(
            &conn,
            "org.freedesktop.UDisks2",
            drive.object_path.as_str(),
            "org.freedesktop.UDisks2.Filesystem",
        )
        .map_err(|e| e.to_string())?;
        fs_proxy
            .call::<_, _, ()>("Unmount", &(opts.clone(),))
            .map_err(|e| e.to_string())?;
    }
    if !drive.drive_path.is_empty()
        && let Ok(drv_proxy) = Proxy::new(
            &conn,
            "org.freedesktop.UDisks2",
            drive.drive_path.as_str(),
            "org.freedesktop.UDisks2.Drive",
        )
    {
        if drive.ejectable {
            let _ = drv_proxy.call::<_, _, ()>("Eject", &(opts.clone(),));
        } else if drive.can_power_off {
            let _ = drv_proxy.call::<_, _, ()>("PowerOff", &(opts,));
        }
    }
    Ok(())
}

pub fn spawn_drive_watcher<F>(on_change: F)
where
    F: Fn(Vec<RemovableDrive>) + Send + 'static,
{
    std::thread::spawn(move || {
        let Ok(conn) = Connection::system() else {
            return;
        };
        let Ok(dbus) = zbus::blocking::fdo::DBusProxy::new(&conn) else {
            return;
        };
        let rules = [
            "type='signal',sender='org.freedesktop.UDisks2',interface='org.freedesktop.DBus.ObjectManager'",
            "type='signal',sender='org.freedesktop.UDisks2',interface='org.freedesktop.DBus.Properties',member='PropertiesChanged'",
        ];
        for rule in rules {
            if let Ok(parsed) = zbus::MatchRule::try_from(rule) {
                let _ = dbus.add_match_rule(parsed);
            }
        }
        let iter = MessageIterator::from(&conn);
        for msg in iter.flatten() {
            let header = msg.header();
            let iface = header.interface().map(|i| i.as_str()).unwrap_or("");
            if iface == "org.freedesktop.DBus.ObjectManager"
                || iface == "org.freedesktop.DBus.Properties"
            {
                let sender = header.sender().map(|s| s.as_str()).unwrap_or("");
                if sender.is_empty()
                    || header
                        .path()
                        .is_some_and(|p| p.as_str().starts_with("/org/freedesktop/UDisks2"))
                {
                    on_change(probe_removable_drives());
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_null_terminated_mount_points_and_formats_sizes() {
        assert_eq!(
            decode_mount_point_bytes(b"/run/media/user/USB STICK\0"),
            Some(PathBuf::from("/run/media/user/USB STICK"))
        );
        assert_eq!(decode_mount_point_bytes(b"\0"), None);
        assert_eq!(format_drive_size(16_000_000_000), "16.0 GB");
        assert_eq!(format_drive_size(512_000_000), "512 MB");
    }

    #[test]
    fn filters_system_root_and_ignored_partitions_and_picks_best_label() {
        let drives = vec![
            RawDriveInfo {
                path: "/org/freedesktop/UDisks2/drives/internal".into(),
                model: "NVMe SSD".into(),
                connection_bus: "pci".into(),
                removable: false,
                ejectable: false,
                can_power_off: false,
            },
            RawDriveInfo {
                path: "/org/freedesktop/UDisks2/drives/usb1".into(),
                model: "SanDisk Ultra".into(),
                connection_bus: "usb".into(),
                removable: true,
                ejectable: false,
                can_power_off: true,
            },
        ];
        let blocks = vec![
            RawBlockInfo {
                path: "/org/freedesktop/UDisks2/block_devices/nvme0n1p2".into(),
                drive: "/org/freedesktop/UDisks2/drives/internal".into(),
                device_node: "/dev/nvme0n1p2".into(),
                id_label: "root".into(),
                size_bytes: 500_000_000_000,
                hint_ignore: false,
                has_filesystem: true,
                mount_points: vec![PathBuf::from("/")],
            },
            RawBlockInfo {
                path: "/org/freedesktop/UDisks2/block_devices/sda1".into(),
                drive: "/org/freedesktop/UDisks2/drives/usb1".into(),
                device_node: "/dev/sda1".into(),
                id_label: "".into(),
                size_bytes: 32_000_000_000,
                hint_ignore: false,
                has_filesystem: true,
                mount_points: vec![],
            },
            RawBlockInfo {
                path: "/org/freedesktop/UDisks2/block_devices/sda2".into(),
                drive: "/org/freedesktop/UDisks2/drives/usb1".into(),
                device_node: "/dev/sda2".into(),
                id_label: "ASTRA_BACKUP".into(),
                size_bytes: 16_000_000_000,
                hint_ignore: false,
                has_filesystem: true,
                mount_points: vec![PathBuf::from("/run/media/anc/ASTRA_BACKUP")],
            },
            RawBlockInfo {
                path: "/org/freedesktop/UDisks2/block_devices/sda3".into(),
                drive: "/org/freedesktop/UDisks2/drives/usb1".into(),
                device_node: "/dev/sda3".into(),
                id_label: "HIDDEN_EFI".into(),
                size_bytes: 100_000_000,
                hint_ignore: true,
                has_filesystem: true,
                mount_points: vec![],
            },
        ];

        let result = build_removable_drives(&drives, &blocks);
        assert_eq!(result.len(), 2);
        // Mounted drive appears first.
        assert_eq!(result[0].label, "ASTRA_BACKUP");
        assert_eq!(
            result[0].mount_point,
            Some(PathBuf::from("/run/media/anc/ASTRA_BACKUP"))
        );
        // Unmounted drive with empty IdLabel falls back to Drive.Model.
        assert_eq!(result[1].label, "SanDisk Ultra");
        assert_eq!(result[1].mount_point, None);
    }
}
