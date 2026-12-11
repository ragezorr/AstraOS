use std::cell::Cell;

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Appearance, Canvas, ControlSize, ControlState, DialogSpec, Event, Keysym,
    Pointer, TextFieldSpec, TextInputState, TextKeyResult, Theme, WidgetId,
    widgets::{InputDialogLayout, draw_input_dialog},
};

use super::{PopupMessage, StatusPopup, WifiError, WifiNetwork, connect_wifi_network};

#[derive(Clone, Copy, PartialEq)]
enum Target {
    Field,
    Reveal,
    Cancel,
    Connect,
}

pub(super) struct PasswordPrompt {
    network: WifiNetwork,
    password: TextInputState,
    error: Option<WifiError>,
    focus: Target,
    pressed: Option<Target>,
    pointer: Option<(i32, i32)>,
    layout: Cell<Option<InputDialogLayout>>,
}

impl PasswordPrompt {
    fn new(network: WifiNetwork) -> Self {
        Self {
            network,
            password: TextInputState::new("", true),
            error: None,
            focus: Target::Field,
            pressed: None,
            pointer: None,
            layout: Cell::new(None),
        }
    }

    fn hit(&self, x: i32, y: i32) -> Option<Target> {
        let layout = self.layout.get()?;
        if layout.reveal.is_some_and(|r| r.contains(x, y)) {
            Some(Target::Reveal)
        } else if layout.field.contains(x, y) {
            Some(Target::Field)
        } else if layout.dialog.cancel_rect.contains(x, y) {
            Some(Target::Cancel)
        } else if layout.dialog.confirm_rect.contains(x, y) {
            Some(Target::Connect)
        } else {
            None
        }
    }

    fn focus(&mut self, target: Target) {
        if !matches!(target, Target::Field | Target::Reveal) {
            self.password.on_blur();
        }
        self.focus = target;
    }

    pub(super) fn draw(
        &self,
        canvas: &mut Canvas<'_>,
        m: &Messages,
        appearance: Appearance,
        busy: bool,
    ) {
        let hovered = self.pointer.and_then(|(x, y)| self.hit(x, y));
        let button = |target| ControlState {
            hovered: hovered == Some(target),
            pressed: hovered == Some(target) && self.pressed == Some(target),
            focused: self.focus == target,
            disabled: target == Target::Connect && (busy || self.password.text().is_empty()),
            ..Default::default()
        };
        let error = self.error.map(|e| m.get(e.label()));
        let label = if self.password.caps_lock_hint && self.focus == Target::Field {
            format!("{} · Caps Lock", m.get("settings-net-password"))
        } else {
            m.get("settings-net-password")
        };
        let layout = draw_input_dialog(
            canvas,
            &mut A11yTree::default(),
            &DialogSpec {
                id: WidgetId(1),
                cancel_id: WidgetId(2),
                confirm_id: WidgetId(3),
                title: &m.get("shell-wifi-join"),
                body: &self.network.ssid,
                cancel_label: &m.get(if busy {
                    "shell-wifi-hide"
                } else {
                    "shell-wifi-cancel"
                }),
                confirm_label: &m.get(if busy {
                    "shell-wifi-connecting"
                } else {
                    "settings-net-connect"
                }),
                dangerous: false,
                open_progress: 1.0,
                pointer: self.pointer,
                cancel_state: button(Target::Cancel),
                confirm_state: button(Target::Connect),
            },
            &self.password,
            &TextFieldSpec {
                id: WidgetId(4),
                label: &label,
                placeholder: &m.get("greeter-placeholder-password"),
                error: error.as_deref(),
                size: ControlSize::Large,
                focused: self.focus == Target::Field,
                disabled: busy,
                reveal_hovered: hovered == Some(Target::Reveal),
            },
            Theme::for_mode(appearance.mode),
            appearance,
        );
        self.layout.set(Some(layout));
    }
}

impl StatusPopup {
    pub(super) fn select_network(&mut self, network: WifiNetwork) -> Action {
        self.error = false;
        if network.active {
            return Action::Close;
        }
        if network.secured && !network.known {
            self.password_prompt = Some(PasswordPrompt::new(network));
        } else {
            self.start_connection(network, None);
        }
        Action::Redraw
    }

    fn start_connection(&mut self, network: WifiNetwork, password: Option<String>) {
        let Some(tx) = self.tx.clone() else { return };
        self.connecting = true;
        let worker = std::thread::spawn(move || {
            let result = connect_wifi_network(&network.ssid, password.as_deref());
            let _ = tx.send(PopupMessage::Connected(network, result));
        });
        self.worker.set(Some(worker));
    }

    pub(super) fn connection_result(
        &mut self,
        network: WifiNetwork,
        result: Result<(), WifiError>,
    ) -> Action {
        self.connecting = false;
        let Err(error) = result else {
            self.password_prompt = None;
            return Action::Close;
        };
        if network.secured {
            let prompt = self
                .password_prompt
                .get_or_insert_with(|| PasswordPrompt::new(network));
            prompt.error = Some(error);
            prompt.password.select_all();
            prompt.focus(Target::Field);
        } else {
            self.error = true;
        }
        Action::Redraw
    }

    pub(super) fn password_event(&mut self, event: Event<PopupMessage>) -> Action {
        let prompt = self.password_prompt.as_mut().unwrap();
        let activate = match event {
            Event::Focus(false) => {
                prompt.password.on_blur();
                prompt.pressed = None;
                None
            }
            Event::Pointer(Pointer::Move, x, y) => {
                prompt.pointer = Some((x, y));
                None
            }
            Event::Pointer(Pointer::Leave, _, _) => {
                prompt.pointer = None;
                None
            }
            Event::Pointer(Pointer::Press, x, y) => {
                prompt.pressed = prompt.hit(x, y);
                if let Some(target) = prompt.pressed {
                    prompt.focus(target);
                }
                None
            }
            Event::Pointer(Pointer::Release, x, y) => prompt
                .pressed
                .take()
                .filter(|&target| Some(target) == prompt.hit(x, y)),
            Event::Key(key, _) if key.keysym == Keysym::Escape => Some(Target::Cancel),
            _ if self.connecting => None,
            Event::Paste(text) if prompt.focus == Target::Field => {
                prompt.password.paste(&text);
                prompt.error = None;
                None
            }
            Event::Key(key, mods) => match key.keysym {
                Keysym::Tab | Keysym::ISO_Left_Tab => {
                    let backwards = mods.shift || key.keysym == Keysym::ISO_Left_Tab;
                    let filled = !prompt.password.text().is_empty();
                    prompt.focus(match (prompt.focus, backwards) {
                        (Target::Field, true) | (Target::Cancel, false) if filled => {
                            Target::Connect
                        }
                        (Target::Field, _) | (Target::Connect, true) => Target::Cancel,
                        _ => Target::Field,
                    });
                    None
                }
                Keysym::Return | Keysym::KP_Enter => Some(if prompt.focus == Target::Cancel {
                    Target::Cancel
                } else {
                    Target::Connect
                }),
                Keysym::space if prompt.focus != Target::Field => Some(prompt.focus),
                _ if prompt.focus == Target::Field => {
                    match prompt.password.handle_key(&key, mods) {
                        TextKeyResult::RequestPaste => return Action::Paste,
                        TextKeyResult::Changed => prompt.error = None,
                        _ => {}
                    }
                    None
                }
                _ => None,
            },
            _ => None,
        };
        match activate {
            Some(Target::Cancel) => {
                self.password_prompt = None;
                if self.connecting {
                    return Action::Close;
                }
            }
            Some(Target::Reveal) if !self.connecting => {
                prompt.password.toggle_reveal();
                prompt.focus(Target::Field);
            }
            Some(Target::Connect) if !self.connecting && !prompt.password.text().is_empty() => {
                prompt.password.on_blur();
                prompt.error = None;
                let network = prompt.network.clone();
                let password = prompt.password.text().to_owned();
                self.start_connection(network, Some(password));
            }
            _ => {}
        }
        Action::Redraw
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::status_popup::{Control, StatusKind};
    use astra_ui::{App, KeyEvent, Modifiers, render_offscreen};

    fn key(keysym: Keysym) -> Event<PopupMessage> {
        Event::Key(
            KeyEvent {
                raw_code: 0,
                keysym,
                utf8: None,
                time: 0,
            },
            Modifiers::default(),
        )
    }

    #[test]
    fn secured_row_prompts_masks_retries_and_cancels_without_losing_the_list() {
        let mut popup = StatusPopup::new(StatusKind::Wifi, 640, Appearance::default(), "uk", false);
        let network = WifiNetwork {
            ssid: "Lab: Гість".into(),
            signal: 78,
            secured: true,
            active: false,
            known: false,
        };
        popup.wifi_networks = vec![network.clone()];
        popup.show_other_networks = true;
        popup.activate(Control::OtherWifiNetwork(0));
        assert!(!popup.connecting);
        assert!(matches!(popup.event(key(Keysym::Return)), Action::Redraw));
        assert!(popup.password_prompt.is_some());
        popup.event(Event::Paste("Test password\n".into()));
        render_offscreen(640, 480, 1, |c| popup.draw(c)).unwrap();
        let reveal = popup
            .password_prompt
            .as_ref()
            .unwrap()
            .layout
            .get()
            .unwrap()
            .reveal
            .unwrap();
        for phase in [Pointer::Press, Pointer::Release] {
            popup.event(Event::Pointer(phase, reveal.0 + 2, reveal.1 + 2));
        }
        assert!(popup.password_prompt.as_ref().unwrap().password.revealed);
        popup.event(Event::Focus(false));
        assert!(!popup.password_prompt.as_ref().unwrap().password.revealed);
        popup.event(key(Keysym::Tab));
        assert!(popup.password_prompt.as_ref().unwrap().focus == Target::Cancel);
        popup.event(Event::Message(PopupMessage::Connected(
            network,
            Err(WifiError::Authentication),
        )));
        let prompt = popup.password_prompt.as_ref().unwrap();
        assert!(prompt.error.is_some() && prompt.focus == Target::Field);
        assert_eq!(
            prompt.password.selected_text().as_deref(),
            Some("Test password")
        );
        popup.event(Event::Paste("New password".into()));
        assert_eq!(
            popup.password_prompt.as_ref().unwrap().password.text(),
            "New password"
        );
        popup.event(key(Keysym::Escape));
        assert!(popup.password_prompt.is_none() && popup.show_other_networks);
    }

    #[test]
    fn open_or_saved_networks_skip_prompt_until_a_saved_key_fails() {
        let mut popup = StatusPopup::new(StatusKind::Wifi, 640, Appearance::default(), "ru", false);
        let mut network = WifiNetwork {
            ssid: "Guest".into(),
            signal: 68,
            secured: false,
            active: false,
            known: false,
        };
        popup.select_network(network.clone());
        popup.connection_result(network.clone(), Err(WifiError::Authentication));
        assert!(popup.error && popup.password_prompt.is_none());
        network.known = true;
        network.secured = true;
        popup.select_network(network.clone());
        assert!(popup.password_prompt.is_none());
        popup.connection_result(network.clone(), Err(WifiError::Authentication));
        assert!(popup.password_prompt.is_some());
        assert!(matches!(
            popup.connection_result(network, Ok(())),
            Action::Close
        ));
        assert!(popup.password_prompt.is_none());
    }
}
