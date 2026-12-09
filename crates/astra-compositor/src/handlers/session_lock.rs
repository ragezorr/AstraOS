use smithay::{
    delegate_session_lock,
    output::Output,
    reexports::wayland_server::protocol::wl_output::WlOutput,
    utils::{SERIAL_COUNTER, Size},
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
        if self.lock_active {
            // Already locked; dropping `confirmation` sends `finished` to client.
            return;
        }
        self.lock_active = true;
        self.lock_surfaces.clear();
        if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, None, SERIAL_COUNTER.next_serial());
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
