use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    process::{Command, ExitCode, Stdio},
    time::{Duration, Instant},
};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, Anchor, App, AppIconImage, Appearance, Canvas, ControlState, CursorShape,
    Event, KeyboardInteractivity, Keysym, Layer, LayerOptions, MenuItem, MenuPlacement, MenuState,
    Pointer, Rect, SCREENSHOT_THUMBNAIL_RADIUS, SCREENSHOT_TOOLBAR_RADIUS, ScreenshotHandle,
    ScreenshotMode, ScreenshotThumbnailHits, ScreenshotThumbnailSpec, ScreenshotToolbarHits,
    ScreenshotToolbarSpec, Theme, WidgetId, channel, draw_dock_menu_with_glass,
    draw_screenshot_countdown, draw_screenshot_full_highlight, draw_screenshot_selection,
    draw_screenshot_thumbnail, draw_screenshot_toolbar, draw_screenshot_window_highlight,
    load_png_image, render_offscreen, run_layer, screenshot_handle_at,
};

use crate::{
    centers::{OverlayGlass, overlay_options},
    sys::{query_ctl, query_ctl_timeout, spawn_app},
};

const SCREENSHOT_NS: &str = "astra-screenshot";
const PREVIEW_NS: &str = "astra-screenshot-preview";
const PREVIEW_W: i32 = 236;
const PREVIEW_H: i32 = 168;
const PREVIEW_CARD_W: i32 = 220;
const PREVIEW_CARD_H: i32 = 152;
const PREVIEW_AUTO_DISMISS_SECS: f32 = 5.0;

const OPT_SAVE_PICTURES: u32 = 1;
const OPT_SAVE_DESKTOP: u32 = 2;
const OPT_TIMER_NONE: u32 = 3;
const OPT_TIMER_5S: u32 = 4;
const OPT_TIMER_10S: u32 = 5;
const OPT_COPY_CLIPBOARD: u32 = 6;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum SaveLocation {
    #[default]
    Pictures,
    Desktop,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum TimerDelay {
    #[default]
    None,
    Five,
    Ten,
}

impl TimerDelay {
    fn seconds(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Five => 5,
            Self::Ten => 10,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WindowEntry {
    rect: Rect,
    title: String,
}

fn parse_window_list(raw: &str) -> Vec<WindowEntry> {
    raw.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(5, ' ');
            let x = parts.next()?.parse::<i32>().ok()?;
            let y = parts.next()?.parse::<i32>().ok()?;
            let w = parts.next()?.parse::<i32>().ok()?;
            let h = parts.next()?.parse::<i32>().ok()?;
            if w <= 0 || h <= 0 {
                return None;
            }
            let title = parts.next().unwrap_or("").trim().to_owned();
            Some(WindowEntry {
                rect: Rect(x, y, w, h),
                title,
            })
        })
        .collect()
}

fn screenshot_output_path(location: SaveLocation) -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let dir = match location {
        SaveLocation::Pictures => home.join("Pictures").join("Screenshots"),
        SaveLocation::Desktop => home.join("Desktop"),
    };
    let stamp = Command::new("date")
        .arg("+%Y-%m-%d_%H-%M-%S")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "capture".to_owned());
    dir.join(format!("Screenshot_{stamp}.png"))
}

fn copy_png_to_clipboard(path: &Path) {
    let Ok(bytes) = fs::read(path) else {
        return;
    };
    if let Ok(mut child) = Command::new("wl-copy")
        .args(["--type", "image/png"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(&bytes);
        }
        std::thread::spawn(move || {
            let _ = child.wait();
        });
    }
}

fn request_capture(rect: Option<Rect>, path: &Path) -> bool {
    let cmd = match rect {
        Some(Rect(x, y, w, h)) => {
            format!(
                "capture-frame {} {} {} {}\t{}",
                x.max(0),
                y.max(0),
                w.max(1),
                h.max(1),
                path.display()
            )
        }
        None => format!("capture-frame full\t{}", path.display()),
    };
    query_ctl_timeout(&cmd, Duration::from_secs(3))
        .is_some_and(|reply| reply.trim().starts_with("ok"))
}

fn finalize_capture(rect: Option<Rect>, location: SaveLocation, copy_clip: bool) -> bool {
    let path = screenshot_output_path(location);
    if !request_capture(rect, &path) {
        return false;
    }
    if copy_clip {
        copy_png_to_clipboard(&path);
    }
    if let Some(path_str) = path.to_str() {
        spawn_app("astra-shell", &["--screenshot-preview", path_str]);
    }
    true
}

#[derive(Clone, Copy)]
enum DragState {
    NewSelection {
        start_x: i32,
        start_y: i32,
    },
    Handle {
        handle: ScreenshotHandle,
        start_x: i32,
        start_y: i32,
        orig: Rect,
    },
}

struct ScreenshotOverlay {
    size: (i32, i32),
    appearance: Appearance,
    messages: Messages,
    mode: ScreenshotMode,
    selection: Rect,
    selection_initialized: bool,
    windows: Vec<WindowEntry>,
    pointer: Option<(i32, i32)>,
    pressed_btn: Option<u8>,
    drag: Option<DragState>,
    options_menu: MenuState,
    options_rows: Cell<Vec<Rect>>,
    options_bounds: Cell<Rect>,
    save_location: SaveLocation,
    timer_delay: TimerDelay,
    copy_clipboard: bool,
    countdown: Option<(Instant, u32, Option<Rect>)>,
    hits: Cell<ScreenshotToolbarHits>,
    glass: OverlayGlass,
    live: bool,
}

impl ScreenshotOverlay {
    fn new(appearance: Appearance, locale: &str, mode: ScreenshotMode, live: bool) -> Self {
        let windows = if live {
            query_ctl("list-windows")
                .map(|raw| parse_window_list(&raw))
                .unwrap_or_default()
        } else {
            vec![WindowEntry {
                rect: Rect(180, 110, 620, 420),
                title: "Astra Terminal".to_owned(),
            }]
        };
        Self {
            size: (1280, 800),
            appearance,
            messages: Messages::new(locale),
            mode,
            selection: Rect(280, 150, 720, 440),
            selection_initialized: false,
            windows,
            pointer: None,
            pressed_btn: None,
            drag: None,
            options_menu: MenuState::default(),
            options_rows: Cell::new(Vec::new()),
            options_bounds: Cell::new(Rect::default()),
            save_location: SaveLocation::Pictures,
            timer_delay: TimerDelay::None,
            copy_clipboard: true,
            countdown: None,
            hits: Cell::new(ScreenshotToolbarHits::default()),
            glass: OverlayGlass::new(SCREENSHOT_NS, live),
            live,
        }
    }

    fn ensure_default_selection(&mut self) {
        if self.selection_initialized {
            return;
        }
        self.selection_initialized = true;
        let (w, h) = self.size;
        let sw = (w / 2).clamp(240, (w - 80).max(120));
        let sh = (h / 2).clamp(180, (h - 220).max(120));
        self.selection = Rect((w - sw) / 2, ((h - sh) / 2 - 28).max(40), sw, sh);
    }

    fn hovered_window(&self) -> Option<&WindowEntry> {
        let (x, y) = self.pointer?;
        if self.hits.get().bounds.contains(x, y)
            || (self.options_menu.open && self.options_bounds.get().contains(x, y))
        {
            return None;
        }
        self.windows.iter().find(|w| w.rect.contains(x, y))
    }

    fn build_options_items(&self) -> Vec<MenuItem> {
        let item = |id, key, checked, separator_before| MenuItem {
            id,
            label: self.messages.get(key),
            shortcut: None,
            icon: None,
            checked,
            disabled: false,
            separator_before,
        };
        vec![
            item(
                OPT_SAVE_PICTURES,
                "shell-screenshot-save-pictures",
                self.save_location == SaveLocation::Pictures,
                false,
            ),
            item(
                OPT_SAVE_DESKTOP,
                "shell-screenshot-save-desktop",
                self.save_location == SaveLocation::Desktop,
                false,
            ),
            item(
                OPT_TIMER_NONE,
                "shell-screenshot-timer-none",
                self.timer_delay == TimerDelay::None,
                true,
            ),
            item(
                OPT_TIMER_5S,
                "shell-screenshot-timer-5s",
                self.timer_delay == TimerDelay::Five,
                false,
            ),
            item(
                OPT_TIMER_10S,
                "shell-screenshot-timer-10s",
                self.timer_delay == TimerDelay::Ten,
                false,
            ),
            item(
                OPT_COPY_CLIPBOARD,
                "shell-screenshot-copy-clipboard",
                self.copy_clipboard,
                true,
            ),
        ]
    }

    fn toggle_options(&mut self) {
        if self.options_menu.open {
            self.options_menu.close();
        } else {
            let anchor = self.hits.get().options;
            let items = self.build_options_items();
            self.options_menu.open_context_at(
                anchor,
                items,
                MenuPlacement::Above,
                self.appearance.reduced_motion,
            );
        }
    }

    fn apply_option(&mut self, id: u32) {
        match id {
            OPT_SAVE_PICTURES => self.save_location = SaveLocation::Pictures,
            OPT_SAVE_DESKTOP => self.save_location = SaveLocation::Desktop,
            OPT_TIMER_NONE => self.timer_delay = TimerDelay::None,
            OPT_TIMER_5S => self.timer_delay = TimerDelay::Five,
            OPT_TIMER_10S => self.timer_delay = TimerDelay::Ten,
            OPT_COPY_CLIPBOARD => self.copy_clipboard = !self.copy_clipboard,
            _ => {}
        }
        self.options_menu.close();
    }

    fn capture_rect_for_current_mode(&self) -> Option<Rect> {
        match self.mode {
            ScreenshotMode::Full => None,
            ScreenshotMode::Window => self.hovered_window().map(|w| w.rect),
            ScreenshotMode::Selection => {
                (self.selection.2 > 4 && self.selection.3 > 4).then_some(self.selection)
            }
        }
    }

    fn trigger_capture(&mut self, explicit_rect: Option<Option<Rect>>) -> Action {
        self.options_menu.close();
        let target = explicit_rect.unwrap_or_else(|| self.capture_rect_for_current_mode());
        let secs = self.timer_delay.seconds();
        if secs > 0 && self.live {
            self.countdown = Some((Instant::now(), secs, target));
            return Action::Animate;
        }
        self.glass.clear();
        if self.live {
            let _ = finalize_capture(target, self.save_location, self.copy_clipboard);
        }
        Action::Close
    }

    fn toolbar_btn_at(&self, x: i32, y: i32) -> Option<u8> {
        let h = self.hits.get();
        if h.close.contains(x, y) {
            Some(0)
        } else if h.full.contains(x, y) {
            Some(1)
        } else if h.window.contains(x, y) {
            Some(2)
        } else if h.selection.contains(x, y) {
            Some(3)
        } else if h.options.contains(x, y) {
            Some(4)
        } else if h.capture.contains(x, y) {
            Some(5)
        } else {
            None
        }
    }

    fn update_drag(&mut self, x: i32, y: i32) {
        let Some(drag) = self.drag else {
            return;
        };
        let (vw, vh) = self.size;
        let x = x.clamp(0, vw);
        let y = y.clamp(0, vh);
        match drag {
            DragState::NewSelection { start_x, start_y } => {
                let x0 = start_x.min(x);
                let y0 = start_y.min(y);
                let w = (start_x - x).abs().max(1);
                let h = (start_y - y).abs().max(1);
                self.selection = Rect(x0, y0, w, h);
            }
            DragState::Handle {
                handle,
                start_x,
                start_y,
                orig,
            } => {
                let dx = x - start_x;
                let dy = y - start_y;
                let min_s = 24;
                let mut left = orig.0;
                let mut top = orig.1;
                let mut right = orig.0 + orig.2;
                let mut bottom = orig.1 + orig.3;
                match handle {
                    ScreenshotHandle::Move => {
                        let nx = (orig.0 + dx).clamp(0, (vw - orig.2).max(0));
                        let ny = (orig.1 + dy).clamp(0, (vh - orig.3).max(0));
                        self.selection = Rect(nx, ny, orig.2, orig.3);
                        return;
                    }
                    ScreenshotHandle::TopLeft => {
                        left = (orig.0 + dx).clamp(0, right - min_s);
                        top = (orig.1 + dy).clamp(0, bottom - min_s);
                    }
                    ScreenshotHandle::Top => {
                        top = (orig.1 + dy).clamp(0, bottom - min_s);
                    }
                    ScreenshotHandle::TopRight => {
                        right = (orig.0 + orig.2 + dx).clamp(left + min_s, vw);
                        top = (orig.1 + dy).clamp(0, bottom - min_s);
                    }
                    ScreenshotHandle::Right => {
                        right = (orig.0 + orig.2 + dx).clamp(left + min_s, vw);
                    }
                    ScreenshotHandle::BottomRight => {
                        right = (orig.0 + orig.2 + dx).clamp(left + min_s, vw);
                        bottom = (orig.1 + orig.3 + dy).clamp(top + min_s, vh);
                    }
                    ScreenshotHandle::Bottom => {
                        bottom = (orig.1 + orig.3 + dy).clamp(top + min_s, vh);
                    }
                    ScreenshotHandle::BottomLeft => {
                        left = (orig.0 + dx).clamp(0, right - min_s);
                        bottom = (orig.1 + orig.3 + dy).clamp(top + min_s, vh);
                    }
                    ScreenshotHandle::Left => {
                        left = (orig.0 + dx).clamp(0, right - min_s);
                    }
                }
                self.selection = Rect(
                    left,
                    top,
                    (right - left).max(min_s),
                    (bottom - top).max(min_s),
                );
            }
        }
    }
}

impl App for ScreenshotOverlay {
    type Message = ();

    fn cursor(&self) -> CursorShape {
        if self.countdown.is_some() {
            return CursorShape::Wait;
        }
        let Some((x, y)) = self.pointer else {
            return CursorShape::Crosshair;
        };
        if self.options_menu.open && self.options_bounds.get().contains(x, y) {
            return CursorShape::Pointer;
        }
        if self.hits.get().bounds.contains(x, y) {
            return if self.toolbar_btn_at(x, y).is_some() {
                CursorShape::Pointer
            } else {
                CursorShape::Default
            };
        }
        match self.mode {
            ScreenshotMode::Selection => match screenshot_handle_at(self.selection, x, y) {
                Some(ScreenshotHandle::TopLeft | ScreenshotHandle::BottomRight) => {
                    CursorShape::NwseResize
                }
                Some(ScreenshotHandle::TopRight | ScreenshotHandle::BottomLeft) => {
                    CursorShape::NeswResize
                }
                Some(ScreenshotHandle::Top | ScreenshotHandle::Bottom) => CursorShape::NsResize,
                Some(ScreenshotHandle::Left | ScreenshotHandle::Right) => CursorShape::EwResize,
                Some(ScreenshotHandle::Move) => CursorShape::Move,
                None => CursorShape::Crosshair,
            },
            ScreenshotMode::Window => CursorShape::Pointer,
            ScreenshotMode::Full => CursorShape::Crosshair,
        }
    }

    fn event(&mut self, event: Event<()>) -> Action {
        match event {
            Event::Resize(w, h) => {
                self.size = (w, h);
                self.ensure_default_selection();
                Action::Redraw
            }
            Event::AppearanceChanged(a) => {
                self.appearance = a;
                Action::Redraw
            }
            Event::Tick(_) => {
                if let Some((start, total, target)) = self.countdown {
                    let elapsed = start.elapsed().as_secs() as u32;
                    if elapsed >= total {
                        self.countdown = None;
                        self.glass.clear();
                        if self.live {
                            let _ =
                                finalize_capture(target, self.save_location, self.copy_clipboard);
                        }
                        return Action::Close;
                    }
                    return Action::Animate;
                }
                Action::Ignore
            }
            Event::Key(key, _) => match key.keysym {
                Keysym::Escape => {
                    if self.countdown.take().is_some() {
                        Action::Redraw
                    } else if self.options_menu.open {
                        self.options_menu.close();
                        Action::Redraw
                    } else {
                        self.glass.clear();
                        Action::Close
                    }
                }
                Keysym::Return | Keysym::KP_Enter => self.trigger_capture(None),
                Keysym::space => {
                    self.mode = match self.mode {
                        ScreenshotMode::Window => ScreenshotMode::Selection,
                        _ => ScreenshotMode::Window,
                    };
                    self.options_menu.close();
                    Action::Redraw
                }
                Keysym::_1 => {
                    self.mode = ScreenshotMode::Full;
                    Action::Redraw
                }
                Keysym::_2 => {
                    self.mode = ScreenshotMode::Window;
                    Action::Redraw
                }
                Keysym::_3 => {
                    self.mode = ScreenshotMode::Selection;
                    Action::Redraw
                }
                _ => Action::Ignore,
            },
            Event::Pointer(Pointer::Move, x, y) => {
                self.pointer = Some((x, y));
                if self.drag.is_some() {
                    self.update_drag(x, y);
                    return Action::Redraw;
                }
                if self.options_menu.open {
                    let rows = self.options_rows.take();
                    let hit = rows.iter().position(|r| r.contains(x, y));
                    self.options_rows.set(rows);
                    self.options_menu
                        .set_highlighted(hit, self.appearance.reduced_motion);
                }
                Action::Redraw
            }
            Event::Pointer(Pointer::Leave, _, _) => {
                self.pointer = None;
                Action::Redraw
            }
            Event::Pointer(Pointer::Press, x, y) => {
                self.pointer = Some((x, y));
                if self.countdown.is_some() {
                    return Action::Ignore;
                }
                if self.options_menu.open {
                    let rows = self.options_rows.take();
                    let hit = rows.iter().position(|r| r.contains(x, y));
                    self.options_rows.set(rows);
                    if let Some(idx) = hit
                        && let Some(item) = self.options_menu.items.get(idx)
                    {
                        let id = item.id;
                        self.apply_option(id);
                        return Action::Redraw;
                    }
                    if !self.hits.get().options.contains(x, y) {
                        self.options_menu.close();
                        return Action::Redraw;
                    }
                }
                if self.hits.get().bounds.contains(x, y) {
                    self.pressed_btn = self.toolbar_btn_at(x, y);
                    return Action::Redraw;
                }
                match self.mode {
                    ScreenshotMode::Full => self.trigger_capture(Some(None)),
                    ScreenshotMode::Window => {
                        let win_rect = self.hovered_window().map(|w| w.rect);
                        self.trigger_capture(Some(win_rect))
                    }
                    ScreenshotMode::Selection => {
                        if let Some(handle) = screenshot_handle_at(self.selection, x, y) {
                            self.drag = Some(DragState::Handle {
                                handle,
                                start_x: x,
                                start_y: y,
                                orig: self.selection,
                            });
                        } else {
                            self.selection = Rect(x, y, 1, 1);
                            self.drag = Some(DragState::NewSelection {
                                start_x: x,
                                start_y: y,
                            });
                        }
                        Action::Redraw
                    }
                }
            }
            Event::Pointer(Pointer::Release, x, y) => {
                self.pointer = Some((x, y));
                if self.drag.take().is_some() {
                    return Action::Redraw;
                }
                if let Some(btn) = self.pressed_btn.take()
                    && self.toolbar_btn_at(x, y) == Some(btn)
                {
                    match btn {
                        0 => {
                            self.glass.clear();
                            return Action::Close;
                        }
                        1 => {
                            self.mode = ScreenshotMode::Full;
                            self.options_menu.close();
                        }
                        2 => {
                            self.mode = ScreenshotMode::Window;
                            self.options_menu.close();
                        }
                        3 => {
                            self.mode = ScreenshotMode::Selection;
                            self.options_menu.close();
                        }
                        4 => self.toggle_options(),
                        5 => return self.trigger_capture(None),
                        _ => {}
                    }
                }
                Action::Redraw
            }
            _ => Action::Ignore,
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let viewport = Rect(0, 0, self.size.0, self.size.1);
        let theme = Theme::for_mode(self.appearance.mode);
        let appearance = self.glass.material(self.appearance);
        let compositor_glass = self.glass.supports_blur() && !appearance.reduced_transparency;
        let mut a11y = A11yTree::default();

        if let Some((start, total, _)) = self.countdown {
            let left = total
                .saturating_sub(start.elapsed().as_secs() as u32)
                .max(1);
            draw_screenshot_countdown(canvas, viewport, left, theme, appearance);
            self.glass.clear();
            return;
        }

        match self.mode {
            ScreenshotMode::Selection => {
                draw_screenshot_selection(canvas, viewport, self.selection, theme, appearance);
            }
            ScreenshotMode::Window => {
                let hovered = self.hovered_window();
                draw_screenshot_window_highlight(
                    canvas,
                    viewport,
                    hovered.map(|w| w.rect),
                    hovered.map_or("", |w| w.title.as_str()),
                    theme,
                    appearance,
                );
            }
            ScreenshotMode::Full => {
                draw_screenshot_full_highlight(canvas, viewport);
            }
        }

        let prev_hits = self.hits.get();
        let btn_state = |rect: Rect, idx: u8| {
            let hovered = self.pointer.is_some_and(|(px, py)| rect.contains(px, py));
            ControlState {
                hovered,
                pressed: hovered && self.pressed_btn == Some(idx),
                ..ControlState::default()
            }
        };
        let hits = draw_screenshot_toolbar(
            canvas,
            &mut a11y,
            viewport,
            &ScreenshotToolbarSpec {
                mode: self.mode,
                close_label: &self.messages.get("shell-screenshot-close"),
                full_label: &self.messages.get("shell-screenshot-full"),
                window_label: &self.messages.get("shell-screenshot-window"),
                selection_label: &self.messages.get("shell-screenshot-selection"),
                options_label: &self.messages.get("shell-screenshot-options"),
                capture_label: &self.messages.get("shell-screenshot-capture"),
                options_open: self.options_menu.open,
                compositor_glass,
                close_state: btn_state(prev_hits.close, 0),
                full_state: btn_state(prev_hits.full, 1),
                window_state: btn_state(prev_hits.window, 2),
                selection_state: btn_state(prev_hits.selection, 3),
                options_state: btn_state(prev_hits.options, 4),
                capture_state: btn_state(prev_hits.capture, 5),
            },
            theme,
            appearance,
        );
        self.hits.set(hits);

        let mut masks = vec![(hits.bounds, SCREENSHOT_TOOLBAR_RADIUS)];
        if self.options_menu.open
            && let Some(layout) = draw_dock_menu_with_glass(
                canvas,
                &mut a11y,
                WidgetId(550),
                &self.options_menu,
                theme,
                appearance,
                compositor_glass,
            )
        {
            masks.push((layout.bounds, layout.radius));
            self.options_bounds.set(layout.bounds);
            self.options_rows.set(layout.rows);
        } else {
            self.options_bounds.set(Rect::default());
            self.options_rows.set(Vec::new());
        }

        self.glass.sync_glass_cards(&masks, appearance);
    }
}

struct ScreenshotPreview {
    path: PathBuf,
    image: Option<AppIconImage>,
    appearance: Appearance,
    messages: Messages,
    pointer: Option<(i32, i32)>,
    pressed: Option<u8>,
    elapsed: f32,
    hits: Cell<ScreenshotThumbnailHits>,
    glass: OverlayGlass,
    live: bool,
}

impl ScreenshotPreview {
    fn new(path: PathBuf, appearance: Appearance, locale: &str, live: bool) -> Self {
        let image = load_png_image(&path);
        Self {
            path,
            image,
            appearance,
            messages: Messages::new(locale),
            pointer: None,
            pressed: None,
            elapsed: 0.0,
            hits: Cell::new(ScreenshotThumbnailHits::default()),
            glass: OverlayGlass::new(PREVIEW_NS, live),
            live,
        }
    }

    fn btn_at(&self, x: i32, y: i32) -> Option<u8> {
        let h = self.hits.get();
        if h.close.contains(x, y) {
            Some(0)
        } else if h.open.contains(x, y) {
            Some(1)
        } else if h.copy.contains(x, y) {
            Some(2)
        } else if h.delete.contains(x, y) {
            Some(3)
        } else {
            None
        }
    }
}

enum PreviewMsg {
    Tick,
}

impl App for ScreenshotPreview {
    type Message = PreviewMsg;

    fn input_region(&self) -> Option<Rect> {
        Some(Rect(0, 0, PREVIEW_W, PREVIEW_H))
    }

    fn cursor(&self) -> CursorShape {
        if self
            .pointer
            .is_some_and(|(x, y)| self.btn_at(x, y).is_some())
        {
            CursorShape::Pointer
        } else {
            CursorShape::Default
        }
    }

    fn event(&mut self, event: Event<PreviewMsg>) -> Action {
        match event {
            Event::Message(PreviewMsg::Tick) => {
                if !self.live {
                    return Action::Ignore;
                }
                if self.pointer.is_none() {
                    self.elapsed += 0.25;
                    if self.elapsed >= PREVIEW_AUTO_DISMISS_SECS {
                        self.glass.clear();
                        return Action::Close;
                    }
                }
                Action::Ignore
            }
            Event::AppearanceChanged(a) => {
                self.appearance = a;
                Action::Redraw
            }
            Event::Pointer(Pointer::Move, x, y) => {
                self.pointer = Some((x, y));
                Action::Redraw
            }
            Event::Pointer(Pointer::Leave, _, _) => {
                self.pointer = None;
                Action::Animate
            }
            Event::Pointer(Pointer::Press, x, y) => {
                self.pointer = Some((x, y));
                self.pressed = self.btn_at(x, y);
                Action::Redraw
            }
            Event::Pointer(Pointer::Release, x, y) => {
                self.pointer = Some((x, y));
                if let Some(btn) = self.pressed.take()
                    && self.btn_at(x, y) == Some(btn)
                {
                    match btn {
                        0 => {
                            self.glass.clear();
                            return Action::Close;
                        }
                        1 => {
                            if let Some(parent) = self.path.parent().and_then(|p| p.to_str()) {
                                spawn_app("astra-files", &[parent]);
                            }
                            self.glass.clear();
                            return Action::Close;
                        }
                        2 => {
                            copy_png_to_clipboard(&self.path);
                            let path_str = self.path.to_string_lossy().into_owned();
                            return Action::Copy(path_str);
                        }
                        3 => {
                            let _ = fs::remove_file(&self.path);
                            self.glass.clear();
                            return Action::Close;
                        }
                        _ => {}
                    }
                }
                Action::Redraw
            }
            Event::Tick(dt) => {
                if !self.live {
                    return Action::Ignore;
                }
                if self.pointer.is_none() {
                    self.elapsed += dt.clamp(0.0, 0.1);
                    if self.elapsed >= PREVIEW_AUTO_DISMISS_SECS {
                        self.glass.clear();
                        return Action::Close;
                    }
                }
                Action::Animate
            }
            _ => Action::Ignore,
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let theme = Theme::for_mode(self.appearance.mode);
        let appearance = self.glass.material(self.appearance);
        let compositor_glass = self.glass.supports_blur() && !appearance.reduced_transparency;
        let card = Rect(10, 10, PREVIEW_CARD_W, PREVIEW_CARD_H);
        let hovered = self.pointer.is_some();
        let prev = self.hits.get();
        let btn_state = |rect: Rect, idx: u8| {
            let h = self.pointer.is_some_and(|(px, py)| rect.contains(px, py));
            ControlState {
                hovered: h,
                pressed: h && self.pressed == Some(idx),
                ..ControlState::default()
            }
        };
        let mut a11y = A11yTree::default();
        let hits = draw_screenshot_thumbnail(
            canvas,
            &mut a11y,
            card,
            &ScreenshotThumbnailSpec {
                image: self.image.as_ref(),
                title: &self.messages.get("shell-screenshot-saved"),
                copy_label: &self.messages.get("shell-screenshot-copy"),
                open_label: &self.messages.get("shell-screenshot-open"),
                delete_label: &self.messages.get("shell-screenshot-delete"),
                close_label: &self.messages.get("shell-screenshot-close"),
                hovered,
                compositor_glass,
                close_state: btn_state(prev.close, 0),
                open_state: btn_state(prev.open, 1),
                copy_state: btn_state(prev.copy, 2),
                delete_state: btn_state(prev.delete, 3),
            },
            theme,
            appearance,
        );
        self.hits.set(hits);
        self.glass
            .sync_glass_cards(&[(card, SCREENSHOT_THUMBNAIL_RADIUS)], appearance);
    }
}

pub fn run_screenshot(
    mode_arg: Option<&str>,
    appearance: Appearance,
    locale: &str,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    if mode_arg == Some("full-now") && snapshot.is_none() {
        let ok = finalize_capture(None, SaveLocation::Pictures, true);
        return if ok {
            ExitCode::SUCCESS
        } else {
            ExitCode::FAILURE
        };
    }
    let open_options = mode_arg == Some("options");
    let mode = match mode_arg {
        Some("full") => ScreenshotMode::Full,
        Some("window") => ScreenshotMode::Window,
        _ => ScreenshotMode::Selection,
    };
    let live = snapshot.is_none();
    let mut app = ScreenshotOverlay::new(appearance, locale, mode, live);
    if let Some(path) = snapshot {
        app.ensure_default_selection();
        if open_options {
            let _ = render_offscreen(app.size.0, app.size.1, 1, |c| app.draw(c));
            let anchor = app.hits.get().options;
            let items = app.build_options_items();
            app.options_menu
                .open_context_at(anchor, items, MenuPlacement::Above, true);
        }
        let result = render_offscreen(app.size.0, app.size.1, 1, |c| {
            super::draw_astra_wallpaper(c, app.size.0, app.size.1);
            app.draw(c);
        })
        .and_then(|surface| surface.save_png(&path));
        if let Err(err) = result {
            eprintln!("astra-shell screenshot snapshot: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }
    let (_tx, rx) = channel::channel();
    if let Err(err) = run_layer(overlay_options(SCREENSHOT_NS), app, rx) {
        eprintln!("astra-shell screenshot: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

pub fn run_screenshot_preview(
    path: PathBuf,
    appearance: Appearance,
    locale: &str,
    snapshot: Option<PathBuf>,
) -> ExitCode {
    let live = snapshot.is_none();
    let mut app = ScreenshotPreview::new(path, appearance, locale, live);
    if let Some(snap_path) = snapshot {
        app.pointer = Some((40, 40));
        let result = render_offscreen(PREVIEW_W, PREVIEW_H, 1, |c| {
            super::draw_astra_wallpaper(c, PREVIEW_W, PREVIEW_H);
            app.draw(c);
        })
        .and_then(|surface| surface.save_png(&snap_path));
        if let Err(err) = result {
            eprintln!("astra-shell screenshot preview snapshot: {err}");
            return ExitCode::FAILURE;
        }
        return ExitCode::SUCCESS;
    }
    let (tx, rx) = channel::channel();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_millis(250));
            if tx.send(PreviewMsg::Tick).is_err() {
                break;
            }
        }
    });
    let options = LayerOptions {
        namespace: PREVIEW_NS,
        layer: Layer::Top,
        anchor: Anchor::BOTTOM | Anchor::RIGHT,
        size: (PREVIEW_W as u32, PREVIEW_H as u32),
        exclusive_zone: -1,
        margin: (0, 18, 96, 0),
        keyboard: KeyboardInteractivity::None,
        transparent: true,
    };
    if let Err(err) = run_layer(options, app, rx) {
        eprintln!("astra-shell screenshot preview: {err}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_window_list_and_renders_screenshot_modes_cleanly() {
        let parsed = parse_window_list("120 80 800 500 Terminal\n0 0 0 10 Invalid\n");
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].rect, Rect(120, 80, 800, 500));
        assert_eq!(parsed[0].title, "Terminal");

        for mode in [
            ScreenshotMode::Full,
            ScreenshotMode::Window,
            ScreenshotMode::Selection,
        ] {
            let mut app = ScreenshotOverlay::new(Appearance::default(), "ru", mode, false);
            app.ensure_default_selection();
            app.pointer = Some((300, 260));
            let surface = render_offscreen(1280, 800, 1, |c| app.draw(c)).unwrap();
            assert_eq!(surface.width, 1280);
        }
    }

    #[test]
    fn dragging_selection_handle_resizes_and_clamps_bounds() {
        let mut app = ScreenshotOverlay::new(
            Appearance::default(),
            "en",
            ScreenshotMode::Selection,
            false,
        );
        app.ensure_default_selection();
        let orig = app.selection;
        app.drag = Some(DragState::Handle {
            handle: ScreenshotHandle::BottomRight,
            start_x: orig.0 + orig.2,
            start_y: orig.1 + orig.3,
            orig,
        });
        app.update_drag(orig.0 + orig.2 + 80, orig.1 + orig.3 + 40);
        assert_eq!(app.selection.2, orig.2 + 80);
        assert_eq!(app.selection.3, orig.3 + 40);
    }
}
