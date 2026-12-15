use astra_ui::{Color, DOCK_RIM_STRENGTH, menu_glass_tint};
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

use crate::{
    AppResult,
    dock::DOCK_NAMESPACE,
    rounded_window::RoundedWindowRenderer,
    state::{BACKGROUND, PANEL_NAMESPACE},
};

render_elements! {
    pub(crate) SceneElement<R, E> where R: ImportAll + ImportMem;
    Lock=WaylandSurfaceRenderElement<R>,
    Space=SpaceRenderElements<R, E>,
    Memory=MemoryRenderBufferRenderElement<R>,
    DockGlass=TextureRenderElement<R::TextureId>,
}

pub(crate) type OutputElement<R> = SceneElement<R, <R as RoundedWindowRenderer>::WindowSurface>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DockGlassSpec {
    pub(crate) intensity: u8,
    pub(crate) corner_radius: u16,
    /// 0 = floating, 1 = bottom docked, 2 = left docked, 3 = right docked
    pub(crate) edge: u8,
    pub(crate) dark: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct BubbleArrowSpec {
    /// 1 = bottom, 2 = left, 3 = right
    pub(crate) edge: u8,
    /// Position along the arrow edge relative to the body origin (logical px).
    pub(crate) pos: i32,
    pub(crate) width: u16,
    pub(crate) length: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct OverlayGlassSpec {
    pub(crate) namespace: String,
    masks: Vec<(Rectangle<i32, Logical>, u16)>,
    tone: i8,
    pub(crate) intensity: u8,
    pub(crate) popup: bool,
    pub(crate) dark: bool,
    pub(crate) arrow: Option<BubbleArrowSpec>,
}

/// Perceptual tint ramp LUT matching smooth glass progression from clear to frosted.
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

#[derive(Clone, Copy, Debug)]
struct GlassMaterial {
    blur_sigma: f32,
    bevel: f32,
    depth: f32,
    eta: f32,
    profile: f32,
    displacement: f32,
    chroma: f32,
    saturation: f32,
    rim: (f32, f32),
    tint: (f32, f32, f32, f32),
}

fn dock_material(spec: DockGlassSpec, tray_thickness: i32) -> GlassMaterial {
    let amount = glass_amount(spec.intensity);
    let blend = |c, m, t| glass_blend(amount, c, m, t);
    let bevel = (tray_thickness as f32 * 0.17).clamp(4.0, 14.0);
    let alpha = if spec.dark {
        blend(0.12, 0.29, 0.50)
    } else {
        blend(0.16, 0.25, 0.53)
    };
    let val = if alpha > 0.0 {
        if spec.dark {
            blend(0.046, 0.110, 0.190) / alpha
        } else {
            blend(0.060, 0.150, 0.530) / alpha
        }
    } else {
        0.0
    };
    GlassMaterial {
        blur_sigma: blend(0.6, 1.0, 8.0),
        bevel,
        depth: bevel * 0.85,
        eta: 1.0 / 1.7,
        profile: 2.5,
        displacement: bevel * blend(2.4, 1.8, 0.0),
        chroma: 0.0,
        saturation: blend(1.4, 1.3, 1.0),
        rim: DOCK_RIM_STRENGTH,
        tint: (val, val, val, alpha),
    }
}

fn popup_material(dark: bool) -> GlassMaterial {
    let (Color(r, g, b), alpha) = menu_glass_tint(dark);
    let normalized = |value| f32::from(value) / 255.0;
    GlassMaterial {
        blur_sigma: 6.0,
        bevel: 14.0,
        depth: 16.0,
        eta: 1.0 / 1.7,
        profile: 2.5,
        displacement: 20.0,
        chroma: 0.03,
        saturation: 1.2,
        rim: (1.0, 1.0),
        tint: (
            normalized(r),
            normalized(g),
            normalized(b),
            normalized(alpha),
        ),
    }
}

fn overlay_card_material(intensity: u8) -> GlassMaterial {
    let amount = glass_amount(intensity);
    let blend = |c, m, t| glass_blend(amount, c, m, t);
    GlassMaterial {
        blur_sigma: blend(0.8, 1.4, 8.0),
        bevel: 14.0,
        depth: 16.0,
        eta: 1.0 / 1.7,
        profile: 2.5,
        displacement: blend(36.0, 36.0, 0.0),
        chroma: 0.0,
        saturation: blend(1.3, 1.22, 1.08),
        rim: (0.0, 0.0),
        tint: (0.0, 0.0, 0.0, 0.0),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum OverlayGlassCmd {
    Off(Option<String>),
    Set(OverlayGlassSpec),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum PanelGlassCmd {
    Off,
    Bar(OverlayGlassSpec),
    Plate(OverlayGlassSpec),
}

pub(crate) fn parse_panel_glass_cmd(value: &str) -> Option<PanelGlassCmd> {
    let mut parts = value.split_whitespace();
    match parts.next()? {
        "off" => {
            if parts.next().is_some() {
                return None;
            }
            Some(PanelGlassCmd::Off)
        }
        "bar" => {
            let dark = match parts.next()? {
                "dark" => true,
                "light" => false,
                _ => return None,
            };
            let w = parts.next()?.parse::<i32>().ok()?;
            let h = parts.next()?.parse::<i32>().ok()?;
            let intensity = parts.next()?.parse::<u8>().ok()?;
            if parts.next().is_some() || w < 16 || h < 16 || w > 32768 || h > 512 || intensity > 100
            {
                return None;
            }
            Some(PanelGlassCmd::Bar(OverlayGlassSpec {
                namespace: PANEL_NAMESPACE.to_owned(),
                masks: vec![(Rectangle::new((0, 0).into(), (w, h).into()), 0)],
                tone: 0,
                intensity,
                popup: true,
                dark,
                arrow: None,
            }))
        }
        "plate" => {
            let dark = match parts.next()? {
                "dark" => true,
                "light" => false,
                _ => return None,
            };
            let x = parts.next()?.parse::<i32>().ok()?;
            let y = parts.next()?.parse::<i32>().ok()?;
            let w = parts.next()?.parse::<i32>().ok()?;
            let h = parts.next()?.parse::<i32>().ok()?;
            let radius = parts.next()?.parse::<u16>().ok()?;
            let intensity = parts.next()?.parse::<u8>().ok()?;
            if parts.next().is_some()
                || x < 0
                || y < 0
                || w < 16
                || h < 16
                || x.checked_add(w)? > 32768
                || y.checked_add(h)? > 512
                || intensity > 100
            {
                return None;
            }
            Some(PanelGlassCmd::Plate(OverlayGlassSpec {
                namespace: PANEL_NAMESPACE.to_owned(),
                masks: vec![(Rectangle::new((x, y).into(), (w, h).into()), radius)],
                tone: 0,
                intensity,
                popup: true,
                dark,
                arrow: None,
            }))
        }
        _ => None,
    }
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
    if *parts.peek()? == "cards" {
        parts.next();
        let dark = match parts.next()? {
            "dark" => true,
            "light" => false,
            _ => return None,
        };
        const MAX_MASKS: usize = 68;
        let mut masks = Vec::new();
        loop {
            let x = parts.next()?.parse::<i32>().ok()?;
            let y = parts.next()?.parse::<i32>().ok()?;
            let w = parts.next()?.parse::<i32>().ok()?;
            let h = parts.next()?.parse::<i32>().ok()?;
            let radius = parts.next()?.parse::<u16>().ok()?;
            if w < 20
                || h < 20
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
            if parts.peek().is_none() {
                break;
            }
        }
        return Some(OverlayGlassCmd::Set(OverlayGlassSpec {
            namespace: namespace.to_owned(),
            masks,
            tone: 0,
            intensity: 50,
            popup: true,
            dark,
            arrow: None,
        }));
    }
    if *parts.peek()? == "popup" {
        parts.next();
        let dark = match parts.next()? {
            "dark" => true,
            "light" => false,
            _ => return None,
        };
        let x = parts.next()?.parse::<i32>().ok()?;
        let y = parts.next()?.parse::<i32>().ok()?;
        let w = parts.next()?.parse::<i32>().ok()?;
        let h = parts.next()?.parse::<i32>().ok()?;
        let radius = parts.next()?.parse::<u16>().ok()?;
        if w < 24
            || h < 24
            || x < 0
            || y < 0
            || x.checked_add(w)? > 32768
            || y.checked_add(h)? > 32768
        {
            return None;
        }
        let arrow = if let Some(edge_str) = parts.next() {
            let edge = match edge_str {
                "bottom" => 1,
                "left" => 2,
                "right" => 3,
                "none" => 0,
                _ => return None,
            };
            if edge > 0 {
                let pos = parts.next()?.parse::<i32>().ok()?;
                let width = parts.next()?.parse::<u16>().ok()?;
                let length = parts.next()?.parse::<u16>().ok()?;
                Some(BubbleArrowSpec {
                    edge,
                    pos,
                    width,
                    length,
                })
            } else {
                None
            }
        } else {
            None
        };
        if parts.next().is_some() {
            return None;
        }
        return Some(OverlayGlassCmd::Set(OverlayGlassSpec {
            namespace: namespace.to_owned(),
            masks: vec![(Rectangle::new((x, y).into(), (w, h).into()), radius)],
            tone: 0,
            intensity: 50,
            popup: true,
            dark,
            arrow,
        }));
    }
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
        popup: false,
        dark: tone < 0,
        arrow: None,
    }))
}

pub(crate) trait DockGlassRenderer: RoundedWindowRenderer {
    type Glass: Default;

    fn clear_patch(_glass: &mut Self::Glass) {}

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
    popup: bool,
    arrow: Option<BubbleArrowSpec>,
    body: Rectangle<i32, Physical>,
    output_body: Rectangle<i32, Physical>,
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
        R::clear_patch(glass);
        return;
    };
    let Some((dock, region)) = dock_region(output) else {
        R::clear_patch(glass);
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
        R::clear_patch(glass);
        return;
    };
    let Some((surface_id, region)) = overlay_region(output, spec) else {
        R::clear_patch(glass);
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
        dark: spec.dark,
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
    let surface_rect = Rectangle::from_size(geometry.size);
    let mut masks = Vec::with_capacity(spec.masks.len());
    let mut rect: Option<Rectangle<i32, Logical>> = None;
    for &(mask, radius) in &spec.masks {
        let Some(mut clipped) = surface_rect.intersection(mask) else {
            continue;
        };
        if clipped.size.w < 4 || clipped.size.h < 4 {
            continue;
        }
        rect = Some(match rect {
            Some(acc) => acc.merge(clipped),
            None => clipped,
        });
        clipped.loc += geometry.loc;
        masks.push((clipped.to_physical_precise_round(scale), radius));
    }
    let rect = rect?;
    let body = masks.iter().map(|(r, _)| *r).reduce(Rectangle::merge)?;
    let arrow_pad_l = spec
        .arrow
        .filter(|a| a.edge == 2)
        .map_or(0, |a| i32::from(a.length));
    let arrow_pad_r = spec
        .arrow
        .filter(|a| a.edge == 3)
        .map_or(0, |a| i32::from(a.length));
    let arrow_pad_b = spec
        .arrow
        .filter(|a| a.edge == 1)
        .map_or(0, |a| i32::from(a.length));
    let output_logical = Rectangle::new(
        (rect.loc.x - arrow_pad_l, rect.loc.y).into(),
        (
            rect.size.w + arrow_pad_l + arrow_pad_r,
            rect.size.h + arrow_pad_b,
        )
            .into(),
    );
    let mut output_abs = output_logical;
    output_abs.loc += geometry.loc;
    let output_body = output_abs.to_physical_precise_round(scale);
    let screen = Rectangle::from_size(
        output
            .current_transform()
            .transform_size(output.current_mode()?.size),
    );
    let padding = (36.0 * scale).ceil() as i32;
    let capture = Rectangle::new(
        output_body.loc - Point::from((padding, padding)),
        output_body.size + Size::from((padding * 2, padding * 2)),
    )
    .intersection(screen)?;
    Some((
        Id::from_wayland_resource(layer.wl_surface()),
        GlassRegion {
            masks,
            tone: spec.tone,
            popup: spec.popup,
            arrow: spec.arrow,
            body,
            output_body,
            logical_size: output_logical.size,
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
    let padding = (36.0 * scale).ceil() as i32;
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
            popup: false,
            arrow: None,
            body,
            output_body: body,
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
    shader_blur: Option<GlesTexProgram>,
    shader: Option<GlesTexProgram>,
    patch: Option<Patch>,
    failed: bool,
}

struct Patch {
    region: GlassRegion,
    source: GlesTexture,
    blur_h: GlesTexture,
    blur_v: GlesTexture,
    filtered: GlesTexture,
    tracker: OutputDamageTracker,
    spec: DockGlassSpec,
    ready: Option<TextureBuffer<GlesTexture>>,
}

impl DockGlassRenderer for GlesRenderer {
    type Glass = GlassCache;

    fn clear_patch(glass: &mut GlassCache) {
        glass.patch = None;
    }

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
            shader_blur,
            shader,
            patch,
            ..
        } = self;
        let shader_blur = match shader_blur {
            Some(shader) => shader,
            None => shader_blur.insert(renderer.compile_custom_texture_shader(
                include_str!("dock_glass_blur_h.glsl"),
                &[
                    UniformName::new("capture_size", UniformType::_2f),
                    UniformName::new("blur_dir", UniformType::_2f),
                    UniformName::new("output_scale", UniformType::_1f),
                    UniformName::new("blur_sigma", UniformType::_1f),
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
                    UniformName::new("blur_sigma", UniformType::_1f),
                    UniformName::new("corner_radius", UniformType::_1f),
                    UniformName::new("dock_edge", UniformType::_1f),
                    UniformName::new("backdrop_tone", UniformType::_1f),
                    UniformName::new("glass_bevel", UniformType::_1f),
                    UniformName::new("glass_depth", UniformType::_1f),
                    UniformName::new("glass_eta", UniformType::_1f),
                    UniformName::new("glass_profile", UniformType::_1f),
                    UniformName::new("glass_displacement", UniformType::_1f),
                    UniformName::new("glass_chroma", UniformType::_1f),
                    UniformName::new("glass_saturation", UniformType::_1f),
                    UniformName::new("glass_rim", UniformType::_2f),
                    UniformName::new("glass_tint", UniformType::_4f),
                    UniformName::new("bubble_arrow", UniformType::_4f),
                ],
            )?),
        };
        let is_dock = region.masks.is_empty();
        let output_phys = region.output_body;
        let capture_buf_size = region
            .capture
            .size
            .to_logical(1)
            .to_buffer(1, Transform::Normal);
        let output_buf_size = output_phys
            .size
            .to_logical(1)
            .to_buffer(1, Transform::Normal);
        let mut region_changed = false;
        let patch = match patch {
            Some(existing) => {
                if existing.region != region {
                    region_changed = true;
                    if existing.region.capture.size != region.capture.size {
                        existing.source =
                            renderer.create_buffer(Fourcc::Argb8888, capture_buf_size)?;
                        existing.blur_h =
                            renderer.create_buffer(Fourcc::Argb8888, capture_buf_size)?;
                        existing.blur_v =
                            renderer.create_buffer(Fourcc::Argb8888, capture_buf_size)?;
                    }
                    if existing.region.output_body.size != output_phys.size {
                        existing.filtered =
                            renderer.create_buffer(Fourcc::Argb8888, output_buf_size)?;
                    }
                    if existing.region.capture != region.capture
                        || existing.region.scale != region.scale
                    {
                        existing.tracker = OutputDamageTracker::new(
                            region.capture.size,
                            region.scale,
                            Transform::Normal,
                        );
                        existing.ready = None;
                    }
                    existing.region = region.clone();
                }
                existing
            }
            other => {
                region_changed = true;
                other.insert(Patch {
                    region: region.clone(),
                    source: renderer.create_buffer(Fourcc::Argb8888, capture_buf_size)?,
                    blur_h: renderer.create_buffer(Fourcc::Argb8888, capture_buf_size)?,
                    blur_v: renderer.create_buffer(Fourcc::Argb8888, capture_buf_size)?,
                    filtered: renderer.create_buffer(Fourcc::Argb8888, output_buf_size)?,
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
        let source_changed = {
            let age = if patch.ready.is_none() { 0 } else { 1 };
            let mut target = renderer.bind(&mut patch.source)?;
            let render_res =
                patch
                    .tracker
                    .render_output(renderer, &mut target, age, &shifted, BACKGROUND)?;
            patch.ready.is_none() || render_res.damage.is_some()
        };
        let needs_refilter =
            source_changed || region_changed || patch.spec != spec || patch.ready.is_none();
        if needs_refilter {
            patch.spec = spec;
            let material = if is_dock {
                dock_material(spec, region.logical_size.w.min(region.logical_size.h))
            } else if region.popup {
                popup_material(spec.dark)
            } else {
                overlay_card_material(spec.intensity)
            };
            let capture_rect = Rectangle::from_size(region.capture.size);
            let capture_source = capture_rect.to_f64().to_logical(1.0).to_buffer(
                1.0,
                Transform::Normal,
                &region.capture.size.to_f64().to_logical(1.0),
            );
            let capture_size_f = (region.capture.size.w as f32, region.capture.size.h as f32);
            // Pass 1: Horizontal separable 25-tap Gaussian blur (source -> blur_h).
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
                    Some(shader_blur),
                    &[
                        Uniform::new("capture_size", capture_size_f),
                        Uniform::new("blur_dir", (1.0f32, 0.0f32)),
                        Uniform::new("output_scale", region.scale as f32),
                        Uniform::new("blur_sigma", material.blur_sigma),
                    ],
                )?;
                let _ = frame.finish()?;
            }
            // Pass 2: Vertical separable 25-tap Gaussian blur (blur_h -> blur_v).
            {
                let mut target = renderer.bind(&mut patch.blur_v)?;
                let mut frame =
                    renderer.render(&mut target, region.capture.size, Transform::Normal)?;
                frame.clear([0.0; 4].into(), &[capture_rect])?;
                frame.render_texture_from_to(
                    &patch.blur_h,
                    capture_source,
                    capture_rect,
                    &[capture_rect],
                    &[],
                    Transform::Normal,
                    1.0,
                    Some(shader_blur),
                    &[
                        Uniform::new("capture_size", capture_size_f),
                        Uniform::new("blur_dir", (0.0f32, 1.0f32)),
                        Uniform::new("output_scale", region.scale as f32),
                        Uniform::new("blur_sigma", material.blur_sigma),
                    ],
                )?;
                let _ = frame.finish()?;
            }
            // Pass 3: Liquid Glass refraction + bevel + material sampling pre-blurred `blur_v`.
            let mut target = renderer.bind(&mut patch.filtered)?;
            let mut frame = renderer.render(&mut target, output_phys.size, Transform::Normal)?;
            frame.clear([0.0; 4].into(), &[Rectangle::from_size(output_phys.size)])?;
            let dock = [(region.body, spec.corner_radius)];
            let masks = if is_dock { &dock[..] } else { &region.masks };
            let arrow_uniform = if let Some(arrow) = region.arrow {
                (
                    f32::from(arrow.edge),
                    arrow.pos as f32 * region.scale as f32,
                    f32::from(arrow.width) * region.scale as f32,
                    f32::from(arrow.length) * region.scale as f32,
                )
            } else {
                (0.0, 0.0, 0.0, 0.0)
            };
            for &(body, radius) in masks {
                let origin = body.loc - region.capture.loc;
                let draw_phys = if region.arrow.is_some() {
                    output_phys
                } else {
                    body
                };
                let draw_origin = draw_phys.loc - region.capture.loc;
                let destination = Rectangle::new(draw_phys.loc - output_phys.loc, draw_phys.size);
                let source = Rectangle::new(draw_origin, draw_phys.size)
                    .to_f64()
                    .to_logical(1.0)
                    .to_buffer(
                        1.0,
                        Transform::Normal,
                        &region.capture.size.to_f64().to_logical(1.0),
                    );
                frame.render_texture_from_to(
                    &patch.blur_v,
                    source,
                    destination,
                    &[Rectangle::from_size(draw_phys.size)],
                    &[],
                    Transform::Normal,
                    1.0,
                    Some(shader),
                    &[
                        Uniform::new("capture_size", capture_size_f),
                        Uniform::new("body_origin", (origin.x as f32, origin.y as f32)),
                        Uniform::new("body_size", (body.size.w as f32, body.size.h as f32)),
                        Uniform::new("output_scale", region.scale as f32),
                        Uniform::new("blur_sigma", material.blur_sigma),
                        Uniform::new("corner_radius", f32::from(radius)),
                        Uniform::new("dock_edge", f32::from(spec.edge)),
                        Uniform::new("backdrop_tone", f32::from(region.tone)),
                        Uniform::new("glass_bevel", material.bevel),
                        Uniform::new("glass_depth", material.depth),
                        Uniform::new("glass_eta", material.eta),
                        Uniform::new("glass_profile", material.profile),
                        Uniform::new("glass_displacement", material.displacement),
                        Uniform::new("glass_chroma", material.chroma),
                        Uniform::new("glass_saturation", material.saturation),
                        Uniform::new("glass_rim", material.rim),
                        Uniform::new("glass_tint", material.tint),
                        Uniform::new("bubble_arrow", arrow_uniform),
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
            output_phys.loc.to_f64(),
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
    fn dock_refraction_tracks_tray_thickness_and_tapers_with_tint() {
        let spec = DockGlassSpec {
            intensity: 50,
            corner_radius: 0,
            edge: 0,
            dark: false,
        };
        let compact = dock_material(spec, 58);
        let standard = dock_material(spec, 86);
        assert!((9.0..11.0).contains(&compact.bevel));
        assert_eq!(standard.bevel, 14.0);
        assert!(compact.displacement < standard.displacement);

        let clear = dock_material(
            DockGlassSpec {
                intensity: 0,
                ..spec
            },
            58,
        );
        let tinted = dock_material(
            DockGlassSpec {
                intensity: 100,
                ..spec
            },
            58,
        );
        assert!(clear.displacement > compact.displacement && compact.displacement > 0.0);
        assert_eq!(tinted.displacement, 0.0);
        assert_eq!(clear.bevel, tinted.bevel);
    }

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
                popup: false,
                dark: false,
                arrow: None,
            }))
        );
        assert_eq!(
            parse_overlay_glass_cmd("astra-dock-menu popup dark 100 500 160 120 12 bottom 80 14 8"),
            Some(OverlayGlassCmd::Set(OverlayGlassSpec {
                namespace: "astra-dock-menu".into(),
                masks: vec![(Rectangle::new((100, 500).into(), (160, 120).into()), 12)],
                tone: 0,
                intensity: 50,
                popup: true,
                dark: true,
                arrow: Some(BubbleArrowSpec {
                    edge: 1,
                    pos: 80,
                    width: 14,
                    length: 8,
                }),
            }))
        );
        assert_eq!(
            parse_overlay_glass_cmd(
                "astra-notification-center cards dark 12 40 356 80 18 12 130 173 168 22"
            ),
            Some(OverlayGlassCmd::Set(OverlayGlassSpec {
                namespace: "astra-notification-center".into(),
                masks: vec![
                    (Rectangle::new((12, 40).into(), (356, 80).into()), 18),
                    (Rectangle::new((12, 130).into(), (173, 168).into()), 22),
                ],
                tone: 0,
                intensity: 50,
                popup: true,
                dark: true,
                arrow: None,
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
        let blur = include_str!("dock_glass_blur_h.glsl");
        let glass = include_str!("dock_glass.glsl");
        assert!(blur.contains("#version 100"));
        assert!(blur.contains("uniform vec2 blur_dir;"));
        assert!(blur.contains("for (int i = 1; i <= 12; i++)"));
        assert!(blur.contains("uniform float blur_sigma;"));
        assert!(glass.contains("#version 100"));
        assert!(
            !glass.contains("blur_vertical("),
            "refraction pass must sample pre-blurred texture instead of running vertical blur per SSAA/chroma tap"
        );
        assert!(glass.contains("-sd_lens > band + 1.0"));
        assert!(glass.contains("refracted_at("));
        assert!(glass.contains("bubble_arrow"));
    }

    #[test]
    fn parses_panel_glass_bar_plate_and_off_commands() {
        assert_eq!(parse_panel_glass_cmd("off"), Some(PanelGlassCmd::Off));
        assert_eq!(parse_panel_glass_cmd("off extra"), None);
        assert_eq!(
            parse_panel_glass_cmd("bar dark 1280 30 65"),
            Some(PanelGlassCmd::Bar(OverlayGlassSpec {
                namespace: PANEL_NAMESPACE.to_owned(),
                masks: vec![(Rectangle::new((0, 0).into(), (1280, 30).into()), 0)],
                tone: 0,
                intensity: 65,
                popup: true,
                dark: true,
                arrow: None,
            }))
        );
        assert_eq!(
            parse_panel_glass_cmd("plate light 12 3 96 24 12 50"),
            Some(PanelGlassCmd::Plate(OverlayGlassSpec {
                namespace: PANEL_NAMESPACE.to_owned(),
                masks: vec![(Rectangle::new((12, 3).into(), (96, 24).into()), 12)],
                tone: 0,
                intensity: 50,
                popup: true,
                dark: false,
                arrow: None,
            }))
        );
        assert_eq!(parse_panel_glass_cmd("plate dark -1 3 96 24 12 50"), None);
        assert_eq!(parse_panel_glass_cmd("bar light 1280 30 101"), None);
    }
}
