use std::path::{Path, PathBuf};

use crate::{
    A11yNode, A11yTree, AppBadgeKind, AppIconImage, Appearance, Canvas, ControlState, Face, Rect,
    Role, Theme, UiIcon, WidgetId,
    canvas::dock_glass::{DOCK_TIP_HEIGHT, DockCalloutTip},
};

pub const DOCK_ICON_MIN: u8 = 36;
pub const DOCK_ICON_DEFAULT: u8 = 54;
pub const DOCK_ICON_MAX: u8 = 72;
pub const DOCK_HEIGHT: i32 = 86;
pub const DOCK_MARGIN: i32 = 5;
pub const DOCK_SURFACE_HEIGHT: i32 = 138;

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
        let gap = scaled(16);
        let pad = scaled(16);
        let divider = ((gap as f32 * 1.5 + 0.5).floor() as i32).max(1);
        let dot_gap = scaled(6);
        let dot_size = scaled(4);
        let foot = scaled(6);
        let thickness = pad + icon + dot_gap + dot_size + foot;
        let radius = ((thickness as f32 * (28.0 / DOCK_HEIGHT as f32)) + 0.01).floor() as i32;
        Self {
            icon_size: icon,
            gap,
            pad,
            divider,
            dot_gap,
            dot_size,
            foot,
            thickness,
            radius: radius.max(8),
        }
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
        let extra_main = extra_cross * 2 + extra_cross / 2;
        if self.position.is_vertical() {
            let width = (m.thickness + extra_cross + 170).max(240);
            let height = (nominal_length + extra_main + 48).max(200);
            (width as u32, height as u32)
        } else {
            let width = (nominal_length + extra_main + 58).max(240);
            let height = m.thickness + extra_cross + 48;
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
    /// Pointer coordinate along the Dock's main axis (X for Bottom, Y for Left/Right).
    pub pointer_axis: Option<f32>,
    /// Animated magnification blend factor in `0.0..=1.0`.
    pub strength: f32,
}

#[derive(Default)]
pub struct DockLayout {
    pub bounds: Rect,
    pub radius: i32,
    pub items: Vec<Rect>,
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
    let radius = (thickness * 28 / DOCK_HEIGHT).max(6);

    // Compute per-icon magnified side lengths via smooth cosine bell around pointer.
    let mut sides = vec![side; items.len()];
    let mag_strength = motion.strength.clamp(0.0, 1.0);
    let max_scale = config.magnification_scale();
    if config.magnification > 0 && mag_strength > 0.001 && max_scale > 1.001 {
        let rest_start = if vertical {
            viewport.1 + (viewport.3 - rest_length) / 2
        } else {
            viewport.0 + (viewport.2 - rest_length) / 2
        };
        let mut rest_centers = Vec::with_capacity(items.len());
        let mut rc = rest_start + pad;
        for item in items {
            if item.separate_before {
                rc += divider;
            }
            rest_centers.push(rc as f32 + side as f32 * 0.5);
            rc += rest_stride;
        }
        let ptr_axis = motion.pointer_axis.or_else(|| {
            items
                .iter()
                .position(|item| item.state.hovered)
                .map(|idx| rest_centers[idx])
        });
        if let Some(ptr) = ptr_axis {
            let wave_radius = (rest_stride as f32 * 2.15).max(1.0);
            let max_cross_side = (cross_limit - 36).max(side);
            let mut total_extra = 0i32;
            for (idx, center) in rest_centers.iter().enumerate() {
                let d = ((ptr - center).abs() / wave_radius).min(1.0);
                let bell = 0.5 * (1.0 + (std::f32::consts::PI * d).cos());
                let scale_i = 1.0 + (max_scale - 1.0) * bell * mag_strength;
                let s = ((side as f32 * scale_i).round() as i32).clamp(side, max_cross_side);
                sides[idx] = s;
                total_extra += s - side;
            }
            let avail_extra = (main_limit - rest_length).max(0);
            if total_extra > avail_extra && total_extra > 0 {
                let ratio = avail_extra as f32 / total_extra as f32;
                for s in &mut sides {
                    let delta = ((*s - side) as f32 * ratio).floor() as i32;
                    *s = side + delta;
                }
            }
        }
    }

    let length: i32 = sides.iter().sum::<i32>() + gap * (count - 1) + pad * 2 + divider * groups;
    let bounds = match config.position {
        DockPosition::Bottom => Rect(
            viewport.0 + (viewport.2 - length) / 2,
            viewport.1 + viewport.3 - thickness,
            length,
            thickness,
        ),
        DockPosition::Left => Rect(
            viewport.0,
            viewport.1 + (viewport.3 - length) / 2,
            thickness,
            length,
        ),
        DockPosition::Right => Rect(
            viewport.0 + viewport.2 - thickness,
            viewport.1 + (viewport.3 - length) / 2,
            thickness,
            length,
        ),
    };
    let docked_edge = (config.style == DockStyle::Docked).then_some(config.position);
    canvas.dock_glass(bounds, radius, None, docked_edge, appearance);

    let mut slots = Vec::with_capacity(items.len());
    let mut icon_rects = Vec::with_capacity(items.len());
    let mut cursor = if vertical {
        bounds.1 + pad - gap / 2
    } else {
        bounds.0 + pad - gap / 2
    };
    for (idx, item) in items.iter().enumerate() {
        if item.separate_before {
            if divider > 0 {
                let div_len = (thickness * 48 / DOCK_HEIGHT).max(8);
                let div_rect = if vertical {
                    Rect(
                        bounds.0 + (thickness - div_len) / 2,
                        cursor + divider / 2,
                        div_len,
                        1,
                    )
                } else {
                    Rect(
                        cursor + divider / 2,
                        bounds.1 + (thickness - div_len) / 2,
                        1,
                        div_len,
                    )
                };
                canvas.alpha_fill(div_rect, theme.text, 64);
            }
            cursor += divider;
        }
        let item_side = sides[idx];
        let item_stride = item_side + gap;
        let slot = if vertical {
            Rect(bounds.0, cursor, bounds.2, item_stride)
        } else {
            Rect(cursor, bounds.1, item_stride, bounds.3)
        };
        let press_shift = i32::from(item.state.pressed);
        let center = cursor + item_stride / 2;
        let icon = match config.position {
            DockPosition::Bottom => {
                // Anchor icon bottom baseline so magnification grows smoothly upward.
                let baseline_y = bounds.1 + pad.min(thickness - side) + side + press_shift;
                Rect(
                    center - item_side / 2,
                    baseline_y - item_side,
                    item_side,
                    item_side,
                )
            }
            DockPosition::Left => {
                // Anchor icon left baseline so magnification grows smoothly rightward.
                let baseline_x =
                    bounds.0 + (foot + dot_size + dot_gap).min(thickness - side) + press_shift;
                Rect(baseline_x, center - item_side / 2, item_side, item_side)
            }
            DockPosition::Right => {
                // Anchor icon right baseline so magnification grows smoothly leftward.
                let baseline_right = bounds.0 + pad.min(thickness - side) + side - press_shift;
                Rect(
                    baseline_right - item_side,
                    center - item_side / 2,
                    item_side,
                    item_side,
                )
            }
        };
        canvas.with_clip(viewport, |canvas| {
            if item.state.focused {
                canvas.rounded_aa(icon.inset(-2, -2), 11, theme.accent, 220);
            }
            if let Some(icon_img) = item.icon_image {
                canvas.framed_app_icon(icon, icon_img, 1.0, theme);
            } else if let Some(badge) = item.badge {
                let initial = item.name.chars().next().unwrap_or('A');
                canvas.launcher_app_icon(icon, badge, initial, 1.0, theme);
            } else {
                canvas.app_icon(icon, item.icon, theme);
            }
        });
        if config.show_indicators {
            let ind_center_cross = match config.position {
                DockPosition::Bottom => bounds.1 + thickness - foot - dot_size / 2,
                DockPosition::Left => bounds.0 + foot + dot_size / 2,
                DockPosition::Right => bounds.0 + thickness - foot - dot_size / 2,
            };
            canvas.with_clip(slot, |canvas| match item.indicator {
                DockIndicator::None => {}
                DockIndicator::Focused => {
                    let pill_len = (dot_size * 3).max(10);
                    let pill_thick = dot_size.max(3);
                    let marker = if vertical {
                        Rect(
                            ind_center_cross - pill_thick / 2,
                            center - pill_len / 2,
                            pill_thick,
                            pill_len,
                        )
                    } else {
                        Rect(
                            center - pill_len / 2,
                            ind_center_cross - pill_thick / 2,
                            pill_len,
                            pill_thick,
                        )
                    };
                    canvas.rounded_aa(marker, (pill_thick / 2).max(1), theme.text, 245);
                }
                DockIndicator::Running => {
                    let d = (dot_size + 1).max(4);
                    let marker = if vertical {
                        Rect(ind_center_cross - d / 2, center - d / 2, d, d)
                    } else {
                        Rect(center - d / 2, ind_center_cross - d / 2, d, d)
                    };
                    canvas.rounded_aa(marker, (d / 2).max(1), theme.text, 190);
                }
                DockIndicator::Minimized => {
                    let d = dot_size.max(3);
                    let marker = if vertical {
                        Rect(ind_center_cross - d / 2, center - d / 2, d, d)
                    } else {
                        Rect(center - d / 2, ind_center_cross - d / 2, d, d)
                    };
                    canvas.rounded_aa(marker, (d / 2).max(1), theme.text, 105);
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
        cursor += item_stride;
    }

    let active = items
        .iter()
        .position(|item| item.state.hovered)
        .or_else(|| items.iter().position(|item| item.state.focused));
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
    const TEXT_SIZE: u16 = 12;
    const HEIGHT: i32 = 24;
    const RADIUS: i32 = 8;
    const EDGE: i32 = 4;
    const GAP: i32 = 5;
    let theme = Theme::for_mode(appearance.mode);

    match position {
        DockPosition::Bottom => {
            let anchor_top = dock_bounds.1.min(icon_rect.1);
            let y = anchor_top - GAP - DOCK_TIP_HEIGHT - HEIGHT;
            let limit = viewport.2 - EDGE * 2;
            if y < viewport.1 || limit < 24 {
                return;
            }
            let w = (canvas.measure_text(label, Face::Interface, TEXT_SIZE) + 18).clamp(24, limit);
            let center = slot.0 + slot.2 / 2;
            let x = (center - w / 2).clamp(viewport.0 + EDGE, viewport.0 + viewport.2 - w - EDGE);
            let tip = center.clamp(x + 8, x + w - 8);
            let body = Rect(x, y, w, HEIGHT);
            canvas.dock_glass(
                body,
                RADIUS,
                Some(DockCalloutTip::Bottom(tip)),
                None,
                appearance,
            );
            canvas.text_centered(
                body.inset(8, 0),
                label,
                Face::Interface,
                TEXT_SIZE,
                theme.text,
            );
            a11y.push(A11yNode {
                id: WidgetId(20),
                role: Role::Tooltip,
                name: label.to_owned(),
                bounds: Rect(x, y, w, HEIGHT + DOCK_TIP_HEIGHT),
                focused: false,
                disabled: false,
                checked: None,
                invalid: false,
            });
        }
        DockPosition::Left => {
            let anchor_right = (dock_bounds.0 + dock_bounds.2).max(icon_rect.0 + icon_rect.2);
            let x = anchor_right + GAP + DOCK_TIP_HEIGHT;
            let limit = viewport.0 + viewport.2 - x - EDGE;
            if limit < 24 {
                return;
            }
            let w = (canvas.measure_text(label, Face::Interface, TEXT_SIZE) + 18).clamp(24, limit);
            let center = slot.1 + slot.3 / 2;
            let y = (center - HEIGHT / 2)
                .clamp(viewport.1 + EDGE, viewport.1 + viewport.3 - HEIGHT - EDGE);
            let tip = center.clamp(y + 8, y + HEIGHT - 8);
            let body = Rect(x, y, w, HEIGHT);
            canvas.dock_glass(
                body,
                RADIUS,
                Some(DockCalloutTip::Left(tip)),
                None,
                appearance,
            );
            canvas.text_centered(
                body.inset(8, 0),
                label,
                Face::Interface,
                TEXT_SIZE,
                theme.text,
            );
            a11y.push(A11yNode {
                id: WidgetId(20),
                role: Role::Tooltip,
                name: label.to_owned(),
                bounds: Rect(x - DOCK_TIP_HEIGHT, y, w + DOCK_TIP_HEIGHT, HEIGHT),
                focused: false,
                disabled: false,
                checked: None,
                invalid: false,
            });
        }
        DockPosition::Right => {
            let anchor_left = dock_bounds.0.min(icon_rect.0);
            let avail = anchor_left - GAP - DOCK_TIP_HEIGHT - viewport.0 - EDGE;
            if avail < 24 {
                return;
            }
            let w = (canvas.measure_text(label, Face::Interface, TEXT_SIZE) + 18).clamp(24, avail);
            let x = anchor_left - GAP - DOCK_TIP_HEIGHT - w;
            let center = slot.1 + slot.3 / 2;
            let y = (center - HEIGHT / 2)
                .clamp(viewport.1 + EDGE, viewport.1 + viewport.3 - HEIGHT - EDGE);
            let tip = center.clamp(y + 8, y + HEIGHT - 8);
            let body = Rect(x, y, w, HEIGHT);
            canvas.dock_glass(
                body,
                RADIUS,
                Some(DockCalloutTip::Right(tip)),
                None,
                appearance,
            );
            canvas.text_centered(
                body.inset(8, 0),
                label,
                Face::Interface,
                TEXT_SIZE,
                theme.text,
            );
            a11y.push(A11yNode {
                id: WidgetId(20),
                role: Role::Tooltip,
                name: label.to_owned(),
                bounds: Rect(x, y, w + DOCK_TIP_HEIGHT, HEIGHT),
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
        for width in [170, 390, 448] {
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
            crate::render_offscreen(width, DOCK_SURFACE_HEIGHT, 1, |canvas| {
                let mut tree = A11yTree::default();
                let viewport = Rect(0, 0, width, DOCK_SURFACE_HEIGHT);
                let layout = draw_dock(canvas, &mut tree, viewport, &items, Appearance::default());
                assert_eq!(layout.bounds.intersection(viewport), layout.bounds);
                assert_eq!(layout.items.len(), items.len());
                assert_eq!(tree.nodes().len(), items.len());
                let last_app = layout.items[3];
                assert!(layout.items[4].0 > last_app.0 + last_app.2);
                if width >= 390 {
                    assert_eq!(layout.bounds.2, 390);
                    assert_eq!(layout.bounds.3, 86);
                    assert_eq!(layout.items[0].2, 70);
                    assert_eq!(layout.items[4].0 - (last_app.0 + last_app.2), 24);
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

    #[test]
    fn edge_label_is_clamped_but_its_tip_follows_the_slot() {
        let viewport = Rect(0, 0, 105, DOCK_SURFACE_HEIGHT);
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
        // Compact tooltip height: 24px body + 4px tip = 28px.
        assert_eq!(tip_bounds.3, 28);
        assert!(tip_bounds.1 >= 0);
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
}
