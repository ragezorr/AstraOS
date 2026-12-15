use std::{cell::RefCell, fmt::Write, fs, path::PathBuf};

use astra_ui::{
    Anchor, Appearance, ControlState, DockMenuArrow, FocusManager, KeyboardInteractivity, Keysym,
    Layer, LayerOptions, Modifiers, PANEL_POPOVER_MARGIN, PANEL_POPOVER_TOP, POPOVER_RADIUS, Rect,
    ThemeMode, WidgetId,
};

use crate::sys::{AudioSummary, BluetoothSummary, NetworkSummary, query_ctl, send_ctl};

pub fn overlay_options(namespace: &'static str) -> LayerOptions<'static> {
    LayerOptions {
        namespace,
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        size: (0, 0),
        exclusive_zone: -1,
        margin: (0, 0, 0, 0),
        keyboard: KeyboardInteractivity::Exclusive,
        transparent: true,
    }
}

/// Compact layer-shell overlay sized to the actual popup rather than the full display.
/// Outside clicks are dismissed by the compositor and passed through to background apps.
pub fn popup_layer_options(
    namespace: &'static str,
    anchor: Anchor,
    size: (u32, u32),
    margin: (i32, i32, i32, i32),
) -> LayerOptions<'static> {
    LayerOptions {
        namespace,
        layer: Layer::Overlay,
        anchor,
        size,
        exclusive_zone: -1,
        margin,
        keyboard: KeyboardInteractivity::Exclusive,
        transparent: true,
    }
}

/// Lightweight RAM-backed cache in `$XDG_RUNTIME_DIR` so Control Center and
/// menu-bar popups render real hardware state on frame 1 while refreshing in
/// the background without blocking process startup.
#[derive(Clone, Default)]
pub struct ShellCache {
    pub network: NetworkSummary,
    pub bluetooth: BluetoothSummary,
    pub audio: AudioSummary,
    pub dnd: Option<bool>,
}

impl ShellCache {
    fn path() -> Option<PathBuf> {
        std::env::var_os("XDG_RUNTIME_DIR")
            .map(PathBuf::from)
            .map(|dir| dir.join("astra-shell-cache.v1"))
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let mut cache = Self::default();
        for line in raw.lines() {
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            match key {
                "net_avail" => cache.network.available = value == "1",
                "net_wifi" => cache.network.wifi_enabled = value == "1",
                "net_conn" => cache.network.wifi_connected = value == "1",
                "net_wired" => cache.network.wired_connected = value == "1",
                "net_wired_name" if !value.is_empty() => {
                    cache.network.wired_name = Some(value.to_owned());
                }
                "net_sig" => cache.network.wifi_signal = value.parse().ok(),
                "net_ssid" if !value.is_empty() => cache.network.wifi_ssid = Some(value.to_owned()),
                "bt_avail" => cache.bluetooth.available = value == "1",
                "bt_pow" => cache.bluetooth.powered = value == "1",
                "bt_dev" if !value.is_empty() => {
                    cache.bluetooth.connected_device = Some(value.to_owned());
                }
                "bt_cnt" => cache.bluetooth.connected_count = value.parse().unwrap_or(0),
                "aud_avail" => cache.audio.available = value == "1",
                "aud_vol" => cache.audio.volume_pct = value.parse().unwrap_or(0),
                "aud_mute" => cache.audio.muted = value == "1",
                "dnd" => {
                    cache.dnd = match value {
                        "1" => Some(true),
                        "0" => Some(false),
                        _ => None,
                    };
                }
                _ => {}
            }
        }
        cache
    }

    pub fn save(&self) {
        let Some(path) = Self::path() else {
            return;
        };
        let mut out = String::with_capacity(256);
        let b = |v: bool| if v { '1' } else { '0' };
        let _ = writeln!(out, "net_avail={}", b(self.network.available));
        let _ = writeln!(out, "net_wifi={}", b(self.network.wifi_enabled));
        let _ = writeln!(out, "net_conn={}", b(self.network.wifi_connected));
        let _ = writeln!(out, "net_wired={}", b(self.network.wired_connected));
        if let Some(name) = &self.network.wired_name {
            let clean: String = name.chars().filter(|c| *c != '\n' && *c != '\r').collect();
            let _ = writeln!(out, "net_wired_name={clean}");
        }
        if let Some(sig) = self.network.wifi_signal {
            let _ = writeln!(out, "net_sig={sig}");
        }
        if let Some(ssid) = &self.network.wifi_ssid {
            let clean: String = ssid.chars().filter(|c| *c != '\n' && *c != '\r').collect();
            let _ = writeln!(out, "net_ssid={clean}");
        }
        let _ = writeln!(out, "bt_avail={}", b(self.bluetooth.available));
        let _ = writeln!(out, "bt_pow={}", b(self.bluetooth.powered));
        if let Some(dev) = &self.bluetooth.connected_device {
            let clean: String = dev.chars().filter(|c| *c != '\n' && *c != '\r').collect();
            let _ = writeln!(out, "bt_dev={clean}");
        }
        let _ = writeln!(out, "bt_cnt={}", self.bluetooth.connected_count);
        let _ = writeln!(out, "aud_avail={}", b(self.audio.available));
        let _ = writeln!(out, "aud_vol={}", self.audio.volume_pct);
        let _ = writeln!(out, "aud_mute={}", b(self.audio.muted));
        if let Some(dnd) = self.dnd {
            let _ = writeln!(out, "dnd={}", b(dnd));
        }
        let _ = fs::write(path, out);
    }
}

fn query_shell_info(live: bool) -> (bool, (i32, i32)) {
    if !live {
        return (false, (1280, 800));
    }
    if let Some(raw) = query_ctl("get-shell-info") {
        let mut parts = raw.split_whitespace();
        if let Some(glass) = parts.next() {
            let enabled = glass == "true";
            let w = parts
                .next()
                .and_then(|s| s.parse::<i32>().ok())
                .filter(|&v| v > 0)
                .unwrap_or(1280);
            let h = parts
                .next()
                .and_then(|s| s.parse::<i32>().ok())
                .filter(|&v| v > 0)
                .unwrap_or(800);
            return (enabled, (w, h));
        }
    }
    let enabled = query_ctl("get-overlay-glass").is_some_and(|s| s.trim() == "true");
    (enabled, (1280, 800))
}

pub fn overlay_bounds(size: (i32, i32), preferred: (i32, i32)) -> Rect {
    popover_bounds(size, size.0, preferred)
}

/// Centers the popover under its menu-bar button and keeps an inset from the display edges.
pub fn popover_bounds(
    (width, height): (i32, i32),
    anchor_center_x: i32,
    preferred: (i32, i32),
) -> Rect {
    let margin = PANEL_POPOVER_MARGIN;
    let top = PANEL_POPOVER_TOP;
    let w = preferred.0.min((width - 2 * margin).max(0));
    let h = preferred.1.min((height - top - margin).max(0));
    let x = (anchor_center_x - w / 2).clamp(margin, (width - w - margin).max(margin));
    Rect(x, top, w, h)
}

pub struct OverlayGlass {
    namespace: &'static str,
    live: bool,
    enabled: bool,
    screen_size: (i32, i32),
    popup_cmd: RefCell<Option<String>>,
}

impl OverlayGlass {
    pub fn new(namespace: &'static str, live: bool) -> Self {
        let (enabled, screen_size) = query_shell_info(live);
        Self {
            namespace,
            live,
            enabled,
            screen_size,
            popup_cmd: RefCell::default(),
        }
    }

    pub fn screen_size(&self) -> (i32, i32) {
        self.screen_size
    }

    pub fn supports_blur(&self) -> bool {
        self.enabled
    }

    pub fn material(&self, appearance: Appearance) -> Appearance {
        Appearance {
            reduced_transparency: appearance.reduced_transparency || (self.live && !self.enabled),
            ..appearance
        }
    }

    pub fn sync_popover(&self, rect: Rect, appearance: Appearance) {
        self.sync_glass_cards(&[(rect, POPOVER_RADIUS)], appearance);
    }

    pub fn sync_popover_radius(&self, rect: Rect, radius: i32, appearance: Appearance) {
        self.sync_glass_cards(&[(rect, radius)], appearance);
    }

    pub fn sync_dock_popup(
        &self,
        rect: Rect,
        radius: i32,
        arrow: Option<DockMenuArrow>,
        appearance: Appearance,
    ) {
        if !self.enabled || appearance.reduced_transparency {
            self.clear();
            return;
        }
        let tone = match appearance.mode {
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        };
        let mut command = format!(
            "overlay-glass {} popup {} {} {} {} {} {}",
            self.namespace, tone, rect.0, rect.1, rect.2, rect.3, radius
        );
        if let Some(arrow) = arrow {
            let _ = write!(
                command,
                " {} {} {} {}",
                arrow.edge.as_str(),
                arrow.pos,
                arrow.width,
                arrow.length
            );
        }
        if self.popup_cmd.borrow().as_deref() == Some(command.as_str()) {
            return;
        }
        if send_ctl(&command) {
            *self.popup_cmd.borrow_mut() = Some(command);
        }
    }

    pub fn sync_glass_cards(&self, masks: &[(Rect, i32)], appearance: Appearance) {
        if !self.enabled || appearance.reduced_transparency || masks.is_empty() {
            self.clear();
            return;
        }
        let tone = match appearance.mode {
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        };
        let mut command = format!("overlay-glass {} cards {}", self.namespace, tone);
        for (Rect(x, y, w, h), radius) in masks {
            let _ = write!(command, " {x} {y} {w} {h} {radius}");
        }
        if self.popup_cmd.borrow().as_deref() == Some(command.as_str()) {
            return;
        }
        if send_ctl(&command) {
            *self.popup_cmd.borrow_mut() = Some(command);
        }
    }

    pub fn clear(&self) {
        if self.popup_cmd.borrow_mut().take().is_some() {
            send_ctl(&format!("overlay-glass off {}", self.namespace));
        }
    }
}

impl Drop for OverlayGlass {
    fn drop(&mut self) {
        self.clear();
    }
}

pub struct Controls<T> {
    focus: RefCell<FocusManager>,
    items: RefCell<Vec<(T, WidgetId, Rect)>>,
    pub pointer: Option<(i32, i32)>,
    pub pressed: Option<T>,
    pub keyboard: bool,
}

impl<T: Copy + PartialEq> Default for Controls<T> {
    fn default() -> Self {
        Self {
            focus: RefCell::default(),
            items: RefCell::default(),
            pointer: None,
            pressed: None,
            keyboard: false,
        }
    }
}

impl<T: Copy + PartialEq> Controls<T> {
    pub fn begin_frame(&self) {
        self.focus.borrow_mut().begin_frame();
        self.items.borrow_mut().clear();
    }

    pub fn state(&self, control: T, id: WidgetId, bounds: Rect, enabled: bool) -> ControlState {
        let mut focus = self.focus.borrow_mut();
        focus.register(id, enabled);
        if enabled {
            self.items.borrow_mut().push((control, id, bounds));
        }
        let hovered = enabled && self.pointer.is_some_and(|(x, y)| bounds.contains(x, y));
        ControlState {
            hovered,
            pressed: hovered && self.pressed == Some(control),
            focused: self.keyboard && focus.is_focused(id),
            disabled: !enabled,
            ..ControlState::default()
        }
    }

    pub fn press(&mut self, x: i32, y: i32) {
        self.pointer = Some((x, y));
        self.keyboard = false;
        self.pressed = self.at(x, y).map(|(control, id)| {
            self.focus.get_mut().focus(id);
            control
        });
    }

    pub fn release(&mut self, x: i32, y: i32) -> Option<T> {
        self.pointer = Some((x, y));
        self.pressed
            .take()
            .filter(|pressed| self.at(x, y).is_some_and(|(hit, _)| *pressed == hit))
    }

    pub fn focus(&mut self, id: WidgetId) {
        self.focus.get_mut().focus(id);
        self.keyboard = true;
    }

    pub fn focused(&self) -> Option<T> {
        let focus = self.focus.borrow();
        self.items
            .borrow()
            .iter()
            .find_map(|&(item, id, _)| focus.is_focused(id).then_some(item))
    }

    pub fn tab(&mut self, key: Keysym, modifiers: Modifiers) -> bool {
        let focus = self.focus.get_mut();
        match key {
            Keysym::ISO_Left_Tab => {
                focus.tab_prev();
            }
            Keysym::Tab if modifiers.shift => {
                focus.tab_prev();
            }
            Keysym::Tab => {
                focus.tab_next();
            }
            _ => return false,
        }
        self.keyboard = true;
        true
    }

    fn at(&self, x: i32, y: i32) -> Option<(T, WidgetId)> {
        self.items
            .borrow()
            .iter()
            .find_map(|&(control, id, region)| region.contains(x, y).then_some((control, id)))
    }
}
