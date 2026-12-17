use smithay::{
    backend::{
        drm::DrmNode,
        egl::EGLDevice,
        renderer::{
            ImportDma,
            damage::OutputDamageTracker,
            element::{
                Kind,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            },
            gles::GlesRenderer,
        },
        winit::{self, WinitEvent},
    },
    desktop::layer_map_for_output,
    output::Mode,
    reexports::{calloop::EventLoop, winit::window::WindowAttributes},
    utils::Transform,
};

use crate::{
    AppResult, CalloopData,
    cursor::CursorCache,
    dock_glass::{GlassCache, OutputElement, insert_backdrop, insert_overlay_backdrop},
    panel_contrast::PanelContrast,
    rounded_window::{RoundedWindowCache, build_scene_elements},
    screenshot::fulfill_pending_screenshot,
    state::BACKGROUND,
    wallpaper::WallpaperBuffer,
};

pub fn run(event_loop: &mut EventLoop<CalloopData>, data: &mut CalloopData) -> AppResult {
    let (mut backend, winit) = winit::init_from_attributes::<GlesRenderer>(
        WindowAttributes::default().with_title("AstraOS · Wayland"),
    )?;
    backend.window().set_cursor_visible(false);
    let dmabuf_formats = backend.renderer().dmabuf_formats();
    let render_node = EGLDevice::device_for_display(backend.renderer().egl_context().display())
        .ok()
        .and_then(|device| device.drm_device_path().ok())
        .and_then(|path| DrmNode::from_path(&path).ok());
    data.state.init_dmabuf(render_node, dmabuf_formats);
    let output = data.state.map_output(
        "AstraOS-Winit",
        Mode {
            size: backend.window_size(),
            refresh: 60_000,
        },
        Transform::Flipped180,
    );
    let mut tracker = OutputDamageTracker::from_output(&output);
    let mut dock_glass = GlassCache::default();
    let mut overlay_glass = GlassCache::default();
    let mut panel_glass = GlassCache::default();
    let mut panel_contrast = PanelContrast::default();
    let mut rounded_windows = RoundedWindowCache::default();
    let mut cursor_cache = CursorCache::default();
    let wallpaper_size = (640, 360).into();
    let wallpaper = WallpaperBuffer::builtin(wallpaper_size);
    let resized_output = output.clone();
    event_loop
        .handle()
        .insert_source(winit, move |event, _, data| match event {
            WinitEvent::Resized { size, .. } => {
                resized_output.change_current_state(
                    Some(Mode {
                        size,
                        refresh: 60_000,
                    }),
                    None,
                    None,
                    None,
                );
                let mut map = layer_map_for_output(&resized_output);
                map.arrange();
                for layer in map.layers() {
                    layer.layer_surface().send_configure();
                }
                drop(map);
                data.state.reconfigure_lock_surfaces();
                data.state.reflow_windows();
                data.state.needs_redraw = true;
            }
            WinitEvent::Input(event) => data.state.process_input_event(event),
            WinitEvent::Redraw => data.state.needs_redraw = true,
            WinitEvent::CloseRequested => data.state.running = false,
            _ => (),
        })
        .map_err(|error| error.error)?;
    data.launch_initial_client();
    if data.exec_cmd.is_none() && data.panel_events.is_none() {
        data.state.open_terminal = true;
    }
    data.update_clients()?;
    println!(
        "AstraOS Wayland ready (nested): {}",
        data.state.socket_name.to_string_lossy()
    );

    let mut surface_current = false;
    let mut last_window_size = backend.window_size();
    let frame_interval = std::time::Duration::from_millis(16);
    let mut last_frame_sent = std::time::Instant::now()
        .checked_sub(frame_interval)
        .unwrap_or_else(std::time::Instant::now);
    let mut deferred_frame_deadline: Option<std::time::Instant> = None;
    while data.state.running {
        let idle_deadline = data.state.evaluate_idle(std::time::Instant::now());
        if !data.state.lock_active
            && panel_contrast
                .deadline
                .is_some_and(|deadline| deadline <= std::time::Instant::now())
        {
            data.state.needs_redraw = true;
        }
        if let Some(deadline) = deferred_frame_deadline
            && std::time::Instant::now() >= deadline
        {
            deferred_frame_deadline = None;
            last_frame_sent = std::time::Instant::now();
            data.state.send_frames(&output);
        }
        if std::mem::take(&mut data.state.needs_redraw) {
            let current_size = backend.window_size();
            let resized = current_size != last_window_size;
            if resized {
                last_window_size = current_size;
                surface_current = false;
            }
            // Query buffer_age BEFORE offscreen backdrop/screenshot passes switch the
            // EGL context to surfaceless FBO rendering (otherwise eglQuerySurface
            // fails with EGL_BAD_SURFACE).
            let age = if surface_current {
                backend.buffer_age().unwrap_or_default()
            } else {
                0
            };
            let elements = {
                let renderer = backend.renderer();
                let pointer_loc = data
                    .state
                    .seat
                    .get_pointer()
                    .map(|p| p.current_location())
                    .unwrap_or_default();
                let scale = output.current_scale().fractional_scale();
                let mut elements: Vec<OutputElement<GlesRenderer>> = cursor_cache.render_elements(
                    renderer,
                    pointer_loc,
                    scale,
                    &data.state.cursor_status,
                    data.state.grab_cursor,
                );
                let cursor_count = elements.len();
                if data.state.lock_active {
                    for (lock_out, lock_surface) in &data.state.lock_surfaces {
                        if lock_out == &output {
                            elements.extend(
                                render_elements_from_surface_tree::<
                                    _,
                                    WaylandSurfaceRenderElement<GlesRenderer>,
                                >(
                                    renderer,
                                    lock_surface.wl_surface(),
                                    (0, 0),
                                    scale,
                                    1.0,
                                    Kind::Unspecified,
                                )
                                .into_iter()
                                .map(OutputElement::Lock),
                            );
                        }
                    }
                    elements
                } else {
                    elements.extend(build_scene_elements(
                        &data.state,
                        renderer,
                        &mut rounded_windows,
                        &output,
                        1.0,
                    ));
                    data.state
                        .insert_ssd_titlebars(renderer, &output, &mut elements);
                    if let Some(geometry) = data.state.space.output_geometry(&output)
                        && let Ok(background) = data.wallpaper.render(renderer, &wallpaper, geometry.size)
                    {
                        elements.push(OutputElement::Memory(background));
                        panel_contrast.update(&mut data.state, renderer, &output, &elements);
                        if let Some(scrim) = panel_contrast.scrim_element(
                            renderer,
                            geometry.size.w,
                            data.state.lock_active || data.state.panel_background_shown,
                        ) {
                            let bg_idx = elements.len().saturating_sub(1);
                            elements.insert(bg_idx, OutputElement::Memory(scrim));
                        }
                    } else {
                        panel_contrast.update(&mut data.state, renderer, &output, &elements);
                    }
                    insert_backdrop(
                        renderer,
                        &mut dock_glass,
                        &output,
                        &mut elements,
                        data.state.dock_glass,
                    );
                    if data.state.pending_screenshot.is_some() {
                        let req = data.state.pending_screenshot.take();
                        fulfill_pending_screenshot(
                            renderer,
                            &output,
                            &elements[cursor_count..],
                            req,
                        );
                    }
                    insert_overlay_backdrop(
                        renderer,
                        &mut overlay_glass,
                        &output,
                        &mut elements,
                        data.state.overlay_glass.as_ref(),
                    );
                    insert_overlay_backdrop(
                        renderer,
                        &mut panel_glass,
                        &output,
                        &mut elements,
                        data.state.panel_glass.as_ref(),
                    );
                    data.state
                        .insert_switcher_overlay(renderer, &output, &mut elements, cursor_count);
                    elements
                }
            };
            let damage = {
                let (renderer, mut framebuffer) = backend.bind()?;
                tracker
                    .render_output(renderer, &mut framebuffer, age, &elements, BACKGROUND)?
                    .damage
                    .cloned()
            };
            if let Some(damage) = damage {
                backend.submit(Some(&damage))?;
                surface_current = true;
            } else {
                // Offscreen backdrop/screenshot passes may have left the EGL context
                // surfaceless when render_output skipped drawing to the window surface.
                surface_current = false;
            }
            let now = std::time::Instant::now();
            if now.saturating_duration_since(last_frame_sent) >= frame_interval {
                last_frame_sent = now;
                deferred_frame_deadline = None;
                data.state.send_frames(&output);
            } else {
                deferred_frame_deadline = Some(last_frame_sent + frame_interval);
            }
        }
        data.update_clients()?;
        if !data.state.running {
            break;
        }
        let panel_deadline = if data.state.lock_active || data.state.display_blanked {
            None
        } else {
            panel_contrast.deadline
        };
        let timeout = deferred_frame_deadline
            .into_iter()
            .chain(panel_deadline)
            .chain(idle_deadline)
            .min()
            .map(|deadline| deadline.saturating_duration_since(std::time::Instant::now()));
        event_loop.dispatch(timeout, data)?;
        data.update_clients()?;
    }
    Ok(())
}
