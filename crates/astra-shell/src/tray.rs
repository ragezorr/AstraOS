use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, Mutex, mpsc},
    time::{SystemTime, UNIX_EPOCH},
};

use astra_ui::{AppIconImage, load_desktop_icon_with_theme_path};
use zbus::{
    blocking::{Connection, MessageIterator, Proxy, connection::Builder},
    fdo::{self, RequestNameFlags},
    message::Header,
    object_server::SignalEmitter,
    zvariant::{OwnedValue, Structure, Value},
};

use crate::sys::{send_ctl, spawn_app};

const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const KDE_WATCHER_NAME: &str = "org.kde.StatusNotifierWatcher";
const FDO_WATCHER_NAME: &str = "org.freedesktop.StatusNotifierWatcher";
const KDE_ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const FDO_ITEM_IFACE: &str = "org.freedesktop.StatusNotifierItem";
const DBUSMENU_IFACE: &str = "com.canonical.dbusmenu";

#[derive(Clone, Debug)]
pub struct TrayItem {
    #[allow(dead_code)]
    pub id: String,
    pub bus_name: String,
    pub object_path: String,
    pub iface: String,
    pub title: String,
    pub tooltip: String,
    pub status: String,
    pub item_is_menu: bool,
    pub menu_path: Option<String>,
    pub icon: Option<AppIconImage>,
}

impl TrayItem {
    pub fn display_name(&self) -> &str {
        if !self.title.trim().is_empty() {
            self.title.trim()
        } else if !self.tooltip.trim().is_empty() {
            self.tooltip.trim()
        } else {
            &self.bus_name
        }
    }

    pub fn is_visible(&self) -> bool {
        !self.status.eq_ignore_ascii_case("Passive")
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DbusMenuNode {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    pub visible: bool,
    pub is_separator: bool,
    pub checked: bool,
    pub has_submenu: bool,
    pub children: Vec<DbusMenuNode>,
}

pub struct TrayHandle {
    _connection: Connection,
}

impl TrayHandle {
    pub fn activate(&self, item: &TrayItem, x: i32, y: i32, anchor_x: i32) {
        if item.item_is_menu
            && let Some(menu_path) = item.menu_path.as_deref()
        {
            open_tray_menu(&item.bus_name, menu_path, anchor_x);
            return;
        }
        let conn = self._connection.clone();
        let bus_name = item.bus_name.clone();
        let object_path = item.object_path.clone();
        let iface = item.iface.clone();
        let menu_path = item.menu_path.clone();
        std::thread::Builder::new()
            .name("astra-tray-activate".into())
            .spawn(move || {
                let res = Proxy::new(&conn, bus_name.as_str(), object_path.as_str(), iface.as_str())
                    .and_then(|proxy| proxy.call::<_, _, ()>("Activate", &(x, y)));
                if res.is_err()
                    && let Some(path) = menu_path.as_deref()
                {
                    open_tray_menu(&bus_name, path, anchor_x);
                }
            })
            .ok();
    }

    pub fn context_menu(&self, item: &TrayItem, x: i32, y: i32, anchor_x: i32) {
        if let Some(menu_path) = item.menu_path.as_deref() {
            open_tray_menu(&item.bus_name, menu_path, anchor_x);
            return;
        }
        let conn = self._connection.clone();
        let bus_name = item.bus_name.clone();
        let object_path = item.object_path.clone();
        let iface = item.iface.clone();
        std::thread::Builder::new()
            .name("astra-tray-context".into())
            .spawn(move || {
                if let Ok(proxy) =
                    Proxy::new(&conn, bus_name.as_str(), object_path.as_str(), iface.as_str())
                {
                    let _ = proxy.call::<_, _, ()>("ContextMenu", &(x, y));
                }
            })
            .ok();
    }
}

pub fn open_tray_menu(service: &str, menu_path: &str, anchor_x: i32) {
    if !send_ctl(&format!("tray-menu\t{service}\t{menu_path}\t{anchor_x}")) {
        spawn_app(
            "astra-shell",
            &["--tray-menu", service, menu_path, &anchor_x.to_string()],
        );
    }
}

#[derive(Clone, Debug)]
struct RegisteredEntry {
    id: String,
    bus_name: String,
    object_path: String,
    owner: String,
    item: Option<TrayItem>,
}

struct WatcherState {
    entries: Mutex<Vec<RegisteredEntry>>,
    hosts: Mutex<Vec<String>>,
    cmd_tx: mpsc::Sender<WorkerCmd>,
    on_change: Box<dyn Fn(Vec<TrayItem>) + Send + Sync>,
}

impl WatcherState {
    fn register_item(&self, service: &str, sender: &str) -> Option<(String, bool)> {
        let (bus_name, object_path) = parse_sni_service(service, sender)?;
        let id = format!("{bus_name}{object_path}");
        let mut entries = self.entries.lock().unwrap();
        let is_new = if let Some(existing) = entries.iter_mut().find(|e| e.id == id) {
            existing.bus_name = bus_name;
            existing.object_path = object_path;
            existing.owner = sender.to_owned();
            false
        } else {
            entries.push(RegisteredEntry {
                id: id.clone(),
                bus_name,
                object_path,
                owner: sender.to_owned(),
                item: None,
            });
            true
        };
        drop(entries);
        let _ = self.cmd_tx.send(WorkerCmd::Refresh(id.clone()));
        Some((id, is_new))
    }

    fn register_host(&self, service: &str, sender: &str) {
        let name = if service.trim().is_empty() {
            sender.to_owned()
        } else {
            service.trim().to_owned()
        };
        let mut hosts = self.hosts.lock().unwrap();
        if !hosts.iter().any(|h| h == &name) {
            hosts.push(name);
        }
    }

    fn registered_ids(&self) -> Vec<String> {
        self.entries
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.id.clone())
            .collect()
    }

    fn notify_ui(&self) {
        let visible: Vec<TrayItem> = self
            .entries
            .lock()
            .unwrap()
            .iter()
            .filter_map(|e| e.item.as_ref())
            .filter(|item| item.is_visible())
            .cloned()
            .collect();
        (self.on_change)(visible);
    }
}

#[derive(Clone)]
struct KdeWatcher {
    state: Arc<WatcherState>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl KdeWatcher {
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let sender = header
            .sender()
            .map(|s| s.as_str().to_owned())
            .unwrap_or_default();
        if let Some((id, is_new)) = self.state.register_item(service, &sender)
            && is_new
        {
            let _ = Self::status_notifier_item_registered(&emitter, &id).await;
        }
        Ok(())
    }

    async fn register_status_notifier_host(
        &self,
        service: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let sender = header
            .sender()
            .map(|s| s.as_str().to_owned())
            .unwrap_or_default();
        self.state.register_host(service, &sender);
        let _ = Self::status_notifier_host_registered(&emitter).await;
        Ok(())
    }

    #[zbus(property)]
    async fn registered_status_notifier_items(&self) -> Vec<String> {
        self.state.registered_ids()
    }

    #[zbus(property)]
    async fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_unregistered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

#[derive(Clone)]
struct FdoWatcher {
    state: Arc<WatcherState>,
}

#[zbus::interface(name = "org.freedesktop.StatusNotifierWatcher")]
impl FdoWatcher {
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let sender = header
            .sender()
            .map(|s| s.as_str().to_owned())
            .unwrap_or_default();
        if let Some((id, is_new)) = self.state.register_item(service, &sender)
            && is_new
        {
            let _ = Self::status_notifier_item_registered(&emitter, &id).await;
        }
        Ok(())
    }

    async fn register_status_notifier_host(
        &self,
        service: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let sender = header
            .sender()
            .map(|s| s.as_str().to_owned())
            .unwrap_or_default();
        self.state.register_host(service, &sender);
        let _ = Self::status_notifier_host_registered(&emitter).await;
        Ok(())
    }

    #[zbus(property)]
    async fn registered_status_notifier_items(&self) -> Vec<String> {
        self.state.registered_ids()
    }

    #[zbus(property)]
    async fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        emitter: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_unregistered(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

enum WorkerCmd {
    Refresh(String),
    RefreshBySenderPath { sender: String, path: String },
    OwnerVanished(String),
}

pub fn parse_sni_service(service: &str, sender: &str) -> Option<(String, String)> {
    let trimmed = service.trim();
    if trimmed.is_empty() {
        let s = sender.trim();
        if s.is_empty() {
            return None;
        }
        return Some((s.to_owned(), "/StatusNotifierItem".to_owned()));
    }
    if trimmed.starts_with('/') {
        let s = sender.trim();
        if s.is_empty() {
            return None;
        }
        return Some((s.to_owned(), trimmed.to_owned()));
    }
    if let Some(idx) = trimmed.find('/') {
        let bus = &trimmed[..idx];
        let path = &trimmed[idx..];
        if bus.is_empty() || path.is_empty() {
            return None;
        }
        return Some((bus.to_owned(), path.to_owned()));
    }
    Some((trimmed.to_owned(), "/StatusNotifierItem".to_owned()))
}

pub fn argb32_pixmap_to_icon(pixmaps: &[(i32, i32, Vec<u8>)]) -> Option<AppIconImage> {
    let best = pixmaps
        .iter()
        .filter(|(w, h, bytes)| {
            *w > 0
                && *h > 0
                && *w <= 512
                && *h <= 512
                && bytes.len() == (*w as usize) * (*h as usize) * 4
        })
        .min_by_key(|(w, h, _)| {
            let dim = (*w).max(*h);
            if dim >= 32 {
                (0u8, dim)
            } else {
                (1u8, -dim)
            }
        })?;
    let (w, h, argb) = best;
    let mut rgba = Vec::with_capacity(argb.len());
    for px in argb.as_chunks::<4>().0 {
        // Network/D-Bus IconPixmap bytes are big-endian ARGB32: [A, R, G, B].
        rgba.extend_from_slice(&[px[1], px[2], px[3], px[0]]);
    }
    AppIconImage::from_rgba(*w as u32, *h as u32, rgba)
}

fn unwrap_structure<'a>(mut val: &'a Value<'a>) -> Option<&'a Structure<'a>> {
    while let Value::Value(inner) = val {
        val = inner.as_ref();
    }
    match val {
        Value::Structure(s) => Some(s),
        _ => None,
    }
}

fn parse_pixmap_array(val: &OwnedValue) -> Vec<(i32, i32, Vec<u8>)> {
    let mut inner: &Value<'_> = val;
    while let Value::Value(v) = inner {
        inner = v.as_ref();
    }
    let Ok(array) = <&zbus::zvariant::Array<'_>>::try_from(inner) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(array.len());
    for item in array.iter() {
        let Some(s) = unwrap_structure(item) else {
            continue;
        };
        let fields = s.fields();
        if fields.len() < 3 {
            continue;
        }
        let Ok(w) = i32::try_from(&fields[0]) else {
            continue;
        };
        let Ok(h) = i32::try_from(&fields[1]) else {
            continue;
        };
        let Ok(bytes) = fields[2].try_clone().and_then(Vec::<u8>::try_from) else {
            continue;
        };
        out.push((w, h, bytes));
    }
    out
}

fn prop_str(props: &HashMap<String, OwnedValue>, key: &str) -> String {
    props
        .get(key)
        .and_then(|v| <&str>::try_from(v).ok())
        .map(|s| s.trim().to_owned())
        .unwrap_or_default()
}

fn prop_bool(props: &HashMap<String, OwnedValue>, key: &str) -> bool {
    props
        .get(key)
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(false)
}

fn prop_menu_path(props: &HashMap<String, OwnedValue>) -> Option<String> {
    let val = props.get("Menu")?;
    let raw = if let Ok(path) = <&zbus::zvariant::ObjectPath<'_>>::try_from(val) {
        path.as_str().to_owned()
    } else if let Ok(s) = <&str>::try_from(val) {
        s.trim().to_owned()
    } else {
        return None;
    };
    if raw.is_empty() || raw == "/" || !raw.starts_with('/') {
        None
    } else {
        Some(raw)
    }
}

fn prop_tooltip(props: &HashMap<String, OwnedValue>) -> (String, String) {
    let Some(val) = props.get("ToolTip") else {
        return (String::new(), String::new());
    };
    let Ok(s) = <&Structure<'_>>::try_from(val) else {
        return (String::new(), String::new());
    };
    let fields = s.fields();
    let title = fields
        .get(2)
        .and_then(|v| <&str>::try_from(v).ok())
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();
    let body = fields
        .get(3)
        .and_then(|v| <&str>::try_from(v).ok())
        .map(|s| s.trim().to_owned())
        .unwrap_or_default();
    (title, body)
}

fn fetch_sni_properties(
    conn: &Connection,
    bus_name: &str,
    object_path: &str,
) -> Option<(String, HashMap<String, OwnedValue>)> {
    let props_proxy = Proxy::new(
        conn,
        bus_name,
        object_path,
        "org.freedesktop.DBus.Properties",
    )
    .ok()?;
    for iface in [KDE_ITEM_IFACE, FDO_ITEM_IFACE] {
        if let Ok(map) =
            props_proxy.call::<_, _, HashMap<String, OwnedValue>>("GetAll", &(iface,))
        {
            return Some((iface.to_owned(), map));
        }
    }
    // Fallback to individual Get calls if GetAll is not supported by an implementation.
    for iface in [KDE_ITEM_IFACE, FDO_ITEM_IFACE] {
        let mut map = HashMap::new();
        let mut any = false;
        for key in [
            "Title",
            "Status",
            "IconName",
            "IconThemePath",
            "IconPixmap",
            "AttentionIconName",
            "AttentionIconPixmap",
            "ItemIsMenu",
            "Menu",
            "ToolTip",
        ] {
            if let Ok(val) = props_proxy.call::<_, _, OwnedValue>("Get", &(iface, key)) {
                map.insert(key.to_owned(), val);
                any = true;
            }
        }
        if any {
            return Some((iface.to_owned(), map));
        }
    }
    None
}

fn resolve_sni_icon(props: &HashMap<String, OwnedValue>, status: &str) -> Option<AppIconImage> {
    let theme_path = prop_str(props, "IconThemePath");
    let theme_dir = (!theme_path.is_empty()).then(|| Path::new(theme_path.as_str()));

    if status.eq_ignore_ascii_case("NeedsAttention") {
        let attn_name = prop_str(props, "AttentionIconName");
        if !attn_name.is_empty()
            && let Some(img) = load_desktop_icon_with_theme_path(&attn_name, theme_dir)
        {
            return Some(img);
        }
        if let Some(val) = props.get("AttentionIconPixmap")
            && let Some(img) = argb32_pixmap_to_icon(&parse_pixmap_array(val))
        {
            return Some(img);
        }
    }

    let icon_name = prop_str(props, "IconName");
    if !icon_name.is_empty()
        && let Some(img) = load_desktop_icon_with_theme_path(&icon_name, theme_dir)
    {
        return Some(img);
    }
    if let Some(val) = props.get("IconPixmap")
        && let Some(img) = argb32_pixmap_to_icon(&parse_pixmap_array(val))
    {
        return Some(img);
    }
    None
}

fn resolve_name_owner(conn: &Connection, bus_name: &str) -> Option<String> {
    if bus_name.starts_with(':') {
        return Some(bus_name.to_owned());
    }
    let dbus = Proxy::new(
        conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    )
    .ok()?;
    dbus.call::<_, _, String>("GetNameOwner", &(bus_name,)).ok()
}

fn refresh_entry(conn: &Connection, state: &WatcherState, id: &str) {
    let entry_info = {
        let entries = state.entries.lock().unwrap();
        entries
            .iter()
            .find(|e| e.id == id)
            .map(|e| (e.bus_name.clone(), e.object_path.clone()))
    };
    let Some((bus_name, object_path)) = entry_info else {
        return;
    };
    let owner = resolve_name_owner(conn, &bus_name);
    let Some((iface, props)) = fetch_sni_properties(conn, &bus_name, &object_path) else {
        return;
    };
    let status = {
        let s = prop_str(&props, "Status");
        if s.is_empty() {
            "Active".to_owned()
        } else {
            s
        }
    };
    let (tt_title, tt_body) = prop_tooltip(&props);
    let mut title = prop_str(&props, "Title");
    if title.is_empty() {
        title = tt_title.clone();
    }
    let tooltip = if !tt_body.is_empty() {
        tt_body
    } else if !tt_title.is_empty() {
        tt_title
    } else {
        title.clone()
    };
    let item = TrayItem {
        id: id.to_owned(),
        bus_name,
        object_path,
        iface,
        title,
        tooltip,
        status: status.clone(),
        item_is_menu: prop_bool(&props, "ItemIsMenu"),
        menu_path: prop_menu_path(&props),
        icon: resolve_sni_icon(&props, &status),
    };

    let mut updated = false;
    {
        let mut entries = state.entries.lock().unwrap();
        if let Some(entry) = entries.iter_mut().find(|e| e.id == id) {
            if let Some(owner_name) = owner {
                entry.owner = owner_name;
            }
            entry.item = Some(item);
            updated = true;
        }
    }
    if updated {
        state.notify_ui();
    }
}

fn emit_unregistered(watcher_conn: &Connection, id: &str) {
    let conn = watcher_conn.inner().clone();
    let id_owned = id.to_owned();
    conn.clone()
        .executor()
        .spawn(
            async move {
                if let Ok(path) = zbus::zvariant::ObjectPath::try_from(WATCHER_PATH) {
                    let emitter = SignalEmitter::new(&conn, path);
                    if let Ok(emitter) = emitter {
                        let _ = KdeWatcher::status_notifier_item_unregistered(&emitter, &id_owned)
                            .await;
                        let _ = FdoWatcher::status_notifier_item_unregistered(&emitter, &id_owned)
                            .await;
                    }
                }
            },
            "tray unregister signal",
        )
        .detach();
}

fn run_worker(
    watcher_conn: Connection,
    state: Arc<WatcherState>,
    cmd_rx: mpsc::Receiver<WorkerCmd>,
) {
    let Ok(conn) = Connection::session() else {
        return;
    };
    while let Ok(cmd) = cmd_rx.recv() {
        match cmd {
            WorkerCmd::Refresh(id) => {
                refresh_entry(&conn, &state, &id);
            }
            WorkerCmd::RefreshBySenderPath { sender, path } => {
                let ids: Vec<String> = {
                    let entries = state.entries.lock().unwrap();
                    entries
                        .iter()
                        .filter(|e| {
                            (e.owner == sender || e.bus_name == sender) && e.object_path == path
                        })
                        .map(|e| e.id.clone())
                        .collect()
                };
                for id in ids {
                    refresh_entry(&conn, &state, &id);
                }
            }
            WorkerCmd::OwnerVanished(name) => {
                let removed: Vec<String> = {
                    let mut entries = state.entries.lock().unwrap();
                    let mut removed = Vec::new();
                    entries.retain(|e| {
                        let matches = e.owner == name || e.bus_name == name;
                        if matches {
                            removed.push(e.id.clone());
                        }
                        !matches
                    });
                    removed
                };
                if !removed.is_empty() {
                    for id in &removed {
                        emit_unregistered(&watcher_conn, id);
                    }
                    state.notify_ui();
                }
            }
        }
    }
}

fn run_signal_listener(cmd_tx: mpsc::Sender<WorkerCmd>) {
    let Ok(conn) = Connection::session() else {
        return;
    };
    let Ok(dbus) = Proxy::new(
        &conn,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
    ) else {
        return;
    };
    for rule in [
        "type='signal',interface='org.freedesktop.DBus',member='NameOwnerChanged'",
        "type='signal',interface='org.kde.StatusNotifierItem'",
        "type='signal',interface='org.freedesktop.StatusNotifierItem'",
    ] {
        if dbus.call::<_, _, ()>("AddMatch", &(rule,)).is_err() {
            return;
        }
    }
    let iter = MessageIterator::from(&conn);
    for msg in iter {
        let Ok(msg) = msg else {
            break;
        };
        let header = msg.header();
        let Some(iface) = header.interface().map(|i| i.as_str()) else {
            continue;
        };
        let Some(member) = header.member().map(|m| m.as_str()) else {
            continue;
        };
        if iface == "org.freedesktop.DBus" && member == "NameOwnerChanged" {
            if let Ok((name, _old_owner, new_owner)) =
                msg.body().deserialize::<(String, String, String)>()
                && new_owner.is_empty()
                && !name.is_empty()
                && cmd_tx.send(WorkerCmd::OwnerVanished(name)).is_err()
            {
                break;
            }
        } else if (iface == KDE_ITEM_IFACE || iface == FDO_ITEM_IFACE)
            && matches!(
                member,
                "NewIcon"
                    | "NewAttentionIcon"
                    | "NewOverlayIcon"
                    | "NewTitle"
                    | "NewToolTip"
                    | "NewStatus"
            )
            && let (Some(sender), Some(path)) = (header.sender(), header.path())
            && cmd_tx
                .send(WorkerCmd::RefreshBySenderPath {
                    sender: sender.as_str().to_owned(),
                    path: path.as_str().to_owned(),
                })
                .is_err()
        {
            break;
        }
    }
}

pub fn start(on_change: impl Fn(Vec<TrayItem>) + Send + Sync + 'static) -> zbus::Result<TrayHandle> {
    let (cmd_tx, cmd_rx) = mpsc::channel();
    let state = Arc::new(WatcherState {
        entries: Mutex::new(Vec::new()),
        hosts: Mutex::new(Vec::new()),
        cmd_tx: cmd_tx.clone(),
        on_change: Box::new(on_change),
    });

    let connection = Builder::session()?
        .serve_at(WATCHER_PATH, KdeWatcher {
            state: Arc::clone(&state),
        })?
        .serve_at(WATCHER_PATH, FdoWatcher {
            state: Arc::clone(&state),
        })?
        .build()?;

    connection.request_name_with_flags(KDE_WATCHER_NAME, RequestNameFlags::DoNotQueue.into())?;
    let _ =
        connection.request_name_with_flags(FDO_WATCHER_NAME, RequestNameFlags::DoNotQueue.into());
    let host_name = format!("org.kde.StatusNotifierHost-{}", std::process::id());
    let _ = connection.request_name_with_flags(host_name.as_str(), RequestNameFlags::DoNotQueue.into());
    state.register_host(&host_name, "");

    let worker_conn = connection.clone();
    std::thread::Builder::new()
        .name("astra-tray-worker".into())
        .spawn(move || run_worker(worker_conn, state, cmd_rx))?;

    std::thread::Builder::new()
        .name("astra-tray-signals".into())
        .spawn(move || run_signal_listener(cmd_tx))?;

    Ok(TrayHandle {
        _connection: connection,
    })
}

pub fn unescape_menu_label(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut chars = raw.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '_' {
            if let Some(&next) = chars.peek() {
                if next == '_' {
                    out.push('_');
                    chars.next();
                }
                continue;
            }
        } else {
            out.push(ch);
        }
    }
    out.trim().to_owned()
}

pub fn parse_dbusmenu_node(id: i32, props: &HashMap<String, OwnedValue>, children: Vec<OwnedValue>) -> DbusMenuNode {
    let visible = props
        .get("visible")
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(true);
    let enabled = props
        .get("enabled")
        .and_then(|v| bool::try_from(v).ok())
        .unwrap_or(true);
    let is_separator = props
        .get("type")
        .and_then(|v| <&str>::try_from(v).ok())
        .is_some_and(|t| t == "separator");
    let label = props
        .get("label")
        .and_then(|v| <&str>::try_from(v).ok())
        .map(unescape_menu_label)
        .unwrap_or_default();
    let checked = props
        .get("toggle-state")
        .and_then(|v| i32::try_from(v).ok())
        .is_some_and(|s| s == 1);
    let mut parsed_children = Vec::with_capacity(children.len());
    for child in children {
        if let Some(s) = unwrap_structure(&child) {
            let fields = s.fields();
            if fields.len() >= 3
                && let Ok(cid) = i32::try_from(&fields[0])
                && let Ok(cprops) = fields[1]
                    .try_clone()
                    .and_then(HashMap::<String, OwnedValue>::try_from)
                && let Ok(cchildren) = fields[2].try_clone().and_then(Vec::<OwnedValue>::try_from)
            {
                parsed_children.push(parse_dbusmenu_node(cid, &cprops, cchildren));
            }
        }
    }
    let has_submenu = props
        .get("children-display")
        .and_then(|v| <&str>::try_from(v).ok())
        .is_some_and(|d| d == "submenu")
        || !parsed_children.is_empty();
    DbusMenuNode {
        id,
        label,
        enabled,
        visible,
        is_separator,
        checked,
        has_submenu,
        children: parsed_children,
    }
}

pub fn fetch_dbusmenu(service: &str, path: &str) -> Result<Vec<DbusMenuNode>, String> {
    fetch_dbusmenu_submenu(service, path, 0)
}

type RawDbusMenuNode = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);
type RawDbusMenuReply = (u32, RawDbusMenuNode);

pub fn fetch_dbusmenu_submenu(
    service: &str,
    path: &str,
    parent_id: i32,
) -> Result<Vec<DbusMenuNode>, String> {
    let conn = Connection::session().map_err(|e| e.to_string())?;
    let proxy = Proxy::new(&conn, service, path, DBUSMENU_IFACE).map_err(|e| e.to_string())?;
    let _ = proxy.call::<_, _, bool>("AboutToShow", &(parent_id,));
    let (_revision, (id, props, children)): RawDbusMenuReply = proxy
        .call("GetLayout", &(parent_id, -1i32, Vec::<String>::new()))
        .map_err(|e| e.to_string())?;
    let root = parse_dbusmenu_node(id, &props, children);
    Ok(root.children)
}

pub fn activate_dbusmenu_item(service: &str, path: &str, id: i32) {
    let service = service.to_owned();
    let path = path.to_owned();
    std::thread::Builder::new()
        .name("astra-dbusmenu-event".into())
        .spawn(move || {
            let Ok(conn) = Connection::session() else {
                return;
            };
            let Ok(proxy) = Proxy::new(&conn, service.as_str(), path.as_str(), DBUSMENU_IFACE)
            else {
                return;
            };
            let ts = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_secs() as u32);
            let _ = proxy.call::<_, _, ()>("Event", &(id, "clicked", Value::from(0i32), ts));
        })
        .ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_four_sni_service_string_forms() {
        assert_eq!(
            parse_sni_service("", ":1.42"),
            Some((":1.42".into(), "/StatusNotifierItem".into()))
        );
        assert_eq!(
            parse_sni_service("/org/ayatana/NotificationItem/nm_applet/Menu", ":1.42"),
            Some((
                ":1.42".into(),
                "/org/ayatana/NotificationItem/nm_applet/Menu".into()
            ))
        );
        assert_eq!(
            parse_sni_service("org.kde.StatusNotifierItem-123-1/StatusNotifierItem", ":1.42"),
            Some((
                "org.kde.StatusNotifierItem-123-1".into(),
                "/StatusNotifierItem".into()
            ))
        );
        assert_eq!(
            parse_sni_service("org.kde.StatusNotifierItem-123-1", ":1.42"),
            Some((
                "org.kde.StatusNotifierItem-123-1".into(),
                "/StatusNotifierItem".into()
            ))
        );
        assert_eq!(parse_sni_service("", ""), None);
        assert_eq!(parse_sni_service("/StatusNotifierItem", ""), None);
    }

    #[test]
    fn converts_big_endian_argb32_pixmaps_and_picks_best_size() {
        // 16x16 blue + 32x32 red + 64x64 green -> picks 32x32 red (>=32 smallest).
        let make_argb = |dim: usize, a: u8, r: u8, g: u8, b: u8| -> Vec<u8> {
            [a, r, g, b].repeat(dim * dim)
        };
        let pixmaps = vec![
            (16, 16, make_argb(16, 255, 0, 0, 255)),
            (32, 32, make_argb(32, 255, 255, 10, 20)),
            (64, 64, make_argb(64, 255, 0, 255, 0)),
        ];
        let img = argb32_pixmap_to_icon(&pixmaps).expect("valid pixmap converts");
        assert_eq!((img.width(), img.height()), (32, 32));
        // Invalid dimensions are ignored cleanly.
        assert!(argb32_pixmap_to_icon(&[(0, 16, vec![]), (16, 16, vec![0; 4])]).is_none());
    }

    #[test]
    fn unescapes_gtk_and_qt_mnemonic_underscores() {
        assert_eq!(unescape_menu_label("_Open"), "Open");
        assert_eq!(unescape_menu_label("Open _Settings"), "Open Settings");
        assert_eq!(unescape_menu_label("foo__bar"), "foo_bar");
        assert_eq!(unescape_menu_label("_Save __As"), "Save _As");
    }

    #[test]
    fn parses_dbusmenu_tree_with_separators_toggles_and_submenus() {
        let ov = |v: Value<'_>| OwnedValue::try_from(v).unwrap();
        let sep_props = HashMap::from([("type".to_owned(), ov(Value::from("separator")))]);
        let child_props = HashMap::from([
            ("label".to_owned(), ov(Value::from("_Toggle Me"))),
            ("toggle-state".to_owned(), ov(Value::from(1i32))),
            ("enabled".to_owned(), ov(Value::from(true))),
        ]);
        let child_val = ov(Value::from((
            10i32,
            child_props,
            Vec::<OwnedValue>::new(),
        )));
        let sub_props = HashMap::from([
            ("label".to_owned(), ov(Value::from("Sub_menu"))),
            ("children-display".to_owned(), ov(Value::from("submenu"))),
        ]);
        let sub_val = ov(Value::from((2i32, sub_props, vec![child_val])));
        let sep_val = ov(Value::from((1i32, sep_props, Vec::<OwnedValue>::new())));

        let root = parse_dbusmenu_node(0, &HashMap::new(), vec![sep_val, sub_val]);
        assert_eq!(root.children.len(), 2);
        assert!(root.children[0].is_separator);
        assert!(root.children[1].has_submenu);
        assert_eq!(root.children[1].label, "Submenu");
        assert_eq!(root.children[1].children.len(), 1);
        assert!(root.children[1].children[0].checked);
        assert_eq!(root.children[1].children[0].label, "Toggle Me");
    }

    #[test]
    fn parses_owned_value_a_iiay_pixmap_array() {
        let argb = [255u8, 12, 34, 56].repeat(16 * 16);
        let val = OwnedValue::try_from(Value::from(vec![(16i32, 16i32, argb)])).unwrap();
        let parsed = parse_pixmap_array(&val);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].0, 16);
        assert_eq!(parsed[0].1, 16);
        let icon = argb32_pixmap_to_icon(&parsed).expect("decodes a(iiay)");
        assert_eq!((icon.width(), icon.height()), (16, 16));
    }

    #[test]
    fn live_sni_watcher_registers_refreshes_fetches_menu_and_cleans_up_on_disconnect() {
        use std::sync::mpsc;
        use std::time::Duration;

        if Connection::session().is_err() {
            return;
        }

        struct MockItem {
            title: Arc<Mutex<String>>,
            status: Arc<Mutex<String>>,
        }

        #[zbus::interface(name = "org.kde.StatusNotifierItem")]
        impl MockItem {
            #[zbus(property)]
            async fn title(&self) -> String {
                self.title.lock().unwrap().clone()
            }

            #[zbus(property)]
            async fn status(&self) -> String {
                self.status.lock().unwrap().clone()
            }

            #[zbus(property)]
            async fn icon_name(&self) -> String {
                String::new()
            }

            #[zbus(property)]
            async fn icon_pixmap(&self) -> Vec<(i32, i32, Vec<u8>)> {
                vec![(32, 32, [255u8, 255, 80, 40].repeat(32 * 32))]
            }

            #[zbus(property)]
            async fn item_is_menu(&self) -> bool {
                false
            }

            #[zbus(property)]
            async fn menu(&self) -> zbus::zvariant::OwnedObjectPath {
                zbus::zvariant::OwnedObjectPath::try_from("/MenuBar").unwrap()
            }

            #[zbus(signal)]
            async fn new_title(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;

            #[zbus(signal)]
            async fn new_status(
                emitter: &SignalEmitter<'_>,
                status: &str,
            ) -> zbus::Result<()>;
        }

        struct MockMenu;

        #[zbus::interface(name = "com.canonical.dbusmenu")]
        impl MockMenu {
            async fn about_to_show(&self, _id: i32) -> bool {
                false
            }

            async fn get_layout(
                &self,
                _parent_id: i32,
                _recursion_depth: i32,
                _property_names: Vec<String>,
            ) -> (
                u32,
                (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>),
            ) {
                let ov = |v: Value<'_>| OwnedValue::try_from(v).unwrap();
                let item_props = HashMap::from([
                    ("label".to_owned(), ov(Value::from("_Open App"))),
                    ("enabled".to_owned(), ov(Value::from(true))),
                ]);
                let sep_props =
                    HashMap::from([("type".to_owned(), ov(Value::from("separator")))]);
                let toggle_props = HashMap::from([
                    ("label".to_owned(), ov(Value::from("Mute"))),
                    ("toggle-state".to_owned(), ov(Value::from(1i32))),
                ]);
                let children = vec![
                    ov(Value::from((1i32, item_props, Vec::<OwnedValue>::new()))),
                    ov(Value::from((2i32, sep_props, Vec::<OwnedValue>::new()))),
                    ov(Value::from((3i32, toggle_props, Vec::<OwnedValue>::new()))),
                ];
                (1, (0, HashMap::new(), children))
            }
        }

        let (tx, rx) = mpsc::channel::<Vec<TrayItem>>();
        let Ok(handle) = start(move |items| {
            let _ = tx.send(items);
        }) else {
            return;
        };

        let title = Arc::new(Mutex::new("Demo Tray".to_owned()));
        let status = Arc::new(Mutex::new("Active".to_owned()));
        let mock_conn = Builder::session()
            .unwrap()
            .serve_at(
                "/StatusNotifierItem",
                MockItem {
                    title: Arc::clone(&title),
                    status: Arc::clone(&status),
                },
            )
            .unwrap()
            .serve_at("/MenuBar", MockMenu)
            .unwrap()
            .build()
            .unwrap();

        let watcher = Proxy::new(
            &mock_conn,
            KDE_WATCHER_NAME,
            WATCHER_PATH,
            KDE_WATCHER_NAME,
        )
        .unwrap();
        watcher
            .call::<_, _, ()>("RegisterStatusNotifierItem", &("/StatusNotifierItem",))
            .unwrap();

        let items = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].title, "Demo Tray");
        assert!(items[0].icon.is_some());
        assert_eq!(items[0].menu_path.as_deref(), Some("/MenuBar"));
        assert!(items[0].id.ends_with("/StatusNotifierItem"));

        // Real D-Bus wire GetLayout decoding.
        let menu_nodes =
            fetch_dbusmenu(&items[0].bus_name, items[0].menu_path.as_deref().unwrap()).unwrap();
        assert_eq!(menu_nodes.len(), 3);
        assert_eq!(menu_nodes[0].label, "Open App");
        assert!(menu_nodes[1].is_separator);
        assert_eq!(menu_nodes[2].label, "Mute");
        assert!(menu_nodes[2].checked);

        // Signal update: Passive hides the item.
        *status.lock().unwrap() = "Passive".to_owned();
        let emitter = SignalEmitter::new(mock_conn.inner(), "/StatusNotifierItem").unwrap();
        zbus::block_on(MockItem::new_status(&emitter, "Passive")).unwrap();
        let updated = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(updated.is_empty());

        // Returning to Active restores it.
        *status.lock().unwrap() = "Active".to_owned();
        *title.lock().unwrap() = "Demo Updated".to_owned();
        zbus::block_on(MockItem::new_status(&emitter, "Active")).unwrap();
        let restored = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored[0].title, "Demo Updated");

        // Disconnecting mock client removes it via NameOwnerChanged.
        drop(emitter);
        drop(watcher);
        drop(mock_conn);
        let cleared = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(cleared.is_empty());

        drop(handle);
    }
}
