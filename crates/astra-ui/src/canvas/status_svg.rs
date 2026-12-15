use super::{Canvas, Color, Face, Rect, UiIcon};

macro_rules! icon {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name, ".mask"))
    };
}

const HEADER_LEN: usize = 12;

fn atlas_dims(atlas: &[u8]) -> (i32, i32) {
    let w = u16::from_le_bytes(atlas[0..2].try_into().unwrap()) as i32;
    let h = u16::from_le_bytes(atlas[2..4].try_into().unwrap()) as i32;
    (w, h)
}

fn atlas_fill_span(atlas: &[u8]) -> (f32, f32) {
    let x = f32::from_le_bytes(atlas[4..8].try_into().unwrap());
    let w = f32::from_le_bytes(atlas[8..12].try_into().unwrap());
    (x, w)
}

fn atlas_plane(atlas: &[u8], icon_w: i32, icon_h: i32, mask_scale: i32) -> &[u8] {
    let skip = (1..mask_scale)
        .map(|s| (icon_w * s) * (icon_h * s))
        .sum::<i32>() as usize;
    &atlas[HEADER_LEN + skip..]
}

pub(super) fn draw_svg_status(
    canvas: &mut Canvas<'_>,
    cx: i32,
    cy: i32,
    icon: UiIcon,
    ink: Color,
) -> bool {
    if let UiIcon::BatteryWithLevel(percent, charging) = icon {
        draw_battery_level(canvas, cx, cy, percent.min(100), charging, ink);
        return true;
    }
    if let UiIcon::Battery(percent, charging) = icon {
        let (shell, charge, bolt): (&[u8], &[u8], Option<&[u8]>) = if charging {
            (
                icon!("battery-charging-shell"),
                icon!("battery-charging-charge"),
                Some(icon!("battery-charging-bolt")),
            )
        } else {
            (icon!("battery-shell"), icon!("battery-charge"), None)
        };
        let percent = percent.min(100);
        let fill = if charging || percent > 15 {
            ink
        } else if ink.0 < 100 {
            Color(215, 42, 54)
        } else {
            Color(255, 69, 58)
        };
        draw_battery(canvas, cx, cy, shell, charge, bolt, ink, fill, percent);
        return true;
    }

    let mask: &[u8] = match icon {
        UiIcon::WifiSignal(0) => icon!("wifi-0"),
        UiIcon::WifiSignal(1) => icon!("wifi-1"),
        UiIcon::WifiSignal(2) => icon!("wifi-2"),
        UiIcon::Wifi | UiIcon::WifiSignal(_) => icon!("wifi-3"),
        UiIcon::WifiOff => icon!("wifi-off"),
        UiIcon::WifiAlert => icon!("wifi-alert"),
        UiIcon::Ethernet => icon!("ethernet"),
        UiIcon::BatteryLow => icon!("battery-low-power"),
        UiIcon::VolumeZero => icon!("volume-zero"),
        UiIcon::VolumeLow => icon!("volume-low"),
        UiIcon::VolumeMid => icon!("volume-medium"),
        UiIcon::Volume => icon!("volume-high"),
        UiIcon::VolumeMute => icon!("volume-mute"),
        UiIcon::ControlCenter => icon!("control-center"),
        UiIcon::InputMenu => icon!("input"),
        UiIcon::Bluetooth => icon!("bluetooth"),
        UiIcon::Moon => icon!("focus"),
        UiIcon::Sun => icon!("brightness"),
        UiIcon::SunSmall => icon!("brightness-low"),
        UiIcon::Contrast => icon!("contrast"),
        UiIcon::Sliders => icon!("sliders"),
        UiIcon::Lock => icon!("lock"),
        UiIcon::AudioCast => icon!("audio-cast"),
        UiIcon::Screenshot => icon!("screenshot"),
        UiIcon::ScreenMirror => icon!("display-mirror"),
        UiIcon::Overview => icon!("overview"),
        UiIcon::MediaPlay => icon!("media-play"),
        UiIcon::MediaPause => icon!("media-pause"),
        UiIcon::MediaPrev => icon!("media-prev"),
        UiIcon::MediaNext => icon!("media-next"),
        UiIcon::AstraMark => icon!("astra-mark"),
        UiIcon::Settings => icon!("settings"),
        UiIcon::Power => icon!("power"),
        UiIcon::Reboot => icon!("reboot"),
        UiIcon::Logout => icon!("logout"),
        UiIcon::Info => icon!("info"),
        _ => return false,
    };
    draw_mask(canvas, cx, cy, mask, ink);
    true
}

fn draw_battery_level(
    canvas: &mut Canvas<'_>,
    cx: i32,
    cy: i32,
    percent: u8,
    charging: bool,
    ink: Color,
) {
    const W: i32 = 26;
    const H: i32 = 16;
    let scale = canvas.scale;
    let pw = (W * scale) as usize;
    let ph = (H * scale) as usize;
    let mut pill_buf = vec![0u8; pw * ph * 4];
    let mut digit_buf = vec![0u8; pw * ph * 4];

    let dark_ink = ink.relative_luminance() < 0.2;
    let low = !charging && percent <= 15;
    let accent_red = if dark_ink {
        Color(215, 42, 54)
    } else {
        Color(255, 69, 58)
    };
    let accent_green = if dark_ink {
        Color(34, 155, 82)
    } else {
        Color(48, 209, 88)
    };
    let track_color = if low { accent_red } else { ink };
    let track_alpha = if low { 112 } else { 98 };
    let fill_color = if charging {
        accent_green
    } else if low {
        accent_red
    } else {
        ink
    };

    let body = Rect(1, 2, 21, 12);
    let terminal = Rect(23, 6, 2, 4);
    {
        let mut pill = Canvas::new(
            &mut pill_buf,
            canvas.fonts,
            canvas.scratch,
            pw as i32,
            ph as i32,
            scale,
        );
        pill.alpha_rounded(body, 4, track_color, track_alpha);
        pill.alpha_rounded(terminal, 1, track_color, 122);
        let fill_width = (body.2 * i32::from(percent) + 50) / 100;
        if fill_width > 0 {
            let filled = Rect(body.0, body.1, fill_width, body.3);
            pill.with_clip(filled, |pill| {
                pill.rounded(body, 4, fill_color);
            });
        }
    }

    {
        let number = percent.to_string();
        let font_size = if percent >= 100 { 9 } else { 10 };
        let mut digits = Canvas::new(
            &mut digit_buf,
            canvas.fonts,
            canvas.scratch,
            pw as i32,
            ph as i32,
            scale,
        );
        digits.text_centered(
            body,
            &number,
            Face::InterfaceSemibold,
            font_size,
            Color(255, 255, 255),
        );
    }

    let left = (cx - W / 2) * scale;
    let top = (cy - H / 2) * scale;
    let Rect(x0, y0, cw, ch) = canvas.clip.intersection(Rect(left, top, pw as i32, ph as i32));
    if cw == 0 || ch == 0 {
        return;
    }
    let contrast_tint = if dark_ink {
        Color(255, 255, 255)
    } else {
        Color(12, 16, 22)
    };
    for py in y0..y0 + ch {
        let sy = (py - top) as usize;
        let dst_row = (py * canvas.width) as usize;
        let src_row = sy * pw;
        for px in x0..x0 + cw {
            let sx = (px - left) as usize;
            let si = (src_row + sx) * 4;
            let pa = u16::from(pill_buf[si + 3]);
            let da = u16::from(digit_buf[si + 3]);
            if pa == 0 && da == 0 {
                continue;
            }
            let keep = 255 - da;
            let pa_k = (pa * keep + 127) / 255;
            if pa_k > 0 {
                let pb = ((u16::from(pill_buf[si]) * keep + 127) / 255).min(255);
                let pg = ((u16::from(pill_buf[si + 1]) * keep + 127) / 255).min(255);
                let pr = ((u16::from(pill_buf[si + 2]) * keep + 127) / 255).min(255);
                let inv = 255 - pa_k;
                let di = (dst_row + px as usize) * 4;
                canvas.pixels[di] =
                    (((u16::from(canvas.pixels[di]) * inv + 127) / 255) + pb).min(255) as u8;
                canvas.pixels[di + 1] =
                    (((u16::from(canvas.pixels[di + 1]) * inv + 127) / 255) + pg).min(255) as u8;
                canvas.pixels[di + 2] =
                    (((u16::from(canvas.pixels[di + 2]) * inv + 127) / 255) + pr).min(255) as u8;
                canvas.pixels[di + 3] =
                    ((u16::from(canvas.pixels[di + 3]) * inv + 255 * pa_k + 127) / 255) as u8;
            }
            if da > 0 {
                let tint_a = ((da * 110 + 127) / 255) as u8;
                if tint_a > 0 {
                    canvas.alpha_fill_scaled(px, py, 1, 1, contrast_tint, tint_a);
                }
            }
        }
    }
}

fn draw_mask(canvas: &mut Canvas<'_>, cx: i32, cy: i32, atlas: &[u8], color: Color) {
    let (icon_w, icon_h) = atlas_dims(atlas);
    let left = (cx - icon_w / 2) * canvas.scale;
    let top = (cy - icon_h / 2) * canvas.scale;
    let scale = canvas.scale;
    let Rect(x, y, w, h) =
        canvas
            .clip
            .intersection(Rect(left, top, icon_w * scale, icon_h * scale));
    if w == 0 || h == 0 {
        return;
    }

    let mask_scale = scale.min(4);
    let stride = icon_w * mask_scale;
    let mask = atlas_plane(atlas, icon_w, icon_h, mask_scale);

    for py in y..y + h {
        let row = (py - top) * mask_scale / scale * stride;
        for px in x..x + w {
            let alpha = mask[(row + (px - left) * mask_scale / scale) as usize];
            if alpha > 0 {
                canvas.alpha_fill_scaled(px, py, 1, 1, color, alpha);
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_battery(
    canvas: &mut Canvas<'_>,
    cx: i32,
    cy: i32,
    shell_atlas: &[u8],
    charge_atlas: &[u8],
    bolt_atlas: Option<&[u8]>,
    ink: Color,
    fill: Color,
    percent: u8,
) {
    let (icon_w, icon_h) = atlas_dims(shell_atlas);
    let scale = canvas.scale;
    let left = (cx - icon_w / 2) * scale;
    let top = (cy - icon_h / 2) * scale;
    let Rect(x, y, w, h) =
        canvas
            .clip
            .intersection(Rect(left, top, icon_w * scale, icon_h * scale));
    if w == 0 || h == 0 {
        return;
    }

    let mask_scale = scale.min(4);
    let stride = icon_w * mask_scale;
    let shell_mask = atlas_plane(shell_atlas, icon_w, icon_h, mask_scale);
    let charge_mask = atlas_plane(charge_atlas, icon_w, icon_h, mask_scale);
    let bolt_mask = bolt_atlas.map(|a| atlas_plane(a, icon_w, icon_h, mask_scale));

    let clip_x = if percent == 0 {
        None
    } else if percent >= 100 {
        Some(f32::INFINITY)
    } else {
        let (fill_x, fill_w) = atlas_fill_span(charge_atlas);
        let progress = (fill_w * f32::from(percent) / 100.0).max(1.2);
        Some((fill_x + progress) * scale as f32)
    };

    for py in y..y + h {
        let row = (py - top) * mask_scale / scale * stride;
        for px in x..x + w {
            let dx = px - left;
            let idx = (row + dx * mask_scale / scale) as usize;
            let s_raw = shell_mask[idx];
            let c_raw = charge_mask[idx];
            let b_raw = bolt_mask.map_or(0, |m| m[idx]);

            if let Some(clip) = clip_x {
                let t = if clip.is_infinite() {
                    1.0
                } else {
                    (clip - dx as f32).clamp(0.0, 1.0)
                };
                if c_raw > 0 && t > 0.0 {
                    if fill == ink {
                        let a = (f32::from(c_raw) * t + f32::from(s_raw) * (1.0 - t))
                            .round()
                            .clamp(0.0, 255.0) as u8;
                        if a > 0 {
                            canvas.alpha_fill_scaled(px, py, 1, 1, ink, a);
                        }
                    } else {
                        let sa = (f32::from(s_raw) * (1.0 - t)).round().clamp(0.0, 255.0) as u8;
                        if sa > 0 {
                            canvas.alpha_fill_scaled(px, py, 1, 1, ink, sa);
                        }
                        let ca = (f32::from(c_raw) * t).round().clamp(0.0, 255.0) as u8;
                        if ca > 0 {
                            canvas.alpha_fill_scaled(px, py, 1, 1, fill, ca);
                        }
                    }
                } else if s_raw > 0 {
                    canvas.alpha_fill_scaled(px, py, 1, 1, ink, s_raw);
                }
            } else if s_raw > 0 {
                canvas.alpha_fill_scaled(px, py, 1, 1, ink, s_raw);
            }

            if b_raw > 0 {
                canvas.alpha_fill_scaled(px, py, 1, 1, ink, b_raw);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FrameCache;

    #[test]
    fn battery_charge_renders_from_the_svg_layer_at_each_device_scale() {
        let ink = Color(240, 240, 240);
        let mut cache = FrameCache::new().unwrap();
        for scale in 1..=4 {
            let mut render = |percent, charging| {
                cache.render_offscreen(24, 16, scale, |canvas| {
                    canvas.icon(Rect(0, 0, 24, 16), UiIcon::Battery(percent, charging), ink);
                })
            };
            let empty = render(0, false);
            let low = render(12, false);
            let middle = render(58, false);
            let full = render(100, false);
            let charging = render(58, true);
            let pixel = |surface: &crate::OffscreenSurface, x, y| {
                let i = ((y * scale * surface.width + x * scale) * 4) as usize;
                <[u8; 4]>::try_from(&surface.pixels[i..i + 4]).unwrap()
            };

            // Empty body is translucent shell (~38-45% alpha), not solid.
            let empty_mid = pixel(&empty, 6, 8);
            assert!(empty_mid[3] > 60 && empty_mid[3] < 150);
            // Low battery (12%) renders vivid red fill on the left.
            let [_, green, red, alpha] = pixel(&low, 2, 8);
            assert!(alpha > 180 && red > green + 80);
            // Mid battery (58%): charged left is solid white, uncharged right is translucent.
            assert_eq!(pixel(&middle, 6, 8), [240, 240, 240, 255]);
            assert!(pixel(&middle, 18, 8)[3] < 150);
            // Full battery (100%): right interior is solid white.
            assert_eq!(pixel(&full, 18, 8), [240, 240, 240, 255]);
            // Charging bolt protrudes slightly above the battery body around x=11..12, y=1..2.
            let bolt_tip = (9..=13)
                .map(|x| pixel(&charging, x, 1)[3])
                .max()
                .unwrap_or(0);
            let non_charging_top = (9..=13).map(|x| pixel(&middle, x, 1)[3]).max().unwrap_or(0);
            assert!(bolt_tip > 120, "expected charging bolt tip above body");
            assert!(
                non_charging_top < 40,
                "expected clean space above non-charging body"
            );
        }
    }

    #[test]
    fn all_svg_status_icons_render_and_match_logical_width() {
        let ink = Color(240, 240, 240);
        let mut cache = FrameCache::new().unwrap();
        let all = [
            UiIcon::WifiSignal(0),
            UiIcon::WifiSignal(1),
            UiIcon::WifiSignal(2),
            UiIcon::WifiSignal(3),
            UiIcon::WifiOff,
            UiIcon::WifiAlert,
            UiIcon::Ethernet,
            UiIcon::Battery(0, false),
            UiIcon::Battery(80, true),
            UiIcon::BatteryLow,
            UiIcon::VolumeMute,
            UiIcon::VolumeZero,
            UiIcon::VolumeLow,
            UiIcon::VolumeMid,
            UiIcon::Volume,
            UiIcon::ControlCenter,
            UiIcon::InputMenu,
            UiIcon::Bluetooth,
            UiIcon::Moon,
            UiIcon::Sun,
            UiIcon::SunSmall,
            UiIcon::Contrast,
            UiIcon::Sliders,
            UiIcon::Lock,
            UiIcon::AudioCast,
            UiIcon::Screenshot,
            UiIcon::ScreenMirror,
            UiIcon::Overview,
            UiIcon::MediaPlay,
            UiIcon::MediaPause,
            UiIcon::MediaPrev,
            UiIcon::MediaNext,
            UiIcon::AstraMark,
            UiIcon::Settings,
            UiIcon::Power,
            UiIcon::Reboot,
            UiIcon::Logout,
            UiIcon::Info,
        ];
        for icon in all {
            let w = icon.logical_width();
            assert!((16..=28).contains(&w));
            let surface = cache.render_offscreen(28, 28, 2, |canvas| {
                canvas.icon(Rect(0, 0, 28, 28), icon, ink);
            });
            let lit = surface
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .filter(|px| px[3] > 60)
                .count();
            assert!(lit > 20, "expected rendered pixels for {icon:?}, got {lit}");
        }
    }

    #[test]
    fn battery_charging_cutout_separates_bolt_from_full_charge_fill() {
        let ink = Color(240, 240, 240);
        let mut cache = FrameCache::new().unwrap();
        let surface = cache.render_offscreen(24, 16, 4, |canvas| {
            canvas.icon(Rect(0, 0, 24, 16), UiIcon::Battery(100, true), ink);
        });
        // Along row y=8 (center of 100% full charging battery), there must be transparent
        // cutout halo pixels between the left fill, the bolt, and the right fill.
        let y = 8 * 4;
        let cutout_pixels = (5 * 4..=16 * 4)
            .filter(|&x| {
                let i = ((y * surface.width + x) * 4) as usize;
                surface.pixels[i + 3] < 40
            })
            .count();
        assert!(
            cutout_pixels >= 4,
            "expected transparent cutout halo around charging bolt, found {cutout_pixels} px"
        );
    }

    #[test]
    fn battery_level_draws_contrasting_digits_inside_its_fixed_body() {
        for ink in [Color(24, 24, 27), Color(255, 255, 255)] {
            for scale in [1, 2] {
                let draw = |percent, charging| {
                    crate::render_offscreen(26, 16, scale, |canvas| {
                        canvas.clear_transparent();
                        canvas.icon(
                            Rect(0, 0, 26, 16),
                            UiIcon::BatteryWithLevel(percent, charging),
                            ink,
                        );
                    })
                    .unwrap()
                };
                let full = draw(100, false);
                let empty = draw(0, false);
                let low = draw(12, false);
                let charging = draw(67, true);
                let is_inside_body = |i: usize| {
                    let x = i as i32 % full.width;
                    let y = i as i32 / full.width;
                    (3 * scale..20 * scale).contains(&x) && (4 * scale..12 * scale).contains(&y)
                };
                // Solid full battery fills opaque ink while knocked-out digits cut translucent contrast pixels.
                let solid_pill = full.pixels.as_chunks::<4>().0.iter().enumerate().any(
                    |(i, pixel)| {
                        is_inside_body(i)
                            && pixel[3] == 255
                            && pixel[0].abs_diff(ink.2) <= 4
                            && pixel[2].abs_diff(ink.0) <= 4
                    },
                );
                let knockout_digit = full.pixels.as_chunks::<4>().0.iter().enumerate().any(
                    |(i, pixel)| is_inside_body(i) && pixel[3] < 160,
                );
                assert!(solid_pill && knockout_digit);

                let solid_left = ((8 * scale * empty.width) + 3 * scale) as usize * 4;
                assert!(empty.pixels[solid_left + 3] < full.pixels[solid_left + 3]);
                // Low battery (12%) tints the charged left slice red.
                let low_px = ((8 * scale * low.width) + 2 * scale) as usize * 4;
                assert!(low.pixels[low_px + 2] > low.pixels[low_px + 1] + 80);
                assert_ne!(full.pixels, charging.pixels);
                assert_eq!(full.width, 26 * scale);
            }
        }
    }
}
