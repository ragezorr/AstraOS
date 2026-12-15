use crate::{
    A11yNode, A11yTree, AppBadgeKind, AppIconImage, Appearance, Canvas, Color, Face, PANEL_HEIGHT,
    Rect, Role, ShadowLevel, TextInputState, Theme, UiIcon, WidgetId, mix_color,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LauncherDir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LauncherCategory {
    All,
    Suggested,
    Utilities,
    Productivity,
    Internet,
    Creativity,
    Development,
    Games,
    Other,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LauncherView {
    Grid,
    List,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LauncherSort {
    Suggested,
    Alphabetical,
}

pub struct LauncherCategoryChip<'a> {
    pub category: LauncherCategory,
    pub label: &'a str,
}

/// Maps XDG desktop categories, badge heuristics, and executable names to a macOS-style app category.
pub fn classify_app_category(
    categories: &str,
    badge: AppBadgeKind,
    exec: &str,
) -> LauncherCategory {
    let cats = categories.to_ascii_lowercase();
    let bin = exec
        .rsplit('/')
        .next()
        .unwrap_or(exec)
        .to_ascii_lowercase();
    let has = |token: &str| cats.split(';').any(|part| part.trim() == token);

    if has("development")
        || has("ide")
        || has("debugger")
        || has("building")
        || has("revisioncontrol")
        || bin == "astra-terminal"
        || matches!(badge, AppBadgeKind::Code | AppBadgeKind::Terminal)
    {
        return LauncherCategory::Development;
    }
    if has("network")
        || has("webbrowser")
        || has("email")
        || has("chat")
        || has("instantmessaging")
        || has("news")
        || matches!(badge, AppBadgeKind::Browser | AppBadgeKind::Chat)
    {
        return LauncherCategory::Internet;
    }
    if has("graphics")
        || has("2dgraphics")
        || has("3dgraphics")
        || has("audiovideo")
        || has("audio")
        || has("video")
        || has("music")
        || has("photography")
        || matches!(
            badge,
            AppBadgeKind::Graphics | AppBadgeKind::Media | AppBadgeKind::Camera
        )
    {
        return LauncherCategory::Creativity;
    }
    if has("office")
        || has("calendar")
        || has("spreadsheet")
        || has("wordprocessor")
        || has("presentation")
        || has("finance")
        || has("projectmanagement")
        || matches!(badge, AppBadgeKind::Calendar | AppBadgeKind::Calculator)
    {
        return LauncherCategory::Productivity;
    }
    if has("game")
        || has("arcade")
        || has("boardgame")
        || has("cardgame")
        || has("roleplaying")
        || has("strategygame")
    {
        return LauncherCategory::Games;
    }
    if has("utility")
        || has("settings")
        || has("system")
        || has("filemanager")
        || has("archiving")
        || has("monitor")
        || has("packagemanager")
        || has("terminalemulator")
        || matches!(
            bin.as_str(),
            "astra-files" | "astra-settings" | "astra-installer"
        )
        || matches!(
            badge,
            AppBadgeKind::Files
                | AppBadgeKind::Settings
                | AppBadgeKind::Installer
                | AppBadgeKind::Monitor
                | AppBadgeKind::Disk
                | AppBadgeKind::Clock
                | AppBadgeKind::Store
        )
    {
        return LauncherCategory::Utilities;
    }
    LauncherCategory::Other
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct LauncherMetrics {
    pub width: i32,
    pub height: i32,
    pub panel_rect: Rect,
    pub content: Rect,
    pub search_rect: Rect,
    pub sort_btn: Rect,
    pub grid_btn: Rect,
    pub list_btn: Rect,
    pub chips_row: Rect,
    pub suggested_label_rect: Rect,
    pub suggested_row: Rect,
    pub grid_area: Rect,
    pub page_grid: Rect,
    pub indicator_row: Rect,
    pub columns: usize,
    pub rows: usize,
    pub page_capacity: usize,
    pub cell_width: i32,
    pub cell_height: i32,
    pub icon_size: i32,
    pub label_size: u16,
    pub label_line_height: i32,
    pub dot_size: i32,
}

impl LauncherMetrics {
    /// Computes responsive floating Apps popover metrics sized cleanly above the Dock.
    pub fn compute(width: i32, height: i32, top_margin: i32, bottom_margin: i32) -> Self {
        Self::compute_with_sections(width, height, top_margin, bottom_margin, false, true, false)
    }

    fn compute_with_sections(
        width: i32,
        height: i32,
        top_margin: i32,
        bottom_margin: i32,
        show_suggested: bool,
        show_categories: bool,
        list_mode: bool,
    ) -> Self {
        let w = width.max(320);
        let h = height.max(320);
        let top = top_margin.max(PANEL_HEIGHT);
        let avail_h = (h - top - bottom_margin - 24).max(280);
        let panel_w = (w - 48).clamp(300, 820).min(w.max(280));
        let panel_h = avail_h.clamp(300, 580).min(avail_h);
        let panel_x = (w - panel_w) / 2;
        let panel_y = top + ((h - top - bottom_margin - panel_h) / 2).max(10);
        let panel_rect = Rect(panel_x, panel_y, panel_w, panel_h);

        let pad_x = 20;
        let pad_top = 16;
        let pad_bottom = 12;
        let content = Rect(
            panel_rect.0 + pad_x,
            panel_rect.1 + pad_top,
            (panel_rect.2 - pad_x * 2).max(240),
            (panel_rect.3 - pad_top - pad_bottom).max(200),
        );

        let header_h = 36;
        let toggle_w = 72;
        let sort_w = if content.2 < 460 { 104 } else { 142 };
        let grid_btn = Rect(content.0 + content.2 - toggle_w, content.1 + 1, toggle_w / 2, 34);
        let list_btn = Rect(grid_btn.0 + grid_btn.2, content.1 + 1, toggle_w - grid_btn.2, 34);
        let sort_btn = Rect(grid_btn.0 - 8 - sort_w, content.1 + 1, sort_w, 34);
        let search_w = (sort_btn.0 - 10 - content.0).max(120);
        let search_rect = Rect(content.0, content.1, search_w, header_h);

        let mut cursor_y = search_rect.1 + search_rect.3 + 10;
        let chips_row = if show_categories {
            let r = Rect(content.0, cursor_y, content.2, 28);
            cursor_y += 28 + 10;
            r
        } else {
            Rect(content.0, cursor_y, content.2, 0)
        };

        let (suggested_label_rect, suggested_row) = if show_suggested {
            let lbl = Rect(content.0 + 2, cursor_y, content.2, 18);
            cursor_y += 22;
            let row = Rect(content.0, cursor_y, content.2, 76);
            cursor_y += 76 + 10;
            (lbl, row)
        } else {
            (Rect(content.0, cursor_y, 0, 0), Rect(content.0, cursor_y, 0, 0))
        };

        let dot_size = 7;
        let indicator_h = if list_mode { 6 } else { dot_size + 12 };
        let indicator_row = Rect(
            content.0,
            content.1 + content.3 - indicator_h,
            content.2,
            indicator_h,
        );
        let grid_bottom = (indicator_row.1 - if list_mode { 2 } else { 6 }).max(cursor_y + 96);
        let grid_area = Rect(
            content.0,
            cursor_y,
            content.2,
            (grid_bottom - cursor_y).max(96),
        );

        let gw = grid_area.2;
        let gh = grid_area.3;
        let columns: usize = if gw < 420 {
            3
        } else if gw < 620 {
            4
        } else {
            5
        };
        let rows: usize = (gh / 102).clamp(1, if show_suggested { 3 } else { 4 }) as usize;
        let page_capacity = (columns * rows).max(1);

        let cell_width = (gw / columns as i32).clamp(84, 156);
        let cell_height = (gh / rows as i32).clamp(88, 128);
        let label_size: u16 = if cell_width < 110 { 11 } else { 12 };
        let label_line_height = (f32::from(label_size) * 1.3).round() as i32;
        let icon_max_h = (cell_height - label_line_height * 2 - 20).max(36);
        let icon_size = ((cell_width as f32 * 0.44).min(icon_max_h as f32))
            .round()
            .clamp(38.0, 58.0) as i32;

        let grid_w = cell_width * columns as i32;
        let grid_h = cell_height * rows as i32;
        let page_grid = Rect(
            grid_area.0 + (grid_area.2 - grid_w) / 2,
            grid_area.1 + (grid_area.3 - grid_h) / 2,
            grid_w,
            grid_h,
        );

        Self {
            width: w,
            height: h,
            panel_rect,
            content,
            search_rect,
            sort_btn,
            grid_btn,
            list_btn,
            chips_row,
            suggested_label_rect,
            suggested_row,
            grid_area,
            page_grid,
            indicator_row,
            columns,
            rows,
            page_capacity,
            cell_width,
            cell_height,
            icon_size,
            label_size,
            label_line_height,
            dot_size,
        }
    }

    pub fn cell_rect(&self, index_in_page: usize) -> Rect {
        let col = (index_in_page % self.columns) as i32;
        let row = (index_in_page / self.columns) as i32;
        Rect(
            self.page_grid.0 + col * self.cell_width,
            self.page_grid.1 + row * self.cell_height,
            self.cell_width,
            self.cell_height,
        )
    }
}

/// 2D grid keyboard navigation across application launcher pages (and 1-column list mode).
pub fn move_launcher_selection(
    selected: Option<usize>,
    page: usize,
    total: usize,
    columns: usize,
    page_capacity: usize,
    dir: LauncherDir,
) -> Option<usize> {
    if total == 0 || columns == 0 || page_capacity == 0 {
        return None;
    }
    let page_start = page * page_capacity;
    let cur = match selected {
        Some(idx) if idx < total && idx / page_capacity == page => idx,
        _ => return Some(page_start.min(total - 1)),
    };
    let in_page = cur - page_start;
    let col = in_page % columns;
    let row = in_page / columns;

    match dir {
        LauncherDir::Left | LauncherDir::Right => {
            let forward = dir == LauncherDir::Right;
            let at_edge = if forward {
                col + 1 == columns || cur + 1 == total
            } else {
                col == 0
            };
            if !at_edge {
                Some(if forward { cur + 1 } else { cur - 1 })
            } else {
                let target_page = if forward {
                    page + 1
                } else {
                    page.checked_sub(1)?
                };
                let target_start = target_page * page_capacity;
                if target_start >= total {
                    return None;
                }
                let target_end = (target_start + page_capacity).min(total);
                let last_row = (target_end - 1 - target_start) / columns;
                let dest_col = if forward { 0 } else { columns - 1 };
                Some((target_start + row.min(last_row) * columns + dest_col).min(total - 1))
            }
        }
        LauncherDir::Up => {
            if in_page < columns {
                None
            } else {
                Some(cur - columns)
            }
        }
        LauncherDir::Down => {
            let next = cur + columns;
            if next >= page_start + page_capacity {
                return None;
            }
            if next < total {
                Some(next)
            } else {
                let last_row = (total - 1 - page_start) / columns;
                (last_row > row).then_some(total - 1)
            }
        }
    }
}

#[derive(Clone)]
pub struct LauncherItem<'a> {
    pub name: &'a str,
    pub badge: AppBadgeKind,
    pub icon_image: Option<&'a AppIconImage>,
    pub initial: char,
    pub category_label: &'a str,
    pub pinned: bool,
    pub pinnable: bool,
}

pub struct LauncherSpec<'a> {
    pub items: &'a [LauncherItem<'a>],
    pub suggested: &'a [(usize, LauncherItem<'a>)],
    pub suggested_label: &'a str,
    pub categories: &'a [LauncherCategoryChip<'a>],
    pub active_category: LauncherCategory,
    pub view: LauncherView,
    pub sort: LauncherSort,
    pub sort_label: &'a str,
    pub query: &'a TextInputState,
    pub placeholder: &'a str,
    pub empty_message: &'a str,
    pub page: usize,
    pub page_offset: f32,
    pub list_scroll: f32,
    pub hovered: Option<usize>,
    pub pressed: Option<usize>,
    pub selected: Option<usize>,
    pub hovered_suggested: Option<usize>,
    pub pressed_suggested: Option<usize>,
    pub hovered_pin: Option<usize>,
    pub keyboard_nav: bool,
    pub open_progress: f32,
    pub pointer: Option<(i32, i32)>,
    pub top_margin: i32,
    pub bottom_margin: i32,
}

#[derive(Clone, Debug, Default)]
pub struct LauncherLayout {
    pub metrics: LauncherMetrics,
    pub panel_rect: Rect,
    pub search_rect: Rect,
    pub clear_btn: Option<Rect>,
    pub sort_btn: Rect,
    pub grid_btn: Rect,
    pub list_btn: Rect,
    pub category_chips: Vec<(LauncherCategory, Rect)>,
    pub suggested_cells: Vec<(usize, Rect)>,
    pub cells: Vec<(usize, Rect)>,
    pub pin_buttons: Vec<(usize, Rect)>,
    pub dots: Vec<Rect>,
    pub prev_btn: Option<Rect>,
    pub next_btn: Option<Rect>,
    pub page_count: usize,
    pub list_viewport: Rect,
    pub list_content_height: i32,
}

fn truncate_to_width(canvas: &Canvas<'_>, text: &str, size: u16, max_w: i32) -> String {
    if max_w <= 0 || text.is_empty() {
        return String::new();
    }
    if canvas.measure_text(text, Face::Interface, size) <= max_w {
        return text.to_owned();
    }
    let ellipsis = "…";
    let ell_w = canvas.measure_text(ellipsis, Face::Interface, size);
    let budget = (max_w - ell_w).max(0);
    let mut out = String::new();
    for ch in text.chars() {
        let mut candidate = out.clone();
        candidate.push(ch);
        if canvas.measure_text(&candidate, Face::Interface, size) > budget {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

fn wrap_two_lines(canvas: &Canvas<'_>, text: &str, size: u16, max_w: i32) -> [Option<String>; 2] {
    if canvas.measure_text(text, Face::Interface, size) <= max_w {
        return [Some(text.to_owned()), None];
    }
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.len() <= 1 {
        return [Some(truncate_to_width(canvas, text, size, max_w)), None];
    }
    let mut line1 = String::new();
    let mut split_at = 0;
    for (idx, word) in words.iter().enumerate() {
        let candidate = if line1.is_empty() {
            (*word).to_owned()
        } else {
            format!("{line1} {word}")
        };
        if canvas.measure_text(&candidate, Face::Interface, size) <= max_w || line1.is_empty() {
            line1 = candidate;
            split_at = idx + 1;
        } else {
            break;
        }
    }
    if split_at >= words.len() {
        return [Some(truncate_to_width(canvas, &line1, size, max_w)), None];
    }
    let line1 = truncate_to_width(canvas, &line1, size, max_w);
    let rest = words[split_at..].join(" ");
    let line2 = truncate_to_width(canvas, &rest, size, max_w);
    [Some(line1), Some(line2)]
}

fn draw_centered_text(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    text: &str,
    size: u16,
    color: Color,
    alpha: u8,
) {
    if alpha == 0 || text.is_empty() {
        return;
    }
    let tw = canvas.measure_text(text, Face::Interface, size);
    let tx = rect.0 + ((rect.2 - tw) / 2).max(0);
    canvas.label_alpha(Rect(tx, rect.1, rect.2, rect.3), text, size, color, alpha);
}

fn draw_launcher_search(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &LauncherSpec<'_>,
    opacity: f32,
    theme: Theme,
) -> Option<Rect> {
    let query = spec.query;
    let placeholder = spec.placeholder;
    let pointer = spec.pointer;
    let radius = rect.3 / 2;
    let text = query.text();
    let has_text = !text.is_empty();
    let hovered = pointer.is_some_and(|(x, y)| rect.contains(x, y));

    let opacity_byte = |level: f32| (level * opacity).round() as u8;
    let field_bg = if theme.is_dark() {
        if hovered || has_text {
            mix_color(theme.panel, Color(255, 255, 255), 0.10)
        } else {
            mix_color(theme.panel, Color(255, 255, 255), 0.06)
        }
    } else if hovered || has_text {
        Color(255, 255, 255)
    } else {
        mix_color(theme.panel, theme.sidebar, 0.45)
    };
    canvas.alpha_rounded(rect, radius, field_bg, opacity_byte(245.0));
    canvas.alpha_stroke_rounded(
        rect,
        radius,
        1,
        if has_text { theme.accent } else { theme.border },
        opacity_byte(if has_text { 190.0 } else { 150.0 }),
    );

    let ink = theme.text;
    let subdued = theme.secondary;
    let icon = Rect(rect.0 + 12, rect.1 + (rect.3 - 15) / 2, 15, 15);
    canvas.icon(icon, UiIcon::Search, subdued);
    let inset = 35;
    let mut clear_btn = None;
    if !has_text {
        canvas.label_alpha(
            Rect(rect.0 + inset, rect.1, (rect.2 - inset - 12).max(0), rect.3),
            placeholder,
            13,
            subdued,
            opacity_byte(235.0),
        );
    } else {
        let clear = Rect(rect.0 + rect.2 - 30, rect.1 + (rect.3 - 22) / 2, 22, 22);
        clear_btn = Some(clear);
        let clear_hovered = pointer.is_some_and(|(x, y)| clear.contains(x, y));
        canvas.alpha_rounded(
            clear,
            11,
            ink,
            opacity_byte(if clear_hovered { 48.0 } else { 24.0 }),
        );
        canvas.icon(clear.inset(4, 4), UiIcon::Close, ink);

        let text_x = rect.0 + inset;
        let text_rect = Rect(text_x, rect.1, (clear.0 - text_x - 8).max(0), rect.3);
        let width_to = |i| canvas.measure_text(&text[..i], Face::Interface, 13);
        let cursor_x = width_to(query.cursor());
        let selection = query
            .selection_range()
            .map(|(a, b)| (width_to(a), width_to(b)));
        let scroll = (cursor_x - text_rect.2 + 3).max(0);
        let rendered_x = text_x - scroll;
        let text_w = canvas.measure_text(text, Face::Interface, 13);
        canvas.with_clip(text_rect, |canvas| {
            if let Some((start, end)) = selection {
                canvas.alpha_rounded(
                    Rect(rendered_x + start, rect.1 + 8, end - start, rect.3 - 16),
                    4,
                    theme.accent,
                    opacity_byte(90.0),
                );
            }
            canvas.text_alpha(
                Rect(rendered_x, rect.1, text_w + 3, rect.3),
                text,
                Face::Interface,
                13,
                ink,
                opacity_byte(255.0),
            );
            if selection.is_none() {
                canvas.alpha_fill(
                    Rect(rendered_x + cursor_x, rect.1 + 9, 2, rect.3 - 18),
                    theme.accent,
                    opacity_byte(245.0),
                );
            }
        });
    }

    a11y.push(A11yNode {
        id: WidgetId(501),
        role: Role::SearchInput,
        name: placeholder.to_owned(),
        bounds: rect,
        focused: true,
        disabled: false,
        checked: None,
        invalid: false,
    });

    clear_btn
}

fn draw_header_controls(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    metrics: &LauncherMetrics,
    spec: &LauncherSpec<'_>,
    opacity: f32,
    theme: Theme,
) {
    let op = |a: f32| (a * opacity).round() as u8;
    let dark = theme.is_dark();
    let pill_bg = if dark {
        mix_color(theme.panel, Color(255, 255, 255), 0.07)
    } else {
        mix_color(theme.panel, theme.sidebar, 0.55)
    };

    // Sort pill
    let sort_r = metrics.sort_btn;
    let sort_hov = spec.pointer.is_some_and(|(x, y)| sort_r.contains(x, y));
    canvas.alpha_rounded(
        sort_r,
        10,
        if sort_hov { theme.highlight } else { pill_bg },
        op(235.0),
    );
    canvas.alpha_stroke_rounded(sort_r, 10, 1, theme.border, op(140.0));
    let sort_txt = truncate_to_width(canvas, spec.sort_label, 12, sort_r.2 - 28);
    canvas.icon(
        Rect(sort_r.0 + 9, sort_r.1 + (sort_r.3 - 13) / 2, 13, 13),
        UiIcon::ChevronsUpDown,
        theme.secondary,
    );
    canvas.label_alpha(
        Rect(sort_r.0 + 25, sort_r.1, (sort_r.2 - 31).max(0), sort_r.3),
        &sort_txt,
        12,
        theme.text,
        op(240.0),
    );
    a11y.push(A11yNode {
        id: WidgetId(502),
        role: Role::Button,
        name: spec.sort_label.to_owned(),
        bounds: sort_r,
        focused: false,
        disabled: false,
        checked: None,
        invalid: false,
    });

    // Grid | List segmented control
    let seg_r = Rect(
        metrics.grid_btn.0,
        metrics.grid_btn.1,
        metrics.grid_btn.2 + metrics.list_btn.2,
        metrics.grid_btn.3,
    );
    canvas.alpha_rounded(seg_r, 10, pill_bg, op(235.0));
    canvas.alpha_stroke_rounded(seg_r, 10, 1, theme.border, op(140.0));

    for (idx, (btn_r, icon, view_kind)) in [
        (metrics.grid_btn, UiIcon::Grid, LauncherView::Grid),
        (metrics.list_btn, UiIcon::List, LauncherView::List),
    ]
    .into_iter()
    .enumerate()
    {
        let active = spec.view == view_kind;
        let hov = spec.pointer.is_some_and(|(x, y)| btn_r.contains(x, y));
        let inner = btn_r.inset(3, 3);
        if active {
            canvas.alpha_rounded(inner, 7, theme.accent_fill, op(235.0));
        } else if hov {
            canvas.alpha_rounded(inner, 7, theme.text, op(20.0));
        }
        let icon_c = if active { theme.on_accent } else { theme.secondary };
        canvas.icon(
            Rect(btn_r.0 + (btn_r.2 - 15) / 2, btn_r.1 + (btn_r.3 - 15) / 2, 15, 15),
            icon,
            icon_c,
        );
        a11y.push(A11yNode {
            id: WidgetId(503 + idx as u64),
            role: Role::Button,
            name: if view_kind == LauncherView::Grid {
                "Grid".to_owned()
            } else {
                "List".to_owned()
            },
            bounds: btn_r,
            focused: false,
            disabled: false,
            checked: Some(active),
            invalid: false,
        });
    }
}

fn draw_category_chips(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    row: Rect,
    spec: &LauncherSpec<'_>,
    opacity: f32,
    theme: Theme,
) -> Vec<(LauncherCategory, Rect)> {
    let mut chips_out = Vec::new();
    if row.3 <= 0 || spec.categories.is_empty() {
        return chips_out;
    }
    let op = |a: f32| (a * opacity).round() as u8;
    let dark = theme.is_dark();
    let chip_bg = if dark {
        mix_color(theme.panel, Color(255, 255, 255), 0.06)
    } else {
        mix_color(theme.panel, theme.sidebar, 0.6)
    };
    let mut x = row.0;
    let max_x = row.0 + row.2;
    canvas.with_clip(row, |canvas| {
        for (idx, chip) in spec.categories.iter().enumerate() {
            let tw = canvas.measure_text(chip.label, Face::Interface, 12);
            let cw = (tw + 22).max(42);
            if x + cw > max_x && !chips_out.is_empty() {
                break;
            }
            let r = Rect(x, row.1, cw.min(row.2), row.3);
            let active = spec.active_category == chip.category;
            let hov = spec.pointer.is_some_and(|(px, py)| r.contains(px, py));
            if active {
                canvas.alpha_rounded(r, 14, theme.accent_fill, op(235.0));
            } else {
                canvas.alpha_rounded(r, 14, chip_bg, op(if hov { 245.0 } else { 195.0 }));
                canvas.alpha_stroke_rounded(
                    r,
                    14,
                    1,
                    theme.border,
                    op(if hov { 170.0 } else { 105.0 }),
                );
            }
            let txt_color = if active { theme.on_accent } else { theme.text };
            draw_centered_text(
                canvas,
                Rect(r.0 + 4, r.1, (r.2 - 8).max(0), r.3),
                chip.label,
                12,
                txt_color,
                op(if active { 255.0 } else { 230.0 }),
            );
            a11y.push(A11yNode {
                id: WidgetId(520 + idx as u64),
                role: Role::Button,
                name: chip.label.to_owned(),
                bounds: r,
                focused: false,
                disabled: false,
                checked: Some(active),
                invalid: false,
            });
            chips_out.push((chip.category, r));
            x += cw + 6;
        }
    });
    chips_out
}

fn draw_app_icon(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    item: &LauncherItem<'_>,
    opacity: f32,
    theme: Theme,
) {
    if let Some(icon_img) = item.icon_image {
        canvas.framed_app_icon(rect, icon_img, opacity, theme);
    } else {
        canvas.launcher_app_icon(rect, item.badge, item.initial, opacity, theme);
    }
}

fn draw_suggested_strip(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    metrics: &LauncherMetrics,
    spec: &LauncherSpec<'_>,
    opacity: f32,
    theme: Theme,
) -> Vec<(usize, Rect)> {
    let mut out = Vec::new();
    if metrics.suggested_row.3 <= 0 || spec.suggested.is_empty() {
        return out;
    }
    let op = |a: f32| (a * opacity).round() as u8;
    canvas.label_alpha(
        metrics.suggested_label_rect,
        spec.suggested_label,
        11,
        theme.secondary,
        op(230.0),
    );
    let strip = metrics.suggested_row;
    let strip_bg = if theme.is_dark() {
        mix_color(theme.panel, Color(255, 255, 255), 0.04)
    } else {
        mix_color(theme.panel, theme.sidebar, 0.35)
    };
    canvas.alpha_rounded(strip, 14, strip_bg, op(210.0));
    canvas.alpha_stroke_rounded(strip, 14, 1, theme.border, op(90.0));

    let count = spec.suggested.len().min(5);
    let slot_w = (strip.2 - 12) / count as i32;
    for (slot_i, (orig_idx, item)) in spec.suggested.iter().take(5).enumerate() {
        let cell = Rect(
            strip.0 + 6 + slot_i as i32 * slot_w,
            strip.1 + 4,
            slot_w,
            strip.3 - 8,
        );
        let hovered = spec.hovered_suggested == Some(*orig_idx);
        let pressed = spec.pressed_suggested == Some(*orig_idx);
        if hovered {
            canvas.alpha_rounded(cell.inset(2, 1), 11, theme.text, op(18.0));
        }
        let icon_side = 38;
        let lift = if hovered && !pressed { -1 } else { 0 };
        let icon_r = Rect(
            cell.0 + (cell.2 - icon_side) / 2,
            cell.1 + 5 + lift,
            icon_side,
            icon_side,
        );
        draw_app_icon(
            canvas,
            icon_r,
            item,
            if pressed { opacity * 0.68 } else { opacity },
            theme,
        );
        let label = truncate_to_width(canvas, item.name, 11, (cell.2 - 8).max(24));
        draw_centered_text(
            canvas,
            Rect(cell.0 + 4, cell.1 + 46, (cell.2 - 8).max(0), 18),
            &label,
            11,
            theme.text,
            op(240.0),
        );
        a11y.push(A11yNode {
            id: WidgetId(560 + slot_i as u64),
            role: Role::Button,
            name: item.name.to_owned(),
            bounds: cell,
            focused: false,
            disabled: false,
            checked: None,
            invalid: false,
        });
        out.push((*orig_idx, cell));
    }
    out
}

/// Renders the macOS 27-style floating Apps popover window and returns interactive hit rectangles.
pub fn draw_launcher(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    spec: &LauncherSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> LauncherLayout {
    let (w, h) = canvas.logical_size();
    let p = spec.open_progress.clamp(0.0, 1.0);
    let show_categories = !spec.categories.is_empty();
    let show_suggested = spec.active_category == LauncherCategory::All
        && spec.query.text().trim().is_empty()
        && spec.page == 0
        && !spec.suggested.is_empty();
    let list_mode = spec.view == LauncherView::List;

    let metrics = LauncherMetrics::compute_with_sections(
        w,
        h,
        spec.top_margin.max(PANEL_HEIGHT),
        spec.bottom_margin,
        show_suggested,
        show_categories,
        list_mode,
    );
    let page_count = if spec.items.is_empty() || list_mode {
        1
    } else {
        spec.items.len().div_ceil(metrics.page_capacity)
    };
    let page = spec.page.min(page_count.saturating_sub(1));

    if p <= 0.005 {
        return LauncherLayout {
            metrics,
            panel_rect: metrics.panel_rect,
            search_rect: metrics.search_rect,
            sort_btn: metrics.sort_btn,
            grid_btn: metrics.grid_btn,
            list_btn: metrics.list_btn,
            page_count,
            list_viewport: metrics.grid_area,
            ..LauncherLayout::default()
        };
    }

    // Subtle desktop scrim behind the floating Apps window
    let scrim_alpha = if appearance.reduced_transparency {
        (165.0 * p).round() as u8
    } else {
        (108.0 * p).round() as u8
    };
    canvas.alpha_fill(Rect(0, 0, w, h), Color(6, 10, 18), scrim_alpha);

    let slide_y = ((1.0 - p) * 14.0).round() as i32;
    let panel_rect = Rect(
        metrics.panel_rect.0,
        metrics.panel_rect.1 + slide_y,
        metrics.panel_rect.2,
        metrics.panel_rect.3,
    );
    let panel_radius = 22;
    canvas.shadow_level(panel_rect, panel_radius, ShadowLevel::Overlay, p, theme);
    let panel_alpha = if appearance.reduced_transparency {
        (255.0 * p).round() as u8
    } else {
        (242.0 * p).round() as u8
    };
    canvas.alpha_rounded(panel_rect, panel_radius, theme.panel, panel_alpha);
    canvas.alpha_stroke_rounded(
        panel_rect,
        panel_radius,
        1,
        theme.border,
        (185.0 * p).round() as u8,
    );

    let shifted_metrics = LauncherMetrics {
        panel_rect,
        search_rect: Rect(
            metrics.search_rect.0,
            metrics.search_rect.1 + slide_y,
            metrics.search_rect.2,
            metrics.search_rect.3,
        ),
        sort_btn: Rect(
            metrics.sort_btn.0,
            metrics.sort_btn.1 + slide_y,
            metrics.sort_btn.2,
            metrics.sort_btn.3,
        ),
        grid_btn: Rect(
            metrics.grid_btn.0,
            metrics.grid_btn.1 + slide_y,
            metrics.grid_btn.2,
            metrics.grid_btn.3,
        ),
        list_btn: Rect(
            metrics.list_btn.0,
            metrics.list_btn.1 + slide_y,
            metrics.list_btn.2,
            metrics.list_btn.3,
        ),
        chips_row: Rect(
            metrics.chips_row.0,
            metrics.chips_row.1 + slide_y,
            metrics.chips_row.2,
            metrics.chips_row.3,
        ),
        suggested_label_rect: Rect(
            metrics.suggested_label_rect.0,
            metrics.suggested_label_rect.1 + slide_y,
            metrics.suggested_label_rect.2,
            metrics.suggested_label_rect.3,
        ),
        suggested_row: Rect(
            metrics.suggested_row.0,
            metrics.suggested_row.1 + slide_y,
            metrics.suggested_row.2,
            metrics.suggested_row.3,
        ),
        grid_area: Rect(
            metrics.grid_area.0,
            metrics.grid_area.1 + slide_y,
            metrics.grid_area.2,
            metrics.grid_area.3,
        ),
        page_grid: Rect(
            metrics.page_grid.0,
            metrics.page_grid.1 + slide_y,
            metrics.page_grid.2,
            metrics.page_grid.3,
        ),
        indicator_row: Rect(
            metrics.indicator_row.0,
            metrics.indicator_row.1 + slide_y,
            metrics.indicator_row.2,
            metrics.indicator_row.3,
        ),
        ..metrics
    };

    let clear_btn = draw_launcher_search(canvas, a11y, shifted_metrics.search_rect, spec, p, theme);
    draw_header_controls(canvas, a11y, &shifted_metrics, spec, p, theme);
    let category_chips = draw_category_chips(
        canvas,
        a11y,
        shifted_metrics.chips_row,
        spec,
        p,
        theme,
    );
    let suggested_cells =
        draw_suggested_strip(canvas, a11y, &shifted_metrics, spec, p, theme);

    let mut cells = Vec::new();
    let mut pin_buttons = Vec::new();
    let mut prev_btn = None;
    let mut next_btn = None;
    let mut dots = Vec::new();
    let mut list_content_height = 0;

    if spec.items.is_empty() {
        let empty_r = Rect(
            shifted_metrics.grid_area.0,
            shifted_metrics.grid_area.1 + (shifted_metrics.grid_area.3 - 28) / 2,
            shifted_metrics.grid_area.2,
            28,
        );
        draw_centered_text(
            canvas,
            empty_r,
            spec.empty_message,
            15,
            theme.secondary,
            (215.0 * p).round() as u8,
        );
    } else if list_mode {
        const ROW_H: i32 = 44;
        const ROW_GAP: i32 = 2;
        let stride = ROW_H + ROW_GAP;
        let viewport = shifted_metrics.grid_area;
        list_content_height = (spec.items.len() as i32 * stride - ROW_GAP).max(0);
        let max_scroll = (list_content_height - viewport.3).max(0) as f32;
        let scroll = spec.list_scroll.clamp(0.0, max_scroll).round() as i32;
        let has_bar = list_content_height > viewport.3;
        let row_w = viewport.2 - if has_bar { 10 } else { 0 };

        canvas.with_clip(viewport, |canvas| {
            for (idx, item) in spec.items.iter().enumerate() {
                let y = viewport.1 + idx as i32 * stride - scroll;
                if y + ROW_H < viewport.1 || y > viewport.1 + viewport.3 {
                    continue;
                }
                let row_r = Rect(viewport.0, y, row_w, ROW_H);
                let is_hovered = spec.hovered == Some(idx);
                let is_pressed = spec.pressed == Some(idx);
                let is_selected = spec.selected == Some(idx) && spec.keyboard_nav;

                if is_selected {
                    canvas.alpha_rounded(row_r, 10, theme.accent, (36.0 * p).round() as u8);
                    canvas.alpha_stroke_rounded(row_r, 10, 1, theme.accent, (200.0 * p).round() as u8);
                } else if is_hovered {
                    canvas.alpha_rounded(row_r, 10, theme.text, (16.0 * p).round() as u8);
                }

                let icon_r = Rect(row_r.0 + 10, row_r.1 + (ROW_H - 28) / 2, 28, 28);
                draw_app_icon(
                    canvas,
                    icon_r,
                    item,
                    if is_pressed { p * 0.68 } else { p },
                    theme,
                );

                let pin_btn_w = if item.pinnable { 28 } else { 0 };
                let pin_reserve = if item.pinnable { pin_btn_w + 12 } else { 10 };
                let cat_w = if item.category_label.is_empty() {
                    0
                } else {
                    canvas
                        .measure_text(item.category_label, Face::Interface, 12)
                        .min(130)
                        + 12
                };
                let name_x = icon_r.0 + icon_r.2 + 12;
                let name_max_w = (row_r.0 + row_r.2 - pin_reserve - cat_w - name_x).max(60);
                let name = truncate_to_width(canvas, item.name, 13, name_max_w);
                canvas.label_alpha(
                    Rect(name_x, row_r.1, name_max_w, ROW_H),
                    &name,
                    13,
                    theme.text,
                    (248.0 * p).round() as u8,
                );

                if cat_w > 0 {
                    let cat_x = row_r.0 + row_r.2 - pin_reserve - cat_w;
                    let cat_txt = truncate_to_width(canvas, item.category_label, 12, cat_w - 8);
                    canvas.label_alpha(
                        Rect(cat_x, row_r.1, cat_w - 8, ROW_H),
                        &cat_txt,
                        12,
                        theme.tertiary,
                        (225.0 * p).round() as u8,
                    );
                }

                if item.pinnable {
                    let pin_r = Rect(
                        row_r.0 + row_r.2 - pin_btn_w - 8,
                        row_r.1 + (ROW_H - 26) / 2,
                        pin_btn_w,
                        26,
                    );
                    if item.pinned || is_hovered || is_selected {
                        let pin_hov = spec.hovered_pin == Some(idx);
                        if pin_hov {
                            canvas.alpha_rounded(pin_r, 8, theme.accent, (38.0 * p).round() as u8);
                        } else if item.pinned {
                            canvas.alpha_rounded(pin_r, 8, theme.accent, (22.0 * p).round() as u8);
                        }
                        canvas.icon(
                            pin_r.inset(6, 5),
                            if item.pinned { UiIcon::Dock } else { UiIcon::Star },
                            if item.pinned || pin_hov {
                                theme.accent
                            } else {
                                theme.secondary
                            },
                        );
                    }
                    pin_buttons.push((idx, pin_r));
                }

                let visible_row = row_r.intersection(viewport);
                if visible_row.2 > 0 && visible_row.3 > 0 {
                    cells.push((idx, visible_row));
                    a11y.push(A11yNode {
                        id: WidgetId(600 + idx as u64),
                        role: Role::Button,
                        name: item.name.to_owned(),
                        bounds: visible_row,
                        focused: is_selected,
                        disabled: false,
                        checked: None,
                        invalid: false,
                    });
                }
            }

            if has_bar {
                let track = Rect(viewport.0 + viewport.2 - 5, viewport.1 + 4, 4, (viewport.3 - 8).max(20));
                let thumb_h = ((viewport.3 as f32 / list_content_height as f32) * track.3 as f32)
                    .round()
                    .clamp(24.0, track.3 as f32) as i32;
                let frac = if max_scroll > 0.0 {
                    (spec.list_scroll / max_scroll).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let thumb_y = track.1 + ((track.3 - thumb_h) as f32 * frac).round() as i32;
                canvas.alpha_rounded(
                    Rect(track.0, thumb_y, track.2, thumb_h),
                    2,
                    theme.tertiary,
                    (150.0 * p).round() as u8,
                );
            }
        });
    } else {
        let zoom = 0.96 + 0.04 * p;
        let center_x = shifted_metrics.page_grid.0 as f32 + shifted_metrics.page_grid.2 as f32 * 0.5;
        let center_y = shifted_metrics.page_grid.1 as f32 + shifted_metrics.page_grid.3 as f32 * 0.5;
        let page_stride = (shifted_metrics.page_grid.2 + 40) as f32;
        let base_page = spec.page_offset.floor().max(0.0) as usize;
        let first_p = base_page.saturating_sub(1);
        let last_p = (base_page + 2).min(page_count.saturating_sub(1));

        canvas.with_clip(shifted_metrics.grid_area.inset(-4, -4), |canvas| {
            for draw_page in first_p..=last_p {
                let dx = ((draw_page as f32 - spec.page_offset) * page_stride).round() as i32;
                let start = draw_page * shifted_metrics.page_capacity;
                let end = (start + shifted_metrics.page_capacity).min(spec.items.len());
                for (slot, (global_idx, item)) in spec.items[start..end]
                    .iter()
                    .enumerate()
                    .map(|(s, it)| (s, (start + s, it)))
                {
                    let base = shifted_metrics.cell_rect(slot);
                    let cx = base.0 as f32 + base.2 as f32 * 0.5;
                    let cy = base.1 as f32 + base.3 as f32 * 0.5;
                    let zx =
                        (center_x + (cx - center_x) * zoom - base.2 as f32 * 0.5).round() as i32;
                    let zy =
                        (center_y + (cy - center_y) * zoom - base.3 as f32 * 0.5).round() as i32;
                    let cell = Rect(zx + dx, zy, base.2, base.3);

                    let is_hovered = spec.hovered == Some(global_idx);
                    let is_pressed = spec.pressed == Some(global_idx);
                    let is_selected = spec.selected == Some(global_idx) && spec.keyboard_nav;

                    let card_w = (shifted_metrics.icon_size + 36).min(cell.2 - 6);
                    let card_h = (shifted_metrics.icon_size
                        + shifted_metrics.label_line_height * 2
                        + 20)
                        .min(cell.3 - 4);
                    let card = Rect(
                        cell.0 + (cell.2 - card_w) / 2,
                        cell.1 + (cell.3 - card_h) / 2,
                        card_w,
                        card_h,
                    );

                    if is_selected {
                        canvas.alpha_rounded(card, 15, theme.accent, (36.0 * p).round() as u8);
                        canvas.alpha_stroke_rounded(
                            card,
                            15,
                            2,
                            theme.accent,
                            (225.0 * p).round() as u8,
                        );
                    } else if is_hovered {
                        canvas.alpha_rounded(card, 15, theme.text, (16.0 * p).round() as u8);
                    }

                    let lift = if is_hovered && !is_pressed { -2 } else { 0 };
                    let icon_side = ((shifted_metrics.icon_size as f32) * zoom).round() as i32;
                    let icon_x = card.0 + (card.2 - icon_side) / 2;
                    let icon_y = card.1 + 8 + lift;
                    let icon_r = Rect(icon_x, icon_y, icon_side, icon_side);
                    let icon_opacity = if is_pressed { p * 0.68 } else { p };

                    draw_app_icon(canvas, icon_r, item, icon_opacity, theme);

                    let label_top = card.1 + 8 + shifted_metrics.icon_size + 6;
                    let label_max_w = (cell.2 - 8).max(56);
                    let lines = wrap_two_lines(
                        canvas,
                        item.name,
                        shifted_metrics.label_size,
                        label_max_w,
                    );
                    let label_alpha = (242.0 * p).round() as u8;
                    for (line_idx, line) in lines.iter().flatten().enumerate() {
                        let ly = label_top + line_idx as i32 * shifted_metrics.label_line_height;
                        draw_centered_text(
                            canvas,
                            Rect(cell.0 + 4, ly, label_max_w, shifted_metrics.label_line_height),
                            line,
                            shifted_metrics.label_size,
                            theme.text,
                            label_alpha,
                        );
                    }

                    if draw_page == page {
                        cells.push((global_idx, card));
                        a11y.push(A11yNode {
                            id: WidgetId(600 + global_idx as u64),
                            role: Role::Button,
                            name: item.name.to_owned(),
                            bounds: card,
                            focused: is_selected,
                            disabled: false,
                            checked: None,
                            invalid: false,
                        });
                    }
                }
            }
        });

        if page_count > 1 {
            let nav_size = 28;
            let nav_y =
                shifted_metrics.page_grid.1 + (shifted_metrics.page_grid.3 - nav_size) / 2;
            if page > 0 {
                let r = Rect(panel_rect.0 + 8, nav_y, nav_size, nav_size);
                let hov = spec.pointer.is_some_and(|(x, y)| r.contains(x, y));
                canvas.alpha_rounded(
                    r,
                    nav_size / 2,
                    theme.text,
                    ((if hov { 30.0 } else { 14.0 }) * p).round() as u8,
                );
                canvas.icon(r.inset(7, 7), UiIcon::ChevronLeft, theme.text);
                prev_btn = Some(r);
            }
            if page + 1 < page_count {
                let r = Rect(
                    panel_rect.0 + panel_rect.2 - nav_size - 8,
                    nav_y,
                    nav_size,
                    nav_size,
                );
                let hov = spec.pointer.is_some_and(|(x, y)| r.contains(x, y));
                canvas.alpha_rounded(
                    r,
                    nav_size / 2,
                    theme.text,
                    ((if hov { 30.0 } else { 14.0 }) * p).round() as u8,
                );
                canvas.icon(r.inset(7, 7), UiIcon::ChevronRight, theme.text);
                next_btn = Some(r);
            }

            let dot = shifted_metrics.dot_size;
            let active_w = dot + 10;
            let gap = (dot as f32 * 1.4).round() as i32;
            let total_w = (page_count as i32 - 1) * (dot + gap) + active_w;
            let mut dx = shifted_metrics.indicator_row.0
                + (shifted_metrics.indicator_row.2 - total_w) / 2;
            let dy = shifted_metrics.indicator_row.1
                + (shifted_metrics.indicator_row.3 - dot) / 2;
            for i in 0..page_count {
                let is_cur = i == page;
                let dw = if is_cur { active_w } else { dot };
                let dr = Rect(dx, dy, dw, dot);
                let hit = dr.inset(-5, -6);
                let hov = spec.pointer.is_some_and(|(x, y)| hit.contains(x, y));
                let a = if is_cur {
                    (235.0 * p).round() as u8
                } else if hov {
                    (150.0 * p).round() as u8
                } else {
                    (85.0 * p).round() as u8
                };
                canvas.alpha_rounded(
                    dr,
                    dot / 2,
                    if is_cur { theme.accent } else { theme.tertiary },
                    a,
                );
                dots.push(hit);
                dx += dw + gap;
            }
        }
    }

    LauncherLayout {
        metrics: shifted_metrics,
        panel_rect,
        search_rect: shifted_metrics.search_rect,
        clear_btn,
        sort_btn: shifted_metrics.sort_btn,
        grid_btn: shifted_metrics.grid_btn,
        list_btn: shifted_metrics.list_btn,
        category_chips,
        suggested_cells,
        cells,
        pin_buttons,
        dots,
        prev_btn,
        next_btn,
        page_count,
        list_viewport: shifted_metrics.grid_area,
        list_content_height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ThemeMode, render_offscreen};

    fn test_items() -> Vec<LauncherItem<'static>> {
        vec![
            LauncherItem {
                name: "Files",
                badge: AppBadgeKind::Files,
                icon_image: None,
                initial: 'F',
                category_label: "Utilities",
                pinned: true,
                pinnable: false,
            },
            LauncherItem {
                name: "Terminal",
                badge: AppBadgeKind::Terminal,
                icon_image: None,
                initial: 'T',
                category_label: "Development",
                pinned: true,
                pinnable: false,
            },
            LauncherItem {
                name: "Settings",
                badge: AppBadgeKind::Settings,
                icon_image: None,
                initial: 'S',
                category_label: "Utilities",
                pinned: true,
                pinnable: false,
            },
            LauncherItem {
                name: "3D Studio",
                badge: AppBadgeKind::Graphics,
                icon_image: None,
                initial: '3',
                category_label: "Creativity",
                pinned: false,
                pinnable: true,
            },
            LauncherItem {
                name: "Web Browser",
                badge: AppBadgeKind::Browser,
                icon_image: None,
                initial: 'W',
                category_label: "Internet",
                pinned: true,
                pinnable: true,
            },
            LauncherItem {
                name: "Messages",
                badge: AppBadgeKind::Chat,
                icon_image: None,
                initial: 'M',
                category_label: "Internet",
                pinned: false,
                pinnable: true,
            },
        ]
    }

    #[test]
    fn launcher_category_classification_maps_desktop_groups() {
        assert_eq!(
            classify_app_category("Development;IDE;", AppBadgeKind::Code, "code"),
            LauncherCategory::Development
        );
        assert_eq!(
            classify_app_category("Network;WebBrowser;", AppBadgeKind::Browser, "firefox"),
            LauncherCategory::Internet
        );
        assert_eq!(
            classify_app_category("Graphics;3DGraphics;", AppBadgeKind::Graphics, "blender"),
            LauncherCategory::Creativity
        );
        assert_eq!(
            classify_app_category("Office;Calendar;", AppBadgeKind::Calendar, "cal"),
            LauncherCategory::Productivity
        );
        assert_eq!(
            classify_app_category("Game;Arcade;", AppBadgeKind::Generic(0), "supertux"),
            LauncherCategory::Games
        );
        assert_eq!(
            classify_app_category("System;FileManager;", AppBadgeKind::Files, "astra-files"),
            LauncherCategory::Utilities
        );
        assert_eq!(
            classify_app_category("", AppBadgeKind::Generic(1), "custom-app"),
            LauncherCategory::Other
        );
    }

    #[test]
    fn launcher_scrim_has_no_horizontal_seams() {
        let appearance = Appearance::default();
        let surface = render_offscreen(640, 480, 1, |canvas| {
            canvas.fill(Rect(0, 0, 640, 480), Color(42, 52, 65));
            draw_launcher(
                canvas,
                &mut A11yTree::default(),
                &LauncherSpec {
                    items: &[],
                    suggested: &[],
                    suggested_label: "Suggested",
                    categories: &[],
                    active_category: LauncherCategory::All,
                    view: LauncherView::Grid,
                    sort: LauncherSort::Suggested,
                    sort_label: "Suggested",
                    query: &TextInputState::new("", false),
                    placeholder: "Search applications",
                    empty_message: "No applications found",
                    page: 0,
                    page_offset: 0.0,
                    list_scroll: 0.0,
                    hovered: None,
                    pressed: None,
                    selected: None,
                    hovered_suggested: None,
                    pressed_suggested: None,
                    hovered_pin: None,
                    keyboard_nav: false,
                    open_progress: 1.0,
                    pointer: None,
                    top_margin: PANEL_HEIGHT,
                    bottom_margin: 96,
                },
                Theme::for_mode(appearance.mode),
                appearance,
            );
        })
        .unwrap();
        let first = &surface.pixels[0..4];
        for row in surface.pixels.as_chunks::<{ 640 * 4 }>().0 {
            assert_eq!(&row[0..4], first);
        }
    }

    #[test]
    fn launcher_metrics_scale_across_desktop_resolutions() {
        for (w, h) in [(1024, 768), (1280, 800), (1920, 1080)] {
            let m = LauncherMetrics::compute(w, h, PANEL_HEIGHT, 96);
            assert!(m.columns >= 4 && m.rows >= 2);
            assert!(m.icon_size >= 38 && m.icon_size <= 64);
            assert!(m.panel_rect.0 >= 0 && m.panel_rect.0 + m.panel_rect.2 <= w);
            assert!(m.panel_rect.1 >= PANEL_HEIGHT);
            assert!(m.search_rect.1 >= m.panel_rect.1);
            assert!(m.page_grid.0 >= m.panel_rect.0);
            assert!(m.page_grid.1 >= m.search_rect.1 + m.search_rect.3);
            assert!(m.page_grid.1 + m.page_grid.3 <= m.indicator_row.1);
        }
    }

    #[test]
    fn launcher_keyboard_navigation_crosses_page_boundaries() {
        assert_eq!(
            move_launcher_selection(Some(4), 0, 20, 5, 15, LauncherDir::Right),
            Some(15)
        );
        assert_eq!(
            move_launcher_selection(Some(15), 1, 20, 5, 15, LauncherDir::Left),
            Some(4)
        );
        assert_eq!(
            move_launcher_selection(Some(0), 0, 20, 5, 15, LauncherDir::Down),
            Some(5)
        );
        assert_eq!(
            move_launcher_selection(Some(5), 0, 20, 5, 15, LauncherDir::Up),
            Some(0)
        );
        assert_eq!(
            move_launcher_selection(Some(0), 0, 20, 5, 15, LauncherDir::Left),
            None
        );
    }

    #[test]
    fn launcher_renders_grid_and_list_with_categories_in_both_themes() {
        let items = test_items();
        let suggested = [
            (0, items[0].clone()),
            (1, items[1].clone()),
            (3, items[3].clone()),
        ];
        let chips = [
            LauncherCategoryChip {
                category: LauncherCategory::All,
                label: "All",
            },
            LauncherCategoryChip {
                category: LauncherCategory::Utilities,
                label: "Utilities",
            },
            LauncherCategoryChip {
                category: LauncherCategory::Internet,
                label: "Internet",
            },
            LauncherCategoryChip {
                category: LauncherCategory::Development,
                label: "Development",
            },
        ];
        let query = TextInputState::new("", false);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for view in [LauncherView::Grid, LauncherView::List] {
                let appearance = Appearance {
                    mode,
                    ..Appearance::default()
                };
                let theme = Theme::for_mode(mode);
                let mut a11y = A11yTree::default();
                let mut layout = LauncherLayout::default();
                render_offscreen(1280, 800, 1, |canvas| {
                    layout = draw_launcher(
                        canvas,
                        &mut a11y,
                        &LauncherSpec {
                            items: &items,
                            suggested: &suggested,
                            suggested_label: "Suggested",
                            categories: &chips,
                            active_category: LauncherCategory::All,
                            view,
                            sort: LauncherSort::Suggested,
                            sort_label: "Suggested",
                            query: &query,
                            placeholder: "Search applications",
                            empty_message: "No applications found",
                            page: 0,
                            page_offset: 0.0,
                            list_scroll: 0.0,
                            hovered: Some(3),
                            pressed: None,
                            selected: Some(0),
                            hovered_suggested: None,
                            pressed_suggested: None,
                            hovered_pin: None,
                            keyboard_nav: true,
                            open_progress: 1.0,
                            pointer: None,
                            top_margin: PANEL_HEIGHT,
                            bottom_margin: 96,
                        },
                        theme,
                        appearance,
                    );
                })
                .unwrap();
                assert_eq!(layout.cells.len(), 6);
                assert_eq!(layout.suggested_cells.len(), 3);
                assert_eq!(layout.category_chips.len(), 4);
                assert_eq!(layout.page_count, 1);
                if view == LauncherView::List {
                    assert_eq!(layout.pin_buttons.len(), 3);
                }
            }
        }
    }
}
