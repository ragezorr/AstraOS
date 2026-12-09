use crate::dock::DockPosition;

use super::{Appearance, Canvas, Color, Rect, Theme, sdf_box};

pub(crate) const DOCK_TIP_HEIGHT: i32 = 4;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DockCalloutTip {
    Bottom(i32),
    Left(i32),
    Right(i32),
}

fn panel_tint(intensity: u8, dark: bool) -> (Color, u8) {
    let (clear, balanced, frosted) = if dark {
        ((52, 42), (42, 88), (36, 152))
    } else {
        ((216, 46), (236, 98), (250, 170))
    };
    let amount = f32::from(intensity.min(100)) / 50.0;
    let (from, to, position) = if amount <= 1.0 {
        (clear, balanced, amount)
    } else {
        (balanced, frosted, amount - 1.0)
    };
    let interpolate = |a, b| (a as f32 + (b - a) as f32 * position).round() as u8;
    let shade = interpolate(from.0, to.0);
    (Color(shade, shade, shade), interpolate(from.1, to.1))
}

impl Canvas<'_> {
    /// A translucent Wayland surface with directional frosted-glass edge lighting.
    /// The optional tip joins the callout without a seam, and `docked_edge`
    /// flattens the screen-touching edge for edge-attached Dock shelves.
    pub(crate) fn dock_glass(
        &mut self,
        body: Rect,
        radius: i32,
        tip: Option<DockCalloutTip>,
        docked_edge: Option<DockPosition>,
        appearance: Appearance,
    ) {
        let theme = Theme::for_mode(appearance.mode);
        let dark = theme.is_dark();
        let callout = tip.is_some();
        let (tint, opacity) = match (callout, dark) {
            (false, _) => panel_tint(appearance.glass_intensity, dark),
            (true, false) => (
                Color(246, 247, 250),
                appearance.effective_glass_alpha(234).max(208),
            ),
            (true, true) => (
                Color(40, 42, 47),
                appearance.effective_glass_alpha(236).max(208),
            ),
        };
        let solid = appearance.reduced_transparency;
        let (tint, opacity) = if solid {
            (theme.panel, 255)
        } else {
            (tint, opacity)
        };
        let radius = radius.min(body.2 / 2).min(body.3 / 2).max(0) as f32;
        let pixel_scale = self.scale;
        let scale = pixel_scale as f32;
        let Rect(x, y, w, h) = body;
        let (pad_l, pad_r, pad_b) = match tip {
            Some(DockCalloutTip::Bottom(_)) => (0, 0, DOCK_TIP_HEIGHT),
            Some(DockCalloutTip::Left(_)) => (DOCK_TIP_HEIGHT, 0, 0),
            Some(DockCalloutTip::Right(_)) => (0, DOCK_TIP_HEIGHT, 0),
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
        // stay square and have no rim or outer hairline against the monitor bezel.
        let extend = if docked_edge.is_some() {
            radius + 4.0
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
        let vertical_panel = !callout && h > w;

        for py in bounds.1..bounds.1 + bounds.3 {
            let world_y = (py as f32 + 0.5) / scale;
            let rel_y = world_y - center_y;
            let abs_y = rel_y.abs();
            let qy = abs_y - (half_h - radius);

            for px in bounds.0..bounds.0 + bounds.2 {
                let world_x = (px as f32 + 0.5) / scale;
                let rel_x = world_x - center_x;
                let abs_x = rel_x.abs();
                let qx = abs_x - (half_w - radius);

                let mut distance = sdf_box(abs_x, abs_y, half_w, half_h, radius);
                let mut on_tip = false;
                if let Some(tip) = tip {
                    let tail = match tip {
                        DockCalloutTip::Bottom(tip_x) => {
                            let tail_y = world_y - (y + h) as f32;
                            if tail_y >= -2.0 {
                                let tail_w =
                                    5.4 - tail_y.max(0.0) * 0.92 - tail_y.max(0.0).sqrt() * 1.05;
                                Some(
                                    (((world_x - tip_x as f32).abs() - tail_w) * 0.72)
                                        .max(tail_y - 3.8)
                                        .max(-tail_y - 2.5),
                                )
                            } else {
                                None
                            }
                        }
                        DockCalloutTip::Left(tip_y) => {
                            let tail_x = x as f32 - world_x;
                            if tail_x >= -2.0 {
                                let tail_h =
                                    5.4 - tail_x.max(0.0) * 0.92 - tail_x.max(0.0).sqrt() * 1.05;
                                Some(
                                    (((world_y - tip_y as f32).abs() - tail_h) * 0.72)
                                        .max(tail_x - 3.8)
                                        .max(-tail_x - 2.5),
                                )
                            } else {
                                None
                            }
                        }
                        DockCalloutTip::Right(tip_y) => {
                            let tail_x = world_x - (x + w) as f32;
                            if tail_x >= -2.0 {
                                let tail_h =
                                    5.4 - tail_x.max(0.0) * 0.92 - tail_x.max(0.0).sqrt() * 1.05;
                                Some(
                                    (((world_y - tip_y as f32).abs() - tail_h) * 0.72)
                                        .max(tail_x - 3.8)
                                        .max(-tail_x - 2.5),
                                )
                            } else {
                                None
                            }
                        }
                    };
                    if let Some(tail) = tail
                        && tail < distance
                    {
                        distance = tail;
                        on_tip = true;
                    }
                }

                let fill = (0.5 - distance * scale).clamp(0.0, 1.0);
                if fill <= 0.0 {
                    continue;
                }

                // Base translucent or solid body fill.
                self.alpha_fill_scaled(
                    px,
                    py,
                    1,
                    1,
                    tint,
                    (fill * f32::from(opacity)).round() as u8,
                );

                // Compute outward unit normal for directional glass rim lighting
                // (avoids a harsh uniform bright wireframe border on left/right sides).
                let (nx, ny) = if on_tip {
                    (0.0, 0.35)
                } else if qx > 0.0 && qy > 0.0 {
                    let len = (qx * qx + qy * qy).sqrt().max(1e-4);
                    (rel_x.signum() * qx / len, rel_y.signum() * qy / len)
                } else if qx > qy {
                    (rel_x.signum(), 0.0)
                } else {
                    (0.0, rel_y.signum())
                };

                // Light from above: bright catch-light along the top lip, fading
                // smoothly to zero on the vertical sides, with a soft bounce at bottom.
                let top_bottom = ny.abs() * (1.0 - 0.74 * (0.5 + 0.5 * ny));
                let lit = if vertical_panel {
                    let inner_x = match docked_edge {
                        Some(DockPosition::Left) => nx.max(0.0),
                        Some(DockPosition::Right) => (-nx).max(0.0),
                        _ => nx.abs() * 0.5,
                    };
                    top_bottom.max(inner_x * 0.24)
                } else {
                    top_bottom
                };

                let outer = fill - (0.5 - (distance + 0.65) * scale).clamp(0.0, 1.0);
                let inner_rim = (0.5 - (distance + 0.45) * scale).clamp(0.0, 1.0)
                    - (0.5 - (distance + 1.25) * scale).clamp(0.0, 1.0);

                if solid {
                    if outer > 0.0 {
                        let border_a = if dark { 140.0 } else { 155.0 };
                        self.alpha_fill_scaled(
                            px,
                            py,
                            1,
                            1,
                            theme.border,
                            (outer * border_a).round() as u8,
                        );
                    }
                    if inner_rim > 0.0 && lit > 0.01 {
                        let hi = if dark { 26.0 } else { 78.0 };
                        self.alpha_fill_scaled(
                            px,
                            py,
                            1,
                            1,
                            Color(255, 255, 255),
                            (inner_rim * lit * hi).round() as u8,
                        );
                    }
                } else if callout {
                    if outer > 0.0 {
                        let shade_a = if dark { 52.0 } else { 26.0 };
                        self.alpha_fill_scaled(
                            px,
                            py,
                            1,
                            1,
                            Color(0, 0, 0),
                            (outer * shade_a).round() as u8,
                        );
                    }
                    if inner_rim > 0.0 {
                        let hi = if dark {
                            12.0 + 36.0 * top_bottom
                        } else {
                            20.0 + 54.0 * top_bottom
                        };
                        self.alpha_fill_scaled(
                            px,
                            py,
                            1,
                            1,
                            Color(255, 255, 255),
                            (inner_rim * hi).round() as u8,
                        );
                    }
                } else {
                    // Subtle dark outer edge grounds the glass pill against bright windows
                    // without creating a bright white outline on dark wallpapers.
                    if outer > 0.0 {
                        let shade_a = if dark {
                            28.0 + 18.0 * nx * nx
                        } else {
                            20.0 + 14.0 * nx * nx
                        };
                        self.alpha_fill_scaled(
                            px,
                            py,
                            1,
                            1,
                            Color(0, 0, 0),
                            (outer * shade_a).round() as u8,
                        );
                    }
                    // Directional top/bottom specular glass rim.
                    if inner_rim > 0.0 && lit > 0.01 {
                        let spec_a = if dark { 64.0 } else { 86.0 };
                        self.alpha_fill_scaled(
                            px,
                            py,
                            1,
                            1,
                            Color(255, 255, 255),
                            (inner_rim * lit * spec_a).round() as u8,
                        );
                    }
                    // Gentle 2.2px inner glass sheen under the lit lip.
                    let inset = (-distance - 0.5).max(0.0);
                    if inset < 5.0 && lit > 0.02 {
                        let sheen = (-inset / 2.2).exp() * fill * (1.0 - outer);
                        let sheen_a = (sheen * lit * if dark { 12.0 } else { 18.0 }).round() as u8;
                        if sheen_a > 0 {
                            self.alpha_fill_scaled(px, py, 1, 1, Color(255, 255, 255), sheen_a);
                        }
                    }
                }
            }
        }
    }
}
