use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
        KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
        Switch, SwitchState, SwitchToggleEvent,
    },
    input::{
        keyboard::{FilterResult, Keycode, LedState, keysyms},
        pointer::{
            AxisFrame, ButtonEvent, Focus, GrabStartData as PointerGrabStartData, MotionEvent,
            RelativeMotionEvent,
        },
    },
    reexports::{
        input::Led,
        wayland_server::{Resource, protocol::wl_surface::WlSurface},
    },
    utils::SERIAL_COUNTER,
    wayland::shell::wlr_layer::Layer,
};

use crate::{
    decoration::{TitlebarButton, surface_title_and_states},
    grabs::MoveSurfaceGrab,
    state::Astra,
};

pub(crate) fn keyboard_leds(state: LedState) -> Led {
    let mut leds = Led::empty();
    leds.set(Led::NUMLOCK, state.num == Some(true));
    leds.set(Led::CAPSLOCK, state.caps == Some(true));
    leds.set(Led::SCROLLLOCK, state.scroll == Some(true));
    leds
}

fn hardware_action(key: u32) -> Option<&'static str> {
    Some(match key {
        keysyms::KEY_XF86AudioRaiseVolume => "volume-up",
        keysyms::KEY_XF86AudioLowerVolume => "volume-down",
        keysyms::KEY_XF86AudioMute => "volume-mute",
        keysyms::KEY_XF86MonBrightnessUp => "brightness-up",
        keysyms::KEY_XF86MonBrightnessDown => "brightness-down",
        _ => return None,
    })
}

#[derive(Clone, Copy)]
struct RelativeDelta {
    delta: smithay::utils::Point<f64, smithay::utils::Logical>,
    delta_unaccel: smithay::utils::Point<f64, smithay::utils::Logical>,
    utime: u64,
}

impl Astra {
    pub fn process_input_event<I: InputBackend>(&mut self, event: InputEvent<I>) {
        match event {
            InputEvent::Keyboard { event, .. } => {
                self.note_activity();
                self.process_key_event(event.key_code(), event.state(), Event::time_msec(&event));
            }
            InputEvent::PointerMotion { event, .. } => {
                self.note_activity();
                if let Some(pointer) = self.seat.get_pointer() {
                    let delta = event.delta();
                    let delta_unaccel = event.delta_unaccel();
                    let utime = event.time();
                    let position = pointer.current_location() + delta;
                    self.move_pointer_with_relative(
                        position,
                        event.time_msec(),
                        Some(RelativeDelta {
                            delta,
                            delta_unaccel,
                            utime,
                        }),
                    );
                }
            }
            InputEvent::PointerMotionAbsolute { event, .. } => {
                self.note_activity();
                let Some(output) = self.space.outputs().next() else {
                    return;
                };
                let Some(output_geo) = self.space.output_geometry(output) else {
                    return;
                };

                let pos = event.position_transformed(output_geo.size) + output_geo.loc.to_f64();
                let delta = self
                    .seat
                    .get_pointer()
                    .map(|p| pos - p.current_location())
                    .filter(|d| d.x != 0.0 || d.y != 0.0);

                self.move_pointer_with_relative(
                    pos,
                    event.time_msec(),
                    delta.map(|d| RelativeDelta {
                        delta: d,
                        delta_unaccel: d,
                        utime: event.time(),
                    }),
                );
            }
            InputEvent::PointerButton { event, .. } => {
                self.note_activity();
                const BTN_LEFT: u32 = 0x110;
                let (Some(pointer), Some(keyboard)) =
                    (self.seat.get_pointer(), self.seat.get_keyboard())
                else {
                    return;
                };

                let serial = SERIAL_COUNTER.next_serial();
                let button = event.button_code();
                let button_state = event.state();
                let loc = pointer.current_location();

                if button == BTN_LEFT
                    && ButtonState::Released == button_state
                    && let Some((pressed_id, pressed_btn)) = self.decorations.take_pressed()
                {
                    pointer.button(
                        self,
                        &ButtonEvent {
                            button,
                            state: button_state,
                            serial,
                            time: event.time_msec(),
                        },
                    );
                    pointer.frame(self);
                    self.needs_redraw = true;
                    if !self.lock_active
                        && self
                            .layer_surface_under(loc, &[Layer::Overlay, Layer::Top])
                            .is_none()
                        && let Some((window, Some(hit_btn))) = self.hit_test_titlebar(loc)
                        && let Some(toplevel) = window.toplevel().cloned()
                        && toplevel.wl_surface().id() == pressed_id
                        && hit_btn == pressed_btn
                    {
                        match pressed_btn {
                            TitlebarButton::Close => toplevel.send_close(),
                            TitlebarButton::Minimize => self.minimize_dock_window(&toplevel),
                            TitlebarButton::Maximize => self.toggle_window_maximize(&toplevel),
                        }
                    }
                    return;
                }

                if ButtonState::Pressed == button_state && !pointer.is_grabbed() {
                    if !self.lock_active
                        && self.has_dismissible_overlay()
                        && !self.dismissible_overlay_under(loc)
                    {
                        if self.is_panel_under(loc) {
                            self.dismiss_dock_menu = true;
                        } else {
                            self.dismiss_overlays = true;
                            if self.overlay_glass.take().is_some() {
                                self.needs_redraw = true;
                            }
                        }
                    }
                    if self.lock_active {
                        if let Some((_, lock_surface)) = self.lock_surfaces.first() {
                            keyboard.set_focus(
                                self,
                                Some(lock_surface.wl_surface().clone()),
                                serial,
                            );
                        }
                    } else if let Some((wl, _, can_focus)) =
                        self.layer_surface_under(loc, &[Layer::Overlay, Layer::Top])
                    {
                        // A newly mapped overlay may be under a pointer that has not moved yet.
                        self.move_pointer_with_relative(loc, event.time_msec(), None);
                        if can_focus {
                            keyboard.set_focus(self, Some(wl), serial);
                        }
                    } else if let Some((window, hit_btn)) = self.hit_test_titlebar(loc) {
                        self.focus_window(&window, serial);
                        pointer.button(
                            self,
                            &ButtonEvent {
                                button,
                                state: button_state,
                                serial,
                                time: event.time_msec(),
                            },
                        );
                        pointer.frame(self);
                        if button == BTN_LEFT
                            && let Some(toplevel) = window.toplevel().cloned()
                        {
                            let surf_id = toplevel.wl_surface().id();
                            if let Some(btn) = hit_btn {
                                self.decorations.set_pressed(Some((surf_id, btn)));
                                self.needs_redraw = true;
                            } else if self.decorations.register_titlebar_click(surf_id) {
                                self.toggle_window_maximize(&toplevel);
                            } else {
                                let (_, maximized, _) =
                                    surface_title_and_states(toplevel.wl_surface());
                                let initial_window_location = if maximized {
                                    self.restore_window_for_drag(&toplevel, loc).unwrap_or_else(
                                        || self.space.element_location(&window).unwrap_or_default(),
                                    )
                                } else {
                                    self.space.element_location(&window).unwrap_or_default()
                                };
                                let grab = MoveSurfaceGrab {
                                    start_data: PointerGrabStartData {
                                        focus: None,
                                        button,
                                        location: loc,
                                    },
                                    window,
                                    initial_window_location,
                                };
                                self.grab_cursor = Some(astra_ui::CursorShape::Grabbing);
                                pointer.set_grab(self, grab, serial, Focus::Clear);
                            }
                        }
                        return;
                    } else if let Some((window, _loc)) =
                        self.space.element_under(loc).map(|(w, l)| (w.clone(), l))
                    {
                        self.focus_window(&window, serial);
                    } else {
                        self.space.elements().for_each(|window| {
                            window.set_activated(false);
                            window.toplevel().unwrap().send_pending_configure();
                        });
                        keyboard.set_focus(self, Option::<WlSurface>::None, serial);
                    }
                };

                pointer.button(
                    self,
                    &ButtonEvent {
                        button,
                        state: button_state,
                        serial,
                        time: event.time_msec(),
                    },
                );
                pointer.frame(self);
            }
            InputEvent::PointerAxis { event, .. } => {
                self.note_activity();
                let source = event.source();

                let horizontal_amount = event.amount(Axis::Horizontal).unwrap_or_else(|| {
                    event.amount_v120(Axis::Horizontal).unwrap_or(0.0) * 15.0 / 120.
                });
                let vertical_amount = event.amount(Axis::Vertical).unwrap_or_else(|| {
                    event.amount_v120(Axis::Vertical).unwrap_or(0.0) * 15.0 / 120.
                });
                let horizontal_amount_discrete = event.amount_v120(Axis::Horizontal);
                let vertical_amount_discrete = event.amount_v120(Axis::Vertical);

                let mut frame = AxisFrame::new(event.time_msec()).source(source);
                if horizontal_amount != 0.0 {
                    frame = frame.value(Axis::Horizontal, horizontal_amount);
                    if let Some(discrete) = horizontal_amount_discrete {
                        frame = frame.v120(Axis::Horizontal, discrete as i32);
                    }
                }
                if vertical_amount != 0.0 {
                    frame = frame.value(Axis::Vertical, vertical_amount);
                    if let Some(discrete) = vertical_amount_discrete {
                        frame = frame.v120(Axis::Vertical, discrete as i32);
                    }
                }

                if source == AxisSource::Finger {
                    if event.amount(Axis::Horizontal) == Some(0.0) {
                        frame = frame.stop(Axis::Horizontal);
                    }
                    if event.amount(Axis::Vertical) == Some(0.0) {
                        frame = frame.stop(Axis::Vertical);
                    }
                }

                let Some(pointer) = self.seat.get_pointer() else {
                    return;
                };
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            InputEvent::SwitchToggle { event, .. } if event.switch() == Some(Switch::Lid) => {
                self.handle_lid_switch(event.state() == SwitchState::On);
            }
            _ => {}
        }
    }

    pub(crate) fn process_key_event(&mut self, keycode: Keycode, key_state: KeyState, time: u32) {
        #[derive(Clone, Copy)]
        enum Shortcut {
            Terminal,
            Files,
            Installer,
            Launcher,
            Panel,
            Dock,
            Lock,
            Close,
            Minimize,
            Screenshot(&'static str),
            Hardware(&'static str),
        }

        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let prev_layout = keyboard.modifier_state().serialized.layout_effective;
        let block_shortcuts = self.greeter_mode || self.lock_active;
        let action = keyboard.input(
            self,
            keycode,
            key_state,
            serial,
            time,
            |_, modifiers, key| {
                let symbol = key.modified_sym().raw();
                if let Some(action) = hardware_action(symbol) {
                    return FilterResult::Intercept(Shortcut::Hardware(action));
                }
                if block_shortcuts {
                    return FilterResult::Forward;
                }
                if symbol == keysyms::KEY_Print {
                    return FilterResult::Intercept(Shortcut::Screenshot("toggle"));
                }
                if modifiers.logo
                    && modifiers.shift
                    && let Some(raw) = key.raw_latin_sym_or_raw_current_sym().map(|s| s.raw())
                {
                    match raw {
                        keysyms::KEY_3 | keysyms::KEY_numbersign => {
                            return FilterResult::Intercept(Shortcut::Screenshot("full-now"));
                        }
                        keysyms::KEY_4 | keysyms::KEY_dollar => {
                            return FilterResult::Intercept(Shortcut::Screenshot("selection"));
                        }
                        keysyms::KEY_5 | keysyms::KEY_percent => {
                            return FilterResult::Intercept(Shortcut::Screenshot("toggle"));
                        }
                        _ => {}
                    }
                }
                match (modifiers.logo, symbol) {
                    (true, keysyms::KEY_Return) => FilterResult::Intercept(Shortcut::Terminal),
                    (true, keysyms::KEY_e | keysyms::KEY_E) => {
                        FilterResult::Intercept(Shortcut::Files)
                    }
                    (true, keysyms::KEY_i | keysyms::KEY_I) => {
                        FilterResult::Intercept(Shortcut::Installer)
                    }
                    (true, keysyms::KEY_space | keysyms::KEY_d | keysyms::KEY_D) => {
                        FilterResult::Intercept(Shortcut::Launcher)
                    }
                    (true, keysyms::KEY_F2) => FilterResult::Intercept(Shortcut::Panel),
                    (true, keysyms::KEY_F3) => FilterResult::Intercept(Shortcut::Dock),
                    (true, keysyms::KEY_l | keysyms::KEY_L) => {
                        FilterResult::Intercept(Shortcut::Lock)
                    }
                    (true, keysyms::KEY_q | keysyms::KEY_Q) => {
                        FilterResult::Intercept(Shortcut::Close)
                    }
                    (true, _)
                        if key.raw_latin_sym_or_raw_current_sym().is_some_and(|sym| {
                            matches!(sym.raw(), keysyms::KEY_m | keysyms::KEY_M)
                        }) =>
                    {
                        FilterResult::Intercept(Shortcut::Minimize)
                    }
                    _ => FilterResult::Forward,
                }
            },
        );
        if keyboard.modifier_state().serialized.layout_effective != prev_layout {
            self.notify_panel_refresh();
        }
        if key_state == KeyState::Pressed {
            match action {
                Some(Shortcut::Terminal) => self.open_terminal = true,
                Some(Shortcut::Files) => self.open_files = true,
                Some(Shortcut::Installer) => self.open_installer = true,
                Some(Shortcut::Launcher) => self.open_launcher = true,
                Some(Shortcut::Panel) => {
                    self.focus_shell_bar(crate::state::PANEL_NAMESPACE, true);
                }
                Some(Shortcut::Dock) => {
                    self.focus_shell_bar(crate::dock::DOCK_NAMESPACE, true);
                }
                Some(Shortcut::Lock) => self.open_lock = true,
                Some(Shortcut::Screenshot(mode)) => self.open_screenshot = Some(mode.to_owned()),
                Some(Shortcut::Hardware(action)) => self.handle_hardware_key(action),
                Some(action @ (Shortcut::Close | Shortcut::Minimize)) => {
                    let surface = self
                        .seat
                        .get_keyboard()
                        .and_then(|keyboard| keyboard.current_focus())
                        .and_then(|focus| {
                            self.space
                                .elements()
                                .filter_map(smithay::desktop::Window::toplevel)
                                .find(|surface| surface.wl_surface() == &focus)
                                .cloned()
                        });
                    if let Some(surface) = surface {
                        if matches!(action, Shortcut::Minimize) {
                            self.minimize_dock_window(&surface);
                        } else {
                            surface.send_close();
                        }
                    }
                }
                None => {}
            }
        }
    }

    fn move_pointer_with_relative(
        &mut self,
        mut location: smithay::utils::Point<f64, smithay::utils::Logical>,
        time: u32,
        relative: Option<RelativeDelta>,
    ) {
        if let Some(output) = self
            .space
            .outputs()
            .next()
            .and_then(|output| self.space.output_geometry(output))
        {
            let max_x = output.loc.x + (output.size.w - 1).max(0);
            let max_y = output.loc.y + (output.size.h - 1).max(0);
            location.x = location.x.clamp(f64::from(output.loc.x), f64::from(max_x));
            location.y = location.y.clamp(f64::from(output.loc.y), f64::from(max_y));
        }
        if let Some(pointer) = self.seat.get_pointer() {
            let over_top_layer = self.lock_active
                || self
                    .layer_surface_under(location, &[Layer::Overlay, Layer::Top])
                    .is_some();
            let titlebar_hit = if !over_top_layer && !pointer.is_grabbed() {
                self.hit_test_titlebar(location)
            } else {
                None
            };
            let next_hover = titlebar_hit
                .as_ref()
                .and_then(|(w, btn)| Some((w.toplevel()?.wl_surface().id(), (*btn)?)));
            if self.decorations.set_hovered(next_hover) {
                self.needs_redraw = true;
            }
            let under = if titlebar_hit.is_some() {
                None
            } else {
                self.surface_under(location)
            };
            let focus_changed =
                pointer.current_focus().as_ref() != under.as_ref().map(|(surface, _)| surface);
            if (under.is_none() || focus_changed)
                && !pointer.is_grabbed()
                && self.cursor_status != smithay::input::pointer::CursorImageStatus::default_named()
            {
                self.cursor_status = smithay::input::pointer::CursorImageStatus::default_named();
                self.needs_redraw = true;
            }
            let prev_loc = pointer.current_location();
            if prev_loc != location {
                self.needs_redraw = true;
            }
            pointer.motion(
                self,
                under.clone(),
                &MotionEvent {
                    location,
                    serial: SERIAL_COUNTER.next_serial(),
                    time,
                },
            );
            if let Some(rel) = relative {
                pointer.relative_motion(
                    self,
                    under,
                    &RelativeMotionEvent {
                        delta: rel.delta,
                        delta_unaccel: rel.delta_unaccel,
                        utime: rel.utime,
                    },
                );
            }
            pointer.frame(self);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use smithay::reexports::{calloop::EventLoop, wayland_server::Display};

    #[test]
    fn lock_indicators_translate_to_independent_libinput_bits() {
        assert_eq!(
            keyboard_leds(LedState {
                num: Some(false),
                caps: Some(true),
                scroll: None,
            }),
            Led::CAPSLOCK
        );
        assert_eq!(
            keyboard_leds(LedState {
                num: Some(true),
                caps: Some(false),
                scroll: Some(true),
            }),
            Led::NUMLOCK | Led::SCROLLLOCK
        );
    }

    #[test]
    fn alt_shift_toggles_xkb_layout_and_notifies_panel_refresh() {
        let _guard = crate::state::TEST_ENV_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let runtime = std::env::temp_dir().join(format!("astra-xkb-test-{}", std::process::id()));
        std::fs::create_dir_all(&runtime).unwrap();
        // SAFETY: serialized by TEST_ENV_LOCK in unit tests.
        unsafe {
            std::env::set_var("XDG_RUNTIME_DIR", &runtime);
        }

        let mut event_loop = EventLoop::try_new().unwrap();
        let display = Display::new().unwrap();
        let mut state = Astra::new(&mut event_loop, display, None, false).unwrap();
        state.set_xkb_layout("us,ru").unwrap();
        let base_seq = state.panel_refresh_seq;
        assert_eq!(state.active_xkb(), "us");

        // Evdev keycodes (+8 for XKB): LeftAlt = 56 -> 64, LeftShift = 42 -> 50.
        let alt_l = Keycode::from(56u32 + 8);
        let shift_l = Keycode::from(42u32 + 8);
        state.process_key_event(alt_l, KeyState::Pressed, 1);
        state.process_key_event(shift_l, KeyState::Pressed, 2);
        state.process_key_event(shift_l, KeyState::Released, 3);
        state.process_key_event(alt_l, KeyState::Released, 4);

        assert_eq!(state.active_xkb(), "ru");
        assert!(state.panel_refresh_seq > base_seq);
        assert!(state.panel_dirty);

        let seq_after_first = state.panel_refresh_seq;
        state.process_key_event(alt_l, KeyState::Pressed, 5);
        state.process_key_event(shift_l, KeyState::Pressed, 6);
        state.process_key_event(shift_l, KeyState::Released, 7);
        state.process_key_event(alt_l, KeyState::Released, 8);

        assert_eq!(state.active_xkb(), "us");
        assert!(state.panel_refresh_seq > seq_after_first);

        let _ = std::fs::remove_dir_all(&runtime);
    }
}
