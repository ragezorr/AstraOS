use std::collections::HashMap;

use astra_ui::CursorShape;
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            ImportAll, ImportMem,
            element::{
                Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            },
        },
    },
    input::pointer::{CursorIcon, CursorImageStatus, CursorImageSurfaceData},
    utils::{IsAlive, Logical, Point, Transform},
    wayland::compositor::with_states,
};

use crate::{dock_glass::OutputElement, grabs::ResizeEdge};

/// Lazily caches pre-rasterized AstraOS cursor sprites as Smithay `MemoryRenderBuffer`s.
#[derive(Default)]
pub(crate) struct CursorCache {
    buffers: HashMap<(CursorShape, i32), MemoryRenderBuffer>,
}

impl CursorCache {
    fn buffer_for(
        &mut self,
        shape: CursorShape,
        output_scale: f64,
    ) -> (&MemoryRenderBuffer, (i32, i32)) {
        let req_scale = if output_scale >= 1.5 { 2 } else { 1 };
        let hotspot = shape.hotspot();
        let buffer = self.buffers.entry((shape, req_scale)).or_insert_with(|| {
            let sprite = shape.sprite(req_scale);
            MemoryRenderBuffer::from_slice(
                sprite.pixels,
                Fourcc::Argb8888,
                (sprite.width, sprite.height),
                sprite.scale,
                Transform::Normal,
                None,
            )
        });
        (buffer, hotspot)
    }

    /// Emits compositor render elements for the active pointer cursor.
    pub(crate) fn render_elements<R>(
        &mut self,
        renderer: &mut R,
        pointer_location: Point<f64, Logical>,
        output_scale: f64,
        status: &CursorImageStatus,
        override_shape: Option<CursorShape>,
    ) -> Vec<OutputElement<R>>
    where
        R: ImportAll + ImportMem,
        R::TextureId: Send + Clone + 'static,
    {
        if let Some(shape) = override_shape {
            return self.render_named(renderer, pointer_location, output_scale, shape);
        }

        match status {
            CursorImageStatus::Hidden => Vec::new(),
            CursorImageStatus::Named(icon) => self.render_named(
                renderer,
                pointer_location,
                output_scale,
                cursor_icon_to_shape(*icon),
            ),
            CursorImageStatus::Surface(surface) => {
                if !surface.alive() {
                    return self.render_named(
                        renderer,
                        pointer_location,
                        output_scale,
                        CursorShape::Default,
                    );
                }
                let hotspot = with_states(surface, |states| {
                    states
                        .data_map
                        .get::<CursorImageSurfaceData>()
                        .map(|data| data.lock().unwrap().hotspot)
                })
                .unwrap_or_default();
                let pos =
                    (pointer_location - hotspot.to_f64()).to_physical_precise_round(output_scale);
                let elems: Vec<WaylandSurfaceRenderElement<R>> = render_elements_from_surface_tree(
                    renderer,
                    surface,
                    pos,
                    output_scale,
                    1.0,
                    Kind::Cursor,
                );
                if elems.is_empty() {
                    self.render_named(
                        renderer,
                        pointer_location,
                        output_scale,
                        CursorShape::Default,
                    )
                } else {
                    elems.into_iter().map(OutputElement::Lock).collect()
                }
            }
        }
    }

    fn render_named<R>(
        &mut self,
        renderer: &mut R,
        pointer_location: Point<f64, Logical>,
        output_scale: f64,
        shape: CursorShape,
    ) -> Vec<OutputElement<R>>
    where
        R: ImportAll + ImportMem,
        R::TextureId: Send + Clone + 'static,
    {
        let (buffer, (hx, hy)) = self.buffer_for(shape, output_scale);
        let phys_loc = Point::<f64, Logical>::from((
            pointer_location.x - f64::from(hx),
            pointer_location.y - f64::from(hy),
        ))
        .to_physical(output_scale);
        match MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            phys_loc,
            buffer,
            None,
            None,
            None,
            Kind::Cursor,
        ) {
            Ok(elem) => vec![OutputElement::Memory(elem)],
            Err(_) => Vec::new(),
        }
    }
}

pub(crate) fn cursor_icon_to_shape(icon: CursorIcon) -> CursorShape {
    match icon {
        CursorIcon::Default => CursorShape::Default,
        CursorIcon::ContextMenu => CursorShape::ContextMenu,
        CursorIcon::Help => CursorShape::Help,
        CursorIcon::Pointer => CursorShape::Pointer,
        CursorIcon::Progress => CursorShape::Progress,
        CursorIcon::Wait => CursorShape::Wait,
        CursorIcon::Cell | CursorIcon::Crosshair => CursorShape::Crosshair,
        CursorIcon::Text | CursorIcon::VerticalText => CursorShape::Text,
        CursorIcon::Alias | CursorIcon::Copy | CursorIcon::DndAsk => CursorShape::Copy,
        CursorIcon::Move | CursorIcon::AllScroll | CursorIcon::AllResize => CursorShape::Move,
        CursorIcon::NoDrop | CursorIcon::NotAllowed => CursorShape::NotAllowed,
        CursorIcon::Grab => CursorShape::Grab,
        CursorIcon::Grabbing => CursorShape::Grabbing,
        CursorIcon::EResize
        | CursorIcon::WResize
        | CursorIcon::EwResize
        | CursorIcon::ColResize => CursorShape::EwResize,
        CursorIcon::NResize
        | CursorIcon::SResize
        | CursorIcon::NsResize
        | CursorIcon::RowResize => CursorShape::NsResize,
        CursorIcon::NwResize | CursorIcon::SeResize | CursorIcon::NwseResize => {
            CursorShape::NwseResize
        }
        CursorIcon::NeResize | CursorIcon::SwResize | CursorIcon::NeswResize => {
            CursorShape::NeswResize
        }
        _ => CursorShape::Default,
    }
}

pub(crate) fn resize_edge_cursor(edges: ResizeEdge) -> CursorShape {
    match edges {
        ResizeEdge::TOP_LEFT | ResizeEdge::BOTTOM_RIGHT => CursorShape::NwseResize,
        ResizeEdge::TOP_RIGHT | ResizeEdge::BOTTOM_LEFT => CursorShape::NeswResize,
        ResizeEdge::LEFT | ResizeEdge::RIGHT => CursorShape::EwResize,
        ResizeEdge::TOP | ResizeEdge::BOTTOM => CursorShape::NsResize,
        _ => CursorShape::Move,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_wayland_cursor_icons_and_resize_edges_cleanly() {
        assert_eq!(
            cursor_icon_to_shape(CursorIcon::Default),
            CursorShape::Default
        );
        assert_eq!(
            cursor_icon_to_shape(CursorIcon::Pointer),
            CursorShape::Pointer
        );
        assert_eq!(cursor_icon_to_shape(CursorIcon::Text), CursorShape::Text);
        assert_eq!(
            cursor_icon_to_shape(CursorIcon::EwResize),
            CursorShape::EwResize
        );
        assert_eq!(
            cursor_icon_to_shape(CursorIcon::NwseResize),
            CursorShape::NwseResize
        );
        assert_eq!(
            cursor_icon_to_shape(CursorIcon::NotAllowed),
            CursorShape::NotAllowed
        );

        assert_eq!(
            resize_edge_cursor(ResizeEdge::TOP_LEFT),
            CursorShape::NwseResize
        );
        assert_eq!(
            resize_edge_cursor(ResizeEdge::BOTTOM_LEFT),
            CursorShape::NeswResize
        );
        assert_eq!(resize_edge_cursor(ResizeEdge::RIGHT), CursorShape::EwResize);
        assert_eq!(
            resize_edge_cursor(ResizeEdge::BOTTOM),
            CursorShape::NsResize
        );
    }
}
