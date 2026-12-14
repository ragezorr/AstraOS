use std::time::{Duration, Instant};

use astra_ui::Color;
use smithay::{
    backend::renderer::{
        element::{Element, Id},
        utils::CommitCounter,
    },
    desktop::layer_map_for_output,
    output::Output,
    utils::{Logical, Physical, Rectangle},
};

use crate::{
    dock_glass::OutputElement,
    screenshot::ScreenshotRenderer,
    state::{Astra, PANEL_NAMESPACE},
};

const SAMPLE_INTERVAL: Duration = Duration::from_millis(150);

#[derive(Default)]
pub(crate) struct PanelContrast {
    region: Option<(Rectangle<i32, Logical>, f64)>,
    elements: Vec<(Id, CommitCounter, Rectangle<i32, Physical>)>,
    last_sample: Option<Instant>,
    pub(crate) deadline: Option<Instant>,
    backdrop: Option<(u32, u32)>,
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
        let Some((mut region, behind)) = panel else {
            return;
        };
        // Sample only the strip where labels and status symbols are painted.
        let height = region.size.h.min(12);
        region.loc.y += (region.size.h - height) / 2;
        region.size.h = height;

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
            let masks = backdrop_masks(frame.width, frame.height, self.backdrop, |x, y| {
                frame.color_at(x, y)
            });
            self.backdrop = Some(masks);
            state.set_panel_backdrop(masks.0, masks.1);
        }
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
}
