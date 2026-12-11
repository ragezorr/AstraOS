use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, Frame, ImportAll, ImportMem, Offscreen, Renderer,
            damage::OutputDamageTracker,
            element::{
                Element, Id, Kind,
                memory::MemoryRenderBufferRenderElement,
                render_elements,
                surface::WaylandSurfaceRenderElement,
                texture::{TextureBuffer, TextureRenderElement},
                utils::{Relocate, RelocateRenderElement},
            },
            gles::{GlesRenderer, GlesTexProgram, GlesTexture, Uniform, UniformName, UniformType},
            pixman::PixmanRenderer,
        },
    },
    desktop::{layer_map_for_output, space::SpaceRenderElements},
    output::Output,
    utils::{Logical, Physical, Point, Rectangle, Size, Transform},
    wayland::compositor::{RectangleKind, SurfaceAttributes, with_states},
};

use crate::{AppResult, dock::DOCK_NAMESPACE, state::BACKGROUND};

render_elements! {
    pub(crate) SceneElement<R, E> where R: ImportAll + ImportMem;
    Lock=WaylandSurfaceRenderElement<R>,
    Space=SpaceRenderElements<R, E>,
    Memory=MemoryRenderBufferRenderElement<R>,
    DockGlass=TextureRenderElement<R::TextureId>,
}

pub(crate) type OutputElement<R> = SceneElement<R, WaylandSurfaceRenderElement<R>>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DockGlassSpec {
    pub(crate) intensity: u8,
    pub(crate) corner_radius: u16,
    /// 0 = floating, 1 = bottom docked, 2 = left docked, 3 = right docked
    pub(crate) edge: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OverlayGlassSpec {
    pub(crate) namespace: String,
    masks: Vec<(Rectangle<i32, Logical>, u16)>,
    tone: i8,
    pub(crate) intensity: u8,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OverlayGlassCmd {
    Off(Option<String>),
    Set(OverlayGlassSpec),
}

/// Parses the payload after `overlay-glass `.
/// A single surface uses `namespace x y w h r intensity`. A group uses
/// `namespace light|dark x y w h r ...` with a fully frosted backdrop.
pub(crate) fn parse_overlay_glass_cmd(value: &str) -> Option<OverlayGlassCmd> {
    if value == "off" {
        return Some(OverlayGlassCmd::Off(None));
    }
    if let Some(ns) = value.strip_prefix("off ") {
        let ns = ns.trim();
        if !ns.is_empty() && !ns.contains(char::is_whitespace) {
            return Some(OverlayGlassCmd::Off(Some(ns.to_owned())));
        }
        return None;
    }
    let mut parts = value.split_whitespace().peekable();
    let namespace = parts.next()?;
    let tone = match *parts.peek()? {
        "dark" => -1,
        "light" => 1,
        _ => 0,
    };
    if tone != 0 {
        parts.next();
    }
    // Bound the work for malformed requests on the private control socket.
    const MAX_MASKS: usize = 68;
    let mut masks = Vec::new();
    loop {
        let x = parts.next()?.parse::<i32>().ok()?;
        let y = parts.next()?.parse::<i32>().ok()?;
        let w = parts.next()?.parse::<i32>().ok()?;
        let h = parts.next()?.parse::<i32>().ok()?;
        let radius = parts.next()?.parse::<u16>().ok()?;
        if w < 24
            || h < 24
            || masks.len() >= MAX_MASKS
            || x < 0
            || y < 0
            || x.checked_add(w)? > 32768
            || y.checked_add(h)? > 32768
        {
            return None;
        }
        let rect = Rectangle::new((x, y).into(), (w, h).into());
        if masks.iter().any(|&(other, _)| rect.overlaps(other)) {
            return None;
        }
        masks.push((rect, radius));
        if tone == 0 || parts.peek().is_none() {
            break;
        }
    }
    let intensity = if tone == 0 {
        parts.next()?.parse::<u8>().ok().filter(|v| *v <= 100)?
    } else {
        100
    };
    if parts.next().is_some() {
        return None;
    }
    Some(OverlayGlassCmd::Set(OverlayGlassSpec {
        namespace: namespace.to_owned(),
        masks,
        tone,
        intensity,
    }))
}

pub(crate) trait DockGlassRenderer: ImportAll + ImportMem + Sized {
    type Glass: Default;

    fn dock_backdrop(
        &mut self,
        glass: &mut Self::Glass,
        region: GlassRegion,
        behind: &[OutputElement<Self>],
        spec: DockGlassSpec,
    ) -> Option<TextureRenderElement<Self::TextureId>>
    where
        Self::TextureId: 'static;
}

#[derive(Clone, PartialEq)]
pub(crate) struct GlassRegion {
    masks: Vec<(Rectangle<i32, Physical>, u16)>,
    tone: i8,
    body: Rectangle<i32, Physical>,
    logical_size: Size<i32, Logical>,
    capture: Rectangle<i32, Physical>,
    scale: f64,
}

pub(crate) fn insert_backdrop<R: DockGlassRenderer>(
    renderer: &mut R,
    glass: &mut R::Glass,
    output: &Output,
    elements: &mut Vec<OutputElement<R>>,
    spec: Option<DockGlassSpec>,
) where
    R::TextureId: 'static,
{
    let Some(spec) = spec else {
        *glass = R::Glass::default();
        return;
    };
    let Some((dock, region)) = dock_region(output) else {
        *glass = R::Glass::default();
        return;
    };
    let Some(index) = elements.iter().position(|element| element.id() == &dock) else {
        return;
    };
    let behind = index + 1;
    if let Some(element) = renderer.dock_backdrop(glass, region, &elements[behind..], spec) {
        elements.insert(behind, OutputElement::DockGlass(element));
    }
}

pub(crate) fn insert_overlay_backdrop<R: DockGlassRenderer>(
    renderer: &mut R,
    glass: &mut R::Glass,
    output: &Output,
    elements: &mut Vec<OutputElement<R>>,
    spec: Option<&OverlayGlassSpec>,
) where
    R::TextureId: 'static,
{
    let Some(spec) = spec else {
        *glass = R::Glass::default();
        return;
    };
    let Some((surface_id, region)) = overlay_region(output, spec) else {
        *glass = R::Glass::default();
        return;
    };
    let Some(index) = elements
        .iter()
        .position(|element| element.id() == &surface_id)
    else {
        return;
    };
    let behind = index + 1;
    let dock_spec = DockGlassSpec {
        intensity: spec.intensity,
        corner_radius: 0,
        edge: 0,
    };
    if let Some(element) = renderer.dock_backdrop(glass, region, &elements[behind..], dock_spec) {
        elements.insert(behind, OutputElement::DockGlass(element));
    }
}

fn overlay_region(output: &Output, spec: &OverlayGlassSpec) -> Option<(Id, GlassRegion)> {
    let map = layer_map_for_output(output);
    let layer = map
        .layers()
        .find(|l| l.namespace() == spec.namespace.as_str())?;
    let geometry = map.layer_geometry(layer)?;
    let scale = output.current_scale().fractional_scale();
    let mut masks = Vec::with_capacity(spec.masks.len());
    let mut rect = spec.masks.first()?.0;
    for &(mut mask, radius) in &spec.masks {
        if !Rectangle::from_size(geometry.size).contains_rect(mask) {
            return None;
        }
        rect = rect.merge(mask);
        mask.loc += geometry.loc;
        masks.push((mask.to_physical_precise_round(scale), radius));
    }
    let body = masks.iter().map(|(r, _)| *r).reduce(Rectangle::merge)?;
    let screen = Rectangle::from_size(
        output
            .current_transform()
            .transform_size(output.current_mode()?.size),
    );
    let padding = (20.0 * scale).ceil() as i32;
    let capture = Rectangle::new(
        body.loc - Point::from((padding, padding)),
        body.size + Size::from((padding * 2, padding * 2)),
    )
    .intersection(screen)?;
    Some((
        Id::from_wayland_resource(layer.wl_surface()),
        GlassRegion {
            masks,
            tone: spec.tone,
            body,
            logical_size: rect.size,
            capture,
            scale,
        },
    ))
}

fn dock_region(output: &Output) -> Option<(Id, GlassRegion)> {
    let map = layer_map_for_output(output);
    let dock = map
        .layers()
        .find(|layer| layer.namespace() == DOCK_NAMESPACE)?;
    let geometry = map.layer_geometry(dock)?;
    // The Dock's sole input rectangle is the glass body. Its larger surface also
    // holds transparent space and the tooltip, which stay outside the backdrop.
    let mut rect = with_states(dock.wl_surface(), |states| {
        let mut cache = states.cached_state.get::<SurfaceAttributes>();
        let region = cache.current().input_region.as_ref()?;
        match region.rects.as_slice() {
            [(RectangleKind::Add, body)]
                if body.size.w >= 24
                    && body.size.h >= 24
                    && body.size.w <= geometry.size.w.min(1600)
                    && body.size.h <= geometry.size.h.min(1600) =>
            {
                let available = geometry.size - body.size;
                (body.loc.x >= 0
                    && body.loc.y >= 0
                    && body.loc.x <= available.w
                    && body.loc.y <= available.h)
                    .then_some(*body)
            }
            _ => None,
        }
    })?;
    rect.loc += geometry.loc;
    let scale = output.current_scale().fractional_scale();
    let body = rect.to_physical_precise_round(scale);
    let screen = Rectangle::from_size(
        output
            .current_transform()
            .transform_size(output.current_mode()?.size),
    );
    let padding = (20.0 * scale).ceil() as i32;
    let capture = Rectangle::new(
        body.loc - Point::from((padding, padding)),
        body.size + Size::from((padding * 2, padding * 2)),
    )
    .intersection(screen)?;
    Some((
        Id::from_wayland_resource(dock.wl_surface()),
        GlassRegion {
            masks: Vec::new(),
            tone: 0,
            body,
            logical_size: rect.size,
            capture,
            scale,
        },
    ))
}

impl DockGlassRenderer for PixmanRenderer {
    type Glass = ();

    fn dock_backdrop(
        &mut self,
        _: &mut Self::Glass,
        _: GlassRegion,
        _: &[OutputElement<Self>],
        _: DockGlassSpec,
    ) -> Option<TextureRenderElement<Self::TextureId>> {
        None
    }
}

#[derive(Default)]
pub(crate) struct GlassCache {
    shader_h: Option<GlesTexProgram>,
    shader: Option<GlesTexProgram>,
    patch: Option<Patch>,
    failed: bool,
}

struct Patch {
    region: GlassRegion,
    source: GlesTexture,
    blur_h: GlesTexture,
    filtered: GlesTexture,
    tracker: OutputDamageTracker,
    spec: DockGlassSpec,
    ready: Option<TextureBuffer<GlesTexture>>,
}

impl DockGlassRenderer for GlesRenderer {
    type Glass = GlassCache;

    fn dock_backdrop(
        &mut self,
        glass: &mut GlassCache,
        region: GlassRegion,
        behind: &[OutputElement<Self>],
        spec: DockGlassSpec,
    ) -> Option<TextureRenderElement<Self::TextureId>> {
        if glass.failed {
            return None;
        }
        match glass.render(self, region, behind, spec) {
            Ok(element) => Some(element),
            Err(error) => {
                eprintln!("AstraOS Dock backdrop: {error}");
                glass.failed = true;
                glass.patch = None;
                None
            }
        }
    }
}

impl GlassCache {
    fn render(
        &mut self,
        renderer: &mut GlesRenderer,
        region: GlassRegion,
        behind: &[OutputElement<GlesRenderer>],
        spec: DockGlassSpec,
    ) -> AppResult<TextureRenderElement<GlesTexture>> {
        let Self {
            shader_h,
            shader,
            patch,
            ..
        } = self;
        let shader_h = match shader_h {
            Some(shader) => shader,
            None => shader_h.insert(renderer.compile_custom_texture_shader(
                include_str!("dock_glass_blur_h.glsl"),
                &[
                    UniformName::new("capture_size", UniformType::_2f),
                    UniformName::new("output_scale", UniformType::_1f),
                    UniformName::new("intensity", UniformType::_1f),
                ],
            )?),
        };
        let shader = match shader {
            Some(shader) => shader,
            None => shader.insert(renderer.compile_custom_texture_shader(
                include_str!("dock_glass.glsl"),
                &[
                    UniformName::new("capture_size", UniformType::_2f),
                    UniformName::new("body_origin", UniformType::_2f),
                    UniformName::new("body_size", UniformType::_2f),
                    UniformName::new("output_scale", UniformType::_1f),
                    UniformName::new("intensity", UniformType::_1f),
                    UniformName::new("corner_radius", UniformType::_1f),
                    UniformName::new("dock_edge", UniformType::_1f),
                    UniformName::new("backdrop_tone", UniformType::_1f),
                ],
            )?),
        };
        let patch = match patch {
            Some(patch) if patch.region == region => patch,
            other => {
                let capture_buf_size = region
                    .capture
                    .size
                    .to_logical(1)
                    .to_buffer(1, Transform::Normal);
                other.insert(Patch {
                    region: region.clone(),
                    source: renderer.create_buffer(Fourcc::Argb8888, capture_buf_size)?,
                    blur_h: renderer.create_buffer(Fourcc::Argb8888, capture_buf_size)?,
                    filtered: renderer.create_buffer(
                        Fourcc::Argb8888,
                        region
                            .body
                            .size
                            .to_logical(1)
                            .to_buffer(1, Transform::Normal),
                    )?,
                    tracker: OutputDamageTracker::new(
                        region.capture.size,
                        region.scale,
                        Transform::Normal,
                    ),
                    spec,
                    ready: None,
                })
            }
        };
        let shifted: Vec<_> = behind
            .iter()
            .filter(|element| {
                element
                    .geometry(region.scale.into())
                    .overlaps(region.capture)
            })
            .map(|element| {
                let loc = region.capture.loc;
                RelocateRenderElement::from_element(
                    element,
                    Point::from((-loc.x, -loc.y)),
                    Relocate::Relative,
                )
            })
            .collect();
        let changed =
            patch.ready.is_none() || patch.tracker.damage_output(1, &shifted)?.0.is_some();
        if changed {
            let mut target = renderer.bind(&mut patch.source)?;
            patch
                .tracker
                .render_output(renderer, &mut target, 0, &shifted, BACKGROUND)?;
        }
        if changed || patch.spec != spec || patch.ready.is_none() {
            patch.spec = spec;
            let capture_rect = Rectangle::from_size(region.capture.size);
            let capture_source = capture_rect.to_f64().to_logical(1.0).to_buffer(
                1.0,
                Transform::Normal,
                &region.capture.size.to_f64().to_logical(1.0),
            );
            {
                let mut target = renderer.bind(&mut patch.blur_h)?;
                let mut frame =
                    renderer.render(&mut target, region.capture.size, Transform::Normal)?;
                frame.clear([0.0; 4].into(), &[capture_rect])?;
                frame.render_texture_from_to(
                    &patch.source,
                    capture_source,
                    capture_rect,
                    &[capture_rect],
                    &[],
                    Transform::Normal,
                    1.0,
                    Some(shader_h),
                    &[
                        Uniform::new(
                            "capture_size",
                            (region.capture.size.w as f32, region.capture.size.h as f32),
                        ),
                        Uniform::new("output_scale", region.scale as f32),
                        Uniform::new("intensity", f32::from(spec.intensity) / 100.0),
                    ],
                )?;
                let _ = frame.finish()?;
            }
            let mut target = renderer.bind(&mut patch.filtered)?;
            let mut frame = renderer.render(&mut target, region.body.size, Transform::Normal)?;
            frame.clear([0.0; 4].into(), &[Rectangle::from_size(region.body.size)])?;
            // Share one horizontal pass and one cached texture. Draw the vertical
            // pass only inside the masks, leaving the cleared gaps transparent.
            let dock = [(region.body, spec.corner_radius)];
            let masks = if region.masks.is_empty() {
                &dock[..]
            } else {
                &region.masks
            };
            for &(body, radius) in masks {
                let origin = body.loc - region.capture.loc;
                let destination = Rectangle::new(body.loc - region.body.loc, body.size);
                let source = Rectangle::new(origin, body.size)
                    .to_f64()
                    .to_logical(1.0)
                    .to_buffer(
                        1.0,
                        Transform::Normal,
                        &region.capture.size.to_f64().to_logical(1.0),
                    );
                frame.render_texture_from_to(
                    &patch.blur_h,
                    source,
                    destination,
                    &[Rectangle::from_size(body.size)],
                    &[],
                    Transform::Normal,
                    1.0,
                    Some(shader),
                    &[
                        Uniform::new(
                            "capture_size",
                            (region.capture.size.w as f32, region.capture.size.h as f32),
                        ),
                        Uniform::new("body_origin", (origin.x as f32, origin.y as f32)),
                        Uniform::new("body_size", (body.size.w as f32, body.size.h as f32)),
                        Uniform::new("output_scale", region.scale as f32),
                        Uniform::new("intensity", f32::from(spec.intensity) / 100.0),
                        Uniform::new("corner_radius", f32::from(radius)),
                        Uniform::new("dock_edge", f32::from(spec.edge)),
                        Uniform::new("backdrop_tone", f32::from(region.tone)),
                    ],
                )?;
            }
            let _ = frame.finish()?;
            drop(target);
            patch.ready = Some(TextureBuffer::from_texture(
                renderer,
                patch.filtered.clone(),
                1,
                Transform::Normal,
                None,
            ));
        }
        Ok(TextureRenderElement::from_texture_buffer(
            region.body.loc.to_f64(),
            patch.ready.as_ref().expect("filtered Dock backdrop"),
            None,
            None,
            Some(region.logical_size),
            Kind::Unspecified,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_overlay_glass_commands_and_rejects_invalid_inputs() {
        assert_eq!(
            parse_overlay_glass_cmd("off"),
            Some(OverlayGlassCmd::Off(None))
        );
        assert_eq!(
            parse_overlay_glass_cmd("off astra-system-menu"),
            Some(OverlayGlassCmd::Off(Some("astra-system-menu".into())))
        );
        assert_eq!(parse_overlay_glass_cmd("off "), None);
        assert_eq!(parse_overlay_glass_cmd("off a b"), None);
        assert_eq!(
            parse_overlay_glass_cmd("astra-system-menu 8 35 199 258 14 100"),
            Some(OverlayGlassCmd::Set(OverlayGlassSpec {
                namespace: "astra-system-menu".into(),
                masks: vec![(Rectangle::new((8, 35).into(), (199, 258).into()), 14)],
                tone: 0,
                intensity: 100,
            }))
        );
        assert_eq!(
            parse_overlay_glass_cmd("astra-system-menu 8 35 199 258 14 101"),
            None
        );
        assert_eq!(
            parse_overlay_glass_cmd("astra-system-menu 8 35 10 258 14 100"),
            None
        );
        assert_eq!(parse_overlay_glass_cmd("astra-system-menu 8 35"), None);
    }

    #[test]
    fn grouped_backdrop_preserves_gaps_and_rejects_partial_or_overlapping_masks() {
        let Some(OverlayGlassCmd::Set(spec)) =
            parse_overlay_glass_cmd("center dark 12 40 356 36 18 12 84 356 88 18")
        else {
            panic!("group rejected");
        };
        assert_eq!(spec.tone, -1);
        assert_eq!(spec.intensity, 100);
        assert_eq!(spec.masks.len(), 2);
        assert_eq!(
            spec.masks[1].0.loc.y - spec.masks[0].0.size.h - spec.masks[0].0.loc.y,
            8
        );
        for invalid in [
            "center light 12 40 356 36 18 12 84",
            "center dark 12 40 356 36 18 12 68 356 88 18",
            "center light 2147483647 0 356 88 18",
            "center dark",
        ] {
            assert_eq!(parse_overlay_glass_cmd(invalid), None);
        }
    }

    #[test]
    fn two_pass_gaussian_shaders_stay_synchronized() {
        let horiz = include_str!("dock_glass_blur_h.glsl");
        let vert = include_str!("dock_glass.glsl");
        for src in [horiz, vert] {
            assert!(src.contains("#version 100"));
            assert!(src.contains("for (int i = 1; i <= 12; i++)"));
            assert!(src.contains("mix(mix(0.8, 1.4, min(2.0 * intensity, 1.0)), 8.0, frosted)"));
        }
        assert!(vert.contains("blur_vertical("));
    }
}
