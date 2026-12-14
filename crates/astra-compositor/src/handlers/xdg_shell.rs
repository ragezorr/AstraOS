use smithay::{
    delegate_xdg_decoration, delegate_xdg_shell,
    desktop::{
        PopupKind, PopupManager, Space, Window, find_popup_root_surface, get_popup_toplevel_coords,
    },
    input::{
        Seat,
        pointer::{Focus, GrabStartData as PointerGrabStartData},
    },
    reexports::{
        wayland_protocols::xdg::{
            decoration::zv1::server::zxdg_toplevel_decoration_v1::Mode as DecorationMode,
            shell::server::xdg_toplevel,
        },
        wayland_server::{
            Resource,
            protocol::{wl_output, wl_seat, wl_surface::WlSurface},
        },
    },
    utils::{Rectangle, SERIAL_COUNTER, Serial},
    wayland::{
        compositor::with_states,
        shell::xdg::{
            PopupSurface, PositionerState, ToplevelSurface, XdgShellHandler, XdgShellState,
            XdgToplevelSurfaceData, decoration::XdgDecorationHandler,
        },
    },
};

use crate::{
    decoration::surface_title_and_states,
    grabs::{MoveSurfaceGrab, ResizeSurfaceGrab},
    state::{Astra, work_area},
};

impl XdgShellHandler for Astra {
    fn xdg_shell_state(&mut self) -> &mut XdgShellState {
        &mut self.xdg_shell_state
    }

    fn new_toplevel(&mut self, surface: ToplevelSurface) {
        let focus = surface.wl_surface().clone();
        let window = Window::new_wayland_window(surface);
        let offset = (self.space.elements().count() % 6) as i32 * 24;
        let origin = work_area(&self.space).map_or_else(Default::default, |area| area.loc);
        self.space.map_element(
            window,
            (origin.x + 50 + offset, origin.y + 24 + offset),
            true,
        );
        if !self.lock_active
            && let Some(keyboard) = self.seat.get_keyboard()
        {
            keyboard.set_focus(self, Some(focus), SERIAL_COUNTER.next_serial());
        }
        self.dock_changed();
    }

    fn app_id_changed(&mut self, surface: ToplevelSurface) {
        self.dock_app_id_changed(&surface);
    }

    fn title_changed(&mut self, _surface: ToplevelSurface) {
        self.needs_redraw = true;
        self.dock_changed();
    }

    fn minimize_request(&mut self, surface: ToplevelSurface) {
        self.minimize_dock_window(&surface);
    }

    fn new_popup(&mut self, surface: PopupSurface, _positioner: PositionerState) {
        self.unconstrain_popup(&surface);
        let _ = self.popups.track_popup(PopupKind::Xdg(surface));
    }

    fn reposition_request(
        &mut self,
        surface: PopupSurface,
        positioner: PositionerState,
        token: u32,
    ) {
        surface.with_pending_state(|state| {
            let geometry = positioner.get_geometry();
            state.geometry = geometry;
            state.positioner = positioner;
        });
        self.unconstrain_popup(&surface);
        surface.send_repositioned(token);
    }

    fn move_request(&mut self, surface: ToplevelSurface, seat: wl_seat::WlSeat, serial: Serial) {
        let Some(seat) = Seat::from_resource(&seat) else {
            return;
        };

        let wl_surface = surface.wl_surface();

        if let Some(start_data) = check_grab(&seat, wl_surface, serial) {
            let Some(pointer) = seat.get_pointer() else {
                return;
            };

            let Some(window) = self
                .space
                .elements()
                .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == wl_surface))
                .cloned()
            else {
                return;
            };
            let (_, maximized, _) = surface_title_and_states(wl_surface);
            let initial_window_location = if maximized {
                self.restore_window_for_drag(&surface, start_data.location)
                    .or_else(|| self.space.element_location(&window))
            } else {
                self.space.element_location(&window)
            };
            let Some(initial_window_location) = initial_window_location else {
                return;
            };

            let grab = MoveSurfaceGrab {
                start_data,
                window,
                initial_window_location,
            };

            self.grab_cursor = Some(astra_ui::CursorShape::Grabbing);
            pointer.set_grab(self, grab, serial, Focus::Clear);
        }
    }

    fn resize_request(
        &mut self,
        surface: ToplevelSurface,
        seat: wl_seat::WlSeat,
        serial: Serial,
        edges: xdg_toplevel::ResizeEdge,
    ) {
        let Some(seat) = Seat::from_resource(&seat) else {
            return;
        };

        let wl_surface = surface.wl_surface();

        if let Some(start_data) = check_grab(&seat, wl_surface, serial) {
            let Some(pointer) = seat.get_pointer() else {
                return;
            };

            let Some(window) = self
                .space
                .elements()
                .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == wl_surface))
                .cloned()
            else {
                return;
            };
            let Some(initial_window_location) = self.space.element_location(&window) else {
                return;
            };
            let initial_window_size = window.geometry().size;

            surface.with_pending_state(|state| {
                state.states.set(xdg_toplevel::State::Resizing);
            });

            surface.send_pending_configure();

            let resize_edges: crate::grabs::ResizeEdge = edges.into();
            let grab = ResizeSurfaceGrab::start(
                start_data,
                window,
                resize_edges,
                Rectangle::new(initial_window_location, initial_window_size),
            );

            self.grab_cursor = Some(crate::cursor::resize_edge_cursor(resize_edges));
            pointer.set_grab(self, grab, serial, Focus::Clear);
        }
    }

    fn grab(&mut self, _surface: PopupSurface, _seat: wl_seat::WlSeat, _serial: Serial) {
        // TODO popup grabs
    }

    fn maximize_request(&mut self, surface: ToplevelSurface) {
        self.maximize_window(&surface);
    }

    fn unmaximize_request(&mut self, surface: ToplevelSurface) {
        self.unmaximize_window(&surface);
    }

    fn fullscreen_request(
        &mut self,
        surface: ToplevelSurface,
        _output: Option<wl_output::WlOutput>,
    ) {
        let output_geo = self
            .space
            .outputs()
            .next()
            .and_then(|output| self.space.output_geometry(output))
            .unwrap_or_else(|| Rectangle::from_size((1280, 800).into()));
        surface.with_pending_state(|state| {
            state.states.set(xdg_toplevel::State::Fullscreen);
            state.size = Some(output_geo.size);
        });
        let window = self
            .space
            .elements()
            .find(|w| w.toplevel().is_some_and(|t| t == &surface))
            .cloned();
        if let Some(window) = window {
            self.space.map_element(window, output_geo.loc, true);
        }
        surface.send_pending_configure();
        self.needs_redraw = true;
    }

    fn unfullscreen_request(&mut self, surface: ToplevelSurface) {
        surface.with_pending_state(|state| {
            state.states.unset(xdg_toplevel::State::Fullscreen);
            state.size = None;
        });
        self.reflow_windows();
        surface.send_pending_configure();
        self.needs_redraw = true;
    }

    fn toplevel_destroyed(&mut self, surface: ToplevelSurface) {
        self.decorations.remove(surface.wl_surface());
        self.forget_dock_window(&surface);
        let window = self
            .space
            .elements()
            .find(|window| {
                window
                    .toplevel()
                    .is_some_and(|toplevel| toplevel.wl_surface() == surface.wl_surface())
            })
            .cloned();
        if let Some(window) = window {
            self.space.unmap_elem(&window);
            self.needs_redraw = true;
        }
    }
}

impl XdgDecorationHandler for Astra {
    fn new_decoration(&mut self, toplevel: ToplevelSurface) {
        self.decorations.set_decorated(toplevel.wl_surface(), true);
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(DecorationMode::ServerSide);
        });
        self.reflow_windows();
        toplevel.send_pending_configure();
        self.needs_redraw = true;
    }

    fn request_mode(&mut self, toplevel: ToplevelSurface, mode: DecorationMode) {
        let server_side = mode != DecorationMode::ClientSide;
        self.decorations
            .set_decorated(toplevel.wl_surface(), server_side);
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(if server_side {
                DecorationMode::ServerSide
            } else {
                DecorationMode::ClientSide
            });
        });
        self.reflow_windows();
        toplevel.send_pending_configure();
        self.needs_redraw = true;
    }

    fn unset_mode(&mut self, toplevel: ToplevelSurface) {
        self.decorations.set_decorated(toplevel.wl_surface(), true);
        toplevel.with_pending_state(|state| {
            state.decoration_mode = Some(DecorationMode::ServerSide);
        });
        self.reflow_windows();
        toplevel.send_pending_configure();
        self.needs_redraw = true;
    }
}

// Xdg Shell & Decoration
delegate_xdg_shell!(Astra);
delegate_xdg_decoration!(Astra);

fn check_grab(
    seat: &Seat<Astra>,
    surface: &WlSurface,
    serial: Serial,
) -> Option<PointerGrabStartData<Astra>> {
    let pointer = seat.get_pointer()?;

    // Check that this surface has a click grab.
    if !pointer.has_grab(serial) {
        return None;
    }

    let start_data = pointer.grab_start_data()?;

    let (focus, _) = start_data.focus.as_ref()?;
    // If the focus was for a different surface, ignore the request.
    if !focus.id().same_client_as(&surface.id()) {
        return None;
    }

    Some(start_data)
}

/// Should be called on `WlSurface::commit`
pub fn handle_commit(popups: &mut PopupManager, space: &mut Space<Window>, surface: &WlSurface) {
    // Handle toplevel commits.
    let maybe_window = space
        .elements()
        .find(|w| w.toplevel().unwrap().wl_surface() == surface)
        .cloned();
    if let Some(window) = maybe_window {
        let (initial_configure_sent, app_id) = with_states(surface, |states| {
            let data = states
                .data_map
                .get::<XdgToplevelSurfaceData>()
                .unwrap()
                .lock()
                .unwrap();
            (data.initial_configure_sent, data.app_id.clone())
        });

        if !initial_configure_sent {
            if app_id.as_deref() == Some("org.astraos.Installer")
                && let Some(area) = work_area(space)
            {
                let x = area.loc.x + (area.size.w - 900).max(0) / 2;
                let y = area.loc.y + (area.size.h - 640).max(0) / 2;
                space.map_element(window.clone(), (x, y), true);
            }
            if let Some(toplevel) = window.toplevel() {
                toplevel.send_configure();
            }
        }
    }

    // Handle popup commits.
    popups.commit(surface);
    if let Some(popup) = popups.find_popup(surface) {
        match popup {
            PopupKind::Xdg(ref xdg) => {
                if !xdg.is_initial_configure_sent() {
                    let _ = xdg.send_configure();
                }
            }
            PopupKind::InputMethod(ref _input_method) => {}
        }
    }
}

impl Astra {
    pub(crate) fn unconstrain_popup(&self, popup: &PopupSurface) {
        let Ok(root) = find_popup_root_surface(&PopupKind::Xdg(popup.clone())) else {
            return;
        };
        let Some(window) = self
            .space
            .elements()
            .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == &root))
        else {
            return;
        };

        let Some(output) = self.space.outputs().next() else {
            return;
        };
        let Some(output_geo) = self.space.output_geometry(output) else {
            return;
        };
        let Some(window_geo) = self.space.element_geometry(window) else {
            return;
        };

        // The target geometry for the positioner should be relative to its parent's geometry, so
        // we will compute that here.
        let mut target = output_geo;
        target.loc -= get_popup_toplevel_coords(&PopupKind::Xdg(popup.clone()));
        target.loc -= window_geo.loc;

        popup.with_pending_state(|state| {
            state.geometry = state.positioner.get_unconstrained_geometry(target);
        });
    }
}
