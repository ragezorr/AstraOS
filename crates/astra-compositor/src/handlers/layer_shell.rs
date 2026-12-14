use smithay::{
    delegate_layer_shell,
    desktop::{LayerSurface, PopupKind, WindowSurfaceType, layer_map_for_output},
    output::Output,
    reexports::wayland_server::protocol::{wl_output::WlOutput, wl_surface::WlSurface},
    utils::SERIAL_COUNTER,
    wayland::{
        compositor::with_states,
        shell::{
            wlr_layer::{
                KeyboardInteractivity, Layer, LayerSurface as WlrLayerSurface, LayerSurfaceData,
                WlrLayerShellHandler, WlrLayerShellState,
            },
            xdg::PopupSurface,
        },
    },
};

use crate::state::Astra;

impl WlrLayerShellHandler for Astra {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layer_shell_state
    }

    fn new_layer_surface(
        &mut self,
        surface: WlrLayerSurface,
        wl_output: Option<WlOutput>,
        _layer: Layer,
        namespace: String,
    ) {
        let output = wl_output
            .as_ref()
            .and_then(Output::from_resource)
            .or_else(|| self.space.outputs().next().cloned());
        let Some(output) = output else {
            return;
        };
        let layer_surface = LayerSurface::new(surface, namespace);
        let work_area_changed = {
            let mut map = layer_map_for_output(&output);
            let previous = map.non_exclusive_zone();
            let _ = map.map_layer(&layer_surface);
            previous != map.non_exclusive_zone()
        };
        if work_area_changed {
            self.reflow_windows();
        }
        layer_surface.layer_surface().send_configure();
        self.needs_redraw = true;
    }

    fn new_popup(&mut self, _parent: WlrLayerSurface, popup: PopupSurface) {
        self.unconstrain_popup(&popup);
        let _ = self.popups.track_popup(PopupKind::Xdg(popup));
    }

    fn layer_destroyed(&mut self, surface: WlrLayerSurface) {
        let destroyed_wl = surface.wl_surface().clone();
        let mut work_area_changed = false;
        for output in self.space.outputs().cloned().collect::<Vec<_>>() {
            let mut map = layer_map_for_output(&output);
            let layer = map
                .layers()
                .find(|l| l.wl_surface() == &destroyed_wl)
                .cloned();
            if let Some(layer) = layer {
                let previous = map.non_exclusive_zone();
                map.unmap_layer(&layer);
                work_area_changed |= previous != map.non_exclusive_zone();
            }
        }
        if work_area_changed {
            self.reflow_windows();
        }
        let had_focus = self
            .seat
            .get_keyboard()
            .and_then(|kb| kb.current_focus())
            .is_some_and(|focus| focus == destroyed_wl);
        let restored_dock = self.restore_dock_trash_focus(&destroyed_wl, had_focus);
        if had_focus && !self.lock_active && !restored_dock {
            self.restore_window_focus();
        }
        self.needs_redraw = true;
    }
}

delegate_layer_shell!(Astra);

pub fn handle_commit(state: &mut Astra, surface: &WlSurface) {
    let mut focus_target: Option<WlSurface> = None;
    let mut work_area_changed = false;
    for output in state.space.outputs().cloned().collect::<Vec<_>>() {
        let mut map = layer_map_for_output(&output);
        if let Some(layer) = map
            .layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
            .cloned()
        {
            let initial_configure_sent = with_states(surface, |states| {
                states
                    .data_map
                    .get::<LayerSurfaceData>()
                    .map(|d| d.lock().unwrap().initial_configure_sent)
                    .unwrap_or(true)
            });
            let previous = map.non_exclusive_zone();
            map.arrange();
            work_area_changed |= previous != map.non_exclusive_zone();
            if !initial_configure_sent {
                layer.layer_surface().send_configure();
            } else {
                layer.layer_surface().send_pending_configure();
            }
            if !state.lock_active
                && layer.cached_state().keyboard_interactivity == KeyboardInteractivity::Exclusive
            {
                focus_target = Some(layer.wl_surface().clone());
            }
            state.needs_redraw = true;
        }
    }
    if work_area_changed {
        state.reflow_windows();
    }
    if let Some(wl) = focus_target
        && let Some(keyboard) = state.seat.get_keyboard()
        && keyboard.current_focus().as_ref() != Some(&wl)
    {
        keyboard.set_focus(state, Some(wl), SERIAL_COUNTER.next_serial());
    }
}
