use crate::{
    AnimatedValue, AppBadgeKind, AppIconImage, Appearance, Canvas, Color, Face, GlassStyle,
    KeyEvent, Keysym, Metrics, Modifiers, Rect, ShadowLevel, Theme, ThemeMode, UiIcon,
    canvas::dock_glass::{
        BUBBLE_CORNER_CLEARANCE, DOCK_MENU_TIP_HEIGHT, DOCK_MENU_TIP_WIDTH, DockCalloutTip,
        DockGlassSurface, bubble_arrow_metrics, bubble_minimum_edge_length,
    },
    lerp, mix_color,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WidgetId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Window,
    Button,
    TextInput,
    PasswordInput,
    SearchInput,
    Select,
    Menu,
    MenuItem,
    Radio,
    Checkbox,
    Switch,
    SegmentedControl,
    ProgressBar,
    Dialog,
    NavigationList,
    NavigationItem,
    Alert,
    Label,
    Slider,
    TabList,
    Tab,
    Toolbar,
    ScrollBar,
    Sheet,
    Tooltip,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct A11yNode {
    pub id: WidgetId,
    pub role: Role,
    pub name: String,
    pub bounds: Rect,
    pub focused: bool,
    pub disabled: bool,
    pub checked: Option<bool>,
    pub invalid: bool,
}

#[derive(Default, Debug)]
pub struct A11yTree {
    nodes: Vec<A11yNode>,
}

impl A11yTree {
    pub fn begin_frame(&mut self) {
        self.nodes.clear();
    }

    pub fn push(&mut self, node: A11yNode) {
        self.nodes.push(node);
    }

    pub fn nodes(&self) -> &[A11yNode] {
        &self.nodes
    }

    pub fn find(&self, id: WidgetId) -> Option<&A11yNode> {
        self.nodes.iter().find(|n| n.id == id)
    }
}

#[derive(Debug)]
struct FocusTrap {
    items: Vec<(WidgetId, bool)>,
    return_to: Option<WidgetId>,
}

#[derive(Default, Debug)]
pub struct FocusManager {
    current: Option<WidgetId>,
    order: Vec<(WidgetId, bool)>,
    traps: Vec<FocusTrap>,
}

impl FocusManager {
    pub fn begin_frame(&mut self) {
        self.order.clear();
    }

    pub fn register(&mut self, id: WidgetId, enabled: bool) {
        if !self.order.iter().any(|(existing, _)| *existing == id) {
            self.order.push((id, enabled));
        }
        if self.current.is_none() && enabled && self.traps.is_empty() {
            self.current = Some(id);
        }
    }

    pub fn focus(&mut self, id: WidgetId) {
        self.current = Some(id);
    }

    pub fn current(&self) -> Option<WidgetId> {
        self.current
    }

    pub fn is_focused(&self, id: WidgetId) -> bool {
        self.current == Some(id)
    }

    pub fn has_trap(&self) -> bool {
        !self.traps.is_empty()
    }

    pub fn push_trap(&mut self, items: Vec<(WidgetId, bool)>, initial_focus: Option<WidgetId>) {
        let return_to = self.current;
        self.current = initial_focus
            .filter(|id| items.iter().any(|(item, en)| *item == *id && *en))
            .or_else(|| items.iter().find(|(_, en)| *en).map(|(id, _)| *id));
        self.traps.push(FocusTrap { items, return_to });
    }

    pub fn pop_trap(&mut self) {
        if let Some(trap) = self.traps.pop() {
            self.current = trap.return_to;
        }
    }

    pub fn tab_next(&mut self) -> Option<WidgetId> {
        self.step(true)
    }

    pub fn tab_prev(&mut self) -> Option<WidgetId> {
        self.step(false)
    }

    fn step(&mut self, forward: bool) -> Option<WidgetId> {
        let active_list = self
            .traps
            .last()
            .map(|trap| trap.items.as_slice())
            .unwrap_or(&self.order);
        let enabled: Vec<WidgetId> = active_list
            .iter()
            .filter_map(|(id, en)| en.then_some(*id))
            .collect();
        if enabled.is_empty() {
            return self.current;
        }
        let next = match self
            .current
            .and_then(|cur| enabled.iter().position(|id| *id == cur))
        {
            Some(idx) if forward => enabled[(idx + 1) % enabled.len()],
            Some(idx) => enabled[(idx + enabled.len() - 1) % enabled.len()],
            None => enabled[0],
        };
        self.current = Some(next);
        Some(next)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ControlSize {
    Compact,
    Default,
    Large,
}

impl ControlSize {
    pub const fn height(self) -> i32 {
        match self {
            Self::Compact => Metrics::CONTROL_COMPACT,
            Self::Default => Metrics::CONTROL_DEFAULT,
            Self::Large => Metrics::CONTROL_LARGE,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonVariant {
    Glass,
    GlassOnDark,
    Primary,
    Secondary,
    Danger,
    Warning,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ControlState {
    pub hovered: bool,
    pub pressed: bool,
    pub focused: bool,
    pub disabled: bool,
    pub loading: bool,
    pub hover_t: Option<f32>,
    pub press_t: Option<f32>,
    pub pointer: Option<(i32, i32)>,
}

impl ControlState {
    pub fn effective_hover(&self) -> f32 {
        self.hover_t
            .unwrap_or(if self.hovered { 1.0 } else { 0.0 })
            .clamp(0.0, 1.0)
    }

    pub fn effective_press(&self) -> f32 {
        self.press_t
            .unwrap_or(if self.pressed { 1.0 } else { 0.0 })
            .clamp(0.0, 1.0)
    }
}

pub struct ButtonSpec<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub variant: ButtonVariant,
    pub size: ControlSize,
    pub icon: Option<UiIcon>,
    pub state: ControlState,
    pub spinner_tick: u8,
}

pub fn draw_button(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &ButtonSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) {
    let h = spec.size.height();
    let base_rect = Rect(
        rect.0,
        rect.1 + (rect.3 - h).max(0) / 2,
        rect.2,
        h.min(rect.3),
    );
    let state = spec.state;
    let effective_disabled = state.disabled || state.loading;
    let hover = if effective_disabled {
        0.0
    } else {
        state.effective_hover()
    };
    let press = if effective_disabled {
        0.0
    } else {
        state.effective_press()
    };
    let box_rect = if !effective_disabled && press > 0.01 {
        let grow_x = (press * 4.0).round() as i32;
        let grow_y = (press * 2.0).round() as i32;
        Rect(
            base_rect.0 - grow_x,
            base_rect.1 - grow_y,
            base_rect.2 + 2 * grow_x,
            base_rect.3 + 2 * grow_y,
        )
    } else {
        base_rect
    };
    let radius = box_rect.3 / 2;

    if state.focused && !state.disabled {
        let ring_color = match spec.variant {
            ButtonVariant::Danger => theme.danger,
            ButtonVariant::Warning => theme.warning,
            _ => theme.accent,
        };
        canvas.stroke_rounded(
            Rect(
                box_rect.0 - 3,
                box_rect.1 - 3,
                box_rect.2 + 6,
                box_rect.3 + 6,
            ),
            radius + 3,
            2,
            ring_color,
        );
    }

    let mix_accent = |base: Color| {
        let hovered_col = base.mix(Color(255, 255, 255), 30);
        let pressed_col = base.mix(Color(0, 0, 0), 38);
        mix_color(mix_color(base, hovered_col, hover), pressed_col, press)
    };
    let (tint, base_alpha, blur_px, ink) = match spec.variant {
        ButtonVariant::Primary => (
            mix_accent(theme.accent_fill),
            if effective_disabled { 115 } else { 255 },
            3,
            theme.on_accent,
        ),
        ButtonVariant::Danger => (
            mix_accent(theme.danger_fill),
            if effective_disabled { 115 } else { 255 },
            3,
            theme.on_accent,
        ),
        ButtonVariant::Warning => (
            mix_accent(theme.warning),
            if effective_disabled { 115 } else { 240 },
            3,
            Color(26, 26, 26),
        ),
        ButtonVariant::GlassOnDark => {
            let (base, alpha) = if effective_disabled {
                (Color(150, 165, 185), 42)
            } else {
                let c = mix_color(
                    mix_color(Color(155, 172, 192), Color(185, 200, 220), hover),
                    Color(195, 210, 228),
                    press,
                );
                let a = (74.0 + hover * 26.0 + press * 36.0)
                    .clamp(0.0, 165.0)
                    .round() as u8;
                (c, a)
            };
            let text_col = if effective_disabled {
                Color(200, 208, 220)
            } else {
                Color(255, 255, 255)
            };
            (base, alpha, 3, text_col)
        }
        ButtonVariant::Glass | ButtonVariant::Secondary => {
            let dark = theme.is_dark();
            let (base, alpha) = if effective_disabled {
                if dark {
                    (Color(82, 82, 82), 75)
                } else {
                    (Color(242, 242, 242), 115)
                }
            } else {
                let (rest_c, rest_a) = if dark {
                    (Color(110, 110, 110), 92.0)
                } else {
                    (Color(252, 252, 252), 138.0)
                };
                let (hov_c, hov_a) = if dark {
                    (Color(150, 150, 150), 120.0)
                } else {
                    (Color(238, 238, 238), 204.0)
                };
                let (prs_c, prs_a) = if dark {
                    (Color(162, 162, 162), 145.0)
                } else {
                    (Color(238, 238, 238), 218.0)
                };
                let c = mix_color(mix_color(rest_c, hov_c, hover), prs_c, press);
                let a = lerp(lerp(rest_a, hov_a, hover), prs_a, press).round() as u8;
                (c, a)
            };
            let text_col = if effective_disabled {
                theme.tertiary
            } else {
                theme.text
            };
            (base, alpha, 3, text_col)
        }
    };

    let sheen_intensity = if effective_disabled {
        0
    } else if matches!(spec.variant, ButtonVariant::GlassOnDark) {
        (65.0 + press.clamp(0.0, 1.0) * 115.0)
            .clamp(0.0, 190.0)
            .round() as u8
    } else {
        (95.0 + press.clamp(0.0, 1.0) * 160.0)
            .clamp(0.0, 255.0)
            .round() as u8
    };
    canvas.glass_surface(
        box_rect,
        GlassStyle {
            radius,
            tint,
            alpha: base_alpha,
            blur: blur_px,
            elevated: !effective_disabled,
            reduced_transparency: appearance.reduced_transparency,
            refraction: true,
            pointer: if effective_disabled {
                None
            } else {
                state.pointer
            },
            shadow: if effective_disabled {
                ShadowLevel::None
            } else {
                ShadowLevel::Subtle
            },
            sheen_intensity,
        }
        .with_appearance(appearance),
        theme,
    );

    let font_size = match spec.size {
        ControlSize::Large => Metrics::FONT_BODY,
        _ => Metrics::FONT_SECONDARY,
    };
    let active_icon = if state.loading {
        Some(UiIcon::Spinner(spec.spinner_tick))
    } else {
        spec.icon
    };

    let pad_x = match spec.size {
        ControlSize::Compact => 12,
        ControlSize::Default => 14,
        ControlSize::Large => 16,
    };
    let text_w = canvas.measure_text(spec.label, Face::Interface, font_size);
    if let Some(icon) = active_icon {
        if spec.label.is_empty() {
            canvas.icon(
                Rect(
                    box_rect.0 + (box_rect.2 - Metrics::ICON_SMALL) / 2,
                    box_rect.1 + (box_rect.3 - Metrics::ICON_SMALL) / 2,
                    Metrics::ICON_SMALL,
                    Metrics::ICON_SMALL,
                ),
                icon,
                ink,
            );
        } else {
            let icon_gap = Metrics::SPACE_SM;
            let total = (Metrics::ICON_SMALL + icon_gap + text_w).min(box_rect.2 - 2 * pad_x);
            let start_x = box_rect.0 + (box_rect.2 - total) / 2;
            canvas.icon(
                Rect(
                    start_x,
                    box_rect.1 + (box_rect.3 - Metrics::ICON_SMALL) / 2,
                    Metrics::ICON_SMALL,
                    Metrics::ICON_SMALL,
                ),
                icon,
                ink,
            );
            let text_x = start_x + Metrics::ICON_SMALL + icon_gap;
            let avail = (box_rect.0 + box_rect.2 - pad_x - text_x).max(0);
            canvas.label(
                Rect(text_x, box_rect.1, avail, box_rect.3),
                spec.label,
                font_size,
                ink,
            );
        }
    } else {
        canvas.text_centered(
            box_rect.inset(pad_x, 0),
            spec.label,
            Face::Interface,
            font_size,
            ink,
        );
    }

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Button,
        name: spec.label.to_owned(),
        bounds: box_rect,
        focused: state.focused,
        disabled: effective_disabled,
        checked: None,
        invalid: false,
    });
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TextKeyResult {
    Changed,
    CursorMoved,
    Copy(Option<String>),
    RequestPaste,
    Ignored,
}

#[derive(Clone, Debug)]
pub struct TextInputState {
    text: String,
    cursor: usize,
    anchor: Option<usize>,
    history: Vec<String>,
    pub password: bool,
    pub revealed: bool,
    pub caps_lock_hint: bool,
}

impl TextInputState {
    pub fn new(initial: &str, password: bool) -> Self {
        let text = initial.to_owned();
        let cursor = text.len();
        Self {
            text,
            cursor,
            anchor: None,
            history: Vec::new(),
            password,
            revealed: false,
            caps_lock_hint: false,
        }
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn set_text(&mut self, value: &str) {
        if self.password {
            zeroize_string(&mut self.text);
            self.text.push_str(value);
        } else {
            if self.text == value {
                self.cursor = self.text.len();
                self.anchor = None;
                return;
            }
            self.push_history();
            self.text = value.to_owned();
        }
        self.cursor = self.text.len();
        self.anchor = None;
    }

    pub fn clear_secret(&mut self) {
        zeroize_string(&mut self.text);
        for entry in &mut self.history {
            zeroize_string(entry);
        }
        self.history.clear();
        self.cursor = 0;
        self.anchor = None;
        self.revealed = false;
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }

    pub fn selection_range(&self) -> Option<(usize, usize)> {
        let anchor = self.anchor?;
        if anchor == self.cursor {
            None
        } else if anchor < self.cursor {
            Some((anchor, self.cursor))
        } else {
            Some((self.cursor, anchor))
        }
    }

    pub fn selected_text(&self) -> Option<String> {
        let (start, end) = self.selection_range()?;
        Some(self.text[start..end].to_owned())
    }

    pub fn copy_text(&self) -> Option<String> {
        if self.password && !self.revealed {
            return None;
        }
        self.selected_text()
    }

    pub fn toggle_reveal(&mut self) {
        if self.password {
            self.revealed = !self.revealed;
        }
    }

    pub fn on_blur(&mut self) {
        if self.password {
            self.revealed = false;
        }
        self.anchor = None;
    }

    pub fn select_all(&mut self) {
        if self.text.is_empty() {
            self.anchor = None;
            self.cursor = 0;
        } else {
            self.anchor = Some(0);
            self.cursor = self.text.len();
        }
    }

    pub fn insert_str(&mut self, incoming: &str) {
        let filtered: String = incoming
            .chars()
            .filter(|ch| !matches!(ch, '\n' | '\r' | '\0'))
            .collect();
        if filtered.is_empty() {
            return;
        }
        self.push_history();
        self.delete_selection_inner();
        self.text.insert_str(self.cursor, &filtered);
        self.cursor += filtered.len();
    }

    pub fn paste(&mut self, incoming: &str) {
        self.insert_str(incoming);
    }

    pub fn backspace(&mut self) {
        if self.selection_range().is_some() {
            self.push_history();
            self.delete_selection_inner();
            return;
        }
        if self.cursor == 0 {
            return;
        }
        self.push_history();
        let prev = prev_char_boundary(&self.text, self.cursor);
        self.text.replace_range(prev..self.cursor, "");
        self.cursor = prev;
    }

    pub fn delete(&mut self) {
        if self.selection_range().is_some() {
            self.push_history();
            self.delete_selection_inner();
            return;
        }
        if self.cursor >= self.text.len() {
            return;
        }
        self.push_history();
        let next = next_char_boundary(&self.text, self.cursor);
        self.text.replace_range(self.cursor..next, "");
    }

    pub fn undo(&mut self) -> bool {
        if self.password {
            return false;
        }
        let Some(previous) = self.history.pop() else {
            return false;
        };
        self.text = previous;
        self.cursor = self.text.len();
        self.anchor = None;
        true
    }

    pub fn move_left(&mut self, select: bool) {
        self.update_anchor(select);
        if !select && let Some((start, _)) = self.selection_range() {
            self.cursor = start;
            self.anchor = None;
            return;
        }
        self.cursor = prev_char_boundary(&self.text, self.cursor);
        if !select {
            self.anchor = None;
        }
    }

    pub fn move_right(&mut self, select: bool) {
        self.update_anchor(select);
        if !select && let Some((_, end)) = self.selection_range() {
            self.cursor = end;
            self.anchor = None;
            return;
        }
        self.cursor = next_char_boundary(&self.text, self.cursor);
        if !select {
            self.anchor = None;
        }
    }

    pub fn move_home(&mut self, select: bool) {
        self.update_anchor(select);
        self.cursor = 0;
        if !select {
            self.anchor = None;
        }
    }

    pub fn move_end(&mut self, select: bool) {
        self.update_anchor(select);
        self.cursor = self.text.len();
        if !select {
            self.anchor = None;
        }
    }

    pub fn handle_key(&mut self, event: &KeyEvent, mods: Modifiers) -> TextKeyResult {
        self.caps_lock_hint = mods.caps_lock;
        if mods.ctrl {
            match event.keysym {
                Keysym::a | Keysym::A => {
                    self.select_all();
                    return TextKeyResult::CursorMoved;
                }
                Keysym::c | Keysym::C => {
                    return TextKeyResult::Copy(self.copy_text());
                }
                Keysym::v | Keysym::V => {
                    return TextKeyResult::RequestPaste;
                }
                Keysym::z | Keysym::Z => {
                    return if self.undo() {
                        TextKeyResult::Changed
                    } else {
                        TextKeyResult::Ignored
                    };
                }
                _ => return TextKeyResult::Ignored,
            }
        }
        if mods.alt || mods.logo {
            return TextKeyResult::Ignored;
        }

        match event.keysym {
            Keysym::BackSpace => {
                let before = self.text.clone();
                self.backspace();
                if self.text != before {
                    TextKeyResult::Changed
                } else {
                    TextKeyResult::Ignored
                }
            }
            Keysym::Delete => {
                let before = self.text.clone();
                self.delete();
                if self.text != before {
                    TextKeyResult::Changed
                } else {
                    TextKeyResult::Ignored
                }
            }
            Keysym::Left => {
                self.move_left(mods.shift);
                TextKeyResult::CursorMoved
            }
            Keysym::Right => {
                self.move_right(mods.shift);
                TextKeyResult::CursorMoved
            }
            Keysym::Home => {
                self.move_home(mods.shift);
                TextKeyResult::CursorMoved
            }
            Keysym::End => {
                self.move_end(mods.shift);
                TextKeyResult::CursorMoved
            }
            _ => {
                if let Some(utf8) = &event.utf8
                    && !utf8.is_empty()
                    && !utf8.chars().all(char::is_control)
                {
                    self.insert_str(utf8);
                    TextKeyResult::Changed
                } else {
                    TextKeyResult::Ignored
                }
            }
        }
    }

    fn update_anchor(&mut self, select: bool) {
        if select && self.anchor.is_none() {
            self.anchor = Some(self.cursor);
        }
    }

    fn delete_selection_inner(&mut self) {
        if let Some((start, end)) = self.selection_range() {
            self.text.replace_range(start..end, "");
            self.cursor = start;
            self.anchor = None;
        }
    }

    fn push_history(&mut self) {
        if self.password {
            return;
        }
        if self.history.len() >= 32 {
            self.history.remove(0);
        }
        self.history.push(self.text.clone());
    }
}

impl Drop for TextInputState {
    fn drop(&mut self) {
        if self.password {
            zeroize_string(&mut self.text);
            for entry in &mut self.history {
                zeroize_string(entry);
            }
        }
    }
}

fn zeroize_string(s: &mut String) {
    // SAFETY: writing 0x00 bytes preserves valid UTF-8 and `clear()` sets len to 0 immediately.
    unsafe {
        for byte in s.as_bytes_mut() {
            std::ptr::write_volatile(byte, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    s.clear();
}

fn prev_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    if i == 0 {
        return 0;
    }
    i -= 1;
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

fn next_char_boundary(s: &str, idx: usize) -> usize {
    let mut i = idx.min(s.len());
    if i >= s.len() {
        return s.len();
    }
    i += 1;
    while i < s.len() && !s.is_char_boundary(i) {
        i += 1;
    }
    i
}

pub struct TextFieldSpec<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub placeholder: &'a str,
    pub error: Option<&'a str>,
    pub size: ControlSize,
    pub focused: bool,
    pub disabled: bool,
    pub reveal_hovered: bool,
}

/// Draws a full-pill glass text or password field with reserved error line below.
pub fn draw_text_field(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    state: &TextInputState,
    spec: &TextFieldSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> Option<Rect> {
    let label_h = if spec.label.is_empty() { 0 } else { 20 };
    let field_h = spec.size.height();
    let (field_rect, err_rect) = if label_h > 0 {
        let (label_rect, rest) = rect.split_top(label_h, Metrics::SPACE_XS);
        canvas.label(label_rect, spec.label, Metrics::FONT_SECONDARY, theme.text);
        rest.split_top(field_h, Metrics::SPACE_XS)
    } else {
        rect.split_top(field_h, Metrics::SPACE_XS)
    };
    let radius = field_rect.3 / 2;
    let has_error = spec.error.is_some();

    if spec.focused && !spec.disabled {
        let ring = if has_error {
            theme.danger
        } else {
            theme.accent
        };
        canvas.stroke_rounded(
            Rect(
                field_rect.0 - 3,
                field_rect.1 - 3,
                field_rect.2 + 6,
                field_rect.3 + 6,
            ),
            radius + 3,
            2,
            ring,
        );
    }

    let (tint, alpha) = if spec.disabled {
        if theme.is_dark() {
            (Color(66, 66, 66), 90)
        } else {
            (Color(236, 236, 236), 130)
        }
    } else if theme.is_dark() {
        (Color(92, 92, 92), 115)
    } else {
        (Color(255, 255, 255), 185)
    };
    canvas.glass_surface(
        field_rect,
        GlassStyle {
            radius,
            tint,
            alpha,
            blur: 3,
            elevated: false,
            reduced_transparency: appearance.reduced_transparency,
            refraction: true,
            pointer: None,
            shadow: ShadowLevel::None,
            sheen_intensity: 0,
        }
        .with_appearance(appearance),
        theme,
    );
    if has_error {
        canvas.stroke_rounded(field_rect, radius, 1, theme.danger);
    }

    let mut toggle_rect = None;
    let right_reserved = if state.password {
        let btn_size = (field_rect.3 - 8).clamp(24, 32);
        let tr = Rect(
            field_rect.0 + field_rect.2 - btn_size - 4,
            field_rect.1 + (field_rect.3 - btn_size) / 2,
            btn_size,
            btn_size,
        );
        if spec.reveal_hovered {
            canvas.rounded_aa(
                tr,
                btn_size / 2,
                if theme.is_dark() {
                    Color(255, 255, 255)
                } else {
                    Color(0, 0, 0)
                },
                24,
            );
        }
        canvas.icon(
            tr,
            if state.revealed {
                UiIcon::EyeOff
            } else {
                UiIcon::Eye
            },
            theme.secondary,
        );
        toggle_rect = Some(tr);
        btn_size + 8
    } else {
        0
    };

    let pad_x = 16;
    let inner = Rect(
        field_rect.0 + pad_x,
        field_rect.1,
        (field_rect.2 - pad_x * 2 - right_reserved).max(0),
        field_rect.3,
    );

    if state.text.is_empty() {
        canvas.label(inner, spec.placeholder, Metrics::FONT_BODY, theme.tertiary);
        if spec.focused && !spec.disabled {
            canvas.fill(
                Rect(inner.0, inner.1 + 9, 2, (inner.3 - 18).max(8)),
                theme.accent,
            );
        }
    } else {
        let display_text = if state.password && !state.revealed {
            "•".repeat(state.text.chars().count())
        } else {
            state.text.clone()
        };

        if let Some((sel_start, sel_end)) = state.selection_range()
            && spec.focused
        {
            let before_str =
                slice_display(&state.text, 0, sel_start, state.password && !state.revealed);
            let sel_str = slice_display(
                &state.text,
                sel_start,
                sel_end,
                state.password && !state.revealed,
            );
            let x0 =
                inner.0 + canvas.measure_text(&before_str, Face::Interface, Metrics::FONT_BODY);
            let w = canvas
                .measure_text(&sel_str, Face::Interface, Metrics::FONT_BODY)
                .max(4);
            canvas.rounded_aa(
                Rect(x0, inner.1 + 6, w.min(inner.0 + inner.2 - x0), inner.3 - 12),
                4,
                theme.accent,
                75,
            );
        }

        let ink = if spec.disabled {
            theme.secondary
        } else {
            theme.text
        };
        canvas.label(inner, &display_text, Metrics::FONT_BODY, ink);

        if spec.focused && !spec.disabled {
            let prefix = slice_display(
                &state.text,
                0,
                state.cursor,
                state.password && !state.revealed,
            );
            let caret_x = (inner.0
                + canvas.measure_text(&prefix, Face::Interface, Metrics::FONT_BODY))
            .min(inner.0 + inner.2 - 2);
            canvas.fill(
                Rect(caret_x, inner.1 + 9, 2, (inner.3 - 18).max(8)),
                theme.accent,
            );
        }
    }

    if let Some(error) = spec.error {
        let icon_r = Rect(err_rect.0 + 4, err_rect.1 + 1, 16, 16);
        canvas.icon(icon_r, UiIcon::Error, theme.danger);
        canvas.label(
            Rect(err_rect.0 + 24, err_rect.1, (err_rect.2 - 24).max(0), 18),
            error,
            Metrics::FONT_CAPTION,
            theme.danger,
        );
    }

    a11y.push(A11yNode {
        id: spec.id,
        role: if state.password {
            Role::PasswordInput
        } else {
            Role::TextInput
        },
        name: if spec.label.is_empty() {
            spec.placeholder.to_owned()
        } else {
            spec.label.to_owned()
        },
        bounds: field_rect,
        focused: spec.focused,
        disabled: spec.disabled,
        checked: None,
        invalid: has_error,
    });

    toggle_rect
}

pub struct SearchFieldSpec<'a> {
    pub id: WidgetId,
    pub placeholder: &'a str,
    pub keycap: Option<&'a str>,
    pub size: ControlSize,
    pub focused: bool,
}

pub fn draw_search_field(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    state: &TextInputState,
    spec: &SearchFieldSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) {
    let h = spec.size.height();
    let box_rect = Rect(
        rect.0,
        rect.1 + (rect.3 - h).max(0) / 2,
        rect.2,
        h.min(rect.3),
    );
    let radius = box_rect.3 / 2;

    if spec.focused {
        canvas.stroke_rounded(
            Rect(
                box_rect.0 - 3,
                box_rect.1 - 3,
                box_rect.2 + 6,
                box_rect.3 + 6,
            ),
            radius + 3,
            2,
            theme.accent,
        );
    }

    let (tint, alpha) = if theme.is_dark() {
        (theme.panel.mix(theme.highlight, 74), 160)
    } else {
        (Color(255, 255, 255), 185)
    };
    canvas.glass_surface(
        box_rect,
        GlassStyle {
            radius,
            tint,
            alpha,
            blur: 3,
            elevated: false,
            reduced_transparency: appearance.reduced_transparency,
            refraction: true,
            pointer: None,
            shadow: ShadowLevel::None,
            sheen_intensity: 0,
        }
        .with_appearance(appearance),
        theme,
    );

    canvas.icon(
        Rect(box_rect.0 + 12, box_rect.1 + (box_rect.3 - 16) / 2, 16, 16),
        UiIcon::Search,
        theme.secondary,
    );

    let keycap_w = if state.text.is_empty() && spec.keycap.is_some() {
        28
    } else {
        0
    };
    if state.text.is_empty()
        && let Some(key) = spec.keycap
    {
        let kb = Rect(
            box_rect.0 + box_rect.2 - 26,
            box_rect.1 + (box_rect.3 - 20) / 2,
            20,
            20,
        );
        canvas.rounded_aa(
            kb,
            6,
            if theme.is_dark() {
                Color(255, 255, 255)
            } else {
                Color(0, 0, 0)
            },
            28,
        );
        canvas.text_centered(kb, key, Face::Mono, Metrics::FONT_CAPTION, theme.secondary);
    }

    let inner = Rect(
        box_rect.0 + 34,
        box_rect.1,
        (box_rect.2 - 44 - keycap_w).max(0),
        box_rect.3,
    );
    let font_size = match spec.size {
        ControlSize::Large => Metrics::FONT_BODY,
        _ => Metrics::FONT_SECONDARY,
    };
    if state.text.is_empty() {
        canvas.label(inner, spec.placeholder, font_size, theme.tertiary);
    } else {
        canvas.label(inner, &state.text, font_size, theme.text);
    }

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::SearchInput,
        name: spec.placeholder.to_owned(),
        bounds: box_rect,
        focused: spec.focused,
        disabled: false,
        checked: None,
        invalid: false,
    });
}

fn slice_display(text: &str, byte_start: usize, byte_end: usize, masked: bool) -> String {
    let slice = &text[byte_start.min(text.len())..byte_end.min(text.len())];
    if masked {
        "•".repeat(slice.chars().count())
    } else {
        slice.to_owned()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub id: u32,
    pub label: String,
    pub shortcut: Option<String>,
    pub icon: Option<UiIcon>,
    pub checked: bool,
    pub disabled: bool,
    pub separator_before: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MenuPlacement {
    #[default]
    Auto,
    Above,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug)]
struct MenuMetrics {
    min_width: i32,
    row_height: i32,
    padding: i32,
    edge_margin: i32,
}

const BUTTON_MENU: MenuMetrics = MenuMetrics {
    min_width: 216,
    row_height: 32,
    padding: 6,
    edge_margin: 6,
};
const COMPACT_MENU: MenuMetrics = MenuMetrics {
    min_width: 192,
    row_height: 26,
    padding: 5,
    edge_margin: 8,
};
const MENU_SEPARATOR_HEIGHT: i32 = 9;

#[derive(Debug)]
pub struct MenuState {
    pub open: bool,
    pub anchor: Rect,
    pub items: Vec<MenuItem>,
    pub highlighted: Option<usize>,
    pub pointer: Option<(i32, i32)>,
    placement: MenuPlacement,
    metrics: MenuMetrics,
    open_anim: AnimatedValue,
}

impl Default for MenuState {
    fn default() -> Self {
        Self {
            open: false,
            anchor: Rect::default(),
            items: Vec::new(),
            highlighted: None,
            pointer: None,
            placement: MenuPlacement::Auto,
            metrics: BUTTON_MENU,
            open_anim: AnimatedValue::new(0.0),
        }
    }
}

impl MenuState {
    pub fn open_at(&mut self, anchor: Rect, items: Vec<MenuItem>) {
        self.open_inner(anchor, items, MenuPlacement::Auto, BUTTON_MENU);
    }

    pub fn open_at_settled(&mut self, anchor: Rect, items: Vec<MenuItem>) {
        self.open_at(anchor, items);
    }

    pub fn open_context_at(
        &mut self,
        anchor: Rect,
        items: Vec<MenuItem>,
        placement: MenuPlacement,
        _reduced_motion: bool,
    ) {
        self.open_inner(anchor, items, placement, COMPACT_MENU);
    }

    fn open_inner(
        &mut self,
        anchor: Rect,
        items: Vec<MenuItem>,
        placement: MenuPlacement,
        metrics: MenuMetrics,
    ) {
        // Never pre-highlight an item on mouse open; keyboard Up/Down picks the first/last enabled item.
        self.highlighted = None;
        self.anchor = anchor;
        self.placement = placement;
        self.metrics = metrics;
        self.items = items;
        self.open = true;
        // All menus open instantaneously with no slide/scale/fade delay.
        self.open_anim.snap(1.0);
    }

    pub fn close(&mut self) {
        self.close_with_motion(true);
    }

    pub fn close_with_motion(&mut self, _reduced_motion: bool) {
        self.open = false;
        self.highlighted = None;
        self.open_anim.snap(0.0);
    }

    pub fn is_visible(&self) -> bool {
        self.open || self.open_anim.value() > 0.005
    }

    pub fn is_animating(&self) -> bool {
        self.open_anim.is_active()
    }

    pub fn set_highlighted(&mut self, idx: Option<usize>, _reduced_motion: bool) {
        self.highlighted = idx.filter(|&i| self.items.get(i).is_some_and(|item| !item.disabled));
    }

    pub fn tick(&mut self, dt: f32, reduced_motion: bool) -> bool {
        if reduced_motion {
            self.open_anim.snap(if self.open { 1.0 } else { 0.0 });
            return false;
        }
        self.open_anim.advance(dt)
    }

    pub fn set_anim_preview(&mut self, open_p: f32, _highlight_y_px: f32) {
        self.open = open_p > 0.0;
        self.open_anim.snap(open_p);
    }

    pub fn move_down(&mut self) {
        self.move_step(true);
    }

    pub fn move_up(&mut self) {
        self.move_step(false);
    }

    pub fn selected_item(&self) -> Option<&MenuItem> {
        let idx = self.highlighted?;
        self.items.get(idx).filter(|item| !item.disabled)
    }

    fn move_step(&mut self, forward: bool) {
        let enabled: Vec<usize> = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(idx, item)| (!item.disabled).then_some(idx))
            .collect();
        if enabled.is_empty() {
            self.highlighted = None;
            return;
        }
        let next = match self
            .highlighted
            .and_then(|cur| enabled.iter().position(|idx| *idx == cur))
        {
            Some(pos) if forward => Some(enabled[(pos + 1) % enabled.len()]),
            Some(pos) => Some(enabled[(pos + enabled.len() - 1) % enabled.len()]),
            None if forward => Some(enabled[0]),
            None => enabled.last().copied(),
        };
        self.set_highlighted(next, false);
    }
}

pub struct SelectSpec<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub value: &'a str,
    pub size: ControlSize,
    pub state: ControlState,
    pub open: bool,
}

pub fn draw_select(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &SelectSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> Rect {
    let (label_rect, rest) = rect.split_top(20, Metrics::SPACE_XS);
    canvas.label(label_rect, spec.label, Metrics::FONT_SECONDARY, theme.text);

    let h = spec.size.height();
    let box_rect = Rect(rest.0, rest.1, rest.2, h.min(rest.3));
    let radius = box_rect.3 / 2;
    let state = spec.state;

    if state.focused && !state.disabled {
        canvas.stroke_rounded(
            Rect(
                box_rect.0 - 3,
                box_rect.1 - 3,
                box_rect.2 + 6,
                box_rect.3 + 6,
            ),
            radius + 3,
            2,
            theme.accent,
        );
    }

    let active = if spec.open {
        1.0
    } else {
        state.effective_hover()
    };
    let (tint, alpha) = if theme.is_dark() {
        (
            mix_color(Color(86, 86, 86), Color(110, 110, 110), active),
            lerp(125.0, 160.0, active).round() as u8,
        )
    } else {
        (
            mix_color(Color(252, 252, 252), Color(255, 255, 255), active),
            lerp(185.0, 215.0, active).round() as u8,
        )
    };

    canvas.glass_surface(
        box_rect,
        GlassStyle {
            radius,
            tint,
            alpha,
            blur: 3,
            elevated: true,
            reduced_transparency: appearance.reduced_transparency,
            refraction: true,
            pointer: state.pointer,
            shadow: ShadowLevel::Subtle,
            sheen_intensity: 95,
        }
        .with_appearance(appearance),
        theme,
    );

    let ink = if state.disabled {
        theme.tertiary
    } else {
        theme.text
    };
    canvas.label(
        Rect(
            box_rect.0 + 16,
            box_rect.1,
            (box_rect.2 - 44).max(0),
            box_rect.3,
        ),
        spec.value,
        Metrics::FONT_BODY,
        ink,
    );
    canvas.icon(
        Rect(
            box_rect.0 + box_rect.2 - 28,
            box_rect.1 + (box_rect.3 - 16) / 2,
            16,
            16,
        ),
        UiIcon::ChevronsUpDown,
        theme.secondary,
    );

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Select,
        name: format!("{}: {}", spec.label, spec.value),
        bounds: box_rect,
        focused: state.focused,
        disabled: state.disabled,
        checked: None,
        invalid: false,
    });
    box_rect
}

pub fn menu_bounds(canvas: &Canvas<'_>, anchor: Rect, items: &[MenuItem]) -> Rect {
    placed_menu_bounds(canvas, anchor, items, MenuPlacement::Auto, BUTTON_MENU)
}

fn placed_menu_bounds(
    canvas: &Canvas<'_>,
    anchor: Rect,
    items: &[MenuItem],
    placement: MenuPlacement,
    metrics: MenuMetrics,
) -> Rect {
    let (win_w, win_h) = canvas.logical_size();
    let has_gutter = items.iter().any(|item| item.checked || item.icon.is_some());
    let extra_w = if has_gutter { 38 } else { 20 } + metrics.padding * 2;
    let max_label = items
        .iter()
        .map(|item| {
            let label_w =
                canvas.measure_text(&item.label, Face::Interface, Metrics::FONT_SECONDARY);
            let shortcut_w = item.shortcut.as_deref().map_or(0, |s| {
                canvas.measure_text(s, Face::Interface, Metrics::FONT_CAPTION) + 28
            });
            label_w + shortcut_w + extra_w
        })
        .max()
        .unwrap_or(metrics.min_width);
    let margin = metrics.edge_margin;
    let width = max_label
        .max(metrics.min_width)
        .max(anchor.2)
        .min((win_w - 2 * margin).max(1));
    let sep_count = items.iter().filter(|i| i.separator_before).count() as i32;
    let height = 2 * metrics.padding
        + (items.len() as i32) * metrics.row_height
        + sep_count * MENU_SEPARATOR_HEIGHT;

    if placement != MenuPlacement::Auto {
        let (x, y) = match placement {
            MenuPlacement::Above => (anchor.0 + (anchor.2 - width) / 2, anchor.1 - height - 4),
            MenuPlacement::Left => (anchor.0 - width - 4, anchor.1 + (anchor.3 - height) / 2),
            _ => (anchor.0 + anchor.2 + 4, anchor.1 + (anchor.3 - height) / 2),
        };
        return Rect(
            x.clamp(margin, (win_w - width - margin).max(margin)),
            y.clamp(margin, (win_h - height - margin).max(margin)),
            width,
            height.min((win_h - margin * 2).max(1)),
        );
    }

    let x = anchor.0.clamp(margin, (win_w - width - margin).max(margin));
    let below_y = anchor.1 + anchor.3 + 4;
    let y = if below_y + height <= win_h - margin {
        below_y
    } else if anchor.1 - 4 - height >= margin {
        anchor.1 - 4 - height
    } else {
        (win_h - height - margin).max(margin)
    };
    Rect(x, y, width, height.min((win_h - margin * 2).max(1)))
}

pub fn draw_menu(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    base_id: WidgetId,
    state: &MenuState,
    theme: Theme,
    appearance: Appearance,
) -> Option<(Rect, Vec<Rect>)> {
    let style = GlassStyle {
        blur: appearance.effective_glass_blur(14),
        refraction: true,
        ..popover_style(Metrics::RADIUS_MENU, state.pointer, theme, appearance)
    };
    draw_menu_with_style(
        canvas,
        a11y,
        base_id,
        state,
        theme,
        style,
        state.metrics,
        None,
    )
}

pub fn draw_panel_menu(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    base_id: WidgetId,
    state: &MenuState,
    theme: Theme,
    appearance: Appearance,
) -> Option<(Rect, Vec<Rect>)> {
    draw_panel_menu_with_glass(canvas, a11y, base_id, state, theme, appearance, false)
}

pub fn draw_panel_menu_with_glass(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    base_id: WidgetId,
    state: &MenuState,
    theme: Theme,
    appearance: Appearance,
    compositor_glass: bool,
) -> Option<(Rect, Vec<Rect>)> {
    let style = popover_style(14, state.pointer, theme, appearance);
    draw_menu_with_style(
        canvas,
        a11y,
        base_id,
        state,
        theme,
        style,
        COMPACT_MENU,
        Some((appearance, compositor_glass)),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockMenuArrowEdge {
    Bottom,
    Left,
    Right,
}

impl DockMenuArrowEdge {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Bottom => "bottom",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DockMenuArrow {
    pub edge: DockMenuArrowEdge,
    /// Offset along the arrow edge relative to the menu body origin (logical px).
    pub pos: i32,
    pub width: u16,
    pub length: u16,
}

#[derive(Clone, Debug)]
pub struct DockMenuLayout {
    pub bounds: Rect,
    pub radius: i32,
    pub arrow: Option<DockMenuArrow>,
    pub rows: Vec<Rect>,
}

/// Renders a Dock context menu bubble pointing at the anchored Dock icon.
pub fn draw_dock_menu(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    base_id: WidgetId,
    state: &MenuState,
    theme: Theme,
    appearance: Appearance,
) -> Option<(Rect, Vec<Rect>)> {
    draw_dock_menu_with_glass(canvas, a11y, base_id, state, theme, appearance, false)
        .map(|layout| (layout.bounds, layout.rows))
}

/// Renders a Dock context menu bubble and returns full bubble/arrow metadata
/// for live compositor popup glass synchronization.
pub fn draw_dock_menu_with_glass(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    base_id: WidgetId,
    state: &MenuState,
    theme: Theme,
    appearance: Appearance,
    compositor_glass: bool,
) -> Option<DockMenuLayout> {
    const ROW_HEIGHT: i32 = COMPACT_MENU.row_height;
    const SEPARATOR_HEIGHT: i32 = 12;
    const MINIMUM_ROW_WIDTH: i32 = 158;
    const CONTENT_MARGIN: i32 = 5;
    const ROW_PADDING: i32 = 8;
    const LABEL_PADDING: i32 = 4;
    const CHECK_SIZE: i32 = 12;
    const CHECK_SPACING: i32 = 7;
    const SHORTCUT_SPACING: i32 = 26;
    const SCREEN_MARGIN: i32 = 6;
    const SMALL_SPACING: i32 = 6;
    const LARGE_SPACING: i32 = 12;
    const MENU_RADIUS: i32 = 13;
    const ROW_RADIUS: i32 = MENU_RADIUS - CONTENT_MARGIN;

    if !state.is_visible() || state.items.is_empty() {
        return None;
    }
    let p = state.open_anim.value().clamp(0.0, 1.0);
    if p <= 0.005 {
        return None;
    }
    let (win_w, win_h) = canvas.logical_size();
    let has_check = state.items.iter().any(|item| item.checked);
    let has_icon = state.items.iter().any(|item| item.icon.is_some());
    let lead_pad = if has_check {
        CHECK_SIZE + CHECK_SPACING
    } else {
        LABEL_PADDING
    };
    let icon_pad = if has_icon { 16 + 10 } else { 0 };
    let max_row_w = state
        .items
        .iter()
        .map(|item| {
            let label_w =
                canvas.measure_text(&item.label, Face::Interface, Metrics::FONT_SECONDARY);
            let shortcut_w = item.shortcut.as_deref().map_or(0, |s| {
                canvas.measure_text(s, Face::Interface, Metrics::FONT_CAPTION) + SHORTCUT_SPACING
            });
            (lead_pad + icon_pad + label_w + shortcut_w + ROW_PADDING * 2).max(MINIMUM_ROW_WIDTH)
        })
        .max()
        .unwrap_or(MINIMUM_ROW_WIDTH);
    let min_edge = bubble_minimum_edge_length(
        MENU_RADIUS as f32,
        DOCK_MENU_TIP_WIDTH as f32,
        DOCK_MENU_TIP_HEIGHT as f32,
        true,
    );
    let width = (max_row_w + CONTENT_MARGIN * 2)
        .max(min_edge.ceil() as i32)
        .min((win_w - SCREEN_MARGIN * 2).max(120));
    let sep_count = state.items.iter().filter(|i| i.separator_before).count() as i32;
    let height =
        CONTENT_MARGIN * 2 + (state.items.len() as i32) * ROW_HEIGHT + sep_count * SEPARATOR_HEIGHT;
    let anchor = state.anchor;
    let centre_x = anchor.0 + anchor.2 / 2;
    let centre_y = anchor.1 + anchor.3 / 2;
    let (raw_x, raw_y) = match state.placement {
        MenuPlacement::Left => (
            anchor.0 - width - SMALL_SPACING - DOCK_MENU_TIP_HEIGHT,
            centre_y - height / 2,
        ),
        MenuPlacement::Right => (
            anchor.0 + anchor.2 + SMALL_SPACING + DOCK_MENU_TIP_HEIGHT,
            centre_y - height / 2,
        ),
        _ => (
            centre_x - width / 2,
            anchor.1 - height - SMALL_SPACING - DOCK_MENU_TIP_HEIGHT,
        ),
    };
    let clamped_h = height.min((win_h - SCREEN_MARGIN * 2).max(40));
    let bounds = Rect(
        raw_x.clamp(
            SCREEN_MARGIN,
            (win_w - width - SCREEN_MARGIN).max(SCREEN_MARGIN),
        ),
        raw_y.clamp(
            SCREEN_MARGIN,
            (win_h - clamped_h - SCREEN_MARGIN).max(SCREEN_MARGIN),
        ),
        width,
        clamped_h,
    );

    let arrow_m = bubble_arrow_metrics(DOCK_MENU_TIP_WIDTH as f32, DOCK_MENU_TIP_HEIGHT as f32);
    let (tip, arrow) = match state.placement {
        MenuPlacement::Left => {
            let edge_len = bounds.3 as f32;
            let reserved = ((MENU_RADIUS as f32 * 1.5).min(edge_len * 0.5)
                + arrow_m.footprint
                + BUBBLE_CORNER_CLEARANCE)
                .ceil() as i32;
            if bounds.3 >= reserved * 2 {
                let pos = (centre_y - bounds.1).clamp(reserved, bounds.3 - reserved);
                (
                    Some(DockCalloutTip::Right(bounds.1 + pos)),
                    Some(DockMenuArrow {
                        edge: DockMenuArrowEdge::Right,
                        pos,
                        width: DOCK_MENU_TIP_WIDTH as u16,
                        length: DOCK_MENU_TIP_HEIGHT as u16,
                    }),
                )
            } else {
                (None, None)
            }
        }
        MenuPlacement::Right => {
            let edge_len = bounds.3 as f32;
            let reserved = ((MENU_RADIUS as f32 * 1.5).min(edge_len * 0.5)
                + arrow_m.footprint
                + BUBBLE_CORNER_CLEARANCE)
                .ceil() as i32;
            if bounds.3 >= reserved * 2 {
                let pos = (centre_y - bounds.1).clamp(reserved, bounds.3 - reserved);
                (
                    Some(DockCalloutTip::Left(bounds.1 + pos)),
                    Some(DockMenuArrow {
                        edge: DockMenuArrowEdge::Left,
                        pos,
                        width: DOCK_MENU_TIP_WIDTH as u16,
                        length: DOCK_MENU_TIP_HEIGHT as u16,
                    }),
                )
            } else {
                (None, None)
            }
        }
        _ => {
            let edge_len = bounds.2 as f32;
            let reserved = ((MENU_RADIUS as f32 * 1.5).min(edge_len * 0.5)
                + arrow_m.footprint
                + BUBBLE_CORNER_CLEARANCE)
                .ceil() as i32;
            if bounds.2 >= reserved * 2 {
                let pos = (centre_x - bounds.0).clamp(reserved, bounds.2 - reserved);
                (
                    Some(DockCalloutTip::Bottom(bounds.0 + pos)),
                    Some(DockMenuArrow {
                        edge: DockMenuArrowEdge::Bottom,
                        pos,
                        width: DOCK_MENU_TIP_WIDTH as u16,
                        length: DOCK_MENU_TIP_HEIGHT as u16,
                    }),
                )
            } else {
                (None, None)
            }
        }
    };

    canvas.dock_glass_surface(
        bounds,
        MENU_RADIUS,
        tip,
        DockGlassSurface::Menu,
        None,
        appearance,
        compositor_glass,
    );

    let content_p = p * p.sqrt();
    let content_a = (content_p * 255.0).round() as u8;
    let (sep_col, base_sa) = theme.separator_tint();
    let mut row_rects = Vec::with_capacity(state.items.len());
    canvas.with_clip(bounds.inset(0, 2), |canvas| {
        let mut y = bounds.1 + CONTENT_MARGIN;
        let row_w = (bounds.2 - CONTENT_MARGIN * 2).max(0);
        for (idx, item) in state.items.iter().enumerate() {
            if item.separator_before {
                let sa = (f32::from(base_sa) * content_p).round() as u8;
                if sa > 0 {
                    canvas.alpha_fill(
                        Rect(
                            bounds.0 + CONTENT_MARGIN + LARGE_SPACING,
                            y + SEPARATOR_HEIGHT / 2,
                            (row_w - LARGE_SPACING * 2).max(0),
                            1,
                        ),
                        sep_col,
                        sa,
                    );
                }
                y += SEPARATOR_HEIGHT;
            }
            let row = Rect(bounds.0 + CONTENT_MARGIN, y, row_w, ROW_HEIGHT);
            let highlighted = state.highlighted == Some(idx) && !item.disabled;
            if highlighted {
                let ha = (255.0 * content_p).round() as u8;
                if ha > 0 {
                    canvas.rounded_aa(row, ROW_RADIUS, theme.accent_fill, ha);
                }
            }
            if content_a > 0 {
                let ink = if item.disabled {
                    theme.tertiary
                } else if highlighted {
                    theme.on_accent
                } else {
                    theme.text
                };
                if item.checked {
                    canvas.icon(
                        Rect(
                            row.0 + ROW_PADDING,
                            row.1 + (ROW_HEIGHT - CHECK_SIZE) / 2,
                            CHECK_SIZE,
                            CHECK_SIZE,
                        ),
                        UiIcon::Check,
                        ink,
                    );
                }
                if let Some(icon) = item.icon {
                    canvas.icon(
                        Rect(
                            row.0 + ROW_PADDING + lead_pad,
                            row.1 + (ROW_HEIGHT - 16) / 2,
                            16,
                            16,
                        ),
                        icon,
                        ink,
                    );
                }
                let shortcut_w = item.shortcut.as_deref().map_or(0, |s| {
                    canvas.measure_text(s, Face::Interface, Metrics::FONT_CAPTION)
                        + SHORTCUT_SPACING
                });
                let text_x = row.0 + ROW_PADDING + lead_pad + icon_pad;
                let text_right = row.0 + row.2 - ROW_PADDING - shortcut_w;
                canvas.label_alpha(
                    Rect(text_x, row.1, (text_right - text_x).max(0), row.3),
                    &item.label,
                    Metrics::FONT_SECONDARY,
                    ink,
                    content_a,
                );
                if let Some(shortcut) = &item.shortcut {
                    let shortcut_ink = if highlighted {
                        theme.on_accent
                    } else {
                        theme.secondary
                    };
                    let sw = canvas.measure_text(shortcut, Face::Interface, Metrics::FONT_CAPTION);
                    canvas.label_alpha(
                        Rect(row.0 + row.2 - ROW_PADDING - sw, row.1, sw + 2, row.3),
                        shortcut,
                        Metrics::FONT_CAPTION,
                        shortcut_ink,
                        content_a,
                    );
                }
            }
            a11y.push(A11yNode {
                id: WidgetId(base_id.0 + idx as u64),
                role: Role::MenuItem,
                name: item.label.clone(),
                bounds: row,
                focused: highlighted,
                disabled: item.disabled,
                checked: item.checked.then_some(true),
                invalid: false,
            });
            row_rects.push(row);
            y += ROW_HEIGHT;
        }
    });
    Some(DockMenuLayout {
        bounds,
        radius: MENU_RADIUS,
        arrow,
        rows: row_rects,
    })
}

#[allow(clippy::too_many_arguments)]
fn draw_menu_with_style(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    base_id: WidgetId,
    state: &MenuState,
    theme: Theme,
    style: GlassStyle,
    metrics: MenuMetrics,
    liquid_glass: Option<(Appearance, bool)>,
) -> Option<(Rect, Vec<Rect>)> {
    if !state.is_visible() || state.items.is_empty() {
        return None;
    }
    let p = state.open_anim.value().clamp(0.0, 1.0);
    if p <= 0.005 {
        return None;
    }
    let target = placed_menu_bounds(canvas, state.anchor, &state.items, state.placement, metrics);
    let bounds = if state.placement == MenuPlacement::Auto && p < 0.999 {
        let opens_above = target.1 + target.3 <= state.anchor.1 + 2;
        let align_right = state.anchor.0 > target.0 + target.2 / 2;
        let w = ((target.2 as f32) * (0.96 + 0.04 * p)).round().max(16.0) as i32;
        let h = ((target.3 as f32) * (0.92 + 0.08 * p)).round().max(16.0) as i32;
        let slide_y = ((1.0 - p) * if opens_above { 5.0 } else { -5.0 }).round() as i32;
        let bx = if align_right {
            target.0 + target.2 - w
        } else {
            target.0
        };
        let by = if opens_above {
            (target.1 + target.3 - h + slide_y).max(4)
        } else {
            (target.1 + slide_y).max(4)
        };
        Rect(bx, by, w, h)
    } else {
        target
    };

    let tint = style.tint;
    if let Some((appearance, compositor_glass)) = liquid_glass {
        canvas.dock_glass_surface(
            bounds,
            style.radius,
            None,
            DockGlassSurface::Menu,
            None,
            appearance,
            compositor_glass,
        );
    } else {
        canvas.glass_surface_alpha(bounds, style, p, theme);
    }

    let has_gutter = state
        .items
        .iter()
        .any(|item| item.checked || item.icon.is_some());
    let text_inset = if has_gutter { 28 } else { 10 };
    let content_p = p * p.sqrt();
    let content_a = (content_p * 255.0).round() as u8;
    let (sep_col, base_sa) = theme.separator_tint();

    let mut row_rects = Vec::with_capacity(state.items.len());
    canvas.with_clip(bounds.inset(0, 2), |canvas| {
        let mut y = bounds.1 + metrics.padding;
        for (idx, item) in state.items.iter().enumerate() {
            if item.separator_before {
                let sa = (f32::from(base_sa) * content_p).round() as u8;
                if sa > 0 {
                    canvas.alpha_fill(Rect(bounds.0 + 13, y + 4, bounds.2 - 26, 1), sep_col, sa);
                }
                y += MENU_SEPARATOR_HEIGHT;
            }
            let row = Rect(
                bounds.0 + metrics.padding,
                y,
                (bounds.2 - 2 * metrics.padding).max(0),
                metrics.row_height,
            );
            let highlighted = state.highlighted == Some(idx) && !item.disabled;

            if highlighted {
                let ha = (242.0 * content_p).round() as u8;
                if ha > 0 {
                    canvas.rounded_aa(row, Metrics::RADIUS_MENU_ITEM, theme.accent_fill, ha);
                }
            }

            if content_a > 0 {
                let ink = if item.disabled {
                    theme.tertiary
                } else if highlighted {
                    theme.on_accent
                } else {
                    theme.text
                };
                if item.checked {
                    canvas.icon(
                        Rect(row.0 + 7, row.1 + (metrics.row_height - 16) / 2, 16, 16),
                        UiIcon::Check,
                        if highlighted {
                            theme.on_accent
                        } else {
                            tint.mix(theme.accent, content_a)
                        },
                    );
                } else if let Some(icon) = item.icon {
                    canvas.icon(
                        Rect(row.0 + 7, row.1 + (metrics.row_height - 16) / 2, 16, 16),
                        icon,
                        if highlighted {
                            theme.on_accent
                        } else {
                            tint.mix(ink, content_a)
                        },
                    );
                }

                let shortcut_w = item.shortcut.as_deref().map_or(0, |s| {
                    canvas.measure_text(s, Face::Interface, Metrics::FONT_CAPTION) + 12
                });
                canvas.label_alpha(
                    Rect(
                        row.0 + text_inset,
                        row.1,
                        (row.2 - text_inset - 10 - shortcut_w).max(0),
                        row.3,
                    ),
                    &item.label,
                    Metrics::FONT_SECONDARY,
                    ink,
                    content_a,
                );
                if let Some(shortcut) = &item.shortcut {
                    let shortcut_ink = if highlighted {
                        theme.on_accent
                    } else {
                        theme.secondary
                    };
                    let shortcut_a = if highlighted {
                        (f32::from(content_a) * 0.85).round() as u8
                    } else {
                        content_a
                    };
                    canvas.label_alpha(
                        Rect(row.0 + row.2 - shortcut_w, row.1, shortcut_w - 8, row.3),
                        shortcut,
                        Metrics::FONT_CAPTION,
                        shortcut_ink,
                        shortcut_a,
                    );
                }
            }

            a11y.push(A11yNode {
                id: WidgetId(base_id.0 + 1 + u64::from(item.id)),
                role: Role::MenuItem,
                name: item.label.clone(),
                bounds: row,
                focused: highlighted,
                disabled: item.disabled,
                checked: Some(item.checked),
                invalid: false,
            });
            row_rects.push(row);
            y += metrics.row_height;
        }
    });

    a11y.push(A11yNode {
        id: base_id,
        role: Role::Menu,
        name: "Menu".to_owned(),
        bounds,
        focused: state.open,
        disabled: false,
        checked: None,
        invalid: false,
    });
    Some((bounds, row_rects))
}

pub struct ToggleSpec<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub checked: bool,
    pub indeterminate: bool,
    pub progress: Option<f32>,
    pub lift: Option<f32>,
    pub state: ControlState,
}

pub fn draw_radio(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &ToggleSpec<'_>,
    theme: Theme,
) {
    let cx = rect.0 + 10;
    let cy = rect.1 + rect.3 / 2;
    let state = spec.state;
    let t = spec
        .progress
        .unwrap_or(if spec.checked { 1.0 } else { 0.0 })
        .clamp(0.0, 1.0);
    if state.focused && !state.disabled {
        canvas.stroke_rounded(Rect(cx - 13, cy - 13, 26, 26), 13, 2, theme.accent);
    }
    let shrink = if !state.disabled && state.effective_press() > 0.35 {
        1
    } else {
        0
    };
    let rail = Rect(
        cx - 10 + shrink,
        cy - 10 + shrink,
        20 - 2 * shrink,
        20 - 2 * shrink,
    );
    let r = rail.2 / 2;
    let fill = if theme.is_dark() {
        Color(255, 255, 255)
    } else {
        Color(0, 0, 0)
    };
    if t < 0.99 {
        canvas.rounded_aa(rail, r, fill, ((1.0 - t) * 26.0).round() as u8);
        canvas.specular_rim(rail, r, theme, false);
    }
    if t > 0.01 {
        canvas.rounded_aa(rail, r, theme.accent_fill, (t * 255.0).round() as u8);
        let dot_r = ((4.0 * t).round() as i32 - shrink).max(1);
        canvas.circle(cx, cy, dot_r, theme.on_accent);
    }
    let ink = if state.disabled {
        theme.tertiary
    } else {
        theme.text
    };
    canvas.label(
        Rect(rect.0 + 28, rect.1, (rect.2 - 28).max(0), rect.3),
        spec.label,
        Metrics::FONT_BODY,
        ink,
    );
    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Radio,
        name: spec.label.to_owned(),
        bounds: rect,
        focused: state.focused,
        disabled: state.disabled,
        checked: Some(spec.checked),
        invalid: false,
    });
}

pub fn draw_checkbox(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &ToggleSpec<'_>,
    theme: Theme,
) {
    let state = spec.state;
    let shrink = if !state.disabled && state.effective_press() > 0.35 {
        1
    } else {
        0
    };
    let box_rect = Rect(
        rect.0 + shrink,
        rect.1 + (rect.3 - 20) / 2 + shrink,
        20 - 2 * shrink,
        20 - 2 * shrink,
    );
    let r = (Metrics::RADIUS_CHECKBOX - shrink).max(2);
    let t = spec
        .progress
        .unwrap_or(if spec.checked || spec.indeterminate {
            1.0
        } else {
            0.0
        })
        .clamp(0.0, 1.0);
    if state.focused && !state.disabled {
        canvas.stroke_rounded(
            Rect(rect.0 - 3, rect.1 + (rect.3 - 20) / 2 - 3, 26, 26),
            Metrics::RADIUS_CHECKBOX + 3,
            2,
            theme.accent,
        );
    }
    let fill = if theme.is_dark() {
        Color(255, 255, 255)
    } else {
        Color(0, 0, 0)
    };
    if t < 0.99 {
        canvas.rounded_aa(box_rect, r, fill, ((1.0 - t) * 26.0).round() as u8);
        canvas.specular_rim(box_rect, r, theme, false);
    }
    if t > 0.01 {
        canvas.rounded_aa(box_rect, r, theme.accent_fill, (t * 255.0).round() as u8);
        if t > 0.35 {
            if spec.checked {
                canvas.icon(box_rect, UiIcon::Check, theme.on_accent);
            } else if spec.indeterminate {
                canvas.fill(
                    Rect(
                        box_rect.0 + 4,
                        box_rect.1 + box_rect.3 / 2 - 1,
                        box_rect.2 - 8,
                        2,
                    ),
                    theme.on_accent,
                );
            }
        }
    }
    let ink = if state.disabled {
        theme.tertiary
    } else {
        theme.text
    };
    canvas.label(
        Rect(rect.0 + 28, rect.1, (rect.2 - 28).max(0), rect.3),
        spec.label,
        Metrics::FONT_BODY,
        ink,
    );
    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Checkbox,
        name: spec.label.to_owned(),
        bounds: rect,
        focused: state.focused,
        disabled: state.disabled,
        checked: Some(spec.checked),
        invalid: false,
    });
}

/// Full-pill 62x26 glass switch with smooth animated sliding & glass thumb stretch.
pub fn draw_switch(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &ToggleSpec<'_>,
    theme: Theme,
) {
    let track = Rect(rect.0, rect.1 + (rect.3 - 26) / 2, 62, 26);
    let state = spec.state;
    let raw_t = spec
        .progress
        .unwrap_or(if spec.checked { 1.0 } else { 0.0 });
    let t = raw_t.clamp(0.0, 1.0);
    if state.focused && !state.disabled {
        canvas.stroke_rounded(
            Rect(track.0 - 3, track.1 - 3, track.2 + 6, track.3 + 6),
            16,
            2,
            theme.accent,
        );
    }

    let off = if theme.is_dark() {
        theme.border.mix(theme.secondary, 110)
    } else {
        Color(116, 116, 116)
    };
    let track_color = mix_color(off, theme.accent, t);
    let track_alpha = lerp(92.0, 255.0, t).round() as u8;
    canvas.rounded_aa(track, 13, track_color, track_alpha);

    let lift = spec
        .lift
        .unwrap_or_else(|| {
            (t * (1.0 - t) * 4.0)
                .clamp(0.0, 1.0)
                .max(state.effective_press())
        })
        .clamp(0.0, 1.0);
    let thumb_w = 37 + (lift * 8.0).round() as i32;
    let thumb_h = 22 + (lift * 6.0).round() as i32;
    let thumb_r = thumb_h / 2;
    let rest_travel = (track.2 - 37 - 4) as f32;
    let base_cx = track.0 as f32 + 2.0 + 37.0 * 0.5 + raw_t.clamp(-0.04, 1.04) * rest_travel;
    let thumb_x = (base_cx - thumb_w as f32 * 0.5).round().clamp(
        (track.0 - 4) as f32,
        (track.0 + track.2 - thumb_w + 4) as f32,
    ) as i32;
    let thumb_y = track.1 + (track.3 - thumb_h) / 2;
    let thumb = Rect(thumb_x, thumb_y, thumb_w, thumb_h);

    canvas.shadow_level(
        thumb,
        thumb_r,
        ShadowLevel::Subtle,
        0.55 + 0.35 * lift,
        theme,
    );
    if lift > 0.08 {
        let blur_r = (2.0 - lift * 1.5).round().max(0.0) as i32;
        canvas.blur_backdrop_refracted(thumb, thumb_r, blur_r, true);
        let thumb_alpha = lerp(248.0, 48.0, lift).round() as u8;
        canvas.rounded_aa(thumb, thumb_r, Color(255, 255, 255), thumb_alpha);
    } else {
        canvas.rounded_aa(thumb, thumb_r, Color(255, 255, 255), 248);
    }
    canvas.specular_rim(thumb, thumb_r, theme, true);

    if !spec.label.is_empty() {
        let ink = if state.disabled {
            theme.tertiary
        } else {
            theme.text
        };
        canvas.label(
            Rect(rect.0 + 72, rect.1, (rect.2 - 72).max(0), rect.3),
            spec.label,
            Metrics::FONT_BODY,
            ink,
        );
    }
    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Switch,
        name: spec.label.to_owned(),
        bounds: rect,
        focused: state.focused,
        disabled: state.disabled,
        checked: Some(spec.checked),
        invalid: false,
    });
}

pub struct SegmentedSpec<'a> {
    pub id: WidgetId,
    pub labels: &'a [&'a str],
    pub selected: usize,
    pub animated_index: Option<f32>,
    pub focused: bool,
    pub pointer: Option<(i32, i32)>,
}

/// Full-pill segmented control bed with elevated sliding glass capsule on the selected item.
pub fn draw_segmented_control(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &SegmentedSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> Vec<Rect> {
    let h = 34;
    let bed = Rect(
        rect.0,
        rect.1 + (rect.3 - h).max(0) / 2,
        rect.2,
        h.min(rect.3),
    );
    let radius = bed.3 / 2;
    let count = spec.labels.len().max(1);

    if spec.focused {
        canvas.stroke_rounded(
            Rect(bed.0 - 3, bed.1 - 3, bed.2 + 6, bed.3 + 6),
            radius + 3,
            2,
            theme.accent,
        );
    }

    let (bed_tint, bed_alpha) = if theme.is_dark() {
        (Color(54, 54, 54), 160)
    } else {
        (Color(230, 230, 230), 210)
    };
    canvas.glass_surface(
        bed,
        GlassStyle {
            radius,
            tint: bed_tint,
            alpha: bed_alpha,
            blur: 3,
            elevated: false,
            reduced_transparency: appearance.reduced_transparency,
            refraction: false,
            pointer: None,
            shadow: ShadowLevel::None,
            sheen_intensity: 0,
        }
        .with_appearance(appearance),
        theme,
    );

    let inner = bed.inset(3, 3);
    let seg_w = inner.2 / count as i32;
    let anim_idx = spec
        .animated_index
        .unwrap_or(spec.selected as f32)
        .clamp(-0.08, (count - 1) as f32 + 0.08);
    let thumb_x = (inner.0 as f32 + anim_idx * seg_w as f32)
        .round()
        .clamp(inner.0 as f32, (inner.0 + inner.2 - seg_w) as f32) as i32;
    let thumb = Rect(thumb_x, inner.1, seg_w, inner.3);
    let thumb_tint = if theme.is_dark() {
        Color(96, 96, 96)
    } else {
        Color(255, 255, 255)
    };
    canvas.glass_surface(
        thumb,
        GlassStyle {
            radius: thumb.3 / 2,
            tint: thumb_tint,
            alpha: 235,
            blur: 3,
            elevated: true,
            reduced_transparency: appearance.reduced_transparency,
            refraction: true,
            pointer: spec.pointer,
            shadow: ShadowLevel::Subtle,
            sheen_intensity: 95,
        }
        .with_appearance(appearance),
        theme,
    );

    let mut seg_rects = Vec::with_capacity(spec.labels.len());
    for (idx, label) in spec.labels.iter().enumerate() {
        let seg = Rect(inner.0 + idx as i32 * seg_w, inner.1, seg_w, inner.3);
        let focus_t = (1.0 - (idx as f32 - anim_idx).abs()).clamp(0.0, 1.0);
        let ink = mix_color(theme.secondary, theme.text, focus_t);
        canvas.text_centered(seg, label, Face::Interface, Metrics::FONT_SECONDARY, ink);
        seg_rects.push(seg);
    }

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::SegmentedControl,
        name: spec
            .labels
            .get(spec.selected)
            .copied()
            .unwrap_or("")
            .to_owned(),
        bounds: bed,
        focused: spec.focused,
        disabled: false,
        checked: None,
        invalid: false,
    });
    seg_rects
}

pub struct ProgressSpec<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub percent: u8,
    pub indeterminate_tick: Option<u8>,
}

pub fn draw_progress(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &ProgressSpec<'_>,
    theme: Theme,
) {
    let pct_text = format!("{}%", spec.percent.min(100));
    let pct_w = canvas.measure_text(&pct_text, Face::Interface, Metrics::FONT_SECONDARY) + 8;
    canvas.label(
        Rect(rect.0, rect.1, (rect.2 - pct_w).max(0), 20),
        spec.label,
        Metrics::FONT_SECONDARY,
        theme.text,
    );
    canvas.label(
        Rect(rect.0 + rect.2 - pct_w, rect.1, pct_w, 20),
        &pct_text,
        Metrics::FONT_SECONDARY,
        theme.secondary,
    );

    let bar = Rect(rect.0, rect.1 + 26, rect.2, 6);
    let rail = if theme.is_dark() {
        Color(255, 255, 255)
    } else {
        Color(0, 0, 0)
    };
    canvas.rounded_aa(bar, Metrics::RADIUS_PROGRESS, rail, 28);
    if let Some(tick) = spec.indeterminate_tick {
        let seg_w = (bar.2 * 2 / 5).max(24);
        let travel = (bar.2 - seg_w).max(1);
        let offset = ((i32::from(tick % 16) * travel) / 15).clamp(0, travel);
        canvas.rounded_aa(
            Rect(bar.0 + offset, bar.1, seg_w, bar.3),
            Metrics::RADIUS_PROGRESS,
            theme.accent,
            255,
        );
    } else {
        let fill_w = (bar.2 * i32::from(spec.percent.min(100))) / 100;
        if fill_w > 0 {
            canvas.rounded_aa(
                Rect(bar.0, bar.1, fill_w.max(6).min(bar.2), bar.3),
                Metrics::RADIUS_PROGRESS,
                theme.accent,
                255,
            );
        }
    }

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::ProgressBar,
        name: format!("{} ({pct_text})", spec.label),
        bounds: rect,
        focused: false,
        disabled: false,
        checked: None,
        invalid: false,
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlertKind {
    Info,
    Success,
    Warning,
    Error,
}

pub fn draw_alert(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    id: WidgetId,
    kind: AlertKind,
    text: &str,
    theme: Theme,
) {
    let (tone, icon) = match kind {
        AlertKind::Info => (theme.accent, UiIcon::Globe),
        AlertKind::Success => (theme.success, UiIcon::Check),
        AlertKind::Warning => (theme.warning, UiIcon::Warning),
        AlertKind::Error => (theme.danger, UiIcon::Error),
    };
    let bg = theme.panel.mix(tone, if theme.is_dark() { 32 } else { 22 });
    canvas.rounded_aa(rect, Metrics::RADIUS_CARD, bg, 235);
    canvas.specular_rim(rect, Metrics::RADIUS_CARD, theme, false);
    canvas.icon(Rect(rect.0 + 14, rect.1 + 12, 20, 20), icon, tone);
    canvas.wrapped_text(
        Rect(
            rect.0 + 44,
            rect.1 + 10,
            (rect.2 - 58).max(24),
            (rect.3 - 20).max(20),
        ),
        text,
        Metrics::FONT_SECONDARY,
        18,
        theme.text,
    );
    a11y.push(A11yNode {
        id,
        role: Role::Alert,
        name: text.to_owned(),
        bounds: rect,
        focused: false,
        disabled: false,
        checked: None,
        invalid: matches!(kind, AlertKind::Error),
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StepState {
    Completed,
    Active,
    Upcoming,
}

pub struct StepItem<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub state: StepState,
}

pub fn draw_step_sidebar(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    steps: &[StepItem<'_>],
    theme: Theme,
    _appearance: Appearance,
) {
    let mut y = rect.1;
    for (idx, step) in steps.iter().enumerate() {
        let row = Rect(rect.0, y, rect.2, 30);
        let active = step.state == StepState::Active;
        if active {
            canvas.rounded_aa(
                row,
                Metrics::RADIUS_SIDEBAR_ITEM,
                if theme.is_dark() {
                    Color(255, 255, 255)
                } else {
                    Color(0, 0, 0)
                },
                if theme.is_dark() { 36 } else { 24 },
            );
        }

        let badge = Rect(row.0 + 8, row.1 + 6, 18, 18);
        match step.state {
            StepState::Completed => {
                canvas.icon(badge, UiIcon::Check, theme.accent);
            }
            StepState::Active => {
                canvas.circle(badge.0 + 9, badge.1 + 9, 8, theme.accent_fill);
                canvas.text_centered(
                    badge,
                    &(idx + 1).to_string(),
                    Face::Interface,
                    Metrics::FONT_CAPTION,
                    theme.on_accent,
                );
            }
            StepState::Upcoming => {
                canvas.circle(badge.0 + 9, badge.1 + 9, 8, theme.border);
                canvas.circle(badge.0 + 9, badge.1 + 9, 7, theme.sidebar);
                canvas.text_centered(
                    badge,
                    &(idx + 1).to_string(),
                    Face::Interface,
                    Metrics::FONT_CAPTION,
                    theme.secondary,
                );
            }
        }

        let ink = match step.state {
            StepState::Upcoming => theme.secondary,
            _ => theme.text,
        };
        canvas.label(
            Rect(row.0 + 34, row.1, (row.2 - 42).max(0), row.3),
            step.label,
            Metrics::FONT_SECONDARY,
            ink,
        );

        a11y.push(A11yNode {
            id: step.id,
            role: Role::NavigationItem,
            name: step.label.to_owned(),
            bounds: row,
            focused: active,
            disabled: step.state == StepState::Upcoming,
            checked: Some(step.state == StepState::Completed),
            invalid: false,
        });
        y += 34;
    }

    a11y.push(A11yNode {
        id: WidgetId(steps.first().map_or(9000, |s| s.id.0 + 900)),
        role: Role::NavigationList,
        name: "Steps".to_owned(),
        bounds: rect,
        focused: false,
        disabled: false,
        checked: None,
        invalid: false,
    });
}

pub fn draw_compact_steps(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    steps: &[StepItem<'_>],
    theme: Theme,
) {
    let total = steps.len().max(1);
    let active_idx = steps
        .iter()
        .position(|s| s.state == StepState::Active)
        .unwrap_or(0);
    let label = steps.get(active_idx).map_or("", |s| s.label);
    let text = format!("{}/{}: {}", active_idx + 1, total, label);
    canvas.label(
        Rect(rect.0, rect.1, rect.2, 22),
        &text,
        Metrics::FONT_SECONDARY,
        theme.text,
    );
    let bar = Rect(rect.0, rect.1 + 26, rect.2, 6);
    canvas.rounded_aa(bar, 3, theme.border, 120);
    let fill_w = (bar.2 * (active_idx as i32 + 1)) / (total as i32);
    canvas.rounded_aa(
        Rect(bar.0, bar.1, fill_w.max(8), bar.3),
        3,
        theme.accent,
        255,
    );
}

pub struct DialogSpec<'a> {
    pub id: WidgetId,
    pub cancel_id: WidgetId,
    pub confirm_id: WidgetId,
    pub title: &'a str,
    pub body: &'a str,
    pub cancel_label: &'a str,
    pub confirm_label: &'a str,
    pub dangerous: bool,
    pub open_progress: f32,
    pub pointer: Option<(i32, i32)>,
    pub cancel_state: ControlState,
    pub confirm_state: ControlState,
}

#[derive(Clone, Copy)]
pub struct DialogLayout {
    pub card: Rect,
    pub cancel_rect: Rect,
    pub confirm_rect: Rect,
}

/// Compact frosted modal dialog (radius 26 px) with equal-width side-by-side 40 px pill actions.
pub fn draw_dialog(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    spec: &DialogSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> DialogLayout {
    draw_dialog_inner(canvas, a11y, spec, theme, appearance, 0)
}

#[derive(Clone, Copy)]
pub struct InputDialogLayout {
    pub dialog: DialogLayout,
    pub field: Rect,
    pub reveal: Option<Rect>,
}

/// A short dialog with one editable field and a reserved line for validation.
pub fn draw_input_dialog(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    spec: &DialogSpec<'_>,
    input: &TextInputState,
    field: &TextFieldSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> InputDialogLayout {
    let label_h = if field.label.is_empty() {
        0
    } else {
        20 + Metrics::SPACE_XS
    };
    let h = label_h + field.size.height() + Metrics::SPACE_XL;
    let dialog = draw_dialog_inner(canvas, a11y, spec, theme, appearance, h);
    let bounds = Rect(
        dialog.card.0 + 20,
        dialog.cancel_rect.1 - h - Metrics::SPACE_SM,
        dialog.card.2 - 40,
        h,
    );
    let reveal = if spec.open_progress > 0.3 {
        draw_text_field(canvas, a11y, bounds, input, field, theme, appearance)
    } else {
        None
    };
    InputDialogLayout {
        dialog,
        field: Rect(bounds.0, bounds.1 + label_h, bounds.2, field.size.height()),
        reveal,
    }
}

fn draw_dialog_inner(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    spec: &DialogSpec<'_>,
    theme: Theme,
    appearance: Appearance,
    field_height: i32,
) -> DialogLayout {
    let (win_w, win_h) = canvas.logical_size();
    let p = spec.open_progress.clamp(0.0, 1.0);
    let scrim_max = if theme.is_dark() { 130.0 } else { 72.0 };
    canvas.alpha_fill(
        Rect(0, 0, win_w, win_h),
        Color(0, 0, 0),
        (scrim_max * p).round() as u8,
    );

    let mut card_w = 388.min(win_w - 32).max(280);
    let title_w = canvas.measure_text(spec.title, Face::Interface, Metrics::FONT_BODY) + 44;
    let max_btn_label = canvas
        .measure_text(spec.cancel_label, Face::Interface, Metrics::FONT_BODY)
        .max(canvas.measure_text(spec.confirm_label, Face::Interface, Metrics::FONT_BODY));
    let btns_w = (max_btn_label + 44) * 2 + Metrics::SPACE_SM + 40;
    card_w = card_w
        .max(title_w)
        .max(btns_w)
        .min((win_w - 24).min(520))
        .max(280);
    let body_lines = canvas.wrap_text(
        spec.body,
        card_w - 40,
        Face::Interface,
        Metrics::FONT_SECONDARY,
    );
    let base_h = (128 + body_lines.len() as i32 * 19 + field_height).min(win_h - 32);
    let scale = 0.94 + 0.06 * p;
    let anim_w = (card_w as f32 * scale).round() as i32;
    let anim_h = (base_h as f32 * scale).round() as i32;
    let mut card = Rect(0, 0, win_w, win_h).center_in(anim_w, anim_h);
    card.1 = (card.1 + ((1.0 - p) * 14.0).round() as i32).min(win_h - anim_h - 8);

    let tint = if theme.is_dark() {
        Color(34, 34, 34)
    } else {
        Color(252, 252, 252)
    };
    canvas.glass_surface(
        card,
        GlassStyle {
            radius: Metrics::RADIUS_DIALOG,
            tint,
            alpha: (f32::from(appearance.effective_glass_alpha(228)) * p).round() as u8,
            blur: (appearance.effective_glass_blur(16) as f32 * p).round() as i32,
            elevated: p > 0.15,
            reduced_transparency: appearance.reduced_transparency,
            refraction: true,
            pointer: spec.pointer,
            shadow: if p > 0.15 {
                ShadowLevel::Overlay
            } else {
                ShadowLevel::None
            },
            sheen_intensity: 95,
        },
        theme,
    );

    let content = Rect(
        card.0 + 16,
        card.1 + 20,
        (card.2 - 32).max(0),
        (card.3 - 36).max(0),
    );
    let (title_r, rest) = content.split_top(22, Metrics::SPACE_SM);
    let (body_r, btn_row) = rest.split_bottom(Metrics::CONTROL_LARGE, Metrics::SPACE_LG);
    let (body_r, _) = body_r.split_bottom(field_height, 0);

    if p > 0.25 {
        canvas.label(
            Rect(title_r.0 + 4, title_r.1, (title_r.2 - 8).max(0), title_r.3),
            spec.title,
            Metrics::FONT_BODY,
            theme.text,
        );
        canvas.wrapped_text(
            Rect(body_r.0 + 4, body_r.1, (body_r.2 - 8).max(0), body_r.3),
            spec.body,
            Metrics::FONT_SECONDARY,
            18,
            theme.secondary,
        );
    }

    let btn_w = (btn_row.2 - Metrics::SPACE_SM) / 2;
    let cancel_rect = Rect(btn_row.0, btn_row.1, btn_w, Metrics::CONTROL_LARGE);
    let confirm_rect = Rect(
        btn_row.0 + btn_w + Metrics::SPACE_SM,
        btn_row.1,
        btn_w,
        Metrics::CONTROL_LARGE,
    );

    if p > 0.3 {
        draw_button(
            canvas,
            a11y,
            cancel_rect,
            &ButtonSpec {
                id: spec.cancel_id,
                label: spec.cancel_label,
                variant: ButtonVariant::Glass,
                size: ControlSize::Large,
                icon: None,
                state: spec.cancel_state,
                spinner_tick: 0,
            },
            theme,
            appearance,
        );
        draw_button(
            canvas,
            a11y,
            confirm_rect,
            &ButtonSpec {
                id: spec.confirm_id,
                label: spec.confirm_label,
                variant: if spec.dangerous {
                    ButtonVariant::Danger
                } else {
                    ButtonVariant::Primary
                },
                size: ControlSize::Large,
                icon: None,
                state: spec.confirm_state,
                spinner_tick: 0,
            },
            theme,
            appearance,
        );
    }

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Dialog,
        name: spec.title.to_owned(),
        bounds: card,
        focused: true,
        disabled: false,
        checked: None,
        invalid: false,
    });

    DialogLayout {
        card,
        cancel_rect,
        confirm_rect,
    }
}

// ---------------------------------------------------------------------------
// Stage 4 Shared Widgets: Slider, Sidebar, Toolbar, TabBar, Scroll, Sheet, Tooltip
// ---------------------------------------------------------------------------

fn draw_focus_ring(canvas: &mut Canvas<'_>, rect: Rect, radius: i32, theme: Theme) {
    canvas.stroke_rounded(
        Rect(rect.0 - 2, rect.1 - 2, rect.2 + 4, rect.3 + 4),
        radius + 2,
        2,
        theme.accent,
    );
}

pub struct SliderSpec<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub value: f32, // 0.0..=1.0
    pub value_text: Option<&'a str>,
    pub state: ControlState,
    pub pointer: Option<(i32, i32)>,
}

pub fn slider_value_from_x(rect: Rect, x: i32) -> f32 {
    let thumb_w = 36;
    let usable = (rect.2 - thumb_w).max(1);
    let rel = (x - (rect.0 + thumb_w / 2)) as f32;
    (rel / usable as f32).clamp(0.0, 1.0)
}

pub fn slider_key_step(value: f32, key: Keysym, step: f32) -> Option<f32> {
    match key {
        Keysym::Left | Keysym::Down => Some((value - step).clamp(0.0, 1.0)),
        Keysym::Right | Keysym::Up => Some((value + step).clamp(0.0, 1.0)),
        Keysym::Home => Some(0.0),
        Keysym::End => Some(1.0),
        _ => None,
    }
}

pub fn draw_slider(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &SliderSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) {
    if rect.2 <= 0 || rect.3 <= 0 {
        return;
    }
    let progress = spec.value.clamp(0.0, 1.0);
    let dark = theme.is_dark();
    let track_h = 6;
    let thumb_w = if spec.state.pressed { 44 } else { 36 };
    let thumb_h = if spec.state.pressed { 28 } else { 24 };
    let cy = rect.1 + rect.3 / 2;
    let track_y = cy - track_h / 2;
    let track_rect = Rect(rect.0, track_y, rect.2, track_h);

    let rail_color = if dark {
        Color(255, 255, 255)
    } else {
        Color(0, 0, 0)
    };
    let rail_alpha = if spec.state.disabled { 18 } else { 34 };
    canvas.alpha_rounded(track_rect, track_h / 2, rail_color, rail_alpha);

    let travel = (rect.2 - 36).max(0);
    let thumb_cx = rect.0 + 18 + (travel as f32 * progress).round() as i32;
    let fill_w = (thumb_cx - rect.0).clamp(track_h.min(rect.2), rect.2);
    let fill_color = if spec.state.disabled {
        theme.secondary.mix(theme.panel, 50)
    } else {
        theme.accent
    };
    canvas.rounded_aa(
        Rect(rect.0, track_y, fill_w, track_h),
        track_h / 2,
        fill_color,
        255,
    );

    let thumb_rect = Rect(thumb_cx - thumb_w / 2, cy - thumb_h / 2, thumb_w, thumb_h);
    let thumb_r = thumb_h / 2;

    if spec.state.focused && !spec.state.disabled {
        draw_focus_ring(canvas, thumb_rect.inset(-3, -3), thumb_r + 3, theme);
    }

    if spec.state.pressed && !spec.state.disabled && !appearance.reduced_transparency {
        // Held magnifying glass lens thumb
        canvas.glass_surface(
            thumb_rect,
            GlassStyle {
                radius: thumb_r,
                tint: if dark {
                    Color(220, 224, 232)
                } else {
                    Color(255, 255, 255)
                },
                alpha: if dark { 72 } else { 108 },
                blur: 2,
                elevated: true,
                reduced_transparency: false,
                refraction: true,
                pointer: spec.pointer,
                shadow: ShadowLevel::Medium,
                sheen_intensity: 140,
            },
            theme,
        );
        // Magnified track bar inside the lens
        let mag_y = cy - 4;
        let lens_left = thumb_rect.0 + 5;
        let lens_w = (thumb_rect.2 - 10).max(4);
        canvas.alpha_rounded(Rect(lens_left, mag_y, lens_w, 8), 4, rail_color, 44);
        let mag_fill = (thumb_cx - lens_left).clamp(0, lens_w);
        if mag_fill > 0 {
            canvas.rounded_aa(Rect(lens_left, mag_y, mag_fill, 8), 4, fill_color, 240);
        }
    } else {
        // Resting crisp white pill thumb with shadow & highlight
        canvas.shadow_level(thumb_rect, thumb_r, ShadowLevel::Subtle, 1.0, theme);
        let face = if spec.state.disabled {
            theme.panel
        } else {
            Color(255, 255, 255)
        };
        canvas.rounded_aa(thumb_rect, thumb_r, face, 255);
        canvas.stroke_rounded(
            thumb_rect,
            thumb_r,
            1,
            if dark {
                Color(255, 255, 255).mix(theme.border, 40)
            } else {
                Color(0, 0, 0).mix(Color(255, 255, 255), 86)
            },
        );
    }

    if let Some(val_text) = spec.value_text {
        let vw = canvas.measure_text(val_text, Face::Interface, Metrics::FONT_SECONDARY) + 4;
        canvas.text(
            Rect(rect.0 + rect.2 - vw, rect.1 - 18, vw, 16),
            val_text,
            Face::Interface,
            Metrics::FONT_SECONDARY,
            theme.secondary,
        );
    }

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Slider,
        name: spec.label.to_owned(),
        bounds: rect,
        focused: spec.state.focused,
        disabled: spec.state.disabled,
        checked: None,
        invalid: false,
    });
}

pub struct SidebarItem<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub icon: UiIcon,
    pub icon_color: Option<Color>,
    pub badge: Option<&'a str>,
    pub active: bool,
    pub disabled: bool,
}

pub struct SidebarGroup<'a> {
    pub title: Option<&'a str>,
    pub items: &'a [SidebarItem<'a>],
}

pub enum SidebarStyle {
    Floating,
    Integrated { window_focused: bool },
    Preferences { window_focused: bool },
}

pub struct SidebarSpec<'a> {
    pub id: WidgetId,
    pub title: Option<&'a str>,
    pub groups: &'a [SidebarGroup<'a>],
    pub hovered: Option<WidgetId>,
    pub focused: Option<WidgetId>,
    pub collapsed: bool,
    pub top_inset: i32,
    pub style: SidebarStyle,
}

pub struct SidebarLayout {
    pub item_rects: Vec<(WidgetId, Rect)>,
}

pub fn draw_sidebar(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &SidebarSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> SidebarLayout {
    let dark = theme.is_dark();
    let preferences = matches!(spec.style, SidebarStyle::Preferences { .. });
    let accent_selection = matches!(
        spec.style,
        SidebarStyle::Integrated {
            window_focused: true
        } | SidebarStyle::Preferences {
            window_focused: true
        }
    );
    if matches!(spec.style, SidebarStyle::Floating) {
        canvas.glass_surface(
            rect,
            GlassStyle {
                radius: Metrics::RADIUS_SIDEBAR,
                tint: if dark {
                    Color(30, 30, 30)
                } else {
                    Color(236, 236, 236)
                },
                alpha: if dark { 226 } else { 224 },
                blur: 4,
                elevated: false,
                reduced_transparency: appearance.reduced_transparency,
                refraction: false,
                pointer: None,
                shadow: ShadowLevel::Subtle,
                sheen_intensity: 0,
            }
            .with_appearance(appearance),
            theme,
        );
    }

    let mut y = rect.1 + 12 + spec.top_inset;
    if let Some(title) = spec.title
        && !spec.collapsed
    {
        canvas.label(
            Rect(rect.0 + 16, y, (rect.2 - 32).max(0), 22),
            title,
            Metrics::FONT_BODY,
            theme.text,
        );
        y += 30;
    }

    let mut item_rects = Vec::new();
    for (g_idx, group) in spec.groups.iter().enumerate() {
        if g_idx > 0 {
            y += 10;
        }
        if let Some(g_title) = group.title
            && !spec.collapsed
        {
            canvas.text(
                Rect(rect.0 + 16, y, (rect.2 - 32).max(0), 20),
                g_title,
                Face::Interface,
                11,
                theme.secondary,
            );
            y += 22;
        }
        for item in group.items {
            let row = Rect(rect.0 + 8, y, (rect.2 - 16).max(30), 30);
            let is_hovered = spec.hovered == Some(item.id) && !item.disabled;
            let is_focused = spec.focused == Some(item.id) && !item.disabled;
            let radius = Metrics::RADIUS_SIDEBAR_ITEM;
            if item.active {
                let color = if accent_selection {
                    theme.accent
                } else {
                    theme.text
                };
                canvas.alpha_rounded(
                    row,
                    radius,
                    color,
                    if preferences {
                        42
                    } else if dark {
                        40
                    } else {
                        26
                    },
                );
                if preferences && accent_selection {
                    canvas.rounded(Rect(row.0 + 4, row.1 + 8, 2, row.3 - 16), 1, theme.accent);
                }
            } else if is_hovered {
                let hov = if dark {
                    Color(255, 255, 255)
                } else {
                    Color(0, 0, 0)
                };
                canvas.alpha_rounded(row, radius, hov, if dark { 22 } else { 16 });
            }
            if is_focused {
                draw_focus_ring(canvas, row, radius, theme);
            }

            let icon_color = if item.disabled {
                theme.tertiary
            } else if item.active && accent_selection && !preferences {
                theme.accent
            } else {
                item.icon_color.unwrap_or(theme.accent)
            };
            let icon_x = if spec.collapsed {
                row.0 + (row.2 - 18) / 2
            } else {
                row.0 + 8
            };
            if preferences {
                let tile_x = if spec.collapsed { row.0 + (row.2 - 22) / 2 } else { icon_x + 5 };
                let tile = Rect(tile_x, row.1 + 4, 22, 22);
                canvas.alpha_rounded(tile, 6, icon_color, if dark { 56 } else { 36 });
                canvas.icon(Rect(tile.0 + 3, tile.1 + 3, 16, 16), item.icon, icon_color);
            } else {
                canvas.icon(Rect(icon_x, row.1 + 6, 18, 18), item.icon, icon_color);
            }

            if !spec.collapsed {
                let badge_w = item
                    .badge
                    .map(|b| canvas.measure_text(b, Face::Interface, 12) + 8)
                    .unwrap_or(0);
                let label_x = if preferences { 44 } else { 32 };
                let label_w = (row.2 - label_x - 4 - badge_w).max(20);
                let text_color = if item.disabled {
                    theme.tertiary
                } else {
                    theme.text
                };
                canvas.text(
                    Rect(row.0 + label_x, row.1, label_w, row.3),
                    item.label,
                    if preferences && item.active {
                        Face::InterfaceSemibold
                    } else {
                        Face::Interface
                    },
                    13,
                    text_color,
                );
                if let Some(badge) = item.badge {
                    canvas.text(
                        Rect(row.0 + row.2 - badge_w - 4, row.1, badge_w, row.3),
                        badge,
                        Face::Interface,
                        12,
                        theme.secondary,
                    );
                }
            }

            a11y.push(A11yNode {
                id: item.id,
                role: Role::NavigationItem,
                name: item.label.to_owned(),
                bounds: row,
                focused: is_focused,
                disabled: item.disabled,
                checked: Some(item.active),
                invalid: false,
            });
            item_rects.push((item.id, row));
            y += 32;
        }
    }

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::NavigationList,
        name: spec.title.unwrap_or("Sidebar").to_owned(),
        bounds: rect,
        focused: false,
        disabled: false,
        checked: None,
        invalid: false,
    });

    SidebarLayout { item_rects }
}

pub const PANEL_HEIGHT: i32 = Metrics::CONTROL_COMPACT + 2;

#[derive(Clone, Copy)]
pub struct PanelStyle {
    theme: Theme,
    opaque: bool,
    shadow_alpha: u8,
    bar_fill: Option<(Color, u8)>,
}

impl PanelStyle {
    pub const STATUS_GAP: i32 = 4;
    pub const CLOCK_GAP: i32 = 8;

    pub fn new(appearance: Appearance) -> Self {
        if appearance.reduced_transparency {
            Self::for_backdrop(appearance, false, 0)
        } else if appearance.menu_bar_background {
            Self::for_tinted_bar(
                appearance,
                match appearance.mode {
                    ThemeMode::Dark => Color(30, 30, 30),
                    ThemeMode::Light => Color(246, 246, 246),
                },
            )
        } else {
            Self::for_backdrop(appearance, false, 0)
        }
    }

    pub fn for_backdrop(appearance: Appearance, is_light: bool, shadow_alpha: u8) -> Self {
        Self {
            theme: if appearance.reduced_transparency {
                Theme::for_mode(appearance.mode)
            } else if is_light {
                Theme::light()
            } else {
                Theme::dark()
            },
            opaque: appearance.reduced_transparency,
            shadow_alpha: if appearance.reduced_transparency {
                0
            } else {
                shadow_alpha
            },
            bar_fill: None,
        }
    }

    pub fn for_tinted_bar(appearance: Appearance, mean_color: Color) -> Self {
        if appearance.reduced_transparency {
            return Self::for_backdrop(appearance, false, 0);
        }
        let prefers_white = 1.05 / (mean_color.relative_luminance() + 0.05) >= 3.0;
        Self {
            theme: if prefers_white {
                Theme::dark()
            } else {
                Theme::light()
            },
            opaque: false,
            shadow_alpha: 0,
            bar_fill: Some((mean_color, 153)),
        }
    }

    pub fn for_group(
        appearance: Appearance,
        light_mask: u32,
        dark_mask: u32,
        span: u32,
    ) -> Self {
        if appearance.reduced_transparency {
            return Self::for_backdrop(appearance, false, 0);
        }
        let span = if span == 0 { u32::MAX } else { span };
        let total = span.count_ones();
        let light_hits = (light_mask & span).count_ones();
        let dark_hits = (dark_mask & span).count_ones();
        let is_light = dark_hits == 0 && light_hits * 2 >= total;
        Self::for_backdrop(appearance, is_light, 0)
    }

    pub fn for_bar(appearance: Appearance, mean_color: Color, use_light_fg: bool) -> Self {
        if appearance.reduced_transparency {
            return Self::for_backdrop(appearance, false, 0);
        }
        if appearance.menu_bar_background {
            return Self::for_tinted_bar(appearance, mean_color);
        }
        Self::for_backdrop(appearance, !use_light_fg, 0)
    }

    pub fn is_light_ink(self) -> bool {
        self.theme.is_dark()
    }

    pub fn draw_background(self, canvas: &mut Canvas<'_>, bounds: Rect) {
        if self.opaque {
            canvas.fill(bounds, self.theme.panel);
        } else if let Some((fill, alpha)) = self.bar_fill {
            canvas.alpha_fill(bounds, fill, alpha);
        }
    }

    pub fn draw_label(self, canvas: &mut Canvas<'_>, bounds: Rect, text: &str) {
        self.draw_label_with_ink(canvas, bounds, text, self.theme.text, false);
    }

    fn draw_label_with_ink(
        self,
        canvas: &mut Canvas<'_>,
        bounds: Rect,
        text: &str,
        ink: Color,
        bold: bool,
    ) {
        let face = if bold {
            Face::InterfaceSemibold
        } else {
            Face::InterfaceMedium
        };
        canvas.label_with_face(bounds, text, face, Metrics::FONT_SECONDARY, ink);
    }
}

pub struct PanelItemSpec<'a> {
    pub id: WidgetId,
    pub name: &'a str,
    pub label: Option<&'a str>,
    pub icon: Option<UiIcon>,
    pub icon_image: Option<&'a AppIconImage>,
    pub active: bool,
    pub label_before_icon: bool,
    pub badge_label: bool,
    pub bold: bool,
    pub dnd: bool,
    pub badge_count: usize,
    pub indicator_color: Option<Color>,
    pub state: ControlState,
}

fn panel_badge_count_width(canvas: &Canvas<'_>, count: usize) -> i32 {
    if count == 0 {
        return 0;
    }
    let text = count.to_string();
    (canvas.measure_text(&text, Face::InterfaceSemibold, 11) + 10).max(16)
}

#[allow(clippy::too_many_arguments)]
fn panel_item_content_width(
    canvas: &Canvas<'_>,
    label: Option<&str>,
    icon: Option<UiIcon>,
    has_icon_image: bool,
    badge_label: bool,
    bold: bool,
    dnd: bool,
    badge_count: usize,
) -> i32 {
    let face = if bold {
        Face::InterfaceSemibold
    } else {
        Face::InterfaceMedium
    };
    let label_width = label.map_or(0, |text| {
        if badge_label {
            canvas.measure_text(text, Face::InterfaceSemibold, 11) + 9
        } else {
            canvas.measure_text(text, face, Metrics::FONT_SECONDARY)
        }
    });
    let icon_width = icon
        .map(UiIcon::logical_width)
        .unwrap_or(if has_icon_image { 16 } else { 0 });
    let has_icon = icon.is_some() || has_icon_image;
    let icon_gap = if label.is_some() && has_icon {
        Metrics::SPACE_XS
    } else {
        0
    };
    let dnd_width = if dnd { UiIcon::Moon.logical_width() } else { 0 };
    let dnd_gap = if dnd && (badge_count > 0 || label.is_some()) {
        Metrics::SPACE_XS
    } else {
        0
    };
    let count_width = panel_badge_count_width(canvas, badge_count);
    let count_gap = if badge_count > 0 && label.is_some() {
        6
    } else {
        0
    };
    label_width + icon_width + icon_gap + dnd_width + dnd_gap + count_width + count_gap
}

pub fn panel_item_width(canvas: &mut Canvas<'_>, label: Option<&str>, icon: Option<UiIcon>) -> i32 {
    panel_item_width_ex(canvas, label, icon, false)
}

pub fn panel_item_width_ex(
    canvas: &mut Canvas<'_>,
    label: Option<&str>,
    icon: Option<UiIcon>,
    badge_label: bool,
) -> i32 {
    panel_item_width_full(canvas, label, icon, badge_label, false, false, 0)
}

#[allow(clippy::too_many_arguments)]
pub fn panel_item_width_with_image(
    canvas: &Canvas<'_>,
    label: Option<&str>,
    icon: Option<UiIcon>,
    has_icon_image: bool,
    badge_label: bool,
    bold: bool,
    dnd: bool,
    badge_count: usize,
) -> i32 {
    let has_icon = icon.is_some() || has_icon_image;
    let pad = if badge_label || (label.is_none() && has_icon) {
        16
    } else {
        Metrics::SPACE_MD
    };
    (panel_item_content_width(
        canvas,
        label,
        icon,
        has_icon_image,
        badge_label,
        bold,
        dnd,
        badge_count,
    ) + pad)
        .max(Metrics::CONTROL_COMPACT + 2)
}

pub fn panel_item_width_full(
    canvas: &Canvas<'_>,
    label: Option<&str>,
    icon: Option<UiIcon>,
    badge_label: bool,
    bold: bool,
    dnd: bool,
    badge_count: usize,
) -> i32 {
    panel_item_width_with_image(
        canvas,
        label,
        icon,
        false,
        badge_label,
        bold,
        dnd,
        badge_count,
    )
}

pub fn panel_item_plate_rect(bounds: Rect, content_width: i32) -> Rect {
    let mut plate = bounds.inset(0, 3);
    if content_width > 0 && (plate.2 - content_width) % 2 != 0 && plate.2 > content_width + 4 {
        plate.2 -= 1;
        plate.0 = bounds.0 + (bounds.2 - plate.2) / 2;
    }
    plate
}

pub fn draw_panel_item(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    bounds: Rect,
    spec: &PanelItemSpec<'_>,
    style: PanelStyle,
) -> Rect {
    let theme = style.theme;
    let content_width = panel_item_content_width(
        canvas,
        spec.label,
        spec.icon,
        spec.icon_image.is_some(),
        spec.badge_label,
        spec.bold,
        spec.dnd,
        spec.badge_count,
    );
    let capsule = panel_item_plate_rect(bounds, content_width);
    let radius = capsule.3 / 2;
    if !spec.state.disabled {
        let alpha = if spec.active {
            if theme.is_dark() { 51 } else { 26 }
        } else if spec.state.pressed {
            if theme.is_dark() { 44 } else { 32 }
        } else if spec.state.hovered {
            if theme.is_dark() { 30 } else { 20 }
        } else {
            0
        };
        if alpha != 0 {
            canvas.alpha_rounded(capsule, radius, theme.text, alpha);
        }
        if spec.state.focused {
            draw_focus_ring(canvas, capsule, radius, theme);
        }
    }

    let ink = if spec.state.disabled {
        theme.secondary
    } else {
        theme.text
    };
    let x_offset = (bounds.2 - content_width) / 2;

    canvas.draw_with_soft_shadow(bounds, 2, 1, style.shadow_alpha, |canvas, ox, oy| {
        let b = Rect(ox, oy, bounds.2, bounds.3);
        let mut x = b.0 + x_offset;
        let mut last_icon: Option<Rect> = None;

        let mut draw_icon_part = |canvas: &mut Canvas<'_>, x: &mut i32| {
            if let Some(icon) = spec.icon {
                let iw = icon.logical_width();
                let icon_bounds = Rect(*x, b.1, iw, b.3);
                canvas.icon(icon_bounds, icon, ink);
                last_icon = Some(icon_bounds);
                *x += iw + Metrics::SPACE_XS;
            } else if let Some(image) = spec.icon_image {
                let icon_bounds = Rect(*x, b.1 + (b.3 - 16) / 2, 16, 16);
                canvas.icon_image(icon_bounds, image);
                last_icon = Some(icon_bounds);
                *x += 16 + Metrics::SPACE_XS;
            }
        };

        let draw_label_part = |canvas: &mut Canvas<'_>, x: &mut i32, label: &str| {
            if spec.badge_label {
                let text_w = canvas.measure_text(label, Face::InterfaceSemibold, 11);
                let bw = text_w + 9;
                let bh = 15;
                let by = b.1 + (b.3 - bh) / 2;
                let badge = Rect(*x, by, bw, bh);
                canvas.alpha_stroke_rounded(badge, 4, 1, ink, 185);
                canvas.text_centered(badge, label, Face::InterfaceSemibold, 11, ink);
                *x += bw + Metrics::SPACE_XS;
            } else {
                let face = if spec.bold {
                    Face::InterfaceSemibold
                } else {
                    Face::InterfaceMedium
                };
                let lw = canvas.measure_text(label, face, Metrics::FONT_SECONDARY);
                let avail = (b.0 + b.2 - *x).max(0);
                style.draw_label_with_ink(canvas, Rect(*x, b.1, avail, b.3), label, ink, spec.bold);
                *x += lw + Metrics::SPACE_XS;
            }
        };

        if spec.dnd {
            let mw = UiIcon::Moon.logical_width();
            canvas.icon(Rect(x, b.1, mw, b.3), UiIcon::Moon, ink);
            x += mw + Metrics::SPACE_XS;
        }
        if spec.badge_count > 0 {
            let count_str = spec.badge_count.to_string();
            let pw = panel_badge_count_width(canvas, spec.badge_count);
            let ph = 16;
            let py = b.1 + (b.3 - ph) / 2;
            let pill = Rect(x, py, pw, ph);
            if spec.dnd {
                canvas.alpha_rounded(pill, ph / 2, ink, 52);
                canvas.text_centered(pill, &count_str, Face::InterfaceSemibold, 11, ink);
            } else {
                canvas.rounded(pill, ph / 2, theme.accent);
                canvas.text_centered(
                    pill,
                    &count_str,
                    Face::InterfaceSemibold,
                    11,
                    Color(255, 255, 255),
                );
            }
            x += pw + 6;
        }

        if spec.label_before_icon {
            if let Some(label) = spec.label {
                draw_label_part(canvas, &mut x, label);
            }
            if spec.icon.is_some() || spec.icon_image.is_some() {
                draw_icon_part(canvas, &mut x);
            }
        } else {
            if spec.icon.is_some() || spec.icon_image.is_some() {
                draw_icon_part(canvas, &mut x);
            }
            if let Some(label) = spec.label {
                draw_label_part(canvas, &mut x, label);
            }
        }
        if let (Some(dot_color), Some(icon_bounds)) = (spec.indicator_color, last_icon) {
            let dot_x = (icon_bounds.0 + icon_bounds.2 - 3).min(b.0 + b.2 - 6);
            let dot_y = (icon_bounds.1 + (icon_bounds.3 - 16) / 2 - 1).max(b.1 + 2);
            if theme.is_dark() {
                canvas.alpha_rounded(
                    Rect(dot_x - 1, dot_y - 1, 7, 7),
                    3,
                    Color(0, 0, 0),
                    90,
                );
            }
            canvas.rounded_aa(Rect(dot_x, dot_y, 5, 5), 2, dot_color, 255);
        }
    });
    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Button,
        name: spec.name.to_owned(),
        bounds,
        focused: spec.state.focused && !spec.state.disabled,
        disabled: spec.state.disabled,
        checked: spec.active.then_some(true),
        invalid: false,
    });
    capsule
}

pub struct ToolbarItemSpec<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub show_label: bool,
    pub icon: Option<UiIcon>,
    pub active: bool,
    pub state: ControlState,
}

pub fn draw_toolbar_group(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    origin: (i32, i32),
    items: &[ToolbarItemSpec<'_>],
    theme: Theme,
    appearance: Appearance,
    pointer: Option<(i32, i32)>,
) -> (Rect, Vec<(WidgetId, Rect)>) {
    let height = 36;
    let radius = 18;
    let mut widths = Vec::with_capacity(items.len());
    for item in items {
        let mut w = 0;
        if item.icon.is_some() {
            w += 18;
        }
        if item.show_label && !item.label.is_empty() {
            if item.icon.is_some() {
                w += 6;
            }
            w += canvas.measure_text(item.label, Face::Interface, 13);
        }
        let min_w = if items.len() == 1 { 36 } else { 32 };
        let pad = if item.show_label { 20 } else { 10 };
        widths.push((w + pad).max(min_w));
    }

    let total_w = if items.len() == 1 {
        widths[0]
    } else {
        widths.iter().sum::<i32>() + 8 + ((items.len().saturating_sub(1)) as i32) * 4
    };
    let group_rect = Rect(origin.0, origin.1, total_w, height);
    let dark = theme.is_dark();

    canvas.glass_surface(
        group_rect,
        GlassStyle {
            radius,
            tint: if dark {
                theme.border
            } else {
                Color(252, 252, 254)
            },
            alpha: if dark { 155 } else { 205 },
            blur: 3,
            elevated: true,
            reduced_transparency: appearance.reduced_transparency,
            refraction: false,
            pointer,
            shadow: ShadowLevel::Subtle,
            sheen_intensity: 55,
        }
        .with_appearance(appearance),
        theme,
    );

    let mut rects = Vec::with_capacity(items.len());
    let mut x = if items.len() == 1 {
        origin.0
    } else {
        origin.0 + 4
    };

    for (idx, item) in items.iter().enumerate() {
        let w = widths[idx];
        let btn_rect = if items.len() == 1 {
            group_rect
        } else {
            Rect(x, origin.1 + 4, w, 28)
        };
        let btn_r = btn_rect.3 / 2;

        if item.active || item.state.pressed {
            let sel = if dark {
                Color(255, 255, 255)
            } else {
                Color(0, 0, 0)
            };
            canvas.alpha_rounded(btn_rect, btn_r, sel, if dark { 38 } else { 26 });
        } else if item.state.hovered && !item.state.disabled {
            let hov = if dark {
                Color(255, 255, 255)
            } else {
                Color(0, 0, 0)
            };
            canvas.alpha_rounded(btn_rect, btn_r, hov, if dark { 24 } else { 14 });
        }
        if item.state.focused && !item.state.disabled {
            draw_focus_ring(canvas, btn_rect, btn_r, theme);
        }

        let ink = if item.state.disabled {
            theme.secondary.mix(theme.panel, 55)
        } else if item.active {
            theme.accent
        } else {
            theme.text
        };

        match (item.icon, item.show_label && !item.label.is_empty()) {
            (Some(icon), false) => {
                canvas.icon(
                    Rect(
                        btn_rect.0 + (btn_rect.2 - 16) / 2,
                        btn_rect.1 + (btn_rect.3 - 16) / 2,
                        16,
                        16,
                    ),
                    icon,
                    ink,
                );
            }
            (Some(icon), true) => {
                let lw = canvas.measure_text(item.label, Face::Interface, 13);
                let total = 16 + 6 + lw;
                let sx = btn_rect.0 + (btn_rect.2 - total) / 2;
                canvas.icon(
                    Rect(sx, btn_rect.1 + (btn_rect.3 - 16) / 2, 16, 16),
                    icon,
                    ink,
                );
                canvas.text(
                    Rect(sx + 22, btn_rect.1, lw + 2, btn_rect.3),
                    item.label,
                    Face::Interface,
                    13,
                    ink,
                );
            }
            (None, true) => {
                let lw = canvas.measure_text(item.label, Face::Interface, 13);
                let sx = btn_rect.0 + (btn_rect.2 - lw) / 2;
                canvas.text(
                    Rect(sx, btn_rect.1, lw + 2, btn_rect.3),
                    item.label,
                    Face::Interface,
                    13,
                    ink,
                );
            }
            (None, false) => {}
        }

        a11y.push(A11yNode {
            id: item.id,
            role: Role::Button,
            name: item.label.to_owned(),
            bounds: btn_rect,
            focused: item.state.focused,
            disabled: item.state.disabled,
            checked: Some(item.active),
            invalid: false,
        });
        rects.push((item.id, btn_rect));
        x += w + 4;
    }

    (group_rect, rects)
}

pub fn draw_toolbar_title(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    title: &str,
    subtitle: Option<&str>,
    theme: Theme,
) {
    if let Some(sub) = subtitle {
        canvas.text(
            Rect(rect.0, rect.1 + 1, rect.2, 18),
            title,
            Face::Interface,
            14,
            theme.text,
        );
        canvas.text(
            Rect(rect.0, rect.1 + 19, rect.2, 14),
            sub,
            Face::Interface,
            11,
            theme.secondary,
        );
    } else {
        canvas.text(rect, title, Face::Interface, 15, theme.text);
    }
}

pub struct TabItem<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub closable: bool,
}

pub struct TabBarSpec<'a> {
    pub id: WidgetId,
    pub tabs: &'a [TabItem<'a>],
    pub active: usize,
    pub hovered_tab: Option<usize>,
    pub hovered_close: Option<usize>,
    pub focused: bool,
    pub show_add: bool,
    pub add_hovered: bool,
    pub lens_x: Option<f32>,
}

pub struct TabBarLayout {
    pub bar_rect: Rect,
    pub tab_rects: Vec<Rect>,
    pub close_rects: Vec<Option<Rect>>,
    pub add_rect: Option<Rect>,
}

pub fn draw_tab_bar(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &TabBarSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> TabBarLayout {
    let dark = theme.is_dark();
    let add_space = if spec.show_add { 44 } else { 0 };
    let max_bar_w = (rect.2 - add_space).max(80);
    let count = spec.tabs.len().max(1);
    let tab_w = ((max_bar_w - 8) / count as i32).clamp(96, 184);
    let bar_w = (tab_w * count as i32 + 8).min(max_bar_w);
    let bar_h = rect.3.clamp(34, 40);
    let bar_rect = Rect(rect.0, rect.1, bar_w, bar_h);
    let bar_r = bar_h / 2;

    canvas.glass_surface(
        bar_rect,
        GlassStyle {
            radius: bar_r,
            tint: if dark {
                Color(58, 58, 58)
            } else {
                Color(242, 242, 242)
            },
            alpha: if dark { 170 } else { 205 },
            blur: 3,
            elevated: false,
            reduced_transparency: appearance.reduced_transparency,
            refraction: false,
            pointer: None,
            shadow: ShadowLevel::Subtle,
            sheen_intensity: 0,
        }
        .with_appearance(appearance),
        theme,
    );

    let inset = 4;
    let lens_h = (bar_h - inset * 2).max(24);
    let lens_r = lens_h / 2;
    let inner_w = (bar_w - inset * 2).max(1);
    let step_w = inner_w / count as i32;

    let mut tab_rects = Vec::with_capacity(spec.tabs.len());
    let mut close_rects = Vec::with_capacity(spec.tabs.len());
    for idx in 0..spec.tabs.len() {
        let tx = bar_rect.0 + inset + idx as i32 * step_w;
        let tw = if idx + 1 == spec.tabs.len() {
            bar_rect.0 + bar_rect.2 - inset - tx
        } else {
            step_w
        };
        let tr = Rect(tx, bar_rect.1 + inset, tw, lens_h);
        tab_rects.push(tr);
        let cr = if spec.tabs[idx].closable {
            Some(Rect(tr.0 + tr.2 - 24, tr.1 + (tr.3 - 18) / 2, 18, 18))
        } else {
            None
        };
        close_rects.push(cr);
    }

    if let Some(&active_rect) = tab_rects.get(spec.active) {
        let lx = spec
            .lens_x
            .map(|v| v.round() as i32)
            .unwrap_or(active_rect.0);
        let lens = Rect(lx, active_rect.1, active_rect.2, active_rect.3);
        canvas.glass_surface(
            lens,
            GlassStyle {
                radius: lens_r,
                tint: if dark {
                    Color(80, 80, 80)
                } else {
                    Color(255, 255, 255)
                },
                alpha: if dark { 228 } else { 246 },
                blur: 2,
                elevated: true,
                reduced_transparency: appearance.reduced_transparency,
                refraction: false,
                pointer: None,
                shadow: ShadowLevel::Subtle,
                sheen_intensity: 45,
            }
            .with_appearance(appearance),
            theme,
        );
    }

    if spec.focused {
        draw_focus_ring(canvas, bar_rect, bar_r, theme);
    }

    for (idx, tab) in spec.tabs.iter().enumerate() {
        let tr = tab_rects[idx];
        let is_active = idx == spec.active;
        if !is_active && spec.hovered_tab == Some(idx) {
            let hov = if dark {
                Color(255, 255, 255)
            } else {
                Color(0, 0, 0)
            };
            canvas.alpha_rounded(tr, lens_r, hov, if dark { 20 } else { 12 });
        }
        let right_pad = if tab.closable { 28 } else { 12 };
        let label_max = (tr.2 - 12 - right_pad).max(16);
        let label = ellipsize(canvas, tab.label, label_max, Face::Interface, 13);
        let ink = if is_active {
            theme.text
        } else {
            theme.secondary
        };
        canvas.text(
            Rect(tr.0 + 12, tr.1, label_max, tr.3),
            &label,
            Face::Interface,
            13,
            ink,
        );
        if let Some(cr) = close_rects[idx] {
            if spec.hovered_close == Some(idx) {
                let hov = if dark {
                    Color(255, 255, 255)
                } else {
                    Color(0, 0, 0)
                };
                canvas.alpha_rounded(cr, 9, hov, if dark { 36 } else { 22 });
            }
            canvas.icon(
                cr,
                UiIcon::Close,
                if is_active {
                    theme.text
                } else {
                    theme.secondary
                },
            );
        }

        a11y.push(A11yNode {
            id: tab.id,
            role: Role::Tab,
            name: tab.label.to_owned(),
            bounds: tr,
            focused: spec.focused && is_active,
            disabled: false,
            checked: Some(is_active),
            invalid: false,
        });
    }

    let add_rect = if spec.show_add {
        let ar = Rect(
            bar_rect.0 + bar_rect.2 + 8,
            bar_rect.1 + (bar_h - 36) / 2,
            36,
            36,
        );
        let (_, _) = draw_toolbar_group(
            canvas,
            a11y,
            (ar.0, ar.1),
            &[ToolbarItemSpec {
                id: WidgetId(spec.id.0.wrapping_add(1)),
                label: "+",
                show_label: false,
                icon: Some(UiIcon::Plus),
                active: false,
                state: ControlState {
                    hovered: spec.add_hovered,
                    ..Default::default()
                },
            }],
            theme,
            appearance,
            None,
        );
        Some(ar)
    } else {
        None
    };

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::TabList,
        name: "Tabs".to_owned(),
        bounds: bar_rect,
        focused: spec.focused,
        disabled: false,
        checked: None,
        invalid: false,
    });

    TabBarLayout {
        bar_rect,
        tab_rects,
        close_rects,
        add_rect,
    }
}

fn ellipsize(canvas: &Canvas<'_>, text: &str, max_width: i32, face: Face, size: u16) -> String {
    if canvas.measure_text(text, face, size) <= max_width {
        return text.to_owned();
    }
    let ellipsis = "…";
    let mut out = String::new();
    for ch in text.chars() {
        let mut candidate = out.clone();
        candidate.push(ch);
        candidate.push_str(ellipsis);
        if canvas.measure_text(&candidate, face, size) > max_width {
            break;
        }
        out.push(ch);
    }
    out.push_str(ellipsis);
    out
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ScrollState {
    pub offset: i32,
    pub content_size: i32,
    pub viewport_size: i32,
}

impl ScrollState {
    pub fn max_offset(&self) -> i32 {
        (self.content_size - self.viewport_size).max(0)
    }

    pub fn clamp(&mut self) {
        self.offset = self.offset.clamp(0, self.max_offset());
    }

    pub fn scroll_by(&mut self, delta: i32) -> bool {
        let prev = self.offset;
        self.offset = (self.offset + delta).clamp(0, self.max_offset());
        self.offset != prev
    }

    pub fn scroll_to_reveal(&mut self, item_top: i32, item_height: i32) {
        if item_top < self.offset {
            self.offset = item_top;
        } else if item_top + item_height > self.offset + self.viewport_size {
            self.offset = item_top + item_height - self.viewport_size;
        }
        self.clamp();
    }
}

pub fn draw_scrollbar(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    id: WidgetId,
    viewport: Rect,
    scroll: ScrollState,
    theme: Theme,
) {
    let max_off = scroll.max_offset();
    if max_off <= 0 || scroll.content_size <= 0 || viewport.3 <= 16 {
        return;
    }
    let track_h = (viewport.3 - 8).max(16);
    let min_thumb = 28i64.min(track_h as i64);
    let thumb_h = ((viewport.3 as i64 * track_h as i64) / scroll.content_size as i64)
        .clamp(min_thumb, track_h as i64) as i32;
    let travel = (track_h - thumb_h).max(0);
    let clamped_offset = scroll.offset.clamp(0, max_off);
    let thumb_y =
        viewport.1 + 4 + ((clamped_offset as i64 * travel as i64) / max_off as i64) as i32;
    let thumb = Rect(viewport.0 + viewport.2 - 9, thumb_y, 6, thumb_h);
    let color = if theme.is_dark() {
        Color(255, 255, 255)
    } else {
        Color(0, 0, 0)
    };
    canvas.alpha_rounded(thumb, 3, color, if theme.is_dark() { 96 } else { 76 });
    a11y.push(A11yNode {
        id,
        role: Role::ScrollBar,
        name: "Scrollbar".to_owned(),
        bounds: thumb,
        focused: false,
        disabled: false,
        checked: None,
        invalid: false,
    });
}

pub fn draw_scroll_edge(
    canvas: &mut Canvas<'_>,
    bar_bottom_rect: Rect,
    scrolled: bool,
    theme: Theme,
) {
    if !scrolled {
        return;
    }
    let color = if theme.is_dark() {
        Color(255, 255, 255)
    } else {
        Color(0, 0, 0)
    };
    canvas.alpha_fill(
        Rect(bar_bottom_rect.0, bar_bottom_rect.1, bar_bottom_rect.2, 1),
        color,
        34,
    );
    for i in 1..=6 {
        let a = ((7 - i) * 5) as u8;
        canvas.alpha_fill(
            Rect(
                bar_bottom_rect.0,
                bar_bottom_rect.1 + i,
                bar_bottom_rect.2,
                1,
            ),
            Color(0, 0, 0),
            a,
        );
    }
}

pub struct SheetSpec<'a> {
    pub id: WidgetId,
    pub title: &'a str,
    pub show_handle: bool,
    pub pointer: Option<(i32, i32)>,
}

pub fn draw_sheet(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &SheetSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> Rect {
    let dark = theme.is_dark();
    let radius = 24;
    canvas.glass_surface(
        rect,
        GlassStyle {
            radius,
            tint: if dark {
                Color(36, 36, 36)
            } else {
                Color(248, 248, 248)
            },
            alpha: if dark { 222 } else { 228 },
            blur: 12,
            elevated: true,
            reduced_transparency: appearance.reduced_transparency,
            refraction: true,
            pointer: spec.pointer,
            shadow: ShadowLevel::Overlay,
            sheen_intensity: 75,
        }
        .with_appearance(appearance),
        theme,
    );

    let mut content_y = rect.1 + 14;
    if spec.show_handle {
        let handle = Rect(rect.0 + (rect.2 - 36) / 2, rect.1 + 8, 36, 5);
        let h_color = if dark {
            Color(255, 255, 255)
        } else {
            Color(0, 0, 0)
        };
        canvas.alpha_rounded(handle, 2, h_color, if dark { 64 } else { 56 });
        content_y += 10;
    }

    if !spec.title.is_empty() {
        canvas.label(
            Rect(rect.0 + 18, content_y, (rect.2 - 36).max(0), 22),
            spec.title,
            Metrics::FONT_TITLE,
            theme.text,
        );
        content_y += 28;
    }

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Sheet,
        name: spec.title.to_owned(),
        bounds: rect,
        focused: false,
        disabled: false,
        checked: None,
        invalid: false,
    });

    Rect(
        rect.0 + 16,
        content_y,
        (rect.2 - 32).max(0),
        (rect.1 + rect.3 - content_y - 16).max(0),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn draw_tooltip(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    id: WidgetId,
    anchor: Rect,
    text: &str,
    shortcut: Option<&str>,
    theme: Theme,
    appearance: Appearance,
) -> Rect {
    let text_w = canvas.measure_text(text, Face::Interface, 12);
    let sc_w = shortcut
        .map(|s| canvas.measure_text(s, Face::Interface, 11) + 10)
        .unwrap_or(0);
    let w = (text_w + sc_w + 20).max(40);
    let h = 28;
    let (cw, ch) = canvas.logical_size();
    let x = (anchor.0 + (anchor.2 - w) / 2).clamp(6, (cw - w - 6).max(6));
    let y = if anchor.1 + anchor.3 + 6 + h <= ch {
        anchor.1 + anchor.3 + 6
    } else {
        (anchor.1 - h - 6).max(6)
    };
    let rect = Rect(x, y, w, h);
    let dark = theme.is_dark();
    canvas.glass_surface(
        rect,
        GlassStyle {
            radius: 9,
            tint: if dark {
                Color(40, 40, 40)
            } else {
                Color(252, 252, 252)
            },
            alpha: 236,
            blur: 6,
            elevated: true,
            reduced_transparency: appearance.reduced_transparency,
            refraction: false,
            pointer: None,
            shadow: ShadowLevel::Subtle,
            sheen_intensity: 0,
        }
        .with_appearance(appearance),
        theme,
    );
    canvas.text(
        Rect(rect.0 + 10, rect.1, text_w + 2, rect.3),
        text,
        Face::Interface,
        12,
        theme.text,
    );
    if let Some(sc) = shortcut {
        canvas.text(
            Rect(rect.0 + 10 + text_w + 8, rect.1, sc_w, rect.3),
            sc,
            Face::Interface,
            11,
            theme.secondary,
        );
    }
    a11y.push(A11yNode {
        id,
        role: Role::Tooltip,
        name: text.to_owned(),
        bounds: rect,
        focused: false,
        disabled: false,
        checked: None,
        invalid: false,
    });
    rect
}

// ---------------------------------------------------------------------------
// AstraOS Shared Desktop Widgets:
// WindowControls (Glass Plates & Traffic Lights), SettingsCard/SwitchRow, PathBar, Modal, LockClock
// ---------------------------------------------------------------------------

pub struct WindowControlsSpec<'a> {
    pub close_id: WidgetId,
    pub close_label: &'a str,
    pub minimize_id: Option<WidgetId>,
    pub minimize_label: &'a str,
    pub maximize_id: Option<WidgetId>,
    pub maximize_label: &'a str,
    pub window_focused: bool,
    pub pointer: Option<(i32, i32)>,
    pub pressed: bool,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct WindowControlsLayout {
    pub group_rect: Rect,
    pub close_rect: Rect,
    pub minimize_rect: Option<Rect>,
    pub maximize_rect: Option<Rect>,
}

/// Draws AstraOS window controls (Close / Minimize / Maximize).
/// - Default (`appearance.colored_window_controls == false`): circular glass plates
///   (`22x22`, `6px` spacing) with always-visible `14x14` glyphs (`#0C0C0C` light / `#FFFFFF` dark).
/// - Traffic lights (`appearance.colored_window_controls == true`): `14x14` colored dots
///   inside `22x22` slots (`1px` slot spacing), flat `#EE5A6A` / `#F4B63F` / `#3CC68A` fills,
///   neutral tint when inactive, `0.5px` `#000000@12%` rim, and `#000000@60%` hover glyphs.
pub fn draw_window_controls(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    origin: (i32, i32),
    spec: &WindowControlsSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> WindowControlsLayout {
    const DOT: i32 = 14;
    const SLOT: i32 = 22;
    const PAD: i32 = (SLOT - DOT) / 2; // 4px inset between 22x22 slot and 14x14 dot

    let colored = appearance.colored_window_controls;
    let slot_gap = if colored { 1 } else { 6 };
    let pitch = SLOT + slot_gap;
    let slot_x0 = origin.0 - PAD;
    let slot_y0 = origin.1 - PAD;

    let close_slot = Rect(slot_x0, slot_y0, SLOT, SLOT);
    let min_slot = Rect(slot_x0 + pitch, slot_y0, SLOT, SLOT);
    let max_slot = Rect(slot_x0 + pitch * 2, slot_y0, SLOT, SLOT);
    let group_rect = Rect(slot_x0, slot_y0, SLOT * 3 + slot_gap * 2, SLOT);
    let dark = theme.is_dark();

    if colored {
        let cluster_hovered = spec.pointer.is_some_and(|(x, y)| group_rect.contains(x, y));
        // Neutral inactive control tint
        let header_tint = if dark {
            Color(255, 255, 255)
        } else {
            Color(50, 50, 56)
        };
        let buttons = [
            (close_slot, Color(238, 90, 106), true, 0u8), // #EE5A6A
            (
                min_slot,
                Color(244, 182, 63), // #F4B63F
                spec.minimize_id.is_some(),
                1u8,
            ),
            (
                max_slot,
                Color(60, 198, 138), // #3CC68A
                spec.maximize_id.is_some(),
                2u8,
            ),
        ];

        for (slot_rect, base_col, enabled, kind) in buttons {
            let dot_rect = slot_rect.inset(PAD, PAD);
            let btn_pressed = spec.pressed
                && enabled
                && spec.pointer.is_some_and(|(x, y)| slot_rect.contains(x, y));
            let opacity = if enabled { 1.0_f32 } else { 0.35_f32 };
            let lit_colored = enabled && (spec.window_focused || cluster_hovered || btn_pressed);
            let (fill, fill_alpha) = if lit_colored {
                let col = if btn_pressed {
                    Color(
                        (f32::from(base_col.0) * 0.8) as u8,
                        (f32::from(base_col.1) * 0.8) as u8,
                        (f32::from(base_col.2) * 0.8) as u8,
                    )
                } else {
                    base_col
                };
                (col, 255u8)
            } else {
                let a =
                    (if dark { 0.30_f32 } else { 0.20_f32 }) + if btn_pressed { 0.12 } else { 0.0 };
                (header_tint, (a * opacity * 255.0).round() as u8)
            };
            let rim_alpha = (0.12_f32 * opacity * 255.0).round() as u8;
            let show_glyph = enabled && (cluster_hovered || btn_pressed);
            let glyph = show_glyph.then_some(kind);
            let glyph_alpha = (0.60_f32 * opacity * 255.0).round() as u8;
            canvas.traffic_light(
                dot_rect,
                fill,
                fill_alpha,
                rim_alpha,
                Color(0, 0, 0),
                glyph_alpha,
                glyph,
            );
        }
    } else {
        let buttons = [
            (close_slot, true, 0u8),
            (min_slot, spec.minimize_id.is_some(), 1u8),
            (max_slot, spec.maximize_id.is_some(), 2u8),
        ];
        for (slot_rect, enabled, kind) in buttons {
            let btn_hovered = spec.pointer.is_some_and(|(x, y)| slot_rect.contains(x, y));
            let btn_pressed = spec.pressed && enabled && btn_hovered;
            canvas.window_control_plate(
                slot_rect,
                kind,
                dark,
                spec.window_focused,
                enabled,
                btn_hovered,
                btn_pressed,
            );
        }
    }

    a11y.push(A11yNode {
        id: spec.close_id,
        role: Role::Button,
        name: spec.close_label.to_owned(),
        bounds: close_slot,
        focused: false,
        disabled: false,
        checked: None,
        invalid: false,
    });
    if let Some(min_id) = spec.minimize_id {
        a11y.push(A11yNode {
            id: min_id,
            role: Role::Button,
            name: spec.minimize_label.to_owned(),
            bounds: min_slot,
            focused: false,
            disabled: false,
            checked: None,
            invalid: false,
        });
    }
    if let Some(max_id) = spec.maximize_id {
        a11y.push(A11yNode {
            id: max_id,
            role: Role::Button,
            name: spec.maximize_label.to_owned(),
            bounds: max_slot,
            focused: false,
            disabled: false,
            checked: None,
            invalid: false,
        });
    }

    WindowControlsLayout {
        group_rect,
        close_rect: close_slot,
        minimize_rect: spec.minimize_id.map(|_| min_slot),
        maximize_rect: spec.maximize_id.map(|_| max_slot),
    }
}

/// Logical height of server-side window titlebars rendered by `astra-compositor`.
pub const SSD_TITLEBAR_HEIGHT: i32 = 36;

pub struct SsdTitlebarSpec<'a> {
    pub title: &'a str,
    pub active: bool,
    pub maximized: bool,
    pub pointer: Option<(i32, i32)>,
    pub pressed: bool,
}

/// Computes the exact local hit rectangles for SSD titlebar window controls.
pub fn ssd_controls_layout(appearance: Appearance) -> WindowControlsLayout {
    const DOT: i32 = 14;
    const SLOT: i32 = 22;
    const PAD: i32 = (SLOT - DOT) / 2;
    let slot_gap = if appearance.colored_window_controls {
        1
    } else {
        6
    };
    let pitch = SLOT + slot_gap;
    let origin = (14, (SSD_TITLEBAR_HEIGHT - DOT) / 2);
    let slot_x0 = origin.0 - PAD;
    let slot_y0 = origin.1 - PAD;
    WindowControlsLayout {
        group_rect: Rect(slot_x0, slot_y0, SLOT * 3 + slot_gap * 2, SLOT),
        close_rect: Rect(slot_x0, slot_y0, SLOT, SLOT),
        minimize_rect: Some(Rect(slot_x0 + pitch, slot_y0, SLOT, SLOT)),
        maximize_rect: Some(Rect(slot_x0 + pitch * 2, slot_y0, SLOT, SLOT)),
    }
}

/// Draws an AstraOS server-side window titlebar for Wayland clients
/// requesting `xdg_decoration` ServerSide mode.
pub fn draw_ssd_titlebar(
    canvas: &mut Canvas<'_>,
    spec: &SsdTitlebarSpec<'_>,
    appearance: Appearance,
) -> WindowControlsLayout {
    let (w, h) = canvas.logical_size();
    let theme = Theme::for_mode(appearance.mode);
    let dark = theme.is_dark();
    let bg = if dark {
        Color(38, 38, 38)
    } else {
        Color(246, 246, 246)
    };
    let radius = Metrics::RADIUS_WINDOW;

    canvas.clear_transparent();
    if radius > 0 {
        canvas.with_clip(Rect(0, 0, w, h), |canvas| {
            canvas.rounded_aa(Rect(0, 0, w, h + radius), radius, bg, 255);
            let border = if dark {
                Color(255, 255, 255)
            } else {
                Color(0, 0, 0)
            };
            canvas.alpha_fill(
                Rect(radius, 0, (w - radius * 2).max(0), 1),
                border,
                if dark { 26 } else { 14 },
            );
        });
    } else {
        canvas.fill(Rect(0, 0, w, h), bg);
    }

    // Bottom hairline separating titlebar from client surface
    let divider = if dark {
        Color(255, 255, 255)
    } else {
        Color(0, 0, 0)
    };
    canvas.alpha_fill(
        Rect(0, (h - 1).max(0), w, 1),
        divider,
        if dark { 20 } else { 18 },
    );

    let mut a11y = A11yTree::default();
    let controls = draw_window_controls(
        canvas,
        &mut a11y,
        (14, (h - 14) / 2),
        &WindowControlsSpec {
            close_id: WidgetId(901),
            close_label: "Close",
            minimize_id: Some(WidgetId(902)),
            minimize_label: "Minimize",
            maximize_id: Some(WidgetId(903)),
            maximize_label: "Maximize",
            window_focused: spec.active,
            pointer: spec.pointer,
            pressed: spec.pressed,
        },
        theme,
        appearance,
    );

    if !spec.title.is_empty() {
        let side_pad = controls.group_rect.0 + controls.group_rect.2 + 16;
        let max_title_w = (w - side_pad * 2).max(0);
        if max_title_w >= 24 {
            let caption_color = match (dark, spec.active) {
                (true, true) => Color(224, 224, 224),
                (true, false) => Color(130, 130, 130),
                (false, true) => Color(48, 48, 48),
                (false, false) => Color(134, 134, 134),
            };
            let title_size = 13u16;
            let mut text = spec.title.to_owned();
            if canvas.measure_text(&text, Face::Interface, title_size) > max_title_w {
                let ell_w = canvas.measure_text("…", Face::Interface, title_size);
                let budget = (max_title_w - ell_w).max(0);
                let mut trimmed = String::new();
                for ch in spec.title.chars() {
                    let mut cand = trimmed.clone();
                    cand.push(ch);
                    if canvas.measure_text(&cand, Face::Interface, title_size) > budget {
                        break;
                    }
                    trimmed.push(ch);
                }
                trimmed.push('…');
                text = trimmed;
            }
            let tw = canvas.measure_text(&text, Face::Interface, title_size);
            let tx = ((w - tw) / 2).max(side_pad);
            canvas.label(
                Rect(tx, 0, max_title_w, h),
                &text,
                title_size,
                caption_color,
            );
        }
    }

    controls
}

/// An opaque group on the settings page.
pub fn draw_preference_group(canvas: &mut Canvas<'_>, rect: Rect, theme: Theme) {
    let fill = theme.panel;
    let border = if theme.is_dark() {
        fill.mix(theme.border, 78)
    } else {
        theme.separator
    };
    canvas.rounded_aa(rect, Metrics::RADIUS_CARD, fill, 255);
    canvas.stroke_rounded(rect, Metrics::RADIUS_CARD, 1, border);
}

pub fn draw_preference_heading(canvas: &mut Canvas<'_>, rect: Rect, label: &str, theme: Theme) {
    canvas.text(
        rect,
        label,
        Face::InterfaceSemibold,
        Metrics::FONT_BODY,
        theme.text,
    );
}

pub struct ThemeChoiceSpec<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub mode: ThemeMode,
    pub selected: bool,
    pub state: ControlState,
}

/// A selectable preview of the AstraOS theme using the same colors as app windows.
pub fn draw_theme_choice(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &ThemeChoiceSpec<'_>,
    theme: Theme,
) {
    let radius = Metrics::RADIUS_CARD;
    let surface = if spec.selected {
        theme.panel.mix(theme.accent, 25)
    } else if spec.state.hovered {
        theme.panel.mix(theme.highlight, 84).mix(theme.border, 38)
    } else {
        theme.panel
    };
    canvas.rounded_aa(rect, radius, surface, 255);
    canvas.stroke_rounded(
        rect,
        radius,
        if spec.selected { 2 } else { 1 },
        if spec.selected {
            theme.accent
        } else {
            theme.border
        },
    );
    if spec.state.focused {
        draw_focus_ring(canvas, rect, radius, theme);
    }

    let preview = Rect(rect.0 + 10, rect.1 + 10, rect.2 - 20, rect.3 - 43);
    let example = Theme::for_settings(spec.mode);
    canvas.gradient(
        preview,
        8,
        example.sidebar.mix(example.accent, 46),
        example.panel.mix(example.accent, 92),
    );
    let miniature_w = (preview.2 - 26).clamp(32, 134);
    let miniature = Rect(
        preview.0 + (preview.2 - miniature_w) / 2,
        preview.1 + 12,
        miniature_w,
        preview.3 - 24,
    );
    canvas.rounded_aa(miniature, 6, example.background, 255);
    canvas.stroke_rounded(miniature, 6, 1, example.border);
    let rail = Rect(
        miniature.0 + 3,
        miniature.1 + 3,
        miniature.2 / 3 - 3,
        miniature.3 - 6,
    );
    canvas.rounded_aa(rail, 4, example.sidebar, 255);
    canvas.rounded_aa(
        Rect(rail.0 + 4, rail.1 + 9, rail.2 - 8, 6),
        2,
        example.accent,
        180,
    );
    canvas.rounded_aa(
        Rect(rail.0 + 4, rail.1 + 21, rail.2 - 11, 3),
        1,
        example.secondary,
        110,
    );
    let content_x = rail.0 + rail.2 + 7;
    let content_w = miniature.0 + miniature.2 - content_x - 7;
    canvas.rounded_aa(
        Rect(content_x, miniature.1 + 9, content_w * 3 / 4, 4),
        2,
        example.secondary,
        160,
    );
    canvas.rounded_aa(
        Rect(content_x, miniature.1 + 18, content_w, miniature.3 - 25),
        4,
        example.panel,
        255,
    );
    canvas.rounded_aa(
        Rect(content_x + 5, miniature.1 + 24, content_w - 10, 3),
        1,
        example.secondary,
        90,
    );

    canvas.text(
        Rect(rect.0 + 12, rect.1 + rect.3 - 32, rect.2 - 44, 26),
        spec.label,
        if spec.selected {
            Face::InterfaceSemibold
        } else {
            Face::Interface
        },
        Metrics::FONT_SECONDARY,
        theme.text,
    );
    if spec.selected {
        canvas.icon(
            Rect(rect.0 + rect.2 - 26, rect.1 + rect.3 - 27, 15, 15),
            UiIcon::Check,
            theme.accent,
        );
    }
    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Radio,
        name: spec.label.to_owned(),
        bounds: rect,
        focused: spec.state.focused,
        disabled: false,
        checked: Some(spec.selected),
        invalid: false,
    });
}

/// Live Liquid Glass intensity preview strip inspired by macOS 27 Appearance.
pub fn draw_glass_preview(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    theme: Theme,
    appearance: Appearance,
) {
    if rect.2 <= 0 || rect.3 <= 0 {
        return;
    }
    let dark = theme.is_dark();
    let radius = Metrics::RADIUS_CARD;
    canvas.wallpaper_rounded(rect, radius, theme);

    let bar_h = 34;
    let bar_y = rect.1 + 12;
    let left_w = ((rect.2 - 36) / 3).clamp(64, 92);
    let left_pill = Rect(rect.0 + 14, bar_y, left_w, bar_h);
    let right_x = left_pill.0 + left_pill.2 + 10;
    let right_w = (rect.0 + rect.2 - 14 - right_x).max(60);
    let right_pill = Rect(right_x, bar_y, right_w, bar_h);

    let glass_style = |r: i32| {
        GlassStyle {
            radius: r,
            tint: if dark {
                Color(38, 38, 38)
            } else {
                Color(250, 250, 250)
            },
            alpha: if dark { 184 } else { 188 },
            blur: 10,
            elevated: true,
            reduced_transparency: appearance.reduced_transparency,
            refraction: true,
            pointer: None,
            shadow: ShadowLevel::Subtle,
            sheen_intensity: 76,
        }
        .with_appearance(appearance)
    };

    canvas.glass_surface(left_pill, glass_style(bar_h / 2), theme);
    canvas.icon(
        Rect(left_pill.0 + 12, left_pill.1 + 9, 16, 16),
        UiIcon::ChevronLeft,
        theme.text,
    );
    if left_pill.2 >= 68 {
        canvas.icon(
            Rect(left_pill.0 + left_pill.2 - 28, left_pill.1 + 9, 16, 16),
            UiIcon::More,
            theme.text,
        );
    }

    canvas.glass_surface(right_pill, glass_style(bar_h / 2), theme);
    canvas.icon(
        Rect(right_pill.0 + 12, right_pill.1 + 9, 15, 15),
        UiIcon::Search,
        theme.secondary,
    );
    if right_pill.2 >= 96 {
        canvas.rounded_aa(
            Rect(right_pill.0 + 34, right_pill.1 + 14, (right_pill.2 - 50).min(78), 6),
            3,
            theme.secondary,
            135,
        );
    }

    let dock_w = (rect.2 * 48 / 100).clamp(72, 168);
    let dock_rect = Rect(rect.0 + (rect.2 - dock_w) / 2, rect.1 + rect.3 - 28, dock_w, 20);
    canvas.glass_surface(dock_rect, glass_style(10), theme);
    let dot_count = 4;
    let step = (dock_rect.2 - 20) / dot_count;
    for i in 0..dot_count {
        let dot = Rect(dock_rect.0 + 12 + i * step, dock_rect.1 + 5, 10, 10);
        let col = match i {
            0 => theme.accent,
            1 => theme.success,
            2 => theme.warning,
            _ => theme.secondary,
        };
        canvas.rounded_aa(dot, 3, col, 225);
    }

    canvas.stroke_rounded(rect, radius, 1, theme.border);
}

pub struct WallpaperTileSpec<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub image: &'a crate::wallpaper::WallpaperImage,
    pub selected: bool,
    pub state: ControlState,
}

/// Selectable built-in wallpaper thumbnail tile with caption and focus state.
pub fn draw_wallpaper_tile(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &WallpaperTileSpec<'_>,
    theme: Theme,
) {
    let thumb_h = (rect.3 - 24).max(36);
    let thumb = Rect(rect.0, rect.1, rect.2, thumb_h);
    let radius = 8;
    canvas.wallpaper_preview_rounded(thumb, radius, spec.image);
    let border_col = if spec.selected {
        theme.accent
    } else if spec.state.hovered {
        theme.text.mix(theme.border, 55)
    } else {
        theme.border
    };
    canvas.stroke_rounded(thumb, radius, if spec.selected { 2 } else { 1 }, border_col);
    if spec.state.focused {
        draw_focus_ring(canvas, thumb, radius, theme);
    }
    if spec.selected {
        let badge = Rect(thumb.0 + thumb.2 - 22, thumb.1 + 6, 16, 16);
        canvas.rounded_aa(badge, 8, theme.accent_fill, 240);
        canvas.icon(Rect(badge.0 + 2, badge.1 + 2, 12, 12), UiIcon::Check, theme.on_accent);
    }
    canvas.text_centered(
        Rect(rect.0, thumb.1 + thumb.3 + 4, rect.2, 18),
        spec.label,
        if spec.selected {
            Face::InterfaceSemibold
        } else {
            Face::Interface
        },
        Metrics::FONT_CAPTION,
        if spec.selected {
            theme.text
        } else {
            theme.secondary
        },
    );
    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Radio,
        name: spec.label.to_owned(),
        bounds: rect,
        focused: spec.state.focused,
        disabled: spec.state.disabled,
        checked: Some(spec.selected),
        invalid: false,
    });
}

/// Grouped frosted-glass settings card container for overlays.
pub fn draw_settings_card(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    theme: Theme,
    appearance: Appearance,
) {
    let dark = theme.is_dark();
    let tint = theme.panel;
    canvas.glass_surface(
        rect,
        GlassStyle {
            radius: Metrics::RADIUS_CARD,
            tint,
            alpha: if dark { 216 } else { 228 },
            blur: 4,
            elevated: false,
            reduced_transparency: appearance.reduced_transparency,
            refraction: false,
            pointer: None,
            shadow: ShadowLevel::None,
            sheen_intensity: 0,
        }
        .with_appearance(appearance),
        theme,
    );
}

/// Hairline horizontal divider inside a `draw_settings_card` group.
pub fn draw_settings_divider(canvas: &mut Canvas<'_>, rect: Rect, theme: Theme) {
    let (color, alpha) = theme.separator_tint();
    canvas.alpha_fill(Rect(rect.0, rect.1, rect.2, 1), color, alpha);
}

/// Settings row: title + optional subtitle on the left, 62x26 switch on the right.
pub fn draw_switch_row(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    title: &str,
    subtitle: Option<&str>,
    spec: &ToggleSpec<'_>,
    theme: Theme,
) {
    let text_w = (rect.2 - 78).max(40);
    let ink = if spec.state.disabled {
        theme.secondary
    } else {
        theme.text
    };
    if let Some(sub) = subtitle {
        canvas.label(
            Rect(rect.0, rect.1 + 4, text_w, 20),
            title,
            Metrics::FONT_BODY,
            ink,
        );
        if rect.3 >= 58 {
            canvas.wrapped_text(
                Rect(rect.0, rect.1 + 25, text_w, rect.3 - 25),
                sub,
                Metrics::FONT_CAPTION,
                15,
                theme.secondary,
            );
        } else {
            canvas.label(
                Rect(rect.0, rect.1 + 24, text_w, 18),
                sub,
                Metrics::FONT_CAPTION,
                theme.secondary,
            );
        }
    } else {
        canvas.label(
            Rect(rect.0, rect.1, text_w, rect.3),
            title,
            Metrics::FONT_BODY,
            ink,
        );
    }

    let sw_rect = Rect(rect.0 + rect.2 - 62, rect.1 + (rect.3 - 26) / 2, 62, 26);
    let mut trailing = ToggleSpec {
        id: spec.id,
        label: "",
        checked: spec.checked,
        indeterminate: spec.indeterminate,
        progress: spec.progress,
        lift: spec.lift,
        state: spec.state,
    };
    // Avoid duplicate a11y nodes: push switch visual, then update its node with row title & bounds
    let before = a11y.nodes().len();
    trailing.state.disabled = spec.state.disabled;
    draw_switch(canvas, a11y, sw_rect, &trailing, theme);
    if a11y.nodes().len() > before {
        a11y.nodes.truncate(before);
    }
    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Switch,
        name: title.to_owned(),
        bounds: rect,
        focused: spec.state.focused,
        disabled: spec.state.disabled,
        checked: Some(spec.checked),
        invalid: false,
    });
}

pub struct PathBarItem<'a> {
    pub label: &'a str,
    pub icon: UiIcon,
    pub icon_color: Option<Color>,
}

/// Clickable Path Bar anchored along the bottom of a file browser pane.
pub fn draw_path_bar(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    base_id: WidgetId,
    items: &[PathBarItem<'_>],
    hovered_idx: Option<usize>,
    theme: Theme,
) -> Vec<(usize, Rect)> {
    let dark = theme.is_dark();
    canvas.alpha_fill(
        Rect(rect.0, rect.1, rect.2, 1),
        if dark {
            Color(255, 255, 255)
        } else {
            Color(0, 0, 0)
        },
        if dark { 24 } else { 20 },
    );

    let mut out = Vec::with_capacity(items.len());
    let mut x = rect.0 + 8;
    let right_limit = rect.0 + rect.2 - 8;

    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            if x + 14 > right_limit {
                break;
            }
            canvas.icon(
                Rect(x, rect.1 + (rect.3 - 14) / 2, 14, 14),
                UiIcon::ChevronRight,
                theme.secondary,
            );
            x += 16;
        }
        let text_w = canvas
            .measure_text(item.label, Face::Interface, Metrics::FONT_CAPTION)
            .min(160);
        let pill_w = (24 + text_w + 8).min((right_limit - x).max(0));
        if pill_w < 28 {
            break;
        }
        let pill = Rect(x, rect.1 + 4, pill_w, (rect.3 - 8).max(18));
        let is_last = idx + 1 == items.len();
        if hovered_idx == Some(idx) {
            canvas.alpha_rounded(
                pill,
                6,
                if dark {
                    Color(255, 255, 255)
                } else {
                    Color(0, 0, 0)
                },
                if dark { 24 } else { 14 },
            );
        }
        canvas.icon(
            Rect(pill.0 + 4, pill.1 + (pill.3 - 14) / 2, 14, 14),
            item.icon,
            item.icon_color.unwrap_or(if is_last {
                theme.accent
            } else {
                theme.secondary
            }),
        );
        let avail = (pill.2 - 24).max(10);
        let shown = ellipsize(
            canvas,
            item.label,
            avail,
            Face::Interface,
            Metrics::FONT_CAPTION,
        );
        canvas.label(
            Rect(pill.0 + 22, pill.1, avail, pill.3),
            &shown,
            Metrics::FONT_CAPTION,
            if is_last { theme.text } else { theme.secondary },
        );
        a11y.push(A11yNode {
            id: WidgetId(base_id.0 + idx as u64),
            role: Role::Button,
            name: item.label.to_owned(),
            bounds: pill,
            focused: false,
            disabled: false,
            checked: Some(is_last),
            invalid: false,
        });
        out.push((idx, pill));
        x += pill_w + 2;
    }
    out
}

pub struct ModalSpec<'a> {
    pub id: WidgetId,
    pub close_id: WidgetId,
    pub title: &'a str,
    pub subtitle: Option<&'a str>,
    pub width: i32,
    pub height: i32,
    pub pointer: Option<(i32, i32)>,
    pub close_hovered: bool,
}

pub struct ModalLayout {
    pub card: Rect,
    pub close_rect: Rect,
    pub body_rect: Rect,
    pub footer_rect: Rect,
}

/// Shared frosted modal container for form and conflict panels.
pub fn draw_modal(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    spec: &ModalSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> ModalLayout {
    let (win_w, win_h) = canvas.logical_size();
    let dark = theme.is_dark();
    canvas.alpha_fill(
        Rect(0, 0, win_w, win_h),
        Color(0, 0, 0),
        if dark { 125 } else { 68 },
    );

    let card_w = spec.width.min(win_w - 32).max(280);
    let card_h = spec.height.min(win_h - 32).max(160);
    let card = Rect(0, 0, win_w, win_h).center_in(card_w, card_h);

    canvas.glass_surface(
        card,
        GlassStyle {
            radius: Metrics::RADIUS_DIALOG,
            tint: if dark {
                Color(32, 33, 38)
            } else {
                Color(251, 251, 254)
            },
            alpha: if dark { 232 } else { 238 },
            blur: 14,
            elevated: true,
            reduced_transparency: appearance.reduced_transparency,
            refraction: true,
            pointer: spec.pointer,
            shadow: ShadowLevel::Overlay,
            sheen_intensity: 85,
        }
        .with_appearance(appearance),
        theme,
    );

    let close_rect = Rect(card.0 + card.2 - 44, card.1 + 14, 28, 28);
    canvas.alpha_rounded(
        close_rect,
        14,
        if dark {
            Color(255, 255, 255)
        } else {
            Color(0, 0, 0)
        },
        if spec.close_hovered {
            if dark { 38 } else { 24 }
        } else if dark {
            20
        } else {
            12
        },
    );
    canvas.icon(close_rect, UiIcon::Close, theme.secondary);

    canvas.label(
        Rect(card.0 + 22, card.1 + 16, (card.2 - 74).max(80), 24),
        spec.title,
        Metrics::FONT_TITLE,
        theme.text,
    );
    let mut body_top = card.1 + 48;
    if let Some(sub) = spec.subtitle {
        canvas.wrapped_text(
            Rect(card.0 + 22, body_top, (card.2 - 44).max(80), 40),
            sub,
            Metrics::FONT_SECONDARY,
            18,
            theme.secondary,
        );
        body_top += 42;
    }

    let footer_h = Metrics::CONTROL_LARGE;
    let footer_rect = Rect(
        card.0 + 22,
        card.1 + card.3 - footer_h - 18,
        (card.2 - 44).max(80),
        footer_h,
    );
    let body_rect = Rect(
        card.0 + 22,
        body_top,
        (card.2 - 44).max(80),
        (footer_rect.1 - body_top - 12).max(20),
    );

    a11y.push(A11yNode {
        id: spec.close_id,
        role: Role::Button,
        name: "Close".to_owned(),
        bounds: close_rect,
        focused: false,
        disabled: false,
        checked: None,
        invalid: false,
    });
    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Dialog,
        name: spec.title.to_owned(),
        bounds: card,
        focused: true,
        disabled: false,
        checked: None,
        invalid: false,
    });

    ModalLayout {
        card,
        close_rect,
        body_rect,
        footer_rect,
    }
}

/// Lock Screen / Login Window top clock & date display over wallpaper.
pub fn draw_lock_clock(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    time_text: &str,
    date_text: &str,
    _theme: Theme,
) {
    let date_h = if date_text.is_empty() { 0 } else { 28 };
    let time_size = (rect.3 - date_h - 6).clamp(34, 120) as u16;
    let date_size = if rect.3 >= 128 { 19 } else { 16 };
    let ink = Color(232, 245, 255);
    for (text, face, size, y, height) in [
        (date_text, Face::Interface, date_size, rect.1, date_h),
        (
            time_text,
            Face::Mono,
            time_size,
            rect.1 + date_h,
            rect.3 - date_h,
        ),
    ] {
        if text.is_empty() {
            continue;
        }
        let width = canvas.measure_text(text, face, size);
        let x = rect.0 + (rect.2 - width) / 2;
        canvas.text_alpha(
            Rect(x, y + 2, width + 4, height),
            text,
            face,
            size,
            Color(6, 13, 24),
            165,
        );
        canvas.text_alpha(Rect(x, y, width + 4, height), text, face, size, ink, 244);
    }
}

pub struct CenterTileSpec<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub subtitle: &'a str,
    pub icon: UiIcon,
    pub checked: bool,
    pub state: ControlState,
}

pub fn draw_center_tile(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &CenterTileSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) {
    let state = spec.state;
    let radius = Metrics::RADIUS_CARD;
    draw_settings_card(canvas, rect, theme, appearance);
    if !state.disabled {
        let interaction = 22.0 * state.effective_hover() + 34.0 * state.effective_press();
        canvas.alpha_rounded(rect, radius, theme.text, interaction as u8);
        if state.focused {
            draw_focus_ring(canvas, rect, radius, theme);
        }
    }
    let icon_rect = Rect(rect.0 + 10, rect.1 + (rect.3 - 30) / 2, 30, 30);
    let selected = spec.checked && !state.disabled;
    let (fill, ink) = if selected {
        (theme.accent_fill, theme.on_accent)
    } else {
        (theme.highlight, theme.secondary)
    };
    canvas.rounded_aa(icon_rect, 15, fill, 255);
    canvas.icon(icon_rect, spec.icon, ink);

    let text_x = icon_rect.0 + icon_rect.2 + 8;
    let text_w = (rect.0 + rect.2 - text_x - 8).max(0);
    let ink = if state.disabled {
        theme.secondary
    } else {
        theme.text
    };
    if spec.subtitle.is_empty()
        && canvas.measure_text(spec.label, Face::Interface, Metrics::FONT_SECONDARY) > text_w
    {
        canvas.wrapped_text(
            Rect(text_x, rect.1 + (rect.3 - 34) / 2, text_w, 34),
            spec.label,
            Metrics::FONT_SECONDARY,
            17,
            ink,
        );
    } else if spec.subtitle.is_empty() {
        canvas.label(
            Rect(text_x, rect.1, text_w, rect.3),
            spec.label,
            Metrics::FONT_SECONDARY,
            ink,
        );
    } else {
        let y = rect.1 + (rect.3 - 34) / 2;
        canvas.label(
            Rect(text_x, y, text_w, 18),
            spec.label,
            Metrics::FONT_SECONDARY,
            ink,
        );
        canvas.label(
            Rect(text_x, y + 18, text_w, 16),
            spec.subtitle,
            Metrics::FONT_CAPTION,
            theme.secondary,
        );
    }
    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Switch,
        name: spec.label.to_owned(),
        bounds: rect,
        focused: state.focused,
        disabled: state.disabled,
        checked: Some(spec.checked),
        invalid: false,
    });
}

pub const POPOVER_RADIUS: i32 = 18;
pub const PANEL_POPOVER_TOP: i32 = PANEL_HEIGHT + 5;
pub const PANEL_POPOVER_MARGIN: i32 = 12;
pub const POPOVER_PADDING: i32 = 10;
pub const POPOVER_HEADER_HEIGHT: i32 = 30;

/// The compositor supplies the blurred scene for panel overlays.
fn popover_style(
    radius: i32,
    pointer: Option<(i32, i32)>,
    theme: Theme,
    appearance: Appearance,
) -> GlassStyle {
    let dark = theme.is_dark();
    GlassStyle {
        radius,
        tint: if dark {
            Color(34, 34, 34)
        } else {
            Color(248, 248, 248)
        },
        alpha: appearance.effective_glass_alpha(if dark { 188 } else { 208 }),
        blur: 0,
        elevated: true,
        reduced_transparency: appearance.reduced_transparency,
        refraction: false,
        pointer,
        shadow: ShadowLevel::Overlay,
        sheen_intensity: 88,
    }
}

pub struct PopoverSpec<'a> {
    pub id: WidgetId,
    pub name: &'a str,
    pub pointer: Option<(i32, i32)>,
}

/// Liquid Glass menu-bar popover surface (Wi-Fi, Battery, Sound, Text Input).
pub fn draw_popover(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &PopoverSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> Rect {
    draw_popover_glass(canvas, a11y, rect, spec, theme, appearance, false)
}

pub fn draw_popover_glass(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &PopoverSpec<'_>,
    theme: Theme,
    appearance: Appearance,
    compositor_glass: bool,
) -> Rect {
    canvas.dock_glass_surface(
        rect,
        POPOVER_RADIUS,
        None,
        DockGlassSurface::Menu,
        None,
        appearance,
        compositor_glass,
    );
    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Menu,
        name: spec.name.to_owned(),
        bounds: rect,
        focused: false,
        disabled: false,
        checked: None,
        invalid: false,
    });
    let _ = theme;
    rect.inset(POPOVER_PADDING, POPOVER_PADDING)
}

pub fn draw_popover_header(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    title: &str,
    value: Option<&str>,
    theme: Theme,
) {
    let inner = rect.inset(6, 0);
    let title_rect = if let Some(value) = value {
        let width = canvas
            .measure_text(value, Face::Interface, Metrics::FONT_SECONDARY)
            .min(inner.2 / 2);
        let (title_rect, value_rect) = inner.split_right(width, 8);
        canvas.label(value_rect, value, Metrics::FONT_SECONDARY, theme.secondary);
        title_rect
    } else {
        inner
    };
    canvas.label(title_rect, title, Metrics::FONT_BODY, theme.text);
}

pub fn draw_popover_divider(canvas: &mut Canvas<'_>, x: i32, y: i32, width: i32, theme: Theme) {
    let (color, alpha) = theme.separator_tint();
    canvas.alpha_fill(Rect(x + 2, y, (width - 4).max(0), 1), color, alpha);
}

pub fn draw_popover_section(canvas: &mut Canvas<'_>, rect: Rect, text: &str, theme: Theme) {
    canvas.label(
        Rect(rect.0 + 6, rect.1, (rect.2 - 12).max(0), rect.3),
        text,
        Metrics::FONT_CAPTION,
        theme.secondary,
    );
}

/// Compact 38×22 menu-bar toggle switch (blue accent when ON, neutral when OFF).
pub fn draw_popover_switch(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &ToggleSpec<'_>,
    theme: Theme,
) {
    let track = Rect(
        rect.0 + (rect.2 - 38).max(0) / 2,
        rect.1 + (rect.3 - 22) / 2,
        38,
        22,
    );
    let state = spec.state;
    let t = spec
        .progress
        .unwrap_or(if spec.checked { 1.0 } else { 0.0 })
        .clamp(0.0, 1.0);
    if state.focused && !state.disabled {
        draw_focus_ring(canvas, track, 11, theme);
    }
    let off = if theme.is_dark() {
        Color(120, 120, 120)
    } else {
        Color(134, 134, 134)
    };
    let on = if state.disabled { off } else { theme.accent };
    let track_color = mix_color(off, on, t);
    let track_alpha = lerp(100.0, 255.0, t).round() as u8;
    canvas.rounded_aa(track, 11, track_color, track_alpha);

    let thumb_w = 21;
    let thumb_h = 18;
    let travel = (track.2 - thumb_w - 4) as f32;
    let thumb_x = track.0 + 2 + (t * travel).round() as i32;
    let thumb_y = track.1 + 2;
    let thumb = Rect(thumb_x, thumb_y, thumb_w, thumb_h);
    canvas.shadow_level(thumb, 9, ShadowLevel::Subtle, 0.7, theme);
    canvas.rounded_aa(
        thumb,
        9,
        if state.disabled {
            theme.panel
        } else {
            Color(255, 255, 255)
        },
        252,
    );

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Switch,
        name: spec.label.to_owned(),
        bounds: track,
        focused: state.focused && !state.disabled,
        disabled: state.disabled,
        checked: Some(spec.checked),
        invalid: false,
    });
}

pub struct PopoverRowSpec<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub icon: Option<UiIcon>,
    pub badge_text: Option<&'a str>,
    pub badge_active: bool,
    pub badge_warning: bool,
    pub trailing_icon: Option<UiIcon>,
    pub trailing_text: Option<&'a str>,
    pub muted: bool,
    pub state: ControlState,
}

/// Flat menu-popover row with rounded hover pill, optional 26×26 circular icon badge,
/// and optional trailing padlock / chevron / checkmark.
pub fn draw_popover_row(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &PopoverRowSpec<'_>,
    theme: Theme,
) {
    let state = spec.state;
    let radius = 8;
    if !state.disabled {
        let hover_col = if theme.is_dark() {
            Color(255, 255, 255)
        } else {
            Color(0, 0, 0)
        };
        let alpha = if state.pressed {
            if theme.is_dark() { 50 } else { 32 }
        } else if state.hovered || state.focused {
            if theme.is_dark() { 34 } else { 20 }
        } else {
            0
        };
        if alpha > 0 {
            canvas.alpha_rounded(rect, radius, hover_col, alpha);
        }
        if state.focused {
            canvas.stroke_rounded(rect.inset(1, 1), radius - 1, 2, theme.accent);
        }
    }

    let mut x = rect.0 + 6;
    if let Some(icon) = spec.icon {
        let badge = Rect(x, rect.1 + (rect.3 - 26) / 2, 26, 26);
        let (fill, fill_a, icon_ink) = if spec.badge_active && !state.disabled {
            (theme.accent_fill, 255, theme.on_accent)
        } else if spec.badge_warning && !state.disabled {
            (theme.warning, 255, Color(26, 26, 26))
        } else if theme.is_dark() {
            (Color(255, 255, 255), 32, theme.text)
        } else {
            (Color(0, 0, 0), 20, theme.text)
        };
        canvas.rounded_aa(badge, 13, fill, fill_a);
        canvas.icon(
            badge,
            icon,
            if state.disabled {
                theme.secondary
            } else {
                icon_ink
            },
        );
        x += 34;
    } else if let Some(code) = spec.badge_text {
        let badge = Rect(x, rect.1 + (rect.3 - 20) / 2, 26, 20);
        let border = if spec.badge_active {
            theme.accent
        } else {
            theme.secondary
        };
        if spec.badge_active {
            canvas.rounded_aa(badge, 5, theme.accent_fill, 255);
            canvas.text_centered(badge, code, Face::Interface, 10, theme.on_accent);
        } else {
            canvas.stroke_rounded(badge, 5, 1, border);
            canvas.text_centered(badge, code, Face::Interface, 10, theme.text);
        }
        x += 34;
    }

    let mut right_edge = rect.0 + rect.2 - 6;
    if let Some(trailing) = spec.trailing_icon {
        let icon_rect = Rect(right_edge - 16, rect.1 + (rect.3 - 16) / 2, 16, 16);
        let trailing_ink = if trailing == UiIcon::Check {
            theme.accent
        } else {
            theme.secondary
        };
        canvas.icon(icon_rect, trailing, trailing_ink);
        right_edge -= 22;
    }
    if let Some(text) = spec.trailing_text {
        let tw = canvas.measure_text(text, Face::Interface, Metrics::FONT_CAPTION);
        canvas.label(
            Rect(right_edge - tw, rect.1, tw, rect.3),
            text,
            Metrics::FONT_CAPTION,
            theme.secondary,
        );
        right_edge -= tw + 8;
    }

    let ink = if state.disabled || spec.muted {
        theme.secondary
    } else {
        theme.text
    };
    canvas.label(
        Rect(x, rect.1, (right_edge - x).max(0), rect.3),
        spec.label,
        Metrics::FONT_SECONDARY,
        ink,
    );

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::MenuItem,
        name: spec.label.to_owned(),
        bounds: rect,
        focused: state.focused && !state.disabled,
        disabled: state.disabled,
        checked: (spec.badge_active || spec.badge_warning).then_some(true),
        invalid: false,
    });
}

pub struct PillSliderSpec<'a> {
    pub id: WidgetId,
    pub label: &'a str,
    pub value: f32,
    pub left_icon: Option<UiIcon>,
    pub right_icon: Option<UiIcon>,
    pub state: ControlState,
}

pub fn pill_slider_track(rect: Rect, has_left: bool, has_right: bool) -> Rect {
    let left_pad = if has_left { 24 } else { 2 };
    let right_pad = if has_right { 24 } else { 2 };
    let track_h = 6;
    Rect(
        rect.0 + left_pad,
        rect.1 + (rect.3 - track_h) / 2,
        (rect.2 - left_pad - right_pad).max(12),
        track_h,
    )
}

pub fn pill_slider_value_from_x(track: Rect, x: i32) -> f32 {
    if track.2 <= 1 {
        return 0.0;
    }
    ((x - track.0) as f32 / track.2 as f32).clamp(0.0, 1.0)
}

/// Slim Control Center / Sound horizontal pill slider (bright white fill, no bulky knob).
pub fn draw_pill_slider(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &PillSliderSpec<'_>,
    theme: Theme,
) {
    let dark = theme.is_dark();
    let state = spec.state;
    let progress = spec.value.clamp(0.0, 1.0);
    let icon_ink = if state.disabled {
        theme.secondary
    } else if dark {
        Color(235, 235, 240)
    } else {
        theme.text
    };

    if let Some(left) = spec.left_icon {
        canvas.icon(
            Rect(rect.0, rect.1 + (rect.3 - 16) / 2, 16, 16),
            left,
            icon_ink,
        );
    }
    if let Some(right) = spec.right_icon {
        canvas.icon(
            Rect(rect.0 + rect.2 - 16, rect.1 + (rect.3 - 16) / 2, 16, 16),
            right,
            icon_ink,
        );
    }

    let track = pill_slider_track(rect, spec.left_icon.is_some(), spec.right_icon.is_some());
    let rail_h = if state.pressed { 8 } else { 6 };
    let rail = Rect(track.0, rect.1 + (rect.3 - rail_h) / 2, track.2, rail_h);
    let r = rail_h / 2;

    if state.focused && !state.disabled {
        draw_focus_ring(canvas, rail.inset(-3, -3), r + 3, theme);
    }

    let rail_col = if dark {
        Color(255, 255, 255)
    } else {
        Color(0, 0, 0)
    };
    canvas.alpha_rounded(rail, r, rail_col, if state.disabled { 22 } else { 44 });

    let fill_w = ((rail.2 as f32) * progress).round() as i32;
    if fill_w > 0 {
        let clamped_w = fill_w.max(rail_h).min(rail.2);
        let fill_col = if state.disabled {
            theme.secondary
        } else if dark {
            Color(255, 255, 255)
        } else {
            theme.accent
        };
        canvas.rounded_aa(Rect(rail.0, rail.1, clamped_w, rail_h), r, fill_col, 252);
    }

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Slider,
        name: spec.label.to_owned(),
        bounds: rail,
        focused: state.focused && !state.disabled,
        disabled: state.disabled,
        checked: None,
        invalid: false,
    });
}

/// Tall frosted Control Center container (no title bar, concentric rounded corners).
pub fn draw_cc_surface(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &PopoverSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> Rect {
    draw_cc_surface_glass(canvas, a11y, rect, spec, theme, appearance, false)
}

pub fn draw_cc_surface_glass(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &PopoverSpec<'_>,
    theme: Theme,
    appearance: Appearance,
    compositor_glass: bool,
) -> Rect {
    canvas.dock_glass_surface(
        rect,
        POPOVER_RADIUS,
        None,
        DockGlassSurface::Menu,
        None,
        appearance,
        compositor_glass,
    );
    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Sheet,
        name: spec.name.to_owned(),
        bounds: rect,
        focused: false,
        disabled: false,
        checked: None,
        invalid: false,
    });
    let _ = theme;
    Rect(
        rect.0 + 14,
        rect.1 + 14,
        (rect.2 - 28).max(0),
        (rect.3 - 28).max(0),
    )
}

fn draw_cc_module_bg(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    radius: i32,
    active_solid: bool,
    state: ControlState,
    theme: Theme,
    appearance: Appearance,
) {
    let dark = theme.is_dark();
    if active_solid && !state.disabled {
        let (fill, alpha) = if dark {
            (Color(255, 255, 255), 248)
        } else {
            (theme.accent_fill, 245)
        };
        canvas.rounded_aa(rect, radius, fill, alpha);
    } else if appearance.reduced_transparency {
        canvas.rounded_aa(rect, radius, theme.panel, 255);
        canvas.stroke_rounded(rect, radius, 1, theme.border);
    } else {
        let (fill, alpha) = if dark {
            (Color(22, 22, 22), 152)
        } else {
            (Color(255, 255, 255), 210)
        };
        canvas.rounded_aa(rect, radius, fill, alpha);
        canvas.stroke_rounded(
            rect,
            radius,
            1,
            if dark {
                Color(255, 255, 255).mix(Color(22, 22, 22), 215)
            } else {
                Color(0, 0, 0).mix(Color(255, 255, 255), 232)
            },
        );
    }

    if !state.disabled {
        let interaction = 22.0 * state.effective_hover() + 34.0 * state.effective_press();
        if interaction > 0.5 {
            let tint = if active_solid && dark {
                Color(0, 0, 0)
            } else {
                theme.text
            };
            canvas.alpha_rounded(rect, radius, tint, interaction as u8);
        }
        if state.focused {
            canvas.stroke_rounded(rect.inset(1, 1), radius - 1, 2, theme.accent);
        }
    }
}

/// 2×1 full-pill Control Center module (Wi-Fi, Bluetooth, Focus).
pub fn draw_cc_pill_tile(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &CenterTileSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) {
    let dark = theme.is_dark();
    let state = spec.state;
    let radius = rect.3 / 2;
    draw_cc_module_bg(canvas, rect, radius, false, state, theme, appearance);

    let badge_side = (rect.3 - 16).clamp(28, 36);
    let icon_rect = Rect(
        rect.0 + 9,
        rect.1 + (rect.3 - badge_side) / 2,
        badge_side,
        badge_side,
    );
    let selected = spec.checked && !state.disabled;
    let (fill, fill_a, icon_ink) = if selected {
        if dark {
            // Dark Control Center active state: white circle with accent icon.
            (Color(255, 255, 255), 252, theme.accent)
        } else {
            (theme.accent_fill, 255, theme.on_accent)
        }
    } else if dark {
        (Color(255, 255, 255), 34, theme.text)
    } else {
        (Color(0, 0, 0), 20, theme.secondary)
    };
    canvas.rounded_aa(icon_rect, badge_side / 2, fill, fill_a);
    canvas.icon(
        icon_rect,
        spec.icon,
        if state.disabled {
            theme.secondary
        } else {
            icon_ink
        },
    );

    let text_x = icon_rect.0 + icon_rect.2 + 9;
    let text_w = (rect.0 + rect.2 - text_x - 10).max(0);
    let ink = if state.disabled {
        theme.secondary
    } else {
        theme.text
    };
    if spec.subtitle.is_empty() {
        canvas.label(
            Rect(text_x, rect.1, text_w, rect.3),
            spec.label,
            Metrics::FONT_SECONDARY,
            ink,
        );
    } else {
        let y = rect.1 + (rect.3 - 32) / 2;
        canvas.label(
            Rect(text_x, y, text_w, 17),
            spec.label,
            Metrics::FONT_SECONDARY,
            ink,
        );
        canvas.label(
            Rect(text_x, y + 17, text_w, 15),
            spec.subtitle,
            Metrics::FONT_CAPTION,
            theme.secondary,
        );
    }

    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Switch,
        name: spec.label.to_owned(),
        bounds: rect,
        focused: state.focused && !state.disabled,
        disabled: state.disabled,
        checked: Some(spec.checked),
        invalid: false,
    });
}

pub struct CcCircleSpec<'a> {
    pub id: WidgetId,
    pub name: &'a str,
    pub icon: UiIcon,
    pub active: bool,
    pub state: ControlState,
}

/// 1×1 circular Control Center button (Dark Mode, Screenshot, Window Overview, Screen Mirroring).
pub fn draw_cc_circle_button(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &CcCircleSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) {
    let dark = theme.is_dark();
    let radius = rect.2.min(rect.3) / 2;
    draw_cc_module_bg(
        canvas,
        rect,
        radius,
        spec.active,
        spec.state,
        theme,
        appearance,
    );
    let icon_ink = if spec.state.disabled {
        theme.secondary
    } else if spec.active {
        if dark {
            Color(22, 22, 22)
        } else {
            theme.on_accent
        }
    } else {
        theme.text
    };
    canvas.icon(rect, spec.icon, icon_ink);
    a11y.push(A11yNode {
        id: spec.id,
        role: Role::Button,
        name: spec.name.to_owned(),
        bounds: rect,
        focused: spec.state.focused && !spec.state.disabled,
        disabled: spec.state.disabled,
        checked: Some(spec.active),
        invalid: false,
    });
}

/// Full-capsule Control Center card container (for Display / Sound sliders and Now Playing).
pub fn draw_cc_card(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    radius: i32,
    theme: Theme,
    appearance: Appearance,
) {
    draw_cc_module_bg(
        canvas,
        rect,
        radius,
        false,
        ControlState::default(),
        theme,
        appearance,
    );
}

pub const NOTIFICATION_CARD_RADIUS: i32 = 18;
pub const NOTIFICATION_WIDGET_RADIUS: i32 = 22;

/// Liquid Glass card surface for notification banners, stacked cards, and widgets.
/// When `compositor_glass` is true on a live GLES surface, leaves the interior
/// transparent so the compositor renders the GPU refraction/blur/rim once.
pub fn draw_notification_surface_glass(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    radius: i32,
    theme: Theme,
    appearance: Appearance,
    compositor_glass: bool,
) {
    let _ = theme;
    canvas.dock_glass_surface(
        rect,
        radius.min(rect.2 / 2).min(rect.3 / 2),
        None,
        DockGlassSurface::Menu,
        None,
        appearance,
        compositor_glass,
    );
}

pub fn draw_notification_surface(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    theme: Theme,
    appearance: Appearance,
) {
    draw_notification_surface_glass(
        canvas,
        rect,
        NOTIFICATION_CARD_RADIUS,
        theme,
        appearance,
        false,
    );
}

pub fn notification_clear_bounds(rect: Rect) -> Rect {
    Rect(rect.0 + rect.2 - 96, rect.1 + 2, 96, (rect.3 - 4).max(24))
}

pub struct NotificationHeaderSpec<'a> {
    pub title: &'a str,
    pub clear: Option<(WidgetId, &'a str, ControlState)>,
}

/// Renders a clean macOS-style floating notification section header (no heavy box
/// or vertical accent bar) with a frosted glass "Clear All" pill on the right.
pub fn draw_notification_header(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &NotificationHeaderSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> Option<(Rect, i32)> {
    let right = if spec.clear.is_some() { 104 } else { 0 };
    if !spec.title.is_empty() {
        let title_r = Rect(rect.0 + 4, rect.1, (rect.2 - right - 4).max(0), rect.3);
        // Floating section text sits directly over the desktop wallpaper: render
        // crisp white text with a soft dark shadow for contrast in both themes.
        canvas.label_alpha(
            Rect(title_r.0, title_r.1 + 1, title_r.2, title_r.3),
            spec.title,
            Metrics::FONT_SECONDARY,
            Color(0, 0, 0),
            155,
        );
        canvas.label_semibold(
            title_r,
            spec.title,
            Metrics::FONT_SECONDARY,
            Color(246, 248, 252),
        );
    }
    if let Some((id, label, state)) = spec.clear {
        let button = notification_clear_bounds(rect);
        let pill = button.inset(0, 1);
        draw_glass_pill_button(canvas, a11y, id, pill, label, state, theme, appearance);
    }
    None
}

/// Renders a floating macOS group header above an expanded notification stack:
/// app name on the left, frosted "Show Less" pill and circular "×" on the right.
#[allow(clippy::too_many_arguments)]
pub fn draw_notification_group_header(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    title: &str,
    collapse: (WidgetId, &str, ControlState),
    dismiss_group: Option<(WidgetId, &str, ControlState)>,
    theme: Theme,
    appearance: Appearance,
) {
    let dismiss_w = if dismiss_group.is_some() { 30 } else { 0 };
    let pill_w = (canvas.measure_text(collapse.1, Face::Interface, Metrics::FONT_CAPTION) + 22)
        .clamp(78, 126);
    let title_w = (rect.2 - pill_w - dismiss_w - 10).max(0);
    if !title.is_empty() && title_w > 16 {
        let title_r = Rect(rect.0 + 4, rect.1, title_w, rect.3);
        canvas.label_alpha(
            Rect(title_r.0, title_r.1 + 1, title_r.2, title_r.3),
            title,
            Metrics::FONT_SECONDARY,
            Color(0, 0, 0),
            155,
        );
        canvas.label_semibold(
            title_r,
            title,
            Metrics::FONT_SECONDARY,
            Color(246, 248, 252),
        );
    }
    let collapse_r = Rect(
        rect.0 + rect.2 - dismiss_w - pill_w,
        rect.1 + (rect.3 - 24) / 2,
        pill_w,
        24,
    );
    draw_glass_pill_button(
        canvas, a11y, collapse.0, collapse_r, collapse.1, collapse.2, theme, appearance,
    );
    if let Some((id, label, state)) = dismiss_group {
        let close_r = Rect(rect.0 + rect.2 - 24, rect.1 + (rect.3 - 24) / 2, 24, 24);
        draw_glass_close_badge(canvas, a11y, id, close_r, label, state, theme, appearance);
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_glass_pill_button(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    id: WidgetId,
    pill: Rect,
    label: &str,
    state: ControlState,
    theme: Theme,
    appearance: Appearance,
) {
    let dark = theme.is_dark();
    let r = pill.3 / 2;
    let (fill, alpha) = if appearance.reduced_transparency {
        (
            theme
                .panel
                .mix(theme.text, if state.hovered { 28 } else { 14 }),
            255,
        )
    } else if dark {
        (
            Color(54, 56, 66),
            if state.pressed {
                235
            } else if state.hovered {
                215
            } else {
                182
            },
        )
    } else {
        (
            Color(246, 248, 252),
            if state.pressed {
                240
            } else if state.hovered {
                225
            } else {
                196
            },
        )
    };
    canvas.shadow_level(pill, r, ShadowLevel::Subtle, 0.7, theme);
    canvas.rounded_aa(pill, r, fill, alpha);
    canvas.alpha_stroke_rounded(
        pill,
        r,
        1,
        if dark {
            Color(255, 255, 255)
        } else {
            Color(0, 0, 0)
        },
        if dark { 42 } else { 22 },
    );
    canvas.text_centered(
        pill.inset(8, 0),
        label,
        Face::Interface,
        Metrics::FONT_CAPTION,
        if state.disabled {
            theme.secondary
        } else {
            theme.text
        },
    );
    if state.focused && !state.disabled {
        draw_focus_ring(canvas, pill, r, theme);
    }
    a11y.push(A11yNode {
        id,
        role: Role::Button,
        name: label.to_owned(),
        bounds: pill,
        focused: state.focused,
        disabled: state.disabled,
        checked: None,
        invalid: false,
    });
}

#[allow(clippy::too_many_arguments)]
fn draw_glass_close_badge(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    id: WidgetId,
    badge: Rect,
    label: &str,
    state: ControlState,
    theme: Theme,
    appearance: Appearance,
) {
    let dark = theme.is_dark();
    let r = badge.2 / 2;
    let (fill, alpha) = if appearance.reduced_transparency {
        (
            theme
                .panel
                .mix(theme.text, if state.hovered { 32 } else { 18 }),
            255,
        )
    } else if dark {
        (
            Color(64, 66, 76),
            if state.pressed {
                245
            } else if state.hovered {
                232
            } else {
                214
            },
        )
    } else {
        (
            Color(246, 248, 252),
            if state.pressed {
                248
            } else if state.hovered {
                238
            } else {
                222
            },
        )
    };
    canvas.shadow_level(badge, r, ShadowLevel::Subtle, 0.85, theme);
    canvas.rounded_aa(badge, r, fill, alpha);
    canvas.alpha_stroke_rounded(
        badge,
        r,
        1,
        if dark {
            Color(255, 255, 255)
        } else {
            Color(0, 0, 0)
        },
        if dark { 54 } else { 26 },
    );
    if state.focused && !state.disabled {
        draw_focus_ring(canvas, badge, r, theme);
    }
    canvas.icon(badge, UiIcon::Close, theme.text);
    a11y.push(A11yNode {
        id,
        role: Role::Button,
        name: label.to_owned(),
        bounds: badge,
        focused: state.focused && !state.disabled,
        disabled: state.disabled,
        checked: None,
        invalid: false,
    });
}

/// Layered translucent stack cards peeking below a collapsed notification group.
pub fn draw_notification_stack(canvas: &mut Canvas<'_>, card: Rect, theme: Theme) {
    draw_notification_stack_depth(canvas, card, 2, theme, Appearance::default());
}

pub fn draw_notification_stack_depth(
    canvas: &mut Canvas<'_>,
    card: Rect,
    count: usize,
    theme: Theme,
    appearance: Appearance,
) {
    let dark = theme.is_dark();
    let layers: &[(i32, i32, i32, u8)] = if count >= 3 {
        &[(20, 13, 14, 108), (10, 7, 16, 148)]
    } else {
        &[(10, 7, 16, 148)]
    };
    let fill = if appearance.reduced_transparency {
        theme.panel
    } else if dark {
        Color(44, 46, 54)
    } else {
        Color(246, 248, 252)
    };
    let rim = if dark {
        Color(255, 255, 255)
    } else {
        Color(0, 0, 0)
    };
    for &(inset_x, drop_y, radius, alpha) in layers {
        let a = if appearance.reduced_transparency {
            255
        } else {
            alpha
        };
        let layer = Rect(
            card.0 + inset_x,
            card.1 + card.3 - radius - 4,
            (card.2 - inset_x * 2).max(24),
            radius + 4 + drop_y,
        );
        canvas.with_clip(
            Rect(card.0, card.1 + card.3, card.2, drop_y + 2),
            |canvas| {
                canvas.rounded_aa(layer, radius, fill, a);
                canvas.alpha_stroke_rounded(layer, radius, 1, rim, if dark { 42 } else { 24 });
            },
        );
    }
}

pub struct NotificationWidgetsSpec<'a> {
    pub time: &'a str,
    pub date: &'a str,
    pub time_label: &'a str,
    pub date_label: &'a str,
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub locale: &'a str,
    pub compositor_glass: bool,
}

fn days_in_month(year: i32, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if (year % 4 == 0 && year % 100 != 0) || year % 400 == 0 {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

/// Returns Monday=0..Sunday=6 for the 1st day of `(year, month)`.
fn first_weekday_monday(year: i32, month: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if month < 3 { year - 1 } else { year };
    let m = (month.clamp(1, 12) - 1) as usize;
    let sun0 = (y + y / 4 - y / 100 + y / 400 + T[m] + 1).rem_euclid(7) as u32;
    (sun0 + 6) % 7
}

fn month_header_name(locale: &str, month: u32) -> &'static str {
    let idx = (month.clamp(1, 12) - 1) as usize;
    if locale.starts_with("ru") {
        const RU: [&str; 12] = [
            "ЯНВАРЬ",
            "ФЕВРАЛЬ",
            "МАРТ",
            "АПРЕЛЬ",
            "МАЙ",
            "ИЮНЬ",
            "ИЮЛЬ",
            "АВГУСТ",
            "СЕНТЯБРЬ",
            "ОКТЯБРЬ",
            "НОЯБРЬ",
            "ДЕКАБРЬ",
        ];
        RU[idx]
    } else if locale.starts_with("uk") {
        const UK: [&str; 12] = [
            "СІЧЕНЬ",
            "ЛЮТИЙ",
            "БЕРЕЗЕНЬ",
            "КВІТЕНЬ",
            "ТРАВЕНЬ",
            "ЧЕРВЕНЬ",
            "ЛИПЕНЬ",
            "СЕРПЕНЬ",
            "ВЕРЕСЕНЬ",
            "ЖОВТЕНЬ",
            "ЛИСТОПАД",
            "ГРУДЕНЬ",
        ];
        UK[idx]
    } else {
        const EN: [&str; 12] = [
            "JANUARY",
            "FEBRUARY",
            "MARCH",
            "APRIL",
            "MAY",
            "JUNE",
            "JULY",
            "AUGUST",
            "SEPTEMBER",
            "OCTOBER",
            "NOVEMBER",
            "DECEMBER",
        ];
        EN[idx]
    }
}

fn weekday_initials(locale: &str) -> [&'static str; 7] {
    if locale.starts_with("ru") {
        ["П", "В", "С", "Ч", "П", "С", "В"]
    } else if locale.starts_with("uk") {
        ["П", "В", "С", "Ч", "П", "С", "Н"]
    } else {
        ["M", "T", "W", "T", "F", "S", "S"]
    }
}

pub fn notification_widget_rects(rect: Rect) -> [Rect; 2] {
    let gap = 12;
    let half = (rect.2 - gap) / 2;
    let clock = Rect(rect.0, rect.1, half, rect.3);
    let calendar = Rect(rect.0 + half + gap, rect.1, rect.2 - half - gap, rect.3);
    [clock, calendar]
}

/// Renders the two macOS-style square Liquid Glass widgets: Analog Clock + Monthly Calendar.
pub fn draw_notification_widgets(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    spec: &NotificationWidgetsSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) {
    let [clock, calendar] = notification_widget_rects(rect);
    let dark = theme.is_dark();

    draw_notification_surface_glass(
        canvas,
        clock,
        NOTIFICATION_WIDGET_RADIUS,
        theme,
        appearance,
        spec.compositor_glass,
    );
    draw_notification_surface_glass(
        canvas,
        calendar,
        NOTIFICATION_WIDGET_RADIUS,
        theme,
        appearance,
        spec.compositor_glass,
    );

    // Left widget: macOS Analog Clock
    let cx = clock.0 as f32 + clock.2 as f32 * 0.5;
    let cy = clock.1 as f32 + clock.3 as f32 * 0.5;
    let dial_r = (clock.2.min(clock.3) as f32 * 0.42).max(24.0);
    let dial_bg = if dark {
        Color(22, 24, 30)
    } else {
        Color(252, 253, 255)
    };
    canvas.circle_aa(cx, cy, dial_r, dial_bg, if dark { 215 } else { 225 });
    let tick_col = if dark {
        Color(235, 238, 245)
    } else {
        Color(32, 34, 40)
    };
    let minor_col = if dark {
        Color(142, 146, 156)
    } else {
        Color(148, 152, 160)
    };
    for i in 0..12 {
        let angle = (i as f32) * (std::f32::consts::TAU / 12.0) - std::f32::consts::FRAC_PI_2;
        let major = i % 3 == 0;
        let r_out = dial_r - 5.0;
        let r_in = dial_r - if major { 12.0 } else { 9.0 };
        canvas.capsule_line_aa(
            cx + angle.cos() * r_in,
            cy + angle.sin() * r_in,
            cx + angle.cos() * r_out,
            cy + angle.sin() * r_out,
            if major { 2.2 } else { 1.4 },
            if major { tick_col } else { minor_col },
            235,
        );
    }
    if dial_r >= 48.0 {
        let num_r = dial_r - 21.0;
        for (idx, txt) in [(0, "12"), (3, "3"), (6, "6"), (9, "9")] {
            let angle = (idx as f32) * (std::f32::consts::TAU / 12.0) - std::f32::consts::FRAC_PI_2;
            let nx = (cx + angle.cos() * num_r).round() as i32;
            let ny = (cy + angle.sin() * num_r).round() as i32;
            canvas.text_centered(
                Rect(nx - 12, ny - 8, 24, 16),
                txt,
                Face::Interface,
                11,
                tick_col,
            );
        }
    }
    let hour_frac = (spec.hour % 12) as f32 + (spec.minute % 60) as f32 / 60.0;
    let min_frac = (spec.minute % 60) as f32;
    let hour_angle = hour_frac * (std::f32::consts::TAU / 12.0) - std::f32::consts::FRAC_PI_2;
    let min_angle = min_frac * (std::f32::consts::TAU / 60.0) - std::f32::consts::FRAC_PI_2;
    let hand_col = if dark {
        Color(248, 250, 255)
    } else {
        Color(24, 26, 32)
    };
    canvas.capsule_line_aa(
        cx,
        cy,
        cx + hour_angle.cos() * (dial_r * 0.50),
        cy + hour_angle.sin() * (dial_r * 0.50),
        3.4,
        hand_col,
        255,
    );
    canvas.capsule_line_aa(
        cx,
        cy,
        cx + min_angle.cos() * (dial_r * 0.74),
        cy + min_angle.sin() * (dial_r * 0.74),
        2.4,
        hand_col,
        255,
    );
    canvas.circle_aa(cx, cy, 4.0, Color(255, 149, 0), 255);
    canvas.circle_aa(cx, cy, 1.8, dial_bg, 255);

    // Right widget: macOS Monthly Calendar
    let red = if dark {
        Color(255, 69, 58)
    } else {
        Color(255, 59, 48)
    };
    let pad_x = 13;
    let pad_y = 12;
    let month_title = month_header_name(spec.locale, spec.month);
    canvas.label_semibold(
        Rect(
            calendar.0 + pad_x,
            calendar.1 + pad_y,
            calendar.2 - pad_x * 2,
            16,
        ),
        month_title,
        11,
        red,
    );
    let inner_w = (calendar.2 - pad_x * 2).max(70);
    let col_w = inner_w as f32 / 7.0;
    let week_y = calendar.1 + pad_y + 20;
    let initials = weekday_initials(spec.locale);
    for (col, letter) in initials.iter().enumerate() {
        let cell_x = calendar.0 + pad_x + (col as f32 * col_w).round() as i32;
        let is_weekend = col >= 5;
        canvas.text_centered(
            Rect(cell_x, week_y, col_w.round() as i32, 14),
            letter,
            Face::Interface,
            10,
            if is_weekend {
                theme.secondary
            } else {
                theme.text
            },
        );
    }
    let grid_top = week_y + 16;
    let grid_h = (calendar.1 + calendar.3 - pad_y - grid_top).max(60);
    let row_h = (grid_h as f32 / 6.0).min(19.0);
    let first = first_weekday_monday(spec.year, spec.month);
    let total_days = days_in_month(spec.year, spec.month);
    for d in 1..=total_days {
        let slot = first + (d - 1);
        let row = slot / 7;
        let col = slot % 7;
        if row >= 6 {
            break;
        }
        let cell_x = calendar.0 + pad_x + (col as f32 * col_w).round() as i32;
        let cell_y = grid_top + (row as f32 * row_h).round() as i32;
        let cell = Rect(cell_x, cell_y, col_w.round() as i32, row_h.round() as i32);
        let day_txt = d.to_string();
        if d == spec.day {
            let r = (cell.2.min(cell.3) as f32 * 0.48).clamp(7.5, 10.0);
            canvas.circle_aa(
                cell.0 as f32 + cell.2 as f32 * 0.5,
                cell.1 as f32 + cell.3 as f32 * 0.5,
                r,
                red,
                255,
            );
            canvas.text_centered(cell, &day_txt, Face::Interface, 10, Color(255, 255, 255));
        } else {
            let ink = if col >= 5 {
                theme.secondary
            } else {
                theme.text
            };
            canvas.text_centered(cell, &day_txt, Face::Interface, 10, ink);
        }
    }
}

pub const NOTIFICATION_ACTION_HEIGHT: i32 = 38;

/// Button row inside an expanded card. Keep the click targets below the
/// default action and inside the curved corners of the shared surface.
pub fn notification_action_bounds(rect: Rect, count: i32, index: i32) -> Rect {
    let width = (rect.2 - 24 - (count - 1) * 8).max(0) / count.max(1);
    Rect(
        rect.0 + 12 + index * (width + 8),
        rect.1 + rect.3 - NOTIFICATION_ACTION_HEIGHT + 4,
        width,
        26,
    )
}

pub struct NotificationCardSpec<'a> {
    pub id: WidgetId,
    pub app: &'a str,
    pub summary: &'a str,
    pub body: &'a str,
    pub timestamp: Option<&'a str>,
    pub icon: Option<UiIcon>,
    pub badge: Option<AppBadgeKind>,
    pub icon_image: Option<&'a AppIconImage>,
    pub floating: bool,
    pub expanded: bool,
    pub compositor_glass: bool,
    pub dismiss_label: &'a str,
    pub dismiss_visible: bool,
    pub colorful_icon: bool,
    pub trailing_width: i32,
    pub dismiss_state: ControlState,
}

/// macOS-style floating circular dismiss button protruding over the top-left corner.
pub fn notification_dismiss_bounds(rect: Rect) -> Rect {
    Rect(rect.0 - 6, rect.1 - 6, 22, 22)
}

pub fn draw_notification_card(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &NotificationCardSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) {
    let dark = theme.is_dark();
    if spec.floating {
        draw_notification_surface_glass(
            canvas,
            rect,
            NOTIFICATION_CARD_RADIUS,
            theme,
            appearance,
            spec.compositor_glass,
        );
    } else {
        draw_settings_card(canvas, rect, theme, appearance);
    }

    let body_rect = if spec.expanded {
        Rect(rect.0, rect.1, rect.2, rect.3 - NOTIFICATION_ACTION_HEIGHT)
    } else {
        rect
    };

    // Subtle hairline separator above expanded action buttons.
    if spec.expanded {
        canvas.alpha_fill(
            Rect(rect.0 + 14, body_rect.1 + body_rect.3, rect.2 - 28, 1),
            if dark {
                Color(255, 255, 255)
            } else {
                Color(0, 0, 0)
            },
            if dark { 28 } else { 18 },
        );
    }

    let secondary = theme.secondary.mix(theme.text, if dark { 42 } else { 52 });
    let mut x = body_rect.0 + 12;
    let icon_size = 38;
    let has_icon = spec.icon_image.is_some() || spec.badge.is_some() || spec.icon.is_some();
    if has_icon {
        let icon_rect = Rect(
            x,
            body_rect.1 + (body_rect.3 - icon_size) / 2,
            icon_size,
            icon_size,
        );
        if let Some(img) = spec.icon_image {
            canvas.framed_app_icon(icon_rect, img, 1.0, theme);
        } else if let Some(badge) = spec.badge {
            let initial = spec.app.chars().next().unwrap_or('A');
            canvas.launcher_app_icon(icon_rect, badge, initial, 1.0, theme);
        } else if let Some(icon) = spec.icon {
            match icon {
                UiIcon::Folder | UiIcon::Terminal | UiIcon::Settings => {
                    canvas.app_icon(icon_rect, icon, theme)
                }
                _ => {
                    let (tint, glyph) = if dark {
                        (Color(30, 84, 152), Color(236, 245, 255))
                    } else {
                        (Color(26, 118, 255), Color(255, 255, 255))
                    };
                    canvas.rounded_aa(icon_rect, 10, tint, 245);
                    canvas.icon(icon_rect.inset(4, 4), icon, glyph);
                }
            }
        }
        x += icon_size + 11;
    }

    let right_limit = body_rect.0 + body_rect.2 - 14 - spec.trailing_width;
    let mut title_right = right_limit;
    let top_y = body_rect.1 + 12;
    if let Some(ts) = spec.timestamp {
        let tw = canvas.measure_text(ts, Face::Interface, Metrics::FONT_CAPTION);
        canvas.label(
            Rect(right_limit - tw, top_y + 1, tw, 16),
            ts,
            Metrics::FONT_CAPTION,
            secondary,
        );
        title_right -= tw + 8;
    }

    let headline = if !spec.summary.is_empty() {
        spec.summary
    } else {
        spec.app
    };
    let subtitle = if !spec.body.is_empty() {
        spec.body
    } else if !spec.summary.is_empty() {
        spec.app
    } else {
        ""
    };

    let title_width = (title_right - x).max(0);
    canvas.label_semibold(
        Rect(x, top_y, title_width, 19),
        headline,
        Metrics::FONT_BODY,
        theme.text,
    );
    if !subtitle.is_empty() {
        let body = Rect(
            x,
            top_y + 20,
            (body_rect.0 + body_rect.2 - x - 14).max(0),
            (body_rect.3 - 36).max(0),
        );
        canvas.wrapped_text(body, subtitle, Metrics::FONT_SECONDARY, 17, secondary);
    }

    let dismiss = notification_dismiss_bounds(rect);
    if !spec.dismiss_visible && !spec.dismiss_state.focused {
        return;
    }
    draw_glass_close_badge(
        canvas,
        a11y,
        spec.id,
        dismiss,
        spec.dismiss_label,
        spec.dismiss_state,
        theme,
        appearance,
    );
}

#[allow(clippy::too_many_arguments)]
pub fn draw_named_icon_button(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &ButtonSpec<'_>,
    accessible_name: &str,
    theme: Theme,
    appearance: Appearance,
) {
    let before = a11y.nodes.len();
    draw_button(canvas, a11y, rect, spec, theme, appearance);
    if let Some(node) = a11y.nodes.get_mut(before) {
        node.name = accessible_name.to_owned();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::render_offscreen;

    #[test]
    fn clipped_popover_rows_keep_both_sides_of_the_focus_outline() {
        let row = Rect(6, 6, 140, 34);
        for theme in [Theme::light(), Theme::dark()] {
            let frame = render_offscreen(152, 46, 1, |canvas| {
                canvas.fill(Rect(0, 0, 152, 46), theme.panel);
                canvas.with_clip(row, |canvas| {
                    draw_popover_row(
                        canvas,
                        &mut A11yTree::default(),
                        row,
                        &PopoverRowSpec {
                            id: WidgetId(1),
                            label: "Wi-Fi",
                            icon: None,
                            badge_text: None,
                            badge_active: false,
                            badge_warning: false,
                            trailing_icon: None,
                            trailing_text: None,
                            muted: false,
                            state: ControlState {
                                focused: true,
                                ..ControlState::default()
                            },
                        },
                        theme,
                    );
                });
            })
            .unwrap();
            for x in [row.0 + 1, row.0 + row.2 - 2] {
                let i = ((row.1 + row.3 / 2) * frame.width + x) as usize * 4;
                assert_eq!(
                    &frame.pixels[i..i + 3],
                    &[theme.accent.2, theme.accent.1, theme.accent.0]
                );
            }
        }
    }

    #[test]
    fn panel_background_is_transparent_by_default_in_both_themes() {
        for mode in [crate::ThemeMode::Light, crate::ThemeMode::Dark] {
            for reduced_transparency in [false, true] {
                let style = PanelStyle::new(Appearance {
                    mode,
                    reduced_transparency,
                    ..Appearance::default()
                });
                let frame = render_offscreen(24, PANEL_HEIGHT, 1, |canvas| {
                    style.draw_background(canvas, Rect(0, 0, 24, PANEL_HEIGHT));
                })
                .unwrap();
                let fill = if reduced_transparency {
                    let Color(r, g, b) = Theme::for_mode(mode).panel;
                    [b, g, r, 255]
                } else {
                    [0; 4]
                };
                assert!(
                    frame
                        .pixels
                        .as_chunks::<4>()
                        .0
                        .iter()
                        .all(|pixel| *pixel == fill)
                );
            }
        }
    }

    #[test]
    fn translucent_panel_uses_backdrop_contrast_in_both_window_themes() {
        for mode in [crate::ThemeMode::Light, crate::ThemeMode::Dark] {
            let appearance = Appearance {
                mode,
                ..Appearance::default()
            };
            for (backdrop, light) in [(Color(255, 255, 255), true), (Color(17, 22, 29), false)] {
                let style = PanelStyle::for_backdrop(appearance, light, 0);
                assert!(style.theme.text.contrast_ratio(backdrop) >= 4.5);
                assert_ne!(style.theme.is_dark(), light);
                let opaque = PanelStyle::for_backdrop(
                    Appearance {
                        reduced_transparency: true,
                        ..appearance
                    },
                    light,
                    145,
                );
                assert_eq!(opaque.theme.text, Theme::for_mode(mode).text);
                assert_eq!(opaque.shadow_alpha, 0);

                let split = PanelStyle::for_group(appearance, 0x0000_ffff, 0xffff_0000, u32::MAX);
                assert!(split.theme.is_dark());
                assert_eq!(split.shadow_alpha, 0);
            }
        }

        // Unified bar style keeps identical ink without per-glyph shadows.
        let bar_light_ink = PanelStyle::for_bar(Appearance::default(), Color(20, 32, 48), true);
        assert!(bar_light_ink.is_light_ink());
        assert_eq!(bar_light_ink.shadow_alpha, 0);
        let bar_dark_ink = PanelStyle::for_bar(Appearance::default(), Color(220, 224, 230), false);
        assert!(!bar_dark_ink.is_light_ink());
        assert_eq!(bar_dark_ink.shadow_alpha, 0);
        let bar_reduced = PanelStyle::for_bar(
            Appearance {
                reduced_transparency: true,
                ..Appearance::default()
            },
            Color(20, 32, 48),
            true,
        );
        assert!(!bar_reduced.is_light_ink());
        assert_eq!(bar_reduced.shadow_alpha, 0);

        // Tinted bar adapts ink contrast to mean wallpaper color and keeps 60% translucent fill.
        let tinted_dark = PanelStyle::for_tinted_bar(Appearance::default(), Color(20, 32, 48));
        assert!(tinted_dark.is_light_ink());
        assert_eq!(tinted_dark.bar_fill, Some((Color(20, 32, 48), 153)));

        let tinted_light = PanelStyle::for_tinted_bar(Appearance::default(), Color(220, 224, 230));
        assert!(!tinted_light.is_light_ink());
        assert_eq!(tinted_light.bar_fill, Some((Color(220, 224, 230), 153)));

        // Parity alignment preserves equal left/right padding inside active plates.
        let plate_odd = panel_item_plate_rect(Rect(10, 0, 31, PANEL_HEIGHT), 16);
        assert_eq!((plate_odd.2 - 16) % 2, 0);
        let plate_even = panel_item_plate_rect(Rect(10, 0, 32, PANEL_HEIGHT), 16);
        assert_eq!((plate_even.2 - 16) % 2, 0);

        // Privacy indicator dot paints with expected color on top-right of icon.
        let dot_frame = render_offscreen(40, PANEL_HEIGHT, 1, |canvas| {
            draw_panel_item(
                canvas,
                &mut A11yTree::default(),
                Rect(0, 0, 40, PANEL_HEIGHT),
                &PanelItemSpec {
                    id: WidgetId(99),
                    name: "Control",
                    label: None,
                    icon: Some(UiIcon::ControlCenter),
                    icon_image: None,
                    active: false,
                    label_before_icon: false,
                    badge_label: false,
                    bold: false,
                    dnd: false,
                    badge_count: 0,
                    indicator_color: Some(Color(48, 209, 88)),
                    state: ControlState::default(),
                },
                PanelStyle::new(Appearance::default()),
            );
        })
        .unwrap();
        assert!(dot_frame.pixels.as_chunks::<4>().0.iter().any(|p| p[1] > 180 && p[2] < 90));
    }

    #[test]
    fn focus_manager_tabs_skips_disabled_and_restores_after_trap() {
        let mut fm = FocusManager::default();
        fm.begin_frame();
        fm.register(WidgetId(1), true);
        fm.register(WidgetId(2), false);
        fm.register(WidgetId(3), true);
        assert_eq!(fm.current(), Some(WidgetId(1)));
        assert_eq!(fm.tab_next(), Some(WidgetId(3)));
        assert_eq!(fm.tab_next(), Some(WidgetId(1)));
        assert_eq!(fm.tab_prev(), Some(WidgetId(3)));

        fm.push_trap(
            vec![(WidgetId(10), true), (WidgetId(11), true)],
            Some(WidgetId(10)),
        );
        assert_eq!(fm.current(), Some(WidgetId(10)));
        assert_eq!(fm.tab_next(), Some(WidgetId(11)));
        assert_eq!(fm.tab_next(), Some(WidgetId(10)));

        fm.pop_trap();
        assert_eq!(fm.current(), Some(WidgetId(3)));
    }

    #[test]
    fn text_input_supports_ukrainian_russian_undo_and_password_masking() {
        let mut input = TextInputState::new("", false);
        input.insert_str("Київ");
        input.insert_str("іїєґёъ");
        assert_eq!(input.text(), "Київіїєґёъ");
        input.move_left(true);
        input.move_left(true);
        assert_eq!(input.selected_text().as_deref(), Some("ёъ"));
        input.backspace();
        assert_eq!(input.text(), "Київіїєґ");
        assert!(input.undo());
        assert_eq!(input.text(), "Київіїєґёъ");

        let mut pass = TextInputState::new("AstraPass!99", true);
        pass.select_all();
        assert_eq!(pass.copy_text(), None);
        pass.toggle_reveal();
        assert_eq!(pass.copy_text().as_deref(), Some("AstraPass!99"));
        pass.on_blur();
        assert!(!pass.revealed);
        assert_eq!(pass.copy_text(), None);

        // Cleared password fields must never be recoverable via undo / Ctrl+Z.
        pass.insert_str("Extra");
        pass.clear_secret();
        assert_eq!(pass.text(), "");
        assert!(!pass.undo());
        assert_eq!(pass.text(), "");
        pass.set_text("SecondPass");
        pass.set_text("");
        assert!(!pass.undo());
        assert_eq!(pass.text(), "");
    }

    #[test]
    fn status_popover_keeps_text_and_focus_visible_over_wallpapers() {
        for (mode, pressed_tint, pressed_alpha) in [
            (crate::ThemeMode::Light, Color(0, 0, 0), 32),
            (crate::ThemeMode::Dark, Color(255, 255, 255), 50),
        ] {
            let theme = Theme::for_status_popover(mode);
            let appearance = Appearance {
                mode,
                ..Appearance::default()
            };
            for wallpaper in [Color(0, 0, 0), Color(255, 255, 255), Color(18, 116, 255)] {
                let surface = render_offscreen(240, 180, 1, |canvas| {
                    canvas.alpha_fill(Rect(0, 0, 240, 180), wallpaper, 255);
                    draw_popover(
                        canvas,
                        &mut A11yTree::default(),
                        Rect(24, 24, 192, 132),
                        &PopoverSpec {
                            id: WidgetId(1),
                            name: "Sound",
                            pointer: None,
                        },
                        theme,
                        appearance,
                    );
                })
                .unwrap();
                let center = (90 * 240 + 120) * 4;
                let body = Color(
                    surface.pixels[center + 2],
                    surface.pixels[center + 1],
                    surface.pixels[center],
                );
                let pressed = body.mix(pressed_tint, pressed_alpha);
                assert!(theme.text.contrast_ratio(pressed) >= 4.5);
                assert!(
                    theme.secondary.contrast_ratio(pressed) >= 4.5,
                    "{mode:?} text on {wallpaper:?}: pressed background {pressed:?}"
                );
                assert!(theme.accent.contrast_ratio(pressed) >= 3.0);
                assert!(theme.on_accent.contrast_ratio(theme.accent_fill) >= 4.5);
            }
        }
    }

    #[test]
    fn menu_clamps_inside_window_and_skips_disabled_items() {
        let items = vec![
            MenuItem {
                id: 1,
                label: "English".to_owned(),
                shortcut: None,
                icon: None,
                checked: true,
                disabled: false,
                separator_before: false,
            },
            MenuItem {
                id: 2,
                label: "Disabled".to_owned(),
                shortcut: None,
                icon: None,
                checked: false,
                disabled: true,
                separator_before: true,
            },
            MenuItem {
                id: 3,
                label: "Українська".to_owned(),
                shortcut: None,
                icon: None,
                checked: false,
                disabled: false,
                separator_before: false,
            },
        ];
        let mut menu = MenuState::default();
        menu.open_at(Rect(700, 560, 220, 32), items.clone());
        assert_eq!(menu.selected_item(), None);
        menu.move_down();
        assert_eq!(menu.selected_item().map(|i| i.id), Some(1));
        menu.move_down();
        assert_eq!(menu.selected_item().map(|i| i.id), Some(3));
        menu.move_up();
        assert_eq!(menu.selected_item().map(|i| i.id), Some(1));

        // Pressing Up from an unhighlighted menu selects the last enabled item.
        menu.open_at(Rect(700, 560, 220, 32), items.clone());
        menu.move_up();
        assert_eq!(menu.selected_item().map(|i| i.id), Some(3));

        let surface = render_offscreen(800, 600, 1, |canvas| {
            let anchor = Rect(700, 560, 28, 1);
            let bounds = menu_bounds(canvas, anchor, &items);
            assert!(bounds.0 + bounds.2 <= 800);
            assert!(bounds.1 + bounds.3 <= 600);
            assert!(bounds.1 < 560, "menu should flip above bottom-edge anchor");

            let appearance = Appearance::default();
            let theme = Theme::for_mode(appearance.mode);
            let mut a11y = A11yTree::default();
            menu.open_at(anchor, items.clone());
            let (button_bounds, button_rows) =
                draw_menu(canvas, &mut a11y, WidgetId(1), &menu, theme, appearance).unwrap();
            assert_eq!(button_bounds, bounds);
            assert_eq!(button_bounds.2, 216);
            assert!(button_rows.iter().all(|row| row.3 == 32));

            menu.open_context_at(anchor, items, MenuPlacement::Auto, false);
            let (context_bounds, context_rows) =
                draw_menu(canvas, &mut a11y, WidgetId(1), &menu, theme, appearance).unwrap();
            assert_eq!(context_bounds.2, 192);
            assert!(context_rows.iter().all(|row| row.3 == 26));
            assert!(context_bounds.1 + context_bounds.3 < anchor.1);
        })
        .unwrap();
        assert_eq!(surface.width, 800);
    }

    #[test]
    fn menu_opens_and_highlights_immediately_without_lag() {
        let items = vec![
            MenuItem {
                id: 1,
                label: "English".to_owned(),
                shortcut: None,
                icon: None,
                checked: true,
                disabled: false,
                separator_before: false,
            },
            MenuItem {
                id: 2,
                label: "Disabled".to_owned(),
                shortcut: None,
                icon: None,
                checked: false,
                disabled: true,
                separator_before: true,
            },
            MenuItem {
                id: 3,
                label: "Українська".to_owned(),
                shortcut: None,
                icon: None,
                checked: false,
                disabled: false,
                separator_before: false,
            },
        ];
        let mut menu = MenuState::default();
        menu.open_at(Rect(100, 100, 200, 36), items);
        assert!(menu.is_visible());
        assert!(!menu.is_animating());
        assert!(!menu.tick(1.0 / 60.0, false));
        assert_eq!(menu.highlighted, None);

        // Moving selection or hovering highlights instantaneously with no delay.
        menu.move_down();
        assert_eq!(menu.highlighted, Some(0));
        menu.move_down();
        assert_eq!(menu.highlighted, Some(2));
        assert!(!menu.is_animating());
        assert!(!menu.tick(1.0 / 60.0, false));

        // Hovering a disabled row clears the highlight cleanly.
        menu.set_highlighted(Some(1), false);
        assert_eq!(menu.highlighted, None);
        assert!(!menu.is_animating());

        // Closing hides immediately with no fade delay.
        menu.close_with_motion(false);
        assert!(!menu.is_visible());
        assert!(!menu.is_animating());
    }

    #[test]
    fn stage4_widgets_slider_scroll_sidebar_toolbar_tabs_sheet_tooltip() {
        assert!((slider_value_from_x(Rect(100, 0, 236, 40), 118) - 0.0).abs() < 0.01);
        assert!((slider_value_from_x(Rect(100, 0, 236, 40), 218) - 0.5).abs() < 0.01);
        assert!((slider_value_from_x(Rect(100, 0, 236, 40), 318) - 1.0).abs() < 0.01);
        assert!((slider_key_step(0.4, Keysym::Right, 0.1).unwrap() - 0.5).abs() < 0.001);
        assert_eq!(slider_key_step(0.4, Keysym::Home, 0.1), Some(0.0));
        assert_eq!(slider_key_step(0.4, Keysym::End, 0.1), Some(1.0));

        let mut scroll = ScrollState {
            offset: 0,
            content_size: 1000,
            viewport_size: 300,
        };
        assert_eq!(scroll.max_offset(), 700);
        assert!(scroll.scroll_by(120));
        assert_eq!(scroll.offset, 120);
        scroll.scroll_to_reveal(500, 40);
        assert_eq!(scroll.offset, 240);
        scroll.scroll_to_reveal(40, 40);
        assert_eq!(scroll.offset, 40);

        for mode in [crate::ThemeMode::Light, crate::ThemeMode::Dark] {
            let theme = Theme::for_mode(mode);
            let appearance = Appearance {
                mode,
                ..Appearance::default()
            };
            let surface = render_offscreen(900, 620, 1, |canvas| {
                canvas.fill(Rect(0, 0, 900, 620), theme.background);
                let mut a11y = A11yTree::default();
                let sb_items = [
                    SidebarItem {
                        id: WidgetId(1),
                        label: "Home",
                        icon: UiIcon::Home,
                        icon_color: Some(Color(0, 136, 255)),
                        badge: Some("12"),
                        active: true,
                        disabled: false,
                    },
                    SidebarItem {
                        id: WidgetId(2),
                        label: "Trash",
                        icon: UiIcon::Trash,
                        icon_color: Some(Color(255, 56, 60)),
                        badge: None,
                        active: false,
                        disabled: false,
                    },
                ];
                let sb_groups = [SidebarGroup {
                    title: Some("Places"),
                    items: &sb_items,
                }];
                let sb = draw_sidebar(
                    canvas,
                    &mut a11y,
                    Rect(12, 12, 220, 596),
                    &SidebarSpec {
                        id: WidgetId(100),
                        title: Some("Files"),
                        groups: &sb_groups,
                        hovered: Some(WidgetId(2)),
                        focused: Some(WidgetId(1)),
                        collapsed: false,
                        top_inset: 0,
                        style: SidebarStyle::Integrated {
                            window_focused: true,
                        },
                    },
                    theme,
                    appearance,
                );
                assert_eq!(sb.item_rects.len(), 2);

                let (grp_rect, grp_items) = draw_toolbar_group(
                    canvas,
                    &mut a11y,
                    (248, 16),
                    &[
                        ToolbarItemSpec {
                            id: WidgetId(10),
                            label: "Back",
                            show_label: false,
                            icon: Some(UiIcon::ChevronLeft),
                            active: false,
                            state: ControlState::default(),
                        },
                        ToolbarItemSpec {
                            id: WidgetId(11),
                            label: "Forward",
                            show_label: false,
                            icon: Some(UiIcon::ChevronRight),
                            active: false,
                            state: ControlState {
                                disabled: true,
                                ..Default::default()
                            },
                        },
                    ],
                    theme,
                    appearance,
                    None,
                );
                assert_eq!(grp_items.len(), 2);
                draw_toolbar_title(
                    canvas,
                    Rect(grp_rect.0 + grp_rect.2 + 12, 16, 200, 36),
                    "Home",
                    Some("12 items"),
                    theme,
                );

                let tabs = [
                    TabItem {
                        id: WidgetId(20),
                        label: "Terminal 1",
                        closable: true,
                    },
                    TabItem {
                        id: WidgetId(21),
                        label: "Very long directory name with Cyrillic Київ",
                        closable: true,
                    },
                ];
                let tlayout = draw_tab_bar(
                    canvas,
                    &mut a11y,
                    Rect(248, 72, 480, 38),
                    &TabBarSpec {
                        id: WidgetId(200),
                        tabs: &tabs,
                        active: 0,
                        hovered_tab: Some(1),
                        hovered_close: None,
                        focused: true,
                        show_add: true,
                        add_hovered: false,
                        lens_x: None,
                    },
                    theme,
                    appearance,
                );
                assert_eq!(tlayout.tab_rects.len(), 2);
                assert!(tlayout.add_rect.is_some());

                draw_slider(
                    canvas,
                    &mut a11y,
                    Rect(248, 150, 260, 40),
                    &SliderSpec {
                        id: WidgetId(30),
                        label: "Volume",
                        value: 0.65,
                        value_text: Some("65%"),
                        state: ControlState {
                            focused: true,
                            ..Default::default()
                        },
                        pointer: None,
                    },
                    theme,
                    appearance,
                );
                draw_slider(
                    canvas,
                    &mut a11y,
                    Rect(248, 210, 260, 40),
                    &SliderSpec {
                        id: WidgetId(31),
                        label: "Volume drag",
                        value: 0.42,
                        value_text: Some("42%"),
                        state: ControlState {
                            pressed: true,
                            ..Default::default()
                        },
                        pointer: Some((360, 230)),
                    },
                    theme,
                    appearance,
                );

                draw_scroll_edge(canvas, Rect(248, 270, 620, 8), true, theme);
                draw_scrollbar(
                    canvas,
                    &mut a11y,
                    WidgetId(40),
                    Rect(248, 270, 620, 120),
                    scroll,
                    theme,
                );
                let inner = draw_sheet(
                    canvas,
                    &mut a11y,
                    Rect(540, 140, 320, 220),
                    &SheetSpec {
                        id: WidgetId(50),
                        title: "Quick Settings",
                        show_handle: true,
                        pointer: None,
                    },
                    theme,
                    appearance,
                );
                assert!(inner.2 > 200 && inner.3 > 100);
                let tip = draw_tooltip(
                    canvas,
                    &mut a11y,
                    WidgetId(60),
                    grp_rect,
                    "Back",
                    Some("Alt+Left"),
                    theme,
                    appearance,
                );
                assert!(tip.2 > 40);
                assert!(a11y.nodes().iter().any(|n| n.role == Role::Slider));
                assert!(a11y.nodes().iter().any(|n| n.role == Role::TabList));
                assert!(a11y.nodes().iter().any(|n| n.role == Role::Sheet));
            })
            .unwrap();
            assert_eq!(surface.width, 900);
        }
    }

    #[test]
    fn desktop_shared_widgets_render_and_report_a11y() {
        for mode in [crate::ThemeMode::Light, crate::ThemeMode::Dark] {
            let theme = Theme::for_mode(mode);
            let appearance = Appearance {
                mode,
                glass_intensity: 40,
                ..Appearance::default()
            };
            let surface = render_offscreen(760, 520, 1, |canvas| {
                canvas.wallpaper(Rect(0, 0, 760, 520), theme);
                let mut a11y = A11yTree::default();
                let wc = draw_window_controls(
                    canvas,
                    &mut a11y,
                    (18, 18),
                    &WindowControlsSpec {
                        close_id: WidgetId(1),
                        close_label: "Close",
                        minimize_id: Some(WidgetId(2)),
                        minimize_label: "Minimize",
                        maximize_id: Some(WidgetId(3)),
                        maximize_label: "Zoom",
                        window_focused: true,
                        pointer: Some((20, 20)),
                        pressed: false,
                    },
                    theme,
                    appearance,
                );
                assert_eq!(wc.close_rect, Rect(14, 14, 22, 22));
                assert_eq!(wc.minimize_rect, Some(Rect(42, 14, 22, 22)));
                assert_eq!(wc.maximize_rect, Some(Rect(70, 14, 22, 22)));
                assert_eq!(wc.group_rect, Rect(14, 14, 78, 22));

                draw_lock_clock(
                    canvas,
                    Rect(0, 40, 760, 100),
                    "09:41",
                    "Tuesday, Dec 8",
                    theme,
                );

                let card = Rect(40, 150, 420, 110);
                draw_settings_card(canvas, card, theme, appearance);
                draw_switch_row(
                    canvas,
                    &mut a11y,
                    Rect(card.0 + 16, card.1 + 10, card.2 - 32, 44),
                    "Reduced motion",
                    Some("Disable smooth transitions"),
                    &ToggleSpec {
                        id: WidgetId(10),
                        label: "Reduced motion",
                        checked: true,
                        indeterminate: false,
                        progress: Some(1.0),
                        lift: Some(0.0),
                        state: ControlState::default(),
                    },
                    theme,
                );
                draw_settings_divider(
                    canvas,
                    Rect(card.0 + 16, card.1 + 58, card.2 - 32, 1),
                    theme,
                );

                let crumbs = [
                    PathBarItem {
                        label: "Home",
                        icon: UiIcon::Home,
                        icon_color: None,
                    },
                    PathBarItem {
                        label: "Documents",
                        icon: UiIcon::Folder,
                        icon_color: Some(theme.accent),
                    },
                ];
                let hits = draw_path_bar(
                    canvas,
                    &mut a11y,
                    Rect(40, 280, 420, 28),
                    WidgetId(20),
                    &crumbs,
                    Some(1),
                    theme,
                );
                assert_eq!(hits.len(), 2);

                let modal = draw_modal(
                    canvas,
                    &mut a11y,
                    &ModalSpec {
                        id: WidgetId(30),
                        close_id: WidgetId(31),
                        title: "New Folder",
                        subtitle: Some("Choose a name"),
                        width: 400,
                        height: 220,
                        pointer: None,
                        close_hovered: false,
                    },
                    theme,
                    appearance,
                );
                assert!(modal.body_rect.2 > 200);
                assert!(
                    a11y.nodes()
                        .iter()
                        .any(|n| n.role == Role::Switch && n.name == "Reduced motion")
                );
                assert!(
                    a11y.nodes()
                        .iter()
                        .any(|n| n.role == Role::Dialog && n.name == "New Folder")
                );
            })
            .unwrap();
            assert_eq!(surface.width, 760);
        }
    }

    #[test]
    fn window_controls_states_and_metrics() {
        let px = |surface: &crate::OffscreenSurface, x: i32, y: i32| -> (u8, u8, u8, u8) {
            let i = (y * surface.width + x) as usize * 4;
            (
                surface.pixels[i + 2],
                surface.pixels[i + 1],
                surface.pixels[i],
                surface.pixels[i + 3],
            )
        };
        let plate_appearance = Appearance::default();
        let appearance = Appearance {
            colored_window_controls: true,
            ..Appearance::default()
        };
        let theme = Theme::light();

        // 0. Default glass plates: 22x22 slots with 6px spacing, always-visible glyph.
        for mode in [crate::ThemeMode::Light, crate::ThemeMode::Dark] {
            let t = Theme::for_mode(mode);
            let plate_img = render_offscreen(120, 48, 1, |canvas| {
                canvas.fill(Rect(0, 0, 120, 48), t.panel);
                let mut a11y = A11yTree::default();
                let layout = draw_window_controls(
                    canvas,
                    &mut a11y,
                    (14, 17),
                    &WindowControlsSpec {
                        close_id: WidgetId(1),
                        close_label: "Close",
                        minimize_id: Some(WidgetId(2)),
                        minimize_label: "Minimize",
                        maximize_id: Some(WidgetId(3)),
                        maximize_label: "Zoom",
                        window_focused: true,
                        pointer: None,
                        pressed: false,
                    },
                    t,
                    Appearance {
                        mode,
                        ..plate_appearance
                    },
                );
                assert_eq!(layout.close_rect, Rect(10, 13, 22, 22));
                assert_eq!(layout.minimize_rect, Some(Rect(38, 13, 22, 22)));
                assert_eq!(layout.maximize_rect, Some(Rect(66, 13, 22, 22)));
                assert_eq!(layout.group_rect, Rect(10, 13, 78, 22));
            })
            .unwrap();
            // Always-visible close glyph at plate center (21, 24) has strong ink contrast.
            let c = px(&plate_img, 21, 24);
            if mode == crate::ThemeMode::Dark {
                assert!(c.0 > 200 && c.1 > 200 && c.2 > 200);
            } else {
                assert!(c.0 < 60 && c.1 < 60 && c.2 < 60);
            }
        }

        // 1. Active idle: flat #EE5A6A / #F4B63F / #3CC68A at centers, no glyphs.
        let active = render_offscreen(120, 48, 1, |canvas| {
            canvas.fill(Rect(0, 0, 120, 48), theme.panel);
            let mut a11y = A11yTree::default();
            let layout = draw_window_controls(
                canvas,
                &mut a11y,
                (14, 17),
                &WindowControlsSpec {
                    close_id: WidgetId(1),
                    close_label: "Close",
                    minimize_id: Some(WidgetId(2)),
                    minimize_label: "Minimize",
                    maximize_id: Some(WidgetId(3)),
                    maximize_label: "Zoom",
                    window_focused: true,
                    pointer: None,
                    pressed: false,
                },
                theme,
                appearance,
            );
            assert_eq!(layout.close_rect, Rect(10, 13, 22, 22));
            assert_eq!(layout.minimize_rect, Some(Rect(33, 13, 22, 22)));
            assert_eq!(layout.maximize_rect, Some(Rect(56, 13, 22, 22)));
            assert_eq!(layout.group_rect, Rect(10, 13, 68, 22));
        })
        .unwrap();
        assert_eq!(px(&active, 21, 24), (238, 90, 106, 255));
        assert_eq!(px(&active, 44, 24), (244, 182, 63, 255));
        assert_eq!(px(&active, 67, 24), (60, 198, 138, 255));

        // 2. Unfocused cluster hover lights all 3 dots and renders black@60% glyphs on each.
        let hovered = render_offscreen(120, 48, 1, |canvas| {
            canvas.fill(Rect(0, 0, 120, 48), theme.panel);
            let mut a11y = A11yTree::default();
            draw_window_controls(
                canvas,
                &mut a11y,
                (14, 17),
                &WindowControlsSpec {
                    close_id: WidgetId(1),
                    close_label: "Close",
                    minimize_id: Some(WidgetId(2)),
                    minimize_label: "Minimize",
                    maximize_id: Some(WidgetId(3)),
                    maximize_label: "Zoom",
                    window_focused: false,
                    pointer: Some((21, 24)),
                    pressed: false,
                },
                theme,
                appearance,
            );
        })
        .unwrap();
        // Close glyph passes through center (21, 24), darkening #EE5A6A by 60% black.
        assert!(px(&hovered, 21, 24).0 < 120);
        // Minimize dash passes through (44, 23) (`y = 6.4` in 14x14 -> 17 + 6 = 23).
        assert!(px(&hovered, 44, 23).0 < 140);
        // Maximize opposing L-chevron top-right corner is at (60 + 10, 17 + 3) = (70, 20).
        assert!(px(&hovered, 70, 20).1 < 140);

        // 3. Pressed darkens ONLY the pressed close button to ~0.8x (#BE4854 off-glyph).
        let pressed = render_offscreen(120, 48, 1, |canvas| {
            canvas.fill(Rect(0, 0, 120, 48), theme.panel);
            let mut a11y = A11yTree::default();
            draw_window_controls(
                canvas,
                &mut a11y,
                (14, 17),
                &WindowControlsSpec {
                    close_id: WidgetId(1),
                    close_label: "Close",
                    minimize_id: Some(WidgetId(2)),
                    minimize_label: "Minimize",
                    maximize_id: Some(WidgetId(3)),
                    maximize_label: "Zoom",
                    window_focused: true,
                    pointer: Some((21, 24)),
                    pressed: true,
                },
                theme,
                appearance,
            );
        })
        .unwrap();
        // Off-glyph pixel inside Close dot (14 + 2, 17 + 7) = (16, 24) is 0.8 * (238, 90, 106).
        assert_eq!(px(&pressed, 16, 24), (190, 72, 84, 255));
        // Unpressed Minimize dot off-glyph pixel stays full #F4B63F.
        assert_eq!(px(&pressed, 44, 27), (244, 182, 63, 255));

        // 4. Unfocused idle uses translucent neutral header tint (desaturated neutral dot).
        let inactive = render_offscreen(120, 48, 1, |canvas| {
            canvas.fill(Rect(0, 0, 120, 48), theme.panel);
            let mut a11y = A11yTree::default();
            draw_window_controls(
                canvas,
                &mut a11y,
                (14, 17),
                &WindowControlsSpec {
                    close_id: WidgetId(1),
                    close_label: "Close",
                    minimize_id: Some(WidgetId(2)),
                    minimize_label: "Minimize",
                    maximize_id: Some(WidgetId(3)),
                    maximize_label: "Zoom",
                    window_focused: false,
                    pointer: None,
                    pressed: false,
                },
                theme,
                appearance,
            );
        })
        .unwrap();
        let (r, g, b, _) = px(&inactive, 21, 24);
        assert!(r.abs_diff(g) <= 6 && g.abs_diff(b) <= 8);
    }

    #[test]
    fn ssd_titlebar_renders_both_control_styles_and_matches_hit_rects() {
        for mode in [crate::ThemeMode::Light, crate::ThemeMode::Dark] {
            for colored in [false, true] {
                for maximized in [false, true] {
                    let appearance = Appearance {
                        mode,
                        colored_window_controls: colored,
                        ..Appearance::default()
                    };
                    let expected = ssd_controls_layout(appearance);
                    let mut actual = WindowControlsLayout::default();
                    let surface = render_offscreen(640, SSD_TITLEBAR_HEIGHT, 1, |canvas| {
                        actual = draw_ssd_titlebar(
                            canvas,
                            &SsdTitlebarSpec {
                                title: "(Unsaved) — Studio 3D 1.0",
                                active: true,
                                maximized,
                                pointer: None,
                                pressed: false,
                            },
                            appearance,
                        );
                    })
                    .unwrap();
                    assert_eq!(actual.close_rect, expected.close_rect);
                    assert_eq!(actual.minimize_rect, expected.minimize_rect);
                    assert_eq!(actual.maximize_rect, expected.maximize_rect);
                    // Top-left corner is transparent (rounded to Metrics::RADIUS_WINDOW)
                    // in both floating and maximized states to match native AstraOS windows.
                    let corner_alpha = surface.pixels[3];
                    assert_eq!(corner_alpha, 0);
                }
            }
        }
    }

    #[test]
    fn small_viewports_for_scrollbar_slider_and_session_screen_do_not_panic() {
        let theme = Theme::light();
        let appearance = Appearance::default();
        let surface = render_offscreen(48, 48, 1, |canvas| {
            let mut a11y = A11yTree::default();
            draw_scrollbar(
                canvas,
                &mut a11y,
                WidgetId(1),
                Rect(0, 0, 48, 20),
                ScrollState {
                    offset: 100,
                    content_size: 400,
                    viewport_size: 20,
                },
                theme,
            );
            draw_slider(
                canvas,
                &mut a11y,
                Rect(0, 24, 4, 24),
                &SliderSpec {
                    id: WidgetId(2),
                    label: "Volume",
                    value: 0.5,
                    value_text: None,
                    state: ControlState::default(),
                    pointer: None,
                },
                theme,
                appearance,
            );
        })
        .unwrap();
        assert_eq!((surface.width, surface.height), (48, 48));
    }

    #[test]
    fn dark_chrome_and_overlay_surfaces_stay_neutral_gray() {
        let appearance = Appearance {
            mode: crate::ThemeMode::Dark,
            reduced_transparency: true,
            ..Appearance::default()
        };
        let theme = Theme::dark();

        let titlebar = render_offscreen(240, SSD_TITLEBAR_HEIGHT, 1, |canvas| {
            draw_ssd_titlebar(
                canvas,
                &SsdTitlebarSpec {
                    title: "",
                    active: true,
                    maximized: false,
                    pointer: None,
                    pressed: false,
                },
                appearance,
            );
        })
        .unwrap();
        let tb_idx = (18 * 240 + 180) * 4;
        let tb_rgb = (
            titlebar.pixels[tb_idx + 2],
            titlebar.pixels[tb_idx + 1],
            titlebar.pixels[tb_idx],
        );
        assert_eq!(tb_rgb, (38, 38, 38));

        let card = render_offscreen(120, 80, 1, |canvas| {
            canvas.clear_transparent();
            draw_settings_card(canvas, Rect(0, 0, 120, 80), theme, appearance);
        })
        .unwrap();
        let card_idx = (40 * 120 + 60) * 4;
        let card_rgb = (
            card.pixels[card_idx + 2],
            card.pixels[card_idx + 1],
            card.pixels[card_idx],
        );
        assert_eq!(card_rgb.0, card_rgb.1);
        assert_eq!(card_rgb.1, card_rgb.2);
        assert!(card_rgb.0 > Theme::for_settings(crate::ThemeMode::Dark).background.0);
    }
}
