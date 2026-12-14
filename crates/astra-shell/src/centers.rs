use std::{
    cell::{Cell, RefCell},
    fmt::Write,
};

use astra_ui::{
    Anchor, Appearance, ControlState, DockMenuArrow, FocusManager, KeyboardInteractivity, Keysym,
    Layer, LayerOptions, Modifiers, PANEL_HEIGHT, PANEL_POPOVER_MARGIN, PANEL_POPOVER_TOP,
    POPOVER_RADIUS, Rect, ThemeMode, WidgetId,
};

use crate::sys::{query_ctl, send_ctl};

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

pub fn overlay_bounds(size: (i32, i32), preferred: (i32, i32)) -> Rect {
    popover_bounds(size, size.0, preferred)
}

/// Centers the popover under its menu-bar button and keeps an inset from the display edges.
pub fn popover_bounds(
    (width, height): (i32, i32),
    anchor_center_x: i32,
    preferred: (i32, i32),
) -> Rect {
    let margin = PANEL_POPOVER_MARGIN;
    let top = PANEL_POPOVER_TOP;
    let w = preferred.0.min((width - 2 * margin).max(0));
    let h = preferred.1.min((height - top - margin).max(0));
    let x = (anchor_center_x - w / 2).clamp(margin, (width - w - margin).max(margin));
    Rect(x, top, w, h)
}

/// Leaves the top menu bar interactive so clicking any topbar icon toggles or switches in 1 click.
pub fn overlay_input_region((width, height): (i32, i32)) -> Option<Rect> {
    Some(Rect(
        0,
        PANEL_HEIGHT,
        width.max(0),
        (height - PANEL_HEIGHT).max(0),
    ))
}

pub struct OverlayGlass {
    namespace: &'static str,
    live: bool,
    enabled: bool,
    masks: RefCell<Vec<(Rect, i32)>>,
    tone: Cell<Option<ThemeMode>>,
    popup_cmd: RefCell<Option<String>>,
}

impl OverlayGlass {
    pub fn new(namespace: &'static str, live: bool) -> Self {
        Self {
            namespace,
            live,
            enabled: live && query_ctl("get-overlay-glass").is_some_and(|s| s.trim() == "true"),
            masks: RefCell::default(),
            tone: Cell::default(),
            popup_cmd: RefCell::default(),
        }
    }

    pub fn supports_blur(&self) -> bool {
        self.enabled
    }

    pub fn material(&self, appearance: Appearance) -> Appearance {
        Appearance {
            reduced_transparency: appearance.reduced_transparency || (self.live && !self.enabled),
            ..appearance
        }
    }

    pub fn sync_popover(&self, rect: Rect, appearance: Appearance) {
        self.sync_group(&[(rect, POPOVER_RADIUS)], appearance);
    }

    pub fn sync_dock_popup(
        &self,
        rect: Rect,
        radius: i32,
        arrow: Option<DockMenuArrow>,
        appearance: Appearance,
    ) {
        if !self.enabled || appearance.reduced_transparency {
            self.clear();
            return;
        }
        let tone = match appearance.mode {
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        };
        let mut command = format!(
            "overlay-glass {} popup {} {} {} {} {} {}",
            self.namespace, tone, rect.0, rect.1, rect.2, rect.3, radius
        );
        if let Some(arrow) = arrow {
            let _ = write!(
                command,
                " {} {} {} {}",
                arrow.edge.as_str(),
                arrow.pos,
                arrow.width,
                arrow.length
            );
        }
        if self.popup_cmd.borrow().as_deref() == Some(command.as_str()) {
            return;
        }
        if send_ctl(&command) {
            self.masks.borrow_mut().clear();
            *self.popup_cmd.borrow_mut() = Some(command);
        }
    }

    pub fn sync_glass_cards(&self, masks: &[(Rect, i32)], appearance: Appearance) {
        if !self.enabled || appearance.reduced_transparency || masks.is_empty() {
            self.clear();
            return;
        }
        let tone = match appearance.mode {
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        };
        let mut command = format!("overlay-glass {} cards {}", self.namespace, tone);
        for (Rect(x, y, w, h), radius) in masks {
            let _ = write!(command, " {x} {y} {w} {h} {radius}");
        }
        if self.popup_cmd.borrow().as_deref() == Some(command.as_str()) {
            return;
        }
        if send_ctl(&command) {
            self.masks.borrow_mut().clear();
            *self.popup_cmd.borrow_mut() = Some(command);
        }
    }

    pub fn sync_group(&self, masks: &[(Rect, i32)], appearance: Appearance) {
        self.sync(masks, Some(appearance.mode), appearance);
    }

    fn sync(&self, masks: &[(Rect, i32)], tone: Option<ThemeMode>, appearance: Appearance) {
        if !self.enabled || appearance.reduced_transparency || masks.is_empty() {
            self.clear();
            return;
        }
        if self.popup_cmd.borrow().is_none()
            && self.tone.get() == tone
            && self.masks.borrow().as_slice() == masks
        {
            return;
        }
        let mut command = format!("overlay-glass {}", self.namespace);
        match tone {
            Some(ThemeMode::Light) => command.push_str(" light"),
            Some(ThemeMode::Dark) => command.push_str(" dark"),
            None => {}
        }
        for (Rect(x, y, w, h), radius) in masks {
            let _ = write!(command, " {x} {y} {w} {h} {radius}");
        }
        if tone.is_none() {
            command.push_str(" 100");
        }
        if send_ctl(&command) {
            *self.popup_cmd.borrow_mut() = None;
            self.tone.set(tone);
            let mut previous = self.masks.borrow_mut();
            previous.clear();
            previous.extend_from_slice(masks);
        }
    }

    pub fn clear(&self) {
        let had_masks = !self.masks.borrow().is_empty();
        let had_popup = self.popup_cmd.borrow_mut().take().is_some();
        if had_masks || had_popup {
            self.masks.borrow_mut().clear();
            send_ctl(&format!("overlay-glass off {}", self.namespace));
        }
    }
}

impl Drop for OverlayGlass {
    fn drop(&mut self) {
        self.clear();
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

    pub fn focus(&mut self, id: WidgetId) {
        self.focus.get_mut().focus(id);
        self.keyboard = true;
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
