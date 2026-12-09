use crate::{
    A11yNode, A11yTree, AppBadgeKind, AppIconImage, Appearance, Canvas, Color, Face, PANEL_HEIGHT,
    Rect, Role, TextInputState, Theme, UiIcon, WidgetId,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LauncherDir {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct LauncherMetrics {
    pub width: i32,
    pub height: i32,
    pub content: Rect,
    pub search_rect: Rect,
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
    /// Computes responsive fullscreen application launcher grid metrics.
    pub fn compute(width: i32, height: i32, top_margin: i32, bottom_margin: i32) -> Self {
        let w = width.max(320);
        let h = height.max(320);
        let wf = w as f32;
        let hf = h as f32;

        let outer_h = (wf * 0.045).round().clamp(24.0, 96.0) as i32;
        let outer_v = (hf * 0.035).round().clamp(16.0, 52.0) as i32;
        let section_gap = (hf * 0.028).round().clamp(14.0, 42.0) as i32;

        let search_w = (wf * 0.28).round().clamp(260.0, 400.0).min(wf - 48.0) as i32;
        let search_h = 40;
        let dot_size = (hf * 0.0115).round().clamp(8.0, 11.0) as i32;

        let left = outer_h;
        let top = top_margin + outer_v;
        let right = outer_h;
        let bottom = bottom_margin + outer_v;
        let content = Rect(
            left,
            top,
            (w - left - right).max(200),
            (h - top - bottom).max(180),
        );

        let search_rect = Rect(
            content.0 + (content.2 - search_w) / 2,
            content.1,
            search_w,
            search_h,
        );
        let indicator_row = Rect(
            content.0,
            content.1 + content.3 - dot_size - 10,
            content.2,
            dot_size + 10,
        );
        let grid_top = search_rect.1 + search_rect.3 + section_gap;
        let grid_bottom = (indicator_row.1 - section_gap).max(grid_top + 120);
        let grid_area = Rect(
            content.0,
            grid_top,
            content.2,
            (grid_bottom - grid_top).max(120),
        );

        let gw = grid_area.2;
        let gh = grid_area.3;
        let columns = if gw < 680 {
            4
        } else if gw < 1040 {
            5
        } else if gw < 1460 {
            6
        } else if gw < 1920 {
            7
        } else {
            8
        };
        let rows = if gh < 340 {
            2
        } else if gh < 520 {
            3
        } else if gh < 780 {
            4
        } else {
            5
        };
        let page_capacity = (columns * rows).max(1);

        let usable_w = (gw as f32 * 0.88).floor() as i32;
        let cell_width = (usable_w / columns as i32).clamp(96, 192);
        let cell_height = (gh / rows as i32).clamp(96, 176);

        let label_size: u16 = ((cell_width as f32) * 0.088).round().clamp(12.0, 14.0) as u16;
        let label_line_height = (f32::from(label_size) * 1.32).round() as i32;
        let icon_max_h = ((cell_height - label_line_height * 2 - 26) as f32).max(40.0);
        let icon_size = ((cell_width as f32 * 0.48).min(icon_max_h))
            .round()
            .clamp(48.0, 78.0) as i32;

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
            content,
            search_rect,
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

/// 2D grid keyboard navigation across application launcher pages.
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

pub struct LauncherItem<'a> {
    pub name: &'a str,
    pub badge: AppBadgeKind,
    pub icon_image: Option<&'a AppIconImage>,
    pub initial: char,
}

pub struct LauncherSpec<'a> {
    pub items: &'a [LauncherItem<'a>],
    pub query: &'a TextInputState,
    pub placeholder: &'a str,
    pub empty_message: &'a str,
    pub page: usize,
    pub page_offset: f32,
    pub hovered: Option<usize>,
    pub pressed: Option<usize>,
    pub selected: Option<usize>,
    pub keyboard_nav: bool,
    pub open_progress: f32,
    pub pointer: Option<(i32, i32)>,
    pub top_margin: i32,
    pub bottom_margin: i32,
}

#[derive(Clone, Debug, Default)]
pub struct LauncherLayout {
    pub metrics: LauncherMetrics,
    pub search_rect: Rect,
    pub clear_btn: Option<Rect>,
    pub cells: Vec<(usize, Rect)>,
    pub dots: Vec<Rect>,
    pub prev_btn: Option<Rect>,
    pub next_btn: Option<Rect>,
    pub page_count: usize,
}

fn truncate_to_width(canvas: &Canvas<'_>, text: &str, size: u16, max_w: i32) -> String {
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

fn draw_shadowed_center_text(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    text: &str,
    size: u16,
    alpha: u8,
) {
    if alpha == 0 || text.is_empty() {
        return;
    }
    let tw = canvas.measure_text(text, Face::Interface, size);
    let tx = rect.0 + ((rect.2 - tw) / 2).max(0);
    let shadow_a = ((u16::from(alpha) * 140) / 255) as u8;
    canvas.label_alpha(
        Rect(tx, rect.1 + 1, rect.2, rect.3),
        text,
        size,
        Color(0, 0, 0),
        shadow_a,
    );
    canvas.label_alpha(
        Rect(tx, rect.1, rect.2, rect.3),
        text,
        size,
        Color(255, 255, 255),
        alpha,
    );
}

fn draw_launcher_search(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    rect: Rect,
    spec: &LauncherSpec<'_>,
    opacity: f32,
    appearance: Appearance,
) -> Option<Rect> {
    let query = spec.query;
    let placeholder = spec.placeholder;
    let pointer = spec.pointer;
    let radius = rect.3 / 2;
    let text = query.text();
    let has_text = !text.is_empty();
    let hovered = pointer.is_some_and(|(x, y)| rect.contains(x, y));

    let opacity_byte = |level: f32| (level * opacity).round() as u8;
    let fill = if hovered || has_text { 246.0 } else { 228.0 };
    canvas.alpha_rounded(
        rect,
        radius,
        Color(34, 47, 66),
        opacity_byte(if appearance.reduced_transparency {
            255.0
        } else {
            fill
        }),
    );
    canvas.alpha_stroke_rounded(
        rect,
        radius,
        1,
        Color(175, 196, 222),
        opacity_byte(if has_text || hovered { 155.0 } else { 110.0 }),
    );

    let ink = Color(241, 246, 255);
    let subdued = Color(211, 224, 241);
    let icon = Rect(rect.0 + 14, rect.1 + (rect.3 - 16) / 2, 16, 16);
    canvas.icon(icon, UiIcon::Search, subdued);
    let inset = 40;
    let mut clear_btn = None;
    if !has_text {
        canvas.label_alpha(
            Rect(rect.0 + inset, rect.1, (rect.2 - inset - 14).max(0), rect.3),
            placeholder,
            14,
            subdued,
            opacity_byte(255.0),
        );
    } else {
        let clear = Rect(rect.0 + rect.2 - 34, rect.1 + (rect.3 - 24) / 2, 24, 24);
        clear_btn = Some(clear);
        let clear_hovered = pointer.is_some_and(|(x, y)| clear.contains(x, y));
        canvas.alpha_rounded(
            clear,
            12,
            ink,
            opacity_byte(if clear_hovered { 78.0 } else { 42.0 }),
        );
        canvas.icon(clear.inset(4, 4), UiIcon::Close, ink);

        let text_x = rect.0 + inset;
        let text_rect = Rect(text_x, rect.1, (clear.0 - text_x - 8).max(0), rect.3);
        let width_to = |i| canvas.measure_text(&text[..i], Face::Interface, 14);
        let cursor_x = width_to(query.cursor());
        let selection = query
            .selection_range()
            .map(|(a, b)| (width_to(a), width_to(b)));
        let scroll = (cursor_x - text_rect.2 + 3).max(0);
        let rendered_x = text_x - scroll;
        let text_w = canvas.measure_text(text, Face::Interface, 14);
        canvas.with_clip(text_rect, |canvas| {
            if let Some((start, end)) = selection {
                canvas.alpha_rounded(
                    Rect(rendered_x + start, rect.1 + 9, end - start, rect.3 - 18),
                    4,
                    Color(93, 156, 255),
                    opacity_byte(166.0),
                );
            }
            canvas.text_alpha(
                Rect(rendered_x, rect.1, text_w + 3, rect.3),
                text,
                Face::Interface,
                14,
                ink,
                opacity_byte(255.0),
            );
            if selection.is_none() {
                canvas.alpha_fill(
                    Rect(rendered_x + cursor_x, rect.1 + 10, 2, rect.3 - 20),
                    Color(165, 205, 255),
                    opacity_byte(255.0),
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

/// Renders the fullscreen AstraOS application launcher overlay and returns interactive hit rectangles.
pub fn draw_launcher(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    spec: &LauncherSpec<'_>,
    theme: Theme,
    appearance: Appearance,
) -> LauncherLayout {
    let (w, h) = canvas.logical_size();
    let p = spec.open_progress.clamp(0.0, 1.0);
    let metrics =
        LauncherMetrics::compute(w, h, spec.top_margin.max(PANEL_HEIGHT), spec.bottom_margin);
    let page_count = if spec.items.is_empty() {
        1
    } else {
        spec.items.len().div_ceil(metrics.page_capacity)
    };
    let page = spec.page.min(page_count.saturating_sub(1));

    if p <= 0.005 {
        return LauncherLayout {
            metrics,
            search_rect: metrics.search_rect,
            page_count,
            ..LauncherLayout::default()
        };
    }

    // Translucent dark-glass fullscreen scrim so white labels stay ultra-crisp over any desktop
    let scrim_alpha = if appearance.reduced_transparency {
        (246.0 * p).round() as u8
    } else {
        (210.0 * p).round() as u8
    };
    canvas.alpha_fill(Rect(0, 0, w, h), Color(9, 14, 25), scrim_alpha);

    // Search field slides subtly downward during open animation
    let slide_y = ((1.0 - p) * -10.0).round() as i32;
    let search_rect = Rect(
        metrics.search_rect.0,
        metrics.search_rect.1 + slide_y,
        metrics.search_rect.2,
        metrics.search_rect.3,
    );
    let clear_btn = draw_launcher_search(canvas, a11y, search_rect, spec, p, appearance);

    let mut cells = Vec::new();
    let zoom = 0.95 + 0.05 * p;
    let center_x = metrics.page_grid.0 as f32 + metrics.page_grid.2 as f32 * 0.5;
    let center_y = metrics.page_grid.1 as f32 + metrics.page_grid.3 as f32 * 0.5;

    if spec.items.is_empty() {
        let empty_r = Rect(
            metrics.grid_area.0,
            metrics.grid_area.1 + (metrics.grid_area.3 - 32) / 2,
            metrics.grid_area.2,
            32,
        );
        draw_shadowed_center_text(
            canvas,
            empty_r,
            spec.empty_message,
            18,
            (185.0 * p).round() as u8,
        );
    } else {
        let page_stride = (metrics.page_grid.2 + 64) as f32;
        let base_page = spec.page_offset.floor().max(0.0) as usize;
        let first_p = base_page.saturating_sub(1);
        let last_p = (base_page + 2).min(page_count.saturating_sub(1));

        canvas.with_clip(metrics.page_grid.inset(-8, -8), |canvas| {
            for draw_page in first_p..=last_p {
                let dx = ((draw_page as f32 - spec.page_offset) * page_stride).round() as i32;
                let start = draw_page * metrics.page_capacity;
                let end = (start + metrics.page_capacity).min(spec.items.len());
                for (slot, (global_idx, item)) in spec.items[start..end]
                    .iter()
                    .enumerate()
                    .map(|(s, it)| (s, (start + s, it)))
                {
                    let base = metrics.cell_rect(slot);
                    // Subtle open zoom around grid center + horizontal page slide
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

                    let card_w = (metrics.icon_size + 36).min(cell.2 - 6);
                    let card_h =
                        (metrics.icon_size + metrics.label_line_height * 2 + 24).min(cell.3 - 4);
                    let card = Rect(
                        cell.0 + (cell.2 - card_w) / 2,
                        cell.1 + (cell.3 - card_h) / 2,
                        card_w,
                        card_h,
                    );

                    if is_selected {
                        canvas.alpha_rounded(
                            card,
                            18,
                            Color(255, 255, 255),
                            (44.0 * p).round() as u8,
                        );
                        canvas.stroke_rounded(card, 18, 2, Color(137, 175, 255));
                    } else if is_hovered {
                        canvas.alpha_rounded(
                            card,
                            18,
                            Color(255, 255, 255),
                            (26.0 * p).round() as u8,
                        );
                    }

                    let lift = if is_hovered && !is_pressed { -2 } else { 0 };
                    let icon_side = ((metrics.icon_size as f32) * zoom).round() as i32;
                    let icon_x = card.0 + (card.2 - icon_side) / 2;
                    let icon_y = card.1 + 10 + lift;
                    let icon_r = Rect(icon_x, icon_y, icon_side, icon_side);
                    let icon_opacity = if is_pressed { p * 0.68 } else { p };

                    if let Some(icon_img) = item.icon_image {
                        canvas.framed_app_icon(icon_r, icon_img, icon_opacity, theme);
                    } else {
                        canvas.launcher_app_icon(
                            icon_r,
                            item.badge,
                            item.initial,
                            icon_opacity,
                            theme,
                        );
                    }

                    let label_top = card.1 + 10 + metrics.icon_size + 8;
                    let label_max_w = (cell.2 - 10).max(60);
                    let lines = wrap_two_lines(canvas, item.name, metrics.label_size, label_max_w);
                    let label_alpha = (248.0 * p).round() as u8;
                    for (line_idx, line) in lines.iter().flatten().enumerate() {
                        let ly = label_top + line_idx as i32 * metrics.label_line_height;
                        draw_shadowed_center_text(
                            canvas,
                            Rect(cell.0 + 5, ly, label_max_w, metrics.label_line_height),
                            line,
                            metrics.label_size,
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
    }

    // Optional left/right page chevrons when multiple pages exist
    let mut prev_btn = None;
    let mut next_btn = None;
    let mut dots = Vec::new();
    if page_count > 1 {
        let nav_size = 38;
        let nav_y = metrics.page_grid.1 + (metrics.page_grid.3 - nav_size) / 2;
        if page > 0 {
            let r = Rect(
                (metrics.page_grid.0 - nav_size - 16).max(16),
                nav_y,
                nav_size,
                nav_size,
            );
            let hov = spec.pointer.is_some_and(|(x, y)| r.contains(x, y));
            canvas.alpha_rounded(
                r,
                nav_size / 2,
                Color(255, 255, 255),
                ((if hov { 58.0 } else { 26.0 }) * p).round() as u8,
            );
            canvas.icon(r.inset(10, 10), UiIcon::ChevronLeft, Color(245, 248, 255));
            prev_btn = Some(r);
        }
        if page + 1 < page_count {
            let r = Rect(
                (metrics.page_grid.0 + metrics.page_grid.2 + 16).min(w - nav_size - 16),
                nav_y,
                nav_size,
                nav_size,
            );
            let hov = spec.pointer.is_some_and(|(x, y)| r.contains(x, y));
            canvas.alpha_rounded(
                r,
                nav_size / 2,
                Color(255, 255, 255),
                ((if hov { 58.0 } else { 26.0 }) * p).round() as u8,
            );
            canvas.icon(r.inset(10, 10), UiIcon::ChevronRight, Color(245, 248, 255));
            next_btn = Some(r);
        }

        // Centered page indicator dots
        let dot = metrics.dot_size;
        let active_w = dot + 10;
        let gap = (dot as f32 * 1.35).round() as i32;
        let total_w = (page_count as i32 - 1) * (dot + gap) + active_w;
        let mut dx = metrics.indicator_row.0 + (metrics.indicator_row.2 - total_w) / 2;
        let dy = metrics.indicator_row.1 + (metrics.indicator_row.3 - dot) / 2;
        for i in 0..page_count {
            let is_cur = i == page;
            let dw = if is_cur { active_w } else { dot };
            let dr = Rect(dx, dy, dw, dot);
            let hit = dr.inset(-5, -6);
            let hov = spec.pointer.is_some_and(|(x, y)| hit.contains(x, y));
            let a = if is_cur {
                (250.0 * p).round() as u8
            } else if hov {
                (175.0 * p).round() as u8
            } else {
                (110.0 * p).round() as u8
            };
            canvas.alpha_rounded(dr, dot / 2, Color(255, 255, 255), a);
            dots.push(hit);
            dx += dw + gap;
        }
    }

    LauncherLayout {
        metrics,
        search_rect,
        clear_btn,
        cells,
        dots,
        prev_btn,
        next_btn,
        page_count,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ThemeMode, render_offscreen};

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
                    query: &TextInputState::new("", false),
                    placeholder: "Search applications",
                    empty_message: "No applications found",
                    page: 0,
                    page_offset: 0.0,
                    hovered: None,
                    pressed: None,
                    selected: None,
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
            assert!(m.icon_size >= 48 && m.icon_size <= 78);
            assert!(m.search_rect.1 >= PANEL_HEIGHT);
            assert!(m.page_grid.0 >= 0 && m.page_grid.0 + m.page_grid.2 <= w);
            assert!(m.page_grid.1 >= m.search_rect.1 + m.search_rect.3);
            assert!(m.page_grid.1 + m.page_grid.3 <= m.indicator_row.1);
        }
    }

    #[test]
    fn launcher_keyboard_navigation_crosses_page_boundaries() {
        // 5 columns x 3 rows = 15 per page, 20 total items (2 pages)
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
    fn launcher_renders_grid_and_pagination_in_both_themes() {
        let items = [
            LauncherItem {
                name: "Files",
                badge: AppBadgeKind::Files,
                icon_image: None,
                initial: 'F',
            },
            LauncherItem {
                name: "Terminal",
                badge: AppBadgeKind::Terminal,
                icon_image: None,
                initial: 'T',
            },
            LauncherItem {
                name: "Settings",
                badge: AppBadgeKind::Settings,
                icon_image: None,
                initial: 'S',
            },
            LauncherItem {
                name: "3D Studio",
                badge: AppBadgeKind::Graphics,
                icon_image: None,
                initial: '3',
            },
            LauncherItem {
                name: "Web Browser",
                badge: AppBadgeKind::Browser,
                icon_image: None,
                initial: 'W',
            },
            LauncherItem {
                name: "Messages",
                badge: AppBadgeKind::Chat,
                icon_image: None,
                initial: 'M',
            },
        ];
        let query = TextInputState::new("", false);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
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
                        query: &query,
                        placeholder: "Search applications",
                        empty_message: "No applications found",
                        page: 0,
                        page_offset: 0.0,
                        hovered: Some(3),
                        pressed: None,
                        selected: Some(0),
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
            assert_eq!(layout.page_count, 1);
        }
    }
}
