use std::hash::{Hash, Hasher};

use astra_ui::{Appearance, Color, Face, FrameCache, Metrics, Rect, Theme, ThemeMode};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::element::{
            Kind,
            memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
        },
    },
    desktop::Window,
    output::Output,
    utils::{IsAlive, Logical, Point, Transform},
};

use crate::{dock_glass::OutputElement, rounded_window::RoundedWindowRenderer, state::Astra};

const MAX_VISIBLE_TILES: usize = 7;
const TILE_W: i32 = 128;
const TILE_H: i32 = 112;
const TILE_GAP: i32 = 10;
const CARD_PAD_X: i32 = 16;
const CARD_PAD_Y: i32 = 14;

#[derive(Clone, Debug)]
pub struct SwitcherEntry {
    pub window: Window,
    pub title: String,
    pub app_id: String,
    pub minimized: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SwitcherCacheKey {
    selected: usize,
    mode: ThemeMode,
    scale: i32,
    output_w: i32,
    signature: u64,
}

#[derive(Default)]
pub struct WindowSwitcher {
    pub active: bool,
    pub entries: Vec<SwitcherEntry>,
    pub selected: usize,
    frame_cache: Option<FrameCache>,
    cached: Option<(SwitcherCacheKey, MemoryRenderBuffer, i32, i32)>,
}

fn entry_initials(app_id: &str, title: &str) -> String {
    let source = if !app_id.trim().is_empty() {
        let seg = app_id.trim().rsplit('.').next().unwrap_or(app_id.trim());
        seg.strip_prefix("astra-").unwrap_or(seg)
    } else {
        title.trim()
    };
    let mut chars = source.chars().filter(|c| c.is_alphanumeric());
    let mut out = String::new();
    if let Some(first) = chars.next() {
        for ch in first.to_uppercase() {
            out.push(ch);
        }
    }
    if let Some(second) = chars.next() {
        for ch in second.to_uppercase() {
            out.push(ch);
        }
    }
    if out.is_empty() {
        "APP".to_owned()
    } else {
        out
    }
}

fn badge_color(key: &str, theme: &Theme) -> Color {
    let lower = key.to_ascii_lowercase();
    if lower.contains("terminal") {
        Color(48, 54, 66)
    } else if lower.contains("files") {
        Color(45, 132, 232)
    } else if lower.contains("settings") {
        Color(98, 106, 120)
    } else if lower.contains("installer") {
        Color(52, 168, 98)
    } else {
        theme.accent
    }
}

fn truncate_text(
    canvas: &astra_ui::Canvas,
    text: &str,
    face: Face,
    size: u16,
    max_w: i32,
) -> String {
    if canvas.measure_text(text, face, size) <= max_w {
        return text.to_owned();
    }
    let mut out = String::new();
    for ch in text.chars() {
        let mut candidate = out.clone();
        candidate.push(ch);
        candidate.push('…');
        if canvas.measure_text(&candidate, face, size) > max_w {
            break;
        }
        out.push(ch);
    }
    out.push('…');
    out
}

fn entries_signature(entries: &[SwitcherEntry]) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    entries.len().hash(&mut hasher);
    for entry in entries {
        entry.title.hash(&mut hasher);
        entry.app_id.hash(&mut hasher);
        entry.minimized.hash(&mut hasher);
    }
    hasher.finish()
}

fn visible_window_range(total: usize, selected: usize) -> std::ops::Range<usize> {
    if total <= MAX_VISIBLE_TILES {
        return 0..total;
    }
    let half = MAX_VISIBLE_TILES / 2;
    let start = selected
        .saturating_sub(half)
        .min(total.saturating_sub(MAX_VISIBLE_TILES));
    start..start + MAX_VISIBLE_TILES
}

pub fn card_logical_size(visible_count: usize) -> (i32, i32) {
    let count = visible_count.clamp(1, MAX_VISIBLE_TILES) as i32;
    let w = CARD_PAD_X * 2 + count * TILE_W + (count - 1) * TILE_GAP;
    let h = CARD_PAD_Y * 2 + TILE_H;
    (w, h)
}

fn render_switcher_pixels(
    entries: &[SwitcherEntry],
    selected: usize,
    appearance: Appearance,
    scale: i32,
    cache: &mut FrameCache,
) -> (Vec<u8>, i32, i32) {
    let range = visible_window_range(entries.len(), selected);
    let visible = &entries[range.clone()];
    let (w, h) = card_logical_size(visible.len());
    let scale = scale.clamp(1, 2);
    let pw = w * scale;
    let ph = h * scale;
    let mut pixels = vec![0u8; (pw as usize) * (ph as usize) * 4];
    let theme = Theme::for_mode(appearance.mode);
    let is_dark = appearance.mode == ThemeMode::Dark;

    cache.render_into(&mut pixels, w, h, scale, |canvas| {
        let card = Rect(0, 0, w, h);
        let card_bg = if is_dark {
            Color(30, 34, 42)
        } else {
            Color(246, 248, 252)
        };
        let card_alpha = if appearance.reduced_transparency {
            250
        } else {
            232
        };
        canvas.alpha_rounded(card, Metrics::RADIUS_DIALOG, card_bg, card_alpha);
        canvas.alpha_stroke_rounded(card, Metrics::RADIUS_DIALOG, 1, theme.border, 190);

        for (slot, entry) in visible.iter().enumerate() {
            let idx = range.start + slot;
            let is_sel = idx == selected;
            let tx = CARD_PAD_X + (slot as i32) * (TILE_W + TILE_GAP);
            let ty = CARD_PAD_Y;
            let tile = Rect(tx, ty, TILE_W, TILE_H);

            if is_sel {
                let sel_bg = if is_dark {
                    Color(54, 62, 78)
                } else {
                    Color(226, 235, 249)
                };
                canvas.alpha_rounded(tile, Metrics::RADIUS_CARD, sel_bg, 235);
                canvas.stroke_rounded(tile, Metrics::RADIUS_CARD, 2, theme.accent);
            } else {
                let idle_bg = if is_dark {
                    Color(42, 46, 56)
                } else {
                    Color(236, 239, 245)
                };
                canvas.alpha_rounded(tile, Metrics::RADIUS_CARD, idle_bg, 140);
            }

            let badge_size = 48;
            let bx = tx + (TILE_W - badge_size) / 2;
            let by = ty + 14;
            let badge_rect = Rect(bx, by, badge_size, badge_size);
            let badge_col = badge_color(
                if entry.app_id.is_empty() {
                    &entry.title
                } else {
                    &entry.app_id
                },
                &theme,
            );
            let badge_alpha = if entry.minimized { 155 } else { 245 };
            canvas.alpha_rounded(badge_rect, 13, badge_col, badge_alpha);
            let initials = entry_initials(&entry.app_id, &entry.title);
            canvas.text_centered(
                badge_rect,
                &initials,
                Face::InterfaceSemibold,
                16,
                Color(255, 255, 255),
            );

            let label_src = if entry.title.trim().is_empty() {
                if entry.app_id.trim().is_empty() {
                    "Window"
                } else {
                    entry.app_id.trim()
                }
            } else {
                entry.title.trim()
            };
            let label = truncate_text(canvas, label_src, Face::InterfaceMedium, 12, TILE_W - 16);
            let text_rect = Rect(tx + 8, ty + 70, TILE_W - 16, 22);
            let text_col = if entry.minimized && !is_sel {
                theme.secondary
            } else {
                theme.text
            };
            canvas.text_centered(text_rect, &label, Face::InterfaceMedium, 12, text_col);

            if entry.minimized {
                let dot = Rect(tx + TILE_W / 2 - 3, ty + TILE_H - 12, 6, 6);
                canvas.rounded(dot, 3, theme.secondary);
            }
        }
    });

    (pixels, w, h)
}

impl WindowSwitcher {
    pub fn start_or_step(&mut self, entries: Vec<SwitcherEntry>, reverse: bool) -> bool {
        if entries.is_empty() {
            self.cancel();
            return false;
        }
        if !self.active {
            let len = entries.len();
            self.entries = entries;
            self.selected = if len == 1 {
                0
            } else if reverse {
                len - 1
            } else {
                1
            };
            self.active = true;
            self.cached = None;
            return true;
        }
        self.step(reverse);
        true
    }

    pub fn step(&mut self, reverse: bool) {
        let len = self.entries.len();
        if len == 0 {
            self.cancel();
            return;
        }
        self.selected = if reverse {
            (self.selected + len - 1) % len
        } else {
            (self.selected + 1) % len
        };
    }

    pub fn cancel(&mut self) {
        self.active = false;
        self.entries.clear();
        self.selected = 0;
        self.cached = None;
    }

    pub fn take_selected(&mut self) -> Option<SwitcherEntry> {
        if !self.active {
            return None;
        }
        let chosen = self.entries.get(self.selected).cloned();
        self.cancel();
        chosen
    }

    pub fn prune_dead(&mut self) -> bool {
        if !self.active {
            return false;
        }
        let before = self.entries.len();
        self.entries.retain(|entry| entry.window.alive());
        if self.entries.is_empty() {
            self.cancel();
            return true;
        }
        if self.entries.len() != before {
            self.selected %= self.entries.len();
            self.cached = None;
            return true;
        }
        false
    }

    fn buffer_for(
        &mut self,
        appearance: Appearance,
        scale: i32,
        output_w: i32,
    ) -> Option<(MemoryRenderBuffer, i32, i32)> {
        if !self.active || self.entries.is_empty() {
            return None;
        }
        let key = SwitcherCacheKey {
            selected: self.selected,
            mode: appearance.mode,
            scale: scale.clamp(1, 2),
            output_w,
            signature: entries_signature(&self.entries),
        };
        if let Some((cached_key, buf, w, h)) = &self.cached
            && cached_key == &key
        {
            return Some((buf.clone(), *w, *h));
        }
        if self.frame_cache.is_none() {
            self.frame_cache = FrameCache::new().ok();
        }
        let cache = self.frame_cache.as_mut()?;
        let (pixels, w, h) =
            render_switcher_pixels(&self.entries, self.selected, appearance, key.scale, cache);
        let buffer = MemoryRenderBuffer::from_slice(
            &pixels,
            Fourcc::Argb8888,
            (w * key.scale, h * key.scale),
            key.scale,
            Transform::Normal,
            None,
        );
        self.cached = Some((key, buffer.clone(), w, h));
        Some((buffer, w, h))
    }
}

impl Astra {
    pub(crate) fn step_window_switcher(&mut self, reverse: bool) {
        if self.greeter_mode || self.lock_active {
            return;
        }
        if !self.switcher.active {
            let entries = self.collect_switcher_entries();
            if self.switcher.start_or_step(entries, reverse) {
                self.needs_redraw = true;
            }
        } else {
            self.switcher.step(reverse);
            self.needs_redraw = true;
        }
    }

    pub(crate) fn commit_window_switcher(&mut self, serial: smithay::utils::Serial) {
        let Some(entry) = self.switcher.take_selected() else {
            return;
        };
        self.needs_redraw = true;
        if !entry.window.alive() {
            return;
        }
        if entry.minimized {
            self.restore_minimized_window(&entry.window);
        }
        self.focus_window(&entry.window, serial);
        self.dock_changed();
    }

    pub(crate) fn cancel_window_switcher(&mut self) {
        if self.switcher.active {
            self.switcher.cancel();
            self.needs_redraw = true;
        }
    }

    pub fn insert_switcher_overlay<R>(
        &mut self,
        renderer: &mut R,
        output: &Output,
        elements: &mut Vec<OutputElement<R>>,
        insert_idx: usize,
    ) where
        R: RoundedWindowRenderer,
        R::TextureId: Clone + Send + 'static,
    {
        if self.lock_active || !self.switcher.active {
            return;
        }
        let Some(geo) = self.space.output_geometry(output) else {
            return;
        };
        let appearance = self.decorations.appearance();
        let scale = output.current_scale().integer_scale().clamp(1, 2);
        let output_scale = output.current_scale().fractional_scale();
        let Some((buffer, w, h)) = self.switcher.buffer_for(appearance, scale, geo.size.w) else {
            return;
        };
        let x = geo.loc.x + (geo.size.w - w) / 2;
        let y = geo.loc.y + (geo.size.h - h) / 2;
        let phys_loc = Point::<i32, Logical>::from((x, y)).to_physical_precise_round(output_scale);
        if let Ok(elem) = MemoryRenderBufferRenderElement::from_buffer(
            renderer,
            phys_loc,
            &buffer,
            None,
            None,
            None,
            Kind::Unspecified,
        ) {
            let idx = insert_idx.min(elements.len());
            elements.insert(idx, OutputElement::Memory(elem));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switcher_range_and_card_dimensions_stay_bounded() {
        assert_eq!(visible_window_range(3, 1), 0..3);
        assert_eq!(visible_window_range(10, 0), 0..7);
        assert_eq!(visible_window_range(10, 5), 2..9);
        assert_eq!(visible_window_range(10, 9), 3..10);

        let (w, h) = card_logical_size(4);
        assert!(w > TILE_W * 4);
        assert_eq!(h, CARD_PAD_Y * 2 + TILE_H);
        assert_eq!(entry_initials("org.astraos.Terminal", ""), "TE");
        assert_eq!(entry_initials("", "Firefox"), "FI");
    }

    #[test]
    fn switcher_renders_rgba_buffer_for_light_and_dark_themes() {
        let mut cache = FrameCache::new().unwrap();
        let mut appearance = Appearance::default();
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            appearance.mode = mode;
            let (pixels, w, h) = render_switcher_pixels(&[], 0, appearance, 1, &mut cache);
            assert!(w > 0 && h > 0);
            assert_eq!(pixels.len(), (w as usize) * (h as usize) * 4);
        }
    }
}
