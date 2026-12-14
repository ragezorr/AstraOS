use super::{Canvas, Color, Face, Rect, Theme, UiIcon, sdf_box, status_icons};

const ART_SIZE: f32 = 44.0;
const ICON_MAX_DIM: u32 = 128;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IconFraming {
    trim_x: u32,
    trim_y: u32,
    trim_w: u32,
    trim_h: u32,
    full_bleed: bool,
    dark_plate: bool,
}

/// Decoded application icon bitmap that renders automatically in AstraOS's unified tile format.
///
/// Full-bleed square and rounded-square icons are trimmed of any baked outer shadow and clipped
/// directly to AstraOS's `38×38` rounded-square tile with a shared drop shadow and subtle bevel
/// rim. Irregular emblems and circular logos are framed cleanly onto AstraOS's light paper (or
/// dark graphite for white emblems) tile at the same optical scale as native AstraOS apps.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppIconImage {
    width: u32,
    height: u32,
    /// Premultiplied RGBA8888 pixels (`width * height * 4` bytes).
    premul_rgba: Vec<u8>,
    framing: IconFraming,
}

impl AppIconImage {
    /// Builds an `AppIconImage` from straight-alpha RGBA8888 pixels.
    /// Returns `None` if the dimensions are invalid or the image is completely transparent.
    pub fn from_rgba(width: u32, height: u32, rgba: Vec<u8>) -> Option<Self> {
        let px_count = (width as usize).checked_mul(height as usize)?;
        if width == 0 || height == 0 || rgba.len() != px_count * 4 {
            return None;
        }

        // Convert to premultiplied RGBA8888 once so downsampling and bilinear blits stay halo-free.
        let mut premul = Vec::with_capacity(rgba.len());
        for px in rgba.as_chunks::<4>().0 {
            let a = u16::from(px[3]);
            if a == 0 {
                premul.extend_from_slice(&[0, 0, 0, 0]);
            } else if a == 255 {
                premul.extend_from_slice(px);
            } else {
                premul.push(((u16::from(px[0]) * a + 127) / 255) as u8);
                premul.push(((u16::from(px[1]) * a + 127) / 255) as u8);
                premul.push(((u16::from(px[2]) * a + 127) / 255) as u8);
                premul.push(px[3]);
            }
        }

        let (width, height, premul_rgba) = if width.max(height) > ICON_MAX_DIM {
            downsample_premul(width, height, &premul, ICON_MAX_DIM)
        } else {
            (width, height, premul)
        };

        let framing = analyze_icon_framing(width, height, &premul_rgba)?;
        Some(Self {
            width,
            height,
            premul_rgba,
            framing,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub(crate) fn premul_rgba(&self) -> &[u8] {
        &self.premul_rgba
    }

    pub fn is_full_bleed(&self) -> bool {
        self.framing.full_bleed
    }

    pub fn uses_dark_plate(&self) -> bool {
        self.framing.dark_plate
    }

    fn pixel_at(&self, x: i32, y: i32, clamp_trim: bool) -> [f32; 4] {
        let f = self.framing;
        let (x, y) = if clamp_trim {
            let x0 = f.trim_x as i32;
            let y0 = f.trim_y as i32;
            let x1 = (f.trim_x + f.trim_w - 1) as i32;
            let y1 = (f.trim_y + f.trim_h - 1) as i32;
            (x.clamp(x0, x1), y.clamp(y0, y1))
        } else {
            if x < f.trim_x as i32
                || y < f.trim_y as i32
                || x >= (f.trim_x + f.trim_w) as i32
                || y >= (f.trim_y + f.trim_h) as i32
            {
                return [0.0; 4];
            }
            (x, y)
        };
        let i = (y as usize * self.width as usize + x as usize) * 4;
        [
            f32::from(self.premul_rgba[i]),
            f32::from(self.premul_rgba[i + 1]),
            f32::from(self.premul_rgba[i + 2]),
            f32::from(self.premul_rgba[i + 3]),
        ]
    }

    fn sample_bilinear(&self, sx: f32, sy: f32, clamp_trim: bool) -> [f32; 4] {
        let fx = sx - 0.5;
        let fy = sy - 0.5;
        let x0 = fx.floor() as i32;
        let y0 = fy.floor() as i32;
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;
        let p00 = self.pixel_at(x0, y0, clamp_trim);
        let p10 = self.pixel_at(x0 + 1, y0, clamp_trim);
        let p01 = self.pixel_at(x0, y0 + 1, clamp_trim);
        let p11 = self.pixel_at(x0 + 1, y0 + 1, clamp_trim);
        let w00 = (1.0 - tx) * (1.0 - ty);
        let w10 = tx * (1.0 - ty);
        let w01 = (1.0 - tx) * ty;
        let w11 = tx * ty;
        [
            p00[0] * w00 + p10[0] * w10 + p01[0] * w01 + p11[0] * w11,
            p00[1] * w00 + p10[1] * w10 + p01[1] * w01 + p11[1] * w11,
            p00[2] * w00 + p10[2] * w10 + p01[2] * w01 + p11[2] * w11,
            p00[3] * w00 + p10[3] * w10 + p01[3] * w01 + p11[3] * w11,
        ]
    }

    fn sample_filtered(
        &self,
        sx: f32,
        sy: f32,
        step_x: f32,
        step_y: f32,
        clamp_trim: bool,
    ) -> [f32; 4] {
        if step_x.max(step_y) > 1.35 {
            let ox = step_x * 0.25;
            let oy = step_y * 0.25;
            let a = self.sample_bilinear(sx - ox, sy - oy, clamp_trim);
            let b = self.sample_bilinear(sx + ox, sy - oy, clamp_trim);
            let c = self.sample_bilinear(sx - ox, sy + oy, clamp_trim);
            let d = self.sample_bilinear(sx + ox, sy + oy, clamp_trim);
            [
                (a[0] + b[0] + c[0] + d[0]) * 0.25,
                (a[1] + b[1] + c[1] + d[1]) * 0.25,
                (a[2] + b[2] + c[2] + d[2]) * 0.25,
                (a[3] + b[3] + c[3] + d[3]) * 0.25,
            ]
        } else {
            self.sample_bilinear(sx, sy, clamp_trim)
        }
    }
}

fn downsample_premul(src_w: u32, src_h: u32, src: &[u8], max_dim: u32) -> (u32, u32, Vec<u8>) {
    let scale = max_dim as f32 / src_w.max(src_h) as f32;
    let dst_w = ((src_w as f32 * scale).round() as u32).clamp(1, max_dim);
    let dst_h = ((src_h as f32 * scale).round() as u32).clamp(1, max_dim);
    let mut dst = vec![0u8; (dst_w as usize) * (dst_h as usize) * 4];
    let ratio_x = src_w as f32 / dst_w as f32;
    let ratio_y = src_h as f32 / dst_h as f32;

    for dy in 0..dst_h {
        let sy0 = (dy as f32 * ratio_y).floor() as u32;
        let sy1 = (((dy + 1) as f32 * ratio_y).ceil() as u32).clamp(sy0 + 1, src_h);
        for dx in 0..dst_w {
            let sx0 = (dx as f32 * ratio_x).floor() as u32;
            let sx1 = (((dx + 1) as f32 * ratio_x).ceil() as u32).clamp(sx0 + 1, src_w);
            let mut sum = [0u32; 4];
            let mut count = 0u32;
            for sy in sy0..sy1 {
                let row = (sy as usize) * (src_w as usize);
                for sx in sx0..sx1 {
                    let i = (row + sx as usize) * 4;
                    sum[0] += u32::from(src[i]);
                    sum[1] += u32::from(src[i + 1]);
                    sum[2] += u32::from(src[i + 2]);
                    sum[3] += u32::from(src[i + 3]);
                    count += 1;
                }
            }
            let di = ((dy as usize) * (dst_w as usize) + dx as usize) * 4;
            let half = count / 2;
            for c in 0..4 {
                dst[di + c] = ((sum[c] + half) / count).min(255) as u8;
            }
        }
    }
    (dst_w, dst_h, dst)
}

fn find_alpha_bbox(
    width: u32,
    height: u32,
    premul: &[u8],
    threshold: u8,
) -> Option<(u32, u32, u32, u32)> {
    let mut min_x = width;
    let mut min_y = height;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut found = false;
    for y in 0..height {
        let row = (y as usize) * (width as usize);
        for x in 0..width {
            if premul[(row + x as usize) * 4 + 3] >= threshold {
                found = true;
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
            }
        }
    }
    found.then_some((min_x, min_y, max_x - min_x + 1, max_y - min_y + 1))
}

fn analyze_icon_framing(width: u32, height: u32, premul: &[u8]) -> Option<IconFraming> {
    let visible = find_alpha_bbox(width, height, premul, 20)?;
    let core = find_alpha_bbox(width, height, premul, 160);

    let mut full_bleed = false;
    if let Some((cx, cy, cw, ch)) = core
        && cw >= 4
        && ch >= 4
    {
        let aspect = cw as f32 / ch as f32;
        if (0.86..=1.16).contains(&aspect) {
            let mut opaque = 0u32;
            for y in cy..cy + ch {
                let row = (y as usize) * (width as usize);
                for x in cx..cx + cw {
                    if premul[(row + x as usize) * 4 + 3] >= 160 {
                        opaque += 1;
                    }
                }
            }
            let fill_ratio = opaque as f32 / (cw * ch) as f32;
            let probe = |u: f32, v: f32| -> u8 {
                let px = (cx as f32 + u * (cw - 1) as f32).round() as u32;
                let py = (cy as f32 + v * (ch - 1) as f32).round() as u32;
                premul[((py as usize) * (width as usize) + px as usize) * 4 + 3]
            };
            // Inner-corner probes distinguish squares & rounded-square icons (solid at 0.14 inset)
            // from circles (transparent at 0.14 inset) and irregular emblems.
            let corners_solid = [(0.14, 0.14), (0.86, 0.14), (0.14, 0.86), (0.86, 0.86)]
                .into_iter()
                .all(|(u, v)| probe(u, v) >= 190);
            let edges_solid = [(0.5, 0.04), (0.5, 0.96), (0.04, 0.5), (0.96, 0.5)]
                .into_iter()
                .all(|(u, v)| probe(u, v) >= 190);
            if fill_ratio >= 0.85 && corners_solid && edges_solid {
                full_bleed = true;
            }
        }
    }

    let (trim_x, trim_y, trim_w, trim_h) = if full_bleed {
        core.unwrap_or(visible)
    } else {
        visible
    };

    let mut dark_plate = false;
    if !full_bleed {
        let mut luma_sum = 0.0f32;
        let mut sat_sum = 0.0f32;
        let mut weight_sum = 0.0f32;
        for y in trim_y..trim_y + trim_h {
            let row = (y as usize) * (width as usize);
            for x in trim_x..trim_x + trim_w {
                let i = (row + x as usize) * 4;
                let a = premul[i + 3];
                if a < 40 {
                    continue;
                }
                let af = f32::from(a);
                let inv_a = 255.0 / af;
                let r = (f32::from(premul[i]) * inv_a).min(255.0);
                let g = (f32::from(premul[i + 1]) * inv_a).min(255.0);
                let b = (f32::from(premul[i + 2]) * inv_a).min(255.0);
                let w = af / 255.0;
                let luma = 0.299 * r + 0.587 * g + 0.114 * b;
                let sat = (r.max(g).max(b) - r.min(g).min(b)) / 255.0;
                luma_sum += luma * w;
                sat_sum += sat * w;
                weight_sum += w;
            }
        }
        if weight_sum > 0.0 {
            let mean_luma = luma_sum / weight_sum;
            let mean_sat = sat_sum / weight_sum;
            dark_plate = mean_luma > 215.0 && mean_sat < 0.18;
        }
    }

    Some(IconFraming {
        trim_x,
        trim_y,
        trim_w,
        trim_h,
        full_bleed,
        dark_plate,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppBadgeKind {
    Files,
    Terminal,
    Settings,
    Installer,
    Graphics,
    Browser,
    Chat,
    Code,
    Media,
    Camera,
    Calculator,
    Calendar,
    Clock,
    Monitor,
    Disk,
    Store,
    Assistant,
    Generic(u8),
}

impl AppBadgeKind {
    pub fn from_desktop(exec: &str, icon_name: &str, categories: &str, name: &str) -> Self {
        let exec_l = exec.to_lowercase();
        let icon_l = icon_name.to_lowercase();
        let name_l = name.to_lowercase();
        let has_cat = |target: &str| {
            categories
                .split(';')
                .any(|c| c.trim().eq_ignore_ascii_case(target))
        };

        if exec_l.contains("astra-files") || icon_l.contains("files") || has_cat("filemanager") {
            Self::Files
        } else if exec_l.contains("astra-terminal")
            || icon_l.contains("terminal")
            || has_cat("terminalemulator")
        {
            Self::Terminal
        } else if exec_l.contains("astra-settings")
            || icon_l.contains("astra-settings")
            || icon_l.ends_with("settings")
        {
            Self::Settings
        } else if exec_l.contains("astra-installer") || icon_l.contains("installer") {
            Self::Installer
        } else if exec_l.contains("studio")
            || icon_l.contains("3d")
            || name_l.contains("3d")
            || has_cat("3dgraphics")
            || has_cat("graphics")
            || has_cat("2dgraphics")
        {
            Self::Graphics
        } else if exec_l.contains("browser") || icon_l.contains("browser") || has_cat("webbrowser")
        {
            Self::Browser
        } else if exec_l.contains("chat")
            || icon_l.contains("chat")
            || has_cat("instantmessaging")
            || has_cat("chat")
        {
            Self::Chat
        } else if icon_l.contains("assistant")
            || exec_l.contains("assistant")
            || name_l.contains("assistant")
        {
            Self::Assistant
        } else if icon_l.contains("calc") || exec_l.contains("calc") || has_cat("calculator") {
            Self::Calculator
        } else if icon_l.contains("calendar") || exec_l.contains("calendar") || has_cat("calendar")
        {
            Self::Calendar
        } else if icon_l.contains("clock") || exec_l.contains("clock") {
            Self::Clock
        } else if icon_l.contains("disk") || exec_l.contains("disk") {
            Self::Disk
        } else if icon_l.contains("monitor") || exec_l.contains("monitor") || has_cat("monitor") {
            Self::Monitor
        } else if icon_l.contains("store") || exec_l.contains("store") {
            Self::Store
        } else if icon_l.contains("screenshot")
            || icon_l.contains("preview")
            || icon_l.contains("camera")
            || exec_l.contains("screenshot")
            || exec_l.contains("preview")
        {
            Self::Camera
        } else if icon_l.contains("player")
            || exec_l.contains("player")
            || has_cat("audiovideo")
            || has_cat("video")
            || has_cat("player")
        {
            Self::Media
        } else if exec_l.contains("code")
            || exec_l.contains("editor")
            || icon_l.contains("editor")
            || has_cat("ide")
            || has_cat("development")
            || has_cat("texteditor")
        {
            Self::Code
        } else if has_cat("settings") {
            Self::Settings
        } else {
            let mut hash = 0u32;
            for b in name.bytes() {
                hash = hash.wrapping_mul(31).wrapping_add(u32::from(b));
            }
            Self::Generic((hash % 6) as u8)
        }
    }
}

impl Canvas<'_> {
    /// Paints an AstraOS app badge in the Dock or application launcher.
    pub fn app_icon(&mut self, rect: Rect, icon: UiIcon, theme: Theme) {
        let side = rect.2.min(rect.3);
        if side < 28 {
            self.with_clip(rect, |canvas| canvas.icon(rect, icon, theme.text));
            return;
        }
        let draw: fn(&mut IconArt<'_, '_>) = match icon {
            UiIcon::Apps => launcher,
            UiIcon::Folder => files,
            UiIcon::Terminal => terminal,
            UiIcon::Settings => settings,
            UiIcon::Disk => installer,
            UiIcon::Trash => |art| trash(art, false),
            UiIcon::TrashFull => |art| trash(art, true),
            _ => return self.large_icon(rect, icon, theme.accent, theme),
        };
        let mut art = IconArt {
            left: (rect.0 + (rect.2 - side) / 2) * self.scale,
            top: (rect.1 + (rect.3 - side) / 2) * self.scale,
            scale: (side * self.scale) as f32 / ART_SIZE,
            alpha: 1.0,
            canvas: self,
        };
        draw(&mut art);
    }

    /// Paints an application launcher tile with unified rounded-square geometry and opacity.
    pub fn launcher_app_icon(
        &mut self,
        rect: Rect,
        kind: AppBadgeKind,
        initial: char,
        opacity: f32,
        theme: Theme,
    ) {
        let opacity = opacity.clamp(0.0, 1.0);
        if opacity <= 0.005 {
            return;
        }
        let side = rect.2.min(rect.3);
        if side < 24 {
            let fallback = match kind {
                AppBadgeKind::Files => UiIcon::Folder,
                AppBadgeKind::Terminal => UiIcon::Terminal,
                AppBadgeKind::Settings => UiIcon::Settings,
                AppBadgeKind::Installer | AppBadgeKind::Disk => UiIcon::Disk,
                _ => UiIcon::Apps,
            };
            self.with_clip(rect, |canvas| canvas.icon(rect, fallback, theme.text));
            return;
        }

        let mut art = IconArt {
            left: (rect.0 + (rect.2 - side) / 2) * self.scale,
            top: (rect.1 + (rect.3 - side) / 2) * self.scale,
            scale: (side * self.scale) as f32 / ART_SIZE,
            alpha: opacity,
            canvas: self,
        };
        match kind {
            AppBadgeKind::Files => files(&mut art),
            AppBadgeKind::Terminal => terminal(&mut art),
            AppBadgeKind::Settings => settings(&mut art),
            AppBadgeKind::Installer => installer(&mut art),
            AppBadgeKind::Graphics => graphics(&mut art),
            AppBadgeKind::Browser => browser(&mut art),
            AppBadgeKind::Chat => chat(&mut art),
            AppBadgeKind::Code => code_app(&mut art),
            AppBadgeKind::Media => media(&mut art),
            AppBadgeKind::Camera => camera(&mut art),
            AppBadgeKind::Calculator => calculator(&mut art),
            AppBadgeKind::Calendar => calendar(&mut art),
            AppBadgeKind::Clock => clock_app(&mut art),
            AppBadgeKind::Monitor => monitor(&mut art),
            AppBadgeKind::Disk => disk_app(&mut art),
            AppBadgeKind::Store => store(&mut art),
            AppBadgeKind::Assistant => assistant(&mut art),
            AppBadgeKind::Generic(variant) => {
                generic_tile(&mut art, variant);
                let ch_str = initial.to_uppercase().to_string();
                let font_px = ((side as f32) * 0.42).round().clamp(14.0, 34.0) as u16;
                let tw = self.measure_text(&ch_str, Face::Interface, font_px);
                let tx = rect.0 + (rect.2 - tw) / 2;
                let ty = rect.1 + (rect.3 - i32::from(font_px)) / 2 - 2;
                self.text_alpha(
                    Rect(tx, ty, tw + 4, i32::from(font_px) + 6),
                    &ch_str,
                    Face::Interface,
                    font_px,
                    Color(255, 255, 255),
                    (opacity * 245.0).round() as u8,
                );
            }
        }
    }

    /// Paints a real application icon (`AppIconImage`) normalized into AstraOS's unified
    /// `38×38`-in-`44×44` rounded-square tile format with shared drop shadow and specular rim.
    pub fn framed_app_icon(&mut self, rect: Rect, icon: &AppIconImage, opacity: f32, theme: Theme) {
        let opacity = opacity.clamp(0.0, 1.0);
        if opacity <= 0.005 {
            return;
        }
        let side = rect.2.min(rect.3);
        if side < 16 {
            self.with_clip(rect, |canvas| canvas.icon(rect, UiIcon::Apps, theme.text));
            return;
        }

        let left = (rect.0 + (rect.2 - side) / 2) * self.scale;
        let top = (rect.1 + (rect.3 - side) / 2) * self.scale;
        let scale = (side * self.scale) as f32 / ART_SIZE;
        let f = icon.framing;

        if f.full_bleed {
            // Shared AstraOS tile drop shadow.
            {
                let mut art = IconArt {
                    left,
                    top,
                    scale,
                    alpha: opacity,
                    canvas: self,
                };
                art.paint_alpha(
                    Rect(1, 3, 42, 41),
                    Color(17, 21, 28),
                    Color(17, 21, 28),
                    48,
                    |x, y| sdf_box((x - 22.0).abs(), (y - 23.5).abs(), 19.9, 19.9, 11.0),
                );
            }

            // Fit trimmed full-bleed artwork into AstraOS TILE with subtle 2% overscan so
            // slightly larger source corner radii never leave transparent notches.
            let x0 = (left + (TILE.0 as f32 * scale).floor() as i32).max(self.clip.0);
            let y0 = (top + (TILE.1 as f32 * scale).floor() as i32).max(self.clip.1);
            let x1 = (left + ((TILE.0 + TILE.2) as f32 * scale).ceil() as i32)
                .min(self.clip.0 + self.clip.2);
            let y1 = (top + ((TILE.1 + TILE.3) as f32 * scale).ceil() as i32)
                .min(self.clip.1 + self.clip.3);

            let half_w = TILE.2 as f32 * 0.5;
            let half_h = TILE.3 as f32 * 0.5;
            let cx = TILE.0 as f32 + half_w;
            let cy = TILE.1 as f32 + half_h;
            let overscan = 0.015;
            let src_x0 = f.trim_x as f32 + f.trim_w as f32 * overscan;
            let src_y0 = f.trim_y as f32 + f.trim_h as f32 * overscan;
            let src_w = f.trim_w as f32 * (1.0 - 2.0 * overscan);
            let src_h = f.trim_h as f32 * (1.0 - 2.0 * overscan);
            let dst_w_px = (TILE.2 as f32 * scale).max(1.0);
            let dst_h_px = (TILE.3 as f32 * scale).max(1.0);
            let step_x = src_w / dst_w_px;
            let step_y = src_h / dst_h_px;

            for py in y0..y1 {
                let art_y = ((py - top) as f32 + 0.5) / scale;
                let v = ((art_y - TILE.1 as f32) / TILE.3 as f32).clamp(0.0, 1.0);
                let sy = src_y0 + v * src_h;
                let dy = (art_y - cy).abs();
                let row_off = (py * self.width) as usize;
                for px in x0..x1 {
                    let art_x = ((px - left) as f32 + 0.5) / scale;
                    let dx = (art_x - cx).abs();
                    let sdf = sdf_box(dx, dy, half_w, half_h, TILE_RADIUS);
                    let cov = (0.5 - sdf * scale).clamp(0.0, 1.0);
                    if cov <= 0.0 {
                        continue;
                    }
                    let u = ((art_x - TILE.0 as f32) / TILE.2 as f32).clamp(0.0, 1.0);
                    let sx = src_x0 + u * src_w;
                    let mut sample = icon.sample_filtered(sx, sy, step_x, step_y, true);

                    // Subtle translucent bevel rim matching native AstraOS tiles.
                    let rim = (1.0 - (sdf + 0.55).abs() / 0.7).clamp(0.0, 1.0);
                    if rim > 0.0 {
                        let top_glow = (1.0 - v) * 44.0 * rim;
                        let bot_shade = v * 34.0 * rim;
                        let a_norm = sample[3] / 255.0;
                        if top_glow > 0.0 {
                            let g = top_glow / 255.0;
                            sample[0] = (sample[0] * (1.0 - g) + 255.0 * g * a_norm).min(255.0);
                            sample[1] = (sample[1] * (1.0 - g) + 255.0 * g * a_norm).min(255.0);
                            sample[2] = (sample[2] * (1.0 - g) + 255.0 * g * a_norm).min(255.0);
                        }
                        if bot_shade > 0.0 {
                            let s = 1.0 - (bot_shade / 255.0);
                            sample[0] *= s;
                            sample[1] *= s;
                            sample[2] *= s;
                        }
                    }

                    blend_premul_rgba(
                        self.pixels,
                        (row_off + px as usize) * 4,
                        sample,
                        cov * opacity,
                    );
                }
            }
            return;
        }

        // Transparent-background emblem / circle / irregular logo: place onto unified AstraOS tile.
        {
            let mut art = IconArt {
                left,
                top,
                scale,
                alpha: opacity,
                canvas: self,
            };
            if f.dark_plate {
                tile(
                    &mut art,
                    [Color(112, 115, 120), Color(34, 37, 42)],
                    [Color(61, 64, 70), Color(42, 45, 50)],
                );
            } else {
                tile(&mut art, PAPER_RIM, PAPER_FACE);
            }
        }

        // Fit trimmed emblem preserving aspect ratio inside a 29.0×29.0 safe box centered on tile.
        let max_art = 29.0f32;
        let tw = f.trim_w as f32;
        let th = f.trim_h as f32;
        let fit = max_art / tw.max(th);
        let draw_w = tw * fit;
        let draw_h = th * fit;
        let draw_x0 = 22.0 - draw_w * 0.5;
        let draw_y0 = 22.0 - draw_h * 0.5;

        let x0 = (left + (draw_x0 * scale).floor() as i32 - 1).max(self.clip.0);
        let y0 = (top + (draw_y0 * scale).floor() as i32 - 1).max(self.clip.1);
        let x1 =
            (left + ((draw_x0 + draw_w) * scale).ceil() as i32 + 1).min(self.clip.0 + self.clip.2);
        let y1 =
            (top + ((draw_y0 + draw_h) * scale).ceil() as i32 + 1).min(self.clip.1 + self.clip.3);

        let inner = TILE.inset(1, 1);
        let inner_hw = inner.2 as f32 * 0.5;
        let inner_hh = inner.3 as f32 * 0.5;
        let inner_cx = inner.0 as f32 + inner_hw;
        let inner_cy = inner.1 as f32 + inner_hh;
        let step_x = tw / (draw_w * scale).max(1.0);
        let step_y = th / (draw_h * scale).max(1.0);

        for py in y0..y1 {
            let art_y = ((py - top) as f32 + 0.5) / scale;
            let sy = f.trim_y as f32 + (art_y - draw_y0) / draw_h * th;
            let dy = (art_y - inner_cy).abs();
            let row_off = (py * self.width) as usize;
            for px in x0..x1 {
                let art_x = ((px - left) as f32 + 0.5) / scale;
                let dx = (art_x - inner_cx).abs();
                let clip_cov = (0.5
                    - sdf_box(dx, dy, inner_hw, inner_hh, TILE_RADIUS - 1.0) * scale)
                    .clamp(0.0, 1.0);
                if clip_cov <= 0.0 {
                    continue;
                }
                let sx = f.trim_x as f32 + (art_x - draw_x0) / draw_w * tw;
                let sample = icon.sample_filtered(sx, sy, step_x, step_y, false);
                if sample[3] <= 0.01 {
                    continue;
                }
                blend_premul_rgba(
                    self.pixels,
                    (row_off + px as usize) * 4,
                    sample,
                    clip_cov * opacity,
                );
            }
        }
    }
}

#[inline]
fn blend_premul_rgba(pixels: &mut [u8], idx: usize, src: [f32; 4], mul: f32) {
    let sa = (src[3] * mul).clamp(0.0, 255.0);
    if sa <= 0.01 {
        return;
    }
    let sr = (src[0] * mul).clamp(0.0, 255.0);
    let sg = (src[1] * mul).clamp(0.0, 255.0);
    let sb = (src[2] * mul).clamp(0.0, 255.0);
    let inv = (255.0 - sa) / 255.0;
    pixels[idx] = (f32::from(pixels[idx]) * inv + sb)
        .round()
        .clamp(0.0, 255.0) as u8;
    pixels[idx + 1] = (f32::from(pixels[idx + 1]) * inv + sg)
        .round()
        .clamp(0.0, 255.0) as u8;
    pixels[idx + 2] = (f32::from(pixels[idx + 2]) * inv + sr)
        .round()
        .clamp(0.0, 255.0) as u8;
    pixels[idx + 3] = (f32::from(pixels[idx + 3]) * inv + sa)
        .round()
        .clamp(0.0, 255.0) as u8;
}

struct IconArt<'a, 'b> {
    canvas: &'a mut Canvas<'b>,
    left: i32,
    top: i32,
    scale: f32,
    alpha: f32,
}

impl IconArt<'_, '_> {
    fn round(&mut self, area: Rect, radius: f32, light: Color, shade: Color) {
        let half_w = area.2 as f32 / 2.0;
        let half_h = area.3 as f32 / 2.0;
        let cx = area.0 as f32 + half_w;
        let cy = area.1 as f32 + half_h;
        self.paint(area, light, shade, |x, y| {
            sdf_box((x - cx).abs(), (y - cy).abs(), half_w, half_h, radius)
        });
    }

    fn ellipse(&mut self, area: Rect, light: Color, shade: Color) {
        let rx = area.2 as f32 / 2.0;
        let ry = area.3 as f32 / 2.0;
        let cx = area.0 as f32 + rx;
        let cy = area.1 as f32 + ry;
        self.paint(area, light, shade, |x, y| {
            (((x - cx) / rx).hypot((y - cy) / ry) - 1.0) * rx.min(ry)
        });
    }

    fn paint(
        &mut self,
        area: Rect,
        light: Color,
        shade: Color,
        distance: impl Fn(f32, f32) -> f32,
    ) {
        self.paint_alpha(area, light, shade, 255, distance);
    }

    fn paint_alpha(
        &mut self,
        Rect(left, top, width, height): Rect,
        light: Color,
        shade: Color,
        opacity: u8,
        distance: impl Fn(f32, f32) -> f32,
    ) {
        let scale = self.scale;
        let x = self.left + (left as f32 * scale).floor() as i32;
        let y = self.top + (top as f32 * scale).floor() as i32;
        let right = self.left + ((left + width) as f32 * scale).ceil() as i32;
        let bottom = self.top + ((top + height) as f32 * scale).ceil() as i32;
        let bounds = self
            .canvas
            .clip
            .intersection(Rect(x, y, right - x, bottom - y));

        let eff_opacity = (f32::from(opacity) * self.alpha).round().clamp(0.0, 255.0) as u8;
        if eff_opacity == 0 {
            return;
        }
        for y in bounds.1..bounds.1 + bounds.3 {
            let art_y = ((y - self.top) as f32 + 0.5) / scale;
            let t = ((art_y - top as f32) / height as f32).clamp(0.0, 1.0);
            let color = light.mix(shade, (255.0 * t).round() as u8);
            let solid = [color.2, color.1, color.0, 255];
            for x in bounds.0..bounds.0 + bounds.2 {
                let art_x = ((x - self.left) as f32 + 0.5) / scale;
                let coverage = 0.5 - distance(art_x, art_y) * scale;
                if coverage >= 1.0 && eff_opacity == 255 {
                    let i = (y * self.canvas.width + x) as usize * 4;
                    self.canvas.pixels[i..i + 4].copy_from_slice(&solid);
                } else if coverage > 0.0 {
                    let alpha = (f32::from(eff_opacity) * coverage.min(1.0)).round() as u8;
                    self.canvas.alpha_fill_scaled(x, y, 1, 1, color, alpha);
                }
            }
        }
    }
}

const TILE: Rect = Rect(3, 3, 38, 38);
const TILE_RADIUS: f32 = 10.0;
const PAPER_RIM: [Color; 2] = [Color(255, 255, 255), Color(196, 200, 206)];
const PAPER_FACE: [Color; 2] = [Color(252, 252, 252), Color(239, 241, 243)];

fn tile(art: &mut IconArt<'_, '_>, rim: [Color; 2], face: [Color; 2]) {
    art.paint_alpha(
        Rect(1, 3, 42, 41),
        Color(17, 21, 28),
        Color(17, 21, 28),
        48,
        |x, y| sdf_box((x - 22.0).abs(), (y - 23.5).abs(), 19.9, 19.9, 11.0),
    );
    art.round(TILE, TILE_RADIUS, rim[0], rim[1]);
    art.round(TILE.inset(1, 1), TILE_RADIUS - 1.0, face[0], face[1]);
}

fn launcher(art: &mut IconArt<'_, '_>) {
    tile(art, PAPER_RIM, PAPER_FACE);
    art.paint(
        Rect(8, 7, 29, 30),
        Color(119, 125, 133),
        Color(91, 99, 111),
        |x, y| {
            let along = ((x - 22.0) - (y - 22.0)) * std::f32::consts::FRAC_1_SQRT_2;
            let across = ((x - 22.0) + (y - 22.0)) * std::f32::consts::FRAC_1_SQRT_2;
            let hull = (across.abs() - ((12.2 - along) * 0.44).min(4.7))
                .max(along - 12.2)
                .max(-along - 6.8);
            let fins = (across.abs() - (along + 11.3).min(4.4 - along * 0.51))
                .max(-along - 10.5)
                .max(along - 0.6);
            let window = (along - 4.5).hypot(across) - 2.2;
            let flame = sdf_box(across.abs(), (along + 11.1).abs(), 1.6, 2.7, 1.3);
            hull.min(fins).max(-window).min(flame)
        },
    );
}

fn files(art: &mut IconArt<'_, '_>) {
    tile(art, PAPER_RIM, PAPER_FACE);
    art.round(
        Rect(8, 11, 14, 17),
        3.0,
        Color(97, 188, 255),
        Color(43, 137, 224),
    );
    art.round(
        Rect(8, 14, 28, 19),
        3.0,
        Color(100, 192, 255),
        Color(25, 121, 212),
    );
    art.round(
        Rect(8, 17, 28, 17),
        3.0,
        Color(133, 207, 255),
        Color(45, 143, 229),
    );
    art.round(
        Rect(9, 18, 26, 15),
        2.3,
        Color(106, 192, 250),
        Color(45, 147, 231),
    );
}

fn terminal(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(112, 115, 120), Color(34, 37, 42)],
        [Color(61, 64, 70), Color(42, 45, 50)],
    );
    art.round(
        Rect(6, 6, 32, 32),
        7.4,
        Color(91, 92, 96),
        Color(65, 67, 72),
    );
    art.paint(
        Rect(9, 9, 17, 12),
        Color(255, 255, 255),
        Color(225, 229, 234),
        |x, y| {
            let point = (x, y);
            let upper = status_icons::line(point, (11.0, 11.0), (15.3, 13.6), 0.91);
            let lower = status_icons::line(point, (15.3, 13.6), (11.0, 16.2), 0.91);
            let cursor = status_icons::line(point, (19.0, 18.2), (24.0, 18.2), 0.83);
            upper.min(lower).min(cursor)
        },
    );
}

fn settings(art: &mut IconArt<'_, '_>) {
    tile(art, PAPER_RIM, PAPER_FACE);
    art.ellipse(Rect(6, 6, 32, 32), Color(145, 149, 156), Color(80, 88, 99));
    art.paint(
        Rect(7, 7, 30, 30),
        Color(255, 255, 255),
        Color(219, 224, 230),
        |x, y| {
            let (x, y) = (x - 22.0, y - 22.0);
            let radius = x.hypot(y);
            let tooth = ((y.atan2(x) * 18.0).cos() * 1.1 + 0.3).clamp(0.0, 1.0);
            let rim = (radius - 13.1 - 1.75 * tooth).max(10.75 - radius);
            let point = (x, y);
            [(0.0, -11.2), (9.70, 5.6), (-9.70, 5.6)]
                .into_iter()
                .fold(rim, |shape, end| {
                    shape.min(status_icons::line(point, (0.0, 0.0), end, 1.45))
                })
        },
    );
    art.ellipse(
        Rect(20, 20, 4, 4),
        Color(255, 255, 255),
        Color(218, 223, 230),
    );
}

fn trash(art: &mut IconArt<'_, '_>, full: bool) {
    art.paint_alpha(
        Rect(5, 9, 34, 33),
        Color(215, 223, 231),
        Color(240, 244, 248),
        162,
        |x, y| {
            let taper = (y - 11.0).max(0.0) * 0.19;
            sdf_box((x - 22.0).abs() + taper, (y - 25.0).abs(), 15.2, 15.4, 4.0)
        },
    );
    art.paint_alpha(
        Rect(5, 10, 34, 32),
        Color(253, 254, 255),
        Color(231, 237, 243),
        211,
        |x, y| {
            let taper = (y - 11.0).max(0.0) * 0.19;
            let side = (x - 22.0).abs();
            let outside = sdf_box(side + taper, (y - 25.0).abs(), 15.2, 15.4, 4.0);
            let inside = sdf_box(side + taper, (y - 25.0).abs(), 14.1, 14.3, 3.0);
            outside.max(-inside)
        },
    );
    art.paint_alpha(
        Rect(7, 13, 10, 25),
        Color(253, 255, 255),
        Color(239, 246, 252),
        167,
        |x, y| status_icons::line((x, y), (10.7, 16.0), (15.1, 36.0), 1.36),
    );
    art.ellipse(
        Rect(6, 5, 32, 13),
        Color(251, 253, 255),
        Color(214, 221, 228),
    );
    art.ellipse(
        Rect(7, 6, 30, 11),
        Color(183, 193, 205),
        Color(210, 220, 229),
    );

    if full {
        art.paint(
            Rect(9, 5, 26, 13),
            Color(255, 255, 255),
            Color(211, 221, 232),
            |x, y| {
                let first = sdf_box(
                    ((x - 17.0) + (y - 11.0) * 0.38).abs(),
                    (y - 11.0).abs(),
                    4.8,
                    4.0,
                    1.7,
                );
                let second = sdf_box(
                    ((x - 26.0) - (y - 11.0) * 0.35).abs(),
                    (y - 11.0).abs(),
                    5.3,
                    4.4,
                    1.4,
                );
                let front = sdf_box((x - 22.0).abs(), (y - 14.0).abs(), 5.6, 3.1, 1.3);
                first.min(second).min(front)
            },
        );
        art.paint(
            Rect(16, 8, 16, 9),
            Color(210, 220, 232),
            Color(178, 190, 205),
            |x, y| {
                let point = (x, y);
                status_icons::line(point, (18.0, 12.5), (23.0, 10.5), 0.5).min(status_icons::line(
                    point,
                    (26.0, 9.3),
                    (29.7, 12.0),
                    0.54,
                ))
            },
        );
        art.paint(
            Rect(6, 11, 32, 7),
            Color(255, 255, 255),
            Color(223, 231, 239),
            |x, y| {
                let ellipse = (((x - 22.0) / 15.5).hypot((y - 11.5) / 6.1) - 1.0) * 6.1;
                ellipse.abs().max(11.5 - y) - 0.65
            },
        );
    }
}

fn installer(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(92, 232, 166), Color(24, 152, 98)],
        [Color(54, 206, 134), Color(26, 162, 104)],
    );
    art.paint(
        Rect(11, 10, 22, 24),
        Color(255, 255, 255),
        Color(225, 248, 236),
        |x, y| {
            let p = (x, y);
            let stem = status_icons::line(p, (22.0, 12.5), (22.0, 24.5), 1.6);
            let left_wing = status_icons::line(p, (16.5, 19.5), (22.0, 25.0), 1.6);
            let right_wing = status_icons::line(p, (27.5, 19.5), (22.0, 25.0), 1.6);
            let tray = status_icons::line(p, (13.5, 30.0), (30.5, 30.0), 1.7);
            stem.min(left_wing).min(right_wing).min(tray)
        },
    );
}

fn graphics(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(255, 168, 86), Color(214, 92, 28)],
        [Color(246, 134, 48), Color(198, 78, 22)],
    );
    // Isometric 3D cube: top diamond + shaded left/right faces
    art.paint(
        Rect(9, 9, 26, 26),
        Color(255, 248, 240),
        Color(248, 228, 206),
        |x, y| {
            let dx = (x - 22.0).abs();
            let dy = (y - 16.2).abs();
            (dx / 11.2 + dy / 5.4 - 1.0) * 5.0
        },
    );
    art.paint(
        Rect(9, 15, 14, 19),
        Color(255, 222, 188),
        Color(244, 194, 146),
        |x, y| {
            let left = 11.2 - x;
            let right = x - 21.8;
            let top = (16.4 + (x - 11.2) * 0.5) - y;
            let bot = y - (27.2 + (x - 11.2) * 0.5);
            left.max(right).max(top).max(bot)
        },
    );
    art.paint(
        Rect(21, 15, 14, 19),
        Color(238, 178, 124),
        Color(214, 134, 72),
        |x, y| {
            let left = 22.2 - x;
            let right = x - 32.8;
            let top = (21.8 - (x - 22.2) * 0.5) - y;
            let bot = y - (32.6 - (x - 22.2) * 0.5);
            left.max(right).max(top).max(bot)
        },
    );
}

fn browser(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(98, 178, 255), Color(32, 102, 224)],
        [Color(58, 146, 248), Color(26, 92, 212)],
    );
    // Clean globe grid: outer ring, meridian oval, and horizontal equator
    art.paint(
        Rect(8, 8, 28, 28),
        Color(255, 255, 255),
        Color(220, 238, 255),
        |x, y| {
            let dx = x - 22.0;
            let dy = y - 22.0;
            let r = dx.hypot(dy);
            let outer = (r - 11.4).abs() - 1.25;
            let meridian = (((dx / 5.8).hypot(dy / 11.4) - 1.0) * 6.5).abs() - 1.05;
            let equator = (dy.abs() - 1.05).max(r - 11.4);
            let axis = (dx.abs() - 1.0).max(r - 11.4);
            outer.min(meridian).min(equator).min(axis)
        },
    );
}

fn chat(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(102, 204, 255), Color(32, 134, 218)],
        [Color(62, 182, 248), Color(34, 144, 224)],
    );
    art.paint(
        Rect(9, 11, 25, 22),
        Color(255, 255, 255),
        Color(224, 240, 255),
        |x, y| {
            let p = (x, y);
            let top = status_icons::line(p, (11.5, 21.8), (31.5, 13.8), 1.9);
            let bot = status_icons::line(p, (31.5, 13.8), (27.4, 30.2), 1.9);
            let fold = status_icons::line(p, (11.5, 21.8), (27.4, 30.2), 1.6);
            let crease = status_icons::line(p, (18.0, 24.8), (30.5, 14.8), 1.3);
            top.min(bot).min(fold).min(crease)
        },
    );
}

fn code_app(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(126, 132, 255), Color(62, 64, 178)],
        [Color(92, 98, 236), Color(54, 58, 168)],
    );
    art.paint(
        Rect(9, 12, 26, 20),
        Color(255, 255, 255),
        Color(216, 224, 255),
        |x, y| {
            let p = (x, y);
            let l1 = status_icons::line(p, (16.5, 15.8), (11.2, 22.0), 1.45);
            let l2 = status_icons::line(p, (11.2, 22.0), (16.5, 28.2), 1.45);
            let r1 = status_icons::line(p, (27.5, 15.8), (32.8, 22.0), 1.45);
            let r2 = status_icons::line(p, (32.8, 22.0), (27.5, 28.2), 1.45);
            let sl = status_icons::line(p, (23.6, 14.5), (20.4, 29.5), 1.3);
            l1.min(l2).min(r1).min(r2).min(sl)
        },
    );
}

fn media(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(255, 118, 142), Color(196, 46, 98)],
        [Color(246, 84, 118), Color(188, 38, 92)],
    );
    art.paint(
        Rect(14, 12, 18, 20),
        Color(255, 255, 255),
        Color(250, 226, 236),
        |x, y| {
            let p = (x, y);
            let e1 = status_icons::line(p, (17.0, 14.5), (30.0, 22.0), 2.1);
            let e2 = status_icons::line(p, (30.0, 22.0), (17.0, 29.5), 2.1);
            let e3 = status_icons::line(p, (17.0, 14.5), (17.0, 29.5), 2.1);
            let fill = (17.0 - x)
                .max((y - 22.0).abs() - (30.0 - x).max(0.0) * 0.58)
                .max(x - 30.0);
            e1.min(e2).min(e3).min(fill)
        },
    );
}

fn camera(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(102, 202, 228), Color(42, 118, 158)],
        [Color(68, 174, 208), Color(36, 108, 148)],
    );
    art.round(
        Rect(10, 14, 24, 17),
        4.0,
        Color(250, 252, 255),
        Color(216, 228, 238),
    );
    art.ellipse(
        Rect(16, 17, 12, 12),
        Color(58, 128, 168),
        Color(32, 72, 108),
    );
    art.ellipse(
        Rect(19, 20, 6, 6),
        Color(138, 214, 246),
        Color(78, 164, 214),
    );
}

fn calculator(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(98, 102, 112), Color(42, 44, 52)],
        [Color(66, 70, 78), Color(44, 48, 56)],
    );
    art.round(
        Rect(10, 9, 24, 8),
        2.4,
        Color(162, 194, 168),
        Color(132, 168, 142),
    );
    for &(bx, by, col_a, col_b) in &[
        (10, 20, Color(122, 126, 136), Color(96, 100, 110)),
        (18, 20, Color(122, 126, 136), Color(96, 100, 110)),
        (26, 20, Color(252, 164, 52), Color(224, 128, 24)),
        (10, 28, Color(122, 126, 136), Color(96, 100, 110)),
        (18, 28, Color(122, 126, 136), Color(96, 100, 110)),
        (26, 28, Color(252, 164, 52), Color(224, 128, 24)),
    ] {
        art.round(Rect(bx, by, 7, 6), 2.0, col_a, col_b);
    }
}

fn calendar(art: &mut IconArt<'_, '_>) {
    tile(art, PAPER_RIM, PAPER_FACE);
    art.round(
        Rect(6, 6, 32, 10),
        5.0,
        Color(246, 94, 84),
        Color(214, 56, 48),
    );
    for row in 0..2 {
        for col in 0..3 {
            art.round(
                Rect(10 + col * 9, 20 + row * 8, 6, 5),
                1.5,
                Color(126, 136, 152),
                Color(98, 108, 124),
            );
        }
    }
}

fn clock_app(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(84, 92, 112), Color(28, 32, 44)],
        [Color(46, 52, 68), Color(28, 32, 44)],
    );
    art.ellipse(
        Rect(9, 9, 26, 26),
        Color(254, 255, 255),
        Color(228, 234, 242),
    );
    art.paint(
        Rect(13, 12, 18, 16),
        Color(44, 52, 68),
        Color(28, 34, 48),
        |x, y| {
            let p = (x, y);
            let h_hand = status_icons::line(p, (22.0, 22.0), (22.0, 14.5), 1.15);
            let m_hand = status_icons::line(p, (22.0, 22.0), (28.0, 25.0), 1.0);
            h_hand.min(m_hand)
        },
    );
}

fn monitor(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(72, 214, 192), Color(22, 122, 114)],
        [Color(36, 174, 156), Color(20, 114, 108)],
    );
    art.paint(
        Rect(8, 11, 28, 22),
        Color(255, 255, 255),
        Color(206, 250, 240),
        |x, y| {
            let p = (x, y);
            let a = status_icons::line(p, (9.5, 23.0), (15.5, 23.0), 1.35);
            let b = status_icons::line(p, (15.5, 23.0), (19.0, 14.0), 1.35);
            let c = status_icons::line(p, (19.0, 14.0), (24.0, 30.0), 1.35);
            let d = status_icons::line(p, (24.0, 30.0), (27.5, 21.0), 1.35);
            let e = status_icons::line(p, (27.5, 21.0), (34.5, 21.0), 1.35);
            a.min(b).min(c).min(d).min(e)
        },
    );
}

fn disk_app(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(148, 172, 204), Color(74, 94, 122)],
        [Color(112, 136, 168), Color(68, 86, 114)],
    );
    art.ellipse(
        Rect(10, 9, 24, 24),
        Color(246, 250, 255),
        Color(206, 218, 232),
    );
    art.ellipse(Rect(18, 17, 8, 8), Color(92, 114, 144), Color(62, 80, 108));
    art.round(
        Rect(27, 33, 6, 3),
        1.2,
        Color(96, 236, 162),
        Color(52, 198, 122),
    );
}

fn store(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(92, 168, 255), Color(32, 92, 214)],
        [Color(58, 142, 248), Color(28, 84, 206)],
    );
    art.round(
        Rect(11, 16, 22, 18),
        3.5,
        Color(255, 255, 255),
        Color(220, 234, 255),
    );
    art.paint(
        Rect(14, 10, 16, 10),
        Color(255, 255, 255),
        Color(226, 238, 255),
        |x, y| {
            let r = (x - 22.0).hypot(y - 16.5);
            (r - 4.8).abs().max(y - 16.5) - 1.1
        },
    );
}

fn assistant(art: &mut IconArt<'_, '_>) {
    tile(
        art,
        [Color(78, 216, 178), Color(18, 134, 108)],
        [Color(42, 184, 148), Color(16, 128, 102)],
    );
    art.paint(
        Rect(10, 10, 24, 24),
        Color(255, 255, 255),
        Color(218, 252, 242),
        |x, y| {
            let dx = (x - 22.0).abs();
            let dy = (y - 22.0).abs();
            let star = (dx.powf(0.65) + dy.powf(0.65)) - 5.1;
            star * 1.4
        },
    );
}

fn generic_tile(art: &mut IconArt<'_, '_>, variant: u8) {
    const PALETTES: [([Color; 2], [Color; 2]); 6] = [
        (
            [Color(102, 164, 255), Color(42, 94, 210)],
            [Color(68, 134, 242), Color(38, 86, 198)],
        ),
        (
            [Color(158, 124, 255), Color(96, 62, 198)],
            [Color(134, 98, 242), Color(86, 54, 184)],
        ),
        (
            [Color(82, 206, 182), Color(26, 138, 124)],
            [Color(50, 182, 158), Color(24, 128, 114)],
        ),
        (
            [Color(255, 164, 92), Color(214, 98, 36)],
            [Color(246, 138, 62), Color(202, 88, 32)],
        ),
        (
            [Color(248, 118, 168), Color(188, 48, 106)],
            [Color(236, 86, 144), Color(176, 44, 98)],
        ),
        (
            [Color(122, 142, 174), Color(62, 76, 102)],
            [Color(92, 110, 140), Color(54, 68, 92)],
        ),
    ];
    let (rim, face) = PALETTES[(variant as usize) % PALETTES.len()];
    tile(art, rim, face);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_badge_classification_avoids_substring_false_matches() {
        assert_eq!(
            AppBadgeKind::from_desktop(
                "media-player",
                "media-player",
                "AudioVideo;Video;",
                "Media Player"
            ),
            AppBadgeKind::Media
        );
        assert_eq!(
            AppBadgeKind::from_desktop("disk-utility", "disk-utility", "System;Settings;", "Disks"),
            AppBadgeKind::Disk
        );
        assert_eq!(
            AppBadgeKind::from_desktop("studio", "studio", "Graphics;3DGraphics;", "3D Studio"),
            AppBadgeKind::Graphics
        );
    }

    #[test]
    fn application_tiles_share_a_rounded_square_outline() {
        let theme = Theme::light();
        for scale in [1, 2] {
            for icon in [
                UiIcon::Apps,
                UiIcon::Folder,
                UiIcon::Terminal,
                UiIcon::Settings,
            ] {
                let surface = crate::render_offscreen(44, 44, scale, |canvas| {
                    canvas.app_icon(Rect(0, 0, 44, 44), icon, theme);
                })
                .unwrap();
                let alpha = |x, y| {
                    let pixel = (y * surface.width + x) * scale;
                    surface.pixels[(pixel * 4 + 3) as usize]
                };
                for (x, y) in [(22, 4), (4, 22), (39, 22), (22, 39)] {
                    assert_eq!(alpha(x, y), 255, "{icon:?} doesn't fill the shared tile");
                }
                for (x, y) in [(3, 3), (40, 3), (3, 40), (40, 40)] {
                    assert_eq!(alpha(x, y), 0, "{icon:?} fills a rounded corner");
                }
            }
        }
    }

    #[test]
    fn framed_app_icon_normalizes_full_bleed_and_emblem_icons_to_shared_tile() {
        let theme = Theme::light();

        // 1. Full-bleed solid square icon must be clipped to TILE.
        let mut solid = Vec::with_capacity(64 * 64 * 4);
        for _ in 0..(64 * 64) {
            solid.extend_from_slice(&[235, 110, 28, 255]);
        }
        let full_icon = AppIconImage::from_rgba(64, 64, solid).unwrap();
        assert!(full_icon.is_full_bleed());
        let surface = crate::render_offscreen(44, 44, 1, |canvas| {
            canvas.clear_transparent();
            canvas.framed_app_icon(Rect(0, 0, 44, 44), &full_icon, 1.0, theme);
        })
        .unwrap();
        let px = |x: i32, y: i32| {
            let i = ((y * surface.width + x) * 4) as usize;
            (
                surface.pixels[i + 2],
                surface.pixels[i + 1],
                surface.pixels[i],
                surface.pixels[i + 3],
            )
        };
        assert_eq!(px(22, 22).3, 255);
        assert!(px(22, 22).0 > 210, "center preserves icon orange color");
        assert!(px(22, 4).3 == 255 && px(4, 22).3 == 255 && px(39, 22).3 == 255);
        assert!(
            px(3, 3).3 < 64,
            "rounded corner outside tile mask must not contain opaque square pixel"
        );

        // 2. Circle emblem on transparent background must get paper tile backing.
        let mut circle = vec![0u8; 64 * 64 * 4];
        for y in 0..64 {
            for x in 0..64 {
                let dx = x as f32 - 31.5;
                let dy = y as f32 - 31.5;
                if dx.hypot(dy) <= 26.0 {
                    let i = (y * 64 + x) * 4;
                    circle[i..i + 4].copy_from_slice(&[36, 132, 240, 255]);
                }
            }
        }
        let emblem = AppIconImage::from_rgba(64, 64, circle).unwrap();
        assert!(!emblem.is_full_bleed());
        assert!(!emblem.uses_dark_plate());

        // 3. White-only emblem automatically selects dark graphite tile for contrast.
        let mut white_mark = vec![0u8; 64 * 64 * 4];
        for y in 20..44 {
            for x in 20..44 {
                let dx = x as f32 - 31.5;
                let dy = y as f32 - 31.5;
                if dx.hypot(dy) <= 10.0 {
                    let i = (y * 64 + x) * 4;
                    white_mark[i..i + 4].copy_from_slice(&[250, 250, 252, 255]);
                }
            }
        }
        let white_emblem = AppIconImage::from_rgba(64, 64, white_mark).unwrap();
        assert!(!white_emblem.is_full_bleed());
        assert!(white_emblem.uses_dark_plate());
    }
}
