use crate::dock::DockPosition;

use super::{Appearance, Canvas, Color, Rect, ShadowLevel, Theme};

pub(crate) const BUBBLE_CORNER_CLEARANCE: f32 = 2.0;
pub(crate) const BUBBLE_TIP_RADIUS: f32 = 1.8;
pub(crate) const BUBBLE_BASE_RADIUS: f32 = 4.0;
pub(crate) const DOCK_TIP_WIDTH: i32 = 12;
pub(crate) const DOCK_TIP_HEIGHT: i32 = 6;
pub(crate) const DOCK_MENU_TIP_WIDTH: i32 = 14;
pub(crate) const DOCK_MENU_TIP_HEIGHT: i32 = 8;

/// Perceptual tint ramp LUT matching the compositor GPU glass shader.
const GLASS_PACE: [f32; 21] = [
    0.000, 0.048, 0.116, 0.174, 0.249, 0.314, 0.361, 0.398, 0.435, 0.469, 0.500, 0.587, 0.630,
    0.666, 0.701, 0.739, 0.781, 0.827, 0.879, 0.931, 1.000,
];

fn glass_amount(intensity: u8) -> f32 {
    let last = GLASS_PACE.len() - 1;
    let x = (f32::from(intensity.min(100)) / 100.0) * last as f32;
    let i = (x.floor() as usize).min(last - 1);
    GLASS_PACE[i] + (x - i as f32) * (GLASS_PACE[i + 1] - GLASS_PACE[i])
}

fn glass_blend(amount: f32, clear: f32, middle: f32, tinted: f32) -> f32 {
    let d0 = 2.0 * (middle - clear);
    let d1 = 2.0 * (tinted - middle);
    let mid = if d0 * d1 > 0.0 {
        2.0 * d0 * d1 / (d0 + d1)
    } else {
        0.0
    };
    let upper = amount > 0.5;
    let t = if upper {
        2.0 * amount - 1.0
    } else {
        2.0 * amount
    };
    let y0 = if upper { middle } else { clear };
    let y1 = if upper { tinted } else { middle };
    let m0 = 0.5 * if upper { mid } else { d0 };
    let m1 = 0.5 * if upper { d1 } else { mid };
    let t2 = t * t;
    let t3 = t2 * t;
    (2.0 * t3 - 3.0 * t2 + 1.0) * y0
        + (t3 - 2.0 * t2 + t) * m0
        + (3.0 * t2 - 2.0 * t3) * y1
        + (t3 - t2) * m1
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DockCalloutTip {
    Bottom(i32),
    Left(i32),
    Right(i32),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DockGlassSurface {
    Tray,
    Tooltip,
    Menu,
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct BubbleArrowMetrics {
    pub tip_radius: f32,
    pub tip_centre: f32,
    pub base_radius: f32,
    pub footprint: f32,
}

pub(crate) fn bubble_arrow_metrics(arrow_width: f32, arrow_length: f32) -> BubbleArrowMetrics {
    let hw = arrow_width * 0.5;
    let h = arrow_length;
    if hw <= 0.0 || h <= 0.0 {
        return BubbleArrowMetrics {
            tip_radius: 0.0,
            tip_centre: 0.0,
            base_radius: 0.0,
            footprint: 0.0,
        };
    }
    let slant = hw.hypot(h);
    let tip_radius = BUBBLE_TIP_RADIUS.clamp(0.0, h * hw / slant);
    let tip_centre = h - tip_radius * slant / hw;
    let tip_start = (hw * hw + tip_centre * h) / slant;
    let base_radius = BUBBLE_BASE_RADIUS.clamp(0.0, tip_start * h / (slant - hw).max(1e-4));
    let footprint = hw + base_radius * (slant - hw) / h;
    BubbleArrowMetrics {
        tip_radius,
        tip_centre,
        base_radius,
        footprint,
    }
}

pub(crate) fn bubble_minimum_edge_length(
    radius: f32,
    arrow_width: f32,
    arrow_length: f32,
    continuous_corners: bool,
) -> f32 {
    let corner = radius.max(0.0) * if continuous_corners { 1.5 } else { 1.0 };
    2.0 * (corner
        + bubble_arrow_metrics(arrow_width, arrow_length).footprint
        + BUBBLE_CORNER_CLEARANCE)
}

fn continuous_corner_extent(radius: f32, half_size: f32) -> f32 {
    (radius * 1.5).clamp(0.0, half_size.max(0.0))
}

/// Exact cubic superellipse (`x^3 + y^3 = 1`) signed distance matching `dock_glass.glsl`.
fn round_rect_continuous_sd(px: f32, py: f32, half_w: f32, half_h: f32, radius: f32) -> f32 {
    let rx = continuous_corner_extent(radius, half_w);
    let ry = continuous_corner_extent(radius, half_h);
    let ex = px.abs() - half_w;
    let ey = py.abs() - half_h;
    let dx = ex + rx;
    let dy = ey + ry;
    if rx.min(ry) <= 0.0 || dx.min(dy) <= 0.0 {
        return ex.max(ey);
    }
    let qx = dx / rx;
    let qy = dy / ry;
    let l = (qx * qx * qx + qy * qy * qy).cbrt();
    let gx = qx * qx / rx;
    let gy = qy * qy / ry;
    (l - 1.0) * l * l / gx.hypot(gy).max(1e-5)
}

fn round_rect_continuous_outward(
    px: f32,
    py: f32,
    half_w: f32,
    half_h: f32,
    radius: f32,
) -> (f32, f32) {
    let rx = continuous_corner_extent(radius, half_w);
    let ry = continuous_corner_extent(radius, half_h);
    let ex = px.abs() - half_w;
    let ey = py.abs() - half_h;
    let dx = ex + rx;
    let dy = ey + ry;
    if rx.min(ry) <= 0.0 || dx.min(dy) <= 0.0 {
        return if ex > ey {
            (px.signum(), 0.0)
        } else {
            (0.0, py.signum())
        };
    }
    let qx = dx / rx;
    let qy = dy / ry;
    let nx = qx * qx / rx;
    let ny = qy * qy / ry;
    let len = nx.hypot(ny).max(1e-5);
    (px.signum() * nx / len, py.signum() * ny / len)
}

fn dock_tint(intensity: u8, dark: bool) -> (Color, u8) {
    let amount = glass_amount(intensity);
    let blend = |c, m, t| glass_blend(amount, c, m, t);
    let alpha = if dark {
        blend(0.12, 0.29, 0.50)
    } else {
        blend(0.16, 0.25, 0.53)
    };
    let val = if alpha > 0.0 {
        if dark {
            blend(0.046, 0.110, 0.190) / alpha
        } else {
            blend(0.060, 0.150, 0.530) / alpha
        }
    } else {
        0.0
    };
    let c = (val.clamp(0.0, 1.0) * 255.0).round() as u8;
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    (Color(c, c, c), a)
}

/// Strength of the upper and lower edges of the Dock tray in the CPU and GLES renderers.
pub const DOCK_RIM_STRENGTH: (f32, f32) = (0.86, 0.24);

/// Tint shared by the CPU and compositor paths for text-bearing overlay menus.
pub fn menu_glass_tint(dark: bool) -> (Color, u8) {
    let tint = if dark {
        // The glass also receives light from the wallpaper, especially on pressed rows.
        Color(28, 28, 28)
    } else {
        Color(255, 255, 255)
    };
    (tint, 230)
}

impl Canvas<'_> {
    fn has_opaque_backdrop(&self, Rect(x, y, w, h): Rect) -> bool {
        if w <= 0 || h <= 0 {
            return false;
        }
        let s = self.scale;
        let cx = ((x + w / 2) * s).clamp(0, self.width.saturating_sub(1)) as usize;
        let cy = ((y + h / 2) * s).clamp(0, self.height.saturating_sub(1)) as usize;
        let idx = (cy * self.width as usize + cx) * 4;
        self.pixels.get(idx + 3).is_some_and(|&a| a > 16)
    }

    /// Translucent glass surface for the Dock tray, hover tooltip bubble, and
    /// Dock context menu bubble. When `compositor_glass` is true and the canvas
    /// has a transparent Wayland backdrop (live GLES compositor rendering), the
    /// tray/menu interior is left transparent so the compositor renders the GPU
    /// glass once with zero double-tinting or double-rimming.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn dock_glass(
        &mut self,
        body: Rect,
        radius: i32,
        tip: Option<DockCalloutTip>,
        docked_edge: Option<DockPosition>,
        appearance: Appearance,
        compositor_glass: bool,
    ) {
        let surface = if tip.is_some() {
            DockGlassSurface::Tooltip
        } else {
            DockGlassSurface::Tray
        };
        self.dock_glass_surface(
            body,
            radius,
            tip,
            surface,
            docked_edge,
            appearance,
            compositor_glass,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn dock_glass_surface(
        &mut self,
        body: Rect,
        radius: i32,
        tip: Option<DockCalloutTip>,
        surface: DockGlassSurface,
        docked_edge: Option<DockPosition>,
        appearance: Appearance,
        compositor_glass: bool,
    ) {
        let theme = Theme::for_mode(appearance.mode);
        let dark = theme.is_dark();
        let solid = appearance.reduced_transparency;
        let has_backdrop = self.has_opaque_backdrop(body);

        // Live GLES compositor renders the Dock tray and Dock context menu glass
        // directly behind the Wayland surface. Painting a second translucent body
        // or rim in the client would double-tint and double-rim the glass.
        if compositor_glass && !solid && !has_backdrop && surface != DockGlassSurface::Tooltip {
            return;
        }

        let (tint, opacity) = if solid {
            (theme.panel, 255)
        } else {
            match surface {
                DockGlassSurface::Tray => dock_tint(appearance.glass_intensity, dark),
                DockGlassSurface::Tooltip => {
                    let tint = if dark {
                        Color(44, 44, 44)
                    } else {
                        Color(255, 255, 255)
                    };
                    (tint, 153)
                }
                DockGlassSurface::Menu => menu_glass_tint(dark),
            }
        };
        let (rim_top, rim_bottom) = match surface {
            DockGlassSurface::Tray => DOCK_RIM_STRENGTH,
            DockGlassSurface::Menu | DockGlassSurface::Tooltip => (1.0, 1.0),
        };

        if has_backdrop {
            if docked_edge.is_none() {
                let shadow_level = match surface {
                    DockGlassSurface::Tray => ShadowLevel::Medium,
                    DockGlassSurface::Tooltip => ShadowLevel::Subtle,
                    DockGlassSurface::Menu => ShadowLevel::Overlay,
                };
                self.shadow_level_inner(body, radius, shadow_level, 0.9, theme, true);
            }
            if !solid {
                let amount = glass_amount(appearance.glass_intensity);
                let blur_sigma = match surface {
                    DockGlassSurface::Tray => glass_blend(amount, 0.6, 1.0, 8.0),
                    DockGlassSurface::Tooltip | DockGlassSurface::Menu => 6.0,
                };
                let blur_px = (blur_sigma * 2.0).round() as i32;
                let refract = surface == DockGlassSurface::Tray && amount < 0.85;
                self.blur_backdrop_refracted(body, radius, blur_px.max(1), refract);
            }
        }

        let radius = radius.min(body.2 / 2).min(body.3 / 2).max(0) as f32;
        let pixel_scale = self.scale;
        let scale = pixel_scale as f32;
        let Rect(x, y, w, h) = body;
        let (arrow_w, arrow_h) = match surface {
            DockGlassSurface::Menu => (DOCK_MENU_TIP_WIDTH as f32, DOCK_MENU_TIP_HEIGHT as f32),
            DockGlassSurface::Tooltip => (DOCK_TIP_WIDTH as f32, DOCK_TIP_HEIGHT as f32),
            DockGlassSurface::Tray => (0.0, 0.0),
        };
        let tip_pad = if tip.is_some() {
            arrow_h.ceil() as i32
        } else {
            0
        };
        let (pad_l, pad_r, pad_b) = match tip {
            Some(DockCalloutTip::Bottom(_)) => (0, 0, tip_pad),
            Some(DockCalloutTip::Left(_)) => (tip_pad, 0, 0),
            Some(DockCalloutTip::Right(_)) => (0, tip_pad, 0),
            None => (0, 0, 0),
        };
        let bounds = self.clip.intersection(Rect(
            (x - pad_l) * pixel_scale,
            y * pixel_scale,
            (w + pad_l + pad_r) * pixel_scale,
            (h + pad_b) * pixel_scale,
        ));
        if bounds.2 == 0 || bounds.3 == 0 {
            return;
        }

        // Extend the SDF box past a docked screen edge so those two corners
        // stay square with no rim or outer hairline against the monitor edge.
        let extend = if docked_edge.is_some() {
            radius * 1.5 + 4.0
        } else {
            0.0
        };
        let (box_x, box_y, box_w, box_h) = match docked_edge {
            Some(DockPosition::Bottom) => (x as f32, y as f32, w as f32, h as f32 + extend),
            Some(DockPosition::Left) => (x as f32 - extend, y as f32, w as f32 + extend, h as f32),
            Some(DockPosition::Right) => (x as f32, y as f32, w as f32 + extend, h as f32),
            None => (x as f32, y as f32, w as f32, h as f32),
        };
        let half_w = box_w * 0.5;
        let half_h = box_h * 0.5;
        let center_x = box_x + half_w;
        let center_y = box_y + half_h;

        let arrow_metrics = bubble_arrow_metrics(arrow_w, arrow_h);
        let arrow_info = tip.and_then(|t| {
            let edge_len = match t {
                DockCalloutTip::Bottom(_) => box_w,
                DockCalloutTip::Left(_) | DockCalloutTip::Right(_) => box_h,
            };
            let cr = continuous_corner_extent(radius, edge_len * 0.5);
            let reserved = cr + arrow_metrics.footprint + BUBBLE_CORNER_CLEARANCE;
            if edge_len < 2.0 * reserved || arrow_w <= 0.0 || arrow_h <= 0.0 {
                return None;
            }
            let raw_pos = match t {
                DockCalloutTip::Bottom(tx) => tx as f32 - box_x,
                DockCalloutTip::Left(ty) | DockCalloutTip::Right(ty) => ty as f32 - box_y,
            };
            let pos = raw_pos.clamp(reserved, edge_len - reserved);
            Some((t, pos))
        });

        let hw = arrow_w * 0.5;
        let slant = hw.hypot(arrow_h).max(1e-4);
        let nx_s = arrow_h / slant;
        let ny_s = hw / slant;
        let ext = arrow_h + arrow_metrics.base_radius + 16.0;
        let lit_w = (0.75 * scale).max(1.0) / scale;
        let shade_w = (0.5 * scale).max(1.0) / scale;

        for py in bounds.1..bounds.1 + bounds.3 {
            let world_y = (py as f32 + 0.5) / scale;
            let rel_y = world_y - center_y;

            for px in bounds.0..bounds.0 + bounds.2 {
                let world_x = (px as f32 + 0.5) / scale;
                let rel_x = world_x - center_x;

                let mut distance = round_rect_continuous_sd(rel_x, rel_y, half_w, half_h, radius);
                let mut in_arrow = false;

                if let Some((tip_edge, pos)) = arrow_info {
                    let (along, out_d, ext_rx, ext_ry, ext_hw, ext_hh) = match tip_edge {
                        DockCalloutTip::Bottom(_) => (
                            world_x - (box_x + pos),
                            world_y - (box_y + box_h),
                            rel_x,
                            rel_y - ext * 0.5,
                            half_w,
                            half_h + ext * 0.5,
                        ),
                        DockCalloutTip::Left(_) => (
                            world_y - (box_y + pos),
                            box_x - world_x,
                            rel_x + ext * 0.5,
                            rel_y,
                            half_w + ext * 0.5,
                            half_h,
                        ),
                        DockCalloutTip::Right(_) => (
                            world_y - (box_y + pos),
                            world_x - (box_x + box_w),
                            rel_x - ext * 0.5,
                            rel_y,
                            half_w + ext * 0.5,
                            half_h,
                        ),
                    };
                    let ax = along.abs();
                    let d_tri = if (-ax * hw + (out_d - arrow_metrics.tip_centre) * arrow_h) >= 0.0
                    {
                        ax.hypot(out_d - arrow_metrics.tip_centre) - arrow_metrics.tip_radius
                    } else {
                        (ax - hw) * nx_s + out_d * ny_s
                    };
                    let fvx = ax - arrow_metrics.footprint;
                    let fvy = out_d - arrow_metrics.base_radius;
                    let d_arrow = if fvx <= 0.0 && (fvx * hw - fvy * arrow_h) >= 0.0 {
                        arrow_metrics.base_radius - fvx.hypot(fvy)
                    } else {
                        d_tri
                    };
                    if ax < arrow_metrics.footprint {
                        let d_other =
                            round_rect_continuous_sd(ext_rx, ext_ry, ext_hw, ext_hh, radius);
                        distance = d_other.max(d_arrow);
                        in_arrow = out_d > -1.0;
                    } else if out_d > 0.0 && d_arrow < distance {
                        distance = d_arrow;
                        in_arrow = true;
                    }
                }

                let fill = (0.5 - distance * scale).clamp(0.0, 1.0);
                if fill <= 0.0 {
                    continue;
                }

                let body_alpha = (fill * f32::from(opacity)).round() as u8;
                self.alpha_fill_scaled(px, py, 1, 1, tint, body_alpha);

                let (nx, ny) = if in_arrow {
                    match arrow_info.map(|(t, _)| t) {
                        Some(DockCalloutTip::Bottom(_)) => (0.0, 1.0),
                        Some(DockCalloutTip::Left(_)) => (-1.0, 0.0),
                        Some(DockCalloutTip::Right(_)) => (1.0, 0.0),
                        None => (0.0, 1.0),
                    }
                } else {
                    round_rect_continuous_outward(rel_x, rel_y, half_w, half_h, radius)
                };

                if solid {
                    let outer = fill - (0.5 - (distance + 0.6) * scale).clamp(0.0, 1.0);
                    if outer > 0.0 {
                        let border_a = if dark { 145.0 } else { 155.0 };
                        self.alpha_fill_scaled(
                            px,
                            py,
                            1,
                            1,
                            theme.border,
                            (outer * border_a).round() as u8,
                        );
                    }
                    continue;
                }

                // Match the directional rim lighting in `dock_glass.glsl`.
                let toward_bottom = 0.5 + 0.5 * ny;
                let lit = ny.abs() * (rim_top + (0.35 * rim_bottom - rim_top) * toward_bottom);
                let rim_strength = rim_top + (rim_bottom - rim_top) * toward_bottom;
                let inner_d = -distance;
                if inner_d >= 0.0 {
                    // Subtle inner glow near the rim (0.075 * lit)
                    if inner_d < 4.5 && lit > 0.01 {
                        let t = ((inner_d - lit_w * 0.5) / 4.0).clamp(0.0, 1.0);
                        let smooth = 1.0 - t * t * (3.0 - 2.0 * t);
                        let glow = smooth * lit * 0.075;
                        let glow_a = (glow * fill * 255.0).clamp(0.0, 255.0).round() as u8;
                        if glow_a > 0 {
                            self.alpha_fill_scaled(px, py, 1, 1, Color(255, 255, 255), glow_a);
                        }
                    }
                    // Specular hairline (0.43 * lit)
                    let hairline = (1.0 - (inner_d / lit_w).clamp(0.0, 1.0)) * lit * 0.43;
                    let hair_a = (hairline * fill * 255.0).clamp(0.0, 255.0).round() as u8;
                    if hair_a > 0 {
                        self.alpha_fill_scaled(px, py, 1, 1, Color(255, 255, 255), hair_a);
                    }
                    // Subtle outer edge darkening strongest at horizontal flanks
                    let shade_band = 1.0 - (inner_d / shade_w).clamp(0.0, 1.0);
                    let shade = shade_band * (0.3 + 0.7 * nx * nx) * 0.14 * rim_strength;
                    let shade_a = (shade * fill * 255.0).clamp(0.0, 255.0).round() as u8;
                    if shade_a > 0 {
                        self.alpha_fill_scaled(px, py, 1, 1, Color(0, 0, 0), shade_a);
                    }
                }
            }
        }
    }
}
