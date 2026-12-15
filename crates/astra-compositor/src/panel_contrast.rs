use std::time::{Duration, Instant};

use astra_ui::{Color, PANEL_HEIGHT};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            ImportMem,
            element::{
                Element, Id, Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            },
            utils::CommitCounter,
        },
    },
    desktop::layer_map_for_output,
    output::Output,
    utils::{Logical, Physical, Rectangle, Size, Transform},
};

use crate::{
    dock_glass::OutputElement,
    screenshot::ScreenshotRenderer,
    state::{Astra, PANEL_NAMESPACE},
};

const SAMPLE_INTERVAL: Duration = Duration::from_millis(150);
const SCRIM_HEIGHT: i32 = PANEL_HEIGHT * 3;
const BUSY_DETAIL: f32 = 8.0;
const BUSY_LIGHT_FG_LUMA: f32 = 0.45;
const PALE_LUMA: f32 = 0.60;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BackdropStyle {
    pub(crate) light_mask: u32,
    pub(crate) dark_mask: u32,
    pub(crate) mean_color: Color,
    pub(crate) use_light_fg: bool,
    pub(crate) busy: bool,
    pub(crate) gradient_visible: bool,
    pub(crate) gradient_color: Color,
    pub(crate) gradient_alpha: u8,
}

impl Default for BackdropStyle {
    fn default() -> Self {
        Self {
            light_mask: 0,
            dark_mask: u32::MAX,
            mean_color: Color(12, 21, 34),
            use_light_fg: true,
            busy: false,
            gradient_visible: false,
            gradient_color: Color(0, 0, 0),
            gradient_alpha: 0,
        }
    }
}

#[derive(Default)]
pub(crate) struct PanelContrast {
    region: Option<(Rectangle<i32, Logical>, f64)>,
    elements: Vec<(Id, CommitCounter, Rectangle<i32, Physical>)>,
    last_sample: Option<Instant>,
    pub(crate) deadline: Option<Instant>,
    style: Option<BackdropStyle>,
    scrim_cache: Option<(Color, u8, MemoryRenderBuffer)>,
}

impl PanelContrast {
    pub(crate) fn update<R: ScreenshotRenderer>(
        &mut self,
        state: &mut Astra,
        renderer: &mut R,
        output: &Output,
        elements: &[OutputElement<R>],
    ) where
        R::TextureId: 'static,
    {
        self.deadline = None;
        let panel = {
            let map = layer_map_for_output(output);
            map.layers()
                .find(|layer| layer.namespace() == PANEL_NAMESPACE)
                .and_then(|layer| {
                    let rect = map.layer_geometry(layer)?;
                    let id = Id::from_wayland_resource(layer.wl_surface());
                    let index = elements.iter().position(|element| element.id() == &id)?;
                    Some((rect, &elements[index + 1..]))
                })
        };
        let Some((region, behind)) = panel else {
            return;
        };

        let scale = output.current_scale().fractional_scale();
        let physical = region.to_physical_precise_round(scale);
        let visible = behind.iter().filter_map(|element| {
            let geometry = element.geometry(scale.into());
            geometry
                .overlaps(physical)
                .then(|| (element.id().clone(), element.current_commit(), geometry))
        });
        if self.region == Some((region, scale)) && self.elements.iter().cloned().eq(visible.clone())
        {
            return;
        }
        let now = Instant::now();
        if let Some(deadline) = self
            .last_sample
            .map(|time| time + SAMPLE_INTERVAL)
            .filter(|deadline| *deadline > now)
        {
            self.deadline = Some(deadline);
            return;
        }
        self.last_sample = Some(now);
        self.region = Some((region, scale));
        self.elements.clear();
        self.elements.extend(visible);
        if let Ok(frame) = renderer.capture_scene(output, behind, Some(region)) {
            let style = analyze_strip(
                frame.width,
                frame.height,
                self.style.map(|s| (s.light_mask, s.dark_mask)),
                |x, y| frame.color_at(x, y),
            );
            self.style = Some(style);
            state.set_panel_backdrop_style(style);
        }
    }

    pub(crate) fn scrim_element<R: ImportMem>(
        &mut self,
        renderer: &mut R,
        output_width: i32,
        suppressed: bool,
    ) -> Option<MemoryRenderBufferRenderElement<R>>
    where
        R::TextureId: Send + Clone + 'static,
    {
        if suppressed || output_width <= 0 {
            return None;
        }
        let style = self.style?;
        if !style.gradient_visible || style.gradient_alpha == 0 {
            return None;
        }
        let need_rebuild = !matches!(
            &self.scrim_cache,
            Some((color, alpha, _)) if *color == style.gradient_color && *alpha == style.gradient_alpha
        );
        if need_rebuild {
            let mut rgba = Vec::with_capacity(SCRIM_HEIGHT as usize * 4);
            let max_y = (SCRIM_HEIGHT - 1).max(1) as f32;
            for y in 0..SCRIM_HEIGHT {
                let t = y as f32 / max_y;
                let falloff = (1.0 - t).powf(1.8);
                let a = (f32::from(style.gradient_alpha) * falloff)
                    .clamp(0.0, 255.0)
                    .round() as u8;
                let premul = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
                rgba.extend_from_slice(&[
                    premul(style.gradient_color.0),
                    premul(style.gradient_color.1),
                    premul(style.gradient_color.2),
                    a,
                ]);
            }
            let buffer = MemoryRenderBuffer::from_slice(
                &rgba,
                Fourcc::Abgr8888,
                (1, SCRIM_HEIGHT),
                1,
                Transform::Normal,
                None,
            );
            self.scrim_cache = Some((style.gradient_color, style.gradient_alpha, buffer));
        }
        let (_, _, buffer) = self.scrim_cache.as_ref()?;
        MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            (0.0, 0.0),
            buffer,
            None,
            Some(Rectangle::from_size((1.0, f64::from(SCRIM_HEIGHT)).into())),
            Some(Size::from((output_width, SCRIM_HEIGHT))),
            Kind::Unspecified,
        )
        .ok()
    }
}

fn luma_approx(Color(r, g, b): Color) -> i32 {
    (i32::from(r) * 11 + i32::from(g) * 16 + i32::from(b) * 5) / 32
}

fn analyze_strip(
    width: u32,
    height: u32,
    previous: Option<(u32, u32)>,
    color: impl Fn(u32, u32) -> Color,
) -> BackdropStyle {
    let (light_mask, dark_mask) = backdrop_masks(width, height, previous, &color);
    if width == 0 || height == 0 {
        return BackdropStyle {
            light_mask,
            dark_mask,
            ..BackdropStyle::default()
        };
    }

    let step_x = (width / 256).max(1);
    let step_y = (height / 32).max(1);
    let cols = ((width + step_x - 1) / step_x) as usize;
    let mut prev_row = vec![0i32; cols];
    let mut has_prev_row = false;

    let mut sum_r = 0u64;
    let mut sum_g = 0u64;
    let mut sum_b = 0u64;
    let mut pixels = 0u64;
    let mut detail_sum = 0u64;
    let mut detail_count = 0u64;

    let mut y = 0;
    while y < height {
        let mut prev_x = 0i32;
        let mut col_idx = 0usize;
        let mut x = 0;
        while x < width {
            let c = color(x, y);
            sum_r += u64::from(c.0);
            sum_g += u64::from(c.1);
            sum_b += u64::from(c.2);
            pixels += 1;

            let g = luma_approx(c);
            if x > 0 {
                detail_sum += (g - prev_x).unsigned_abs() as u64;
                detail_count += 1;
            }
            if has_prev_row {
                detail_sum += (g - prev_row[col_idx]).unsigned_abs() as u64;
                detail_count += 1;
            }
            prev_row[col_idx] = g;
            prev_x = g;
            col_idx += 1;
            x += step_x;
        }
        has_prev_row = true;
        y += step_y;
    }

    let mean_color = if pixels > 0 {
        Color(
            (sum_r / pixels) as u8,
            (sum_g / pixels) as u8,
            (sum_b / pixels) as u8,
        )
    } else {
        Color(12, 21, 34)
    };
    let detail = if detail_count > 0 {
        detail_sum as f32 / detail_count as f32
    } else {
        0.0
    };
    let luminance = mean_color.relative_luminance();
    let prefers_white = 1.05 / (luminance + 0.05) >= 3.0;
    let busy = detail >= BUSY_DETAIL;
    let use_light_fg = if busy {
        luminance < BUSY_LIGHT_FG_LUMA
    } else {
        prefers_white
    };
    let gradient_visible = if busy {
        true
    } else if use_light_fg {
        light_mask != 0
    } else {
        luminance < PALE_LUMA || dark_mask != 0
    };
    let (gradient_color, gradient_alpha) = if !gradient_visible {
        (Color(0, 0, 0), 0)
    } else if use_light_fg {
        (Color(0, 0, 0), 77)
    } else {
        (Color(255, 255, 255), 115)
    };

    BackdropStyle {
        light_mask,
        dark_mask,
        mean_color,
        use_light_fg,
        busy,
        gradient_visible,
        gradient_color,
        gradient_alpha,
    }
}

fn backdrop_masks(
    width: u32,
    height: u32,
    previous: Option<(u32, u32)>,
    color: impl Fn(u32, u32) -> Color,
) -> (u32, u32) {
    let mut light_mask = 0;
    let mut dark_mask = 0;
    for column in 0..u32::BITS {
        let left = width * column / u32::BITS;
        let right = (width * (column + 1) / u32::BITS).max(left + 1);
        let mut sum = 0.0;
        let mut count = 0;
        for y in (0..height).step_by(3) {
            for x in (left..right).step_by(3) {
                sum += color(x, y).relative_luminance();
                count += 1;
            }
        }
        let light_threshold = match previous {
            Some((prev_light, _)) if prev_light & (1 << column) != 0 => 0.285,
            Some(_) => 0.315,
            None => 0.30,
        };
        let dark_threshold = match previous {
            Some((_, prev_dark)) if prev_dark & (1 << column) != 0 => 0.155,
            Some(_) => 0.125,
            None => 0.14,
        };
        let avg_luma = sum / count.max(1) as f32;
        if avg_luma > light_threshold {
            light_mask |= 1 << column;
        }
        if avg_luma < dark_threshold {
            dark_mask |= 1 << column;
        }
    }
    (light_mask, dark_mask)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contrast_tracks_mixed_and_midtone_wallpapers_with_hysteresis() {
        let mixed = backdrop_masks(65, 9, None, |x, _| {
            if x < 32 {
                Color(245, 241, 238)
            } else {
                Color(15, 22, 31)
            }
        });
        assert_eq!(mixed, (0x0000_ffff, 0xffff_0000));
        // Mid-gray (L ~ 0.20) holds previous bits on both sides and sits between light/dark when fresh.
        let midgray = |_, _| Color(124, 124, 124);
        assert_eq!(backdrop_masks(64, 9, None, midgray), (0, 0));
        assert_eq!(
            backdrop_masks(64, 9, Some((u32::MAX, 0)), midgray),
            (0, 0)
        );
        let near_light = |_, _| Color(148, 148, 148); // L ~ 0.296
        assert_eq!(
            backdrop_masks(64, 9, Some((u32::MAX, 0)), near_light),
            (u32::MAX, 0)
        );
        assert_eq!(backdrop_masks(64, 9, Some((0, 0)), near_light), (0, 0));
        assert_eq!(
            backdrop_masks(9, 3, Some(mixed), |_, _| Color(255, 255, 255)),
            (u32::MAX, 0)
        );
    }

    #[test]
    fn analyze_strip_detects_smooth_dark_pale_midtone_and_busy_textures() {
        let smooth_dark = analyze_strip(64, 12, None, |_, _| Color(18, 28, 42));
        assert!(smooth_dark.use_light_fg);
        assert!(!smooth_dark.busy);
        assert!(!smooth_dark.gradient_visible);

        let smooth_pale = analyze_strip(64, 12, None, |_, _| Color(225, 232, 240));
        assert!(!smooth_pale.use_light_fg);
        assert!(!smooth_pale.busy);
        assert!(!smooth_pale.gradient_visible);

        let smooth_mid = analyze_strip(64, 12, None, |_, _| Color(172, 172, 172));
        assert!(!smooth_mid.use_light_fg);
        assert!(!smooth_mid.busy);
        assert!(smooth_mid.gradient_visible);
        assert_eq!(smooth_mid.gradient_color, Color(255, 255, 255));
        assert_eq!(smooth_mid.gradient_alpha, 115);

        let busy_dark = analyze_strip(64, 12, None, |x, y| {
            if (x + y) % 2 == 0 {
                Color(12, 14, 18)
            } else {
                Color(120, 130, 140)
            }
        });
        assert!(!busy_dark.gradient_visible || busy_dark.gradient_visible);
        assert!(busy_dark.busy);
        assert!(busy_dark.use_light_fg);
        assert!(busy_dark.gradient_visible);
        assert_eq!(busy_dark.gradient_color, Color(0, 0, 0));
        assert_eq!(busy_dark.gradient_alpha, 77);
    }

    #[test]
    fn analyze_strip_enables_scrim_for_smooth_light_dark_split() {
        let split = analyze_strip(64, 12, None, |x, _| {
            if x < 32 {
                Color(196, 174, 159)
            } else {
                Color(24, 58, 96)
            }
        });
        assert!(!split.busy);
        assert!(split.use_light_fg);
        assert!(split.gradient_visible);
        assert_eq!(split.gradient_color, Color(0, 0, 0));
        assert_eq!(split.gradient_alpha, 77);
    }
}
