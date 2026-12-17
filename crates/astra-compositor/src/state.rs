use std::{
    ffi::OsString,
    fs,
    io::{Read, Write},
    os::unix::{
        fs::PermissionsExt,
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    process::{Child, Command},
    sync::{Arc, mpsc},
    time::Duration,
};

use smithay::{
    backend::{
        allocator::Format,
        drm::{DrmNode, NodeType},
    },
    desktop::{
        PopupManager, Space, Window, WindowSurfaceType, layer_map_for_output,
        utils::send_frames_surface_tree,
    },
    input::{
        Seat, SeatState,
        keyboard::{Layout, XkbConfig},
        pointer::CursorImageStatus,
    },
    output::{Mode as OutputMode, Output, PhysicalProperties, Scale, Subpixel},
    reexports::{
        calloop::{EventLoop, Interest, LoopHandle, Mode, PostAction, generic::Generic},
        input::Device as LibinputDevice,
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::{
            Display, DisplayHandle, Resource,
            backend::{ClientData, ClientId, DisconnectReason},
            protocol::wl_surface::WlSurface,
        },
    },
    utils::{IsAlive, Logical, Point, Rectangle, SERIAL_COUNTER, Serial, Size, Transform},
    wayland::{
        compositor::{CompositorClientState, CompositorState, get_parent},
        cursor_shape::CursorShapeManagerState,
        dmabuf::{DmabufFeedbackBuilder, DmabufGlobal, DmabufState},
        idle_inhibit::IdleInhibitManagerState,
        output::OutputManagerState,
        relative_pointer::RelativePointerManagerState,
        seat::WaylandFocus,
        selection::data_device::DataDeviceState,
        session_lock::{LockSurface, SessionLockManagerState},
        shell::{
            wlr_layer::{KeyboardInteractivity, Layer, WlrLayerShellState},
            xdg::{XdgShellState, decoration::XdgDecorationState},
        },
        shm::ShmState,
        single_pixel_buffer::SinglePixelBufferState,
        socket::ListeningSocketSource,
        viewporter::ViewporterState,
        xdg_activation::XdgActivationState,
        xwayland_shell::XWaylandShellState,
    },
    xwayland::X11Wm,
};

use crate::{
    decoration::DecorationManager,
    dock::{DOCK_NAMESPACE, DockState},
    dock_glass::{DockGlassSpec, OverlayGlassSpec},
    screenshot::{PendingScreenshot, parse_capture_frame_cmd},
};

pub(crate) const PANEL_NAMESPACE: &str = "astra-panel";
pub(crate) const DOCK_MENU_NAMESPACE: &str = "astra-dock-menu";

enum DockTrashFocus {
    AfterClose(WlSurface),
    Ready,
}
pub(crate) const DISMISSIBLE_OVERLAYS: &[&str] = &[
    DOCK_MENU_NAMESPACE,
    "astra-system-menu",
    "astra-quick-settings",
    "astra-notification-center",
    "astra-status-popup",
];

use crate::{AppResult, CalloopData};

pub const BACKGROUND: [f32; 4] = [0.064, 0.086, 0.135, 1.0];

pub fn work_area(space: &Space<Window>) -> Option<Rectangle<i32, Logical>> {
    let output = space.outputs().next()?;
    let mut area = layer_map_for_output(output).non_exclusive_zone();
    area.loc += space.output_geometry(output)?.loc;
    Some(area)
}

pub struct Astra {
    pub start_time: std::time::Instant,
    pub socket_name: OsString,
    pub ctl_socket_path: Option<PathBuf>,
    pub display_handle: DisplayHandle,

    pub space: Space<Window>,
    pub running: bool,
    pub needs_redraw: bool,
    pub open_terminal: bool,
    pub open_files: bool,
    pub open_installer: bool,
    pub open_launcher: bool,
    pub open_system_menu: bool,
    pub open_app_menu: Option<(String, i32)>,
    pub open_tray_menu: Option<(String, String, i32)>,
    pub open_about: bool,
    pub open_quick_settings: bool,
    pub open_notification_center: bool,
    pub open_notification_banner: bool,
    pub open_screenshot: Option<String>,
    pub pending_screenshot: Option<PendingScreenshot>,
    pub open_status_popup: Option<(String, i32)>,
    pub open_dock_menu: Option<Vec<String>>,
    dock_trash_focus: Option<DockTrashFocus>,
    pub dismiss_overlays: bool,
    pub dismiss_dock_menu: bool,
    pub active_panel_overlay: Option<String>,
    pub panel_watchers: Vec<UnixStream>,
    pub panel_dirty: bool,
    pub panel_refresh_seq: u64,
    panel_light_backdrop: u32,
    panel_dark_backdrop: u32,
    panel_mean_color: astra_ui::Color,
    panel_light_fg: bool,
    panel_busy: bool,
    pub(crate) panel_active_app: Option<(String, String)>,
    pub open_dock: bool,
    pub dock_glass: Option<DockGlassSpec>,
    pub overlay_glass: Option<OverlayGlassSpec>,
    pub panel_glass: Option<OverlayGlassSpec>,
    pub panel_background_shown: bool,
    pub supports_overlay_glass: bool,
    pub open_lock: bool,
    pub pending_spawns: Vec<(String, Vec<String>)>,
    pub(crate) keyboards: Vec<LibinputDevice>,
    pub(crate) pointer_devices: Vec<LibinputDevice>,
    hardware_keys: Option<mpsc::SyncSender<Command>>,
    pub greeter_mode: bool,

    // Session lock & output metadata
    pub lock_active: bool,
    pub lock_surfaces: Vec<(Output, LockSurface)>,
    pub output_modes: Vec<OutputMode>,
    pub current_xkb: String,
    pub input_config: astra_ui::InputConfig,
    pub power_config: astra_ui::PowerConfig,
    pub last_activity: std::time::Instant,
    pub display_blanked: bool,
    pub drm_mode: bool,
    pub drm_blanked: bool,
    pub pending_drm_reset: bool,
    pub idle_suspended: bool,
    pub pending_suspend: bool,
    pub idle_disabled: bool,
    pub idle_inhibitors: Vec<WlSurface>,
    #[cfg(test)]
    pub idle_inhibit_test_override: bool,
    pub dock: DockState,
    pub decorations: DecorationManager,
    pub switcher: crate::switcher::WindowSwitcher,
    pub cursor_status: CursorImageStatus,
    pub grab_cursor: Option<astra_ui::CursorShape>,

    // Smithay State
    pub compositor_state: CompositorState,
    pub _cursor_shape_state: CursorShapeManagerState,
    pub _idle_inhibit_state: IdleInhibitManagerState,
    pub xdg_shell_state: XdgShellState,
    pub _xdg_decoration_state: XdgDecorationState,
    pub xdg_activation_state: XdgActivationState,
    pub layer_shell_state: WlrLayerShellState,
    pub session_lock_state: SessionLockManagerState,
    pub shm_state: ShmState,
    pub dmabuf_state: DmabufState,
    pub dmabuf_global: Option<DmabufGlobal>,
    pub _viewporter_state: ViewporterState,
    pub _single_pixel_buffer_state: SinglePixelBufferState,
    pub _relative_pointer_state: RelativePointerManagerState,
    pub seat_state: SeatState<Astra>,
    pub data_device_state: DataDeviceState,
    pub popups: PopupManager,
    pub xwayland_shell_state: XWaylandShellState,
    pub xwm: Option<X11Wm>,
    pub xdisplay: Option<u32>,
    pub loop_handle: LoopHandle<'static, CalloopData>,

    pub seat: Seat<Self>,
}

impl Astra {
    pub fn new(
        event_loop: &mut EventLoop<'static, CalloopData>,
        display: Display<Self>,
        socket: Option<&str>,
        greeter_mode: bool,
    ) -> AppResult<Self> {
        let start_time = std::time::Instant::now();
        let dh = display.handle();
        let loop_handle = event_loop.handle();

        let compositor_state = CompositorState::new::<Self>(&dh);
        let cursor_shape_state = CursorShapeManagerState::new::<Self>(&dh);
        let idle_inhibit_state = IdleInhibitManagerState::new::<Self>(&dh);
        let xdg_shell_state = XdgShellState::new::<Self>(&dh);
        let xdg_decoration_state = XdgDecorationState::new::<Self>(&dh);
        let xdg_activation_state = XdgActivationState::new::<Self>(&dh);
        let layer_shell_state = WlrLayerShellState::new::<Self>(&dh);
        let session_lock_state = SessionLockManagerState::new::<Self, _>(&dh, |_| true);
        let shm_state = ShmState::new::<Self>(&dh, vec![]);
        let dmabuf_state = DmabufState::new();
        let viewporter_state = ViewporterState::new::<Self>(&dh);
        let single_pixel_buffer_state = SinglePixelBufferState::new::<Self>(&dh);
        let relative_pointer_state = RelativePointerManagerState::new::<Self>(&dh);
        OutputManagerState::new_with_xdg_output::<Self>(&dh);
        let seat_state = SeatState::new();
        let mut seat_state = seat_state;
        let data_device_state = DataDeviceState::new::<Self>(&dh);
        let popups = PopupManager::default();
        let xwayland_shell_state = XWaylandShellState::new::<Self>(&dh);

        let mut seat: Seat<Self> = seat_state.new_wl_seat(&dh, "seat0");
        let input_config = astra_ui::InputConfig::current();
        let (xkb_layout, xkb_options) = resolve_xkb_config(&input_config);
        seat.add_keyboard(
            XkbConfig {
                layout: &xkb_layout,
                options: xkb_options,
                ..Default::default()
            },
            200,
            25,
        )?;
        seat.add_pointer();

        let space = Space::default();
        let socket_name = Self::init_wayland_listener(display, event_loop, socket)?;
        let ctl_socket_path = Self::init_control_listener(event_loop, &socket_name);

        Ok(Self {
            start_time,
            display_handle: dh,
            ctl_socket_path,
            space,
            running: true,
            needs_redraw: true,
            open_terminal: false,
            open_files: false,
            open_installer: false,
            open_launcher: false,
            open_system_menu: false,
            open_app_menu: None,
            open_tray_menu: None,
            open_about: false,
            open_quick_settings: false,
            open_notification_center: false,
            open_notification_banner: false,
            open_screenshot: None,
            pending_screenshot: None,
            open_status_popup: None,
            open_dock_menu: None,
            dock_trash_focus: None,
            dismiss_overlays: false,
            dismiss_dock_menu: false,
            active_panel_overlay: None,
            panel_watchers: Vec::new(),
            panel_dirty: false,
            panel_refresh_seq: 0,
            panel_light_backdrop: 0,
            panel_dark_backdrop: u32::MAX,
            panel_mean_color: astra_ui::Color(12, 21, 34),
            panel_light_fg: true,
            panel_busy: false,
            panel_active_app: None,
            open_dock: false,
            dock_glass: None,
            overlay_glass: None,
            panel_glass: None,
            panel_background_shown: false,
            supports_overlay_glass: true,
            open_lock: false,
            pending_spawns: Vec::new(),
            keyboards: Vec::new(),
            pointer_devices: Vec::new(),
            hardware_keys: None,
            greeter_mode,
            lock_active: false,
            lock_surfaces: Vec::new(),
            output_modes: Vec::new(),
            current_xkb: xkb_layout,
            input_config,
            power_config: astra_ui::PowerConfig::current(),
            last_activity: start_time,
            display_blanked: false,
            drm_mode: false,
            drm_blanked: false,
            pending_drm_reset: false,
            idle_suspended: false,
            pending_suspend: false,
            idle_disabled: greeter_mode || std::env::var_os("ASTRA_DISABLE_IDLE").is_some(),
            idle_inhibitors: Vec::new(),
            #[cfg(test)]
            idle_inhibit_test_override: false,
            dock: DockState::default(),
            decorations: DecorationManager::default(),
            switcher: crate::switcher::WindowSwitcher::default(),
            cursor_status: CursorImageStatus::default_named(),
            grab_cursor: None,
            socket_name,
            compositor_state,
            _cursor_shape_state: cursor_shape_state,
            _idle_inhibit_state: idle_inhibit_state,
            xdg_shell_state,
            _xdg_decoration_state: xdg_decoration_state,
            xdg_activation_state,
            layer_shell_state,
            session_lock_state,
            shm_state,
            dmabuf_state,
            dmabuf_global: None,
            _viewporter_state: viewporter_state,
            _single_pixel_buffer_state: single_pixel_buffer_state,
            _relative_pointer_state: relative_pointer_state,
            seat_state,
            data_device_state,
            popups,
            xwayland_shell_state,
            xwm: None,
            xdisplay: None,
            loop_handle,
            seat,
        })
    }

    pub fn init_dmabuf(
        &mut self,
        main_device: Option<DrmNode>,
        formats: impl IntoIterator<Item = Format>,
    ) {
        if self.dmabuf_global.is_some() {
            return;
        }
        let formats: Vec<Format> = formats.into_iter().collect();
        if formats.is_empty() {
            return;
        }
        let render_node = main_device.map(|node| {
            node.node_with_type(NodeType::Render)
                .and_then(Result::ok)
                .unwrap_or(node)
        });
        let global = if let Some(node) = render_node
            && let Ok(feedback) =
                DmabufFeedbackBuilder::new(node.dev_id(), formats.iter().copied()).build()
        {
            self.dmabuf_state
                .create_global_with_default_feedback::<Self>(&self.display_handle, &feedback)
        } else {
            self.dmabuf_state
                .create_global::<Self>(&self.display_handle, formats)
        };
        self.dmabuf_global = Some(global);
    }

    pub fn set_xkb_layout(&mut self, layout: &str) -> Result<(), String> {
        let clean: String = layout
            .trim()
            .chars()
            .filter(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, ',' | '_' | '-')
            })
            .collect();
        if clean.is_empty() {
            return Err("empty keyboard layout".to_owned());
        }
        let options = if clean.contains(',') {
            Some(astra_ui::sanitize_xkb_toggle(&self.input_config.xkb_toggle).to_owned())
        } else {
            None
        };
        let keyboard = self
            .seat
            .get_keyboard()
            .ok_or_else(|| "keyboard missing on seat".to_owned())?;
        keyboard
            .set_xkb_config(
                self,
                XkbConfig {
                    layout: &clean,
                    options,
                    ..Default::default()
                },
            )
            .map_err(|err| format!("failed updating XKB config: {err:?}"))?;
        self.current_xkb = clean;
        self.notify_panel_refresh();
        self.needs_redraw = true;
        Ok(())
    }

    pub fn reload_input_config(&mut self) {
        self.input_config = astra_ui::InputConfig::current();
        for device in &mut self.pointer_devices {
            crate::drm::apply_input_config_to_device(device, &self.input_config);
        }
        if self.current_xkb.contains(',') {
            let layout = self.current_xkb.clone();
            let _ = self.set_xkb_layout(&layout);
        }
        self.needs_redraw = true;
    }

    pub fn set_xkb_active(&mut self, target: &str) -> Result<(), String> {
        let target = target.trim().to_ascii_lowercase();
        let clean: String = target
            .chars()
            .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | '-'))
            .collect();
        if clean.is_empty() {
            return Err("empty target layout".to_owned());
        }
        let mut layouts: Vec<String> = self
            .current_xkb
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .collect();
        let idx = if let Some(pos) = layouts.iter().position(|l| l == &clean) {
            pos
        } else {
            layouts.push(clean);
            let joined = layouts.join(",");
            self.set_xkb_layout(&joined)?;
            layouts.len() - 1
        };
        let keyboard = self
            .seat
            .get_keyboard()
            .ok_or_else(|| "keyboard missing on seat".to_owned())?;
        keyboard.with_xkb_state(self, |mut ctx| {
            ctx.set_layout(Layout(idx as u32));
        });
        self.notify_panel_refresh();
        self.needs_redraw = true;
        Ok(())
    }

    pub fn panel_watch(&mut self, socket: UnixStream) {
        if socket.set_nonblocking(true).is_ok() {
            self.panel_watchers.push(socket);
            self.panel_dirty = true;
        }
    }

    pub fn set_active_panel_overlay(&mut self, next: Option<String>) {
        if self.active_panel_overlay != next {
            self.active_panel_overlay = next;
            self.panel_dirty = true;
        }
    }

    pub fn notify_panel_refresh(&mut self) {
        self.panel_refresh_seq = self.panel_refresh_seq.wrapping_add(1);
        self.panel_dirty = true;
    }

    pub(crate) fn set_panel_backdrop_style(
        &mut self,
        style: crate::panel_contrast::BackdropStyle,
    ) {
        if self.panel_light_backdrop != style.light_mask
            || self.panel_dark_backdrop != style.dark_mask
            || self.panel_mean_color != style.mean_color
            || self.panel_light_fg != style.use_light_fg
            || self.panel_busy != style.busy
        {
            self.panel_light_backdrop = style.light_mask;
            self.panel_dark_backdrop = style.dark_mask;
            self.panel_mean_color = style.mean_color;
            self.panel_light_fg = style.use_light_fg;
            self.panel_busy = style.busy;
            self.panel_dirty = true;
            self.publish_panel();
        }
    }

    pub fn active_xkb(&self) -> &str {
        let group = self.seat.get_keyboard().map_or(0, |keyboard| {
            keyboard.modifier_state().serialized.layout_effective as usize
        });
        let mut layouts = self.current_xkb.split(',');
        let first = layouts.next().unwrap_or("us");
        if group == 0 {
            first
        } else {
            layouts.nth(group - 1).unwrap_or(first)
        }
    }

    pub fn publish_panel(&mut self) {
        if !std::mem::take(&mut self.panel_dirty) || self.panel_watchers.is_empty() {
            return;
        }
        let (app_key, app_label) = self
            .panel_active_app
            .as_ref()
            .map_or(("-", "-"), |(k, l)| (k.as_str(), l.as_str()));
        let astra_ui::Color(mr, mg, mb) = self.panel_mean_color;
        let line = format!(
            "{} {} {:08x} {:08x} {} {} {:02x}{:02x}{:02x} {} {}\n",
            self.active_panel_overlay.as_deref().unwrap_or("none"),
            self.panel_refresh_seq,
            self.panel_light_backdrop,
            self.panel_dark_backdrop,
            crate::dock::percent_encode(app_key),
            crate::dock::percent_encode(app_label),
            mr,
            mg,
            mb,
            u8::from(self.panel_light_fg),
            u8::from(self.panel_busy),
        );
        self.panel_watchers
            .retain_mut(|watcher| watcher.write_all(line.as_bytes()).is_ok());
    }

    pub fn reconfigure_lock_surfaces(&mut self) {
        self.lock_surfaces
            .retain(|(_, surface)| surface.wl_surface().alive());
        for (output, surface) in &self.lock_surfaces {
            let geo = self
                .space
                .output_geometry(output)
                .map(|r| r.size)
                .unwrap_or_else(|| Size::from((1280, 800)));
            surface.with_pending_state(|states| {
                states.size = Some((geo.w.max(1) as u32, geo.h.max(1) as u32).into());
            });
            surface.send_configure();
        }
    }

    pub fn set_output_scale(&mut self, scale: i32) {
        let clamped = scale.clamp(1, 2);
        for output in self.space.outputs().cloned().collect::<Vec<_>>() {
            output.change_current_state(None, None, Some(Scale::Integer(clamped)), None);
            let mut map = layer_map_for_output(&output);
            map.arrange();
            for layer in map.layers() {
                layer.layer_surface().send_configure();
            }
        }
        self.reconfigure_lock_surfaces();
        self.reflow_windows();
        self.needs_redraw = true;
    }

    pub fn set_output_transform(&mut self, transform: Transform) {
        for output in self.space.outputs().cloned().collect::<Vec<_>>() {
            output.change_current_state(None, Some(transform), None, None);
            let mut map = layer_map_for_output(&output);
            map.arrange();
            for layer in map.layers() {
                layer.layer_surface().send_configure();
            }
        }
        self.reconfigure_lock_surfaces();
        self.reflow_windows();
        self.needs_redraw = true;
    }

    pub fn reflow_windows(&mut self) {
        let Some(area) = work_area(&self.space) else {
            return;
        };
        let placements: Vec<_> = self
            .space
            .elements()
            .filter_map(|window| {
                let top_inset = self.window_top_inset(window);
                let current = self.space.element_location(window)?;
                if let Some(toplevel) = window.toplevel() {
                    let snapped = self.decorations.snapped.get(&toplevel.wl_surface().id()).copied();
                    let (location, needs_configure) = toplevel.with_pending_state(|state| {
                        if state.states.contains(xdg_toplevel::State::Fullscreen) {
                            return (current, false);
                        }
                        if state.states.contains(xdg_toplevel::State::Maximized) {
                            let target_size =
                                (area.size.w, (area.size.h - top_inset).max(120)).into();
                            let resized = state.size != Some(target_size);
                            state.size = Some(target_size);
                            return ((area.loc.x, area.loc.y + top_inset).into(), resized);
                        }
                        if let Some(side) = snapped {
                            let (snap_loc, snap_size) =
                                crate::decoration::compute_snap_rect(area, top_inset, side);
                            let resized = state.size != Some(snap_size);
                            state.size = Some(snap_size);
                            return (snap_loc, resized);
                        }
                        (
                            (
                                current.x.max(area.loc.x),
                                current.y.max(area.loc.y + top_inset),
                            )
                                .into(),
                            false,
                        )
                    });
                    if needs_configure {
                        toplevel.send_pending_configure();
                    }
                    Some((window.clone(), current, location))
                } else {
                    let location = (
                        current.x.max(area.loc.x),
                        current.y.max(area.loc.y + top_inset),
                    )
                        .into();
                    Some((window.clone(), current, location))
                }
            })
            .collect();
        if placements
            .iter()
            .any(|(_, current, location)| current != location)
        {
            // Mapping raises a window, so retain the existing stacking order.
            for (window, _, location) in placements {
                self.space.map_element(window, location, false);
            }
        }
    }

    pub fn format_windows(&self) -> String {
        let mut out = String::new();
        for window in self.space.elements().rev() {
            let Some(mut geo) = self.space.element_geometry(window) else {
                continue;
            };
            if let Some(tb) = self.window_titlebar_rect(window) {
                geo = geo.merge(tb);
            }
            let title = if let Some(tl) = window.toplevel() {
                crate::decoration::surface_title_and_states(tl.wl_surface()).0
            } else if let Some(x11) = window.x11_surface() {
                x11.title()
            } else {
                String::new()
            };
            let clean_title: String = title
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .take(80)
                .collect();
            let _ = std::fmt::Write::write_fmt(
                &mut out,
                format_args!(
                    "{} {} {} {} {}\n",
                    geo.loc.x, geo.loc.y, geo.size.w, geo.size.h, clean_title
                ),
            );
        }
        out
    }

    pub fn format_outputs(&self) -> String {
        let mut out = String::new();
        for output in self.space.outputs() {
            let mode = output.current_mode().unwrap_or(OutputMode {
                size: (1280, 800).into(),
                refresh: 60_000,
            });
            let scale = output.current_scale().integer_scale();
            let transform = match output.current_transform() {
                Transform::_90 => "90",
                Transform::_180 => "180",
                Transform::_270 => "270",
                _ => "normal",
            };
            let modes = if self.output_modes.is_empty() {
                format!(
                    "{}x{}@{}",
                    mode.size.w,
                    mode.size.h,
                    (mode.refresh + 500) / 1000
                )
            } else {
                self.output_modes
                    .iter()
                    .map(|m| format!("{}x{}@{}", m.size.w, m.size.h, (m.refresh + 500) / 1000))
                    .collect::<Vec<_>>()
                    .join(",")
            };
            out.push_str(&format!(
                "{}|{}x{}|{}|{}|{}|{}\n",
                output.name(),
                mode.size.w,
                mode.size.h,
                (mode.refresh + 500) / 1000,
                scale,
                transform,
                modes
            ));
        }
        out
    }

    pub fn restore_window_focus(&mut self) {
        let top = self.space.elements().last().cloned();
        let serial = SERIAL_COUNTER.next_serial();
        if let Some(window) = top {
            self.focus_window(&window, serial);
        } else if let Some(keyboard) = self.seat.get_keyboard() {
            keyboard.set_focus(self, None, serial);
        }
    }

    pub fn focus_window(&mut self, window: &Window, serial: Serial) {
        self.space.raise_element(window, true);
        if let Some(x11) = window.x11_surface() {
            if let Some(xwm) = &mut self.xwm {
                let _ = xwm.raise_window(x11);
            }
            let _ = x11.set_activated(true);
        }
        if let Some(keyboard) = self.seat.get_keyboard() {
            let target = window.wl_surface().map(|s| s.into_owned());
            keyboard.set_focus(self, target, serial);
        }
        self.space.elements().for_each(|w| {
            if w != window
                && let Some(other_x11) = w.x11_surface()
            {
                let _ = other_x11.set_activated(false);
            }
            if let Some(tl) = w.toplevel() {
                tl.send_pending_configure();
            }
        });
        self.needs_redraw = true;
    }

    pub fn focus_shell_bar(&mut self, namespace: &str, focused: bool) -> bool {
        if self.greeter_mode || self.lock_active {
            return false;
        }
        let Some(keyboard) = self.seat.get_keyboard() else {
            return false;
        };
        let Some(output) = self.space.outputs().next() else {
            return false;
        };
        let current = keyboard.current_focus();
        let panel = {
            let map = layer_map_for_output(output);
            if focused
                && map.layers().any(|layer| {
                    Some(layer.wl_surface()) == current.as_ref()
                        && layer.cached_state().keyboard_interactivity
                            == KeyboardInteractivity::Exclusive
                })
            {
                return false;
            }
            map.layers_on(Layer::Top)
                .find(|layer| layer.namespace() == namespace && layer.can_receive_keyboard_focus())
                .map(|layer| layer.wl_surface().clone())
        };
        if let Some(panel) = panel {
            if focused {
                keyboard.set_focus(self, Some(panel), SERIAL_COUNTER.next_serial());
                return true;
            } else if current.as_ref() == Some(&panel) {
                self.restore_window_focus();
                return true;
            }
        }
        false
    }

    fn request_dock_trash_focus(&mut self) {
        if self.lock_active || self.greeter_mode {
            return;
        }
        let current = self.seat.get_keyboard().and_then(|kb| kb.current_focus());
        let Some(surface) = current else {
            return;
        };
        if self.space.outputs().any(|output| {
            layer_map_for_output(output)
                .layers_on(Layer::Overlay)
                .any(|layer| {
                    layer.namespace() == DOCK_MENU_NAMESPACE && *layer.wl_surface() == surface
                })
        }) {
            self.dock_trash_focus = Some(DockTrashFocus::AfterClose(surface));
        }
    }

    pub(crate) fn restore_dock_trash_focus(
        &mut self,
        destroyed: &WlSurface,
        had_focus: bool,
    ) -> bool {
        if !matches!(&self.dock_trash_focus, Some(DockTrashFocus::AfterClose(menu)) if menu == destroyed)
        {
            return false;
        }
        self.dock_trash_focus = None;
        if had_focus && self.focus_shell_bar(DOCK_NAMESPACE, true) {
            self.dock_trash_focus = Some(DockTrashFocus::Ready);
            return true;
        }
        false
    }

    pub fn spawn_terminal(&self) -> std::io::Result<Child> {
        let program = std::env::var_os("ASTRA_TERMINAL").unwrap_or_else(|| "astra-terminal".into());
        self.spawn_client_command(&program, &[])
    }

    pub fn spawn_files(&self) -> std::io::Result<Child> {
        let program = std::env::var_os("ASTRA_FILES").unwrap_or_else(|| "astra-files".into());
        self.spawn_client_command(&program, &[])
    }

    pub fn spawn_installer(&self) -> std::io::Result<Child> {
        let program =
            std::env::var_os("ASTRA_INSTALLER").unwrap_or_else(|| "astra-installer".into());
        self.spawn_client_command(&program, &[])
    }

    pub fn spawn_shell_mode(&self, flag: &str) -> std::io::Result<Child> {
        self.spawn_shell_args(&[flag.to_owned()])
    }

    pub fn spawn_shell_args(&self, args: &[String]) -> std::io::Result<Child> {
        self.shell_command().args(args).spawn()
    }

    pub(crate) fn handle_hardware_key(&mut self, action: &'static str) {
        let mut command = self.shell_command();
        command.args(["--hardware-key", action]);
        let sender = self.hardware_keys.get_or_insert_with(|| {
            // Process relative volume and brightness changes in order.
            let (sender, commands) = mpsc::sync_channel::<Command>(16);
            std::thread::spawn(move || {
                for mut command in commands {
                    if let Err(error) = command.status() {
                        eprintln!("Could not run AstraOS hardware key: {error}");
                    }
                }
            });
            sender
        });
        let _ = sender.try_send(command);
    }

    fn shell_command(&self) -> Command {
        let program = std::env::var_os("ASTRA_SHELL").unwrap_or_else(|| "astra-shell".into());
        self.client_command(program)
    }

    pub fn spawn_client_command<S: AsRef<std::ffi::OsStr>>(
        &self,
        program: S,
        args: &[String],
    ) -> std::io::Result<Child> {
        self.client_command(program).args(args).spawn()
    }

    fn client_command(&self, program: impl AsRef<std::ffi::OsStr>) -> Command {
        let mut cmd = Command::new(program);
        cmd.env("WAYLAND_DISPLAY", &self.socket_name);
        if let Some(display) = self.xdisplay {
            cmd.env("DISPLAY", format!(":{display}"));
        }
        if let Some(ctl) = &self.ctl_socket_path {
            cmd.env("ASTRA_COMPOSITOR_CTL", ctl);
        }
        cmd
    }

    pub fn publish_activation_environment(&self) {
        if self.greeter_mode || std::env::var_os("ASTRA_DISABLE_ACTIVATION_ENV").is_some() {
            return;
        }
        let mut cmd = Command::new("dbus-update-activation-environment");
        cmd.arg("--systemd")
            .arg("WAYLAND_DISPLAY")
            .arg("XDG_CURRENT_DESKTOP")
            .arg("XDG_SESSION_TYPE");
        cmd.env("WAYLAND_DISPLAY", &self.socket_name);
        cmd.env("XDG_CURRENT_DESKTOP", "AstraOS");
        cmd.env("XDG_SESSION_TYPE", "wayland");
        if let Some(display) = self.xdisplay {
            cmd.arg("DISPLAY");
            cmd.env("DISPLAY", format!(":{display}"));
        }
        std::thread::spawn(move || {
            let _ = cmd.status();
        });
    }

    pub fn map_output(&mut self, name: &str, mode: OutputMode, transform: Transform) -> Output {
        let output = Output::new(
            name.into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: "AstraOS".into(),
                model: name.into(),
            },
        );
        output.create_global::<Self>(&self.display_handle);
        output.change_current_state(Some(mode), Some(transform), None, Some((0, 0).into()));
        output.set_preferred(mode);
        self.space.map_output(&output, (0, 0));
        if !self.output_modes.contains(&mode) {
            self.output_modes.push(mode);
        }
        output
    }

    pub fn send_frames(&self, output: &Output) {
        let elapsed = self.start_time.elapsed();
        if self.lock_active {
            for (lock_out, surface) in &self.lock_surfaces {
                if lock_out == output {
                    send_frames_surface_tree(
                        surface.wl_surface(),
                        output,
                        elapsed,
                        Some(Duration::ZERO),
                        |_, _| Some(output.clone()),
                    );
                }
            }
            return;
        }
        for window in self.space.elements() {
            window.send_frame(output, elapsed, Some(Duration::ZERO), |_, _| {
                Some(output.clone())
            });
        }
        let layer_map = layer_map_for_output(output);
        for layer in layer_map.layers() {
            layer.send_frame(output, elapsed, Some(Duration::ZERO), |_, _| {
                Some(output.clone())
            });
        }
    }

    fn init_wayland_listener(
        display: Display<Astra>,
        event_loop: &mut EventLoop<CalloopData>,
        socket: Option<&str>,
    ) -> AppResult<OsString> {
        let listening_socket = match socket {
            Some(name) => ListeningSocketSource::with_name(name)?,
            None => ListeningSocketSource::new_auto()?,
        };

        let socket_name = listening_socket.socket_name().to_os_string();
        let loop_handle = event_loop.handle();

        loop_handle
            .insert_source(listening_socket, move |client_stream, _, state| {
                if let Err(error) = state
                    .state
                    .display_handle
                    .insert_client(client_stream, Arc::new(ClientState::default()))
                {
                    eprintln!("Could not connect Wayland client: {error}");
                }
            })
            .map_err(|error| error.error)?;

        loop_handle
            .insert_source(
                Generic::new(display, Interest::READ, Mode::Level),
                |_, display, state| {
                    unsafe {
                        display.get_mut().dispatch_clients(&mut state.state)?;
                    }
                    Ok(PostAction::Continue)
                },
            )
            .map_err(|error| error.error)?;

        Ok(socket_name)
    }

    fn init_control_listener<'a>(
        event_loop: &mut EventLoop<'a, CalloopData>,
        socket_name: &OsString,
    ) -> Option<PathBuf> {
        let runtime = std::env::var_os("XDG_RUNTIME_DIR")?;
        let mut file_name = socket_name.clone();
        file_name.push(".ctl");
        let path = PathBuf::from(runtime).join(file_name);
        let _ = fs::remove_file(&path);
        let listener = UnixListener::bind(&path).ok()?;
        let _ = fs::set_permissions(&path, fs::Permissions::from_mode(0o600));
        let _ = listener.set_nonblocking(true);

        let loop_handle = event_loop.handle();
        event_loop
            .handle()
            .insert_source(
                Generic::new(listener, Interest::READ, Mode::Level),
                move |_, listener, data| {
                    while let Ok((stream, _)) = listener.accept() {
                        accept_control_stream(&loop_handle, &mut data.state, stream);
                    }
                    Ok(PostAction::Continue)
                },
            )
            .ok()?;

        Some(path)
    }

    pub fn layer_surface_under(
        &self,
        pos: Point<f64, Logical>,
        layers: &[Layer],
    ) -> Option<(WlSurface, Point<f64, Logical>, bool)> {
        let output = self.space.outputs().next()?;
        let output_geo = self.space.output_geometry(output)?;
        let rel = pos - output_geo.loc.to_f64();
        let map = layer_map_for_output(output);
        for &target_layer in layers {
            for layer in map.layers_on(target_layer) {
                if let Some(geo) = map.layer_geometry(layer)
                    && let Some((wl, offset)) =
                        layer.surface_under(rel - geo.loc.to_f64(), WindowSurfaceType::ALL)
                {
                    let loc = (offset + geo.loc + output_geo.loc).to_f64();
                    let focus_on_click = layer.can_receive_keyboard_focus()
                        && !matches!(layer.namespace(), PANEL_NAMESPACE | DOCK_NAMESPACE);
                    return Some((wl, loc, focus_on_click));
                }
            }
        }
        None
    }

    pub fn has_dismissible_overlay(&self) -> bool {
        let Some(output) = self.space.outputs().next() else {
            return false;
        };
        let map = layer_map_for_output(output);
        map.layers_on(Layer::Overlay)
            .any(|layer| DISMISSIBLE_OVERLAYS.contains(&layer.namespace()))
    }

    pub fn dismissible_overlay_under(&self, pos: Point<f64, Logical>) -> bool {
        let Some(output) = self.space.outputs().next() else {
            return false;
        };
        let Some(output_geo) = self.space.output_geometry(output) else {
            return false;
        };
        let rel = pos - output_geo.loc.to_f64();
        let map = layer_map_for_output(output);
        map.layers_on(Layer::Overlay).any(|layer| {
            DISMISSIBLE_OVERLAYS.contains(&layer.namespace())
                && map.layer_geometry(layer).is_some_and(|geo| {
                    layer
                        .surface_under(rel - geo.loc.to_f64(), WindowSurfaceType::ALL)
                        .is_some()
                })
        })
    }

    pub fn is_panel_under(&self, pos: Point<f64, Logical>) -> bool {
        let Some(output) = self.space.outputs().next() else {
            return false;
        };
        let Some(output_geo) = self.space.output_geometry(output) else {
            return false;
        };
        let rel = pos - output_geo.loc.to_f64();
        let map = layer_map_for_output(output);
        map.layers_on(Layer::Top).any(|layer| {
            layer.namespace() == PANEL_NAMESPACE
                && map.layer_geometry(layer).is_some_and(|geo| {
                    layer
                        .surface_under(rel - geo.loc.to_f64(), WindowSurfaceType::ALL)
                        .is_some()
                })
        })
    }

    pub fn surface_under(
        &self,
        pos: Point<f64, Logical>,
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        if self.lock_active {
            return self
                .lock_surfaces
                .iter()
                .find(|(_, s)| s.wl_surface().alive())
                .map(|(_, s)| (s.wl_surface().clone(), Point::from((0.0, 0.0))));
        }
        if let Some((wl, loc, _)) = self.layer_surface_under(pos, &[Layer::Overlay, Layer::Top]) {
            return Some((wl, loc));
        }
        for window in self.space.elements().rev() {
            let Some(loc) = self.space.element_location(window) else {
                continue;
            };
            let render_loc = loc - window.geometry().loc;
            if let Some((s, p)) =
                window.surface_under(pos - render_loc.to_f64(), WindowSurfaceType::POPUP)
            {
                return Some((s, (p + render_loc).to_f64()));
            }
        }
        if let Some(hit) = self
            .space
            .element_under(pos)
            .and_then(|(window, location)| {
                window
                    .surface_under(pos - location.to_f64(), WindowSurfaceType::ALL)
                    .map(|(s, p)| (s, (p + location).to_f64()))
            })
        {
            return Some(hit);
        }
        self.layer_surface_under(pos, &[Layer::Bottom, Layer::Background])
            .map(|(wl, loc, _)| (wl, loc))
    }

    pub fn dismiss_active_popups(&mut self) {
        let mut roots: Vec<WlSurface> = self
            .space
            .elements()
            .filter_map(|w| w.wl_surface().map(|s| s.into_owned()))
            .collect();
        for output in self.space.outputs() {
            let map = layer_map_for_output(output);
            for layer in map.layers() {
                roots.push(layer.wl_surface().clone());
            }
        }
        for root in roots {
            let popups: Vec<smithay::desktop::PopupKind> =
                PopupManager::popups_for_surface(&root)
                    .map(|(p, _)| p)
                    .collect();
            for popup in popups {
                let _ = PopupManager::dismiss_popup(&root, &popup);
            }
        }
        let serial = SERIAL_COUNTER.next_serial();
        if let Some(pointer) = self.seat.get_pointer()
            && pointer.is_grabbed()
        {
            pointer.unset_grab(self, serial, 0);
        }
        if let Some(keyboard) = self.seat.get_keyboard()
            && keyboard.is_grabbed()
        {
            keyboard.unset_grab(self);
        }
    }

    pub fn note_activity(&mut self) {
        self.note_activity_at(std::time::Instant::now());
    }

    pub fn note_activity_at(&mut self, now: std::time::Instant) {
        self.last_activity = now;
        self.idle_suspended = false;
        if self.display_blanked {
            self.display_blanked = false;
            self.needs_redraw = true;
        }
    }

    pub fn has_active_idle_inhibitor(&mut self) -> bool {
        #[cfg(test)]
        if self.idle_inhibit_test_override {
            return true;
        }
        self.idle_inhibitors.retain(|surface| surface.alive());
        self.idle_inhibitors.iter().any(|surface| {
            let mut root = surface.clone();
            while let Some(parent) = get_parent(&root) {
                root = parent;
            }
            let on_visible_window = self.space.elements().any(|w| {
                w.wl_surface().is_some_and(|s| s.as_ref() == &root)
                    && self.minimized_window(&root).is_none()
            });
            let on_layer = self.space.outputs().any(|output| {
                layer_map_for_output(output)
                    .layers()
                    .any(|layer| layer.wl_surface() == &root)
            });
            on_visible_window || on_layer
        })
    }

    pub fn evaluate_idle(&mut self, now: std::time::Instant) -> Option<std::time::Instant> {
        if self.idle_disabled || self.has_active_idle_inhibitor() {
            return None;
        }
        let elapsed = now.saturating_duration_since(self.last_activity);
        let mut next: Option<std::time::Instant> = None;

        if self.power_config.auto_lock_secs > 0 && !self.lock_active {
            let threshold = Duration::from_secs(u64::from(self.power_config.auto_lock_secs));
            if elapsed >= threshold {
                self.open_lock = true;
            } else {
                let deadline = self.last_activity + threshold;
                next = Some(next.map_or(deadline, |cur| cur.min(deadline)));
            }
        }

        if self.power_config.screen_off_secs > 0 && !self.display_blanked {
            let threshold = Duration::from_secs(u64::from(self.power_config.screen_off_secs));
            if elapsed >= threshold {
                self.display_blanked = true;
                self.needs_redraw = true;
            } else {
                let deadline = self.last_activity + threshold;
                next = Some(next.map_or(deadline, |cur| cur.min(deadline)));
            }
        }

        if self.power_config.suspend_secs > 0 && !self.idle_suspended {
            let threshold = Duration::from_secs(u64::from(self.power_config.suspend_secs));
            if elapsed >= threshold {
                self.request_suspend();
            } else {
                let deadline = self.last_activity + threshold;
                next = Some(next.map_or(deadline, |cur| cur.min(deadline)));
            }
        }

        next
    }

    pub fn prepare_for_sleep(&mut self) {
        if self.greeter_mode {
            return;
        }
        if self.power_config.lock_on_suspend && !self.lock_active {
            self.open_lock = true;
        }
        self.display_blanked = true;
        self.idle_suspended = true;
    }

    pub fn request_suspend(&mut self) {
        if self.greeter_mode {
            return;
        }
        self.prepare_for_sleep();
        self.pending_suspend = true;
    }

    pub fn handle_resume(&mut self) {
        self.pending_suspend = false;
        self.pending_drm_reset = true;
        self.note_activity();
        self.needs_redraw = true;
    }

    pub fn is_sleep_ready(&self) -> bool {
        (!self.power_config.lock_on_suspend || self.lock_active)
            && (!self.drm_mode || self.drm_blanked)
    }

    pub fn handle_lid_switch(&mut self, closed: bool) {
        if !closed {
            self.note_activity();
            return;
        }
        if self.greeter_mode {
            return;
        }
        match self.power_config.lid_close_action {
            astra_ui::LidCloseAction::Nothing => {}
            astra_ui::LidCloseAction::Lock => {
                if !self.lock_active {
                    self.open_lock = true;
                }
                self.display_blanked = true;
                self.needs_redraw = true;
            }
            astra_ui::LidCloseAction::Suspend => {
                self.request_suspend();
                self.needs_redraw = true;
            }
        }
    }
}

impl Drop for Astra {
    fn drop(&mut self) {
        if let Some(path) = self.ctl_socket_path.take() {
            let _ = fs::remove_file(path);
        }
    }
}

const MAX_CTL_REQUEST_BYTES: usize = 64 * 1024;

fn accept_control_stream<'a>(
    loop_handle: &smithay::reexports::calloop::LoopHandle<'a, CalloopData>,
    state: &mut Astra,
    mut stream: UnixStream,
) {
    let _ = stream.set_nonblocking(true);
    let mut buf = Vec::with_capacity(256);
    let mut chunk = [0u8; 4096];
    let mut ready = false;
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => {
                ready = true;
                break;
            }
            Ok(n) => {
                let take = n.min(MAX_CTL_REQUEST_BYTES.saturating_sub(buf.len()));
                buf.extend_from_slice(&chunk[..take]);
                if buf.contains(&b'\n') || buf.len() >= MAX_CTL_REQUEST_BYTES {
                    ready = true;
                    break;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return,
        }
    }
    if ready {
        handle_control_payload(state, &buf, stream);
        return;
    }

    // Slow/partial client: finish reading asynchronously on calloop without stalling the desktop.
    let started = std::time::Instant::now();
    let _ = loop_handle.insert_source(
        Generic::new(stream, Interest::READ, Mode::Level),
        move |_, stream, data| {
            let mut chunk = [0u8; 4096];
            let mut done = false;
            loop {
                match (&**stream).read(&mut chunk) {
                    Ok(0) => {
                        done = true;
                        break;
                    }
                    Ok(n) => {
                        let take = n.min(MAX_CTL_REQUEST_BYTES.saturating_sub(buf.len()));
                        buf.extend_from_slice(&chunk[..take]);
                        if buf.contains(&b'\n') || buf.len() >= MAX_CTL_REQUEST_BYTES {
                            done = true;
                            break;
                        }
                    }
                    Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => break,
                    Err(err) if err.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => return Ok(PostAction::Remove),
                }
            }
            if !done && started.elapsed() > Duration::from_millis(500) {
                return Ok(PostAction::Remove);
            }
            if done {
                if let Ok(reply_stream) = stream.try_clone() {
                    handle_control_payload(&mut data.state, &buf, reply_stream);
                }
                Ok(PostAction::Remove)
            } else {
                Ok(PostAction::Continue)
            }
        },
    );
}

#[cfg(test)]
fn handle_control_stream(state: &mut Astra, mut stream: UnixStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_millis(200)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(200)));
    let mut buf = [0u8; 4096];
    let Ok(n) = stream.read(&mut buf) else {
        return;
    };
    handle_control_payload(state, &buf[..n], stream);
}

fn handle_control_payload(state: &mut Astra, payload: &[u8], mut stream: UnixStream) {
    let line = String::from_utf8_lossy(payload);
    for cmd in line.lines() {
        let trimmed = cmd.trim();
        if let Some(layout) = trimmed.strip_prefix("set-xkb ") {
            if let Err(err) = state.set_xkb_layout(layout) {
                eprintln!("astra-compositor control: {err}");
            }
        } else if let Some(target) = trimmed.strip_prefix("set-xkb-active ") {
            if let Err(err) = state.set_xkb_active(target) {
                eprintln!("astra-compositor control: {err}");
            }
        } else if trimmed == "get-xkb" {
            let _ = writeln!(stream, "{}", state.current_xkb);
        } else if trimmed == "get-active-xkb" {
            let _ = writeln!(stream, "{}", state.active_xkb());
        } else if trimmed == "unfocus-panel" {
            state.focus_shell_bar(PANEL_NAMESPACE, false);
        } else if trimmed == "unfocus-dock" {
            state.focus_shell_bar(DOCK_NAMESPACE, false);
        } else if trimmed == "restore-dock-trash-focus" {
            state.request_dock_trash_focus();
        } else if trimmed == "take-dock-trash-focus" {
            if matches!(state.dock_trash_focus, Some(DockTrashFocus::Ready)) {
                state.dock_trash_focus = None;
                let _ = writeln!(stream, "trash");
            }
        } else if trimmed == "ensure-dock" {
            state.open_dock = true;
        } else if let Some(value) = trimmed.strip_prefix("dock-glass ") {
            if value == "off" {
                if state.dock_glass.take().is_some() {
                    state.needs_redraw = true;
                }
            } else {
                let mut parts = value.split_whitespace();
                if let Some(intensity) = parts
                    .next()
                    .and_then(|s| s.parse::<u8>().ok())
                    .filter(|v| *v <= 100)
                {
                    let corner_radius = parts
                        .next()
                        .and_then(|s| s.parse::<u16>().ok())
                        .unwrap_or(0);
                    let edge = match parts.next() {
                        Some("bottom") => 1,
                        Some("left") => 2,
                        Some("right") => 3,
                        _ => 0,
                    };
                    let dark = matches!(parts.next(), Some("dark"));
                    let next = Some(DockGlassSpec {
                        intensity,
                        corner_radius,
                        edge,
                        dark,
                    });
                    if state.dock_glass != next {
                        state.dock_glass = next;
                        state.needs_redraw = true;
                    }
                }
            }
        } else if trimmed == "get-overlay-glass" {
            let _ = writeln!(stream, "{}", state.supports_overlay_glass);
        } else if trimmed == "get-shell-info" {
            let (w, h) = state
                .space
                .outputs()
                .next()
                .and_then(|output| state.space.output_geometry(output))
                .map_or((1280, 800), |geo| (geo.size.w, geo.size.h));
            let _ = writeln!(stream, "{} {} {}", state.supports_overlay_glass, w, h);
        } else if let Some(rest) = trimmed.strip_prefix("dock-menu\t") {
            if !state.greeter_mode && !state.lock_active {
                let args: Vec<String> = rest.split('\t').map(str::to_owned).collect();
                if args.len() >= 7 {
                    state.open_dock_menu = Some(args);
                }
            }
        } else if let Some(value) = trimmed.strip_prefix("overlay-glass ") {
            match crate::dock_glass::parse_overlay_glass_cmd(value) {
                Some(crate::dock_glass::OverlayGlassCmd::Off(None)) => {
                    if state.overlay_glass.take().is_some() {
                        state.needs_redraw = true;
                    }
                }
                Some(crate::dock_glass::OverlayGlassCmd::Off(Some(ns))) => {
                    if state
                        .overlay_glass
                        .as_ref()
                        .is_some_and(|spec| spec.namespace == ns)
                    {
                        state.overlay_glass = None;
                        state.needs_redraw = true;
                    }
                }
                Some(crate::dock_glass::OverlayGlassCmd::Set(spec)) => {
                    let next = Some(spec);
                    if state.overlay_glass != next {
                        state.overlay_glass = next;
                        state.needs_redraw = true;
                    }
                }
                None => {}
            }
        } else if let Some(value) = trimmed.strip_prefix("panel-glass ") {
            match crate::dock_glass::parse_panel_glass_cmd(value) {
                Some(crate::dock_glass::PanelGlassCmd::Off) => {
                    if state.panel_glass.take().is_some() || state.panel_background_shown {
                        state.panel_background_shown = false;
                        state.needs_redraw = true;
                    }
                }
                Some(crate::dock_glass::PanelGlassCmd::Bar(spec)) => {
                    let next = Some(spec);
                    if state.panel_glass != next || !state.panel_background_shown {
                        state.panel_glass = next;
                        state.panel_background_shown = true;
                        state.needs_redraw = true;
                    }
                }
                Some(crate::dock_glass::PanelGlassCmd::Plate(spec)) => {
                    let next = Some(spec);
                    if state.panel_glass != next || state.panel_background_shown {
                        state.panel_glass = next;
                        state.panel_background_shown = false;
                        state.needs_redraw = true;
                    }
                }
                None => {}
            }
        } else if trimmed == "watch-dock" {
            state.dock_watch(stream);
            return;
        } else if trimmed == "watch-panel" {
            state.panel_watch(stream);
            return;
        } else if trimmed == "get-panel-overlay" {
            let _ = writeln!(
                stream,
                "{}",
                state.active_panel_overlay.as_deref().unwrap_or("none")
            );
        } else if trimmed == "panel-refresh" {
            state.notify_panel_refresh();
        } else if let Some(rest) = trimmed.strip_prefix("status-popup ") {
            let mut parts = rest.split_whitespace();
            if let (Some(kind), Some(anchor)) = (
                parts
                    .next()
                    .filter(|k| matches!(*k, "wifi" | "bluetooth" | "battery" | "sound" | "input")),
                parts.next().and_then(|s| s.parse::<i32>().ok()),
            ) && !state.greeter_mode
                && !state.lock_active
            {
                state.open_status_popup = Some((kind.to_owned(), anchor));
            }
        } else if trimmed == "get-dock-state" {
            if !state.greeter_mode && !state.lock_active {
                let _ = stream.write_all(state.dock_snapshot().as_bytes());
            }
        } else if trimmed == "dock-origin" {
            if !state.greeter_mode
                && !state.lock_active
                && let Some(output) = state.space.outputs().next()
            {
                let map = layer_map_for_output(output);
                if let Some(bounds) = map
                    .layers()
                    .find(|layer| layer.namespace() == DOCK_NAMESPACE)
                    .and_then(|layer| map.layer_geometry(layer))
                {
                    let _ = writeln!(stream, "{} {}", bounds.loc.x, bounds.loc.y);
                }
            }
        } else if let Some(app) = trimmed.strip_prefix("new-dock ") {
            if !state.greeter_mode && !state.lock_active {
                state.new_dock_window(app);
            }
        } else if let Some(app) = trimmed.strip_prefix("close-dock ") {
            if !state.greeter_mode && !state.lock_active {
                state.close_dock_windows(app);
            }
        } else if let Some(app) = trimmed.strip_prefix("minimize-dock ") {
            if !state.greeter_mode && !state.lock_active {
                state.minimize_dock_app(app);
            }
        } else if let Some(app) = trimmed.strip_prefix("activate-dock ") {
            if !state.greeter_mode && !state.lock_active {
                let _ = writeln!(stream, "{}", state.activate_dock_app(app));
            }
        } else if let Some(app) = trimmed.strip_prefix("dock-windows ") {
            if !state.greeter_mode && !state.lock_active {
                let _ = stream.write_all(state.dock_windows(app).as_bytes());
            }
        } else if let Some(raw_id) = trimmed.strip_prefix("focus-dock-window ") {
            if !state.greeter_mode
                && !state.lock_active
                && let Ok(id) = raw_id.trim().parse::<u64>()
            {
                state.focus_dock_window(id);
            }
        } else if let Some(app) = trimmed.strip_prefix("show-all-dock ") {
            if !state.greeter_mode && !state.lock_active {
                state.show_all_dock_windows(app);
            }
        } else if let Some(app) = trimmed.strip_prefix("hide-dock ") {
            if !state.greeter_mode && !state.lock_active {
                state.hide_dock_app(app);
            }
        } else if trimmed == "list-windows" {
            if !state.greeter_mode && !state.lock_active {
                let _ = stream.write_all(state.format_windows().as_bytes());
            }
        } else if let Some(rest) = trimmed.strip_prefix("capture-frame ") {
            if state.greeter_mode || state.lock_active {
                let _ = writeln!(stream, "err locked");
            } else if let Some((rect, path)) = parse_capture_frame_cmd(rest) {
                state.pending_screenshot = Some(PendingScreenshot {
                    rect,
                    path,
                    reply: stream,
                });
                state.needs_redraw = true;
                return;
            } else {
                let _ = writeln!(stream, "err invalid-capture-command");
            }
        } else if trimmed == "screenshot" {
            if !state.greeter_mode && !state.lock_active {
                state.open_screenshot = Some("toggle".to_owned());
            }
        } else if let Some(mode) = trimmed.strip_prefix("screenshot ") {
            let mode = mode.trim();
            if matches!(mode, "full" | "window" | "selection" | "full-now")
                && !state.greeter_mode
                && !state.lock_active
            {
                state.open_screenshot = Some(mode.to_owned());
            }
        } else if trimmed == "get-outputs" {
            let _ = stream.write_all(state.format_outputs().as_bytes());
        } else if let Some(val) = trimmed.strip_prefix("set-scale ") {
            if let Ok(scale) = val.trim().parse::<i32>() {
                state.set_output_scale(scale);
            }
        } else if let Some(val) = trimmed.strip_prefix("set-transform ") {
            let t = match val.trim() {
                "90" => Transform::_90,
                "180" => Transform::_180,
                "270" => Transform::_270,
                _ => Transform::Normal,
            };
            state.set_output_transform(t);
        } else if trimmed == "lock" {
            if !state.greeter_mode && !state.lock_active {
                state.open_lock = true;
            }
        } else if trimmed == "launcher" {
            if !state.greeter_mode && !state.lock_active {
                state.open_launcher = true;
            }
        } else if trimmed == "system-menu" {
            if !state.greeter_mode && !state.lock_active {
                state.open_system_menu = true;
            }
        } else if let Some(rest) = trimmed.strip_prefix("app-menu\t") {
            let mut parts = rest.split('\t');
            if let (Some(key), Some(anchor)) = (
                parts.next().filter(|k| !k.is_empty()),
                parts.next().and_then(|s| s.parse::<i32>().ok()),
            ) && !state.greeter_mode
                && !state.lock_active
            {
                state.open_app_menu = Some((key.to_owned(), anchor));
            }
        } else if let Some(rest) = trimmed.strip_prefix("tray-menu\t") {
            let mut parts = rest.split('\t');
            if let (Some(service), Some(menu_path), Some(anchor), None) = (
                parts.next().filter(|s| {
                    !s.is_empty() && !s.chars().any(|c| c.is_whitespace() || c.is_control())
                }),
                parts.next().filter(|p| {
                    p.starts_with('/') && !p.chars().any(|c| c.is_whitespace() || c.is_control())
                }),
                parts.next().and_then(|s| s.parse::<i32>().ok()),
                parts.next(),
            ) && !state.greeter_mode
                && !state.lock_active
            {
                state.open_tray_menu = Some((service.to_owned(), menu_path.to_owned(), anchor));
            }
        } else if trimmed == "about" {
            if !state.greeter_mode && !state.lock_active {
                state.open_about = true;
            }
        } else if matches!(trimmed, "quick-settings" | "control-center") {
            if !state.greeter_mode && !state.lock_active {
                state.open_quick_settings = true;
            }
        } else if trimmed == "notification-center" {
            if !state.greeter_mode && !state.lock_active {
                state.open_notification_center = true;
            }
        } else if trimmed == "notification-banner" {
            if !state.greeter_mode && !state.lock_active {
                state.open_notification_banner = true;
            }
        } else if trimmed == "reload-input" {
            state.reload_input_config();
        } else if trimmed == "get-input-config" {
            let _ = writeln!(
                stream,
                "tap={} natural_scroll={} dwt={} pointer_speed={:.2} xkb_toggle={}",
                state.input_config.tap_to_click,
                state.input_config.natural_scroll,
                state.input_config.disable_while_typing,
                state.input_config.pointer_speed,
                state.input_config.xkb_toggle,
            );
        } else if trimmed == "reload-power" {
            state.power_config = astra_ui::PowerConfig::current();
            state.note_activity();
        } else if matches!(trimmed, "get-power-config" | "power-status") {
            let inhibited = state.has_active_idle_inhibitor();
            let _ = writeln!(
                stream,
                "screen_off={} auto_lock={} suspend={} lock_on_suspend={} lid={} inhibited={}",
                state.power_config.screen_off_secs,
                state.power_config.auto_lock_secs,
                state.power_config.suspend_secs,
                state.power_config.lock_on_suspend,
                state.power_config.lid_close_action.as_str(),
                inhibited,
            );
        } else if trimmed == "suspend" {
            if !state.greeter_mode {
                state.request_suspend();
            }
        } else if trimmed == "prepare-sleep" {
            if !state.greeter_mode {
                state.prepare_for_sleep();
            }
        } else if trimmed == "resume-from-sleep" {
            if !state.greeter_mode {
                state.handle_resume();
            }
        } else if trimmed == "is-sleep-ready" {
            let _ = writeln!(stream, "{}", if state.is_sleep_ready() { "yes" } else { "no" });
        } else if trimmed == "logout" {
            if !state.greeter_mode && !state.lock_active {
                state.running = false;
            }
        } else if let Some(rest) = trimmed.strip_prefix("spawn\t") {
            let mut parts = rest.split('\t');
            if let Some(prog) = parts.next().filter(|s| !s.is_empty()) {
                let args: Vec<String> = parts.map(str::to_owned).collect();
                state.pending_spawns.push((prog.to_owned(), args));
            }
        } else if let Some(rest) = trimmed.strip_prefix("spawn ") {
            let mut parts = rest.split_whitespace();
            if let Some(prog) = parts.next() {
                let args: Vec<String> = parts.map(str::to_owned).collect();
                state.pending_spawns.push((prog.to_owned(), args));
            }
        }
    }
}

pub fn resolve_xkb_config(input_config: &astra_ui::InputConfig) -> (String, Option<String>) {
    let env_layout = std::env::var("XKB_DEFAULT_LAYOUT")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let layout = env_layout
        .or_else(|| read_xkb_layout_from_system_toml(Path::new("/etc/astraos/system.toml")))
        .unwrap_or_else(|| "us".to_owned());
    let env_options = std::env::var("XKB_DEFAULT_OPTIONS")
        .ok()
        .map(|s| s.trim().to_owned())
        .filter(|s| !s.is_empty());
    let options = env_options.or_else(|| {
        if layout.contains(',') {
            Some(astra_ui::sanitize_xkb_toggle(&input_config.xkb_toggle).to_owned())
        } else {
            None
        }
    });
    (layout, options)
}

fn read_xkb_layout_from_system_toml(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("xkb_layout") {
            let value = rest.trim_start().strip_prefix('=')?.trim();
            let unquoted = value.strip_prefix('"')?.strip_suffix('"')?.trim();
            if !unquoted.is_empty() {
                return Some(unquoted.to_owned());
            }
        }
    }
    None
}

#[derive(Default)]
pub struct ClientState {
    pub compositor_state: CompositorClientState,
}

impl ClientData for ClientState {
    fn initialized(&self, _client_id: ClientId) {}
    fn disconnected(&self, _client_id: ClientId, _reason: DisconnectReason) {}
}

#[cfg(test)]
pub(crate) static TEST_ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[cfg(test)]
mod tests {
    use smithay::reexports::wayland_server::{Resource, backend::ObjectId};

    use super::*;

    #[test]
    fn setting_keyboard_focus_keeps_the_compositor_responsive() {
        let (done, completed) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut event_loop = EventLoop::try_new().unwrap();
            let display = Display::new().unwrap();
            let mut state = {
                let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|err| err.into_inner());
                let runtime =
                    std::env::temp_dir().join(format!("astra-focus-test-{}", std::process::id()));
                fs::create_dir_all(&runtime).unwrap();
                let previous_runtime = std::env::var_os("XDG_RUNTIME_DIR");
                // SAFETY: serialized by TEST_ENV_LOCK in unit tests.
                unsafe { std::env::set_var("XDG_RUNTIME_DIR", &runtime) };
                let state = Astra::new(&mut event_loop, display, None, false);
                // SAFETY: still holding TEST_ENV_LOCK.
                unsafe {
                    if let Some(previous) = previous_runtime {
                        std::env::set_var("XDG_RUNTIME_DIR", previous);
                    } else {
                        std::env::remove_var("XDG_RUNTIME_DIR");
                    }
                }
                state.unwrap()
            };

            // An inert surface is enough to run the seat focus callback without a client.
            let surface = WlSurface::from_id(&state.display_handle, ObjectId::null()).unwrap();
            let keyboard = state.seat.get_keyboard().unwrap();
            keyboard.set_focus(
                &mut state,
                Some(surface.clone()),
                SERIAL_COUNTER.next_serial(),
            );
            assert_eq!(keyboard.current_focus(), Some(surface));
            state.publish_dock();
            done.send(()).unwrap();
        });
        completed
            .recv_timeout(Duration::from_secs(5))
            .expect("keyboard focus and dock publication must complete");
    }
    use std::io::Read;

    #[test]
    fn locked_control_socket_blocks_logout_and_capture_frame() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let runtime =
            std::env::temp_dir().join(format!("astra-lock-ctl-test-{}", std::process::id()));
        std::fs::create_dir_all(&runtime).unwrap();
        // SAFETY: serialized by TEST_ENV_LOCK in unit tests.
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", &runtime);
        }

        let mut event_loop = EventLoop::try_new().unwrap();
        let display = Display::new().unwrap();
        let mut state = Astra::new(&mut event_loop, display, None, false).unwrap();
        state.lock_active = true;

        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_all(b"logout\n").unwrap();
        let _ = client.shutdown(std::net::Shutdown::Write);
        handle_control_stream(&mut state, server);
        assert!(state.running, "logout must be ignored while locked");

        let (mut client, server) = UnixStream::pair().unwrap();
        client
            .write_all(b"capture-frame full\t/tmp/leak.png\n")
            .unwrap();
        let _ = client.shutdown(std::net::Shutdown::Write);
        handle_control_stream(&mut state, server);
        assert!(
            state.pending_screenshot.is_none(),
            "capture-frame must not arm screenshot while locked"
        );
        let mut reply = String::new();
        let _ = client.read_to_string(&mut reply);
        assert_eq!(reply.trim(), "err locked");

        drop(state);
        let _ = fs::remove_dir_all(&runtime);
    }

    #[test]
    fn idle_evaluator_schedules_exact_deadlines_and_transitions_cleanly() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let runtime =
            std::env::temp_dir().join(format!("astra-idle-test-{}", std::process::id()));
        std::fs::create_dir_all(&runtime).unwrap();
        // SAFETY: serialized by TEST_ENV_LOCK.
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", &runtime);
        }
        let mut event_loop = EventLoop::try_new().unwrap();
        let display = Display::new().unwrap();
        let mut state = Astra::new(&mut event_loop, display, None, false).unwrap();
        state.idle_disabled = false;
        let base = std::time::Instant::now();
        state.note_activity_at(base);
        state.power_config = astra_ui::PowerConfig {
            screen_off_secs: 60,
            auto_lock_secs: 30,
            suspend_secs: 120,
            lock_on_suspend: true,
            lid_close_action: astra_ui::LidCloseAction::Suspend,
        };

        assert_eq!(state.evaluate_idle(base), Some(base + Duration::from_secs(30)));
        assert!(!state.open_lock);
        assert!(!state.display_blanked);
        assert!(!state.pending_suspend);

        // At +30s: auto-lock fires, next deadline is screen_off (+60s).
        assert_eq!(
            state.evaluate_idle(base + Duration::from_secs(30)),
            Some(base + Duration::from_secs(60))
        );
        assert!(state.open_lock);
        assert!(!state.display_blanked);

        // At +60s: screen blanks, next deadline is suspend (+120s).
        assert_eq!(
            state.evaluate_idle(base + Duration::from_secs(60)),
            Some(base + Duration::from_secs(120))
        );
        assert!(state.display_blanked);

        // At +120s: suspend triggers, no further deadlines remain.
        assert_eq!(state.evaluate_idle(base + Duration::from_secs(120)), None);
        assert!(state.pending_suspend);

        // Activity wakes display and clears idle_suspended.
        state.pending_suspend = false;
        state.note_activity_at(base + Duration::from_secs(125));
        assert!(!state.display_blanked);
        assert!(!state.idle_suspended);

        drop(state);
        let _ = fs::remove_dir_all(&runtime);
    }

    #[test]
    fn lid_switch_respects_configured_policy() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let runtime =
            std::env::temp_dir().join(format!("astra-lid-test-{}", std::process::id()));
        std::fs::create_dir_all(&runtime).unwrap();
        // SAFETY: serialized by TEST_ENV_LOCK.
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", &runtime);
        }
        let mut event_loop = EventLoop::try_new().unwrap();
        let display = Display::new().unwrap();
        let mut state = Astra::new(&mut event_loop, display, None, false).unwrap();

        state.power_config.lid_close_action = astra_ui::LidCloseAction::Nothing;
        state.handle_lid_switch(true);
        assert!(!state.open_lock);
        assert!(!state.display_blanked);
        assert!(!state.pending_suspend);

        state.power_config.lid_close_action = astra_ui::LidCloseAction::Lock;
        state.handle_lid_switch(true);
        assert!(state.open_lock);
        assert!(state.display_blanked);
        assert!(!state.pending_suspend);

        state.open_lock = false;
        state.handle_lid_switch(false);
        assert!(!state.display_blanked);

        state.power_config.lid_close_action = astra_ui::LidCloseAction::Suspend;
        state.power_config.lock_on_suspend = true;
        state.handle_lid_switch(true);
        assert!(state.open_lock);
        assert!(state.display_blanked);
        assert!(state.pending_suspend);

        drop(state);
        let _ = fs::remove_dir_all(&runtime);
    }

    #[test]
    fn sleep_prepare_readiness_and_resume_preserve_session_and_lock() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let runtime =
            std::env::temp_dir().join(format!("astra-sleep-test-{}", std::process::id()));
        std::fs::create_dir_all(&runtime).unwrap();
        // SAFETY: serialized by TEST_ENV_LOCK.
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", &runtime);
        }
        let mut event_loop = EventLoop::try_new().unwrap();
        let display = Display::new().unwrap();
        let mut state = Astra::new(&mut event_loop, display, None, false).unwrap();
        state.power_config.lock_on_suspend = true;

        // Non-DRM mode: readiness depends only on lock_active when lock_on_suspend is true.
        state.drm_mode = false;
        state.prepare_for_sleep();
        assert!(state.open_lock);
        assert!(state.display_blanked);
        assert!(state.idle_suspended);
        assert!(!state.pending_suspend);
        assert!(!state.is_sleep_ready());

        state.lock_active = true;
        assert!(state.is_sleep_ready());

        // DRM mode: readiness also requires drm_blanked.
        state.drm_mode = true;
        state.drm_blanked = false;
        assert!(!state.is_sleep_ready());
        state.drm_blanked = true;
        assert!(state.is_sleep_ready());

        // Without lock_on_suspend, readiness still waits for drm_blanked in DRM mode.
        state.lock_active = false;
        state.power_config.lock_on_suspend = false;
        state.drm_blanked = false;
        assert!(!state.is_sleep_ready());
        state.drm_blanked = true;
        assert!(state.is_sleep_ready());

        // request_suspend marks pending_suspend and prepares sleep state.
        state.power_config.lock_on_suspend = true;
        state.open_lock = false;
        state.lock_active = false;
        state.request_suspend();
        assert!(state.pending_suspend);
        assert!(state.open_lock);
        assert!(state.display_blanked);

        // Resume clears suspend/blank state, schedules DRM reset, and keeps lock_active intact.
        state.lock_active = true;
        state.needs_redraw = false;
        state.handle_resume();
        assert!(!state.pending_suspend);
        assert!(state.pending_drm_reset);
        assert!(!state.display_blanked);
        assert!(!state.idle_suspended);
        assert!(state.needs_redraw);
        assert!(state.lock_active);

        drop(state);
        let _ = fs::remove_dir_all(&runtime);
    }

    #[test]
    fn tray_menu_control_command_validates_service_path_and_lock_state() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let runtime =
            std::env::temp_dir().join(format!("astra-tray-ctl-test-{}", std::process::id()));
        std::fs::create_dir_all(&runtime).unwrap();
        // SAFETY: serialized by TEST_ENV_LOCK.
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", &runtime);
        }
        let mut event_loop = EventLoop::try_new().unwrap();
        let display = Display::new().unwrap();
        let mut state = Astra::new(&mut event_loop, display, None, false).unwrap();

        let send = |state: &mut Astra, msg: &[u8]| {
            let (mut client, server) = UnixStream::pair().unwrap();
            client.write_all(msg).unwrap();
            let _ = client.shutdown(std::net::Shutdown::Write);
            handle_control_stream(state, server);
        };

        // Invalid path (must start with '/') is ignored.
        send(&mut state, b"tray-menu\t:1.42\tMenuBar\t980\n");
        assert_eq!(state.open_tray_menu, None);

        // Valid command arms open_tray_menu when unlocked.
        send(&mut state, b"tray-menu\t:1.42\t/MenuBar\t980\n");
        assert_eq!(
            state.open_tray_menu,
            Some((":1.42".to_owned(), "/MenuBar".to_owned(), 980))
        );

        // Ignored while locked.
        state.open_tray_menu = None;
        state.lock_active = true;
        send(&mut state, b"tray-menu\t:1.42\t/MenuBar\t980\n");
        assert_eq!(state.open_tray_menu, None);

        drop(state);
        let _ = fs::remove_dir_all(&runtime);
    }

    #[test]
    fn idle_inhibitor_blocks_deadlines_and_uninhibit_resets_activity() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let runtime =
            std::env::temp_dir().join(format!("astra-inhibit-test-{}", std::process::id()));
        std::fs::create_dir_all(&runtime).unwrap();
        // SAFETY: serialized by TEST_ENV_LOCK.
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", &runtime);
        }
        let mut event_loop = EventLoop::try_new().unwrap();
        let display = Display::new().unwrap();
        let mut state = Astra::new(&mut event_loop, display, None, false).unwrap();
        state.idle_disabled = false;
        let base = std::time::Instant::now();
        state.note_activity_at(base);
        state.power_config = astra_ui::PowerConfig {
            screen_off_secs: 60,
            auto_lock_secs: 30,
            suspend_secs: 120,
            lock_on_suspend: true,
            lid_close_action: astra_ui::LidCloseAction::Suspend,
        };

        state.idle_inhibit_test_override = true;
        assert!(state.has_active_idle_inhibitor());
        assert_eq!(
            state.evaluate_idle(base + Duration::from_secs(180)),
            None
        );
        assert!(!state.open_lock);
        assert!(!state.display_blanked);
        assert!(!state.pending_suspend);

        // Removing the inhibitor resets last_activity so timers start fresh.
        state.idle_inhibit_test_override = false;
        let uninhibit_time = base + Duration::from_secs(200);
        state.note_activity_at(uninhibit_time);
        assert_eq!(
            state.evaluate_idle(uninhibit_time),
            Some(uninhibit_time + Duration::from_secs(30))
        );
        assert!(!state.open_lock);

        drop(state);
        let _ = fs::remove_dir_all(&runtime);
    }

    #[test]
    fn reload_input_updates_config_and_get_input_config_reports_it() {
        let _guard = TEST_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let root = std::env::temp_dir().join(format!("astra-input-ctl-test-{}", std::process::id()));
        let runtime = root.join("run");
        let config = root.join("cfg");
        fs::create_dir_all(&runtime).unwrap();
        fs::create_dir_all(&config).unwrap();
        let prev_runtime = std::env::var_os("XDG_RUNTIME_DIR");
        let prev_config = std::env::var_os("XDG_CONFIG_HOME");
        // SAFETY: serialized by TEST_ENV_LOCK in unit tests.
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", &runtime);
            std::env::set_var("XDG_CONFIG_HOME", &config);
        }

        let mut event_loop = EventLoop::try_new().unwrap();
        let display = Display::new().unwrap();
        let mut state = Astra::new(&mut event_loop, display, None, false).unwrap();
        state.set_xkb_layout("us,ua").unwrap();

        let cfg = astra_ui::InputConfig {
            tap_to_click: false,
            natural_scroll: false,
            disable_while_typing: false,
            pointer_speed: 0.45,
            xkb_toggle: "grp:win_space_toggle".to_owned(),
        };
        cfg.save_user().expect("save input.toml");

        let (mut client, server) = UnixStream::pair().unwrap();
        client.write_all(b"reload-input\nget-input-config\n").unwrap();
        let _ = client.shutdown(std::net::Shutdown::Write);
        handle_control_stream(&mut state, server);

        let mut reply = String::new();
        let _ = client.read_to_string(&mut reply);
        assert_eq!(
            reply.trim(),
            "tap=false natural_scroll=false dwt=false pointer_speed=0.45 xkb_toggle=grp:win_space_toggle"
        );
        assert_eq!(state.input_config, cfg);

        drop(state);
        // SAFETY: serialized by TEST_ENV_LOCK.
        unsafe {
            if let Some(prev) = prev_runtime {
                std::env::set_var("XDG_RUNTIME_DIR", prev);
            } else {
                std::env::remove_var("XDG_RUNTIME_DIR");
            }
            if let Some(prev) = prev_config {
                std::env::set_var("XDG_CONFIG_HOME", prev);
            } else {
                std::env::remove_var("XDG_CONFIG_HOME");
            }
        }
        let _ = fs::remove_dir_all(&root);
    }
}
