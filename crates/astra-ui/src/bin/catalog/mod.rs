mod entries;
mod source;
mod specimens;

use std::{cell::RefCell, error::Error, path::Path, process::Command, sync::mpsc, thread};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, Action, App, Appearance, ButtonSpec, ButtonVariant, Canvas, ControlSize,
    ControlState, Event, Face, FocusManager, Keysym, MenuItem, MenuState, Metrics,
    OffscreenSurface, Pointer, Rect, SidebarGroup, SidebarItem, SidebarSpec, SidebarStyle, Theme,
    ThemeMode, UiIcon, WidgetId, WindowControlsSpec, WindowOptions, WindowSidebar, channel,
    draw_button, draw_menu, draw_sidebar, draw_window_controls, render_offscreen, run,
};

use entries::{CATEGORIES, Selection};

const SIDEBAR_WIDTH: i32 = 228;
const HEADER_HEIGHT: i32 = 52;
const CONTENT_X: i32 = SIDEBAR_WIDTH + 18;
const LANGUAGES: &[(&str, &str)] = &[("en", "English"), ("uk", "Українська"), ("ru", "Русский")];

#[derive(Clone, Copy, PartialEq, Eq)]
struct Request {
    selection: Selection,
    theme: ThemeMode,
    locale: &'static str,
}

type PreviewResult = Result<OffscreenSurface, String>;
type Update = (Request, PreviewResult);

pub fn list() {
    let messages = Messages::new("en");
    for category in CATEGORIES {
        for entry in category.entries {
            println!("{}\t{}", entry.id, entry.title(&messages));
        }
    }
}

fn request(id: Option<&str>, theme: ThemeMode, locale: &str) -> Result<Request, String> {
    let selection = id.map_or(Ok(Selection::default()), |id| {
        Selection::find(id).ok_or_else(|| format!("unknown catalog entry {id} (see --list)"))
    })?;
    let locale = match locale.split(['_', '-', '.']).next() {
        Some("uk") => "uk",
        Some("ru") => "ru",
        _ => "en",
    };
    Ok(Request {
        selection,
        theme,
        locale,
    })
}

pub fn snapshot(
    path: &Path,
    id: Option<&str>,
    theme: ThemeMode,
    locale: &str,
    size: (i32, i32),
    scale: i32,
) -> Result<(), Box<dyn Error>> {
    let request = request(id, theme, locale)?;
    let mut gallery = Gallery::new(request, None);
    gallery.preview = Some(Ok(source::render(request)?));
    let (w, h) = (size.0.max(800), size.1.max(520));
    render_offscreen(w, h, scale, |canvas| gallery.draw(canvas))?.save_png(path)
}

pub fn open(
    id: Option<&str>,
    theme: ThemeMode,
    locale: &str,
    size: (i32, i32),
) -> Result<(), Box<dyn Error>> {
    let request = request(id, theme, locale)?;
    let (worker, queued) = mpsc::channel();
    let (results, receiver) = channel::channel();
    thread::spawn(move || {
        while let Ok(next) = queued.recv() {
            let next = queued.try_iter().last().unwrap_or(next);
            let result = source::render(next).map_err(|err| err.to_string());
            if results.send((next, result)).is_err() {
                break;
            }
        }
    });
    let mut gallery = Gallery::new(request, Some(worker));
    gallery.reload();
    let title = gallery.messages.get("catalog-gallery-title");
    run(
        WindowOptions {
            title: &title,
            app_id: "org.astraos.Catalog",
            size: (size.0.max(800), size.1.max(520)),
            minimum: (800, 520),
            fullscreen: false,
        },
        gallery,
        receiver,
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Control {
    Category(usize),
    Theme,
    Language,
    Entries,
    Previous,
    Next,
    Zoom,
    Refresh,
    Playground,
}

impl Control {
    fn id(self) -> WidgetId {
        match self {
            Self::Category(i) => WidgetId(100 + i as u64),
            Self::Theme => WidgetId(1),
            Self::Language => WidgetId(2),
            Self::Entries => WidgetId(3),
            Self::Previous => WidgetId(4),
            Self::Next => WidgetId(5),
            Self::Zoom => WidgetId(6),
            Self::Refresh => WidgetId(7),
            Self::Playground => WidgetId(8),
        }
    }
}

#[derive(Clone, Copy)]
enum Picker {
    Entry,
    Language,
}

#[derive(Default)]
struct Layout {
    hits: Vec<(Control, Rect)>,
    preview: Rect,
    menu: Option<(Rect, Vec<Rect>)>,
    close_btn: Rect,
    minimize_btn: Option<Rect>,
    maximize_btn: Option<Rect>,
}

struct Gallery {
    request: Request,
    messages: Messages,
    worker: Option<mpsc::Sender<Request>>,
    preview: Option<PreviewResult>,
    layout: RefCell<Layout>,
    focus: RefCell<FocusManager>,
    pointer: (i32, i32),
    pressed: Option<Control>,
    menu: MenuState,
    picker: Picker,
    zoom: bool,
    pan: (i32, i32),
    dragging: bool,
    window_focused: bool,
}

impl Gallery {
    fn new(request: Request, worker: Option<mpsc::Sender<Request>>) -> Self {
        Self {
            request,
            messages: Messages::new(request.locale),
            worker,
            preview: None,
            layout: RefCell::default(),
            focus: RefCell::default(),
            pointer: (-1, -1),
            pressed: None,
            menu: MenuState::default(),
            picker: Picker::Entry,
            zoom: false,
            pan: (0, 0),
            dragging: false,
            window_focused: true,
        }
    }

    fn reload(&mut self) {
        self.preview = None;
        self.pan = (0, 0);
        if let Some(worker) = &self.worker
            && worker.send(self.request).is_err()
        {
            self.preview = Some(Err(self.messages.get("catalog-render-stopped")));
        }
    }

    fn select(&mut self, selection: Selection) {
        if self.request.selection != selection {
            self.request.selection = selection;
            self.reload();
        }
    }

    fn step(&mut self, forward: bool) {
        let Selection { category, entry } = self.request.selection;
        let count = CATEGORIES[category].entries.len();
        let entry = if forward {
            (entry + 1) % count
        } else {
            (entry + count - 1) % count
        };
        self.select(Selection { category, entry });
    }

    fn open_picker(&mut self, picker: Picker) {
        let (control, rows): (Control, Vec<_>) = match picker {
            Picker::Entry => {
                let selection = self.request.selection;
                (
                    Control::Entries,
                    CATEGORIES[selection.category]
                        .entries
                        .iter()
                        .enumerate()
                        .map(|(i, entry)| (entry.title(&self.messages), i == selection.entry))
                        .collect(),
                )
            }
            Picker::Language => (
                Control::Language,
                LANGUAGES
                    .iter()
                    .map(|(id, name)| ((*name).to_owned(), *id == self.request.locale))
                    .collect(),
            ),
        };
        let Some(anchor) = self
            .layout
            .borrow()
            .hits
            .iter()
            .find_map(|&(id, rect)| (id == control).then_some(rect))
        else {
            return;
        };
        self.picker = picker;
        self.menu.open_at_settled(
            anchor,
            rows.into_iter()
                .enumerate()
                .map(|(id, (label, checked))| MenuItem {
                    id: id as u32,
                    label,
                    checked,
                    icon: None,
                    shortcut: None,
                    disabled: false,
                    separator_before: false,
                })
                .collect(),
        );
    }

    fn choose(&mut self, i: usize) {
        match self.picker {
            Picker::Entry => self.select(Selection {
                entry: i,
                ..self.request.selection
            }),
            Picker::Language => {
                let locale = LANGUAGES[i].0;
                if self.request.locale != locale {
                    self.request.locale = locale;
                    self.messages = Messages::new(locale);
                    self.reload();
                }
            }
        }
        self.menu.close();
    }

    fn activate(&mut self, control: Control) {
        match control {
            Control::Category(category) => {
                if self.request.selection.category != category {
                    self.select(Selection { category, entry: 0 });
                }
            }
            Control::Entries => self.open_picker(Picker::Entry),
            Control::Language => self.open_picker(Picker::Language),
            Control::Theme => {
                self.request.theme = match self.request.theme {
                    ThemeMode::Light => ThemeMode::Dark,
                    ThemeMode::Dark => ThemeMode::Light,
                };
                self.reload();
            }
            Control::Previous => self.step(false),
            Control::Next => self.step(true),
            Control::Refresh => self.reload(),
            Control::Zoom => {
                self.zoom = !self.zoom;
                self.pan = (0, 0);
            }
            Control::Playground => {
                let mode = if self.request.theme == ThemeMode::Dark {
                    "dark"
                } else {
                    "light"
                };
                let result = std::env::current_exe().and_then(|exe| {
                    Command::new(exe)
                        .args([
                            "--playground",
                            "--theme",
                            mode,
                            "--locale",
                            self.request.locale,
                        ])
                        .spawn()
                });
                match result {
                    Ok(mut child) => {
                        thread::spawn(move || {
                            let _ = child.wait();
                        });
                    }
                    Err(err) => self.preview = Some(Err(err.to_string())),
                }
            }
        }
    }

    fn hit(&self, x: i32, y: i32) -> Option<Control> {
        self.layout
            .borrow()
            .hits
            .iter()
            .find_map(|&(id, rect)| rect.contains(x, y).then_some(id))
    }

    fn move_preview(&mut self, dx: i32, dy: i32) {
        if self.zoom
            && let Some(Ok(image)) = &self.preview
        {
            let area = self.layout.borrow().preview;
            self.pan.0 = (self.pan.0 + dx).clamp(0, (image.width - area.2).max(0));
            self.pan.1 = (self.pan.1 + dy).clamp(0, (image.height - area.3).max(0));
        }
    }

    fn key_in_menu(&mut self, key: Keysym) -> Action {
        match key {
            Keysym::Escape => self.menu.close(),
            Keysym::Up | Keysym::ISO_Left_Tab => self.menu.move_up(),
            Keysym::Down | Keysym::Tab => self.menu.move_down(),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                if let Some(index) = self.menu.highlighted {
                    self.choose(index);
                }
            }
            _ => return Action::Ignore,
        }
        Action::Redraw
    }

    fn draw_preview(&self, canvas: &mut Canvas<'_>, area: Rect, theme: Theme) {
        canvas.rounded(area, 12, theme.panel);
        let bounds = area.inset(10, 10);
        match &self.preview {
            Some(Ok(image)) => {
                let size = if self.zoom {
                    (image.width, image.height)
                } else {
                    let fit = (bounds.2 as f32 / image.width as f32)
                        .min(bounds.3 as f32 / image.height as f32)
                        .min(1.0);
                    (
                        (image.width as f32 * fit).round() as i32,
                        (image.height as f32 * fit).round() as i32,
                    )
                };
                let x = bounds.0 + ((bounds.2 - size.0) / 2).max(0)
                    - self.pan.0.min((size.0 - bounds.2).max(0));
                let y = bounds.1 + ((bounds.3 - size.1) / 2).max(0)
                    - self.pan.1.min((size.1 - bounds.3).max(0));
                canvas.with_clip(bounds, |canvas| {
                    canvas.draw_pixels(
                        Rect(x, y, size.0, size.1),
                        (image.width, image.height),
                        &image.pixels,
                    );
                });
            }
            Some(Err(error)) => {
                let box_rect = bounds.center_in(bounds.2.min(460), 120);
                canvas.label(
                    Rect(box_rect.0, box_rect.1, box_rect.2, 32),
                    &self.messages.get("catalog-preview-error"),
                    17,
                    theme.text,
                );
                canvas.wrapped_text(
                    Rect(box_rect.0, box_rect.1 + 36, box_rect.2, 84),
                    error,
                    Metrics::FONT_SECONDARY,
                    18,
                    theme.secondary,
                );
            }
            None => {
                canvas.text_centered(
                    bounds.center_in(bounds.2, 34),
                    &self.messages.get("catalog-preview-loading"),
                    Face::Interface,
                    14,
                    theme.secondary,
                );
            }
        }
    }
}

impl App for Gallery {
    type Message = Update;

    fn event(&mut self, event: Event<Update>) -> Action {
        match event {
            Event::Message((request, result)) if request == self.request => {
                self.preview = Some(result);
                Action::Redraw
            }
            Event::Resize(..) => Action::Redraw,
            Event::Focus(focused) => {
                self.window_focused = focused;
                Action::Redraw
            }
            Event::Pointer(pointer, x, y) => {
                let (old_x, old_y) = self.pointer;
                self.pointer = (x, y);
                if self.menu.is_visible() {
                    let item = self
                        .layout
                        .borrow()
                        .menu
                        .as_ref()
                        .and_then(|(_, rows)| rows.iter().position(|r| r.contains(x, y)));
                    match pointer {
                        Pointer::Move => self.menu.set_highlighted(item, true),
                        Pointer::Release => {
                            if let Some(index) = item {
                                self.choose(index);
                            } else {
                                self.menu.close();
                            }
                        }
                        Pointer::Leave => self.menu.set_highlighted(None, true),
                        _ => {}
                    }
                    return Action::Redraw;
                }
                match pointer {
                    Pointer::Move if self.dragging => self.move_preview(old_x - x, old_y - y),
                    Pointer::Press => {
                        let (close_btn, min_btn, max_btn) = {
                            let l = self.layout.borrow();
                            (l.close_btn, l.minimize_btn, l.maximize_btn)
                        };
                        if close_btn.contains(x, y) {
                            return Action::Close;
                        }
                        if min_btn.is_some_and(|r| r.contains(x, y)) {
                            return Action::Minimize;
                        }
                        if max_btn.is_some_and(|r| r.contains(x, y)) {
                            return Action::ToggleMaximize;
                        }
                        self.pressed = self.hit(x, y);
                        if let Some(control) = self.pressed {
                            self.focus.borrow_mut().focus(control.id());
                        } else if y < HEADER_HEIGHT {
                            return Action::Move;
                        } else {
                            self.dragging =
                                self.zoom && self.layout.borrow().preview.contains(x, y);
                        }
                    }
                    Pointer::Release => {
                        self.dragging = false;
                        if let Some(control) = self.pressed.take()
                            && self.hit(x, y) == Some(control)
                        {
                            self.activate(control);
                        }
                    }
                    Pointer::Leave => {
                        self.dragging = false;
                        self.pressed = None;
                        self.pointer = (-1, -1);
                    }
                    Pointer::Scroll(delta) if self.layout.borrow().preview.contains(x, y) => {
                        self.move_preview(0, delta.round() as i32)
                    }
                    _ => {}
                }
                Action::Redraw
            }
            Event::Key(key, mods) => {
                if self.menu.is_visible() {
                    return self.key_in_menu(key.keysym);
                }
                match key.keysym {
                    Keysym::Tab | Keysym::ISO_Left_Tab => {
                        let mut focus = self.focus.borrow_mut();
                        if mods.shift || key.keysym == Keysym::ISO_Left_Tab {
                            focus.tab_prev();
                        } else {
                            focus.tab_next();
                        }
                    }
                    Keysym::Left => self.step(false),
                    Keysym::Right => self.step(true),
                    Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                        let focus = self.focus.borrow().current();
                        let control = self.layout.borrow().hits.iter().find_map(|&(control, _)| {
                            (focus == Some(control.id())).then_some(control)
                        });
                        if let Some(control) = control {
                            self.activate(control);
                        }
                    }
                    _ => return Action::Ignore,
                }
                Action::Redraw
            }
            _ => Action::Ignore,
        }
    }

    fn draw(&self, canvas: &mut Canvas<'_>) {
        let (w, h) = canvas.logical_size();
        let theme = Theme::for_mode(self.request.theme);
        let appearance = Appearance {
            mode: self.request.theme,
            ..Appearance::default()
        };
        let mut a11y = A11yTree::default();
        let mut layout = Layout::default();
        let mut focus = self.focus.borrow_mut();
        focus.begin_frame();
        canvas.window_chrome(
            w,
            h,
            HEADER_HEIGHT,
            Some(WindowSidebar {
                width: SIDEBAR_WIDTH,
                toolbar_scrolled: true,
            }),
            theme,
            appearance,
        );

        let titles: Vec<_> = CATEGORIES
            .iter()
            .map(|item| self.messages.get(item.label))
            .collect();
        let items: Vec<_> = CATEGORIES
            .iter()
            .enumerate()
            .map(|(i, item)| SidebarItem {
                id: Control::Category(i).id(),
                label: &titles[i],
                icon: item.icon,
                icon_color: None,
                badge: None,
                active: self.request.selection.category == i,
                disabled: false,
            })
            .collect();
        let sidebar = Rect(4, 0, SIDEBAR_WIDTH - 8, h);
        let hovered = self.hit(self.pointer.0, self.pointer.1).map(Control::id);
        let drawn = draw_sidebar(
            canvas,
            &mut a11y,
            sidebar,
            &SidebarSpec {
                id: WidgetId(200),
                title: None,
                groups: &[SidebarGroup {
                    title: None,
                    items: &items,
                }],
                hovered,
                focused: self.window_focused.then(|| focus.current()).flatten(),
                collapsed: false,
                top_inset: HEADER_HEIGHT + 8,
                style: SidebarStyle::Integrated {
                    window_focused: self.window_focused,
                },
            },
            theme,
            appearance,
        );
        let pointer_opt = (self.pointer.0 >= 0 && self.pointer.1 >= 0).then_some(self.pointer);
        let wc = draw_window_controls(
            canvas,
            &mut a11y,
            (14, 19),
            &WindowControlsSpec {
                close_id: WidgetId(901),
                close_label: "Close",
                minimize_id: Some(WidgetId(902)),
                minimize_label: "Minimize",
                maximize_id: Some(WidgetId(903)),
                maximize_label: "Zoom",
                window_focused: self.window_focused,
                pointer: pointer_opt,
                pressed: false,
            },
            theme,
            appearance,
        );
        layout.close_btn = wc.close_rect;
        layout.minimize_btn = wc.minimize_rect;
        layout.maximize_btn = wc.maximize_rect;
        let title_x = wc.group_rect.0 + wc.group_rect.2 + 12;
        let title_w = (sidebar.0 + sidebar.2 - title_x - 8).max(40);
        canvas.label(
            Rect(title_x, 16, title_w, 20),
            &self.messages.get("catalog-gallery-title"),
            Metrics::FONT_BODY,
            theme.text,
        );
        for (i, (_, rect)) in drawn.item_rects.into_iter().enumerate() {
            let control = Control::Category(i);
            focus.register(control.id(), true);
            layout.hits.push((control, rect));
        }

        let entry = self.request.selection.entry();
        let entry_label = entry.title(&self.messages);
        let cat_title = &titles[self.request.selection.category];
        canvas.label_semibold(
            Rect(CONTENT_X, 14, (w - CONTENT_X - 284).max(80), 24),
            cat_title,
            Metrics::FONT_BODY,
            theme.text,
        );
        let label_theme = self.messages.get(if theme.is_dark() {
            "settings-appearance-dark"
        } else {
            "settings-appearance-light"
        });
        let language = LANGUAGES
            .iter()
            .find(|(code, _)| *code == self.request.locale)
            .map_or("English", |(_, name)| *name);
        let zoom = if self.zoom {
            "100%".to_owned()
        } else {
            self.messages.get("catalog-fit")
        };
        let mut draw_control =
            |canvas: &mut Canvas<'_>, control: Control, rect: Rect, label: &str, icon, variant| {
                let id = control.id();
                focus.register(id, true);
                let hovered =
                    rect.contains(self.pointer.0, self.pointer.1) && !self.menu.is_visible();
                draw_button(
                    canvas,
                    &mut a11y,
                    rect,
                    &ButtonSpec {
                        id,
                        label,
                        icon,
                        variant,
                        size: ControlSize::Default,
                        state: ControlState {
                            hovered,
                            pressed: hovered && self.pressed == Some(control),
                            focused: self.window_focused && focus.is_focused(id),
                            ..ControlState::default()
                        },
                        spinner_tick: 0,
                    },
                    theme,
                    appearance,
                );
                layout.hits.push((control, rect));
            };

        let glass = ButtonVariant::Glass;
        draw_control(
            canvas,
            Control::Theme,
            Rect(w - 122, 10, 106, 32),
            &label_theme,
            Some(if theme.is_dark() {
                UiIcon::Moon
            } else {
                UiIcon::Sun
            }),
            glass,
        );
        draw_control(
            canvas,
            Control::Language,
            Rect(w - 268, 10, 138, 32),
            language,
            Some(UiIcon::Globe),
            glass,
        );

        let previous = self.messages.get("catalog-previous");
        let next = self.messages.get("catalog-next");
        draw_control(
            canvas,
            Control::Previous,
            Rect(CONTENT_X, 66, 90, 32),
            &previous,
            None,
            glass,
        );
        let entry_rect = Rect(CONTENT_X + 98, 66, w - CONTENT_X - 318, 32);
        draw_control(
            canvas,
            Control::Entries,
            entry_rect,
            &entry_label,
            None,
            glass,
        );
        canvas.icon(
            Rect(
                entry_rect.0 + entry_rect.2 - 26,
                entry_rect.1 + (entry_rect.3 - 14) / 2,
                14,
                14,
            ),
            UiIcon::ChevronsUpDown,
            theme.secondary,
        );
        draw_control(
            canvas,
            Control::Next,
            Rect(w - 212, 66, 92, 32),
            &next,
            None,
            glass,
        );
        draw_control(
            canvas,
            Control::Zoom,
            Rect(w - 112, 66, 96, 32),
            &zoom,
            None,
            glass,
        );
        draw_control(
            canvas,
            Control::Refresh,
            Rect(w - 132, h - 46, 116, 32),
            &self.messages.get("catalog-refresh"),
            Some(UiIcon::Refresh),
            glass,
        );
        if matches!(entry.preview, entries::Preview::Controls(_)) {
            draw_control(
                canvas,
                Control::Playground,
                Rect(16, h - 46, SIDEBAR_WIDTH - 32, 32),
                &self.messages.get("catalog-playground"),
                None,
                glass,
            );
        }

        layout.preview = Rect(CONTENT_X, 110, w - CONTENT_X - 16, h - 166);
        self.draw_preview(canvas, layout.preview, theme);
        if let Some(Ok(image)) = &self.preview {
            canvas.label(
                Rect(CONTENT_X + 2, h - 46, w - CONTENT_X - 158, 32),
                &format!("{}  ·  {} × {}", entry.id, image.width, image.height),
                Metrics::FONT_CAPTION,
                theme.secondary,
            );
        }
        layout.menu = draw_menu(
            canvas,
            &mut a11y,
            WidgetId(500),
            &self.menu,
            theme,
            appearance,
        );
        *self.layout.borrow_mut() = layout;
    }

    fn cursor(&self) -> astra_ui::CursorShape {
        let on_wc = {
            let l = self.layout.borrow();
            l.close_btn.contains(self.pointer.0, self.pointer.1)
                || l.minimize_btn
                    .is_some_and(|r| r.contains(self.pointer.0, self.pointer.1))
                || l.maximize_btn
                    .is_some_and(|r| r.contains(self.pointer.0, self.pointer.1))
        };
        if self.dragging {
            astra_ui::CursorShape::Grabbing
        } else if on_wc || self.hit(self.pointer.0, self.pointer.1).is_some() {
            astra_ui::CursorShape::Pointer
        } else if self.zoom
            && self
                .layout
                .borrow()
                .preview
                .contains(self.pointer.0, self.pointer.1)
        {
            astra_ui::CursorShape::Grab
        } else {
            astra_ui::CursorShape::Default
        }
    }
}
