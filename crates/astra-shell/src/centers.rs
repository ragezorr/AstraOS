use std::cell::{Cell, RefCell};

use astra_ui::{
    Anchor, Appearance, ControlState, FocusManager, KeyboardInteractivity, Keysym, Layer,
    LayerOptions, Modifiers, PANEL_HEIGHT, Rect, WidgetId,
};

use crate::sys::send_ctl;

pub fn overlay_options(namespace: &'static str) -> LayerOptions<'static> {
    LayerOptions {
        namespace,
        layer: Layer::Overlay,
        anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
        size: (0, 0),
        exclusive_zone: -1,
        margin: (0, 0, 0, 0),
        keyboard: KeyboardInteractivity::Exclusive,
        transparent: true,
    }
}

pub fn overlay_bounds((width, height): (i32, i32), preferred: (i32, i32)) -> Rect {
    let top = PANEL_HEIGHT + 5;
    let w = preferred.0.min((width - 24).max(0));
    let h = preferred.1.min((height - top - 12).max(0));
    Rect(width - w - 12, top, w, h)
}

/// Centers a menu-bar popover horizontally under `anchor_center_x`, clamped cleanly to screen edges.
pub fn popover_bounds(
    (width, height): (i32, i32),
    anchor_center_x: i32,
    preferred: (i32, i32),
) -> Rect {
    let top = PANEL_HEIGHT + 5;
    let w = preferred.0.min((width - 24).max(0));
    let h = preferred.1.min((height - top - 12).max(0));
    let x = (anchor_center_x - w / 2).clamp(12, (width - w - 12).max(12));
    Rect(x, top, w, h)
}

/// Leaves the top menu bar interactive so clicking any topbar icon toggles or switches in 1 click.
pub fn overlay_input_region((width, height): (i32, i32)) -> Option<Rect> {
    Some(Rect(0, PANEL_HEIGHT, width.max(0), (height - PANEL_HEIGHT).max(0)))
}

pub struct OverlayGlass {
    namespace: &'static str,
    enabled: bool,
    bounds: Cell<Option<(Rect, i32)>>,
}

impl OverlayGlass {
    pub fn new(namespace: &'static str, enabled: bool) -> Self {
        Self {
            namespace,
            enabled,
            bounds: Cell::new(None),
        }
    }

    pub fn sync_radius(&self, rect: Rect, radius: i32, appearance: Appearance) {
        if !self.enabled {
            return;
        }
        let next = (!appearance.reduced_transparency).then_some((rect, radius));
        if self.bounds.replace(next) != next {
            let namespace = self.namespace;
            if let Some((Rect(x, y, w, h), r)) = next {
                send_ctl(&format!("overlay-glass {namespace} {x} {y} {w} {h} {r} 100"));
            } else {
                send_ctl(&format!("overlay-glass off {namespace}"));
            }
        }
    }

    pub fn clear(&self) {
        if !self.enabled {
            return;
        }
        if self.bounds.replace(None).is_some() {
            let namespace = self.namespace;
            send_ctl(&format!("overlay-glass off {namespace}"));
        }
    }
}

impl Drop for OverlayGlass {
    fn drop(&mut self) {
        if self.bounds.get().is_some() {
            let namespace = self.namespace;
            send_ctl(&format!("overlay-glass off {namespace}"));
        }
    }
}

pub struct Controls<T> {
    focus: RefCell<FocusManager>,
    items: RefCell<Vec<(T, WidgetId, Rect)>>,
    pub pointer: Option<(i32, i32)>,
    pub pressed: Option<T>,
    pub keyboard: bool,
}

impl<T: Copy + PartialEq> Default for Controls<T> {
    fn default() -> Self {
        Self {
            focus: RefCell::default(),
            items: RefCell::default(),
            pointer: None,
            pressed: None,
            keyboard: false,
        }
    }
}

impl<T: Copy + PartialEq> Controls<T> {
    pub fn begin_frame(&self) {
        self.focus.borrow_mut().begin_frame();
        self.items.borrow_mut().clear();
    }

    pub fn state(&self, control: T, id: WidgetId, bounds: Rect, enabled: bool) -> ControlState {
        let mut focus = self.focus.borrow_mut();
        focus.register(id, enabled);
        if enabled {
            self.items.borrow_mut().push((control, id, bounds));
        }
        let hovered = enabled && self.pointer.is_some_and(|(x, y)| bounds.contains(x, y));
        ControlState {
            hovered,
            pressed: hovered && self.pressed == Some(control),
            focused: self.keyboard && focus.is_focused(id),
            disabled: !enabled,
            ..ControlState::default()
        }
    }

    pub fn press(&mut self, x: i32, y: i32) {
        self.pointer = Some((x, y));
        self.keyboard = false;
        self.pressed = self.at(x, y).map(|(control, id)| {
            self.focus.get_mut().focus(id);
            control
        });
    }

    pub fn release(&mut self, x: i32, y: i32) -> Option<T> {
        self.pointer = Some((x, y));
        self.pressed
            .take()
            .filter(|pressed| self.at(x, y).is_some_and(|(hit, _)| *pressed == hit))
    }

    pub fn focused(&self) -> Option<T> {
        let focus = self.focus.borrow();
        self.items
            .borrow()
            .iter()
            .find_map(|&(item, id, _)| focus.is_focused(id).then_some(item))
    }

    pub fn tab(&mut self, key: Keysym, modifiers: Modifiers) -> bool {
        let focus = self.focus.get_mut();
        match key {
            Keysym::ISO_Left_Tab => {
                focus.tab_prev();
            }
            Keysym::Tab if modifiers.shift => {
                focus.tab_prev();
            }
            Keysym::Tab => {
                focus.tab_next();
            }
            _ => return false,
        }
        self.keyboard = true;
        true
    }

    fn at(&self, x: i32, y: i32) -> Option<(T, WidgetId)> {
        self.items
            .borrow()
            .iter()
            .find_map(|&(control, id, region)| region.contains(x, y).then_some((control, id)))
    }
}
