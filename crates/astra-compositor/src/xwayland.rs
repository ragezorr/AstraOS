use std::os::unix::io::OwnedFd;
use std::process::Stdio;

use smithay::{
    desktop::Window,
    input::pointer::{Focus, GrabStartData as PointerGrabStartData},
    reexports::{
        calloop::LoopHandle,
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
    wayland::{
        seat::WaylandFocus,
        selection::{
            SelectionTarget,
            data_device::{
                clear_data_device_selection, request_data_device_client_selection,
                set_data_device_selection,
            },
        },
        xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    },
    xwayland::{
        X11Surface, X11Wm, XWayland, XWaylandClientData, XWaylandEvent, XwmHandler,
        xwm::{Reorder, ResizeEdge as XwmResizeEdge, XwmId},
    },
};

use crate::{
    CalloopData,
    grabs::{MoveSurfaceGrab, ResizeEdge, ResizeSurfaceGrab},
    state::{Astra, work_area},
};

fn map_x11_resize_edge(edge: XwmResizeEdge) -> ResizeEdge {
    match edge {
        XwmResizeEdge::Top => ResizeEdge::TOP,
        XwmResizeEdge::Bottom => ResizeEdge::BOTTOM,
        XwmResizeEdge::Left => ResizeEdge::LEFT,
        XwmResizeEdge::TopLeft => ResizeEdge::TOP_LEFT,
        XwmResizeEdge::BottomLeft => ResizeEdge::BOTTOM_LEFT,
        XwmResizeEdge::Right => ResizeEdge::RIGHT,
        XwmResizeEdge::TopRight => ResizeEdge::TOP_RIGHT,
        XwmResizeEdge::BottomRight => ResizeEdge::BOTTOM_RIGHT,
    }
}

impl Astra {
    pub fn init_xwayland(&mut self, loop_handle: LoopHandle<'static, CalloopData>) {
        if self.greeter_mode || std::env::var_os("ASTRA_DISABLE_XWAYLAND").is_some() {
            return;
        }
        let (xwayland, client) = match XWayland::spawn(
            &self.display_handle,
            None,
            std::iter::empty::<(String, String)>(),
            true,
            Stdio::null(),
            Stdio::null(),
            |_| (),
        ) {
            Ok(res) => res,
            Err(err) => {
                eprintln!("AstraOS XWayland disabled (could not spawn Xwayland): {err}");
                return;
            }
        };

        let wm_handle = loop_handle.clone();
        if let Err(err) = loop_handle.insert_source(xwayland, move |event, _, data| match event {
            XWaylandEvent::Ready {
                x11_socket,
                display_number,
            } => match X11Wm::start_wm(wm_handle.clone(), x11_socket, client.clone()) {
                Ok(wm) => {
                    data.state.xwm = Some(wm);
                    data.state.xdisplay = Some(display_number);
                    data.state.publish_activation_environment();
                }
                Err(err) => {
                    eprintln!("AstraOS could not start X11 WM: {err}");
                }
            },
            XWaylandEvent::Error => {
                eprintln!("AstraOS XWayland exited during startup");
                data.state.xwm = None;
                data.state.xdisplay = None;
            }
        }) {
            eprintln!("AstraOS could not register XWayland event source: {err}");
        }
    }

    fn find_x11_window(&self, surface: &X11Surface) -> Option<Window> {
        self.space
            .elements()
            .find(|w| w.x11_surface() == Some(surface))
            .cloned()
    }

    fn remove_x11_window(&mut self, surface: &X11Surface) {
        self.decorations.remove_x11(surface.window_id());
        if let Some(wl) = surface.wl_surface() {
            self.decorations.remove(&wl);
        }
        self.dock
            .minimized
            .retain(|(w, _)| w.x11_surface() != Some(surface));
        if let Some(window) = self.find_x11_window(surface) {
            let was_focused = self
                .seat
                .get_keyboard()
                .and_then(|kb| kb.current_focus())
                .is_some_and(|focus| window.wl_surface().is_some_and(|s| s.as_ref() == &focus));
            self.space.unmap_elem(&window);
            if was_focused {
                self.restore_window_focus();
            }
            self.needs_redraw = true;
        }
        self.dock_changed();
    }
}

impl XWaylandShellHandler for Astra {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xwayland_shell_state
    }

    fn surface_associated(&mut self, _xwm: XwmId, surface: WlSurface, window: X11Surface) {
        if !window.is_override_redirect() && window.is_decorated() {
            self.decorations.set_decorated(&surface, true);
        }
        if let Some(mapped) = self.find_x11_window(&window)
            && self.space.elements().last() == Some(&mapped)
            && !self.lock_active
            && let Some(keyboard) = self.seat.get_keyboard()
        {
            keyboard.set_focus(self, Some(surface), SERIAL_COUNTER.next_serial());
        }
        self.needs_redraw = true;
        self.dock_changed();
    }
}

impl XwmHandler for Astra {
    fn xwm_state(&mut self, _xwm: XwmId) -> &mut X11Wm {
        self.xwm
            .as_mut()
            .expect("X11Wm state requested while inactive")
    }

    fn new_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn new_override_redirect_window(&mut self, _xwm: XwmId, _window: X11Surface) {}

    fn map_window_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if window.set_mapped(true).is_err() {
            return;
        }
        let mut geo = window.geometry();
        let decorated = !window.is_override_redirect() && window.is_decorated();
        if decorated && let Some(wl) = window.wl_surface() {
            self.decorations.set_decorated(&wl, true);
        }
        let top_inset = if decorated && !window.is_fullscreen() {
            crate::decoration::TITLEBAR_HEIGHT
        } else {
            0
        };
        if let Some(area) = work_area(&self.space) {
            if geo.loc.x == 0 && geo.loc.y == 0 {
                let offset = (self.space.elements().count() % 6) as i32 * 24;
                geo.loc = Point::from((
                    area.loc.x + 50 + offset,
                    area.loc.y + 24 + top_inset + offset,
                ));
            } else {
                geo.loc.x = geo.loc.x.max(area.loc.x);
                geo.loc.y = geo.loc.y.max(area.loc.y + top_inset);
            }
        }
        let _ = window.configure(geo);
        let mapped = Window::new_x11_window(window);
        self.space.map_element(mapped.clone(), geo.loc, true);
        if !self.lock_active {
            self.focus_window(&mapped, SERIAL_COUNTER.next_serial());
        }
        self.dock_changed();
        self.needs_redraw = true;
    }

    fn mapped_override_redirect_window(&mut self, _xwm: XwmId, window: X11Surface) {
        let loc = window.geometry().loc;
        let mapped = Window::new_x11_window(window);
        self.space.map_element(mapped, loc, false);
        self.needs_redraw = true;
    }

    fn unmapped_window(&mut self, _xwm: XwmId, window: X11Surface) {
        self.remove_x11_window(&window);
        if !window.is_override_redirect() {
            let _ = window.set_mapped(false);
        }
    }

    fn destroyed_window(&mut self, _xwm: XwmId, window: X11Surface) {
        self.remove_x11_window(&window);
    }

    fn configure_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _reorder: Option<Reorder>,
    ) {
        let mut geo = window.geometry();
        if let Some(x) = x {
            geo.loc.x = x;
        }
        if let Some(y) = y {
            geo.loc.y = y;
        }
        if let Some(w) = w {
            geo.size.w = w.max(1) as i32;
        }
        if let Some(h) = h {
            geo.size.h = h.max(1) as i32;
        }
        if !window.is_override_redirect()
            && !window.is_fullscreen()
            && let Some(area) = work_area(&self.space)
        {
            let top_inset = if window.is_decorated() {
                crate::decoration::TITLEBAR_HEIGHT
            } else {
                0
            };
            geo.loc.x = geo.loc.x.max(area.loc.x);
            geo.loc.y = geo.loc.y.max(area.loc.y + top_inset);
        }
        let _ = window.configure(geo);
        if let Some(mapped) = self.find_x11_window(&window)
            && (x.is_some() || y.is_some())
        {
            self.space.map_element(mapped, geo.loc, false);
        }
        self.needs_redraw = true;
    }

    fn configure_notify(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        geometry: Rectangle<i32, Logical>,
        _above: Option<u32>,
    ) {
        if let Some(mapped) = self.find_x11_window(&window)
            && self.space.element_location(&mapped) != Some(geometry.loc)
        {
            self.space.map_element(mapped, geometry.loc, false);
        }
        self.needs_redraw = true;
    }

    fn property_notify(
        &mut self,
        _xwm: XwmId,
        _window: X11Surface,
        _property: smithay::xwayland::xwm::WmWindowProperty,
    ) {
        self.needs_redraw = true;
        self.dock_changed();
    }

    fn maximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(mapped) = self.find_x11_window(&window) {
            self.maximize_window_elem(&mapped);
        }
    }

    fn unmaximize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(mapped) = self.find_x11_window(&window) {
            self.unmaximize_window_elem(&mapped);
        }
    }

    fn fullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        let output_geo = self
            .space
            .outputs()
            .next()
            .and_then(|output| self.space.output_geometry(output))
            .unwrap_or_else(|| Rectangle::from_size((1280, 800).into()));
        let _ = window.set_fullscreen(true);
        let _ = window.configure(output_geo);
        if let Some(mapped) = self.find_x11_window(&window) {
            self.space.map_element(mapped, output_geo.loc, true);
        }
        self.needs_redraw = true;
    }

    fn unfullscreen_request(&mut self, _xwm: XwmId, window: X11Surface) {
        let _ = window.set_fullscreen(false);
        if let Some(mapped) = self.find_x11_window(&window) {
            self.reflow_windows();
            let loc = self.space.element_location(&mapped).unwrap_or_default();
            let size = window.geometry().size;
            let _ = window.configure(Rectangle::new(loc, size));
        }
        self.needs_redraw = true;
    }

    fn minimize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some(mapped) = self.find_x11_window(&window) {
            self.minimize_window_elem(&mapped);
        }
    }

    fn unminimize_request(&mut self, _xwm: XwmId, window: X11Surface) {
        if let Some((idx, _)) = self
            .dock
            .minimized
            .iter()
            .enumerate()
            .find(|(_, (w, _))| w.x11_surface() == Some(&window))
        {
            let restored = self.restore_minimized_at(idx);
            self.reflow_windows();
            self.focus_window(&restored, SERIAL_COUNTER.next_serial());
            self.dock_changed();
        }
    }

    fn resize_request(
        &mut self,
        _xwm: XwmId,
        window: X11Surface,
        button: u32,
        resize_edge: XwmResizeEdge,
    ) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        if pointer.is_grabbed() {
            return;
        }
        let Some(mapped) = self.find_x11_window(&window) else {
            return;
        };
        let Some(initial_loc) = self.space.element_location(&mapped) else {
            return;
        };
        let initial_rect = Rectangle::new(initial_loc, window.geometry().size);
        let edges = map_x11_resize_edge(resize_edge);
        let serial = SERIAL_COUNTER.next_serial();
        let grab = ResizeSurfaceGrab::start(
            PointerGrabStartData {
                focus: None,
                button,
                location: pointer.current_location(),
            },
            mapped,
            edges,
            initial_rect,
        );
        self.grab_cursor = Some(crate::cursor::resize_edge_cursor(edges));
        pointer.set_grab(self, grab, serial, Focus::Clear);
    }

    fn move_request(&mut self, _xwm: XwmId, window: X11Surface, button: u32) {
        let Some(pointer) = self.seat.get_pointer() else {
            return;
        };
        if pointer.is_grabbed() {
            return;
        }
        let Some(mapped) = self.find_x11_window(&window) else {
            return;
        };
        let pointer_loc = pointer.current_location();
        let initial_window_location =
            if window.is_maximized() || self.decorations.is_x11_snapped(window.window_id()) {
                self.restore_window_elem_for_drag(&mapped, pointer_loc)
                    .or_else(|| self.space.element_location(&mapped))
                    .unwrap_or_default()
            } else {
                self.space.element_location(&mapped).unwrap_or_default()
            };
        let serial = SERIAL_COUNTER.next_serial();
        let grab = MoveSurfaceGrab {
            start_data: PointerGrabStartData {
                focus: None,
                button,
                location: pointer_loc,
            },
            window: mapped,
            initial_window_location,
            moved: false,
        };
        self.grab_cursor = Some(astra_ui::CursorShape::Grabbing);
        pointer.set_grab(self, grab, serial, Focus::Clear);
    }

    fn allow_selection_access(&mut self, _xwm: XwmId, selection: SelectionTarget) -> bool {
        if selection != SelectionTarget::Clipboard {
            return false;
        }
        self.seat
            .get_keyboard()
            .and_then(|kb| kb.current_focus())
            .and_then(|focus| self.display_handle.get_client(focus.id()).ok())
            .is_some_and(|client| client.get_data::<XWaylandClientData>().is_some())
    }

    fn send_selection(
        &mut self,
        _xwm: XwmId,
        selection: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        if selection == SelectionTarget::Clipboard {
            let _ = request_data_device_client_selection(&self.seat, mime_type, fd);
        }
    }

    fn new_selection(&mut self, _xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        if selection == SelectionTarget::Clipboard {
            set_data_device_selection(&self.display_handle, &self.seat, mime_types, ());
        }
    }

    fn cleared_selection(&mut self, _xwm: XwmId, selection: SelectionTarget) {
        if selection == SelectionTarget::Clipboard {
            clear_data_device_selection(&self.display_handle, &self.seat);
        }
    }
}

impl XWaylandShellHandler for CalloopData {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.state.xwayland_shell_state
    }

    fn surface_associated(&mut self, xwm: XwmId, surface: WlSurface, window: X11Surface) {
        self.state.surface_associated(xwm, surface, window);
    }
}

impl XwmHandler for CalloopData {
    fn xwm_state(&mut self, xwm: XwmId) -> &mut X11Wm {
        self.state.xwm_state(xwm)
    }

    fn new_window(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.new_window(xwm, window);
    }

    fn new_override_redirect_window(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.new_override_redirect_window(xwm, window);
    }

    fn map_window_request(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.map_window_request(xwm, window);
    }

    fn mapped_override_redirect_window(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.mapped_override_redirect_window(xwm, window);
    }

    fn unmapped_window(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.unmapped_window(xwm, window);
    }

    fn destroyed_window(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.destroyed_window(xwm, window);
    }

    fn configure_request(
        &mut self,
        xwm: XwmId,
        window: X11Surface,
        x: Option<i32>,
        y: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        reorder: Option<Reorder>,
    ) {
        self.state
            .configure_request(xwm, window, x, y, w, h, reorder);
    }

    fn configure_notify(
        &mut self,
        xwm: XwmId,
        window: X11Surface,
        geometry: Rectangle<i32, Logical>,
        above: Option<u32>,
    ) {
        self.state.configure_notify(xwm, window, geometry, above);
    }

    fn property_notify(
        &mut self,
        xwm: XwmId,
        window: X11Surface,
        property: smithay::xwayland::xwm::WmWindowProperty,
    ) {
        self.state.property_notify(xwm, window, property);
    }

    fn maximize_request(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.maximize_request(xwm, window);
    }

    fn unmaximize_request(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.unmaximize_request(xwm, window);
    }

    fn fullscreen_request(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.fullscreen_request(xwm, window);
    }

    fn unfullscreen_request(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.unfullscreen_request(xwm, window);
    }

    fn minimize_request(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.minimize_request(xwm, window);
    }

    fn unminimize_request(&mut self, xwm: XwmId, window: X11Surface) {
        self.state.unminimize_request(xwm, window);
    }

    fn resize_request(
        &mut self,
        xwm: XwmId,
        window: X11Surface,
        button: u32,
        resize_edge: XwmResizeEdge,
    ) {
        self.state.resize_request(xwm, window, button, resize_edge);
    }

    fn move_request(&mut self, xwm: XwmId, window: X11Surface, button: u32) {
        self.state.move_request(xwm, window, button);
    }

    fn allow_selection_access(&mut self, xwm: XwmId, selection: SelectionTarget) -> bool {
        self.state.allow_selection_access(xwm, selection)
    }

    fn send_selection(
        &mut self,
        xwm: XwmId,
        selection: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        self.state.send_selection(xwm, selection, mime_type, fd);
    }

    fn new_selection(&mut self, xwm: XwmId, selection: SelectionTarget, mime_types: Vec<String>) {
        self.state.new_selection(xwm, selection, mime_types);
    }

    fn cleared_selection(&mut self, xwm: XwmId, selection: SelectionTarget) {
        self.state.cleared_selection(xwm, selection);
    }
}
