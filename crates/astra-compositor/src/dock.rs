use std::{
    collections::BTreeMap,
    fmt::Write as FmtWrite,
    io::Write,
    os::unix::net::UnixStream,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, Instant},
};

use smithay::{
    desktop::Window,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::{
        compositor::with_states,
        shell::xdg::{ToplevelSurface, XdgToplevelSurfaceData},
    },
};

use crate::state::{Astra, work_area};

pub(crate) const DOCK_NAMESPACE: &str = "astra-dock";

#[derive(Clone, Copy, PartialEq, Eq)]
enum DockApp {
    Files,
    Terminal,
    Settings,
}

impl DockApp {
    const ALL: [Self; 3] = [Self::Files, Self::Terminal, Self::Settings];

    fn key(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Terminal => "terminal",
            Self::Settings => "settings",
        }
    }

    fn app_id(self) -> &'static str {
        match self {
            Self::Files => "org.astraos.Files",
            Self::Terminal => "org.astraos.Terminal",
            Self::Settings => "org.astraos.Settings",
        }
    }

    fn program(self) -> &'static str {
        match self {
            Self::Files => "astra-files",
            Self::Terminal => "astra-terminal",
            Self::Settings => "astra-settings",
        }
    }

    fn of(surface: &ToplevelSurface) -> Option<Self> {
        with_states(surface.wl_surface(), |states| {
            let data = states
                .data_map
                .get::<XdgToplevelSurfaceData>()?
                .lock()
                .ok()?;
            Self::ALL
                .into_iter()
                .find(|app| data.app_id.as_deref() == Some(app.app_id()))
        })
    }
}

fn sanitize_key(raw: &str) -> String {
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

fn friendly_label(app_id: &str, title: &str) -> String {
    let id_l = app_id.trim().to_lowercase();
    if id_l == "org.astraos.about" {
        return "About AstraOS".to_owned();
    }
    if id_l == "org.astraos.installer" {
        return "Install AstraOS".to_owned();
    }
    let trimmed_id = app_id.trim();
    if !trimmed_id.is_empty() {
        let seg = trimmed_id.rsplit('.').next().unwrap_or(trimmed_id);
        let seg = seg.strip_prefix("astra-").unwrap_or(seg);
        let mut chars = seg.chars();
        if let Some(first) = chars.next() {
            return format!("{}{}", first.to_uppercase(), chars.as_str());
        }
    }
    let trimmed_title = title.trim();
    if !trimmed_title.is_empty() {
        return trimmed_title.chars().take(28).collect();
    }
    "Application".to_owned()
}

pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn dynamic_app_identity(surface: &ToplevelSurface) -> Option<(String, String)> {
    if DockApp::of(surface).is_some() {
        return None;
    }
    with_states(surface.wl_surface(), |states| {
        let data = states
            .data_map
            .get::<XdgToplevelSurfaceData>()?
            .lock()
            .ok()?;
        let app_id = data.app_id.as_deref().unwrap_or("").trim();
        let title = data.title.as_deref().unwrap_or("").trim();
        if app_id.is_empty() && title.is_empty() {
            return None;
        }
        let key_src = if !app_id.is_empty() { app_id } else { title };
        let key = sanitize_key(key_src);
        let label = friendly_label(app_id, title);
        Some((key, label))
    })
}

fn matches_app(surface: &ToplevelSurface, key: &str) -> bool {
    if let Some(app) = DockApp::ALL.into_iter().find(|app| app.key() == key) {
        DockApp::of(surface) == Some(app)
    } else {
        dynamic_app_identity(surface).is_some_and(|(id, _)| id == key)
    }
}

#[derive(Default)]
struct DynamicEntry {
    label: String,
    visible: u32,
    hidden: u32,
    focused: bool,
}

struct DockWindowId(u64);

static NEXT_DOCK_WINDOW_ID: AtomicU64 = AtomicU64::new(1);

fn dock_window_id(surface: &ToplevelSurface) -> u64 {
    with_states(surface.wl_surface(), |states| {
        states
            .data_map
            .insert_if_missing(|| DockWindowId(NEXT_DOCK_WINDOW_ID.fetch_add(1, Ordering::Relaxed)));
        states
            .data_map
            .get::<DockWindowId>()
            .map_or(0, |id| id.0)
    })
}

fn sanitize_window_title(raw: &str, fallback_key: &str) -> String {
    let clean: String = raw
        .chars()
        .map(|c| if c.is_control() || c == '\t' { ' ' } else { c })
        .collect();
    let trimmed = clean.trim();
    if trimmed.is_empty() {
        friendly_label(fallback_key, "")
    } else {
        trimmed.chars().take(80).collect()
    }
}

#[derive(Default)]
pub(crate) struct DockState {
    minimized: Vec<(Window, Point<i32, Logical>)>,
    watchers: Vec<UnixStream>,
    dirty: bool,
    starting: [Option<Instant>; DockApp::ALL.len()],
    menu_app: Option<String>,
}

#[derive(Debug, PartialEq)]
enum DockTarget<T> {
    Raise(T),
    Restore(usize),
}

fn dock_target<T>(
    mut visible: impl DoubleEndedIterator<Item = T>,
    focused: impl FnOnce(&T) -> bool,
    minimized: Option<usize>,
) -> Option<DockTarget<T>> {
    let Some(top) = visible.next_back() else {
        return minimized.map(DockTarget::Restore);
    };
    if !focused(&top) {
        return Some(DockTarget::Raise(top));
    }
    if let Some(index) = minimized {
        return Some(DockTarget::Restore(index));
    }
    // Raising the bottom sibling rotates the entire stack, even with three or more windows.
    Some(DockTarget::Raise(visible.next().unwrap_or(top)))
}

fn window_app_identity(surface: &ToplevelSurface) -> Option<(String, String)> {
    if let Some(app) = DockApp::of(surface) {
        return Some((app.key().to_owned(), app.app_id().to_owned()));
    }
    with_states(surface.wl_surface(), |states| {
        let data = states
            .data_map
            .get::<XdgToplevelSurfaceData>()?
            .lock()
            .ok()?;
        let app_id = data.app_id.as_deref().unwrap_or("").trim();
        let title = data.title.as_deref().unwrap_or("").trim();
        if app_id.eq_ignore_ascii_case("org.astraos.About") {
            return Some(("org.astraos.about".to_owned(), "org.astraos.About".to_owned()));
        }
        if app_id.eq_ignore_ascii_case("org.astraos.Installer") {
            return Some((
                "org.astraos.installer".to_owned(),
                "org.astraos.Installer".to_owned(),
            ));
        }
        if app_id.is_empty() && title.is_empty() {
            return None;
        }
        let key_src = if !app_id.is_empty() { app_id } else { title };
        Some((sanitize_key(key_src), friendly_label(app_id, title)))
    })
}

impl Astra {
    pub(crate) fn dock_changed(&mut self) {
        self.dock.dirty = true;
    }

    pub(crate) fn set_dock_menu_app(&mut self, app: Option<String>) {
        if self.dock.menu_app != app {
            self.dock.menu_app = app;
            self.dock_changed();
        }
    }

    fn focused_app_identity(&self) -> Option<(String, String)> {
        let keyboard = self.seat.get_keyboard().and_then(|kb| kb.current_focus())?;
        for window in self.space.elements() {
            let Some(surface) = window.toplevel() else {
                continue;
            };
            if surface.wl_surface() == &keyboard {
                return window_app_identity(surface);
            }
        }
        // Keep the active app while focus temporarily rests on the panel or an open menu/overlay.
        let is_layer = self.space.outputs().any(|output| {
            smithay::desktop::layer_map_for_output(output)
                .layers()
                .any(|layer| layer.wl_surface() == &keyboard)
        });
        if is_layer {
            if let Some((key, label)) = &self.panel_active_app {
                let still_mapped = self
                    .space
                    .elements()
                    .filter_map(Window::toplevel)
                    .any(|surface| matches_app(surface, key));
                if still_mapped {
                    return Some((key.clone(), label.clone()));
                }
            }
            return self
                .space
                .elements()
                .last()
                .and_then(Window::toplevel)
                .and_then(window_app_identity);
        }
        None
    }

    pub(crate) fn dock_app_id_changed(&mut self, surface: &ToplevelSurface) {
        if let Some(app) = DockApp::of(surface) {
            self.dock.starting[app as usize] = None;
        }
        self.dock_changed();
    }

    pub(crate) fn dock_watch(&mut self, socket: UnixStream) {
        if socket.set_nonblocking(true).is_ok() {
            self.dock.watchers.push(socket);
            self.dock_changed();
        }
    }

    pub(crate) fn dock_snapshot(&self) -> String {
        let keyboard = self.seat.get_keyboard().and_then(|kb| kb.current_focus());
        let mut visible = [0u32; DockApp::ALL.len()];
        let mut hidden = [0u32; DockApp::ALL.len()];
        let mut focused = None;
        let mut dynamic: BTreeMap<String, DynamicEntry> = BTreeMap::new();

        for surface in self.space.elements().filter_map(Window::toplevel) {
            let is_focused = keyboard.as_ref() == Some(surface.wl_surface());
            if let Some(app) = DockApp::of(surface) {
                visible[app as usize] += 1;
                if is_focused {
                    focused = Some(app);
                }
            } else if let Some((key, label)) = dynamic_app_identity(surface) {
                let entry = dynamic.entry(key).or_default();
                if entry.label.is_empty() {
                    entry.label = label;
                }
                entry.visible += 1;
                if is_focused {
                    entry.focused = true;
                }
            }
        }
        for surface in self
            .dock
            .minimized
            .iter()
            .filter_map(|(window, _)| window.toplevel())
        {
            if let Some(app) = DockApp::of(surface) {
                hidden[app as usize] += 1;
            } else if let Some((key, label)) = dynamic_app_identity(surface) {
                let entry = dynamic.entry(key).or_default();
                if entry.label.is_empty() {
                    entry.label = label;
                }
                entry.hidden += 1;
            }
        }

        let mut records: Vec<String> = DockApp::ALL
            .into_iter()
            .map(|app| {
                format!(
                    "{}:{}:{}:{}",
                    app.key(),
                    visible[app as usize],
                    hidden[app as usize],
                    u8::from(focused == Some(app))
                )
            })
            .collect();

        for (key, entry) in dynamic {
            records.push(format!(
                "+{}:{}:{}:{}:{}",
                key,
                entry.visible,
                entry.hidden,
                u8::from(entry.focused),
                percent_encode(&entry.label)
            ));
        }

        if let Some(app) = &self.dock.menu_app {
            records.push(format!("@menu:{}", percent_encode(app)));
        }

        records.join(" ") + "\n"
    }

    pub(crate) fn publish_dock(&mut self) {
        if !std::mem::take(&mut self.dock.dirty) {
            return;
        }
        // Smithay holds the keyboard lock during focus_changed. Read focus after dispatch.
        let next_app = self.focused_app_identity();
        if self.panel_active_app != next_app {
            self.panel_active_app = next_app;
            self.panel_dirty = true;
        }
        if self.dock.watchers.is_empty() {
            return;
        }
        let snapshot = self.dock_snapshot();
        self.dock
            .watchers
            .retain_mut(|watcher| watcher.write_all(snapshot.as_bytes()).is_ok());
    }

    pub(crate) fn minimize_dock_window(&mut self, surface: &ToplevelSurface) {
        if self.greeter_mode || self.lock_active {
            return;
        }
        let Some(window) = self
            .space
            .elements()
            .find(|window| window.toplevel() == Some(surface))
            .cloned()
        else {
            return;
        };
        let Some(location) = self.space.element_location(&window) else {
            return;
        };
        let was_focused = self
            .seat
            .get_keyboard()
            .and_then(|kb| kb.current_focus())
            .as_ref()
            == Some(surface.wl_surface());
        self.space.unmap_elem(&window);
        window.set_activated(false);
        surface.send_pending_configure();
        self.dock.minimized.push((window, location));
        if was_focused {
            self.restore_window_focus();
        }
        self.needs_redraw = true;
        self.dock_changed();
    }

    pub(crate) fn minimized_window(&self, surface: &WlSurface) -> Option<&Window> {
        self.dock.minimized.iter().find_map(|(window, _)| {
            window
                .toplevel()
                .is_some_and(|top| top.wl_surface() == surface)
                .then_some(window)
        })
    }

    pub(crate) fn forget_dock_window(&mut self, surface: &ToplevelSurface) {
        self.dock
            .minimized
            .retain(|(window, _)| window.toplevel() != Some(surface));
        self.dock_changed();
    }

    pub(crate) fn new_dock_window(&mut self, key: &str) {
        if !self.greeter_mode
            && !self.lock_active
            && let Some(app) = DockApp::ALL.into_iter().find(|app| app.key() == key)
        {
            self.pending_spawns
                .push((app.program().to_owned(), Vec::new()));
        }
    }

    pub(crate) fn close_dock_windows(&self, key: &str) {
        if self.greeter_mode || self.lock_active {
            return;
        }
        for surface in self
            .space
            .elements()
            .chain(self.dock.minimized.iter().map(|(window, _)| window))
            .filter_map(Window::toplevel)
        {
            if matches_app(surface, key) {
                surface.send_close();
            }
        }
    }

    pub(crate) fn minimize_dock_app(&mut self, key: &str) {
        let top = self
            .space
            .elements()
            .rev()
            .filter_map(Window::toplevel)
            .find(|surface| matches_app(surface, key))
            .cloned();
        if let Some(surface) = top {
            self.minimize_dock_window(&surface);
        }
    }

    pub(crate) fn dock_windows(&self, key: &str) -> String {
        let target = key.trim().to_ascii_lowercase();
        if target.is_empty() {
            return String::new();
        }
        let keyboard = self.seat.get_keyboard().and_then(|kb| kb.current_focus());
        let mut out = String::new();
        let mut count = 0usize;

        for surface in self.space.elements().rev().filter_map(Window::toplevel) {
            if !matches_app(surface, &target) {
                continue;
            }
            let id = dock_window_id(surface);
            let focused = u8::from(keyboard.as_ref() == Some(surface.wl_surface()));
            let raw_title = crate::decoration::surface_title_and_states(surface.wl_surface()).0;
            let title = sanitize_window_title(&raw_title, &target);
            let _ = writeln!(out, "{id}\tvisible\t{focused}\t{title}");
            count += 1;
            if count >= 12 {
                return out;
            }
        }

        for surface in self
            .dock
            .minimized
            .iter()
            .rev()
            .filter_map(|(window, _)| window.toplevel())
        {
            if !matches_app(surface, &target) {
                continue;
            }
            let id = dock_window_id(surface);
            let raw_title = crate::decoration::surface_title_and_states(surface.wl_surface()).0;
            let title = sanitize_window_title(&raw_title, &target);
            let _ = writeln!(out, "{id}\tminimized\t0\t{title}");
            count += 1;
            if count >= 12 {
                break;
            }
        }

        out
    }

    fn restore_minimized_at(&mut self, index: usize) -> Window {
        let (window, mut location) = self.dock.minimized.remove(index);
        if let Some(area) = work_area(&self.space) {
            let top_inset = self.window_top_inset(&window);
            location.y = location.y.max(area.loc.y + top_inset);
        }
        self.space.map_element(window.clone(), location, true);
        window
    }

    pub(crate) fn focus_dock_window(&mut self, id: u64) -> bool {
        if self.greeter_mode || self.lock_active || id == 0 {
            return false;
        }
        let visible = self
            .space
            .elements()
            .find(|w| w.toplevel().is_some_and(|s| dock_window_id(s) == id))
            .cloned();
        if let Some(window) = visible {
            self.focus_window(&window, SERIAL_COUNTER.next_serial());
            self.dock_changed();
            return true;
        }
        if let Some(index) = self
            .dock
            .minimized
            .iter()
            .position(|(w, _)| w.toplevel().is_some_and(|s| dock_window_id(s) == id))
        {
            let window = self.restore_minimized_at(index);
            self.reflow_windows();
            self.focus_window(&window, SERIAL_COUNTER.next_serial());
            self.dock_changed();
            return true;
        }
        false
    }

    pub(crate) fn show_all_dock_windows(&mut self, key: &str) {
        if self.greeter_mode || self.lock_active {
            return;
        }
        let target = key.trim().to_ascii_lowercase();
        let mut restored = Vec::new();
        let mut idx = 0;
        while idx < self.dock.minimized.len() {
            let matches = self.dock.minimized[idx]
                .0
                .toplevel()
                .is_some_and(|s| matches_app(s, &target));
            if matches {
                restored.push(self.restore_minimized_at(idx));
            } else {
                idx += 1;
            }
        }
        if !restored.is_empty() {
            self.reflow_windows();
        }
        let matching_visible: Vec<Window> = self
            .space
            .elements()
            .filter(|w| w.toplevel().is_some_and(|s| matches_app(s, &target)))
            .cloned()
            .collect();
        for window in &matching_visible {
            self.space.raise_element(window, true);
        }
        if let Some(top) = matching_visible.last().or_else(|| restored.last()) {
            self.focus_window(top, SERIAL_COUNTER.next_serial());
        } else if !restored.is_empty() {
            self.needs_redraw = true;
        }
        if !matching_visible.is_empty() || !restored.is_empty() {
            self.dock_changed();
        }
    }

    pub(crate) fn hide_dock_app(&mut self, key: &str) {
        if self.greeter_mode || self.lock_active {
            return;
        }
        let target = key.trim().to_ascii_lowercase();
        let surfaces: Vec<ToplevelSurface> = self
            .space
            .elements()
            .filter_map(Window::toplevel)
            .filter(|surface| matches_app(surface, &target))
            .cloned()
            .collect();
        for surface in surfaces {
            self.minimize_dock_window(&surface);
        }
    }

    pub(crate) fn activate_dock_app(&mut self, key: &str) -> &'static str {
        if self.greeter_mode || self.lock_active {
            return "unavailable";
        }
        if let Some(app) = DockApp::ALL.into_iter().find(|app| app.key() == key) {
            let matches = |window: &Window| window.toplevel().and_then(DockApp::of) == Some(app);
            if self.activate_matching_window(&matches) {
                return "ok";
            }
            let pending = &mut self.dock.starting[app as usize];
            if pending.is_none_or(|started| started.elapsed() >= Duration::from_secs(2)) {
                *pending = Some(Instant::now());
                self.pending_spawns
                    .push((app.program().to_owned(), Vec::new()));
            }
            return "ok";
        }

        let target = key.trim().to_ascii_lowercase();
        let matches = |window: &Window| {
            window
                .toplevel()
                .is_some_and(|surface| matches_app(surface, &target))
        };
        if self.activate_matching_window(&matches) {
            "ok"
        } else {
            "missing"
        }
    }

    fn activate_matching_window(&mut self, matches: &dyn Fn(&Window) -> bool) -> bool {
        let active = self.seat.get_keyboard().and_then(|kb| kb.current_focus());
        let minimized = self
            .dock
            .minimized
            .iter()
            .rposition(|(window, _)| matches(window));
        let target = dock_target(
            self.space.elements().filter(|window| matches(window)),
            |window| {
                window
                    .toplevel()
                    .is_some_and(|s| Some(s.wl_surface()) == active.as_ref())
            },
            minimized,
        );
        let window = match target {
            None => return false,
            Some(DockTarget::Raise(window)) => window.clone(),
            Some(DockTarget::Restore(index)) => {
                let window = self.restore_minimized_at(index);
                self.reflow_windows();
                window
            }
        };
        self.focus_window(&window, SERIAL_COUNTER.next_serial());
        self.dock_changed();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_click_raises_restores_then_cycles_every_sibling() {
        use DockTarget::*;
        let pick = |stack: &[u8], active, hidden| {
            dock_target(stack.iter().copied(), |w| *w == active, hidden)
        };
        assert_eq!(pick(&[], 0, None), None);
        assert_eq!(pick(&[], 0, Some(1)), Some(Restore(1)));
        assert_eq!(pick(&[1], 1, None), Some(Raise(1)));
        assert_eq!(pick(&[1, 2], 0, Some(0)), Some(Raise(2)));
        assert_eq!(pick(&[1, 2], 2, Some(0)), Some(Restore(0)));
        assert_eq!(pick(&[1, 2], 2, None), Some(Raise(1)));
        assert_eq!(pick(&[1, 2, 3], 3, None), Some(Raise(1)));
        assert_eq!(pick(&[2, 3, 1], 1, None), Some(Raise(2)));
        assert_eq!(pick(&[3, 1, 2], 2, None), Some(Raise(3)));
    }

    #[test]
    fn encodes_dynamic_dock_keys_and_friendly_labels() {
        assert_eq!(sanitize_key("studio"), "studio");
        assert_eq!(sanitize_key("org.astraos.About"), "org.astraos.about");
        assert_eq!(
            friendly_label("studio", "(Unsaved) — Studio 3D 1.0"),
            "Studio"
        );
        assert_eq!(
            friendly_label("org.astraos.About", "About AstraOS"),
            "About AstraOS"
        );
        assert_eq!(percent_encode("About AstraOS"), "About%20AstraOS");
    }

    #[test]
    fn dock_snapshot_encodes_open_menu_app_and_sanitizes_window_titles() {
        let _guard = crate::state::TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let runtime =
            std::env::temp_dir().join(format!("astra-dock-test-{}", std::process::id()));
        std::fs::create_dir_all(&runtime).unwrap();
        // SAFETY: serialized by TEST_ENV_LOCK in unit tests.
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", &runtime);
        }
        let mut event_loop = smithay::reexports::calloop::EventLoop::try_new().unwrap();
        let display = smithay::reexports::wayland_server::Display::new().unwrap();
        let mut state = Astra::new(&mut event_loop, display, None, false).unwrap();
        assert!(!state.dock_snapshot().contains("@menu:"));

        state.set_dock_menu_app(Some("org.example.App".to_owned()));
        assert!(state.dock_snapshot().contains("@menu:org.example.App"));

        state.set_dock_menu_app(None);
        assert!(!state.dock_snapshot().contains("@menu:"));

        assert_eq!(
            sanitize_window_title("Notes\t—\nDraft", "notes"),
            "Notes — Draft"
        );
        assert_eq!(sanitize_window_title(" \t ", "terminal"), "Terminal");
        drop(state);
        let _ = std::fs::remove_dir_all(&runtime);
    }
}
