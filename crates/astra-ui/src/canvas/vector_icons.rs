use super::{Canvas, Color, Metrics, Rect, UiIcon, sdf_box, status_icons::line};

/// Renders detailed subpixel-antialiased vector icons for toolbars, sidebars,
/// and file manager views. Returns `true` if handled.
pub(super) fn draw_vector_icon(
    canvas: &mut Canvas<'_>,
    cx: i32,
    cy: i32,
    icon: UiIcon,
    color: Color,
) -> bool {
    if !supports(icon) {
        return false;
    }
    let half = Metrics::ICON_SMALL / 2 + 1;
    let scale = canvas.scale as f32;
    let center_x = cx as f32;
    let center_y = cy as f32;
    let bounds = canvas.clip.intersection(Rect(
        (cx - half) * canvas.scale,
        (cy - half) * canvas.scale,
        half * 2 * canvas.scale,
        half * 2 * canvas.scale,
    ));
    if bounds.2 == 0 || bounds.3 == 0 {
        return true;
    }

    for py in bounds.1..bounds.1 + bounds.3 {
        let ly = (py as f32 + 0.5) / scale - center_y;
        for px in bounds.0..bounds.0 + bounds.2 {
            let lx = (px as f32 + 0.5) / scale - center_x;
            sample_icon(canvas, px, py, scale, lx, ly, icon, color);
        }
    }
    true
}

fn supports(icon: UiIcon) -> bool {
    matches!(
        icon,
        UiIcon::Check
            | UiIcon::ChevronDown
            | UiIcon::ChevronsUpDown
            | UiIcon::ChevronLeft
            | UiIcon::ChevronRight
            | UiIcon::Search
            | UiIcon::Plus
            | UiIcon::Minus
            | UiIcon::Close
            | UiIcon::More
            | UiIcon::List
            | UiIcon::Grid
            | UiIcon::Columns
            | UiIcon::Folder
            | UiIcon::FolderPlus
            | UiIcon::File
            | UiIcon::Home
            | UiIcon::Display
            | UiIcon::Download
            | UiIcon::Image
            | UiIcon::Star
            | UiIcon::Trash
            | UiIcon::TrashFull
            | UiIcon::Disk
    )
}

#[inline]
fn cov(dist: f32, scale: f32) -> f32 {
    (0.5 - dist * scale).clamp(0.0, 1.0)
}

#[inline]
fn stroke_cov(dist: f32, half_w: f32, scale: f32) -> f32 {
    (0.5 - (dist.abs() - half_w) * scale).clamp(0.0, 1.0)
}

#[inline]
fn paint(canvas: &mut Canvas<'_>, px: i32, py: i32, color: Color, alpha: f32) {
    let a = alpha.round().clamp(0.0, 255.0) as u8;
    if a > 0 {
        canvas.alpha_fill_scaled(px, py, 1, 1, color, a);
    }
}

#[allow(clippy::too_many_arguments)]
fn sample_icon(
    canvas: &mut Canvas<'_>,
    px: i32,
    py: i32,
    scale: f32,
    x: f32,
    y: f32,
    icon: UiIcon,
    color: Color,
) {
    match icon {
        UiIcon::Check => {
            let d = line((x, y), (-4.6, 0.2), (-1.4, 3.6), 0.82).min(line(
                (x, y),
                (-1.4, 3.6),
                (4.8, -3.4),
                0.82,
            ));
            paint(canvas, px, py, color, cov(d, scale) * 255.0);
        }
        UiIcon::ChevronLeft => {
            let d = line((x, y), (2.2, -4.6), (-2.4, 0.0), 0.82).min(line(
                (x, y),
                (-2.4, 0.0),
                (2.2, 4.6),
                0.82,
            ));
            paint(canvas, px, py, color, cov(d, scale) * 255.0);
        }
        UiIcon::ChevronRight => {
            let d = line((x, y), (-2.2, -4.6), (2.4, 0.0), 0.82).min(line(
                (x, y),
                (2.4, 0.0),
                (-2.2, 4.6),
                0.82,
            ));
            paint(canvas, px, py, color, cov(d, scale) * 255.0);
        }
        UiIcon::ChevronDown => {
            let d = line((x, y), (-4.2, -1.8), (0.0, 2.5), 0.8).min(line(
                (x, y),
                (0.0, 2.5),
                (4.2, -1.8),
                0.8,
            ));
            paint(canvas, px, py, color, cov(d, scale) * 255.0);
        }
        UiIcon::ChevronsUpDown => {
            let top = line((x, y), (-3.2, -1.6), (0.0, -4.6), 0.72).min(line(
                (x, y),
                (0.0, -4.6),
                (3.2, -1.6),
                0.72,
            ));
            let bot = line((x, y), (-3.2, 1.6), (0.0, 4.6), 0.72).min(line(
                (x, y),
                (0.0, 4.6),
                (3.2, 1.6),
                0.72,
            ));
            paint(canvas, px, py, color, cov(top.min(bot), scale) * 255.0);
        }
        UiIcon::Plus => {
            let d = line((x, y), (-4.6, 0.0), (4.6, 0.0), 0.78).min(line(
                (x, y),
                (0.0, -4.6),
                (0.0, 4.6),
                0.78,
            ));
            paint(canvas, px, py, color, cov(d, scale) * 255.0);
        }
        UiIcon::Minus => {
            let d = line((x, y), (-4.6, 0.0), (4.6, 0.0), 0.78);
            paint(canvas, px, py, color, cov(d, scale) * 255.0);
        }
        UiIcon::Close => {
            let d = line((x, y), (-3.8, -3.8), (3.8, 3.8), 0.78).min(line(
                (x, y),
                (3.8, -3.8),
                (-3.8, 3.8),
                0.78,
            ));
            paint(canvas, px, py, color, cov(d, scale) * 255.0);
        }
        UiIcon::More => {
            let d = (x + 4.4).hypot(y).min(x.hypot(y)).min((x - 4.4).hypot(y)) - 1.32;
            paint(canvas, px, py, color, cov(d, scale) * 255.0);
        }
        UiIcon::Search => {
            let ring_dist = (x + 1.25).hypot(y + 1.25) - 4.35;
            let lens_fill = cov(ring_dist, scale);
            if lens_fill > 0.0 {
                paint(canvas, px, py, color, lens_fill * 24.0);
            }
            let ring = stroke_cov(ring_dist, 0.68, scale);
            let handle = cov(line((x, y), (2.0, 2.0), (5.6, 5.6), 0.82), scale);
            paint(canvas, px, py, color, ring.max(handle) * 255.0);
        }
        UiIcon::List => {
            let mut d = f32::INFINITY;
            for ry in [-3.8f32, 0.0, 3.8] {
                let dot = (x + 4.9).hypot(y - ry) - 1.05;
                let bar = line((x, y), (-2.0, ry), (5.5, ry), 0.76);
                d = d.min(dot).min(bar);
            }
            paint(canvas, px, py, color, cov(d, scale) * 255.0);
        }
        UiIcon::Grid => {
            let mut fill = 0.0f32;
            let mut edge = 0.0f32;
            for cy in [-3.25f32, 3.25] {
                for cx in [-3.25f32, 3.25] {
                    let b = sdf_box((x - cx).abs(), (y - cy).abs(), 2.35, 2.35, 1.05);
                    fill = fill.max(cov(b, scale));
                    edge = edge.max(stroke_cov(b, 0.58, scale));
                }
            }
            if fill > 0.0 {
                paint(canvas, px, py, color, fill * 54.0);
            }
            paint(canvas, px, py, color, edge * 245.0);
        }
        UiIcon::Columns => {
            let frame = sdf_box(x.abs(), y.abs(), 6.3, 5.1, 1.65);
            let inside = cov(frame, scale);
            if inside > 0.0 && x < -2.0 {
                paint(canvas, px, py, color, inside * 40.0);
            }
            let border = stroke_cov(frame, 0.58, scale);
            let d1 = line((x, y), (-2.0, -4.9), (-2.0, 4.9), 0.55);
            let d2 = line((x, y), (2.1, -4.9), (2.1, 4.9), 0.55);
            let detail = line((x, y), (-4.8, -2.0), (-3.2, -2.0), 0.5)
                .min(line((x, y), (-4.8, 0.4), (-3.2, 0.4), 0.5))
                .min(line((x, y), (-0.7, -1.2), (0.8, -1.2), 0.48));
            let lines = cov(d1.min(d2), scale);
            paint(canvas, px, py, color, border.max(lines) * 245.0);
            paint(canvas, px, py, color, cov(detail, scale) * 165.0);
        }
        UiIcon::Folder => {
            // Sculpted 2-tone mini folder: back tab + shaded gradient front pocket + specular top lip.
            let tab = sdf_box((x + 3.4).abs(), (y + 3.5).abs(), 3.2, 2.1, 1.35);
            let back = sdf_box(x.abs(), (y - 0.5).abs(), 6.6, 4.9, 1.8).min(tab);
            let front = sdf_box(x.abs(), (y - 1.55).abs(), 6.75, 4.05, 1.8);

            let back_cov = cov(back, scale);
            if back_cov > 0.0 {
                let back_col = color.mix(Color(0, 0, 0), 48);
                paint(canvas, px, py, back_col, back_cov * 255.0);
            }
            let front_cov = cov(front, scale);
            if front_cov > 0.0 {
                let t = ((y + 2.5) / 8.1).clamp(0.0, 1.0);
                let top_col = color.mix(Color(255, 255, 255), 54);
                let bot_col = color.mix(Color(0, 0, 0), 16);
                let grad = top_col.mix(bot_col, (t * 255.0).round() as u8);
                paint(canvas, px, py, grad, front_cov * 255.0);

                // Luminous top lip along the front pocket crease.
                if y > -2.7 && y < -1.1 {
                    let lip = (1.0 - ((y + 2.0).abs() / 0.85)).clamp(0.0, 1.0) * front_cov;
                    paint(canvas, px, py, Color(255, 255, 255), lip * 115.0);
                }
                // Delicate outer contour for crisp separation on light & dark backgrounds.
                let rim = front_cov - cov(front + 0.7, scale);
                if rim > 0.0 {
                    paint(canvas, px, py, color.mix(Color(0, 0, 0), 65), rim * 90.0);
                }
            }
        }
        UiIcon::FolderPlus => {
            let tab = sdf_box((x + 3.4).abs(), (y + 3.5).abs(), 3.0, 1.9, 1.1);
            let body = sdf_box(x.abs(), (y - 0.8).abs(), 6.5, 4.7, 1.7).min(tab);
            let fill = cov(body, scale);
            if fill > 0.0 {
                paint(canvas, px, py, color, fill * 36.0);
            }
            let outline = stroke_cov(body, 0.58, scale);
            let plus = cov(
                line((x, y), (-2.6, 1.0), (2.6, 1.0), 0.62).min(line(
                    (x, y),
                    (0.0, -1.6),
                    (0.0, 3.6),
                    0.62,
                )),
                scale,
            );
            paint(canvas, px, py, color, outline.max(plus) * 245.0);
        }
        UiIcon::File => {
            // Detailed document with 45-degree clipped top-right dog-ear corner, shaded fold, and text lines.
            let base = sdf_box(x.abs(), y.abs(), 5.1, 6.6, 1.45);
            let cut = (x - y - 7.9) * std::f32::consts::FRAC_1_SQRT_2;
            let page = base.max(cut);
            let page_cov = cov(page, scale);
            if page_cov > 0.0 {
                paint(canvas, px, py, color, page_cov * 30.0);
                // Shaded triangular dog-ear fold in top-right corner
                if x >= 1.3 && y <= -2.8 {
                    paint(canvas, px, py, color, page_cov * 78.0);
                }
            }
            let outline = stroke_cov(page, 0.58, scale);
            let crease = line((x, y), (1.3, -6.5), (1.3, -2.8), 0.52).min(line(
                (x, y),
                (1.3, -2.8),
                (5.0, -2.8),
                0.52,
            ));
            let text_lines = line((x, y), (-2.8, -0.2), (2.8, -0.2), 0.5)
                .min(line((x, y), (-2.8, 2.0), (2.8, 2.0), 0.5))
                .min(line((x, y), (-2.8, 4.1), (1.2, 4.1), 0.5));
            paint(
                canvas,
                px,
                py,
                color,
                outline.max(cov(crease, scale) * 0.9) * 240.0,
            );
            paint(canvas, px, py, color, cov(text_lines, scale) * 185.0);
        }
        UiIcon::Home => {
            // Pitched roof with eaves, chimney, tinted house walls, and arched doorway.
            let roof_l = line((x, y), (-6.4, -0.2), (0.0, -5.8), 0.8);
            let roof_r = line((x, y), (0.0, -5.8), (6.4, -0.2), 0.8);
            let chimney = sdf_box((x - 3.6).abs(), (y + 3.6).abs(), 0.85, 1.4, 0.35);
            let walls = sdf_box(x.abs(), (y - 2.4).abs(), 4.6, 3.6, 1.0);
            // Clip walls cleanly under roof triangle
            let under_roof = (y + 5.8 - x.abs() * 0.875) * -0.75;
            let house_fill = walls.max(under_roof);
            let fill_cov = cov(house_fill, scale);
            if fill_cov > 0.0 {
                paint(canvas, px, py, color, fill_cov * 42.0);
            }
            let door = sdf_box(x.abs(), (y - 4.1).abs(), 1.45, 2.0, 0.7);
            let door_cov = cov(door, scale);
            if door_cov > 0.0 {
                paint(canvas, px, py, color, door_cov * 190.0);
            }
            let wall_edge = stroke_cov(walls, 0.58, scale) * cov(under_roof - 0.5, scale);
            let roof = cov(roof_l.min(roof_r).min(chimney), scale);
            paint(canvas, px, py, color, roof.max(wall_edge) * 250.0);
        }
        UiIcon::Display => {
            // Detailed thin-bezel monitor with miniature desktop dock indicator and stand.
            let screen = sdf_box(x.abs(), (y + 1.3).abs(), 6.5, 4.3, 1.5);
            let fill_cov = cov(screen, scale);
            if fill_cov > 0.0 {
                paint(canvas, px, py, color, fill_cov * 34.0);
            }
            let bezel = stroke_cov(screen, 0.58, scale);
            let mini_dock = line((x, y), (-3.0, 1.2), (3.0, 1.2), 0.55);
            let neck = sdf_box(x.abs(), (y - 4.3).abs(), 1.15, 1.3, 0.3);
            let foot = line((x, y), (-3.6, 5.7), (3.6, 5.7), 0.68);
            let stand = cov(neck.min(foot), scale);
            paint(canvas, px, py, color, bezel.max(stand) * 245.0);
            paint(canvas, px, py, color, cov(mini_dock, scale) * 165.0);
        }
        UiIcon::Download => {
            // Crisp downward arrow into a rounded U-tray.
            let shaft = line((x, y), (0.0, -5.8), (0.0, 2.0), 0.8);
            let head_l = line((x, y), (-3.1, -0.9), (0.0, 2.3), 0.8);
            let head_r = line((x, y), (3.1, -0.9), (0.0, 2.3), 0.8);
            let tray_box = sdf_box(x.abs(), (y - 3.0).abs(), 5.8, 2.6, 1.5);
            let tray_stroke = stroke_cov(tray_box, 0.62, scale) * cov(1.6 - y, scale);
            let tray_fill = cov(tray_box, scale) * cov(2.6 - y, scale);
            if tray_fill > 0.0 {
                paint(canvas, px, py, color, tray_fill * 34.0);
            }
            let arrow = cov(shaft.min(head_l).min(head_r), scale);
            paint(canvas, px, py, color, arrow.max(tray_stroke) * 250.0);
        }
        UiIcon::Image => {
            // Framed photo with glowing sun and layered twin mountain peaks.
            let frame = sdf_box(x.abs(), y.abs(), 6.3, 5.2, 1.65);
            let inside = cov(frame + 0.5, scale);
            if inside > 0.0 {
                paint(canvas, px, py, color, inside * 28.0);
                // Sun circle upper-left
                let sun = (x + 2.6).hypot(y + 1.9) - 1.25;
                paint(canvas, px, py, color, cov(sun, scale) * inside * 225.0);
                // Back-left peak and front-right peak
                let peak_l = (y - (1.0 + (x + 2.6).abs() * 0.95)) * -0.72;
                let peak_r = (y - (-0.8 + (x - 1.9).abs() * 0.92)) * -0.72;
                let p1 = cov(peak_l, scale) * inside;
                let p2 = cov(peak_r, scale) * inside;
                paint(canvas, px, py, color, p1 * 125.0);
                paint(canvas, px, py, color, p2 * 205.0);
            }
            let outline = stroke_cov(frame, 0.58, scale);
            paint(canvas, px, py, color, outline * 245.0);
        }
        UiIcon::Star => {
            // Exact 5-pointed star SDF.
            let angle = y.atan2(x) + std::f32::consts::FRAC_PI_2;
            let sector = std::f32::consts::TAU / 5.0;
            let a = (angle.rem_euclid(sector) - sector * 0.5).abs();
            let r = x.hypot(y);
            let px_s = r * a.cos();
            let py_s = r * a.sin();
            let outer = (6.2, 0.0f32);
            let inner = (2.6 * (sector * 0.5).cos(), 2.6 * (sector * 0.5).sin());
            let edge_v = (inner.0 - outer.0, inner.1 - outer.1);
            let cross = (px_s - outer.0) * edge_v.1 - (py_s - outer.1) * edge_v.0;
            let len = edge_v.0.hypot(edge_v.1);
            let dist = -cross / len;
            paint(canvas, px, py, color, cov(dist, scale) * 245.0);
        }
        UiIcon::Trash | UiIcon::TrashFull => {
            // Tapered bin with lid, handle loop, and 3 clean vertical flutes.
            let handle = stroke_cov(
                sdf_box(x.abs(), (y + 5.5).abs(), 2.0, 1.0, 0.7),
                0.52,
                scale,
            ) * cov(y + 4.4, scale);
            let lid = cov(line((x, y), (-5.8, -4.3), (5.8, -4.3), 0.68), scale);
            let half_w = 4.6 - ((y + 4.0) / 10.2).clamp(0.0, 1.0) * 0.85;
            let bin = sdf_box(x.abs(), (y - 1.1).abs(), half_w, 5.1, 1.35);
            let inside = cov(bin, scale);
            if inside > 0.0 {
                paint(canvas, px, py, color, inside * 34.0);
            }
            let outline = stroke_cov(bin, 0.58, scale);
            let flutes = line((x, y), (-1.75, -1.6), (-1.45, 3.8), 0.52)
                .min(line((x, y), (0.0, -1.6), (0.0, 3.8), 0.52))
                .min(line((x, y), (1.75, -1.6), (1.45, 3.8), 0.52));
            paint(canvas, px, py, color, lid.max(handle).max(outline) * 245.0);
            paint(canvas, px, py, color, cov(flutes, scale) * 185.0);
        }
        UiIcon::Disk => {
            // Sleek SSD/drive chassis with top surface, front bezel lip, vent slot, and LED dot.
            let chassis = sdf_box(x.abs(), y.abs(), 6.3, 5.1, 1.8);
            let inside = cov(chassis, scale);
            if inside > 0.0 {
                paint(
                    canvas,
                    px,
                    py,
                    color,
                    inside * if y >= 1.3 { 62.0 } else { 28.0 },
                );
            }
            let outline = stroke_cov(chassis, 0.58, scale);
            let divider = cov(line((x, y), (-5.9, 1.3), (5.9, 1.3), 0.52), scale) * inside;
            let vent = cov(line((x, y), (-4.0, 3.25), (-0.6, 3.25), 0.58), scale);
            let led = cov((x - 3.6).hypot(y - 3.25) - 0.92, scale);
            paint(
                canvas,
                px,
                py,
                color,
                outline.max(divider).max(vent).max(led) * 245.0,
            );
        }
        _ => {}
    }
}
