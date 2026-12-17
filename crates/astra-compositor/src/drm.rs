use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        allocator::{
            Allocator, Fourcc,
            dmabuf::Dmabuf,
            gbm::{GbmAllocator, GbmBuffer, GbmBufferFlags, GbmDevice},
        },
        drm::{DrmDevice, DrmDeviceFd, DrmEvent, DrmNode, DrmSurface, GbmBufferedSurface},
        egl::{EGLContext, EGLDisplay},
        input::InputEvent,
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            Bind, ImportDma, Texture,
            damage::OutputDamageTracker,
            element::{
                Kind,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            },
            gles::GlesRenderer,
            pixman::PixmanRenderer,
        },
        session::{Event as SessionEvent, Session, libseat::LibSeatSession},
        udev::primary_gpu,
    },
    output::{Mode, Output},
    reexports::{
        calloop::EventLoop,
        drm::control::{Device, ModeTypeFlags, connector},
        input::{DeviceCapability, Libinput},
        rustix::fs::OFlags,
    },
    utils::{DeviceFd, Transform},
};
use smithay::reexports::input::TapButtonMap;

use crate::{
    AppResult, CalloopData,
    cursor::CursorCache,
    dock_glass::{DockGlassRenderer, OutputElement, insert_backdrop, insert_overlay_backdrop},
    input::keyboard_leds,
    panel_contrast::PanelContrast,
    rounded_window::build_scene_elements,
    screenshot::{ScreenshotRenderer, fulfill_pending_screenshot},
    state::BACKGROUND,
    wallpaper::WallpaperBuffer,
};

const FLIP_TIMEOUT: Duration = Duration::from_secs(2);
const DRM_RETRY_DELAY: Duration = Duration::from_millis(100);

pub(crate) fn apply_input_config_to_device(
    device: &mut smithay::reexports::input::Device,
    cfg: &astra_ui::InputConfig,
) {
    if device.config_tap_finger_count() > 0 {
        let _ = device.config_tap_set_enabled(cfg.tap_to_click);
        let _ = device.config_tap_set_drag_enabled(cfg.tap_to_click);
        let _ = device.config_tap_set_button_map(TapButtonMap::LeftRightMiddle);
    }
    if device.config_scroll_has_natural_scroll() {
        let _ = device.config_scroll_set_natural_scroll_enabled(cfg.natural_scroll);
    }
    if device.config_dwt_is_available() {
        let _ = device.config_dwt_set_enabled(cfg.disable_while_typing);
    }
    if device.config_accel_is_available() {
        let _ = device.config_accel_set_speed(f64::from(cfg.pointer_speed.clamp(-1.0, 1.0)));
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlankAction {
    None,
    ClearSurface,
    Unblank,
}

#[derive(Debug)]
struct DrmRenderState {
    active: bool,
    blanked: bool,
    pending: bool,
    pending_since: Option<Instant>,
    deferred_frame_deadline: Option<Instant>,
    retry_deadline: Option<Instant>,
}

impl DrmRenderState {
    fn new() -> Self {
        Self {
            active: true,
            blanked: false,
            pending: false,
            pending_since: None,
            deferred_frame_deadline: None,
            retry_deadline: None,
        }
    }

    fn sync_blank(&mut self, want_blanked: bool) -> BlankAction {
        if !self.active {
            return BlankAction::None;
        }
        if want_blanked && !self.blanked {
            if self.pending {
                // Wait for the in-flight page flip to settle before clearing CRTC/planes.
                return BlankAction::None;
            }
            self.blanked = true;
            self.deferred_frame_deadline = None;
            self.retry_deadline = None;
            return BlankAction::ClearSurface;
        }
        if !want_blanked && self.blanked {
            self.blanked = false;
            self.deferred_frame_deadline = None;
            self.retry_deadline = None;
            return BlankAction::Unblank;
        }
        BlankAction::None
    }

    fn should_render(&self, want_blanked: bool, needs_redraw: bool) -> bool {
        self.active && !self.pending && !self.blanked && !want_blanked && needs_redraw
    }

    fn on_pause(&mut self) {
        self.active = false;
        self.deferred_frame_deadline = None;
        self.retry_deadline = None;
    }

    fn on_activate_or_resume(&mut self) {
        self.active = true;
        self.blanked = false;
        self.pending = false;
        self.pending_since = None;
        self.deferred_frame_deadline = None;
        self.retry_deadline = None;
    }

    fn on_flip_queued(&mut self, now: Instant) {
        self.pending = true;
        self.pending_since = Some(now);
        self.deferred_frame_deadline = None;
        self.retry_deadline = None;
    }

    fn on_vblank(&mut self) {
        self.pending = false;
        self.pending_since = None;
        self.deferred_frame_deadline = None;
    }

    fn on_drm_error(&mut self, now: Instant) {
        self.pending = false;
        self.pending_since = None;
        self.deferred_frame_deadline = None;
        self.retry_deadline = Some(now + DRM_RETRY_DELAY);
    }

    fn on_flip_timeout(&mut self) {
        self.pending = false;
        self.pending_since = None;
        self.deferred_frame_deadline = None;
    }

    fn flip_timed_out(&self, now: Instant) -> bool {
        self.active
            && self.pending
            && self
                .pending_since
                .is_some_and(|t| now.saturating_duration_since(t) >= FLIP_TIMEOUT)
    }

    fn retry_due(&self, now: Instant, want_blanked: bool) -> bool {
        self.active
            && !self.pending
            && !self.blanked
            && !want_blanked
            && self.retry_deadline.is_some_and(|d| now >= d)
    }

    fn next_deadline(&self, want_blanked: bool) -> Option<Instant> {
        let mut min_deadline = if self.active && !self.pending && !self.blanked && !want_blanked {
            match (self.deferred_frame_deadline, self.retry_deadline) {
                (Some(a), Some(b)) => Some(a.min(b)),
                (a, b) => a.or(b),
            }
        } else {
            None
        };
        if self.active && self.pending
            && let Some(t) = self.pending_since
        {
            let timeout = t + FLIP_TIMEOUT;
            min_deadline = Some(min_deadline.map_or(timeout, |cur| cur.min(timeout)));
        }
        min_deadline
    }
}

#[derive(Clone, Copy)]
enum SessionChange {
    Pause,
    Activate,
}

struct Scanout {
    device: DrmDevice,
    surface: DrmSurface,
    mode: Mode,
    gbm: GbmDevice<DrmDeviceFd>,
    render_node: Option<DrmNode>,
    presented: Rc<Cell<bool>>,
    session_change: Rc<Cell<Option<SessionChange>>>,
}

pub fn run(event_loop: &mut EventLoop<CalloopData>, data: &mut CalloopData) -> AppResult {
    let (mut session, notifier) = LibSeatSession::new()?;
    let seat = session.seat();
    let path = primary_gpu(&seat)?.ok_or("No DRM GPU on the active seat")?;
    let fd = session.open(&path, OFlags::RDWR | OFlags::CLOEXEC | OFlags::NONBLOCK)?;
    let fd = DrmDeviceFd::new(DeviceFd::from(fd));
    let (mut device, drm_events) = DrmDevice::new(fd.clone(), true)?;
    let gbm = GbmDevice::new(fd)?;

    let resources = device.resource_handles()?;
    let connector = resources
        .connectors()
        .iter()
        .filter_map(|handle| device.get_connector(*handle, true).ok())
        .find(|info| info.state() == connector::State::Connected && !info.modes().is_empty())
        .ok_or("No connected DRM output")?;
    let available_modes: Vec<Mode> = connector.modes().iter().copied().map(Mode::from).collect();
    data.state.output_modes = available_modes;
    let mode = connector
        .modes()
        .iter()
        .copied()
        .find(|mode| mode.mode_type().contains(ModeTypeFlags::PREFERRED))
        .unwrap_or(connector.modes()[0]);
    let crtc = connector
        .encoders()
        .iter()
        .filter_map(|encoder| device.get_encoder(*encoder).ok())
        .flat_map(|encoder| resources.filter_crtcs(encoder.possible_crtcs()))
        .next()
        .ok_or("No compatible DRM controller")?;
    let connector_handle = connector.handle();
    let surface = device.create_surface(crtc, mode, &[connector_handle])?;

    let mut input = Libinput::new_with_udev(LibinputSessionInterface::from(session));
    input
        .udev_assign_seat(&seat)
        .map_err(|()| "Could not assign input to the active seat")?;
    let mut session_input = input.clone();
    let session_change = Rc::new(Cell::new(None));
    let change = session_change.clone();
    event_loop
        .handle()
        .insert_source(
            LibinputInputBackend::new(input),
            |event, _, data| match event {
                InputEvent::DeviceAdded { mut device } => {
                    apply_input_config_to_device(&mut device, &data.state.input_config);
                    if device.has_capability(DeviceCapability::Pointer) {
                        data.state.pointer_devices.push(device.clone());
                    }
                    if device.has_capability(DeviceCapability::Keyboard) {
                        if let Some(keyboard) = data.state.seat.get_keyboard() {
                            device.led_update(keyboard_leds(keyboard.led_state()));
                        }
                        data.state.keyboards.push(device);
                    }
                }
                InputEvent::DeviceRemoved { device } => {
                    data.state
                        .pointer_devices
                        .retain(|pointer| pointer != &device);
                    data.state.keyboards.retain(|keyboard| keyboard != &device);
                }
                other => data.state.process_input_event(other),
            },
        )
        .map_err(|error| error.error)?;
    event_loop
        .handle()
        .insert_source(notifier, move |event, _, _| match event {
            SessionEvent::PauseSession => {
                session_input.suspend();
                change.set(Some(SessionChange::Pause));
            }
            SessionEvent::ActivateSession => {
                if session_input.resume().is_err() {
                    eprintln!("Could not resume libinput");
                }
                change.set(Some(SessionChange::Activate));
            }
        })
        .map_err(|error| error.error)?;

    let presented = Rc::new(Cell::new(false));
    let event_presented = presented.clone();
    event_loop
        .handle()
        .insert_source(drm_events, move |event, _, _| match event {
            DrmEvent::VBlank(event_crtc) if event_crtc == crtc => event_presented.set(true),
            DrmEvent::Error(error) => eprintln!("DRM event: {error}"),
            _ => (),
        })
        .map_err(|error| error.error)?;

    let scanout = Scanout {
        device,
        surface,
        mode: Mode::from(mode),
        gbm,
        render_node: DrmNode::from_path(&path).ok(),
        presented,
        session_change,
    };
    if std::env::var_os("ASTRA_SOFTWARE_RENDERER").is_none() {
        match gles_renderer(&scanout.gbm) {
            Ok(renderer) => return render(event_loop, data, scanout, renderer, false),
            Err(error) => eprintln!("EGL unavailable ({error}), using software rendering"),
        }
    }
    render(event_loop, data, scanout, PixmanRenderer::new()?, true)
}

fn gles_renderer(gbm: &GbmDevice<DrmDeviceFd>) -> AppResult<GlesRenderer> {
    // The GBM clone owns the DRM descriptor for the display's lifetime.
    let display = unsafe { EGLDisplay::new(gbm.clone())? };
    let context = EGLContext::new(&display)?;
    // This backend creates and uses the context on the compositor thread.
    Ok(unsafe { GlesRenderer::new(context)? })
}

fn recover_drm_surface<A, U>(
    surface: &mut GbmBufferedSurface<A, U>,
    tracker: &mut OutputDamageTracker,
    output: &Output,
    presented: &Rc<Cell<bool>>,
) where
    A: Allocator<Buffer = GbmBuffer> + 'static,
    A::Error: std::error::Error + Send + Sync,
{
    let _ = surface.frame_submitted();
    surface.reset_buffers();
    surface.reset_buffer_ages();
    if let Err(err) = surface.surface().reset_state() {
        eprintln!("DRM surface reset_state failed: {err}");
    }
    *tracker = OutputDamageTracker::from_output(output);
    presented.set(false);
}

fn submit_drm_frame<A, R>(
    surface: &mut GbmBufferedSurface<A, ()>,
    renderer: &mut R,
    tracker: &mut OutputDamageTracker,
    elements: &[OutputElement<R>],
) -> AppResult<bool>
where
    A: Allocator<Buffer = GbmBuffer> + 'static,
    A::Error: std::error::Error + Send + Sync + 'static,
    R: Bind<Dmabuf> + ImportDma + DockGlassRenderer + ScreenshotRenderer,
    R::Error: 'static,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let (mut buffer, age) = surface.next_buffer()?;
    let result = {
        let mut framebuffer = renderer.bind(&mut buffer)?;
        tracker.render_output(
            renderer,
            &mut framebuffer,
            age.into(),
            elements,
            BACKGROUND,
        )?
    };
    if let Some(damage) = result.damage {
        surface.queue_buffer(Some(result.sync), Some(damage.clone()), ())?;
        Ok(true)
    } else {
        Ok(false)
    }
}

fn render<R>(
    event_loop: &mut EventLoop<CalloopData>,
    data: &mut CalloopData,
    scanout: Scanout,
    mut renderer: R,
    software: bool,
) -> AppResult
where
    R: Bind<Dmabuf> + ImportDma + DockGlassRenderer + ScreenshotRenderer,
    R::Error: 'static,
    R::TextureId: Texture + Clone + Send + 'static,
{
    let Scanout {
        mut device,
        surface,
        mode,
        gbm,
        render_node,
        presented,
        session_change,
    } = scanout;
    data.state
        .init_dmabuf(render_node, renderer.dmabuf_formats());
    let mut flags = GbmBufferFlags::SCANOUT | GbmBufferFlags::RENDERING;
    if software {
        flags |= GbmBufferFlags::LINEAR;
    }
    let formats = renderer
        .supported_formats()
        .ok_or("Renderer has no DMA buffer formats")?;
    let allocator = GbmAllocator::new(gbm, flags);
    let mut surface = GbmBufferedSurface::<_, ()>::new(
        surface,
        allocator,
        &[Fourcc::Argb8888, Fourcc::Xrgb8888],
        formats.iter().copied(),
    )?;
    let output = data
        .state
        .map_output("AstraOS-DRM", mode, Transform::Normal);
    let mut tracker = OutputDamageTracker::from_output(&output);
    let mut dock_glass = R::Glass::default();
    let mut overlay_glass = R::Glass::default();
    let mut panel_glass = R::Glass::default();
    let mut panel_contrast = PanelContrast::default();
    let mut rounded_windows = R::RoundedCache::default();
    let mut cursor_cache = CursorCache::default();
    let wallpaper = WallpaperBuffer::builtin(mode.size.to_logical(1));
    let mut drm_state = DrmRenderState::new();
    let mut announced = false;
    let mut consecutive_dispatch_errors: u32 = 0;
    data.state.supports_overlay_glass = !software;
    data.state.drm_mode = true;
    data.state.drm_blanked = false;
    data.launch_initial_client();
    if let Err(err) = data.update_clients() {
        eprintln!("Initial client update error: {err}");
    }

    let frame_interval =
        Duration::from_secs_f64((1000.0 / (mode.refresh.max(1) as f64)).clamp(0.004, 0.05));
    let mut last_frame_sent = Instant::now()
        .checked_sub(frame_interval)
        .unwrap_or_else(Instant::now);

    while data.state.running {
        match session_change.take() {
            Some(SessionChange::Pause) => {
                device.pause();
                drm_state.on_pause();
            }
            Some(SessionChange::Activate) => {
                if let Err(err) = device.activate(true) {
                    eprintln!("DRM device activate failed: {err}");
                }
                recover_drm_surface(&mut surface, &mut tracker, &output, &presented);
                drm_state.on_activate_or_resume();
                data.state.drm_blanked = false;
                data.state.pending_drm_reset = false;
                data.state.note_activity();
                data.state.needs_redraw = true;
            }
            None => (),
        }
        if std::mem::take(&mut data.state.pending_drm_reset) && drm_state.active {
            recover_drm_surface(&mut surface, &mut tracker, &output, &presented);
            drm_state.on_activate_or_resume();
            data.state.drm_blanked = false;
            data.state.needs_redraw = true;
        }
        let now = Instant::now();
        let idle_deadline = data.state.evaluate_idle(now);

        if drm_state.active && presented.replace(false) {
            match surface.frame_submitted() {
                Ok(Some(_)) => {
                    drm_state.on_vblank();
                    last_frame_sent = now;
                    data.state.send_frames(&output);
                    if !announced {
                        println!(
                            "AstraOS Wayland ready (DRM): {}x{}",
                            mode.size.w, mode.size.h
                        );
                        announced = true;
                    }
                }
                Ok(None) => {
                    drm_state.on_vblank();
                }
                Err(err) => {
                    eprintln!("DRM frame_submitted failed: {err}");
                    recover_drm_surface(&mut surface, &mut tracker, &output, &presented);
                    drm_state.on_drm_error(Instant::now());
                }
            }
        }
        if drm_state.flip_timed_out(now) {
            eprintln!("DRM page-flip timed out; resetting surface state");
            recover_drm_surface(&mut surface, &mut tracker, &output, &presented);
            drm_state.on_flip_timeout();
            if !data.state.display_blanked && !drm_state.blanked {
                data.state.needs_redraw = true;
            }
        }
        match drm_state.sync_blank(data.state.display_blanked) {
            BlankAction::ClearSurface => {
                if let Err(err) = surface.surface().clear() {
                    eprintln!("DRM surface clear failed: {err}");
                }
                data.state.drm_blanked = true;
                data.state.needs_redraw = false;
            }
            BlankAction::Unblank => {
                surface.reset_buffer_ages();
                tracker = OutputDamageTracker::from_output(&output);
                data.state.drm_blanked = false;
                data.state.needs_redraw = true;
            }
            BlankAction::None => {
                if drm_state.blanked && data.state.display_blanked {
                    data.state.needs_redraw = false;
                }
            }
        }
        if drm_state.retry_due(now, data.state.display_blanked) {
            drm_state.retry_deadline = None;
            data.state.needs_redraw = true;
        }
        if drm_state.active
            && !drm_state.pending
            && !drm_state.blanked
            && !data.state.display_blanked
            && let Some(deadline) = drm_state.deferred_frame_deadline
            && now >= deadline
        {
            drm_state.deferred_frame_deadline = None;
            last_frame_sent = now;
            data.state.send_frames(&output);
        }
        if drm_state.active
            && !drm_state.pending
            && !drm_state.blanked
            && !data.state.display_blanked
            && !data.state.lock_active
            && panel_contrast
                .deadline
                .is_some_and(|deadline| deadline <= now)
        {
            data.state.needs_redraw = true;
        }
        if drm_state.should_render(data.state.display_blanked, data.state.needs_redraw) {
            data.state.needs_redraw = false;
            let point = data
                .state
                .seat
                .get_pointer()
                .expect("AstraOS pointer")
                .current_location();
            let scale = output.current_scale().fractional_scale();
            let mut elements = cursor_cache.render_elements(
                &mut renderer,
                point,
                scale,
                &data.state.cursor_status,
                data.state.grab_cursor,
            );
            let cursor_count = elements.len();
            if data.state.lock_active {
                for (lock_out, lock_surface) in &data.state.lock_surfaces {
                    if lock_out == &output {
                        let scale = output.current_scale().fractional_scale();
                        let lock_elems: Vec<WaylandSurfaceRenderElement<R>> =
                            render_elements_from_surface_tree(
                                &mut renderer,
                                lock_surface.wl_surface(),
                                (0, 0),
                                scale,
                                1.0,
                                Kind::Unspecified,
                            );
                        elements.extend(lock_elems.into_iter().map(OutputElement::Lock));
                    }
                }
            } else {
                elements.extend(build_scene_elements(
                    &data.state,
                    &mut renderer,
                    &mut rounded_windows,
                    &output,
                    1.0,
                ));
                data.state
                    .insert_ssd_titlebars(&mut renderer, &output, &mut elements);
                if let Some(geometry) = data.state.space.output_geometry(&output)
                    && let Ok(bg) = data.wallpaper.render(&mut renderer, &wallpaper, geometry.size)
                {
                    elements.push(OutputElement::Memory(bg));
                    panel_contrast.update(&mut data.state, &mut renderer, &output, &elements);
                    if let Some(scrim) = panel_contrast.scrim_element(
                        &mut renderer,
                        geometry.size.w,
                        data.state.lock_active || data.state.panel_background_shown,
                    ) {
                        let bg_idx = elements.len().saturating_sub(1);
                        elements.insert(bg_idx, OutputElement::Memory(scrim));
                    }
                } else {
                    panel_contrast.update(&mut data.state, &mut renderer, &output, &elements);
                }
                insert_backdrop(
                    &mut renderer,
                    &mut dock_glass,
                    &output,
                    &mut elements,
                    data.state.dock_glass,
                );
                if data.state.pending_screenshot.is_some() {
                    let req = data.state.pending_screenshot.take();
                    fulfill_pending_screenshot(
                        &mut renderer,
                        &output,
                        &elements[cursor_count..],
                        req,
                    );
                }
                insert_overlay_backdrop(
                    &mut renderer,
                    &mut overlay_glass,
                    &output,
                    &mut elements,
                    data.state.overlay_glass.as_ref(),
                );
                insert_overlay_backdrop(
                    &mut renderer,
                    &mut panel_glass,
                    &output,
                    &mut elements,
                    data.state.panel_glass.as_ref(),
                );
                data.state.insert_switcher_overlay(
                    &mut renderer,
                    &output,
                    &mut elements,
                    cursor_count,
                );
            }
            match submit_drm_frame(&mut surface, &mut renderer, &mut tracker, &elements) {
                Ok(true) => {
                    drm_state.on_flip_queued(Instant::now());
                }
                Ok(false) => {
                    // Pace frame callbacks when a commit produced zero visible damage instead of
                    // spinning at 100% CPU in an unthrottled client commit loop.
                    let now = Instant::now();
                    if now.saturating_duration_since(last_frame_sent) >= frame_interval {
                        last_frame_sent = now;
                        drm_state.deferred_frame_deadline = None;
                        data.state.send_frames(&output);
                    } else {
                        drm_state.deferred_frame_deadline = Some(last_frame_sent + frame_interval);
                    }
                }
                Err(err) => {
                    eprintln!("DRM frame submission failed: {err}");
                    recover_drm_surface(&mut surface, &mut tracker, &output, &presented);
                    drm_state.on_drm_error(Instant::now());
                }
            }
        }
        if let Err(err) = data.update_clients() {
            eprintln!("Client update error: {err}");
        }
        if !data.state.running {
            break;
        }
        let mut timeout = data.exit_with_client.then_some(Duration::from_millis(120));
        let panel_deadline = if drm_state.active
            && !drm_state.pending
            && !drm_state.blanked
            && !data.state.display_blanked
            && !data.state.lock_active
        {
            panel_contrast.deadline
        } else {
            None
        };
        if let Some(deadline) = drm_state
            .next_deadline(data.state.display_blanked)
            .into_iter()
            .chain(panel_deadline)
            .chain(idle_deadline)
            .min()
        {
            let wait = deadline.saturating_duration_since(Instant::now());
            timeout = Some(match timeout {
                Some(t) => t.min(wait),
                None => wait,
            });
        }
        match event_loop.dispatch(timeout, data) {
            Ok(()) => {
                consecutive_dispatch_errors = 0;
            }
            Err(err) => {
                consecutive_dispatch_errors += 1;
                eprintln!("DRM event loop dispatch error: {err}");
                if consecutive_dispatch_errors >= 20 {
                    return Err(err.into());
                }
                std::thread::sleep(Duration::from_millis(50));
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blanking_clears_surface_and_blocks_rendering_even_with_redraw_pending() {
        let mut drm = DrmRenderState::new();
        assert!(drm.should_render(false, true));

        assert_eq!(drm.sync_blank(true), BlankAction::ClearSurface);
        assert!(drm.blanked);
        assert!(!drm.should_render(true, true));
        assert_eq!(drm.sync_blank(true), BlankAction::None);
    }

    #[test]
    fn blanking_waits_for_in_flight_page_flip_before_clearing() {
        let mut drm = DrmRenderState::new();
        let now = Instant::now();
        drm.on_flip_queued(now);

        assert_eq!(drm.sync_blank(true), BlankAction::None);
        assert!(!drm.blanked);

        drm.on_vblank();
        assert_eq!(drm.sync_blank(true), BlankAction::ClearSurface);
        assert!(drm.blanked);
    }

    #[test]
    fn unblanking_re_enables_rendering() {
        let mut drm = DrmRenderState::new();
        assert_eq!(drm.sync_blank(true), BlankAction::ClearSurface);
        assert!(!drm.should_render(true, true));

        assert_eq!(drm.sync_blank(false), BlankAction::Unblank);
        assert!(!drm.blanked);
        assert!(drm.should_render(false, true));
    }

    #[test]
    fn drm_error_clears_pending_and_schedules_retry_instead_of_stalling() {
        let mut drm = DrmRenderState::new();
        let now = Instant::now();
        drm.on_flip_queued(now);
        drm.on_drm_error(now);

        assert!(!drm.pending);
        assert!(drm.retry_deadline.is_some());
        assert!(!drm.retry_due(now, false));
        assert!(drm.retry_due(now + DRM_RETRY_DELAY, false));
    }

    #[test]
    fn flip_timeout_watchdog_detects_stuck_vblank() {
        let mut drm = DrmRenderState::new();
        let now = Instant::now();
        drm.on_flip_queued(now);

        assert!(!drm.flip_timed_out(now + Duration::from_secs(1)));
        assert!(drm.flip_timed_out(now + FLIP_TIMEOUT));

        drm.on_flip_timeout();
        assert!(!drm.pending);
        assert!(drm.should_render(false, true));
    }
}
