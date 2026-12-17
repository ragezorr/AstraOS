use std::collections::{HashMap, HashSet};

use astra_ui::Metrics;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            ImportAll, ImportMem, Texture,
            element::{
                AsRenderElements, Element, Id, Kind, RenderElement, UnderlyingStorage, Wrap,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            },
            gles::{
                GlesError, GlesFrame, GlesRenderer, GlesTexProgram, GlesTexture, Uniform,
                UniformName, UniformType,
            },
            pixman::PixmanRenderer,
            utils::{CommitCounter, DamageSet, OpaqueRegions, RendererSurfaceStateUserData},
        },
    },
    desktop::{LayerSurface, PopupManager, layer_map_for_output, space::SpaceRenderElements},
    output::Output,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Buffer as BufferCoord, Physical, Point, Rectangle, Scale, Size, Transform},
    wayland::{
        compositor::{TraversalAction, with_states, with_surface_tree_downward},
        shell::{wlr_layer::Layer, xdg::XdgToplevelSurfaceData},
        single_pixel_buffer::get_single_pixel_buffer,
    },
};

use crate::{decoration::surface_title_and_states, dock_glass::OutputElement, state::Astra};

const ROUNDED_WINDOW_SHADER: &str = include_str!("rounded_window.glsl");

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct ClipKey {
    offset: Point<i32, Physical>,
    size: Size<i32, Physical>,
    radii_bits: [u32; 4],
    solid_bits: Option<[u32; 4]>,
}

impl ClipKey {
    fn new(
        offset: Point<i32, Physical>,
        size: Size<i32, Physical>,
        radii: [f32; 4],
        solid_color: Option<[f32; 4]>,
    ) -> Self {
        Self {
            offset,
            size,
            radii_bits: radii.map(f32::to_bits),
            solid_bits: solid_color.map(|c| c.map(f32::to_bits)),
        }
    }
}

#[derive(Clone, Copy, Debug)]
struct SurfaceClipTracker {
    key: ClipKey,
    last_inner_commit: CommitCounter,
    combined_commit: CommitCounter,
    last_clip_change: CommitCounter,
    history: [Option<(CommitCounter, CommitCounter)>; 4],
    history_len: usize,
}

impl SurfaceClipTracker {
    fn new(key: ClipKey, inner_commit: CommitCounter) -> Self {
        let mut tracker = Self {
            key,
            last_inner_commit: inner_commit,
            combined_commit: inner_commit,
            last_clip_change: inner_commit,
            history: [None; 4],
            history_len: 0,
        };
        tracker.record(inner_commit, inner_commit);
        tracker
    }

    fn update(&mut self, key: ClipKey, inner_commit: CommitCounter) {
        let clip_changed = self.key != key;
        let inner_changed = self.last_inner_commit != inner_commit;
        if clip_changed || inner_changed {
            self.combined_commit.increment();
            if clip_changed {
                self.key = key;
                self.last_clip_change = self.combined_commit;
            }
            self.last_inner_commit = inner_commit;
            self.record(self.combined_commit, inner_commit);
        }
    }

    fn record(&mut self, combined: CommitCounter, inner: CommitCounter) {
        if self.history_len < self.history.len() {
            self.history[self.history_len] = Some((combined, inner));
            self.history_len += 1;
        } else {
            self.history.rotate_left(1);
            self.history[self.history.len() - 1] = Some((combined, inner));
        }
    }

    fn inner_commit_for(&self, combined: CommitCounter) -> Option<CommitCounter> {
        self.history[..self.history_len]
            .iter()
            .flatten()
            .find_map(|&(c, inner)| (c == combined).then_some(inner))
    }
}

#[derive(Default)]
pub(crate) struct RoundedWindowCache {
    program: Option<GlesTexProgram>,
    white_tex: Option<GlesTexture>,
    failed: bool,
    trackers: HashMap<Id, SurfaceClipTracker>,
    seen_ids: HashSet<Id>,
}

impl RoundedWindowCache {
    fn ensure_resources(
        &mut self,
        renderer: &mut GlesRenderer,
    ) -> Option<(GlesTexProgram, GlesTexture)> {
        if self.failed {
            return None;
        }
        if self.program.is_none() {
            let uniforms = [
                UniformName::new("clip_offset", UniformType::_2f),
                UniformName::new("clip_size", UniformType::_2f),
                UniformName::new("corner_radii", UniformType::_4f),
                UniformName::new("color_mod", UniformType::_4f),
            ];
            match renderer.compile_custom_texture_shader(ROUNDED_WINDOW_SHADER, &uniforms) {
                Ok(program) => self.program = Some(program),
                Err(error) => {
                    eprintln!("AstraOS rounded window shader compilation failed: {error}");
                    self.failed = true;
                    return None;
                }
            }
        }
        if self.white_tex.is_none() {
            match renderer.import_memory(
                &[255, 255, 255, 255],
                Fourcc::Abgr8888,
                (1, 1).into(),
                false,
            ) {
                Ok(tex) => self.white_tex = Some(tex),
                Err(error) => {
                    eprintln!("AstraOS rounded window white texture creation failed: {error}");
                    self.failed = true;
                    return None;
                }
            }
        }
        Some((self.program.clone()?, self.white_tex.clone()?))
    }

    fn begin_frame(&mut self) {
        self.seen_ids.clear();
    }

    fn end_frame(&mut self) {
        self.trackers.retain(|id, _| self.seen_ids.contains(id));
    }

    fn track(&mut self, id: &Id, key: ClipKey, inner_commit: CommitCounter) -> SurfaceClipTracker {
        self.seen_ids.insert(id.clone());
        match self.trackers.get_mut(id) {
            Some(tracker) => {
                tracker.update(key, inner_commit);
                *tracker
            }
            None => {
                let tracker = SurfaceClipTracker::new(key, inner_commit);
                self.trackers.insert(id.clone(), tracker);
                tracker
            }
        }
    }
}

#[derive(Debug)]
struct RoundedClipParams {
    solid_color: Option<[f32; 4]>,
    program: GlesTexProgram,
    white_tex: Option<GlesTexture>,
    clip_offset: Point<i32, Physical>,
    clip_size: Size<i32, Physical>,
    corner_radii: [f32; 4],
    tracker: SurfaceClipTracker,
}

#[derive(Debug)]
pub(crate) struct RoundedSurfaceElement {
    inner: WaylandSurfaceRenderElement<GlesRenderer>,
    clip: Option<Box<RoundedClipParams>>,
}

impl Element for RoundedSurfaceElement {
    fn id(&self) -> &Id {
        self.inner.id()
    }

    fn current_commit(&self) -> CommitCounter {
        match &self.clip {
            None => self.inner.current_commit(),
            Some(clipped) => clipped.tracker.combined_commit,
        }
    }

    fn location(&self, scale: Scale<f64>) -> Point<i32, Physical> {
        self.inner.location(scale)
    }

    fn src(&self) -> Rectangle<f64, BufferCoord> {
        self.inner.src()
    }

    fn transform(&self) -> Transform {
        self.inner.transform()
    }

    fn geometry(&self, scale: Scale<f64>) -> Rectangle<i32, Physical> {
        self.inner.geometry(scale)
    }

    fn damage_since(
        &self,
        scale: Scale<f64>,
        commit: Option<CommitCounter>,
    ) -> DamageSet<i32, Physical> {
        let Some(clipped) = &self.clip else {
            return self.inner.damage_since(scale, commit);
        };
        let Some(prev) = commit else {
            return DamageSet::from_slice(&[Rectangle::from_size(self.inner.geometry(scale).size)]);
        };
        if prev == clipped.tracker.combined_commit {
            return DamageSet::default();
        }
        if clipped.tracker.last_clip_change.distance(Some(prev)) != Some(0)
            && prev < clipped.tracker.last_clip_change
        {
            return DamageSet::from_slice(&[Rectangle::from_size(self.inner.geometry(scale).size)]);
        }
        if let Some(prev_inner) = clipped.tracker.inner_commit_for(prev) {
            self.inner.damage_since(scale, Some(prev_inner))
        } else {
            DamageSet::from_slice(&[Rectangle::from_size(self.inner.geometry(scale).size)])
        }
    }

    fn opaque_regions(&self, scale: Scale<f64>) -> OpaqueRegions<i32, Physical> {
        let Some(clipped) = &self.clip else {
            return self.inner.opaque_regions(scale);
        };
        let inner_opaque = self.inner.opaque_regions(scale);
        let trimmed = trim_opaque_regions(
            inner_opaque.iter().copied(),
            clipped.clip_offset,
            clipped.clip_size,
            clipped.corner_radii,
        );
        OpaqueRegions::from_slice(&trimmed)
    }

    fn alpha(&self) -> f32 {
        self.inner.alpha()
    }

    fn kind(&self) -> Kind {
        self.inner.kind()
    }
}

impl RenderElement<GlesRenderer> for RoundedSurfaceElement {
    fn draw(
        &self,
        frame: &mut GlesFrame<'_, '_>,
        src: Rectangle<f64, BufferCoord>,
        dst: Rectangle<i32, Physical>,
        damage: &[Rectangle<i32, Physical>],
        opaque_regions: &[Rectangle<i32, Physical>],
    ) -> Result<(), GlesError> {
        let Some(clipped) = &self.clip else {
            return self.inner.draw(frame, src, dst, damage, opaque_regions);
        };
        let trimmed_opaque = trim_opaque_regions(
            opaque_regions.iter().copied(),
            clipped.clip_offset,
            clipped.clip_size,
            clipped.corner_radii,
        );
        let color_mod = clipped.solid_color.unwrap_or([1.0, 1.0, 1.0, 1.0]);
        let uniforms = vec![
            Uniform::new(
                "clip_offset",
                [clipped.clip_offset.x as f32, clipped.clip_offset.y as f32],
            ),
            Uniform::new(
                "clip_size",
                [clipped.clip_size.w as f32, clipped.clip_size.h as f32],
            ),
            Uniform::new("corner_radii", clipped.corner_radii),
            Uniform::new("color_mod", color_mod),
        ];
        if let (Some(_), Some(white_tex)) = (clipped.solid_color, &clipped.white_tex) {
            frame.render_texture_from_to(
                white_tex,
                Rectangle::from_size((1.0, 1.0).into()),
                dst,
                damage,
                &trimmed_opaque,
                Transform::Normal,
                self.inner.alpha(),
                Some(&clipped.program),
                &uniforms,
            )
        } else {
            frame.override_default_tex_program(clipped.program.clone(), uniforms);
            let result = self.inner.draw(frame, src, dst, damage, &trimmed_opaque);
            frame.clear_tex_program_override();
            result
        }
    }

    fn underlying_storage(&self, renderer: &mut GlesRenderer) -> Option<UnderlyingStorage<'_>> {
        if self.clip.is_some() {
            None
        } else {
            self.inner.underlying_storage(renderer)
        }
    }
}

pub(crate) trait RoundedWindowRenderer: ImportAll + ImportMem + Sized {
    type RoundedCache: Default;
    type WindowSurface: Element + RenderElement<Self> + std::fmt::Debug + 'static;

    fn begin_rounded_frame(_cache: &mut Self::RoundedCache) {}

    fn end_rounded_frame(_cache: &mut Self::RoundedCache) {}

    #[allow(clippy::too_many_arguments)]
    fn wrap_window_surface(
        &mut self,
        cache: &mut Self::RoundedCache,
        element: WaylandSurfaceRenderElement<Self>,
        solid_color: Option<[f32; 4]>,
        clip_rect: Rectangle<i32, Physical>,
        corner_radii: [f32; 4],
        scale: Scale<f64>,
    ) -> Self::WindowSurface;
}

impl RoundedWindowRenderer for GlesRenderer {
    type RoundedCache = RoundedWindowCache;
    type WindowSurface = RoundedSurfaceElement;

    fn begin_rounded_frame(cache: &mut Self::RoundedCache) {
        cache.begin_frame();
    }

    fn end_rounded_frame(cache: &mut Self::RoundedCache) {
        cache.end_frame();
    }

    fn wrap_window_surface(
        &mut self,
        cache: &mut Self::RoundedCache,
        element: WaylandSurfaceRenderElement<Self>,
        solid_color: Option<[f32; 4]>,
        clip_rect: Rectangle<i32, Physical>,
        corner_radii: [f32; 4],
        scale: Scale<f64>,
    ) -> Self::WindowSurface {
        let elem_geo = element.geometry(scale);
        if !needs_rounding_clip(elem_geo, clip_rect, corner_radii) {
            return RoundedSurfaceElement {
                inner: element,
                clip: None,
            };
        }
        let Some((program, white_tex)) = cache.ensure_resources(self) else {
            return RoundedSurfaceElement {
                inner: element,
                clip: None,
            };
        };
        let clip_offset = clip_rect.loc - elem_geo.loc;
        let clip_size = clip_rect.size;
        let key = ClipKey::new(clip_offset, clip_size, corner_radii, solid_color);
        let tracker = cache.track(element.id(), key, element.current_commit());
        RoundedSurfaceElement {
            inner: element,
            clip: Some(Box::new(RoundedClipParams {
                solid_color,
                program,
                white_tex: solid_color.map(|_| white_tex),
                clip_offset,
                clip_size,
                corner_radii,
                tracker,
            })),
        }
    }
}

impl RoundedWindowRenderer for PixmanRenderer {
    type RoundedCache = ();
    type WindowSurface = WaylandSurfaceRenderElement<PixmanRenderer>;

    fn wrap_window_surface(
        &mut self,
        _cache: &mut Self::RoundedCache,
        element: WaylandSurfaceRenderElement<Self>,
        _solid_color: Option<[f32; 4]>,
        _clip_rect: Rectangle<i32, Physical>,
        _corner_radii: [f32; 4],
        _scale: Scale<f64>,
    ) -> Self::WindowSurface {
        element
    }
}

/// Computes the physical per-corner radii `[TL, TR, BR, BL]` for a toplevel window.
///
/// Native AstraOS (`org.astraos.*`) windows already draw their own `Metrics::RADIUS_WINDOW`
/// rounded chrome with a 1 px rim, and fullscreen windows fill the display edge-to-edge.
/// Every other window (Antigravity, Google Chrome, Electron, GTK, Qt, etc.) gets the exact
/// same `Metrics::RADIUS_WINDOW` (16 logical px) rounding in both floating and maximized states:
/// - CSD windows: all 4 corners rounded
/// - SSD windows: bottom 2 corners rounded (the compositor SSD titlebar draws the top 2)
pub(crate) fn window_corner_radii(
    app_id: Option<&str>,
    server_decorated: bool,
    fullscreen: bool,
    output_scale: f64,
) -> [f32; 4] {
    if fullscreen || app_id.is_some_and(|id| id.starts_with("org.astraos.")) {
        return [0.0; 4];
    }
    let r = (Metrics::RADIUS_WINDOW as f64 * output_scale) as f32;
    if server_decorated {
        [0.0, 0.0, r, r]
    } else {
        [r, r, r, r]
    }
}

/// Returns `true` when `elem_geo` either extends outside `clip_rect` or touches any corner
/// region with a non-zero radius, meaning it needs the rounded-corner shader.
pub(crate) fn needs_rounding_clip(
    elem_geo: Rectangle<i32, Physical>,
    clip_rect: Rectangle<i32, Physical>,
    corner_radii: [f32; 4],
) -> bool {
    if clip_rect.size.w <= 0
        || clip_rect.size.h <= 0
        || elem_geo.size.w <= 0
        || elem_geo.size.h <= 0
    {
        return false;
    }
    if corner_radii.iter().all(|&r| r <= 0.0) {
        return false;
    }
    let elem_right = elem_geo.loc.x + elem_geo.size.w;
    let elem_bottom = elem_geo.loc.y + elem_geo.size.h;
    let clip_right = clip_rect.loc.x + clip_rect.size.w;
    let clip_bottom = clip_rect.loc.y + clip_rect.size.h;
    if elem_geo.loc.x < clip_rect.loc.x
        || elem_geo.loc.y < clip_rect.loc.y
        || elem_right > clip_right
        || elem_bottom > clip_bottom
    {
        return true;
    }
    corner_boxes(clip_rect.loc, clip_rect.size, corner_radii)
        .into_iter()
        .flatten()
        .any(|corner| elem_geo.overlaps(corner))
}

/// Computes the 4 corner bounding boxes (with +1 px AA margin) for any non-zero corner radius.
fn corner_boxes(
    origin: Point<i32, Physical>,
    size: Size<i32, Physical>,
    corner_radii: [f32; 4],
) -> [Option<Rectangle<i32, Physical>>; 4] {
    let half_w = (size.w / 2).max(0);
    let half_h = (size.h / 2).max(0);
    let max_r = half_w.min(half_h);
    let box_extent = |r: f32| -> i32 {
        if r <= 0.0 {
            0
        } else {
            ((r.ceil() as i32) + 1).min(max_r + 1)
        }
    };
    let [tl, tr, br, bl] = corner_radii.map(box_extent);
    [
        (tl > 0).then(|| Rectangle::new(origin, (tl, tl).into())),
        (tr > 0).then(|| {
            Rectangle::new(
                Point::from((origin.x + size.w - tr, origin.y)),
                (tr, tr).into(),
            )
        }),
        (br > 0).then(|| {
            Rectangle::new(
                Point::from((origin.x + size.w - br, origin.y + size.h - br)),
                (br, br).into(),
            )
        }),
        (bl > 0).then(|| {
            Rectangle::new(
                Point::from((origin.x, origin.y + size.h - bl)),
                (bl, bl).into(),
            )
        }),
    ]
}

/// Clips `opaque_regions` (in element-local physical coords) to the rounded window rectangle
/// and subtracts the 4 rounded corner boxes so `OutputDamageTracker` paints behind the corners
/// and GL enables blending there while keeping blending disabled in the opaque interior.
pub(crate) fn trim_opaque_regions(
    opaque_regions: impl IntoIterator<Item = Rectangle<i32, Physical>>,
    clip_offset: Point<i32, Physical>,
    clip_size: Size<i32, Physical>,
    corner_radii: [f32; 4],
) -> Vec<Rectangle<i32, Physical>> {
    if clip_size.w <= 0 || clip_size.h <= 0 {
        return Vec::new();
    }
    let clip_rect = Rectangle::new(clip_offset, clip_size);
    let mut rects: Vec<Rectangle<i32, Physical>> = opaque_regions
        .into_iter()
        .filter_map(|r| r.intersection(clip_rect))
        .collect();
    if rects.is_empty() {
        return rects;
    }
    let corners: Vec<Rectangle<i32, Physical>> = corner_boxes(clip_offset, clip_size, corner_radii)
        .into_iter()
        .flatten()
        .collect();
    if !corners.is_empty() {
        rects = Rectangle::subtract_rects_many_in_place(rects, corners);
    }
    rects
}

fn surface_app_id(surface: &WlSurface) -> Option<String> {
    with_states(surface, |states| {
        states
            .data_map
            .get::<XdgToplevelSurfaceData>()
            .and_then(|data| data.lock().ok())
            .and_then(|guard| guard.app_id.clone())
    })
}

fn single_pixel_color(states: &smithay::wayland::compositor::SurfaceData) -> Option<[f32; 4]> {
    let data = states.data_map.get::<RendererSurfaceStateUserData>()?;
    let guard = data.lock().ok()?;
    let buffer = guard.buffer()?;
    get_single_pixel_buffer(buffer)
        .ok()
        .map(|spb| spb.rgba32f())
}

/// Builds the full space render element list (layer-shell surfaces, XDG popups, and
/// rounded-corner XDG toplevel windows) in exact Smithay front-to-back stacking order.
pub(crate) fn build_scene_elements<R>(
    state: &Astra,
    renderer: &mut R,
    rounded_cache: &mut R::RoundedCache,
    output: &Output,
    alpha: f32,
) -> Vec<OutputElement<R>>
where
    R: RoundedWindowRenderer,
    R::TextureId: Clone + Texture + 'static,
{
    R::begin_rounded_frame(rounded_cache);
    let mut elements: Vec<OutputElement<R>> = Vec::new();
    let output_scale = output.current_scale().fractional_scale();
    let scale = Scale::from(output_scale);

    let layer_map = layer_map_for_output(output);
    let (lower, upper): (Vec<&LayerSurface>, Vec<&LayerSurface>) = layer_map
        .layers()
        .rev()
        .partition(|s| matches!(s.layer(), Layer::Background | Layer::Bottom));

    elements.extend(
        upper
            .into_iter()
            .filter_map(|surface| {
                layer_map
                    .layer_geometry(surface)
                    .map(|geo| (geo.loc, surface))
            })
            .flat_map(|(loc, surface)| {
                AsRenderElements::<R>::render_elements::<WaylandSurfaceRenderElement<R>>(
                    surface,
                    renderer,
                    loc.to_physical_precise_round(output_scale),
                    scale,
                    alpha,
                )
                .into_iter()
                .map(|elem| OutputElement::Space(SpaceRenderElements::Surface(elem)))
            }),
    );

    if let Some(output_geo) = state.space.output_geometry(output) {
        for window in state.space.elements().rev() {
            let Some(loc) = state.space.element_location(window) else {
                continue;
            };
            let win_geo = window.geometry();
            let render_loc = loc - win_geo.loc;
            let mut bbox = window.bbox();
            bbox.loc += render_loc;
            if !output_geo.overlaps(bbox) {
                continue;
            }
            let (wl_surface, app_id, fullscreen, server_decorated) =
                if let Some(toplevel) = window.toplevel() {
                    let wl = toplevel.wl_surface().clone();
                    let app_id = surface_app_id(&wl);
                    let (_, _, fullscreen) = surface_title_and_states(&wl);
                    let server_decorated = state.decorations.is_decorated(&wl);
                    (wl, app_id, fullscreen, server_decorated)
                } else if let Some(x11) = window.x11_surface() {
                    let Some(wl) = x11.wl_surface() else {
                        continue;
                    };
                    let class = x11.class();
                    let app_id = (!class.trim().is_empty()).then_some(class);
                    let fullscreen = x11.is_fullscreen() || x11.is_override_redirect();
                    let server_decorated =
                        !x11.is_override_redirect() && state.decorations.is_decorated(&wl);
                    (wl, app_id, fullscreen, server_decorated)
                } else {
                    continue;
                };
            let wl_surface = &wl_surface;
            let origin_phys = (render_loc - output_geo.loc).to_physical_precise_round(output_scale);

            // 1. XDG popups render in front of the window and are never clipped by its corners.
            let popup_elements =
                PopupManager::popups_for_surface(wl_surface).flat_map(|(popup, popup_offset)| {
                    let offset = (win_geo.loc + popup_offset - popup.geometry().loc)
                        .to_physical_precise_round(output_scale);
                    render_elements_from_surface_tree::<R, WaylandSurfaceRenderElement<R>>(
                        renderer,
                        popup.wl_surface(),
                        origin_phys + offset,
                        scale,
                        alpha,
                        Kind::Unspecified,
                    )
                    .into_iter()
                    .map(|elem| OutputElement::Space(SpaceRenderElements::Surface(elem)))
                });
            elements.extend(popup_elements);

            // 2. Toplevel surface tree (root surface + subsurfaces) with rounded corners.
            let corner_radii = window_corner_radii(
                app_id.as_deref(),
                server_decorated,
                fullscreen,
                output_scale,
            );
            let clip_logical = Rectangle::new(loc - output_geo.loc, win_geo.size);
            let clip_phys = clip_logical.to_physical_precise_round(output_scale);

            let mut window_surfaces: Vec<OutputElement<R>> = Vec::new();
            let origin_f64 = origin_phys.to_f64();
            with_surface_tree_downward(
                wl_surface,
                origin_f64,
                |_, states, location| {
                    let mut location = *location;
                    let Some(data) = states.data_map.get::<RendererSurfaceStateUserData>() else {
                        return TraversalAction::SkipChildren;
                    };
                    let Ok(guard) = data.lock() else {
                        return TraversalAction::SkipChildren;
                    };
                    if let Some(view) = guard.view() {
                        location += view.offset.to_f64().to_physical(scale);
                        TraversalAction::DoChildren(location)
                    } else {
                        TraversalAction::SkipChildren
                    }
                },
                |surface, states, location| {
                    let mut location = *location;
                    let has_view = states
                        .data_map
                        .get::<RendererSurfaceStateUserData>()
                        .and_then(|data| data.lock().ok())
                        .and_then(|guard| guard.view())
                        .is_some_and(|view| {
                            location += view.offset.to_f64().to_physical(scale);
                            true
                        });
                    if !has_view {
                        return;
                    }
                    let solid = single_pixel_color(states);
                    if let Ok(Some(elem)) = WaylandSurfaceRenderElement::from_surface(
                        renderer,
                        surface,
                        states,
                        location,
                        alpha,
                        Kind::Unspecified,
                    ) {
                        let wrapped = renderer.wrap_window_surface(
                            rounded_cache,
                            elem,
                            solid,
                            clip_phys,
                            corner_radii,
                            scale,
                        );
                        window_surfaces.push(OutputElement::Space(SpaceRenderElements::Element(
                            Wrap::from(wrapped),
                        )));
                    }
                },
                |_, _, _| true,
            );
            elements.extend(window_surfaces);
        }
    }

    elements.extend(
        lower
            .into_iter()
            .filter_map(|surface| {
                layer_map
                    .layer_geometry(surface)
                    .map(|geo| (geo.loc, surface))
            })
            .flat_map(|(loc, surface)| {
                AsRenderElements::<R>::render_elements::<WaylandSurfaceRenderElement<R>>(
                    surface,
                    renderer,
                    loc.to_physical_precise_round(output_scale),
                    scale,
                    alpha,
                )
                .into_iter()
                .map(|elem| OutputElement::Space(SpaceRenderElements::Surface(elem)))
            }),
    );

    R::end_rounded_frame(rounded_cache);
    elements
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn third_party_csd_and_ssd_windows_use_native_window_radius_even_when_maximized() {
        // Floating and maximized states share the exact same non-fullscreen rounding:
        let chrome_1x = window_corner_radii(Some("google-chrome"), false, false, 1.0);
        assert_eq!(chrome_1x, [16.0, 16.0, 16.0, 16.0]);

        let antigravity_2x = window_corner_radii(Some("Antigravity"), false, false, 2.0);
        assert_eq!(antigravity_2x, [32.0, 32.0, 32.0, 32.0]);

        // SSD client area rounds only bottom corners (SSD titlebar draws top 16 px corners).
        let ssd_1x = window_corner_radii(Some("org.example.App"), true, false, 1.0);
        assert_eq!(ssd_1x, [0.0, 0.0, 16.0, 16.0]);

        // Fullscreen and native AstraOS apps are not double-clipped.
        assert_eq!(
            window_corner_radii(Some("google-chrome"), false, true, 1.0),
            [0.0; 4]
        );
        assert_eq!(
            window_corner_radii(Some("org.astraos.Files"), false, false, 1.0),
            [0.0; 4]
        );
    }

    #[test]
    fn opaque_region_trimming_excludes_rounded_corners_and_keeps_center_opaque() {
        let clip_offset = Point::from((0, 0));
        let clip_size = Size::from((400, 300));
        let opaque = [Rectangle::from_size(clip_size)];
        let trimmed = trim_opaque_regions(opaque, clip_offset, clip_size, [16.0; 4]);

        // All 4 corners must be transparent (not covered by any opaque rect).
        for pt in [
            Point::from((0, 0)),
            Point::from((399, 0)),
            Point::from((399, 299)),
            Point::from((0, 299)),
            Point::from((5, 5)),
        ] {
            assert!(
                !trimmed.iter().any(|r| r.contains(pt)),
                "corner point {pt:?} must not remain opaque"
            );
        }
        // Center and mid-edges must remain opaque so GL keeps blending off for the bulk.
        for pt in [
            Point::from((200, 150)),
            Point::from((200, 0)),
            Point::from((0, 150)),
            Point::from((399, 150)),
            Point::from((200, 299)),
        ] {
            assert!(
                trimmed.iter().any(|r| r.contains(pt)),
                "interior point {pt:?} must stay opaque"
            );
        }
    }

    #[test]
    fn inner_subsurfaces_away_from_corners_skip_rounding_shader() {
        let clip = Rectangle::new((100, 100).into(), (800, 600).into());
        let inner = Rectangle::new((140, 140).into(), (720, 520).into());
        assert!(!needs_rounding_clip(inner, clip, [16.0; 4]));

        let full = Rectangle::new((100, 100).into(), (800, 600).into());
        assert!(needs_rounding_clip(full, clip, [16.0; 4]));

        let top_right_subsurface = Rectangle::new((850, 100).into(), (50, 40).into());
        assert!(needs_rounding_clip(top_right_subsurface, clip, [16.0; 4]));
        assert!(!needs_rounding_clip(
            top_right_subsurface,
            clip,
            [0.0, 0.0, 16.0, 16.0]
        ));
    }

    #[test]
    fn rounded_window_shader_declares_required_uniforms_and_defines() {
        for token in [
            "//_DEFINES_",
            "uniform mat3 tex_matrix;",
            "uniform vec2 clip_offset;",
            "uniform vec2 clip_size;",
            "uniform vec4 corner_radii;",
            "uniform vec4 color_mod;",
            "smoothstep(-0.5, 0.5, dist)",
        ] {
            assert!(
                ROUNDED_WINDOW_SHADER.contains(token),
                "rounded_window.glsl missing {token}"
            );
        }
    }
}
