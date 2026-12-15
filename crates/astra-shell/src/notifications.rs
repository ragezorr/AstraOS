use std::{
    collections::{HashMap, VecDeque},
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    time::{Duration, Instant},
};

use zbus::{
    blocking::{Connection, Proxy, connection::Builder},
    fdo::{self, RequestNameFlags},
    object_server::SignalEmitter,
    zvariant::{OwnedValue, Structure},
};

use crate::sys::send_ctl;

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
const CENTER: &str = "org.astraos.NotificationCenter";
const MAX_HISTORY: usize = 64;
const MAX_BANNERS: usize = 3;
const BANNER_DURATION: Duration = Duration::from_secs(5);
const BANNER_RESUME_GRACE: Duration = Duration::from_secs(3);

// Wire types shared by the panel service and the two layer-shell clients.
type Actions = Vec<(String, String)>;
pub type Notice = (u32, String, String, String, u64, Actions);

fn parse_actions(pairs: &[&str]) -> Actions {
    // Keep room for the default click even if it follows the visible buttons.
    let mut actions = Actions::new();
    let mut buttons = 0;
    for &[key, title] in pairs.as_chunks::<2>().0 {
        if key.is_empty() || key.len() > 256 || actions.iter().any(|(k, _)| k == key) {
            continue;
        }
        let label: String = title
            .chars()
            .filter(|c| !c.is_control())
            .take(120)
            .collect();
        if key != "default" {
            if buttons >= 3 || label.trim().is_empty() {
                continue;
            }
            buttons += 1;
        }
        actions.push((key.to_owned(), label));
    }
    actions
}

pub fn now_seconds() -> u64 {
    std::time::SystemTime::UNIX_EPOCH
        .elapsed()
        .unwrap_or_default()
        .as_secs()
}
pub type Snapshot = (bool, Vec<Notice>, Vec<Notice>);

struct Entry {
    notice: Notice,
    icon: String,
    temp_icon: Option<PathBuf>,
    expires: Option<Instant>,
    active: bool,
    transient: bool,
    resident: bool,
}

impl Drop for Entry {
    fn drop(&mut self) {
        if let Some(path) = self.temp_icon.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn save_hint_image_data(id: u32, hints: &HashMap<&str, OwnedValue>) -> Option<PathBuf> {
    let val = hints
        .get("image-data")
        .or_else(|| hints.get("image_data"))
        .or_else(|| hints.get("icon_data"))?;
    let s: &Structure<'_> = val.downcast_ref().ok()?;
    let fields = s.fields();
    if fields.len() < 7 {
        return None;
    }
    let width = i32::try_from(&fields[0]).ok()?;
    let height = i32::try_from(&fields[1]).ok()?;
    let rowstride = i32::try_from(&fields[2]).ok()?;
    let has_alpha = bool::try_from(&fields[3]).ok()?;
    let bits_per_sample = i32::try_from(&fields[4]).ok()?;
    let channels = i32::try_from(&fields[5]).ok()?;
    if !(1..=1024).contains(&width)
        || !(1..=1024).contains(&height)
        || bits_per_sample != 8
        || channels != if has_alpha { 4 } else { 3 }
        || rowstride < width * channels
    {
        return None;
    }
    let bytes: Vec<u8> = Vec::try_from(fields[6].try_clone().ok()?).ok()?;
    let (w, h, stride, ch) = (
        width as usize,
        height as usize,
        rowstride as usize,
        channels as usize,
    );
    if bytes.len() < (h - 1) * stride + w * ch {
        return None;
    }
    let mut rgba = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        let row = &bytes[y * stride..y * stride + w * ch];
        if has_alpha {
            rgba.extend_from_slice(row);
        } else {
            for px in row.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
        }
    }
    let base = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("astra-notify-icons");
    let path = base.join(format!("notice-{id}.png"));
    astra_ui::save_rgba_png(&path, width as u32, height as u32, &rgba).ok()?;
    Some(path)
}

fn build_icon_candidates(
    temp_icon: Option<&PathBuf>,
    app_icon: &str,
    hints: &HashMap<&str, OwnedValue>,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut push = |raw: &str| {
        let clean: String = raw
            .trim()
            .chars()
            .filter(|c| !c.is_control())
            .take(512)
            .collect();
        if !clean.is_empty() && !parts.iter().any(|p| p == &clean) {
            parts.push(clean);
        }
    };
    if let Some(path) = temp_icon
        && let Some(s) = path.to_str()
    {
        push(s);
    }
    for key in ["image-path", "image_path"] {
        if let Some(val) = hints.get(key)
            && let Ok(s) = <&str>::try_from(val)
        {
            push(s);
        }
    }
    push(app_icon);
    if let Some(val) = hints.get("desktop-entry")
        && let Ok(s) = <&str>::try_from(val)
    {
        push(s);
    }
    parts.join("\t")
}

#[derive(Default)]
struct History {
    entries: VecDeque<Entry>,
    banners: Vec<(u32, Instant)>,
    paused: Option<Instant>,
    dnd: bool,
    next_id: u32,
}

impl History {
    fn push_banner(&mut self, id: u32, until: Instant) {
        self.banners.retain(|&(shown, _)| shown != id);
        self.banners.insert(0, (id, until));
        self.banners.truncate(MAX_BANNERS);
    }

    fn set_banner_paused(&mut self, paused: bool, now: Instant) -> bool {
        match (paused, self.paused) {
            (true, None) => {
                self.paused = Some(now);
                true
            }
            (false, Some(since)) => {
                self.paused = None;
                let elapsed = now.saturating_duration_since(since);
                let min_until = now + BANNER_RESUME_GRACE;
                for (_, deadline) in &mut self.banners {
                    *deadline = (*deadline + elapsed).max(min_until);
                }
                true
            }
            _ => false,
        }
    }

    fn invoke(&mut self, id: u32, key: &str) -> Option<bool> {
        let entry = self.entries.iter().find(|entry| {
            entry.active && entry.notice.0 == id && entry.notice.5.iter().any(|(k, _)| k == key)
        })?;
        let close = !entry.resident;
        if close {
            self.remove(id);
        } else {
            self.banners.retain(|&(shown, _)| shown != id);
        }
        Some(close)
    }

    fn remove(&mut self, id: u32) -> Option<Entry> {
        let index = self.entries.iter().position(|entry| entry.notice.0 == id)?;
        self.banners.retain(|&(shown, _)| shown != id);
        self.entries.remove(index)
    }

    fn remove_group(&mut self, app: &str) -> Vec<Entry> {
        let mut removed = Vec::new();
        let mut idx = 0;
        while idx < self.entries.len() {
            if self.entries[idx].notice.1 == app {
                if let Some(entry) = self.entries.remove(idx) {
                    self.banners.retain(|&(shown, _)| shown != entry.notice.0);
                    removed.push(entry);
                }
            } else {
                idx += 1;
            }
        }
        removed
    }

    fn close(&mut self, now: Instant) -> (bool, Vec<u32>) {
        let mut expired = Vec::new();
        self.entries.retain_mut(|entry| {
            if entry.expires.is_some_and(|deadline| deadline <= now) {
                entry.expires = None;
                entry.active = false;
                entry.notice.5.clear();
                expired.push(entry.notice.0);
                !entry.transient
            } else {
                true
            }
        });
        let before = self.banners.len();
        let paused = self.paused.is_some();
        self.banners
            .retain(|&(id, deadline)| !expired.contains(&id) && (paused || deadline > now));
        let hide = self.banners.len() != before;
        (hide || !expired.is_empty(), expired)
    }

    fn next_deadline(&self) -> Option<Instant> {
        let banner_deadlines = if self.paused.is_some() {
            None
        } else {
            self.banners.iter().map(|&(_, deadline)| deadline).min()
        };
        self.entries
            .iter()
            .filter_map(|entry| entry.expires)
            .chain(banner_deadlines)
            .min()
    }
}

struct Shared {
    history: Mutex<History>,
    timer: Condvar,
    on_count: Box<dyn Fn(usize, bool) + Send + Sync>,
}

#[derive(Clone)]
struct Store(Arc<Shared>);

impl Store {
    fn update<R>(&self, f: impl FnOnce(&mut History) -> R) -> R {
        let mut state = self.0.history.lock().unwrap();
        let before = state.entries.len();
        let before_dnd = state.dnd;
        let result = f(&mut state);
        if before != state.entries.len() || before_dnd != state.dnd {
            (self.0.on_count)(state.entries.len(), state.dnd);
        }
        self.0.timer.notify_one();
        result
    }

    fn run_timer(self, bus: Connection) {
        let Shared {
            history,
            timer,
            on_count,
        } = &*self.0;
        let mut state = history.lock().unwrap();
        loop {
            let Some(deadline) = state.next_deadline() else {
                state = timer.wait(state).unwrap();
                continue;
            };
            let now = Instant::now();
            if deadline > now {
                state = timer.wait_timeout(state, deadline - now).unwrap().0;
                continue;
            }
            let before = state.entries.len();
            let before_dnd = state.dnd;
            let (changed, expired) = state.close(now);
            if before != state.entries.len() || before_dnd != state.dnd {
                on_count(state.entries.len(), state.dnd);
            }
            drop(state);
            for id in expired {
                let _ =
                    bus.emit_signal(None::<&str>, PATH, NAME, "NotificationClosed", &(id, 1u32));
            }
            if changed {
                let _ = bus.emit_signal(None::<&str>, PATH, CENTER, "Changed", &());
            }
            state = history.lock().unwrap();
        }
    }
}

struct Notifications(Store);

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Notifications {
    fn get_capabilities(&self) -> Vec<&str> {
        vec!["actions", "body", "persistence"]
    }

    #[zbus(out_args("name", "vendor", "version", "spec_version"))]
    fn get_server_information(&self) -> (&str, &str, &str, &str) {
        ("AstraOS", "AstraOS", env!("CARGO_PKG_VERSION"), "1.2")
    }

    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<&str>,
        hints: HashMap<&str, OwnedValue>,
        expire_timeout: i32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> u32 {
        let hint = |name: &str| {
            hints
                .get(name)
                .and_then(|value| bool::try_from(value).ok())
                .unwrap_or(false)
        };
        let transient = hint("transient");
        let resident = hint("resident");
        let actions = parse_actions(&actions);
        let now = Instant::now();
        let (id, show, evicted) = self.0.update(|history| {
            let id = if history
                .entries
                .iter()
                .any(|entry| entry.active && entry.notice.0 == replaces_id)
            {
                history.remove(replaces_id);
                replaces_id
            } else {
                loop {
                    history.next_id = history.next_id.wrapping_add(1).max(1);
                    if !history
                        .entries
                        .iter()
                        .any(|entry| entry.notice.0 == history.next_id)
                    {
                        break history.next_id;
                    }
                }
            };
            let temp_icon = save_hint_image_data(id, &hints);
            let icon = build_icon_candidates(temp_icon.as_ref(), app_icon, &hints);
            let expires = match expire_timeout {
                0 => None,
                1.. => Some(now + Duration::from_millis(expire_timeout as u64)),
                _ if transient => Some(now + BANNER_DURATION),
                _ => None,
            };
            history.entries.push_front(Entry {
                notice: (
                    id,
                    app_name
                        .chars()
                        .filter(|ch| !ch.is_control())
                        .take(120)
                        .collect(),
                    summary
                        .chars()
                        .filter(|ch| !ch.is_control())
                        .take(240)
                        .collect(),
                    body.chars()
                        .filter(|&ch| ch == '\n' || !ch.is_control())
                        .take(4096)
                        .collect(),
                    now_seconds(),
                    actions,
                ),
                icon,
                temp_icon,
                expires,
                active: true,
                transient,
                resident,
            });
            let evicted = (history.entries.len() > MAX_HISTORY)
                .then(|| history.entries.pop_back().unwrap())
                .filter(|entry| entry.active)
                .map(|entry| entry.notice.0);
            if !history.dnd {
                let until =
                    expires.map_or(now + BANNER_DURATION, |at| at.min(now + BANNER_DURATION));
                history.push_banner(id, until);
            }
            (id, !history.dnd, evicted)
        });
        if let Some(evicted) = evicted {
            let _ = Self::notification_closed(&emitter, evicted, 4).await;
        }
        if show {
            send_ctl("notification-banner");
        }
        let _ = Center::changed(&emitter).await;
        id
    }

    async fn close_notification(
        &self,
        id: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let removed = self.0.update(|history| {
            if history
                .entries
                .iter()
                .any(|entry| entry.active && entry.notice.0 == id)
            {
                history.remove(id)
            } else {
                None
            }
        });
        if removed.is_none() {
            return Err(fdo::Error::Failed(String::new()));
        }
        Self::notification_closed(&emitter, id, 3).await?;
        Center::changed(&emitter).await?;
        Ok(())
    }

    #[zbus(signal)]
    async fn action_invoked(
        emitter: &SignalEmitter<'_>,
        id: u32,
        action_key: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;
}

struct Center(Store);

#[zbus::interface(name = "org.astraos.NotificationCenter")]
impl Center {
    fn do_not_disturb(&self) -> bool {
        self.0.0.history.lock().unwrap().dnd
    }

    #[zbus(out_args("do_not_disturb", "history", "banner"))]
    fn snapshot(&self) -> Snapshot {
        let history = self.0.0.history.lock().unwrap();
        let entries = history
            .entries
            .iter()
            .map(|entry| entry.notice.clone())
            .collect();
        let now = Instant::now();
        let paused = history.paused.is_some();
        let banner = history
            .banners
            .iter()
            .filter(|&&(_, until)| paused || until > now)
            .filter_map(|&(id, _)| history.entries.iter().find(|entry| entry.notice.0 == id))
            .map(|entry| entry.notice.clone())
            .collect();
        (history.dnd, entries, banner)
    }

    fn icons(&self) -> HashMap<u32, String> {
        let history = self.0.0.history.lock().unwrap();
        history
            .entries
            .iter()
            .filter(|entry| !entry.icon.is_empty())
            .map(|entry| (entry.notice.0, entry.icon.clone()))
            .collect()
    }

    async fn toggle_do_not_disturb(
        &self,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> bool {
        let dnd = self.0.update(|history| {
            history.dnd = !history.dnd;
            if history.dnd {
                history.banners.clear();
            }
            history.dnd
        });
        let _ = Self::changed(&emitter).await;
        dnd
    }

    async fn invoke(
        &self,
        id: u32,
        key: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        if let Some(close) = self.0.update(|history| history.invoke(id, key)) {
            if key == "astra-open-updates" {
                crate::sys::spawn_app("astra-settings", &["--section", "updates"]);
            }
            Notifications::action_invoked(&emitter, id, key).await?;
            if close {
                Notifications::notification_closed(&emitter, id, 2).await?;
            }
            Self::changed(&emitter).await?;
        }
        Ok(())
    }

    async fn dismiss(
        &self,
        id: u32,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        if let Some(entry) = self.0.update(|history| history.remove(id)) {
            if entry.active {
                Notifications::notification_closed(&emitter, id, 2).await?;
            }
            Self::changed(&emitter).await?;
        }
        Ok(())
    }

    fn set_banner_paused(&self, paused: bool) {
        self.0
            .update(|history| history.set_banner_paused(paused, Instant::now()));
    }

    async fn dismiss_group(
        &self,
        app: &str,
        #[zbus(signal_emitter)] emitter: SignalEmitter<'_>,
    ) -> fdo::Result<()> {
        let removed = self.0.update(|history| history.remove_group(app));
        if !removed.is_empty() {
            for entry in removed.into_iter().filter(|entry| entry.active) {
                Notifications::notification_closed(&emitter, entry.notice.0, 2).await?;
            }
            Self::changed(&emitter).await?;
        }
        Ok(())
    }

    async fn clear(&self, #[zbus(signal_emitter)] emitter: SignalEmitter<'_>) -> fdo::Result<()> {
        let removed = self.0.update(|history| {
            history.banners.clear();
            history.paused = None;
            std::mem::take(&mut history.entries)
        });
        for entry in removed.into_iter().filter(|entry| entry.active) {
            Notifications::notification_closed(&emitter, entry.notice.0, 2).await?;
        }
        Self::changed(&emitter).await?;
        Ok(())
    }

    #[zbus(signal)]
    async fn changed(emitter: &SignalEmitter<'_>) -> zbus::Result<()>;
}

pub fn start(on_count: impl Fn(usize, bool) + Send + Sync + 'static) -> zbus::Result<Connection> {
    let store = Store(Arc::new(Shared {
        history: Mutex::default(),
        timer: Condvar::new(),
        on_count: Box::new(on_count),
    }));
    let connection = Builder::session()?
        .serve_at(PATH, Notifications(store.clone()))?
        .serve_at(PATH, Center(store.clone()))?
        .build()?;
    connection.request_name_with_flags(NAME, RequestNameFlags::DoNotQueue.into())?;
    let bus = connection.clone();
    std::thread::Builder::new()
        .name("astra-notifications".into())
        .spawn(move || store.run_timer(bus))?;
    Ok(connection)
}

/// Route system messages through the same DND, expiry and history rules as applications.
pub fn send_system(bus: &Connection, app: String, summary: String, body: String) {
    send_system_inner(bus, app, summary, body, Vec::new());
}

/// Route a system notification with one clickable action button through the NotificationCenter.
pub fn send_system_with_action(
    bus: &Connection,
    app: String,
    summary: String,
    body: String,
    action_key: &str,
    action_label: &str,
) {
    send_system_inner(
        bus,
        app,
        summary,
        body,
        vec![action_key.to_owned(), action_label.to_owned()],
    );
}

fn send_system_inner(
    bus: &Connection,
    app: String,
    summary: String,
    body: String,
    actions: Vec<String>,
) {
    let bus = bus.inner().clone();
    bus.executor()
        .spawn(
            {
                let bus = bus.clone();
                async move {
                    let args = (
                        app,
                        0u32,
                        "",
                        summary,
                        body,
                        actions,
                        HashMap::<&str, OwnedValue>::new(),
                        -1i32,
                    );
                    if let Err(err) = bus
                        .call_method(Some(NAME), PATH, Some(NAME), "Notify", &args)
                        .await
                    {
                        eprintln!("astra-shell system notification: {err}");
                    }
                }
            },
            "system notification",
        )
        .detach();
}

pub fn proxy() -> zbus::Result<Proxy<'static>> {
    Proxy::new_owned(Connection::session()?, NAME, PATH, CENTER)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expiration_hides_banner_and_retains_only_nontransient_history() {
        let now = Instant::now();
        let mut history = History {
            banners: vec![(1, now)],
            ..History::default()
        };
        for (id, transient) in [(1, false), (2, true)] {
            history.entries.push_back(Entry {
                notice: (
                    id,
                    String::new(),
                    String::new(),
                    String::new(),
                    now_seconds(),
                    parse_actions(&["default", "Activate"]),
                ),
                expires: Some(now),
                icon: String::new(),
                temp_icon: None,
                active: true,
                transient,
                resident: false,
            });
        }
        assert_eq!(history.close(now), (true, vec![1, 2]));
        assert_eq!(history.entries.len(), 1);
        assert!(!history.entries[0].active);
        assert!(history.entries[0].notice.5.is_empty());
        assert_eq!(history.invoke(1, "default"), None);
        assert!(history.banners.is_empty());
        assert!(history.next_deadline().is_none());
    }

    #[test]
    fn only_offered_actions_can_be_invoked_and_resident_notices_remain() {
        let actions = parse_actions(&["0", "Read", "0", "Duplicate", "default", "", "odd"]);
        assert_eq!(actions.len(), 2);
        let mut history = History::default();
        history.entries.push_back(Entry {
            notice: (
                7,
                String::new(),
                String::new(),
                String::new(),
                now_seconds(),
                actions,
            ),
            expires: None,
            icon: String::new(),
            temp_icon: None,
            active: true,
            transient: false,
            resident: true,
        });
        history.push_banner(7, Instant::now() + BANNER_DURATION);
        assert_eq!(history.invoke(7, "other"), None);
        assert!(!history.banners.is_empty());
        assert_eq!(history.invoke(7, "0"), Some(false));
        assert!(history.banners.is_empty());
        history.entries[0].resident = false;
        assert_eq!(history.invoke(7, "default"), Some(true));
        assert_eq!(history.invoke(7, "default"), None);
        assert!(history.entries.is_empty());
    }

    #[test]
    fn multi_banner_stack_caps_at_three_and_pauses_on_hover() {
        let now = Instant::now();
        let mut history = History::default();
        for id in 1..=4 {
            history.push_banner(id, now + Duration::from_secs(2));
        }
        assert_eq!(history.banners.len(), MAX_BANNERS);
        assert_eq!(history.banners[0].0, 4);
        assert!(history.set_banner_paused(true, now));
        assert_eq!(
            history.close(now + Duration::from_secs(10)),
            (false, vec![])
        );
        assert_eq!(history.banners.len(), MAX_BANNERS);
        assert!(history.set_banner_paused(false, now + Duration::from_secs(10)));
        assert!(
            history
                .banners
                .iter()
                .all(|&(_, dl)| dl > now + Duration::from_secs(10))
        );
    }

    #[test]
    fn extracts_image_data_hint_and_prioritizes_icon_candidates() {
        let pixels = [24u8, 128, 255, 255].repeat(8 * 8);
        let raw = zbus::zvariant::Value::from((8i32, 8i32, 32i32, true, 8i32, 4i32, pixels));
        let mut hints: HashMap<&str, OwnedValue> = HashMap::new();
        hints.insert("image-data", raw.try_into().unwrap());
        hints.insert(
            "image-path",
            zbus::zvariant::Value::from("file:///tmp/custom.png")
                .try_into()
                .unwrap(),
        );
        hints.insert(
            "desktop-entry",
            zbus::zvariant::Value::from("google-chrome")
                .try_into()
                .unwrap(),
        );

        let temp = save_hint_image_data(999_001, &hints).expect("saves image-data PNG");
        let img = astra_ui::load_icon_from_path(&temp).expect("saved PNG decodes cleanly");
        assert_eq!((img.width(), img.height()), (8, 8));

        let candidates = build_icon_candidates(Some(&temp), "telegram", &hints);
        let parts: Vec<&str> = candidates.split('\t').collect();
        assert_eq!(parts.len(), 4);
        assert_eq!(parts[0], temp.to_str().unwrap());
        assert_eq!(parts[1], "file:///tmp/custom.png");
        assert_eq!(parts[2], "telegram");
        assert_eq!(parts[3], "google-chrome");
        let _ = std::fs::remove_file(temp);
    }
}
