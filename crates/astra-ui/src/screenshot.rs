use crate::{
    A11yNode, A11yTree, AppIconImage, Appearance, Canvas, Color, ControlState, Face, Metrics, Rect,
    Role, ShadowLevel, Theme, UiIcon, WidgetId, canvas::dock_glass::DockGlassSurface,
};

pub const SCREENSHOT_TOOLBAR_RADIUS: i32 = 16;
pub const SCREENSHOT_THUMBNAIL_RADIUS: i32 = 18;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScreenshotMode {
    Full,
    Window,
    #[default]
    Selection,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScreenshotHandle {
    TopLeft,
    Top,
    TopRight,
    Right,
    BottomRight,
    Bottom,
    BottomLeft,
    Left,
    Move,
}

pub fn screenshot_handle_at(sel: Rect, x: i32, y: i32) -> Option<ScreenshotHandle> {
    if sel.2 <= 0 || sel.3 <= 0 {
        return None;
    }
    let r = 10;
    let near = |px: i32, py: i32| (x - px).abs() <= r && (y - py).abs() <= r;
    let x0 = sel.0;
    let xm = sel.0 + sel.2 / 2;
    let x1 = sel.0 + sel.2;
    let y0 = sel.1;
    let ym = sel.1 + sel.3 / 2;
    let y1 = sel.1 + sel.3;
    if near(x0, y0) {
        Some(ScreenshotHandle::TopLeft)
    } else if near(x1, y0) {
        Some(ScreenshotHandle::TopRight)
    } else if near(x1, y1) {
        Some(ScreenshotHandle::BottomRight)
    } else if near(x0, y1) {
        Some(ScreenshotHandle::BottomLeft)
    } else if near(xm, y0) || ((y - y0).abs() <= 6 && x > x0 && x < x1) {
        Some(ScreenshotHandle::Top)
    } else if near(xm, y1) || ((y - y1).abs() <= 6 && x > x0 && x < x1) {
        Some(ScreenshotHandle::Bottom)
    } else if near(x0, ym) || ((x - x0).abs() <= 6 && y > y0 && y < y1) {
        Some(ScreenshotHandle::Left)
    } else if near(x1, ym) || ((x - x1).abs() <= 6 && y > y0 && y < y1) {
        Some(ScreenshotHandle::Right)
    } else if sel.contains(x, y) {
        Some(ScreenshotHandle::Move)
    } else {
        None
    }
}

/// Draws the dimmed scrim outside `selection`, crisp macOS dashed marquee border,
/// 8 circular drag handles, and a floating `W × H` pixel size readout.
pub fn draw_screenshot_selection(
    canvas: &mut Canvas<'_>,
    viewport: Rect,
    selection: Rect,
    theme: Theme,
    appearance: Appearance,
) {
    let scrim = Color(0, 0, 0);
    let scrim_a = 98u8;
    let sel = selection.intersection(viewport);
    if sel.2 <= 0 || sel.3 <= 0 {
        canvas.alpha_fill(viewport, scrim, scrim_a);
        return;
    }
    // 4-strip scrim around selection so the selected region stays crystal clear.
    let top_h = (sel.1 - viewport.1).max(0);
    let bot_y = sel.1 + sel.3;
    let bot_h = (viewport.1 + viewport.3 - bot_y).max(0);
    let left_w = (sel.0 - viewport.0).max(0);
    let right_x = sel.0 + sel.2;
    let right_w = (viewport.0 + viewport.2 - right_x).max(0);
    if top_h > 0 {
        canvas.alpha_fill(
            Rect(viewport.0, viewport.1, viewport.2, top_h),
            scrim,
            scrim_a,
        );
    }
    if bot_h > 0 {
        canvas.alpha_fill(Rect(viewport.0, bot_y, viewport.2, bot_h), scrim, scrim_a);
    }
    if left_w > 0 {
        canvas.alpha_fill(Rect(viewport.0, sel.1, left_w, sel.3), scrim, scrim_a);
    }
    if right_w > 0 {
        canvas.alpha_fill(Rect(right_x, sel.1, right_w, sel.3), scrim, scrim_a);
    }

    // Crisp alternating white/black dashed selection marquee.
    let dash = 6;
    let stride = 10;
    let mut x = sel.0;
    while x < sel.0 + sel.2 {
        let len = dash.min(sel.0 + sel.2 - x);
        canvas.alpha_fill(Rect(x, sel.1, len, 1), Color(255, 255, 255), 240);
        canvas.alpha_fill(
            Rect(x, sel.1 + sel.3 - 1, len, 1),
            Color(255, 255, 255),
            240,
        );
        let gap_x = x + len;
        let gap_len = (stride - dash).min((sel.0 + sel.2 - gap_x).max(0));
        if gap_len > 0 {
            canvas.alpha_fill(Rect(gap_x, sel.1, gap_len, 1), Color(0, 0, 0), 140);
            canvas.alpha_fill(
                Rect(gap_x, sel.1 + sel.3 - 1, gap_len, 1),
                Color(0, 0, 0),
                140,
            );
        }
        x += stride;
    }
    let mut y = sel.1;
    while y < sel.1 + sel.3 {
        let len = dash.min(sel.1 + sel.3 - y);
        canvas.alpha_fill(Rect(sel.0, y, 1, len), Color(255, 255, 255), 240);
        canvas.alpha_fill(
            Rect(sel.0 + sel.2 - 1, y, 1, len),
            Color(255, 255, 255),
            240,
        );
        let gap_y = y + len;
        let gap_len = (stride - dash).min((sel.1 + sel.3 - gap_y).max(0));
        if gap_len > 0 {
            canvas.alpha_fill(Rect(sel.0, gap_y, 1, gap_len), Color(0, 0, 0), 140);
            canvas.alpha_fill(
                Rect(sel.0 + sel.2 - 1, gap_y, 1, gap_len),
                Color(0, 0, 0),
                140,
            );
        }
        y += stride;
    }

    // 8 circular macOS drag handles (4 corners + 4 mid-edges).
    let pts = [
        (sel.0, sel.1),
        (sel.0 + sel.2 / 2, sel.1),
        (sel.0 + sel.2, sel.1),
        (sel.0 + sel.2, sel.1 + sel.3 / 2),
        (sel.0 + sel.2, sel.1 + sel.3),
        (sel.0 + sel.2 / 2, sel.1 + sel.3),
        (sel.0, sel.1 + sel.3),
        (sel.0, sel.1 + sel.3 / 2),
    ];
    for (hx, hy) in pts {
        canvas.circle_aa(hx as f32, hy as f32, 4.5, Color(0, 0, 0), 130);
        canvas.circle_aa(hx as f32, hy as f32, 3.5, Color(255, 255, 255), 255);
    }

    // Live pixel dimension readout pill near bottom-right of selection.
    let label = format!("{} × {}", sel.2, sel.3);
    let tw = canvas.measure_text(&label, Face::Interface, Metrics::FONT_CAPTION);
    let pw = tw + 16;
    let ph = 22;
    let px = (sel.0 + sel.2 - pw).clamp(
        viewport.0 + 8,
        (viewport.0 + viewport.2 - pw - 8).max(viewport.0 + 8),
    );
    let py = if sel.1 + sel.3 + ph + 10 <= viewport.1 + viewport.3 {
        sel.1 + sel.3 + 8
    } else {
        (sel.1 - ph - 8).max(viewport.1 + 8)
    };
    let pill = Rect(px, py, pw, ph);
    canvas.dock_glass_surface(
        pill,
        ph / 2,
        None,
        DockGlassSurface::Tooltip,
        None,
        appearance,
        false,
    );
    canvas.text_centered(
        pill,
        &label,
        Face::Interface,
        Metrics::FONT_CAPTION,
        theme.text,
    );
}

/// Draws macOS translucent blue window highlight overlay + centered camera badge.
pub fn draw_screenshot_window_highlight(
    canvas: &mut Canvas<'_>,
    viewport: Rect,
    window: Option<Rect>,
    title: &str,
    theme: Theme,
    appearance: Appearance,
) {
    let Some(win) = window
        .map(|r| r.intersection(viewport))
        .filter(|r| r.2 > 0 && r.3 > 0)
    else {
        canvas.alpha_fill(viewport, Color(0, 0, 0), 56);
        return;
    };
    // Subtle dark veil outside hovered window, translucent macOS blue inside.
    let accent = Color(26, 118, 255);
    canvas.rounded_aa(win, 12, accent, 48);
    canvas.alpha_stroke_rounded(win, 12, 2, accent, 220);

    // Centered camera badge pill.
    let badge_w = if title.is_empty() {
        56
    } else {
        (canvas.measure_text(title, Face::Interface, Metrics::FONT_SECONDARY) + 46).clamp(110, 260)
    };
    let badge_h = 36;
    let badge = Rect(
        win.0 + (win.2 - badge_w) / 2,
        win.1 + (win.3 - badge_h) / 2,
        badge_w,
        badge_h,
    );
    canvas.dock_glass_surface(
        badge,
        badge_h / 2,
        None,
        DockGlassSurface::Tooltip,
        None,
        appearance,
        false,
    );
    let icon_r = if title.is_empty() {
        Rect(badge.0 + (badge.2 - 20) / 2, badge.1 + 8, 20, 20)
    } else {
        Rect(badge.0 + 12, badge.1 + 8, 20, 20)
    };
    canvas.icon(icon_r, UiIcon::Screenshot, theme.text);
    if !title.is_empty() {
        canvas.label(
            Rect(badge.0 + 38, badge.1, badge.2 - 48, badge.3),
            title,
            Metrics::FONT_SECONDARY,
            theme.text,
        );
    }
}

/// Draws a full-screen subtle capture outline frame for Entire Screen mode.
pub fn draw_screenshot_full_highlight(canvas: &mut Canvas<'_>, viewport: Rect) {
    canvas.alpha_stroke_rounded(viewport.inset(4, 4), 10, 3, Color(26, 118, 255), 210);
}

/// Draws a centered Liquid Glass countdown badge (`5`, `4`, `3`, `2`, `1`).
pub fn draw_screenshot_countdown(
    canvas: &mut Canvas<'_>,
    viewport: Rect,
    seconds_left: u32,
    theme: Theme,
    appearance: Appearance,
) {
    let size = 88;
    let rect = Rect(
        viewport.0 + (viewport.2 - size) / 2,
        viewport.1 + (viewport.3 - size) / 2,
        size,
        size,
    );
    canvas.dock_glass_surface(
        rect,
        size / 2,
        None,
        DockGlassSurface::Tooltip,
        None,
        appearance,
        false,
    );
    let txt = seconds_left.to_string();
    canvas.text_centered(rect, &txt, Face::Interface, 36, theme.text);
}

pub struct ScreenshotToolbarSpec<'a> {
    pub mode: ScreenshotMode,
    pub close_label: &'a str,
    pub full_label: &'a str,
    pub window_label: &'a str,
    pub selection_label: &'a str,
    pub options_label: &'a str,
    pub capture_label: &'a str,
    pub options_open: bool,
    pub compositor_glass: bool,
    pub close_state: ControlState,
    pub full_state: ControlState,
    pub window_state: ControlState,
    pub selection_state: ControlState,
    pub options_state: ControlState,
    pub capture_state: ControlState,
}

#[derive(Default, Clone, Copy)]
pub struct ScreenshotToolbarHits {
    pub bounds: Rect,
    pub close: Rect,
    pub full: Rect,
    pub window: Rect,
    pub selection: Rect,
    pub options: Rect,
    pub capture: Rect,
}

pub fn screenshot_toolbar_bounds(viewport: Rect, options_w: i32, capture_w: i32) -> Rect {
    // [pad 10] [close 28] [gap 8] [div 1] [gap 8] [3 mode btns: 38*3 + 4*2 = 122] [gap 8] [div 1] [gap 8] [options] [gap 8] [capture] [pad 10]
    let width = 10 + 28 + 8 + 1 + 8 + 122 + 8 + 1 + 8 + options_w + 8 + capture_w + 10;
    let height = 50;
    let x = viewport.0 + (viewport.2 - width) / 2;
    let y = (viewport.1 + viewport.3 - height - 96).max(viewport.1 + 48);
    Rect(x, y, width, height)
}

fn draw_mode_glyph(canvas: &mut Canvas<'_>, rect: Rect, mode: ScreenshotMode, color: Color) {
    let cx = rect.0 + rect.2 / 2;
    let cy = rect.1 + rect.3 / 2;
    match mode {
        ScreenshotMode::Full => {
            // Crisp macOS display frame with solid interior indicator.
            let r = Rect(cx - 10, cy - 8, 20, 14);
            canvas.alpha_stroke_rounded(r, 3, 2, color, 235);
            canvas.rounded_aa(r.inset(3, 3), 1, color, 64);
            canvas.alpha_fill(Rect(cx - 4, cy + 7, 8, 2), color, 220);
        }
        ScreenshotMode::Window => {
            // Crisp macOS window frame with 3 tiny top-left dots.
            let r = Rect(cx - 10, cy - 8, 20, 16);
            canvas.alpha_stroke_rounded(r, 3, 2, color, 235);
            canvas.alpha_fill(Rect(r.0 + 2, r.1 + 5, r.2 - 4, 1), color, 160);
            for i in 0..3 {
                canvas.circle_aa((r.0 + 4 + i * 3) as f32, (r.1 + 3) as f32, 1.0, color, 235);
            }
        }
        ScreenshotMode::Selection => {
            // Dashed selection rectangle with corner brackets.
            let r = Rect(cx - 10, cy - 8, 20, 16);
            // Top & bottom dashes
            for dx in [0, 7, 14] {
                let len = 5.min(r.2 - dx);
                canvas.alpha_fill(Rect(r.0 + dx, r.1, len, 2), color, 235);
                canvas.alpha_fill(Rect(r.0 + dx, r.1 + r.3 - 2, len, 2), color, 235);
            }
            // Left & right dashes
            for dy in [0, 6, 12] {
                let len = 4.min(r.3 - dy);
                canvas.alpha_fill(Rect(r.0, r.1 + dy, 2, len), color, 235);
                canvas.alpha_fill(Rect(r.0 + r.2 - 2, r.1 + dy, 2, len), color, 235);
            }
        }
    }
}

/// Renders the macOS-style floating Liquid Glass screenshot HUD toolbar.
pub fn draw_screenshot_toolbar(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    viewport: Rect,
    spec: &ScreenshotToolbarSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> ScreenshotToolbarHits {
    let dark = theme.is_dark();
    let options_w =
        (canvas.measure_text(spec.options_label, Face::Interface, Metrics::FONT_SECONDARY) + 28)
            .clamp(78, 130);
    let capture_w =
        (canvas.measure_text(spec.capture_label, Face::Interface, Metrics::FONT_SECONDARY) + 28)
            .clamp(74, 130);
    let bounds = screenshot_toolbar_bounds(viewport, options_w, capture_w);

    canvas.dock_glass_surface(
        bounds,
        SCREENSHOT_TOOLBAR_RADIUS,
        None,
        DockGlassSurface::Menu,
        None,
        appearance,
        spec.compositor_glass,
    );

    let div_col = if dark {
        Color(255, 255, 255)
    } else {
        Color(0, 0, 0)
    };
    let hover_bg = if dark {
        Color(255, 255, 255)
    } else {
        Color(0, 0, 0)
    };

    let mut x = bounds.0 + 10;
    let cy = bounds.1 + bounds.3 / 2;

    // Close × button
    let close_r = Rect(x, cy - 14, 28, 28);
    let close_a = if spec.close_state.pressed {
        54
    } else if spec.close_state.hovered {
        34
    } else {
        18
    };
    canvas.rounded_aa(close_r, 14, hover_bg, close_a);
    canvas.icon(close_r, UiIcon::Close, theme.text);
    a11y.push(A11yNode {
        id: WidgetId(500),
        role: Role::Button,
        name: spec.close_label.to_owned(),
        bounds: close_r,
        focused: spec.close_state.focused,
        disabled: false,
        checked: None,
        invalid: false,
    });
    x += 28 + 8;

    // Divider 1
    canvas.alpha_fill(Rect(x, bounds.1 + 11, 1, bounds.3 - 22), div_col, 52);
    x += 1 + 8;

    // 3 Mode buttons
    let mode_specs = [
        (
            ScreenshotMode::Full,
            spec.full_label,
            spec.full_state,
            WidgetId(501),
        ),
        (
            ScreenshotMode::Window,
            spec.window_label,
            spec.window_state,
            WidgetId(502),
        ),
        (
            ScreenshotMode::Selection,
            spec.selection_label,
            spec.selection_state,
            WidgetId(503),
        ),
    ];
    let mut mode_rects = [Rect::default(); 3];
    let mut hovered_tip: Option<(Rect, &str)> = None;
    for (idx, (mode, label, state, id)) in mode_specs.into_iter().enumerate() {
        let r = Rect(x, cy - 17, 38, 34);
        let active = spec.mode == mode;
        if active {
            canvas.rounded_aa(r, 10, hover_bg, if dark { 52 } else { 32 });
        } else if state.hovered || state.pressed {
            canvas.rounded_aa(r, 10, hover_bg, if state.pressed { 42 } else { 22 });
        }
        draw_mode_glyph(canvas, r, mode, theme.text);
        if state.hovered {
            hovered_tip = Some((r, label));
        }
        a11y.push(A11yNode {
            id,
            role: Role::Button,
            name: label.to_owned(),
            bounds: r,
            focused: state.focused,
            disabled: false,
            checked: Some(active),
            invalid: false,
        });
        mode_rects[idx] = r;
        x += 38 + if idx < 2 { 4 } else { 0 };
    }
    x += 8;

    // Divider 2
    canvas.alpha_fill(Rect(x, bounds.1 + 11, 1, bounds.3 - 22), div_col, 52);
    x += 1 + 8;

    // Options ⌄ button
    let options_r = Rect(x, cy - 16, options_w, 32);
    if spec.options_open || spec.options_state.hovered || spec.options_state.pressed {
        canvas.rounded_aa(
            options_r,
            10,
            hover_bg,
            if spec.options_open || spec.options_state.pressed {
                48
            } else {
                24
            },
        );
    }
    let opt_txt = format!("{} ⌄", spec.options_label);
    canvas.text_centered(
        options_r.inset(6, 0),
        &opt_txt,
        Face::Interface,
        Metrics::FONT_SECONDARY,
        theme.text,
    );
    a11y.push(A11yNode {
        id: WidgetId(504),
        role: Role::Button,
        name: spec.options_label.to_owned(),
        bounds: options_r,
        focused: spec.options_state.focused,
        disabled: false,
        checked: Some(spec.options_open),
        invalid: false,
    });
    x += options_w + 8;

    // Primary Capture button
    let capture_r = Rect(x, cy - 16, capture_w, 32);
    let cap_col = if spec.capture_state.pressed {
        Color(18, 96, 224)
    } else if spec.capture_state.hovered {
        Color(40, 130, 255)
    } else {
        Color(26, 118, 255)
    };
    canvas.rounded_aa(capture_r, 10, cap_col, 245);
    canvas.text_centered(
        capture_r.inset(8, 0),
        spec.capture_label,
        Face::Interface,
        Metrics::FONT_SECONDARY,
        Color(255, 255, 255),
    );
    a11y.push(A11yNode {
        id: WidgetId(505),
        role: Role::Button,
        name: spec.capture_label.to_owned(),
        bounds: capture_r,
        focused: spec.capture_state.focused,
        disabled: false,
        checked: None,
        invalid: false,
    });

    // Floating macOS tooltip above hovered mode button (when Options popover is closed).
    if !spec.options_open
        && let Some((btn, tip_text)) = hovered_tip
    {
        let tw = canvas.measure_text(tip_text, Face::Interface, Metrics::FONT_CAPTION) + 18;
        let th = 24;
        let tx = (btn.0 + btn.2 / 2 - tw / 2).clamp(
            viewport.0 + 8,
            (viewport.0 + viewport.2 - tw - 8).max(viewport.0 + 8),
        );
        let ty = bounds.1 - th - 8;
        let tip = Rect(tx, ty, tw, th);
        canvas.dock_glass_surface(
            tip,
            10,
            None,
            DockGlassSurface::Tooltip,
            None,
            appearance,
            false,
        );
        canvas.text_centered(
            tip,
            tip_text,
            Face::Interface,
            Metrics::FONT_CAPTION,
            theme.text,
        );
    }

    ScreenshotToolbarHits {
        bounds,
        close: close_r,
        full: mode_rects[0],
        window: mode_rects[1],
        selection: mode_rects[2],
        options: options_r,
        capture: capture_r,
    }
}

pub struct ScreenshotThumbnailSpec<'a> {
    pub image: Option<&'a AppIconImage>,
    pub title: &'a str,
    pub copy_label: &'a str,
    pub open_label: &'a str,
    pub delete_label: &'a str,
    pub close_label: &'a str,
    pub hovered: bool,
    pub compositor_glass: bool,
    pub close_state: ControlState,
    pub open_state: ControlState,
    pub copy_state: ControlState,
    pub delete_state: ControlState,
}

#[derive(Default, Clone, Copy)]
pub struct ScreenshotThumbnailHits {
    pub card: Rect,
    pub close: Rect,
    pub open: Rect,
    pub copy: Rect,
    pub delete: Rect,
}

/// Renders the floating bottom-right macOS screenshot thumbnail preview card.
pub fn draw_screenshot_thumbnail(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    card: Rect,
    spec: &ScreenshotThumbnailSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> ScreenshotThumbnailHits {
    let dark = theme.is_dark();
    canvas.dock_glass_surface(
        card,
        SCREENSHOT_THUMBNAIL_RADIUS,
        None,
        DockGlassSurface::Menu,
        None,
        appearance,
        spec.compositor_glass,
    );

    let preview_rect = Rect(card.0 + 8, card.1 + 8, card.2 - 16, card.3 - 44);
    if let Some(img) = spec.image {
        canvas.rounded_image(preview_rect, 11, img);
    } else {
        canvas.rounded_aa(
            preview_rect,
            11,
            if dark {
                Color(32, 36, 44)
            } else {
                Color(232, 236, 244)
            },
            220,
        );
        canvas.icon(
            Rect(
                preview_rect.0 + (preview_rect.2 - 28) / 2,
                preview_rect.1 + (preview_rect.3 - 28) / 2,
                28,
                28,
            ),
            UiIcon::Screenshot,
            theme.secondary,
        );
    }
    canvas.alpha_stroke_rounded(
        preview_rect,
        11,
        1,
        if dark {
            Color(255, 255, 255)
        } else {
            Color(0, 0, 0)
        },
        if dark { 38 } else { 24 },
    );

    // Compact action strip along the bottom: [Open] [Copy] [Trash]
    let bar_y = card.1 + card.3 - 30;
    let del_r = Rect(card.0 + card.2 - 32, bar_y, 24, 24);
    let btn_area_w = (card.2 - 16 - 24 - 12).max(40);
    let half = (btn_area_w - 6) / 2;
    let open_r = Rect(card.0 + 8, bar_y, half, 24);
    let copy_r = Rect(card.0 + 8 + half + 6, bar_y, half, 24);
    let pill_col = if dark {
        Color(255, 255, 255)
    } else {
        Color(0, 0, 0)
    };
    for (id, r, label, state) in [
        (WidgetId(601), open_r, spec.open_label, spec.open_state),
        (WidgetId(602), copy_r, spec.copy_label, spec.copy_state),
    ] {
        let a = if state.pressed {
            52
        } else if state.hovered {
            34
        } else {
            18
        };
        canvas.rounded_aa(r, 8, pill_col, a);
        canvas.text_centered(r, label, Face::Interface, Metrics::FONT_CAPTION, theme.text);
        a11y.push(A11yNode {
            id,
            role: Role::Button,
            name: label.to_owned(),
            bounds: r,
            focused: state.focused,
            disabled: false,
            checked: None,
            invalid: false,
        });
    }
    let del_a = if spec.delete_state.pressed {
        56
    } else if spec.delete_state.hovered {
        36
    } else {
        16
    };
    canvas.rounded_aa(del_r, 8, pill_col, del_a);
    canvas.icon(del_r.inset(3, 3), UiIcon::Trash, theme.text);
    a11y.push(A11yNode {
        id: WidgetId(603),
        role: Role::Button,
        name: spec.delete_label.to_owned(),
        bounds: del_r,
        focused: spec.delete_state.focused,
        disabled: false,
        checked: None,
        invalid: false,
    });

    // Protruding top-left circular close badge on hover (macOS style).
    let close_r = Rect(card.0 - 6, card.1 - 6, 22, 22);
    if spec.hovered || spec.close_state.focused {
        let fill = if dark {
            Color(64, 66, 76)
        } else {
            Color(246, 248, 252)
        };
        canvas.shadow_level(close_r, 11, ShadowLevel::Subtle, 0.85, theme);
        canvas.rounded_aa(close_r, 11, fill, 228);
        canvas.alpha_stroke_rounded(
            close_r,
            11,
            1,
            if dark {
                Color(255, 255, 255)
            } else {
                Color(0, 0, 0)
            },
            if dark { 52 } else { 26 },
        );
        canvas.icon(close_r, UiIcon::Close, theme.text);
        a11y.push(A11yNode {
            id: WidgetId(600),
            role: Role::Button,
            name: spec.close_label.to_owned(),
            bounds: close_r,
            focused: spec.close_state.focused,
            disabled: false,
            checked: None,
            invalid: false,
        });
    }
    let _ = spec.title;

    ScreenshotThumbnailHits {
        card,
        close: close_r,
        open: open_r,
        copy: copy_r,
        delete: del_r,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screenshot_selection_handles_and_toolbar_render_cleanly() {
        let viewport = Rect(0, 0, 1280, 800);
        let sel = Rect(240, 140, 480, 320);
        assert_eq!(
            screenshot_handle_at(sel, 240, 140),
            Some(ScreenshotHandle::TopLeft)
        );
        assert_eq!(
            screenshot_handle_at(sel, 720, 460),
            Some(ScreenshotHandle::BottomRight)
        );
        assert_eq!(
            screenshot_handle_at(sel, 400, 300),
            Some(ScreenshotHandle::Move)
        );
        assert_eq!(screenshot_handle_at(sel, 50, 50), None);

        let surface = crate::render_offscreen(1280, 800, 1, |canvas| {
            let mut a11y = A11yTree::default();
            let theme = Theme::dark();
            let app = Appearance::default();
            draw_screenshot_selection(canvas, viewport, sel, theme, app);
            let hits = draw_screenshot_toolbar(
                canvas,
                &mut a11y,
                viewport,
                &ScreenshotToolbarSpec {
                    mode: ScreenshotMode::Selection,
                    close_label: "Close",
                    full_label: "Entire Screen",
                    window_label: "Selected Window",
                    selection_label: "Selected Portion",
                    options_label: "Options",
                    capture_label: "Capture",
                    options_open: false,
                    compositor_glass: false,
                    close_state: ControlState::default(),
                    full_state: ControlState::default(),
                    window_state: ControlState::default(),
                    selection_state: ControlState {
                        hovered: true,
                        ..ControlState::default()
                    },
                    options_state: ControlState::default(),
                    capture_state: ControlState::default(),
                },
                theme,
                app,
            );
            assert!(hits.bounds.2 > 300);
            assert_eq!(hits.bounds.intersection(viewport), hits.bounds);
        })
        .unwrap();
        assert_eq!(surface.width, 1280);
    }
}
