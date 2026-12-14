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
        self.dock_glass = None;
        self.dismiss_overlays = true;
        self.grab_cursor = None;
        let _ = self.decorations.take_pressed();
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
