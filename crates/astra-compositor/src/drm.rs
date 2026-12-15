use std::{cell::Cell, rc::Rc, time::Duration};

use smithay::{
    backend::{
        allocator::{
            Fourcc,
            dmabuf::Dmabuf,
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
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
    output::Mode,
    reexports::{
        calloop::EventLoop,
        drm::control::{Device, ModeTypeFlags, connector, property},
        input::{DeviceCapability, Libinput},
        rustix::fs::OFlags,
    },
    utils::{DeviceFd, Transform},
};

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

#[derive(Clone, Copy)]
enum SessionChange {
    Pause,
    Activate,
}

struct Scanout {
    device: DrmDevice,
    surface: DrmSurface,
    connector_handle: connector::Handle,
    dpms_prop: Option<property::Handle>,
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
    let dpms_prop = device.get_properties(connector_handle).ok().and_then(|props| {
        props.as_props_and_values().0.iter().copied().find(|&prop| {
            device
                .get_property(prop)
                .ok()
                .and_then(|info| info.name().to_str().ok().map(|n| n == "DPMS"))
                .unwrap_or(false)
        })
    });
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
                    if device.has_capability(DeviceCapability::Keyboard) {
                        if let Some(keyboard) = data.state.seat.get_keyboard() {
                            device.led_update(keyboard_leds(keyboard.led_state()));
                        }
                        data.state.keyboards.push(device);
                    }
                }
                InputEvent::DeviceRemoved { device } => {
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
        connector_handle,
        dpms_prop,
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
        connector_handle,
        dpms_prop,
        mode,
        gbm,
        render_node,
        presented,
        session_change,
    } = scanout;
    let mut last_blanked = false;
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
    let mut active = true;
    let mut pending = false;
    let mut announced = false;
    data.state.supports_overlay_glass = !software;
    data.launch_initial_client();
    data.update_clients()?;

    let frame_interval =
        Duration::from_secs_f64((1000.0 / (mode.refresh.max(1) as f64)).clamp(0.004, 0.05));
    let mut last_frame_sent = std::time::Instant::now()
        .checked_sub(frame_interval)
        .unwrap_or_else(std::time::Instant::now);
    let mut deferred_frame_deadline: Option<std::time::Instant> = None;

    while data.state.running {
        match session_change.take() {
            Some(SessionChange::Pause) => {
                device.pause();
                active = false;
                deferred_frame_deadline = None;
            }
            Some(SessionChange::Activate) => {
                if let Err(err) = device.activate(true) {
                    eprintln!("DRM device activate failed: {err}");
                }
                let _ = surface.frame_submitted();
                surface.reset_buffers();
                if let Err(err) = surface.surface().reset_state() {
                    eprintln!("DRM surface reset_state failed: {err}");
                }
                tracker = OutputDamageTracker::from_output(&output);
                active = true;
                pending = false;
                presented.set(false);
                deferred_frame_deadline = None;
                data.state.note_activity();
                data.state.needs_redraw = true;
            }
            None => (),
        }
        let idle_deadline = data.state.evaluate_idle(std::time::Instant::now());
        if active && data.state.display_blanked != last_blanked {
            last_blanked = data.state.display_blanked;
            if let Some(prop) = dpms_prop {
                let _ = device.set_property(
                    connector_handle,
                    prop,
                    if last_blanked { 3 } else { 0 },
                );
            }
            data.state.needs_redraw = true;
        }
        if active && presented.replace(false) && surface.frame_submitted()?.is_some() {
            pending = false;
            deferred_frame_deadline = None;
            last_frame_sent = std::time::Instant::now();
            data.state.send_frames(&output);
            if !announced {
                println!(
                    "AstraOS Wayland ready (DRM): {}x{}",
                    mode.size.w, mode.size.h
                );
                announced = true;
            }
        }
        if active
            && !pending
            && let Some(deadline) = deferred_frame_deadline
            && std::time::Instant::now() >= deadline
        {
            deferred_frame_deadline = None;
            last_frame_sent = std::time::Instant::now();
            data.state.send_frames(&output);
        }
        if active
            && !pending
            && !data.state.lock_active
            && panel_contrast
                .deadline
                .is_some_and(|deadline| deadline <= std::time::Instant::now())
        {
            data.state.needs_redraw = true;
        }
        if active && !pending && std::mem::take(&mut data.state.needs_redraw) {
            let mut elements: Vec<OutputElement<R>> = Vec::new();
            let clear_bg = if data.state.display_blanked {
                [0.0, 0.0, 0.0, 1.0]
            } else {
                BACKGROUND
            };
            if !data.state.display_blanked {
                let point = data
                    .state
                    .seat
                    .get_pointer()
                    .expect("AstraOS pointer")
                    .current_location();
                let scale = output.current_scale().fractional_scale();
                elements = cursor_cache.render_elements(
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
                }
            }
            let (mut buffer, age) = surface.next_buffer()?;
            let result = {
                let mut framebuffer = renderer.bind(&mut buffer)?;
                tracker.render_output(
                    &mut renderer,
                    &mut framebuffer,
                    age.into(),
                    &elements,
                    clear_bg,
                )?
            };
            if let Some(damage) = result.damage {
                surface.queue_buffer(Some(result.sync), Some(damage.clone()), ())?;
                pending = true;
                deferred_frame_deadline = None;
            } else {
                // Pace frame callbacks when a commit produced zero visible damage instead of
                // spinning at 100% CPU in an unthrottled client commit loop.
                let now = std::time::Instant::now();
                if now.saturating_duration_since(last_frame_sent) >= frame_interval {
                    last_frame_sent = now;
                    deferred_frame_deadline = None;
                    data.state.send_frames(&output);
                } else {
                    deferred_frame_deadline = Some(last_frame_sent + frame_interval);
                }
            }
        }
        data.update_clients()?;
        if !data.state.running {
            break;
        }
        let mut timeout = data.exit_with_client.then_some(Duration::from_millis(120));
        let panel_deadline = if active && !pending && !data.state.lock_active && !data.state.display_blanked {
            panel_contrast.deadline
        } else {
            None
        };
        if let Some(deadline) = deferred_frame_deadline
            .into_iter()
            .chain(panel_deadline)
            .chain(idle_deadline)
            .min()
        {
            let wait = deadline.saturating_duration_since(std::time::Instant::now());
            timeout = Some(match timeout {
                Some(t) => t.min(wait),
                None => wait,
            });
        }
        event_loop.dispatch(timeout, data)?;
    }
    Ok(())
}
