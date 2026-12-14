use std::path::{Path, PathBuf};

use crate::{
    A11yNode, A11yTree, AppBadgeKind, AppIconImage, Appearance, Canvas, Color, ControlState, Face,
    Rect, Role, Theme, UiIcon, WidgetId,
    canvas::dock_glass::{
        BUBBLE_CORNER_CLEARANCE, DOCK_TIP_HEIGHT, DOCK_TIP_WIDTH, DockCalloutTip, DockGlassSurface,
        bubble_arrow_metrics, bubble_minimum_edge_length,
    },
};

pub const DOCK_ICON_MIN: u8 = 36;
pub const DOCK_ICON_DEFAULT: u8 = 54;
pub const DOCK_ICON_MAX: u8 = 72;
pub const DOCK_HEIGHT: i32 = 86;
pub const DOCK_MARGIN: i32 = 5;
pub const DOCK_SURFACE_HEIGHT: i32 = 138;

const MAG_RADIUS_SLOTS: f64 = 3.5;
const MAG_AMOUNT_RAMP_MS: f64 = 140.0;
const MAG_FOCUS_SETTLE_MS: f64 = 120.0;
const MAG_SETTLED_TIME_CONSTANTS: f64 = 6.64;
const MAG_OFFSET_SNAP: f64 = 1e-2;
const MAG_MAX_FRAME_MS: f64 = 1000.0 / 60.0;

pub const DOCK_BOUNCE_RISE_MS: f64 = 300.0;
pub const DOCK_BOUNCE_FALL_MS: f64 = 370.0;
pub const DOCK_BOUNCE_TOTAL_MS: f64 = DOCK_BOUNCE_RISE_MS + DOCK_BOUNCE_FALL_MS;

fn cubic_bezier(x1: f64, y1: f64, x2: f64, y2: f64, x: f64) -> f64 {
    let at = |p1: f64, p2: f64, t: f64| {
        let u = 1.0 - t;
        3.0 * u * u * t * p1 + 3.0 * u * t * t * p2 + t * t * t
    };
    let mut low = 0.0;
    let mut high = 1.0;
    for _ in 0..40 {
        let middle = (low + high) * 0.5;
        if at(x1, x2, middle) < x {
            low = middle;
        } else {
            high = middle;
        }
    }
    at(y1, y2, (low + high) * 0.5)
}

/// Launch bounce curve in `[0.0, 1.0]`, returning `None` once the bounce completes.
pub fn dock_bounce_lift(ms: f64) -> Option<f64> {
    if ms < 0.0 {
        return Some(0.0);
    }
    if ms < DOCK_BOUNCE_RISE_MS {
        let t = 1.0 - ms / DOCK_BOUNCE_RISE_MS;
        return Some(1.0 - t * t * t);
    }
    let fall = ms - DOCK_BOUNCE_RISE_MS;
    if fall < DOCK_BOUNCE_FALL_MS {
        return Some(1.0 - cubic_bezier(0.5, 0.0, 0.3, 1.0, fall / DOCK_BOUNCE_FALL_MS));
    }
    None
}

/// Integral cosine-bell magnification field mapping rest main-axis coordinates
/// to smoothly expanded coordinates so adjacent slots remain seamless.
#[derive(Clone, Copy, Debug)]
pub struct DockMagnification {
    focus: f64,
    radius: f64,
    height: f64,
}

impl DockMagnification {
    pub fn identity() -> Self {
        Self {
            focus: 0.0,
            radius: 0.0,
            height: 0.0,
        }
    }

    pub fn new(focus: f64, amount: f64, peak: f64, slot: f64) -> Self {
        let radius = MAG_RADIUS_SLOTS * slot;
        if amount <= 0.0 || peak <= 1.0 || slot <= 0.0 {
            return Self {
                focus,
                radius,
                height: 0.0,
            };
        }
        let half = std::f64::consts::PI * slot / (2.0 * radius);
        let average = (1.0 + half.sin() / half) * 0.5;
        let height = amount.min(1.0) * (peak - 1.0) / average;
        Self {
            focus,
            radius,
            height,
        }
    }

    pub fn is_identity(&self) -> bool {
        self.height <= 0.0
    }

    pub fn map(&self, position: f64) -> f64 {
        if self.is_identity() {
            return position;
        }
        position + self.displacement(position - self.focus)
    }

    pub fn displacement(&self, offset: f64) -> f64 {
        if offset >= self.radius {
            return self.height * self.radius * 0.5;
        }
        if offset <= -self.radius {
            return -self.height * self.radius * 0.5;
        }
        self.height
            * (offset * 0.5
                + self.radius / (2.0 * std::f64::consts::PI)
                    * (std::f64::consts::PI * offset / self.radius).sin())
    }

    /// Total main-axis growth when the field spans at least `2 * radius`.
    pub fn max_expansion(&self) -> f64 {
        self.height * self.radius
    }
}

fn step_critically_damped_spring(
    value: &mut f64,
    velocity: &mut f64,
    target: f64,
    settle_ms: f64,
    seconds: f64,
    snap: f64,
) {
    let rate = MAG_SETTLED_TIME_CONSTANTS / (settle_ms / 1000.0);
    let error = *value - target;
    let drive = *velocity + rate * error;
    let decay = (-rate * seconds).exp();
    *value = target + (error + drive * seconds) * decay;
    *velocity = (*velocity - rate * drive * seconds) * decay;
    if (*value - target).abs() < snap && velocity.abs() < snap * rate {
        *value = target;
        *velocity = 0.0;
    }
}

/// Tracks pointer focus and smoothstep magnification ramp with critically damped
/// focus settling, plus hold/suppression for open context menus.
#[derive(Clone, Copy, Debug, Default)]
pub struct DockMagnifier {
    enabled: bool,
    tracking: bool,
    held: bool,
    suppressed: bool,
    pointer: f64,
    held_focus: f64,
    offset: f64,
    offset_velocity: f64,
    progress: f64,
    target: f64,
}

impl DockMagnifier {
    pub fn set_enabled(&mut self, enabled: bool) {
        if enabled == self.enabled {
            return;
        }
        self.enabled = enabled;
        if enabled {
            return;
        }
        self.tracking = false;
        self.held = false;
        self.suppressed = false;
        self.offset = 0.0;
        self.offset_velocity = 0.0;
        self.progress = 0.0;
        self.target = 0.0;
    }

    pub fn is_enabled(&self) -> bool {
        self.enabled
    }

    pub fn is_tracking(&self) -> bool {
        self.tracking
    }

    pub fn is_held(&self) -> bool {
        self.held
    }

    pub fn track(&mut self, along: f64) -> bool {
        if !self.enabled || self.held || self.suppressed {
            return false;
        }
        if self.tracking && (along - self.pointer).abs() < 1e-6 {
            return false;
        }
        if !self.tracking {
            self.offset = if self.amount() > 0.0 {
                self.focus() - along
            } else {
                0.0
            };
            self.offset_velocity = 0.0;
            self.tracking = true;
        }
        self.pointer = along;
        self.update_target();
        true
    }

    pub fn leave(&mut self) -> bool {
        if !self.tracking || self.held || self.suppressed {
            return false;
        }
        self.tracking = false;
        self.freeze_focus();
        self.update_target();
        true
    }

    pub fn set_held(&mut self, held: bool) {
        if held == self.held || !self.enabled {
            return;
        }
        if held {
            self.held_focus = self.focus();
            self.held = true;
            return;
        }
        self.held = false;
        self.tracking = false;
        self.pointer = self.held_focus;
        self.offset = 0.0;
        self.offset_velocity = 0.0;
        self.update_target();
    }

    pub fn set_suppressed(&mut self, suppressed: bool) {
        if suppressed == self.suppressed || !self.enabled {
            return;
        }
        self.suppressed = suppressed;
        if suppressed {
            self.tracking = false;
            self.freeze_focus();
        }
        self.update_target();
    }

    pub fn reset(&mut self) {
        self.tracking = false;
        self.held = false;
        self.offset = 0.0;
        self.offset_velocity = 0.0;
        self.progress = 0.0;
        self.target = 0.0;
    }

    pub fn snap_to_target(&mut self) {
        self.progress = self.target;
        self.offset = 0.0;
        self.offset_velocity = 0.0;
    }

    pub fn advance(&mut self, dt_secs: f32) {
        let elapsed_ms = (f64::from(dt_secs) * 1000.0).clamp(0.0, MAG_MAX_FRAME_MS);
        let step = elapsed_ms / MAG_AMOUNT_RAMP_MS;
        self.progress = if self.target > self.progress {
            self.target.min(self.progress + step)
        } else {
            self.target.max(self.progress - step)
        };
        if !self.held {
            step_critically_damped_spring(
                &mut self.offset,
                &mut self.offset_velocity,
                0.0,
                MAG_FOCUS_SETTLE_MS,
                elapsed_ms / 1000.0,
                MAG_OFFSET_SNAP,
            );
        }
    }

    pub fn is_moving(&self) -> bool {
        (self.progress - self.target).abs() > 1e-6
            || (!self.held && (self.offset != 0.0 || self.offset_velocity != 0.0))
    }

    pub fn amount(&self) -> f64 {
        let p = self.progress.clamp(0.0, 1.0);
        p * p * (3.0 - 2.0 * p)
    }

    pub fn focus(&self) -> f64 {
        if self.held {
            self.held_focus
        } else {
            self.pointer + self.offset
        }
    }

    fn freeze_focus(&mut self) {
        self.pointer = self.focus();
        self.offset = 0.0;
        self.offset_velocity = 0.0;
    }

    fn update_target(&mut self) {
        if !self.held {
            self.target = if self.enabled && self.tracking && !self.suppressed {
                1.0
            } else {
                0.0
            };
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DockPosition {
    Left,
    #[default]
    Bottom,
    Right,
}

impl DockPosition {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Left => "left",
            Self::Bottom => "bottom",
            Self::Right => "right",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "left" => Some(Self::Left),
            "bottom" => Some(Self::Bottom),
            "right" => Some(Self::Right),
            _ => None,
        }
    }

    pub fn is_vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DockStyle {
    #[default]
    Floating,
    Docked,
}

impl DockStyle {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Floating => "floating",
            Self::Docked => "docked",
        }
    }

    pub fn from_str_opt(s: &str) -> Option<Self> {
        match s {
            "floating" => Some(Self::Floating),
            "docked" => Some(Self::Docked),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockMetrics {
    pub icon_size: i32,
    pub gap: i32,
    pub pad: i32,
    pub divider: i32,
    pub dot_gap: i32,
    pub dot_size: i32,
    pub foot: i32,
    pub thickness: i32,
    pub radius: i32,
}

impl DockMetrics {
    pub fn for_icon_size(icon_size: u8) -> Self {
        let icon = i32::from(icon_size.clamp(DOCK_ICON_MIN, DOCK_ICON_MAX));
        let scale = f32::from(icon as u16) / f32::from(DOCK_ICON_DEFAULT);
        let scaled = |base: i32| ((base as f32 * scale + 0.5).floor() as i32).max(1);
        let gap = scaled(11);
        let pad = scaled(16);
        let dot_gap = scaled(8);
        let dot_size = scaled(4);
        let foot = scaled(4);
        let divider = scaled(24);
        let thickness = pad + icon + dot_gap + dot_size + foot;
        let radius = (thickness as f32 * 28.0 / 86.0).round() as i32;
        Self {
            icon_size: icon,
            gap,
            pad,
            divider,
            dot_gap,
            dot_size,
            foot,
            thickness,
            radius: radius.max(6),
        }
    }

    pub fn radius_for_style(self, style: DockStyle) -> i32 {
        let ratio = match style {
            DockStyle::Floating => 28.0 / 86.0,
            DockStyle::Docked => 20.0 / 86.0,
        };
        (self.thickness as f32 * ratio).round().max(6.0) as i32
    }

    pub fn bounce_height(self) -> i32 {
        ((self.icon_size as f32 * 0.35) + 0.5).floor().max(1.0) as i32
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockConfig {
    pub icon_size: u8,
    /// Hover magnification strength: `0` = off, `1..=100` = `1.10x..1.65x` max icon scale.
    pub magnification: u8,
    pub position: DockPosition,
    pub style: DockStyle,
    pub auto_hide: bool,
    pub show_trash: bool,
    pub show_indicators: bool,
}

impl Default for DockConfig {
    fn default() -> Self {
        Self {
            icon_size: DOCK_ICON_DEFAULT,
            magnification: 0,
            position: DockPosition::Bottom,
            style: DockStyle::Floating,
            auto_hide: false,
            show_trash: true,
            show_indicators: true,
        }
    }
}

impl DockConfig {
    pub fn user_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|path| PathBuf::from(path).is_absolute())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(base.join("astraos/dock.toml"))
    }

    pub fn current() -> Self {
        let user_cfg = Self::user_path().and_then(|path| read_dock_config(&path));
        user_cfg
            .or_else(|| read_dock_config(Path::new("/etc/astraos/dock.toml")))
            .unwrap_or_default()
    }

    pub fn save_user(&self) -> std::io::Result<()> {
        let path = Self::user_path().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "HOME/XDG_CONFIG_HOME unset")
        })?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let content = format!(
            "icon_size = {}\nmagnification = {}\nposition = \"{}\"\nstyle = \"{}\"\nauto_hide = {}\nshow_trash = {}\nshow_indicators = {}\n",
            self.icon_size.clamp(DOCK_ICON_MIN, DOCK_ICON_MAX),
            self.magnification.min(100),
            self.position.as_str(),
            self.style.as_str(),
            self.auto_hide,
            self.show_trash,
            self.show_indicators,
        );
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, content)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn metrics(self) -> DockMetrics {
        DockMetrics::for_icon_size(self.icon_size)
    }

    pub fn edge_margin(self) -> i32 {
        match self.style {
            DockStyle::Floating => DOCK_MARGIN,
            DockStyle::Docked => 0,
        }
    }

    pub fn magnification_scale(self) -> f32 {
        let m = self.magnification.min(100);
        if m == 0 {
            1.0
        } else {
            1.10 + (f32::from(m) / 100.0) * 0.55
        }
    }

    pub fn surface_size(self, item_count: usize, separator_count: usize) -> (u32, u32) {
        let m = self.metrics();
        let count = item_count.max(1) as i32;
        let groups = separator_count as i32;
        let nominal_length =
            m.icon_size * count + m.gap * (count - 1) + m.pad * 2 + m.divider * groups;
        let max_icon = (m.icon_size as f32 * self.magnification_scale()).ceil() as i32;
        let extra_cross = (max_icon - m.icon_size).max(0);
        let extra_main = if self.magnification > 0 {
            let slot = (m.icon_size + m.gap) as f64;
            let slot_peak = (max_icon + m.gap) as f64 / slot;
            DockMagnification::new(0.0, 1.0, slot_peak, slot)
                .max_expansion()
                .ceil() as i32
                + 16
        } else {
            0
        };
        if self.position.is_vertical() {
            let width = (m.thickness + extra_cross + 170).max(260);
            let height = (nominal_length + extra_main + 48).max(220);
            (width as u32, height as u32)
        } else {
            let width = (nominal_length + extra_main + 58).max(260);
            let height = m.thickness + extra_cross + 52;
            (width as u32, height as u32)
        }
    }
}

fn read_dock_config(path: &Path) -> Option<DockConfig> {
    let text = std::fs::read_to_string(path).ok()?;
    let value = text.parse::<toml::Table>().ok()?;
    let defaults = DockConfig::default();
    let icon_size = value
        .get("icon_size")
        .and_then(|v| v.as_integer())
        .map(|v| v.clamp(i64::from(DOCK_ICON_MIN), i64::from(DOCK_ICON_MAX)) as u8)
        .unwrap_or(defaults.icon_size);
    let magnification = match value.get("magnification") {
        Some(v) if v.is_integer() => v.as_integer().unwrap_or(0).clamp(0, 100) as u8,
        Some(v) if v.is_bool() => {
            if v.as_bool().unwrap_or(false) {
                50
            } else {
                0
            }
        }
        _ => defaults.magnification,
    };
    let position = value
        .get("position")
        .and_then(|v| v.as_str())
        .and_then(DockPosition::from_str_opt)
        .unwrap_or(defaults.position);
    let style = value
        .get("style")
        .and_then(|v| v.as_str())
        .and_then(DockStyle::from_str_opt)
        .unwrap_or(defaults.style);
    let auto_hide = value
        .get("auto_hide")
        .and_then(|v| v.as_bool())
        .unwrap_or(defaults.auto_hide);
    let show_trash = value
        .get("show_trash")
        .and_then(|v| v.as_bool())
        .unwrap_or(defaults.show_trash);
    let show_indicators = value
        .get("show_indicators")
        .and_then(|v| v.as_bool())
        .unwrap_or(defaults.show_indicators);
    Some(DockConfig {
        icon_size,
        magnification,
        position,
        style,
        auto_hide,
        show_trash,
        show_indicators,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DockIndicator {
    #[default]
    None,
    Running,
    Focused,
    Minimized,
}

pub struct DockItem<'a> {
    pub id: WidgetId,
    pub name: &'a str,
    pub icon: UiIcon,
    pub badge: Option<AppBadgeKind>,
    pub icon_image: Option<&'a AppIconImage>,
    pub indicator: DockIndicator,
    pub separate_before: bool,
    pub state: ControlState,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct DockMotion {
    /// Pointer focus coordinate along the Dock's main axis (X for Bottom, Y for Left/Right).
    pub pointer_axis: Option<f32>,
    /// Animated magnification blend factor in `0.0..=1.0`.
    pub strength: f32,
    /// Optional slot currently playing a launch-bounce hop.
    pub bounce_slot: Option<usize>,
    /// Bounce displacement in logical pixels away from the Dock edge (`0.0` at rest).
    pub bounce_px: f32,
    /// Auto-hide slide displacement in logical pixels toward the screen edge (`0.0` fully visible).
    pub slide_offset: f32,
    /// When true, the Wayland compositor renders the Dock tray's GPU glass
    /// directly behind the surface, so client painting leaves the tray transparent.
    pub compositor_glass: bool,
    /// Optional slot whose context menu is currently open (dims icon & hides tooltip).
    pub menu_open_slot: Option<usize>,
}

#[derive(Default)]
pub struct DockLayout {
    pub bounds: Rect,
    pub radius: i32,
    pub items: Vec<Rect>,
    pub icon_rects: Vec<Rect>,
}

pub fn draw_dock(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    viewport: Rect,
    items: &[DockItem<'_>],
    appearance: Appearance,
) -> DockLayout {
    draw_dock_with_motion(
        canvas,
        a11y,
        viewport,
        items,
        appearance,
        DockConfig::default(),
        DockMotion::default(),
    )
}

pub fn draw_dock_with_config(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    viewport: Rect,
    items: &[DockItem<'_>],
    appearance: Appearance,
    config: DockConfig,
) -> DockLayout {
    draw_dock_with_motion(
        canvas,
        a11y,
        viewport,
        items,
        appearance,
        config,
        DockMotion::default(),
    )
}

pub fn draw_dock_with_motion(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    viewport: Rect,
    items: &[DockItem<'_>],
    appearance: Appearance,
    config: DockConfig,
    motion: DockMotion,
) -> DockLayout {
    if items.is_empty() || viewport.2 <= 0 || viewport.3 <= 0 {
        return DockLayout::default();
    }
    let m = config.metrics();
    let theme = Theme::for_mode(appearance.mode);
    let groups = items.iter().filter(|item| item.separate_before).count() as i32;
    let count = items.len() as i32;
    let vertical = config.position.is_vertical();
    let main_limit = if vertical { viewport.3 } else { viewport.2 };
    let cross_limit = if vertical { viewport.2 } else { viewport.3 };
    if main_limit < count {
        return DockLayout::default();
    }

    let nominal_length = m.icon_size * count + m.gap * (count - 1) + m.pad * 2 + m.divider * groups;
    let fit = main_limit.min(nominal_length);
    let pad = m.pad * fit / nominal_length;
    let gap = m.gap * fit / nominal_length;
    let divider = m.divider * fit / nominal_length;
    let side = ((fit - 2 * pad - gap * (count - 1) - divider * groups) / count)
        .clamp(1, m.icon_size)
        .min(cross_limit);
    let rest_stride = side + gap;
    let rest_length = rest_stride * count - gap + pad * 2 + divider * groups;
    let dot_gap = (m.dot_gap * fit / nominal_length).max(1);
    let foot = (m.foot * fit / nominal_length).max(1);
    let dot_size = (m.dot_size * fit / nominal_length).max(1);
    let thickness = (pad + side + dot_gap + dot_size + foot).min(cross_limit);
    let radius_ratio = match config.style {
        DockStyle::Floating => 28.0 / 86.0,
        DockStyle::Docked => 20.0 / 86.0,
    };
    let radius = (thickness as f32 * radius_ratio).round().max(6.0) as i32;

    let vp_main_start = if vertical { viewport.1 } else { viewport.0 };
    let rest_panel_start = vp_main_start + (main_limit - rest_length) / 2;
    let rest_slots_start = rest_panel_start as f64 + pad as f64 - gap as f64 * 0.5;
    let rest_slots_end = (rest_panel_start + rest_length) as f64 - pad as f64 + gap as f64 * 0.5;

    let mut rest_slot_starts = Vec::with_capacity(items.len());
    let mut rest_div_centers = Vec::new();
    let mut rc = rest_slots_start;
    for (idx, item) in items.iter().enumerate() {
        if item.separate_before {
            rest_div_centers.push((idx, rc + divider as f64 * 0.5));
            rc += divider as f64;
        }
        rest_slot_starts.push(rc);
        rc += rest_stride as f64;
    }

    // Build integral cosine-bell magnification field around pointer focus.
    let mag_strength = f64::from(motion.strength.clamp(0.0, 1.0));
    let max_scale = f64::from(config.magnification_scale());
    let mut field = DockMagnification::identity();
    if config.magnification > 0 && mag_strength > 0.001 && max_scale > 1.001 {
        let ptr_axis = motion.pointer_axis.map(f64::from).or_else(|| {
            items
                .iter()
                .position(|item| item.state.hovered)
                .map(|idx| rest_slot_starts[idx] + rest_stride as f64 * 0.5)
        });
        if let Some(focus) = ptr_axis {
            let max_cross_side = (cross_limit - 36).max(side) as f64;
            let peak_icon = (side as f64 * max_scale).min(max_cross_side);
            let slot_f = rest_stride as f64;
            let mut slot_peak = (peak_icon + gap as f64) / slot_f.max(1.0);
            let probe = DockMagnification::new(focus, mag_strength, slot_peak, slot_f);
            let probe_growth = (probe.map(rest_slots_end) - probe.map(rest_slots_start))
                - (rest_slots_end - rest_slots_start);
            let avail_extra = (main_limit - rest_length).max(0) as f64;
            if probe_growth > avail_extra && probe_growth > 1e-6 {
                slot_peak = 1.0 + (slot_peak - 1.0) * (avail_extra / probe_growth);
            }
            field = DockMagnification::new(focus, mag_strength, slot_peak, slot_f);
        }
    }

    let mapped_panel_start = if field.is_identity() {
        rest_panel_start
    } else {
        (field.map(rest_slots_start) - pad as f64 + gap as f64 * 0.5).floor() as i32
    };
    let mapped_panel_end = if field.is_identity() {
        rest_panel_start + rest_length
    } else {
        (field.map(rest_slots_end) + pad as f64 - gap as f64 * 0.5).ceil() as i32
    };
    let length = (mapped_panel_end - mapped_panel_start).clamp(1, main_limit);
    let shift = if mapped_panel_start < vp_main_start {
        vp_main_start - mapped_panel_start
    } else if mapped_panel_start + length > vp_main_start + main_limit {
        (vp_main_start + main_limit) - (mapped_panel_start + length)
    } else {
        0
    };
    let panel_main_start = mapped_panel_start + shift;

    let slide_px = motion.slide_offset.max(0.0).round() as i32;
    let bounds = match config.position {
        DockPosition::Bottom => Rect(
            panel_main_start,
            viewport.1 + viewport.3 - thickness + slide_px,
            length,
            thickness,
        ),
        DockPosition::Left => Rect(viewport.0 - slide_px, panel_main_start, thickness, length),
        DockPosition::Right => Rect(
            viewport.0 + viewport.2 - thickness + slide_px,
            panel_main_start,
            thickness,
            length,
        ),
    };
    let docked_edge = (config.style == DockStyle::Docked).then_some(config.position);
    canvas.dock_glass(
        bounds,
        radius,
        None,
        docked_edge,
        appearance,
        motion.compositor_glass,
    );

    // Draw 1 px section dividers (dark ? white : black at 0.8 alpha, length = round(thickness * 48/86)).
    if divider > 0 {
        let div_len = (thickness as f32 * 48.0 / 86.0).round().max(10.0) as i32;
        let div_color = if theme.is_dark() {
            Color(255, 255, 255)
        } else {
            Color(0, 0, 0)
        };
        for &(_, rest_center) in &rest_div_centers {
            let pos = (field.map(rest_center).round() as i32) + shift;
            if vertical {
                let dx = bounds.0 + (thickness - div_len) / 2;
                canvas.alpha_fill(Rect(dx, pos, div_len, 1), div_color, 204);
            } else {
                let dy = bounds.1 + (thickness - div_len) / 2;
                canvas.alpha_fill(Rect(pos, dy, 1, div_len), div_color, 204);
            }
        }
    }

    let mut slots = Vec::with_capacity(items.len());
    let mut icon_rects = Vec::with_capacity(items.len());
    for (idx, item) in items.iter().enumerate() {
        let s0 = (field.map(rest_slot_starts[idx]).round() as i32) + shift;
        let s1 = (field
            .map(rest_slot_starts[idx] + rest_stride as f64)
            .round() as i32)
            + shift;
        let item_stride = (s1 - s0).max(1);
        let item_side = (item_stride - gap).clamp(side, (cross_limit - 36).max(side));
        let slot = if vertical {
            Rect(bounds.0, s0, bounds.2, item_stride)
        } else {
            Rect(s0, bounds.1, item_stride, bounds.3)
        };
        let bounce = if motion.bounce_slot == Some(idx) {
            motion.bounce_px.max(0.0).round() as i32
        } else {
            0
        };
        let center = s0 + item_stride / 2;
        // Enlarge the artwork by about 11%, using at most half of the gap on each side.
        let art_outset = ((item_side + 9) / 18).min(gap / 2);
        let icon = match config.position {
            DockPosition::Bottom => {
                // Anchor icon bottom baseline so magnification and bounce grow upward.
                let baseline_y = bounds.1 + pad.min(thickness - side) + side - bounce;
                Rect(
                    center - item_side / 2,
                    baseline_y - item_side,
                    item_side,
                    item_side,
                )
            }
            DockPosition::Left => {
                let baseline_x =
                    bounds.0 + (foot + dot_size + dot_gap).min(thickness - side) + bounce;
                Rect(baseline_x, center - item_side / 2, item_side, item_side)
            }
            DockPosition::Right => {
                let baseline_right = bounds.0 + pad.min(thickness - side) + side - bounce;
                Rect(
                    baseline_right - item_side,
                    center - item_side / 2,
                    item_side,
                    item_side,
                )
            }
        }
        .inset(-art_outset, -art_outset);
        let art_side = icon.2;
        let dimmed = item.state.pressed || motion.menu_open_slot == Some(idx);
        canvas.with_clip(viewport, |canvas| {
            if let Some(icon_img) = item.icon_image {
                canvas.framed_app_icon(icon, icon_img, 1.0, theme);
            } else if let Some(badge) = item.badge {
                let initial = item.name.chars().next().unwrap_or('A');
                canvas.launcher_app_icon(icon, badge, initial, 1.0, theme);
            } else {
                canvas.app_icon(icon, item.icon, theme);
            }

            // 40% dark mask while pressed or while the item's context menu is open.
            if dimmed {
                let pad_i = (art_side * 3 / 44).max(1);
                let tile_r = ((art_side as f32) * (10.0 / 38.0)).round().max(4.0) as i32;
                canvas.rounded_aa(icon.inset(pad_i, pad_i), tile_r, Color(0, 0, 0), 102);
            }

            if item.state.focused {
                let pad_i = (art_side * 3 / 44).max(1);
                let tile_r = ((art_side as f32) * (10.0 / 38.0)).round().max(4.0) as i32;
                let ring_rect = icon.inset(pad_i - 3, pad_i - 3);
                let ring_r = tile_r + 3;
                canvas.alpha_stroke_rounded(ring_rect, ring_r, 2, theme.accent, 235);
                canvas.alpha_stroke_rounded(
                    ring_rect.inset(2, 2),
                    (ring_r - 2).max(1),
                    1,
                    Color(255, 255, 255),
                    120,
                );
            }
        });
        if config.show_indicators {
            // Dot positioned at icon bottom + dot_gap (4x4 circle in theme.text).
            let ind_center_cross = match config.position {
                DockPosition::Bottom => {
                    bounds.1 + pad.min(thickness - side) + side + dot_gap + dot_size / 2
                }
                DockPosition::Left => bounds.0 + foot + dot_size / 2,
                DockPosition::Right => bounds.0 + thickness - foot - dot_size / 2,
            };
            canvas.with_clip(slot, |canvas| match item.indicator {
                DockIndicator::None => {}
                DockIndicator::Focused | DockIndicator::Running => {
                    let d = dot_size.max(4);
                    let marker = if vertical {
                        Rect(ind_center_cross - d / 2, center - d / 2, d, d)
                    } else {
                        Rect(center - d / 2, ind_center_cross - d / 2, d, d)
                    };
                    let alpha = if item.indicator == DockIndicator::Focused {
                        245
                    } else {
                        205
                    };
                    canvas.rounded_aa(marker, (d / 2).max(1), theme.text, alpha);
                }
                DockIndicator::Minimized => {
                    let d = (dot_size + 1).max(5);
                    let marker = if vertical {
                        Rect(ind_center_cross - d / 2, center - d / 2, d, d)
                    } else {
                        Rect(center - d / 2, ind_center_cross - d / 2, d, d)
                    };
                    canvas.alpha_stroke_rounded(marker, (d / 2).max(1), 1, theme.text, 200);
                }
            });
        }
        a11y.push(A11yNode {
            id: item.id,
            role: Role::Button,
            name: item.name.to_owned(),
            bounds: slot,
            focused: item.state.focused,
            disabled: false,
            checked: None,
            invalid: false,
        });
        slots.push(slot);
        icon_rects.push(icon);
    }

    let active = if motion.menu_open_slot.is_some() {
        None
    } else {
        items
            .iter()
            .position(|item| item.state.hovered)
            .or_else(|| items.iter().position(|item| item.state.focused))
    };
    if let Some(i) = active {
        draw_dock_label(
            canvas,
            a11y,
            viewport,
            bounds,
            slots[i],
            icon_rects[i],
            items[i].name,
            config.position,
            appearance,
        );
    }
    DockLayout {
        bounds,
        radius,
        items: slots,
        icon_rects,
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_dock_label(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    viewport: Rect,
    dock_bounds: Rect,
    slot: Rect,
    icon_rect: Rect,
    label: &str,
    position: DockPosition,
    appearance: Appearance,
) {
    // Bubble tooltip metrics: mediumRadius = 10, arrowWidth = 12, arrowLength = 6,
    // smallSpacing = 6, largeSpacing = 12.
    const TEXT_SIZE: u16 = 13;
    const BODY_HEIGHT: i32 = 26;
    const RADIUS: i32 = 10;
    const EDGE: i32 = 4;
    const SMALL_SPACING: i32 = 6;
    const LARGE_SPACING: i32 = 12;
    let theme = Theme::for_mode(appearance.mode);

    match position {
        DockPosition::Bottom => {
            let far_side = dock_bounds.1.min(icon_rect.1);
            let total_h = BODY_HEIGHT + DOCK_TIP_HEIGHT;
            let y = far_side - SMALL_SPACING - total_h;
            let limit = viewport.2 - EDGE * 2;
            if y < viewport.1 || limit < 24 {
                return;
            }
            let min_edge = bubble_minimum_edge_length(
                RADIUS as f32,
                DOCK_TIP_WIDTH as f32,
                DOCK_TIP_HEIGHT as f32,
                true,
            )
            .ceil() as i32;
            let text_w = canvas.measure_text(label, Face::Interface, TEXT_SIZE);
            let w = (text_w + (LARGE_SPACING * 3) / 2)
                .max(min_edge)
                .clamp(24, limit);
            let center = slot.0 + slot.2 / 2;
            let x = (center - w / 2).clamp(viewport.0 + EDGE, viewport.0 + viewport.2 - w - EDGE);
            let arrow_m = bubble_arrow_metrics(DOCK_TIP_WIDTH as f32, DOCK_TIP_HEIGHT as f32);
            let reserved = ((RADIUS as f32 * 1.5).min(w as f32 * 0.5)
                + arrow_m.footprint
                + BUBBLE_CORNER_CLEARANCE)
                .ceil() as i32;
            let tip = if w >= reserved * 2 {
                center.clamp(x + reserved, x + w - reserved)
            } else {
                x + w / 2
            };
            let body = Rect(x, y, w, BODY_HEIGHT);
            canvas.dock_glass_surface(
                body,
                RADIUS,
                Some(DockCalloutTip::Bottom(tip)),
                DockGlassSurface::Tooltip,
                None,
                appearance,
                false,
            );
            canvas.text_centered(
                body.inset(9, 0),
                label,
                Face::Interface,
                TEXT_SIZE,
                theme.text,
            );
            a11y.push(A11yNode {
                id: WidgetId(20),
                role: Role::Tooltip,
                name: label.to_owned(),
                bounds: Rect(x, y, w, total_h),
                focused: false,
                disabled: false,
                checked: None,
                invalid: false,
            });
        }
        DockPosition::Left => {
            // Vertical docks omit the arrow and add arrowLength to the gap (6 + 6 = 12).
            let far_side = (dock_bounds.0 + dock_bounds.2).max(icon_rect.0 + icon_rect.2);
            let gap = SMALL_SPACING + DOCK_TIP_HEIGHT;
            let x = far_side + gap;
            let limit = viewport.0 + viewport.2 - x - EDGE;
            if limit < 24 || viewport.3 < BODY_HEIGHT + 2 * EDGE {
                return;
            }
            let text_w = canvas.measure_text(label, Face::Interface, TEXT_SIZE);
            let w = (text_w + (LARGE_SPACING * 3) / 2).clamp(24, limit);
            let center = slot.1 + slot.3 / 2;
            let y = (center - BODY_HEIGHT / 2).clamp(
                viewport.1 + EDGE,
                viewport.1 + viewport.3 - BODY_HEIGHT - EDGE,
            );
            let body = Rect(x, y, w, BODY_HEIGHT);
            canvas.dock_glass_surface(
                body,
                RADIUS,
                None,
                DockGlassSurface::Tooltip,
                None,
                appearance,
                false,
            );
            canvas.text_centered(
                body.inset(9, 0),
                label,
                Face::Interface,
                TEXT_SIZE,
                theme.text,
            );
            a11y.push(A11yNode {
                id: WidgetId(20),
                role: Role::Tooltip,
                name: label.to_owned(),
                bounds: body,
                focused: false,
                disabled: false,
                checked: None,
                invalid: false,
            });
        }
        DockPosition::Right => {
            let far_side = dock_bounds.0.min(icon_rect.0);
            let gap = SMALL_SPACING + DOCK_TIP_HEIGHT;
            let avail = far_side - gap - viewport.0 - EDGE;
            if avail < 24 || viewport.3 < BODY_HEIGHT + 2 * EDGE {
                return;
            }
            let text_w = canvas.measure_text(label, Face::Interface, TEXT_SIZE);
            let w = (text_w + (LARGE_SPACING * 3) / 2).clamp(24, avail);
            let x = far_side - gap - w;
            let center = slot.1 + slot.3 / 2;
            let y = (center - BODY_HEIGHT / 2).clamp(
                viewport.1 + EDGE,
                viewport.1 + viewport.3 - BODY_HEIGHT - EDGE,
            );
            let body = Rect(x, y, w, BODY_HEIGHT);
            canvas.dock_glass_surface(
                body,
                RADIUS,
                None,
                DockGlassSurface::Tooltip,
                None,
                appearance,
                false,
            );
            canvas.text_centered(
                body.inset(9, 0),
                label,
                Face::Interface,
                TEXT_SIZE,
                theme.text,
            );
            a11y.push(A11yNode {
                id: WidgetId(20),
                role: Role::Tooltip,
                name: label.to_owned(),
                bounds: body,
                focused: false,
                disabled: false,
                checked: None,
                invalid: false,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dock_fits_narrow_viewports_and_keeps_trash_separate() {
        let items: [DockItem<'_>; 5] = std::array::from_fn(|i| DockItem {
            id: WidgetId(i as u64),
            name: if i == 4 { "Trash" } else { "App" },
            icon: if i == 4 { UiIcon::Trash } else { UiIcon::Apps },
            badge: None,
            icon_image: None,
            indicator: DockIndicator::None,
            separate_before: i == 4,
            state: ControlState::default(),
        });
        for width in [170, 390, 448] {
            for (icon_size, length, thickness, stride, divider, art_side) in
                [(36, 246, 58, 43, 16, 40), (54, 370, 86, 65, 24, 60)]
            {
                let config = DockConfig {
                    icon_size,
                    ..DockConfig::default()
                };
                crate::render_offscreen(width, DOCK_SURFACE_HEIGHT, 1, |canvas| {
                    let mut tree = A11yTree::default();
                    let viewport = Rect(0, 0, width, DOCK_SURFACE_HEIGHT);
                    let layout = draw_dock_with_config(
                        canvas,
                        &mut tree,
                        viewport,
                        &items,
                        Appearance::default(),
                        config,
                    );
                    assert_eq!(layout.bounds.intersection(viewport), layout.bounds);
                    assert_eq!(layout.items.len(), items.len());
                    assert_eq!(tree.nodes().len(), items.len());
                    let last_app = layout.items[3];
                    let group_gap = layout.items[4].0 - (last_app.0 + last_app.2);
                    assert!(group_gap > 0);
                    if width >= length {
                        assert_eq!(layout.bounds.2, length);
                        assert_eq!(layout.bounds.3, thickness);
                        assert_eq!(layout.items[0].2, stride);
                        assert_eq!(group_gap, divider);
                        assert_eq!(layout.icon_rects[0].2, art_side);
                    }
                    for (&slot, &icon) in layout.items.iter().zip(&layout.icon_rects) {
                        assert_eq!(icon.intersection(slot), icon);
                    }
                    assert!(
                        layout
                            .items
                            .windows(2)
                            .all(|pair| pair[0].intersection(pair[1]).2 == 0)
                    );
                })
                .unwrap();
            }
        }
    }

    #[test]
    fn edge_label_is_clamped_but_its_tip_follows_the_slot() {
        let viewport = Rect(0, 0, 140, DOCK_SURFACE_HEIGHT);
        let mut a11y = A11yTree::default();
        let mut layout = DockLayout::default();
        let items = [
            DockItem {
                id: WidgetId(0),
                name: "Settings",
                icon: UiIcon::Settings,
                badge: None,
                icon_image: None,
                indicator: DockIndicator::None,
                separate_before: false,
                state: ControlState {
                    focused: true,
                    ..ControlState::default()
                },
            },
            DockItem {
                id: WidgetId(1),
                name: "Кошик робочого столу",
                icon: UiIcon::Trash,
                badge: None,
                icon_image: None,
                indicator: DockIndicator::None,
                separate_before: true,
                state: ControlState {
                    hovered: true,
                    ..ControlState::default()
                },
            },
        ];
        let surface = crate::render_offscreen(viewport.2, viewport.3, 1, |canvas| {
            layout = draw_dock(canvas, &mut a11y, viewport, &items, Appearance::default());
        })
        .unwrap();
        let label = a11y
            .nodes()
            .iter()
            .find(|node| node.role == Role::Tooltip)
            .unwrap();
        assert_eq!(label.name, items[1].name);
        let rect = label.bounds;
        assert_eq!(rect.intersection(viewport), rect);
        let slot = layout.items[1];
        let tip_x = slot.0 + slot.2 / 2;
        let tip_y = rect.1 + rect.3 - 2;
        let alpha = |x, y| surface.pixels[((y * surface.width + x) * 4 + 3) as usize];
        assert!(alpha(tip_x, tip_y) > 0, "tip must reach towards the icon");
        assert_eq!(alpha(tip_x - 10, tip_y), 0, "tip must taper below the body");
        assert_eq!(alpha(tip_x, layout.bounds.1 - 1), 0, "gap above the panel");
        let body_alpha = alpha(layout.bounds.0 + layout.bounds.2 / 2, layout.bounds.1 + 3);
        assert!(
            (1..255).contains(&body_alpha),
            "panel must let the background through"
        );
    }

    #[test]
    fn dock_config_roundtrips_and_clamps_values() {
        let dir = std::env::temp_dir().join(format!("astra-dock-cfg-{}", std::process::id()));
        let path = dir.join("dock.toml");
        let cfg = DockConfig {
            icon_size: 64,
            magnification: 65,
            position: DockPosition::Left,
            style: DockStyle::Docked,
            auto_hide: true,
            show_trash: false,
            show_indicators: false,
        };
        cfg.save_to(&path).unwrap();
        assert_eq!(read_dock_config(&path).unwrap(), cfg);

        std::fs::write(
            &path,
            "icon_size = 200\nmagnification = 180\nposition = \"right\"\n",
        )
        .unwrap();
        let parsed = read_dock_config(&path).unwrap();
        assert_eq!(parsed.icon_size, DOCK_ICON_MAX);
        assert_eq!(parsed.magnification, 100);
        assert_eq!(parsed.position, DockPosition::Right);
        assert_eq!(parsed.style, DockStyle::Floating);
        assert!(parsed.show_trash);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dock_magnification_expands_hovered_slot_and_tooltip_stays_compact() {
        let items: [DockItem<'_>; 5] = std::array::from_fn(|i| DockItem {
            id: WidgetId(i as u64),
            name: if i == 2 { "Terminal" } else { "App" },
            icon: if i == 4 { UiIcon::Trash } else { UiIcon::Apps },
            badge: None,
            icon_image: None,
            indicator: if i == 1 {
                DockIndicator::Running
            } else if i == 2 {
                DockIndicator::Focused
            } else {
                DockIndicator::None
            },
            separate_before: i == 4,
            state: ControlState {
                hovered: i == 2,
                ..ControlState::default()
            },
        });
        let cfg = DockConfig {
            magnification: 75,
            ..DockConfig::default()
        };
        let (w, h) = cfg.surface_size(items.len(), 1);
        let mut resting = DockLayout::default();
        let mut magnified = DockLayout::default();
        let mut tip_bounds = Rect::default();
        crate::render_offscreen(w as i32, h as i32, 1, |canvas| {
            let mut a11y = A11yTree::default();
            resting = draw_dock_with_motion(
                canvas,
                &mut a11y,
                Rect(0, 0, w as i32, h as i32),
                &items,
                Appearance::default(),
                cfg,
                DockMotion::default(),
            );
            let mut a11y_mag = A11yTree::default();
            magnified = draw_dock_with_motion(
                canvas,
                &mut a11y_mag,
                Rect(0, 0, w as i32, h as i32),
                &items,
                Appearance::default(),
                cfg,
                DockMotion {
                    pointer_axis: Some((resting.items[2].0 + resting.items[2].2 / 2) as f32),
                    strength: 1.0,
                    ..DockMotion::default()
                },
            );
            tip_bounds = a11y_mag
                .nodes()
                .iter()
                .find(|n| n.role == Role::Tooltip)
                .unwrap()
                .bounds;
        })
        .unwrap();
        assert!(magnified.items[2].2 > resting.items[2].2 + 12);
        assert!(magnified.bounds.2 > resting.bounds.2);
        // Tooltip height: 26 px body + 6 px arrow = 32 px.
        assert_eq!(tip_bounds.3, 32);
        assert!(tip_bounds.1 >= 0);
    }

    #[test]
    fn magnification_field_is_symmetric_monotonic_and_exact_at_center() {
        let slot = 70.0;
        let peak = 1.5;
        let field = DockMagnification::new(200.0, 1.0, peak, slot);
        let mapped_width = field.map(200.0 + slot * 0.5) - field.map(200.0 - slot * 0.5);
        assert!(
            (mapped_width - slot * peak).abs() < 1e-6,
            "center slot should reach exact peak width"
        );
        let left = 200.0 - field.map(100.0);
        let right = field.map(300.0) - 200.0;
        assert!(
            (left - right).abs() < 1e-6,
            "displacement must be odd/symmetric"
        );
        let mut prev = field.map(-500.0);
        for x in -499..=900 {
            let cur = field.map(x as f64);
            assert!(cur > prev, "field mapping must be strictly monotonic");
            prev = cur;
        }
    }

    #[test]
    fn dock_bounce_curve_rises_falls_and_ends() {
        assert_eq!(dock_bounce_lift(0.0), Some(0.0));
        let peak = dock_bounce_lift(DOCK_BOUNCE_RISE_MS).unwrap();
        assert!((peak - 1.0).abs() < 1e-6);
        let mid_fall = dock_bounce_lift(DOCK_BOUNCE_RISE_MS + DOCK_BOUNCE_FALL_MS * 0.5).unwrap();
        assert!(mid_fall > 0.0 && mid_fall < 1.0);
        assert!(dock_bounce_lift(DOCK_BOUNCE_TOTAL_MS + 1.0).is_none());
    }

    #[test]
    fn vertical_and_docked_layouts_render_cleanly() {
        let items: [DockItem<'_>; 4] = std::array::from_fn(|i| DockItem {
            id: WidgetId(i as u64),
            name: "Files",
            icon: UiIcon::Folder,
            badge: None,
            icon_image: None,
            indicator: DockIndicator::Focused,
            separate_before: i == 3,
            state: ControlState {
                hovered: i == 1,
                ..ControlState::default()
            },
        });
        for pos in [
            DockPosition::Left,
            DockPosition::Bottom,
            DockPosition::Right,
        ] {
            for style in [DockStyle::Floating, DockStyle::Docked] {
                let cfg = DockConfig {
                    icon_size: 48,
                    magnification: 50,
                    position: pos,
                    style,
                    auto_hide: false,
                    show_trash: true,
                    show_indicators: true,
                };
                let (w, h) = cfg.surface_size(items.len(), 1);
                let surface = crate::render_offscreen(w as i32, h as i32, 1, |canvas| {
                    let mut a11y = A11yTree::default();
                    let layout = draw_dock_with_config(
                        canvas,
                        &mut a11y,
                        Rect(0, 0, w as i32, h as i32),
                        &items,
                        Appearance::default(),
                        cfg,
                    );
                    assert_eq!(layout.items.len(), items.len());
                    assert!(a11y.nodes().iter().any(|n| n.role == Role::Tooltip));
                })
                .unwrap();
                assert_eq!(surface.width, w as i32);
            }
        }
    }

    #[test]
    fn dock_bounce_and_slide_motion_render_cleanly_without_overflow() {
        let items: [DockItem<'_>; 3] = std::array::from_fn(|i| DockItem {
            id: WidgetId(i as u64),
            name: "Terminal",
            icon: UiIcon::Terminal,
            badge: None,
            icon_image: None,
            indicator: match i {
                0 => DockIndicator::Focused,
                1 => DockIndicator::Minimized,
                _ => DockIndicator::Running,
            },
            separate_before: false,
            state: ControlState {
                focused: i == 2,
                ..ControlState::default()
            },
        });
        let cfg = DockConfig::default();
        let (w, h) = cfg.surface_size(items.len(), 0);
        let resting = crate::render_offscreen(w as i32, h as i32, 1, |canvas| {
            let mut a11y = A11yTree::default();
            draw_dock_with_motion(
                canvas,
                &mut a11y,
                Rect(0, 0, w as i32, h as i32),
                &items,
                Appearance::default(),
                cfg,
                DockMotion::default(),
            );
        })
        .unwrap();
        let bounced = crate::render_offscreen(w as i32, h as i32, 1, |canvas| {
            let mut a11y = A11yTree::default();
            draw_dock_with_motion(
                canvas,
                &mut a11y,
                Rect(0, 0, w as i32, h as i32),
                &items,
                Appearance::default(),
                cfg,
                DockMotion {
                    pointer_axis: Some((w / 2) as f32),
                    strength: 0.0,
                    bounce_slot: Some(1),
                    bounce_px: 12.0,
                    ..DockMotion::default()
                },
            );
        })
        .unwrap();
        assert_ne!(
            resting.pixels, bounced.pixels,
            "bounced slot should shift icon upwards"
        );
        let slid = crate::render_offscreen(w as i32, h as i32, 1, |canvas| {
            let mut a11y = A11yTree::default();
            let layout = draw_dock_with_motion(
                canvas,
                &mut a11y,
                Rect(0, 0, w as i32, h as i32),
                &items,
                Appearance::default(),
                cfg,
                DockMotion {
                    slide_offset: 32.0,
                    ..DockMotion::default()
                },
            );
            assert!(layout.bounds.1 > h as i32 - DOCK_HEIGHT);
        })
        .unwrap();
        assert_eq!(slid.width, w as i32);
    }
}
