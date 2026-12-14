use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant, SystemTime},
};

use astra_ui::{
    Appearance, FrameCache, SSD_TITLEBAR_HEIGHT, SsdTitlebarSpec, draw_ssd_titlebar,
    ssd_controls_layout,
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            ImportMem,
            element::{
                Element, Id, Kind,
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
            },
        },
    },
    desktop::Window,
    output::Output,
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{Resource, backend::ObjectId, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, Rectangle, Transform},
    wayland::{
        compositor::with_states,
        shell::xdg::{ToplevelSurface, XdgToplevelSurfaceData},
    },
};

use crate::{
    dock_glass::OutputElement,
    state::{Astra, work_area},
};

pub const TITLEBAR_HEIGHT: i32 = SSD_TITLEBAR_HEIGHT;
const APPEARANCE_POLL_INTERVAL: Duration = Duration::from_millis(250);
const DOUBLE_CLICK_WINDOW: Duration = Duration::from_millis(350);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TitlebarButton {
    Close,
    Minimize,
    Maximize,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct TitlebarCacheKey {
    width: i32,
    title: String,
    active: bool,
    maximized: bool,
    hovered: Option<TitlebarButton>,
    pressed: Option<TitlebarButton>,
    appearance: Appearance,
    scale: i32,
}

pub struct DecorationManager {
    decorated: HashSet<ObjectId>,
    pre_maximize: HashMap<ObjectId, Rectangle<i32, Logical>>,
    appearance: Appearance,
    last_check: Instant,
    last_mtime: Option<SystemTime>,
    frame_cache: Option<FrameCache>,
    buffers: HashMap<ObjectId, (TitlebarCacheKey, MemoryRenderBuffer)>,
    hovered: Option<(ObjectId, TitlebarButton)>,
    pressed: Option<(ObjectId, TitlebarButton)>,
    last_click: Option<(ObjectId, Instant)>,
}

impl Default for DecorationManager {
    fn default() -> Self {
        let mtime = Appearance::user_path()
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok());
        Self {
            decorated: HashSet::new(),
            pre_maximize: HashMap::new(),
            appearance: Appearance::current(),
            last_check: Instant::now(),
            last_mtime: mtime,
            frame_cache: None,
            buffers: HashMap::new(),
            hovered: None,
            pressed: None,
            last_click: None,
        }
    }
}

impl DecorationManager {
    pub fn set_decorated(&mut self, surface: &WlSurface, server_side: bool) {
        let id = surface.id();
        if server_side {
            self.decorated.insert(id);
        } else {
            self.decorated.remove(&id);
            self.buffers.remove(&id);
        }
    }

    pub fn remove(&mut self, surface: &WlSurface) {
        let id = surface.id();
        self.decorated.remove(&id);
        self.pre_maximize.remove(&id);
        self.buffers.remove(&id);
        if self.hovered.as_ref().is_some_and(|(h, _)| h == &id) {
            self.hovered = None;
        }
        if self.pressed.as_ref().is_some_and(|(p, _)| p == &id) {
            self.pressed = None;
        }
        if self.last_click.as_ref().is_some_and(|(c, _)| c == &id) {
            self.last_click = None;
        }
    }

    pub fn is_decorated(&self, surface: &WlSurface) -> bool {
        self.decorated.contains(&surface.id())
    }

    pub fn appearance(&self) -> Appearance {
        self.appearance
    }

    /// Refreshes `Appearance` from `appearance.toml` on mtime change so SSD titlebars
    /// live-sync Light/Dark theme and Glass Plates / Traffic Lights settings.
    pub fn refresh_appearance(&mut self) -> bool {
        if self.last_check.elapsed() < APPEARANCE_POLL_INTERVAL {
            return false;
        }
        self.last_check = Instant::now();
        let mtime = Appearance::user_path()
            .and_then(|p| std::fs::metadata(p).ok())
            .and_then(|m| m.modified().ok());
        if mtime == self.last_mtime {
            return false;
        }
        self.last_mtime = mtime;
        let next = Appearance::current();
        if next != self.appearance {
            self.appearance = next;
            self.buffers.clear();
            return true;
        }
        false
    }

    pub fn set_hovered(&mut self, next: Option<(ObjectId, TitlebarButton)>) -> bool {
        if self.hovered != next {
            self.hovered = next;
            true
        } else {
            false
        }
    }

    pub fn set_pressed(&mut self, next: Option<(ObjectId, TitlebarButton)>) {
        self.pressed = next;
    }

    pub fn take_pressed(&mut self) -> Option<(ObjectId, TitlebarButton)> {
        self.pressed.take()
    }

    pub fn register_titlebar_click(&mut self, id: ObjectId) -> bool {
        let now = Instant::now();
        let is_double = self
            .last_click
            .as_ref()
            .is_some_and(|(prev, t)| prev == &id && now.duration_since(*t) <= DOUBLE_CLICK_WINDOW);
        if is_double {
            self.last_click = None;
            true
        } else {
            self.last_click = Some((id, now));
            false
        }
    }

    pub fn hit_button(&self, local_x: i32, local_y: i32) -> Option<TitlebarButton> {
        let layout = ssd_controls_layout(self.appearance);
        if layout.close_rect.contains(local_x, local_y) {
            Some(TitlebarButton::Close)
        } else if layout
            .minimize_rect
            .is_some_and(|r| r.contains(local_x, local_y))
        {
            Some(TitlebarButton::Minimize)
        } else if layout
            .maximize_rect
            .is_some_and(|r| r.contains(local_x, local_y))
        {
            Some(TitlebarButton::Maximize)
        } else {
            None
        }
    }

    fn pointer_for_button(&self, btn: Option<TitlebarButton>) -> Option<(i32, i32)> {
        let layout = ssd_controls_layout(self.appearance);
        let rect = match btn? {
            TitlebarButton::Close => layout.close_rect,
            TitlebarButton::Minimize => layout.minimize_rect?,
            TitlebarButton::Maximize => layout.maximize_rect?,
        };
        Some((rect.0 + rect.2 / 2, rect.1 + rect.3 / 2))
    }

    fn buffer_for(
        &mut self,
        surface_id: &ObjectId,
        key: TitlebarCacheKey,
    ) -> Option<MemoryRenderBuffer> {
        if let Some((cached_key, cached_buf)) = self.buffers.get(surface_id)
            && cached_key == &key
        {
            return Some(cached_buf.clone());
        }
        if self.frame_cache.is_none() {
            self.frame_cache = FrameCache::new().ok();
        }
        let ptr_btn = key.pressed.or(key.hovered);
        let pointer = self.pointer_for_button(ptr_btn);
        let cache = self.frame_cache.as_mut()?;
        let scale = key.scale.clamp(1, 2);
        let w = key.width.max(1);
        let h = TITLEBAR_HEIGHT;
        let pw = w * scale;
        let ph = h * scale;
        let mut pixels = vec![0u8; (pw as usize) * (ph as usize) * 4];
        let spec = SsdTitlebarSpec {
            title: &key.title,
            active: key.active,
            maximized: key.maximized,
            pointer,
            pressed: key.pressed.is_some(),
        };
        cache.render_into(&mut pixels, w, h, scale, |canvas| {
            draw_ssd_titlebar(canvas, &spec, key.appearance);
        });
        let buffer = MemoryRenderBuffer::from_slice(
            &pixels,
            Fourcc::Argb8888,
            (pw, ph),
            scale,
            Transform::Normal,
            None,
        );
        self.buffers
            .insert(surface_id.clone(), (key, buffer.clone()));
        Some(buffer)
    }
}

pub fn surface_title_and_states(surface: &WlSurface) -> (String, bool, bool) {
    with_states(surface, |states| {
        let Some(data) = states.data_map.get::<XdgToplevelSurfaceData>() else {
            return (String::new(), false, false);
        };
        let Ok(guard) = data.lock() else {
            return (String::new(), false, false);
        };
        let title = guard.title.clone().unwrap_or_default();
        let maximized = guard
            .current
            .states
            .contains(xdg_toplevel::State::Maximized);
        let fullscreen = guard
            .current
            .states
            .contains(xdg_toplevel::State::Fullscreen);
        (title, maximized, fullscreen)
    })
}

impl Astra {
    pub fn surface_top_inset(&self, surface: &WlSurface) -> i32 {
        if !self.decorations.is_decorated(surface) {
            return 0;
        }
        let (_, _, fullscreen) = surface_title_and_states(surface);
        if fullscreen { 0 } else { TITLEBAR_HEIGHT }
    }

    pub fn window_top_inset(&self, window: &Window) -> i32 {
        window
            .toplevel()
            .map_or(0, |top| self.surface_top_inset(top.wl_surface()))
    }

    pub fn window_titlebar_rect(&self, window: &Window) -> Option<Rectangle<i32, Logical>> {
        let top_inset = self.window_top_inset(window);
        if top_inset <= 0 {
            return None;
        }
        let loc = self.space.element_location(window)?;
        let geo = window.geometry();
        if geo.size.w <= 0 {
            return None;
        }
        Some(Rectangle::new(
            Point::from((loc.x + geo.loc.x, loc.y + geo.loc.y - top_inset)),
            (geo.size.w, top_inset).into(),
        ))
    }

    /// Topmost hit test across visible SSD titlebars, respecting occlusion by higher windows.
    pub fn hit_test_titlebar(
        &self,
        pos: Point<f64, Logical>,
    ) -> Option<(Window, Option<TitlebarButton>)> {
        let pt = pos.to_i32_round();
        for window in self.space.elements().rev() {
            if let Some(tb) = self.window_titlebar_rect(window)
                && tb.contains(pt)
            {
                let btn = self
                    .decorations
                    .hit_button(pt.x - tb.loc.x, pt.y - tb.loc.y);
                return Some((window.clone(), btn));
            }
            // If a higher window's client body covers this point, lower titlebars are occluded.
            if let Some(loc) = self.space.element_location(window) {
                let mut client_rect = window.geometry();
                client_rect.loc += loc;
                if client_rect.contains(pt) {
                    return None;
                }
            }
        }
        None
    }

    pub fn toggle_window_maximize(&mut self, surface: &ToplevelSurface) {
        let (_, maximized, _) = surface_title_and_states(surface.wl_surface());
        if maximized {
            self.unmaximize_window(surface);
        } else {
            self.maximize_window(surface);
        }
    }

    pub fn maximize_window(&mut self, surface: &ToplevelSurface) {
        let area =
            work_area(&self.space).unwrap_or_else(|| Rectangle::from_size((1280, 800).into()));
        let top_inset = self.surface_top_inset(surface.wl_surface());
        let client_size = (area.size.w, (area.size.h - top_inset).max(120)).into();
        let client_loc = (area.loc.x, area.loc.y + top_inset);
        let window = self
            .space
            .elements()
            .find(|w| w.toplevel().is_some_and(|t| t == surface))
            .cloned();
        if let Some(window) = &window
            && let Some(loc) = self.space.element_location(window)
        {
            let geo = window.geometry();
            if geo.size.w > 0 && geo.size.h > 0 {
                self.decorations
                    .pre_maximize
                    .entry(surface.wl_surface().id())
                    .or_insert_with(|| Rectangle::new(loc, geo.size));
            }
        }
        surface.with_pending_state(|state| {
            state.states.set(xdg_toplevel::State::Maximized);
            state.size = Some(client_size);
        });
        if let Some(window) = window {
            self.space.map_element(window, client_loc, true);
        }
        surface.send_pending_configure();
        self.needs_redraw = true;
    }

    pub fn unmaximize_window(
        &mut self,
        surface: &ToplevelSurface,
    ) -> Option<Rectangle<i32, Logical>> {
        let restored = self
            .decorations
            .pre_maximize
            .remove(&surface.wl_surface().id());
        surface.with_pending_state(|state| {
            state.states.unset(xdg_toplevel::State::Maximized);
            state.size = restored.map(|rect| rect.size);
        });
        if let Some(rect) = restored {
            let window = self
                .space
                .elements()
                .find(|w| w.toplevel().is_some_and(|t| t == surface))
                .cloned();
            if let Some(window) = window {
                self.space.map_element(window, rect.loc, true);
            }
        }
        surface.send_pending_configure();
        self.needs_redraw = true;
        restored
    }

    pub fn restore_window_for_drag(
        &mut self,
        surface: &ToplevelSurface,
        pointer_loc: Point<f64, Logical>,
    ) -> Option<Point<i32, Logical>> {
        let area =
            work_area(&self.space).unwrap_or_else(|| Rectangle::from_size((1280, 800).into()));
        let restored = self.unmaximize_window(surface)?;
        let width_ratio = ((pointer_loc.x - f64::from(area.loc.x)) / f64::from(area.size.w.max(1)))
            .clamp(0.15, 0.85);
        let new_x = (pointer_loc.x - width_ratio * f64::from(restored.size.w)).round() as i32;
        let new_y = (pointer_loc.y as i32 - 20).max(area.loc.y);
        let new_loc: Point<i32, Logical> = (new_x, new_y).into();
        let window = self
            .space
            .elements()
            .find(|w| w.toplevel().is_some_and(|t| t == surface))
            .cloned();
        if let Some(window) = window {
            self.space.map_element(window, new_loc, true);
        }
        Some(new_loc)
    }

    /// Inserts cached SSD titlebar render elements directly aligned with each decorated window's
    /// root surface in `elements`, preserving exact stacking order across overlapping windows,
    /// popups, panels, and the Dock.
    pub fn insert_ssd_titlebars<R>(
        &mut self,
        renderer: &mut R,
        output: &Output,
        elements: &mut Vec<OutputElement<R>>,
    ) where
        R: smithay::backend::renderer::ImportAll + ImportMem,
        R::TextureId: Clone + Send + 'static,
    {
        if self.decorations.refresh_appearance() {
            self.needs_redraw = true;
        }
        let scale = output.current_scale().integer_scale().clamp(1, 2);
        let output_scale = output.current_scale().fractional_scale();
        let focused_surface = self.seat.get_keyboard().and_then(|kb| kb.current_focus());
        let appearance = self.decorations.appearance();

        let windows: Vec<Window> = self.space.elements().cloned().collect();
        for window in windows {
            let Some(toplevel) = window.toplevel() else {
                continue;
            };
            let wl_surface = toplevel.wl_surface();
            let Some(tb_rect) = self.window_titlebar_rect(&window) else {
                continue;
            };
            let surface_id = wl_surface.id();
            let (title, maximized, _) = surface_title_and_states(wl_surface);
            let active = focused_surface.as_ref() == Some(wl_surface);
            let hovered = self
                .decorations
                .hovered
                .as_ref()
                .and_then(|(id, btn)| (id == &surface_id).then_some(*btn));
            let pressed = self
                .decorations
                .pressed
                .as_ref()
                .and_then(|(id, btn)| (id == &surface_id).then_some(*btn));

            let key = TitlebarCacheKey {
                width: tb_rect.size.w,
                title,
                active,
                maximized,
                hovered,
                pressed,
                appearance,
                scale,
            };
            let Some(buffer) = self.decorations.buffer_for(&surface_id, key) else {
                continue;
            };
            let phys_loc = tb_rect.loc.to_physical_precise_round(output_scale);
            let Ok(elem) = MemoryRenderBufferRenderElement::from_buffer(
                renderer,
                phys_loc,
                &buffer,
                None,
                None,
                None,
                Kind::Unspecified,
            ) else {
                continue;
            };

            let target_id = Id::from_wayland_resource(wl_surface);
            if let Some(pos) = elements.iter().position(|e| e.id() == &target_id) {
                elements.insert(pos, OutputElement::Memory(elem));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ssd_hit_testing_matches_glass_plates_and_traffic_lights() {
        for colored in [false, true] {
            let mut mgr = DecorationManager::default();
            mgr.appearance.colored_window_controls = colored;
            let layout = ssd_controls_layout(mgr.appearance);
            assert_eq!(
                mgr.hit_button(layout.close_rect.0 + 11, layout.close_rect.1 + 11),
                Some(TitlebarButton::Close)
            );
            let min_r = layout.minimize_rect.unwrap();
            assert_eq!(
                mgr.hit_button(min_r.0 + 11, min_r.1 + 11),
                Some(TitlebarButton::Minimize)
            );
            let max_r = layout.maximize_rect.unwrap();
            assert_eq!(
                mgr.hit_button(max_r.0 + 11, max_r.1 + 11),
                Some(TitlebarButton::Maximize)
            );
            assert_eq!(mgr.hit_button(300, 18), None);
        }
    }
}
