use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use astra_ui::{Appearance, ThemeMode};
use zbus::{
    blocking::{Connection, connection::Builder},
    fdo::{self, RequestNameFlags},
    object_server::SignalEmitter,
    zvariant::{OwnedValue, Value},
};

const BUS_NAME: &str = "org.astraos.Portal";
const OBJECT_PATH: &str = "/org/freedesktop/portal/desktop";
const IFACE_NAME: &str = "org.freedesktop.impl.portal.Settings";
const APPEARANCE_NS: &str = "org.freedesktop.appearance";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AppearanceSnapshot {
    color_scheme: u32,
    contrast: u32,
    reduced_motion: u32,
}

impl From<Appearance> for AppearanceSnapshot {
    fn from(appearance: Appearance) -> Self {
        let color_scheme = match appearance.mode {
            ThemeMode::Dark => 1,
            ThemeMode::Light => 2,
        };
        let reduced_motion = u32::from(appearance.reduced_motion);
        Self {
            color_scheme,
            contrast: 0,
            reduced_motion,
        }
    }
}

fn namespace_matches(pattern: &str, namespace: &str) -> bool {
    if pattern.is_empty() || pattern == "*" || pattern == namespace {
        return true;
    }
    if let Some(prefix) = pattern.strip_suffix('*') {
        return namespace.starts_with(prefix);
    }
    false
}

fn read_all_for(
    snapshot: AppearanceSnapshot,
    namespaces: &[String],
) -> HashMap<String, HashMap<String, OwnedValue>> {
    let matches = namespaces.is_empty()
        || namespaces
            .iter()
            .any(|pattern| namespace_matches(pattern, APPEARANCE_NS));
    let mut out = HashMap::new();
    if matches {
        let mut map = HashMap::new();
        map.insert(
            "color-scheme".to_owned(),
            OwnedValue::from(snapshot.color_scheme),
        );
        map.insert("contrast".to_owned(), OwnedValue::from(snapshot.contrast));
        map.insert(
            "reduced-motion".to_owned(),
            OwnedValue::from(snapshot.reduced_motion),
        );
        out.insert(APPEARANCE_NS.to_owned(), map);
    }
    out
}

fn read_one_for(
    snapshot: AppearanceSnapshot,
    namespace: &str,
    key: &str,
) -> fdo::Result<OwnedValue> {
    if namespace != APPEARANCE_NS {
        return Err(fdo::Error::Failed(format!(
            "Unsupported portal settings namespace: {namespace}"
        )));
    }
    match key {
        "color-scheme" => Ok(OwnedValue::from(snapshot.color_scheme)),
        "contrast" => Ok(OwnedValue::from(snapshot.contrast)),
        "reduced-motion" => Ok(OwnedValue::from(snapshot.reduced_motion)),
        _ => Err(fdo::Error::Failed(format!(
            "Requested setting not found: {namespace}.{key}"
        ))),
    }
}

#[derive(Clone)]
pub struct PortalHandle {
    state: Arc<Mutex<AppearanceSnapshot>>,
    connection: Connection,
}

impl PortalHandle {
    pub fn update(&self, appearance: Appearance) {
        let next = AppearanceSnapshot::from(appearance);
        let prev = {
            let mut guard = self.state.lock().unwrap();
            let prev = *guard;
            *guard = next;
            prev
        };
        if prev.color_scheme != next.color_scheme {
            let _ = self.connection.emit_signal(
                None::<&str>,
                OBJECT_PATH,
                IFACE_NAME,
                "SettingChanged",
                &(
                    APPEARANCE_NS,
                    "color-scheme",
                    Value::from(next.color_scheme),
                ),
            );
        }
        if prev.contrast != next.contrast {
            let _ = self.connection.emit_signal(
                None::<&str>,
                OBJECT_PATH,
                IFACE_NAME,
                "SettingChanged",
                &(APPEARANCE_NS, "contrast", Value::from(next.contrast)),
            );
        }
        if prev.reduced_motion != next.reduced_motion {
            let _ = self.connection.emit_signal(
                None::<&str>,
                OBJECT_PATH,
                IFACE_NAME,
                "SettingChanged",
                &(
                    APPEARANCE_NS,
                    "reduced-motion",
                    Value::from(next.reduced_motion),
                ),
            );
        }
    }
}

struct PortalSettings {
    state: Arc<Mutex<AppearanceSnapshot>>,
}

#[zbus::interface(name = "org.freedesktop.impl.portal.Settings")]
impl PortalSettings {
    #[zbus(property, name = "version")]
    fn version(&self) -> u32 {
        2
    }

    #[zbus(name = "ReadAll")]
    fn read_all(&self, namespaces: Vec<String>) -> HashMap<String, HashMap<String, OwnedValue>> {
        let snapshot = *self.state.lock().unwrap();
        read_all_for(snapshot, &namespaces)
    }

    #[zbus(name = "Read")]
    fn read(&self, namespace: &str, key: &str) -> fdo::Result<OwnedValue> {
        let snapshot = *self.state.lock().unwrap();
        read_one_for(snapshot, namespace, key)
    }

    #[zbus(name = "ReadOne")]
    fn read_one(&self, namespace: &str, key: &str) -> fdo::Result<OwnedValue> {
        let snapshot = *self.state.lock().unwrap();
        read_one_for(snapshot, namespace, key)
    }

    #[zbus(signal, name = "SettingChanged")]
    async fn setting_changed(
        emitter: &SignalEmitter<'_>,
        namespace: &str,
        key: &str,
        value: Value<'_>,
    ) -> zbus::Result<()>;
}

pub fn start(appearance: Appearance) -> zbus::Result<PortalHandle> {
    let state = Arc::new(Mutex::new(AppearanceSnapshot::from(appearance)));
    let connection = Builder::session()?
        .serve_at(
            OBJECT_PATH,
            PortalSettings {
                state: state.clone(),
            },
        )?
        .build()?;
    connection.request_name_with_flags(BUS_NAME, RequestNameFlags::DoNotQueue.into())?;
    Ok(PortalHandle { state, connection })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_appearance_to_xdg_portal_values() {
        let dark = Appearance {
            mode: ThemeMode::Dark,
            reduced_motion: true,
            ..Appearance::default()
        };
        let snap = AppearanceSnapshot::from(dark);
        assert_eq!(snap.color_scheme, 1);
        assert_eq!(snap.contrast, 0);
        assert_eq!(snap.reduced_motion, 1);

        let light = Appearance {
            mode: ThemeMode::Light,
            reduced_motion: false,
            ..Appearance::default()
        };
        let snap_light = AppearanceSnapshot::from(light);
        assert_eq!(snap_light.color_scheme, 2);
        assert_eq!(snap_light.reduced_motion, 0);
    }

    #[test]
    fn read_all_and_read_one_honor_namespaces_and_globs() {
        let snap = AppearanceSnapshot {
            color_scheme: 1,
            contrast: 0,
            reduced_motion: 1,
        };
        assert!(read_all_for(snap, &[]).contains_key(APPEARANCE_NS));
        assert!(read_all_for(snap, &["".into()]).contains_key(APPEARANCE_NS));
        assert!(read_all_for(snap, &["org.freedesktop.*".into()]).contains_key(APPEARANCE_NS));
        assert!(read_all_for(snap, &[APPEARANCE_NS.into()]).contains_key(APPEARANCE_NS));
        assert!(read_all_for(snap, &["org.gnome.desktop.interface".into()]).is_empty());

        assert_eq!(
            u32::try_from(read_one_for(snap, APPEARANCE_NS, "color-scheme").unwrap()).unwrap(),
            1
        );
        assert_eq!(
            u32::try_from(read_one_for(snap, APPEARANCE_NS, "reduced-motion").unwrap()).unwrap(),
            1
        );
        assert!(read_one_for(snap, APPEARANCE_NS, "missing").is_err());
        assert!(read_one_for(snap, "other.ns", "color-scheme").is_err());
    }
}
