use smithay::{
    backend::{
        drm::DrmNode,
        egl::EGLDevice,
        renderer::{
            ImportDma,
            damage::OutputDamageTracker,
            element::{
                Kind,
                memory::MemoryRenderBufferRenderElement,
                surface::{WaylandSurfaceRenderElement, render_elements_from_surface_tree},
            },
            gles::GlesRenderer,
        },
        winit::{self, WinitEvent},
    },
    desktop::{layer_map_for_output, space::space_render_elements},
    output::Mode,
    reexports::{calloop::EventLoop, winit::window::WindowAttributes},
    utils::{Rectangle, Transform},
};

use crate::{
    AppResult, CalloopData,
    cursor::CursorCache,
    dock_glass::{GlassCache, OutputElement, insert_backdrop, insert_overlay_backdrop},
    screenshot::fulfill_pending_screenshot,
    state::{BACKGROUND, build_wallpaper_buffer},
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
    let mut cursor_cache = CursorCache::default();
    let wallpaper_size = (640, 360).into();
    let wallpaper = build_wallpaper_buffer(wallpaper_size);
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

    let mut first_frame = true;
    while data.state.running {
        if std::mem::take(&mut data.state.needs_redraw) {
            let full_damage = Rectangle::from_size(backend.window_size());
            let age = if std::mem::take(&mut first_frame) {
                0
            } else {
                backend.buffer_age().unwrap_or_default()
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
                    elements.extend(
                        space_render_elements(renderer, [&data.state.space], &output, 1.0)?
                            .into_iter()
                            .map(OutputElement::Space),
                    );
                    data.state
                        .insert_ssd_titlebars(renderer, &output, &mut elements);
                    if let Some(geometry) = data.state.space.output_geometry(&output)
                        && let Ok(background) = MemoryRenderBufferRenderElement::from_buffer(
                            renderer,
                            (0.0, 0.0),
                            &wallpaper,
                            None,
                            Some(Rectangle::from_size(wallpaper_size).to_f64()),
                            Some(geometry.size),
                            Kind::Unspecified,
                        )
                    {
                        elements.push(OutputElement::Memory(background));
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
                    elements
                }
            };
            // Preparing the backdrop may bind an offscreen EGL target. Present
            // only after binding the window again and rendering actual damage.
            let damaged = {
                let (renderer, mut framebuffer) = backend.bind()?;
                tracker
                    .render_output(renderer, &mut framebuffer, age, &elements, BACKGROUND)?
                    .damage
                    .is_some()
            };
            if damaged {
                backend.submit(Some(&[full_damage]))?;
            }
            data.state.send_frames(&output);
            data.update_clients()?;
        }
        event_loop.dispatch(None, data)?;
        data.update_clients()?;
    }
    Ok(())
}
