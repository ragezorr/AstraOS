mod compositor;
mod layer_shell;
mod session_lock;
mod xdg_shell;

use crate::state::Astra;

//
// Wl Seat
//

use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::reexports::wayland_server::Resource;
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::wayland::idle_inhibit::IdleInhibitHandler;
use smithay::wayland::output::OutputHandler;
use smithay::wayland::seat::WaylandFocus;
use smithay::wayland::selection::{SelectionHandler, SelectionSource, SelectionTarget};
use smithay::wayland::selection::data_device::{
    ClientDndGrabHandler, DataDeviceHandler, DataDeviceState, ServerDndGrabHandler,
    set_data_device_focus,
};
use smithay::wayland::tablet_manager::TabletSeatHandler;
use smithay::wayland::xdg_activation::{
    XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
};
use smithay::{
    delegate_cursor_shape, delegate_data_device, delegate_idle_inhibit, delegate_output,
    delegate_seat, delegate_xdg_activation, delegate_xwayland_shell,
};

impl SeatHandler for Astra {
    type KeyboardFocus = WlSurface;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Astra> {
        &mut self.seat_state
    }

    fn led_state_changed(&mut self, _seat: &Seat<Self>, state: smithay::input::keyboard::LedState) {
        let leds = crate::input::keyboard_leds(state);
        for keyboard in &mut self.keyboards {
            keyboard.led_update(leds);
        }
    }

    fn cursor_image(
        &mut self,
        _seat: &Seat<Self>,
        image: smithay::input::pointer::CursorImageStatus,
    ) {
        if self.cursor_status != image {
            self.cursor_status = image;
            self.needs_redraw = true;
        }
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&WlSurface>) {
        self.dock_changed();
        let dh = &self.display_handle;
        let client = focused.and_then(|s| dh.get_client(s.id()).ok());
        set_data_device_focus(dh, seat, client);
    }
}

impl TabletSeatHandler for Astra {}

delegate_seat!(Astra);
delegate_cursor_shape!(Astra);

//
// Wl Data Device
//

impl SelectionHandler for Astra {
    type SelectionUserData = ();

    fn new_selection(
        &mut self,
        ty: SelectionTarget,
        source: Option<SelectionSource>,
        _seat: Seat<Self>,
    ) {
        if ty == SelectionTarget::Clipboard
            && let Some(xwm) = &mut self.xwm
        {
            let _ = xwm.new_selection(ty, source.map(|s| s.mime_types()));
        }
    }

    fn send_selection(
        &mut self,
        ty: SelectionTarget,
        mime_type: String,
        fd: std::os::unix::io::OwnedFd,
        _seat: Seat<Self>,
        _user_data: &Self::SelectionUserData,
    ) {
        if ty == SelectionTarget::Clipboard
            && let Some(xwm) = &mut self.xwm
        {
            let _ = xwm.send_selection(ty, mime_type, fd, self.loop_handle.clone());
        }
    }
}

impl DataDeviceHandler for Astra {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl ClientDndGrabHandler for Astra {}
impl ServerDndGrabHandler for Astra {}

delegate_data_device!(Astra);

impl IdleInhibitHandler for Astra {
    fn inhibit(&mut self, surface: WlSurface) {
        self.idle_inhibitors.push(surface);
    }

    fn uninhibit(&mut self, surface: WlSurface) {
        if let Some(pos) = self.idle_inhibitors.iter().position(|s| s == &surface) {
            self.idle_inhibitors.remove(pos);
        }
        if !self.has_active_idle_inhibitor() {
            self.note_activity();
        }
    }
}

delegate_idle_inhibit!(Astra);

//
// Wl Output & Xdg Output
//

impl OutputHandler for Astra {}
delegate_output!(Astra);

//
// Xdg Activation (used by third-party Wayland clients for focus handoff)
//

impl XdgActivationHandler for Astra {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.xdg_activation_state
    }

    fn request_activation(
        &mut self,
        _token: XdgActivationToken,
        _token_data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        if self.lock_active {
            return;
        }
        let window = self
            .space
            .elements()
            .find(|w| w.wl_surface().is_some_and(|s| s.as_ref() == &surface))
            .cloned();
        if let Some(window) = window {
            self.focus_window(&window, smithay::utils::SERIAL_COUNTER.next_serial());
            self.needs_redraw = true;
        }
    }
}

delegate_xdg_activation!(Astra);
delegate_xwayland_shell!(Astra);
