use smithay::{
    delegate_session_lock,
    input::pointer::MotionEvent,
    output::Output,
    reexports::wayland_server::protocol::wl_output::WlOutput,
    utils::{IsAlive, SERIAL_COUNTER, Size},
    wayland::session_lock::{
        LockSurface, SessionLockHandler, SessionLockManagerState, SessionLocker,
    },
};

use crate::state::Astra;

impl SessionLockHandler for Astra {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.session_lock_state
    }

    fn lock(&mut self, confirmation: SessionLocker) {
        if self.lock_active
            && self
                .lock_surfaces
                .iter()
                .any(|(_, s)| s.wl_surface().alive())
        {
            // Already locked by a live client; dropping `confirmation` sends `finished`.
            return;
        }
        self.lock_active = true;
        self.lock_surfaces.clear();
        self.pending_screenshot = None;
        self.overlay_glass = None;
        // Persistent shell surfaces (`dock_glass`, `panel_glass`) keep their specs across
        // lock/unlock; `drm.rs` and `nested.rs` skip rendering them while `lock_active` is true.
        self.dismiss_overlays = true;
        self.grab_cursor = None;
        let _ = self.decorations.take_pressed();
        self.dismiss_active_popups();
        let serial = SERIAL_COUNTER.next_serial();
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, None, serial);
        }
        if let Some(pointer) = self.seat.get_pointer() {
            pointer.unset_grab(self, serial, 0);
            let loc = pointer.current_location();
            pointer.motion(
                self,
                None,
                &MotionEvent {
                    location: loc,
                    serial,
                    time: 0,
                },
            );
            pointer.frame(self);
        }
        confirmation.lock();
        self.needs_redraw = true;
    }

    fn unlock(&mut self) {
        self.lock_active = false;
        self.lock_surfaces.clear();
        self.restore_window_focus();
        self.needs_redraw = true;
    }

    fn new_surface(&mut self, surface: LockSurface, wl_output: WlOutput) {
        let output =
            Output::from_resource(&wl_output).or_else(|| self.space.outputs().next().cloned());
        let Some(output) = output else {
            return;
        };
        let geo = self
            .space
            .output_geometry(&output)
            .map(|r| r.size)
            .unwrap_or_else(|| Size::from((1280, 800)));
        surface.with_pending_state(|states| {
            states.size = Some((geo.w.max(1) as u32, geo.h.max(1) as u32).into());
        });
        surface.send_configure();
        let wl = surface.wl_surface().clone();
        self.lock_surfaces.retain(|(o, _)| o != &output);
        self.lock_surfaces.push((output, surface));
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, Some(wl), SERIAL_COUNTER.next_serial());
        }
        self.needs_redraw = true;
    }
}

delegate_session_lock!(Astra);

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
        output::Mode as OutputMode,
        reexports::{calloop::EventLoop, wayland_server::Display},
        utils::Transform,
    };

    use crate::{
        CalloopData,
        dock_glass::{
            DockGlassSpec, OverlayGlassCmd, PanelGlassCmd, parse_overlay_glass_cmd,
            parse_panel_glass_cmd,
        },
        state::{Astra, ClientState, TEST_ENV_LOCK},
        test_calloop_data,
    };

    struct TestEnv {
        runtime: std::path::PathBuf,
        _guard: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for TestEnv {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.runtime);
        }
    }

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
                            if obj == 2 && opcode == 0 {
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
    }

    fn setup_compositor() -> (TestEnv, EventLoop<'static, CalloopData>, CalloopData) {
        let guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let runtime =
            std::env::temp_dir().join(format!("astra-session-lock-test-{}", std::process::id()));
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

    #[test]
    fn session_lock_preserves_dock_and_panel_glass_across_unlock() {
        let (_env, mut event_loop, mut data) = setup_compositor();
        let dock_spec = DockGlassSpec {
            intensity: 50,
            corner_radius: 16,
            edge: 0,
            dark: true,
        };
        let Some(PanelGlassCmd::Bar(panel_spec)) = parse_panel_glass_cmd("bar dark 1280 30 65")
        else {
            panic!("invalid panel glass test spec");
        };
        let Some(OverlayGlassCmd::Set(overlay_spec)) =
            parse_overlay_glass_cmd("astra-system-menu 8 35 199 258 14 100")
        else {
            panic!("invalid overlay glass test spec");
        };
        data.state.dock_glass = Some(dock_spec);
        data.state.panel_glass = Some(panel_spec.clone());
        data.state.overlay_glass = Some(overlay_spec);

        let (client_sock, server_sock) = UnixStream::pair().unwrap();
        data.state
            .display_handle
            .insert_client(server_sock, Arc::new(ClientState::default()))
            .unwrap();
        let mut client = WireClient::new(client_sock);
        let reg = client.alloc_id();
        client.send(1, 1, &reg.to_ne_bytes()); // wl_display.get_registry
        client.pump(&mut event_loop, &mut data);

        let lock_mgr = client.bind_global("ext_session_lock_manager_v1", 1);
        let lock_id = client.alloc_id();
        client.send(lock_mgr, 1, &lock_id.to_ne_bytes()); // ext_session_lock_manager_v1.lock
        client.pump(&mut event_loop, &mut data);

        assert!(data.state.lock_active);
        assert!(data.state.dismiss_overlays);
        assert_eq!(data.state.overlay_glass, None);
        assert_eq!(data.state.dock_glass, Some(dock_spec));
        assert_eq!(data.state.panel_glass, Some(panel_spec.clone()));
        assert!(
            client
                .events
                .iter()
                .any(|(obj, op, _)| *obj == lock_id && *op == 0),
            "client must receive ext_session_lock_v1.locked"
        );

        data.state.needs_redraw = false;
        client.send(lock_id, 2, &[]); // ext_session_lock_v1.unlock_and_destroy
        client.pump(&mut event_loop, &mut data);

        assert!(!data.state.lock_active);
        assert_eq!(data.state.dock_glass, Some(dock_spec));
        assert_eq!(data.state.panel_glass, Some(panel_spec));
        assert!(data.state.needs_redraw);
    }
}
