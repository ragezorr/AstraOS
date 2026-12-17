use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
        KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
        Switch, SwitchState, SwitchToggleEvent,
    },
    input::{
        keyboard::{FilterResult, Keycode, LedState, ModifiersState, keysyms},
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
    wayland::{seat::WaylandFocus, shell::wlr_layer::Layer},
};

use crate::{
    decoration::{SnapSide, TitlebarButton, surface_title_and_states},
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    SnapLeft,
    SnapRight,
    Maximize,
    RestoreOrMinimize,
    SwitcherStep { reverse: bool },
    SwitcherCommit,
    SwitcherCancel,
    Screenshot(&'static str),
    Hardware(&'static str),
}

fn match_shortcut(
    modifiers: &ModifiersState,
    symbol: u32,
    raw_latin: Option<u32>,
    switcher_active: bool,
) -> Option<Shortcut> {
    if let Some(action) = hardware_action(symbol) {
        return Some(Shortcut::Hardware(action));
    }
    let latin = raw_latin.unwrap_or(symbol);
    if switcher_active {
        return match (symbol, latin) {
            (keysyms::KEY_Escape, _) => Some(Shortcut::SwitcherCancel),
            (keysyms::KEY_Return | keysyms::KEY_KP_Enter, _) => Some(Shortcut::SwitcherCommit),
            (keysyms::KEY_ISO_Left_Tab, _) => Some(Shortcut::SwitcherStep { reverse: true }),
            (keysyms::KEY_Tab, _) => Some(Shortcut::SwitcherStep {
                reverse: modifiers.shift,
            }),
            (keysyms::KEY_Left, _) => Some(Shortcut::SwitcherStep { reverse: true }),
            (keysyms::KEY_Right, _) => Some(Shortcut::SwitcherStep { reverse: false }),
            _ => None,
        };
    }
    if modifiers.alt && !modifiers.ctrl && !modifiers.logo {
        match symbol {
            keysyms::KEY_Tab => {
                return Some(Shortcut::SwitcherStep {
                    reverse: modifiers.shift,
                });
            }
            keysyms::KEY_ISO_Left_Tab => {
                return Some(Shortcut::SwitcherStep { reverse: true });
            }
            _ => {}
        }
    }
    if symbol == keysyms::KEY_Print {
        return Some(Shortcut::Screenshot("toggle"));
    }
    if modifiers.logo && modifiers.shift {
        match latin {
            keysyms::KEY_3 | keysyms::KEY_numbersign => {
                return Some(Shortcut::Screenshot("full-now"));
            }
            keysyms::KEY_4 | keysyms::KEY_dollar => {
                return Some(Shortcut::Screenshot("selection"));
            }
            keysyms::KEY_5 | keysyms::KEY_percent => {
                return Some(Shortcut::Screenshot("toggle"));
            }
            _ => {}
        }
    }
    match (modifiers.logo, latin) {
        (true, keysyms::KEY_Return) => Some(Shortcut::Terminal),
        (true, keysyms::KEY_e | keysyms::KEY_E) => Some(Shortcut::Files),
        (true, keysyms::KEY_i | keysyms::KEY_I) => Some(Shortcut::Installer),
        (true, keysyms::KEY_space | keysyms::KEY_d | keysyms::KEY_D) => Some(Shortcut::Launcher),
        (true, keysyms::KEY_F2) => Some(Shortcut::Panel),
        (true, keysyms::KEY_F3) => Some(Shortcut::Dock),
        (true, keysyms::KEY_l | keysyms::KEY_L) => Some(Shortcut::Lock),
        (true, keysyms::KEY_q | keysyms::KEY_Q) => Some(Shortcut::Close),
        (true, keysyms::KEY_m | keysyms::KEY_M) => Some(Shortcut::Minimize),
        (true, keysyms::KEY_Left) => Some(Shortcut::SnapLeft),
        (true, keysyms::KEY_Right) => Some(Shortcut::SnapRight),
        (true, keysyms::KEY_Up) => Some(Shortcut::Maximize),
        (true, keysyms::KEY_Down) => Some(Shortcut::RestoreOrMinimize),
        _ => None,
    }
}

fn is_modifier_keysym(symbol: u32) -> bool {
    matches!(
        symbol,
        keysyms::KEY_Shift_L
            | keysyms::KEY_Shift_R
            | keysyms::KEY_Alt_L
            | keysyms::KEY_Alt_R
            | keysyms::KEY_Control_L
            | keysyms::KEY_Control_R
            | keysyms::KEY_Super_L
            | keysyms::KEY_Super_R
            | keysyms::KEY_Meta_L
            | keysyms::KEY_Meta_R
            | keysyms::KEY_ISO_Level3_Shift
    )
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
                        && let Some(wl) = window.wl_surface().map(|s| s.into_owned())
                        && wl.id() == pressed_id
                        && hit_btn == pressed_btn
                    {
                        match pressed_btn {
                            TitlebarButton::Close => {
                                if let Some(toplevel) = window.toplevel() {
                                    toplevel.send_close();
                                } else if let Some(x11) = window.x11_surface() {
                                    let _ = x11.close();
                                }
                            }
                            TitlebarButton::Minimize => self.minimize_window_elem(&window),
                            TitlebarButton::Maximize => self.toggle_window_maximize_elem(&window),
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
                            && let Some(wl) = window.wl_surface().map(|s| s.into_owned())
                        {
                            let surf_id = wl.id();
                            if let Some(btn) = hit_btn {
                                self.decorations.set_pressed(Some((surf_id, btn)));
                                self.needs_redraw = true;
                            } else if self.decorations.register_titlebar_click(surf_id) {
                                self.toggle_window_maximize_elem(&window);
                            } else {
                                let is_max = window
                                    .toplevel()
                                    .is_some_and(|t| surface_title_and_states(t.wl_surface()).1)
                                    || window.x11_surface().is_some_and(|x| x.is_maximized());
                                let is_snapped = self.is_window_snapped(&wl)
                                    || window.x11_surface().is_some_and(|x| {
                                        self.decorations.is_x11_snapped(x.window_id())
                                    });
                                let initial_window_location = if is_max || is_snapped {
                                    self.restore_window_elem_for_drag(&window, loc)
                                        .unwrap_or_else(|| {
                                            self.space.element_location(&window).unwrap_or_default()
                                        })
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
                                    moved: false,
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
                            if let Some(x11) = window.x11_surface() {
                                let _ = x11.set_activated(false);
                            }
                            if let Some(tl) = window.toplevel() {
                                tl.send_pending_configure();
                            }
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
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let serial = SERIAL_COUNTER.next_serial();
        let prev_layout = keyboard.modifier_state().serialized.layout_effective;
        let block_shortcuts = self.greeter_mode || self.lock_active;
        let switcher_active = self.switcher.active && !block_shortcuts;
        let action = keyboard.input(
            self,
            keycode,
            key_state,
            serial,
            time,
            |_, modifiers, key| {
                let symbol = key.modified_sym().raw();
                let raw_latin = key.raw_latin_sym_or_raw_current_sym().map(|s| s.raw());
                if let Some(action) = hardware_action(symbol) {
                    return FilterResult::Intercept(Shortcut::Hardware(action));
                }
                if block_shortcuts {
                    return FilterResult::Forward;
                }
                match match_shortcut(modifiers, symbol, raw_latin, switcher_active) {
                    Some(shortcut) => FilterResult::Intercept(shortcut),
                    None if switcher_active => {
                        // Do not leak unrelated keypresses to the focused app while Alt+Tab HUD is open,
                        // but allow modifier keys (e.g. Shift for Alt+Shift+Tab) through untouched.
                        if key_state == KeyState::Pressed && !is_modifier_keysym(symbol) {
                            FilterResult::Intercept(Shortcut::SwitcherCancel)
                        } else {
                            FilterResult::Forward
                        }
                    }
                    None => FilterResult::Forward,
                }
            },
        );
        if keyboard.modifier_state().serialized.layout_effective != prev_layout {
            self.notify_panel_refresh();
        }
        if self.switcher.active && !keyboard.modifier_state().alt {
            self.commit_window_switcher(serial);
            return;
        }
        if key_state == KeyState::Pressed {
            let focused_window = || {
                self.seat
                    .get_keyboard()
                    .and_then(|kb| kb.current_focus())
                    .and_then(|focus| {
                        self.space
                            .elements()
                            .find(|w| w.wl_surface().is_some_and(|s| s.as_ref() == &focus))
                            .cloned()
                    })
            };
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
                Some(Shortcut::SwitcherStep { reverse }) => self.step_window_switcher(reverse),
                Some(Shortcut::SwitcherCommit) => self.commit_window_switcher(serial),
                Some(Shortcut::SwitcherCancel) => self.cancel_window_switcher(),
                Some(Shortcut::SnapLeft) => {
                    if let Some(window) = focused_window() {
                        self.snap_window(&window, SnapSide::Left);
                    }
                }
                Some(Shortcut::SnapRight) => {
                    if let Some(window) = focused_window() {
                        self.snap_window(&window, SnapSide::Right);
                    }
                }
                Some(Shortcut::Maximize) => {
                    if let Some(window) = focused_window() {
                        self.maximize_window_elem(&window);
                    }
                }
                Some(Shortcut::RestoreOrMinimize) => {
                    if let Some(window) = focused_window() {
                        self.restore_or_minimize_window(&window);
                    }
                }
                Some(action @ (Shortcut::Close | Shortcut::Minimize)) => {
                    if let Some(window) = focused_window() {
                        if matches!(action, Shortcut::Minimize) {
                            self.minimize_window_elem(&window);
                        } else if let Some(surface) = window.toplevel() {
                            surface.send_close();
                        } else if let Some(x11) = window.x11_surface() {
                            let _ = x11.close();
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
                .and_then(|(w, btn)| Some((w.wl_surface()?.id(), (*btn)?)));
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

    #[test]
    fn shortcuts_work_on_cyrillic_layouts_and_support_snap_and_alt_tab() {
        let logo = ModifiersState {
            logo: true,
            ..Default::default()
        };
        assert_eq!(
            match_shortcut(
                &logo,
                keysyms::KEY_Cyrillic_shorti,
                Some(keysyms::KEY_q),
                false
            ),
            Some(Shortcut::Close)
        );
        assert_eq!(
            match_shortcut(&logo, keysyms::KEY_Cyrillic_u, Some(keysyms::KEY_e), false),
            Some(Shortcut::Files)
        );
        assert_eq!(
            match_shortcut(&logo, keysyms::KEY_Cyrillic_sha, Some(keysyms::KEY_i), false),
            Some(Shortcut::Installer)
        );
        assert_eq!(
            match_shortcut(&logo, keysyms::KEY_Cyrillic_ve, Some(keysyms::KEY_d), false),
            Some(Shortcut::Launcher)
        );
        assert_eq!(
            match_shortcut(&logo, keysyms::KEY_Cyrillic_de, Some(keysyms::KEY_l), false),
            Some(Shortcut::Lock)
        );
        assert_eq!(
            match_shortcut(
                &logo,
                keysyms::KEY_Cyrillic_softsign,
                Some(keysyms::KEY_m),
                false
            ),
            Some(Shortcut::Minimize)
        );
        assert_eq!(
            match_shortcut(&logo, keysyms::KEY_Left, None, false),
            Some(Shortcut::SnapLeft)
        );
        assert_eq!(
            match_shortcut(&logo, keysyms::KEY_Right, None, false),
            Some(Shortcut::SnapRight)
        );
        assert_eq!(
            match_shortcut(&logo, keysyms::KEY_Up, None, false),
            Some(Shortcut::Maximize)
        );
        assert_eq!(
            match_shortcut(&logo, keysyms::KEY_Down, None, false),
            Some(Shortcut::RestoreOrMinimize)
        );

        let alt = ModifiersState {
            alt: true,
            ..Default::default()
        };
        assert_eq!(
            match_shortcut(&alt, keysyms::KEY_Tab, None, false),
            Some(Shortcut::SwitcherStep { reverse: false })
        );
        let alt_shift = ModifiersState {
            alt: true,
            shift: true,
            ..Default::default()
        };
        assert_eq!(
            match_shortcut(&alt_shift, keysyms::KEY_ISO_Left_Tab, None, false),
            Some(Shortcut::SwitcherStep { reverse: true })
        );
        assert_eq!(
            match_shortcut(&alt, keysyms::KEY_Escape, None, true),
            Some(Shortcut::SwitcherCancel)
        );
        assert_eq!(
            match_shortcut(&alt, keysyms::KEY_Return, None, true),
            Some(Shortcut::SwitcherCommit)
        );
        assert!(is_modifier_keysym(keysyms::KEY_Shift_L));
        assert!(is_modifier_keysym(keysyms::KEY_Alt_L));
        assert!(!is_modifier_keysym(keysyms::KEY_a));
    }
}
