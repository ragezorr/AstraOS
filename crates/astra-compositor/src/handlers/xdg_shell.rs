use smithay::{
    delegate_xdg_decoration, delegate_xdg_shell,
    desktop::{
        PopupKeyboardGrab, PopupKind, PopupManager, PopupPointerGrab, PopupUngrabStrategy, Space,
        Window, find_popup_root_surface, get_popup_toplevel_coords, layer_map_for_output,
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
            let initial_window_location = if maximized || self.is_window_snapped(wl_surface) {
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
                moved: false,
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

    fn grab(&mut self, surface: PopupSurface, seat: wl_seat::WlSeat, serial: Serial) {
        let Some(seat) = Seat::from_resource(&seat) else {
            return;
        };
        let popup = PopupKind::Xdg(surface);
        let Ok(root) = find_popup_root_surface(&popup) else {
            return;
        };
        if self.lock_active {
            let _ = PopupManager::dismiss_popup(&root, &popup);
            return;
        }
        let valid_root = self
            .space
            .elements()
            .any(|w| w.toplevel().is_some_and(|t| t.wl_surface() == &root))
            || self.space.outputs().any(|output| {
                layer_map_for_output(output)
                    .layers()
                    .any(|layer| layer.wl_surface() == &root)
            });
        if !valid_root {
            let _ = PopupManager::dismiss_popup(&root, &popup);
            return;
        }

        let Ok(mut grab) = self.popups.grab_popup(root, popup, &seat, serial) else {
            return;
        };

        if let Some(keyboard) = seat.get_keyboard() {
            if keyboard.is_grabbed()
                && !(keyboard.has_grab(serial)
                    || grab
                        .previous_serial()
                        .is_some_and(|prev| keyboard.has_grab(prev)))
            {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            keyboard.set_focus(self, grab.current_grab(), serial);
            keyboard.set_grab(self, PopupKeyboardGrab::new(&grab), serial);
        }

        if let Some(pointer) = seat.get_pointer() {
            if pointer.is_grabbed()
                && !(pointer.has_grab(serial)
                    || grab
                        .previous_serial()
                        .is_some_and(|prev| pointer.has_grab(prev)))
            {
                grab.ungrab(PopupUngrabStrategy::All);
                return;
            }
            pointer.set_grab(self, PopupPointerGrab::new(&grab), serial, Focus::Keep);
        }
    }

    fn popup_destroyed(&mut self, _surface: PopupSurface) {
        self.needs_redraw = true;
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
        .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == surface))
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
        space.refresh();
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
        let Some(output) = self.space.outputs().next() else {
            return;
        };
        let Some(output_geo) = self.space.output_geometry(output) else {
            return;
        };
        let parent_geo = if let Some(window) = self
            .space
            .elements()
            .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == &root))
        {
            self.space.element_geometry(window)
        } else {
            let map = layer_map_for_output(output);
            map.layers()
                .find(|layer| layer.wl_surface() == &root)
                .and_then(|layer| map.layer_geometry(layer))
                .map(|mut geo| {
                    geo.loc += output_geo.loc;
                    geo
                })
        };
        let Some(window_geo) = parent_geo else {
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

#[cfg(test)]
mod tests {
    use std::{
        collections::HashMap,
        io::{Read, Write},
        os::unix::net::UnixStream,
        sync::Arc,
        time::Duration,
    };

    use smithay::{
        backend::input::ButtonState,
        input::pointer::{ButtonEvent, MotionEvent},
        output::Mode as OutputMode,
        reexports::{
            calloop::EventLoop,
            wayland_server::Display,
        },
        utils::{SERIAL_COUNTER, Transform},
    };

    use crate::{
        CalloopData,
        state::{Astra, ClientState, TEST_ENV_LOCK},
        test_calloop_data,
    };

    struct WireClient {
        stream: UnixStream,
        next_id: u32,
        globals: HashMap<String, (u32, u32)>,
        events: Vec<(u32, u16, Vec<u8>)>,
    }

    impl WireClient {
        fn new(stream: UnixStream) -> Self {
            stream
                .set_read_timeout(Some(Duration::from_millis(20)))
                .unwrap();
            Self {
                stream,
                next_id: 2,
                globals: HashMap::new(),
                events: Vec::new(),
            }
        }

        fn alloc_id(&mut self) -> u32 {
            let id = self.next_id;
            self.next_id += 1;
            id
        }

        fn send(&mut self, obj: u32, opcode: u16, payload: &[u8]) {
            let size = (8 + payload.len()) as u32;
            let mut msg = Vec::with_capacity(size as usize);
            msg.extend_from_slice(&obj.to_ne_bytes());
            msg.extend_from_slice(&((size << 16) | u32::from(opcode)).to_ne_bytes());
            msg.extend_from_slice(payload);
            self.stream.write_all(&msg).unwrap();
        }

        fn encode_str(s: &str) -> Vec<u8> {
            let len = (s.len() + 1) as u32;
            let padded = (len as usize + 3) & !3;
            let mut out = Vec::with_capacity(4 + padded);
            out.extend_from_slice(&len.to_ne_bytes());
            out.extend_from_slice(s.as_bytes());
            out.resize(4 + padded, 0);
            out
        }

        fn decode_str(payload: &[u8]) -> (&str, &[u8]) {
            let len = u32::from_ne_bytes(payload[..4].try_into().unwrap()) as usize;
            let padded = (len + 3) & !3;
            let text = std::str::from_utf8(&payload[4..4 + len - 1]).unwrap();
            (text, &payload[4 + padded..])
        }

        fn bind_global(&mut self, iface: &str, version: u32) -> u32 {
            let &(name, max_ver) = self
                .globals
                .get(iface)
                .unwrap_or_else(|| panic!("missing global {iface}"));
            let id = self.alloc_id();
            let mut p = Vec::new();
            p.extend_from_slice(&name.to_ne_bytes());
            p.extend_from_slice(&Self::encode_str(iface));
            p.extend_from_slice(&version.min(max_ver).to_ne_bytes());
            p.extend_from_slice(&id.to_ne_bytes());
            self.send(2, 0, &p); // wl_registry.bind
            id
        }

        fn pump(&mut self, event_loop: &mut EventLoop<'static, CalloopData>, data: &mut CalloopData) {
            for _ in 0..3 {
                event_loop
                    .dispatch(Some(Duration::from_millis(5)), data)
                    .unwrap();
                data.state.popups.cleanup();
                data.state.display_handle.flush_clients().unwrap();
                let mut hdr = [0u8; 8];
                loop {
                    match self.stream.read_exact(&mut hdr) {
                        Ok(()) => {
                            let obj = u32::from_ne_bytes(hdr[..4].try_into().unwrap());
                            let word = u32::from_ne_bytes(hdr[4..8].try_into().unwrap());
                            let size = (word >> 16) as usize;
                            let opcode = (word & 0xffff) as u16;
                            let mut payload = vec![0u8; size - 8];
                            if !payload.is_empty() {
                                self.stream.read_exact(&mut payload).unwrap();
                            }
                            if obj == 1 && opcode == 0 {
                                let err_obj = u32::from_ne_bytes(payload[..4].try_into().unwrap());
                                let err_code = u32::from_ne_bytes(payload[4..8].try_into().unwrap());
                                let (msg, _) = Self::decode_str(&payload[8..]);
                                panic!(
                                    "wl_display.error on object {err_obj} code {err_code}: {msg}"
                                );
                            } else if obj == 2 && opcode == 0 {
                                let name = u32::from_ne_bytes(payload[..4].try_into().unwrap());
                                let (iface, rest) = Self::decode_str(&payload[4..]);
                                let ver = u32::from_ne_bytes(rest[..4].try_into().unwrap());
                                self.globals.insert(iface.to_owned(), (name, ver));
                            } else {
                                self.events.push((obj, opcode, payload));
                            }
                        }
                        Err(err)
                            if matches!(
                                err.kind(),
                                std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                            ) =>
                        {
                            break;
                        }
                        Err(err) => panic!("unexpected wire read error: {err}"),
                    }
                }
            }
        }

        fn take_xdg_configure_serial(&mut self, xdg_surface_id: u32) -> u32 {
            let pos = self
                .events
                .iter()
                .position(|(obj, op, _)| *obj == xdg_surface_id && *op == 0)
                .expect("expected xdg_surface.configure");
            let (_, _, payload) = self.events.remove(pos);
            u32::from_ne_bytes(payload[..4].try_into().unwrap())
        }

        fn has_popup_done(&self, popup_id: u32) -> bool {
            self.events
                .iter()
                .any(|(obj, op, _)| *obj == popup_id && *op == 1)
        }
    }

    struct TestEnv {
        runtime: std::path::PathBuf,
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for TestEnv {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.runtime);
        }
    }

    fn setup_compositor() -> (TestEnv, EventLoop<'static, CalloopData>, CalloopData) {
        let guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let runtime =
            std::env::temp_dir().join(format!("astra-popup-grab-test-{}", std::process::id()));
        std::fs::create_dir_all(&runtime).unwrap();
        // SAFETY: serialized by TEST_ENV_LOCK.
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", &runtime);
        }
        let mut event_loop = EventLoop::try_new().unwrap();
        let display = Display::new().unwrap();
        let mut state = Astra::new(&mut event_loop, display, None, false).unwrap();
        state.map_output(
            "Test-1",
            OutputMode {
                size: (1280, 800).into(),
                refresh: 60_000,
            },
            Transform::Normal,
        );
        (
            TestEnv {
                runtime,
                _guard: guard,
            },
            event_loop,
            test_calloop_data(state),
        )
    }

    struct ClientObjects {
        compositor: u32,
        wm_base: u32,
        seat: u32,
        spb: u32,
        viewporter: u32,
    }

    fn connect_wire_client(
        event_loop: &mut EventLoop<'static, CalloopData>,
        data: &mut CalloopData,
    ) -> (WireClient, ClientObjects) {
        let (client_sock, server_sock) = UnixStream::pair().unwrap();
        data.state
            .display_handle
            .insert_client(server_sock, Arc::new(ClientState::default()))
            .unwrap();
        let mut client = WireClient::new(client_sock);
        let reg = client.alloc_id();
        assert_eq!(reg, 2);
        client.send(1, 1, &reg.to_ne_bytes()); // wl_display.get_registry
        client.pump(event_loop, data);

        let compositor = client.bind_global("wl_compositor", 4);
        let wm_base = client.bind_global("xdg_wm_base", 2);
        let seat = client.bind_global("wl_seat", 5);
        let spb = client.bind_global("wp_single_pixel_buffer_manager_v1", 1);
        let viewporter = client.bind_global("wp_viewporter", 1);
        client.pump(event_loop, data);
        (
            client,
            ClientObjects {
                compositor,
                wm_base,
                seat,
                spb,
                viewporter,
            },
        )
    }

    fn attach_sized_buffer(
        client: &mut WireClient,
        objs: &ClientObjects,
        surface: u32,
        w: i32,
        h: i32,
    ) {
        let buf = client.alloc_id();
        let mut p = Vec::new();
        p.extend_from_slice(&buf.to_ne_bytes());
        p.extend_from_slice(&0u32.to_ne_bytes());
        p.extend_from_slice(&0u32.to_ne_bytes());
        p.extend_from_slice(&0u32.to_ne_bytes());
        p.extend_from_slice(&u32::MAX.to_ne_bytes());
        client.send(objs.spb, 1, &p); // create_u32_rgba_buffer

        let vp = client.alloc_id();
        let mut pvp = Vec::new();
        pvp.extend_from_slice(&vp.to_ne_bytes());
        pvp.extend_from_slice(&surface.to_ne_bytes());
        client.send(objs.viewporter, 1, &pvp); // get_viewport

        let mut dst = Vec::new();
        dst.extend_from_slice(&w.to_ne_bytes());
        dst.extend_from_slice(&h.to_ne_bytes());
        client.send(vp, 2, &dst); // wp_viewport.set_destination

        let mut att = Vec::new();
        att.extend_from_slice(&buf.to_ne_bytes());
        att.extend_from_slice(&0i32.to_ne_bytes());
        att.extend_from_slice(&0i32.to_ne_bytes());
        client.send(surface, 1, &att); // wl_surface.attach
    }

    fn create_mapped_toplevel(
        event_loop: &mut EventLoop<'static, CalloopData>,
        data: &mut CalloopData,
        client: &mut WireClient,
        objs: &ClientObjects,
    ) -> (u32, u32) {
        let wl_surf = client.alloc_id();
        client.send(objs.compositor, 0, &wl_surf.to_ne_bytes());
        let xdg_surf = client.alloc_id();
        let mut p = Vec::new();
        p.extend_from_slice(&xdg_surf.to_ne_bytes());
        p.extend_from_slice(&wl_surf.to_ne_bytes());
        client.send(objs.wm_base, 2, &p); // get_xdg_surface
        let toplevel = client.alloc_id();
        client.send(xdg_surf, 1, &toplevel.to_ne_bytes()); // get_toplevel
        client.send(wl_surf, 6, &[]); // commit
        client.pump(event_loop, data);

        let serial = client.take_xdg_configure_serial(xdg_surf);
        client.send(xdg_surf, 4, &serial.to_ne_bytes()); // ack_configure
        attach_sized_buffer(client, objs, wl_surf, 400, 300);
        client.send(wl_surf, 6, &[]); // commit
        client.pump(event_loop, data);
        (wl_surf, xdg_surf)
    }

    fn create_grabbed_popup(
        event_loop: &mut EventLoop<'static, CalloopData>,
        data: &mut CalloopData,
        client: &mut WireClient,
        objs: &ClientObjects,
        parent_xdg: u32,
        rect: (i32, i32, i32, i32, i32, i32),
        grab_serial: u32,
    ) -> (u32, u32, u32) {
        let anchor = (rect.0, rect.1, rect.2, rect.3);
        let size = (rect.4, rect.5);
        let pos = client.alloc_id();
        client.send(objs.wm_base, 1, &pos.to_ne_bytes()); // create_positioner
        let mut sz = Vec::new();
        sz.extend_from_slice(&size.0.to_ne_bytes());
        sz.extend_from_slice(&size.1.to_ne_bytes());
        client.send(pos, 1, &sz); // set_size
        let mut ar = Vec::new();
        ar.extend_from_slice(&anchor.0.to_ne_bytes());
        ar.extend_from_slice(&anchor.1.to_ne_bytes());
        ar.extend_from_slice(&anchor.2.to_ne_bytes());
        ar.extend_from_slice(&anchor.3.to_ne_bytes());
        client.send(pos, 2, &ar); // set_anchor_rect

        let wl_surf = client.alloc_id();
        client.send(objs.compositor, 0, &wl_surf.to_ne_bytes());
        let xdg_surf = client.alloc_id();
        let mut p = Vec::new();
        p.extend_from_slice(&xdg_surf.to_ne_bytes());
        p.extend_from_slice(&wl_surf.to_ne_bytes());
        client.send(objs.wm_base, 2, &p);

        let popup = client.alloc_id();
        let mut gp = Vec::new();
        gp.extend_from_slice(&popup.to_ne_bytes());
        gp.extend_from_slice(&parent_xdg.to_ne_bytes());
        gp.extend_from_slice(&pos.to_ne_bytes());
        client.send(xdg_surf, 2, &gp); // get_popup

        let mut gr = Vec::new();
        gr.extend_from_slice(&objs.seat.to_ne_bytes());
        gr.extend_from_slice(&grab_serial.to_ne_bytes());
        client.send(popup, 1, &gr); // xdg_popup.grab

        client.send(wl_surf, 6, &[]); // initial commit
        client.pump(event_loop, data);

        if let Some(pos) = client
            .events
            .iter()
            .position(|(obj, op, _)| *obj == xdg_surf && *op == 0)
        {
            let (_, _, payload) = client.events.remove(pos);
            let serial = u32::from_ne_bytes(payload[..4].try_into().unwrap());
            client.send(xdg_surf, 4, &serial.to_ne_bytes());
            attach_sized_buffer(client, objs, wl_surf, size.0, size.1);
            client.send(wl_surf, 6, &[]);
            client.pump(event_loop, data);
        }
        (wl_surf, xdg_surf, popup)
    }

    fn simulate_click(state: &mut Astra, pos: (f64, f64)) {
        let pointer = state.seat.get_pointer().unwrap();
        let under = state.surface_under(pos.into());
        pointer.motion(
            state,
            under,
            &MotionEvent {
                location: pos.into(),
                serial: SERIAL_COUNTER.next_serial(),
                time: 10,
            },
        );
        pointer.frame(state);
        pointer.button(
            state,
            &ButtonEvent {
                button: 0x110,
                state: ButtonState::Pressed,
                serial: SERIAL_COUNTER.next_serial(),
                time: 11,
            },
        );
        pointer.frame(state);
        pointer.button(
            state,
            &ButtonEvent {
                button: 0x110,
                state: ButtonState::Released,
                serial: SERIAL_COUNTER.next_serial(),
                time: 12,
            },
        );
        pointer.frame(state);
    }

    #[test]
    fn popup_grab_installs_pointer_and_keyboard_grabs_and_dismisses_on_outside_click() {
        let (_env, mut event_loop, mut data) = setup_compositor();
        let (mut client, objs) = connect_wire_client(&mut event_loop, &mut data);
        let (_top_wl, top_xdg) = create_mapped_toplevel(&mut event_loop, &mut data, &mut client, &objs);

        let top_surface = data
            .state
            .space
            .elements()
            .next()
            .unwrap()
            .toplevel()
            .unwrap()
            .wl_surface()
            .clone();
        let grab_serial: u32 = SERIAL_COUNTER.next_serial().into();

        let (_popup_wl, _popup_xdg, popup_id) = create_grabbed_popup(
            &mut event_loop,
            &mut data,
            &mut client,
            &objs,
            top_xdg,
            (10, 10, 20, 20, 160, 120),
            grab_serial,
        );

        let pointer = data.state.seat.get_pointer().unwrap();
        let keyboard = data.state.seat.get_keyboard().unwrap();
        assert!(pointer.is_grabbed(), "popup grab must grab pointer");
        assert!(keyboard.is_grabbed(), "popup grab must grab keyboard");
        assert_ne!(
            keyboard.current_focus().as_ref(),
            Some(&top_surface),
            "keyboard focus must move to grabbed popup"
        );

        // Popup extends outside or inside: clicking far outside the window/popup must dismiss it.
        simulate_click(&mut data.state, (1100.0, 700.0));
        client.pump(&mut event_loop, &mut data);

        assert!(client.has_popup_done(popup_id), "outside click must send xdg_popup.popup_done");
        assert!(!pointer.is_grabbed(), "pointer grab must end on outside click");
        assert!(!keyboard.is_grabbed(), "keyboard grab must end on outside click");
        assert_eq!(
            keyboard.current_focus().as_ref(),
            Some(&top_surface),
            "keyboard focus must return to root toplevel"
        );
    }

    #[test]
    fn nested_popup_grab_stacks_and_dismisses_both_on_outside_click() {
        let (_env, mut event_loop, mut data) = setup_compositor();
        let (mut client, objs) = connect_wire_client(&mut event_loop, &mut data);
        let (_top_wl, top_xdg) = create_mapped_toplevel(&mut event_loop, &mut data, &mut client, &objs);

        let serial1: u32 = SERIAL_COUNTER.next_serial().into();
        let (_p1_wl, p1_xdg, p1_id) = create_grabbed_popup(
            &mut event_loop,
            &mut data,
            &mut client,
            &objs,
            top_xdg,
            (10, 10, 20, 20, 180, 120),
            serial1,
        );

        let serial2: u32 = SERIAL_COUNTER.next_serial().into();
        let (_p2_wl, _p2_xdg, p2_id) = create_grabbed_popup(
            &mut event_loop,
            &mut data,
            &mut client,
            &objs,
            p1_xdg,
            (150, 20, 20, 20, 140, 100),
            serial2,
        );

        let pointer = data.state.seat.get_pointer().unwrap();
        let keyboard = data.state.seat.get_keyboard().unwrap();
        assert!(pointer.is_grabbed());
        assert!(keyboard.is_grabbed());

        // Clicking outside all popups must dismiss both nested popups.
        simulate_click(&mut data.state, (1100.0, 700.0));
        client.pump(&mut event_loop, &mut data);

        assert!(client.has_popup_done(p2_id), "child popup must receive popup_done");
        assert!(client.has_popup_done(p1_id), "parent popup must receive popup_done");
        assert!(!pointer.is_grabbed());
        assert!(!keyboard.is_grabbed());
    }

    #[test]
    fn popup_extending_outside_parent_window_bounds_receives_pointer_hit_testing() {
        let (_env, mut event_loop, mut data) = setup_compositor();
        let (mut client, objs) = connect_wire_client(&mut event_loop, &mut data);
        let (_top_wl, top_xdg) = create_mapped_toplevel(&mut event_loop, &mut data, &mut client, &objs);

        let win_loc = data
            .state
            .space
            .element_location(data.state.space.elements().next().unwrap())
            .unwrap();
        let serial: u32 = SERIAL_COUNTER.next_serial().into();
        let (popup_wl, _popup_xdg, popup_id) = create_grabbed_popup(
            &mut event_loop,
            &mut data,
            &mut client,
            &objs,
            top_xdg,
            // Anchor at the right-bottom edge of the 400x300 window so the popup sits outside it.
            (380, 280, 20, 20, 160, 120),
            serial,
        );

        // Point outside parent window (400x300) but inside the 160x120 popup below-right of it.
        let inside_popup = (f64::from(win_loc.x + 430), f64::from(win_loc.y + 330));
        let hit = data.state.surface_under(inside_popup.into());
        assert!(hit.is_some(), "surface_under must hit popup extending past window bounds");

        // Clicking inside the overhanging popup must NOT dismiss it.
        simulate_click(&mut data.state, inside_popup);
        client.pump(&mut event_loop, &mut data);
        assert!(!client.has_popup_done(popup_id));
        assert!(data.state.seat.get_pointer().unwrap().is_grabbed());
        let _ = popup_wl;
    }

    #[test]
    fn popup_grab_is_dismissed_and_refused_while_session_is_locked() {
        let (_env, mut event_loop, mut data) = setup_compositor();
        let (mut client, objs) = connect_wire_client(&mut event_loop, &mut data);
        let (_top_wl, top_xdg) = create_mapped_toplevel(&mut event_loop, &mut data, &mut client, &objs);

        data.state.lock_active = true;
        let serial: u32 = SERIAL_COUNTER.next_serial().into();
        let (_popup_wl, _popup_xdg, popup_id) = create_grabbed_popup(
            &mut event_loop,
            &mut data,
            &mut client,
            &objs,
            top_xdg,
            (10, 10, 20, 20, 160, 120),
            serial,
        );

        assert!(
            client.has_popup_done(popup_id),
            "grab during active session lock must dismiss popup"
        );
        assert!(!data.state.seat.get_pointer().unwrap().is_grabbed());
        assert!(!data.state.seat.get_keyboard().unwrap().is_grabbed());
    }
}
