use std::{io::Write, os::unix::net::UnixStream, path::PathBuf};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            element::{
                Element, Id,
                utils::{Relocate, RelocateRenderElement},
            },
            gles::{GlesRenderer, GlesTexture},
            pixman::PixmanRenderer,
        },
    },
    desktop::layer_map_for_output,
    output::Output,
    reexports::pixman::Image as PixmanImage,
    utils::{Logical, Physical, Point, Rectangle, Transform},
};

use crate::{
    AppResult, dock_glass::OutputElement, rounded_window::RoundedWindowRenderer, state::BACKGROUND,
};

pub(crate) const SCREENSHOT_NAMESPACE: &str = "astra-screenshot";
pub(crate) const SCREENSHOT_PREVIEW_NAMESPACE: &str = "astra-screenshot-preview";

pub struct PendingScreenshot {
    pub rect: Option<Rectangle<i32, Logical>>,
    pub path: PathBuf,
    pub reply: UnixStream,
}

pub(crate) struct CapturedFrame {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pixels: Vec<u8>,
    is_rgba: bool,
}

impl CapturedFrame {
    pub(crate) fn color_at(&self, x: u32, y: u32) -> astra_ui::Color {
        let index = ((y as usize * self.width as usize) + x as usize) * 4;
        let first = self.pixels[index];
        let green = self.pixels[index + 1];
        let third = self.pixels[index + 2];
        if self.is_rgba {
            astra_ui::Color(first, green, third)
        } else {
            astra_ui::Color(third, green, first)
        }
    }
}

pub(crate) trait ScreenshotRenderer: RoundedWindowRenderer {
    fn capture_scene(
        &mut self,
        output: &Output,
        elements: &[OutputElement<Self>],
        rect: Option<Rectangle<i32, Logical>>,
    ) -> AppResult<CapturedFrame>
    where
        Self::TextureId: 'static;
}

fn capture_offscreen<R, B>(
    renderer: &mut R,
    output: &Output,
    elements: &[OutputElement<R>],
    rect: Option<Rectangle<i32, Logical>>,
    fourcc: Fourcc,
    is_rgba: bool,
) -> AppResult<CapturedFrame>
where
    R: Offscreen<B> + Bind<B> + ExportMem + RoundedWindowRenderer,
    R::TextureId: 'static,
    R::Error: 'static,
{
    let mode = output
        .current_mode()
        .ok_or_else(|| std::io::Error::other("no active output mode"))?;
    let scale = output.current_scale().fractional_scale();
    let full_phys: Rectangle<i32, Physical> =
        Rectangle::from_size(output.current_transform().transform_size(mode.size));
    let capture_phys = match rect {
        Some(logical) => logical
            .to_physical_precise_round(scale)
            .intersection(full_phys)
            .unwrap_or(full_phys),
        None => full_phys,
    };
    if capture_phys.size.w <= 0 || capture_phys.size.h <= 0 {
        return Err("empty capture region".into());
    }

    // Exclude the screenshot overlay / preview surfaces themselves so the
    // captured image never contains the selection scrim or HUD toolbar.
    let map = layer_map_for_output(output);
    let excluded: Vec<Id> = map
        .layers()
        .filter(|layer| {
            matches!(
                layer.namespace(),
                SCREENSHOT_NAMESPACE | SCREENSHOT_PREVIEW_NAMESPACE
            )
        })
        .map(|layer| Id::from_wayland_resource(layer.wl_surface()))
        .collect();
    drop(map);

    let shifted: Vec<_> = elements
        .iter()
        .filter(|element| !excluded.contains(element.id()))
        .filter(|element| element.geometry(scale.into()).overlaps(capture_phys))
        .map(|element| {
            RelocateRenderElement::from_element(
                element,
                Point::from((-capture_phys.loc.x, -capture_phys.loc.y)),
                Relocate::Relative,
            )
        })
        .collect();

    let buf_size = capture_phys
        .size
        .to_logical(1)
        .to_buffer(1, Transform::Normal);
    let mut offscreen = renderer.create_buffer(fourcc, buf_size)?;
    let mut tracker = OutputDamageTracker::new(capture_phys.size, scale, Transform::Normal);
    let mut target = renderer.bind(&mut offscreen)?;
    tracker.render_output(renderer, &mut target, 0, &shifted, BACKGROUND)?;
    let mapping = renderer.copy_framebuffer(&target, Rectangle::from_size(buf_size), fourcc)?;
    let pixels = renderer.map_texture(&mapping)?.to_vec();
    let width = capture_phys.size.w as u32;
    let height = capture_phys.size.h as u32;
    Ok(CapturedFrame {
        width,
        height,
        pixels,
        is_rgba,
    })
}

impl ScreenshotRenderer for GlesRenderer {
    fn capture_scene(
        &mut self,
        output: &Output,
        elements: &[OutputElement<Self>],
        rect: Option<Rectangle<i32, Logical>>,
    ) -> AppResult<CapturedFrame> {
        capture_offscreen::<GlesRenderer, GlesTexture>(
            self,
            output,
            elements,
            rect,
            Fourcc::Abgr8888,
            true,
        )
    }
}

impl ScreenshotRenderer for PixmanRenderer {
    fn capture_scene(
        &mut self,
        output: &Output,
        elements: &[OutputElement<Self>],
        rect: Option<Rectangle<i32, Logical>>,
    ) -> AppResult<CapturedFrame> {
        capture_offscreen::<PixmanRenderer, PixmanImage<'static, 'static>>(
            self,
            output,
            elements,
            rect,
            Fourcc::Argb8888,
            false,
        )
    }
}

pub(crate) fn fulfill_pending_screenshot<R: ScreenshotRenderer>(
    renderer: &mut R,
    output: &Output,
    scene_elements: &[OutputElement<R>],
    pending: Option<PendingScreenshot>,
) where
    R::TextureId: 'static,
{
    let Some(mut req) = pending else {
        return;
    };
    match renderer.capture_scene(output, scene_elements, req.rect) {
        Ok(frame) => {
            std::thread::spawn(move || {
                let _ = req.reply.set_nonblocking(false);
                let _ = req
                    .reply
                    .set_write_timeout(Some(std::time::Duration::from_millis(500)));
                let save_res = if frame.is_rgba {
                    astra_ui::save_png_rgba(&req.path, frame.width, frame.height, &frame.pixels)
                } else {
                    astra_ui::save_png_bgra(&req.path, frame.width, frame.height, &frame.pixels)
                };
                match save_res {
                    Ok(()) => {
                        let _ = writeln!(req.reply, "ok {} {}", frame.width, frame.height);
                    }
                    Err(err) => {
                        eprintln!("AstraOS screenshot save failed: {err}");
                        let _ = writeln!(req.reply, "err {err}");
                    }
                }
            });
        }
        Err(err) => {
            eprintln!("AstraOS screenshot capture failed: {err}");
            let _ = writeln!(req.reply, "err {err}");
        }
    }
}

pub(crate) fn parse_capture_frame_cmd(
    value: &str,
) -> Option<(Option<Rectangle<i32, Logical>>, PathBuf)> {
    // Format: "full\t/path/to/file.png" or "x y w h\t/path/to/file.png"
    let (region, path_str) = value.split_once('\t')?;
    let path_str = path_str.trim();
    if path_str.is_empty() {
        return None;
    }
    let path = PathBuf::from(path_str);
    if !path.is_absolute() {
        return None;
    }
    let region = region.trim();
    if region == "full" {
        return Some((None, path));
    }
    let mut parts = region.split_whitespace();
    let x = parts.next()?.parse::<i32>().ok()?;
    let y = parts.next()?.parse::<i32>().ok()?;
    let w = parts.next()?.parse::<i32>().ok()?;
    let h = parts.next()?.parse::<i32>().ok()?;
    if parts.next().is_some() || w <= 0 || h <= 0 || x < 0 || y < 0 {
        return None;
    }
    Some((Some(Rectangle::new((x, y).into(), (w, h).into())), path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_capture_frame_commands_and_rejects_relative_or_empty_rects() {
        assert_eq!(
            parse_capture_frame_cmd("full\t/tmp/shot.png"),
            Some((None, PathBuf::from("/tmp/shot.png")))
        );
        assert_eq!(
            parse_capture_frame_cmd("10 20 300 200\t/home/user/Pictures/a b.png"),
            Some((
                Some(Rectangle::new((10, 20).into(), (300, 200).into())),
                PathBuf::from("/home/user/Pictures/a b.png"),
            ))
        );
        assert_eq!(parse_capture_frame_cmd("full\trelative.png"), None);
        assert_eq!(parse_capture_frame_cmd("0 0 0 100\t/tmp/a.png"), None);
        assert_eq!(parse_capture_frame_cmd("-5 0 100 100\t/tmp/a.png"), None);
    }
}
