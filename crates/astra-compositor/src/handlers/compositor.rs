use crate::{grabs::resize_grab, state::Astra, state::ClientState};
use smithay::{
    backend::{allocator::dmabuf::Dmabuf, renderer::utils::on_commit_buffer_handler},
    delegate_compositor, delegate_dmabuf, delegate_relative_pointer, delegate_shm,
    delegate_single_pixel_buffer, delegate_viewporter,
    reexports::wayland_server::{
        Client,
        protocol::{wl_buffer, wl_surface::WlSurface},
    },
    wayland::{
        buffer::BufferHandler,
        compositor::{
            CompositorClientState, CompositorHandler, CompositorState, get_parent,
            is_sync_subsurface,
        },
        dmabuf::{DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        seat::WaylandFocus,
        shm::{ShmHandler, ShmState},
    },
    xwayland::XWaylandClientData,
};

use super::{layer_shell, xdg_shell};

impl CompositorHandler for Astra {
    fn compositor_state(&mut self) -> &mut CompositorState {
        &mut self.compositor_state
    }

    fn client_compositor_state<'a>(&self, client: &'a Client) -> &'a CompositorClientState {
        if let Some(state) = client.get_data::<ClientState>() {
            &state.compositor_state
        } else if let Some(state) = client.get_data::<XWaylandClientData>() {
            &state.compositor_state
        } else {
            panic!("unknown client data type");
        }
    }

    fn commit(&mut self, surface: &WlSurface) {
        on_commit_buffer_handler::<Self>(surface);
        let mut root = surface.clone();
        while let Some(parent) = get_parent(&root) {
            root = parent;
        }
        let mut is_minimized = false;
        if !is_sync_subsurface(surface) {
            if let Some(window) = self
                .space
                .elements()
                .find(|w| w.wl_surface().is_some_and(|s| s.as_ref() == &root))
            {
                window.on_commit();
            } else if let Some(window) = self.minimized_window(&root) {
                is_minimized = true;
                window.on_commit();
            }
        }
        if !is_minimized
            && (!self.lock_active
                || self
                    .lock_surfaces
                    .iter()
                    .any(|(_, s)| s.wl_surface() == &root))
        {
            self.needs_redraw = true;
        }

        xdg_shell::handle_commit(&mut self.popups, &mut self.space, surface);
        layer_shell::handle_commit(self, surface);
        resize_grab::handle_commit(&mut self.space, surface);
    }
}

impl BufferHandler for Astra {
    fn buffer_destroyed(&mut self, _buffer: &wl_buffer::WlBuffer) {}
}

impl ShmHandler for Astra {
    fn shm_state(&self) -> &ShmState {
        &self.shm_state
    }
}

impl DmabufHandler for Astra {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.dmabuf_state
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        _dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        let _ = notifier.successful::<Self>();
    }
}

delegate_compositor!(Astra);
delegate_shm!(Astra);
delegate_dmabuf!(Astra);
delegate_viewporter!(Astra);
delegate_single_pixel_buffer!(Astra);
delegate_relative_pointer!(Astra);
