use crate::{
    decoration::{SnapSide, surface_title_and_states},
    state::{Astra, work_area},
};
use smithay::{
    desktop::Window,
    input::pointer::{
        AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
        GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
        GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData as PointerGrabStartData,
        MotionEvent, PointerGrab, PointerInnerHandle, RelativeMotionEvent,
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point},
};

pub struct MoveSurfaceGrab {
    pub start_data: PointerGrabStartData<Astra>,
    pub window: Window,
    pub initial_window_location: Point<i32, Logical>,
    pub moved: bool,
}

impl PointerGrab<Astra> for MoveSurfaceGrab {
    fn motion(
        &mut self,
        data: &mut Astra,
        handle: &mut PointerInnerHandle<'_, Astra>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        // While the grab is active, no client has pointer focus
        data.grab_cursor = Some(astra_ui::CursorShape::Grabbing);
        handle.motion(data, None, event);

        let delta = event.location - self.start_data.location;
        if delta.x.abs() > 4.0 || delta.y.abs() > 4.0 {
            self.moved = true;
        }
        let mut new_location =
            (self.initial_window_location.to_f64() + delta).to_i32_round::<i32>();
        if let Some(area) = work_area(&data.space) {
            new_location.y = new_location
                .y
                .max(area.loc.y + data.window_top_inset(&self.window));
        }
        data.space
            .map_element(self.window.clone(), new_location, true);
    }

    fn relative_motion(
        &mut self,
        data: &mut Astra,
        handle: &mut PointerInnerHandle<'_, Astra>,
        focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn button(
        &mut self,
        data: &mut Astra,
        handle: &mut PointerInnerHandle<'_, Astra>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);

        // The button is a button code as defined in the
        // Linux kernel's linux/input-event-codes.h header file, e.g. BTN_LEFT.
        const BTN_LEFT: u32 = 0x110;

        if !handle.current_pressed().contains(&BTN_LEFT) {
            // No more buttons are pressed, release the grab.
            let pointer_loc = handle.current_location();
            let moved = self.moved;
            let window = self.window.clone();
            handle.unset_grab(self, data, event.serial, event.time, true);
            if moved {
                if let Some(loc) = data.space.element_location(&window)
                    && let Some(x11) = window.x11_surface()
                {
                    let _ = x11.configure(smithay::utils::Rectangle::new(loc, x11.geometry().size));
                }
                if let Some(area) = work_area(&data.space) {
                    let is_fullscreen = window
                        .toplevel()
                        .is_some_and(|tl| surface_title_and_states(tl.wl_surface()).2)
                        || window
                            .x11_surface()
                            .is_some_and(|x11| x11.is_fullscreen() || x11.is_override_redirect());
                    if !is_fullscreen {
                        let px = pointer_loc.x.round() as i32;
                        let py = pointer_loc.y.round() as i32;
                        if px <= area.loc.x + 8 {
                            data.snap_window(&window, SnapSide::Left);
                        } else if px >= area.loc.x + area.size.w - 8 {
                            data.snap_window(&window, SnapSide::Right);
                        } else if py <= area.loc.y + 4 {
                            data.maximize_window_elem(&window);
                        }
                    }
                }
            }
        }
    }

    fn axis(
        &mut self,
        data: &mut Astra,
        handle: &mut PointerInnerHandle<'_, Astra>,
        details: AxisFrame,
    ) {
        handle.axis(data, details)
    }

    fn frame(&mut self, data: &mut Astra, handle: &mut PointerInnerHandle<'_, Astra>) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut Astra,
        handle: &mut PointerInnerHandle<'_, Astra>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event)
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut Astra,
        handle: &mut PointerInnerHandle<'_, Astra>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event)
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut Astra,
        handle: &mut PointerInnerHandle<'_, Astra>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event)
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut Astra,
        handle: &mut PointerInnerHandle<'_, Astra>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event)
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut Astra,
        handle: &mut PointerInnerHandle<'_, Astra>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event)
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut Astra,
        handle: &mut PointerInnerHandle<'_, Astra>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event)
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut Astra,
        handle: &mut PointerInnerHandle<'_, Astra>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event)
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut Astra,
        handle: &mut PointerInnerHandle<'_, Astra>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event)
    }

    fn start_data(&self) -> &PointerGrabStartData<Astra> {
        &self.start_data
    }

    fn unset(&mut self, data: &mut Astra) {
        data.grab_cursor = None;
        data.needs_redraw = true;
    }
}
