use std::{cell::OnceCell, fs, io, path::PathBuf};

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, AlertKind, Appearance, ButtonSpec, ButtonVariant, Canvas, ControlSize, ControlState,
    Keysym, Metrics, Pointer, Rect, ScrollState, SidebarGroup, SidebarItem, SidebarSpec,
    SidebarStyle, Theme, UiIcon, WidgetId, draw_alert, draw_button, draw_preference_group,
    draw_preference_heading, draw_scrollbar, draw_settings_divider, draw_sidebar, render_offscreen,
    wallpaper::{self, WallpaperImage},
};

const ROW_HEIGHT: i32 = 30;
const FILE_ID: u64 = 800;

pub enum Change {
    Load,
    Install(PathBuf),
    Reset,
}

pub enum PreviewState {
    Custom,
    Picker,
    Error,
}

impl Change {
    pub fn run(self) -> io::Result<Option<WallpaperImage>> {
        let path = wallpaper::configured_path()
            .ok_or_else(|| io::Error::other("missing wallpaper configuration directory"))?;
        let image = match self {
            Self::Load => wallpaper::configured_image(&path)?,
            Self::Install(file) => Some(wallpaper::install(&file, &path)?),
            Self::Reset => {
                wallpaper::reset(&path)?;
                None
            }
        };
        Ok(image.map(WallpaperImage::thumbnail))
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Target {
    Browse,
    Reset,
    Parent,
    Files,
    Set,
    Cancel,
}

impl Target {
    fn id(self) -> WidgetId {
        WidgetId(770 + self as u64)
    }
}

struct Entry {
    path: PathBuf,
    label: String,
    folder: bool,
}

struct Picker {
    directory: PathBuf,
    entries: Vec<Entry>,
    selected: Option<usize>,
    offset: usize,
}

impl Picker {
    fn open(directory: PathBuf) -> io::Result<Self> {
        let mut entries: Vec<_> = fs::read_dir(&directory)?
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let path = entry.path();
                let kind = entry.file_type().ok()?;
                let kind = if kind.is_symlink() {
                    fs::metadata(&path).ok()?.file_type()
                } else {
                    kind
                };
                let supported = path
                    .extension()
                    .and_then(|extension| extension.to_str())
                    .is_some_and(|extension| {
                        ["png", "jpg", "jpeg"]
                            .iter()
                            .any(|candidate| extension.eq_ignore_ascii_case(candidate))
                    });
                (kind.is_dir() || (kind.is_file() && supported)).then(|| Entry {
                    path,
                    label: entry.file_name().to_string_lossy().into_owned(),
                    folder: kind.is_dir(),
                })
            })
            .collect();
        entries
            .sort_unstable_by(|a, b| b.folder.cmp(&a.folder).then_with(|| a.label.cmp(&b.label)));
        let selected = (!entries.is_empty()).then_some(0);
        Ok(Self {
            directory,
            entries,
            selected,
            offset: 0,
        })
    }

    fn max_offset(&self, rows: usize) -> usize {
        self.entries.len().saturating_sub(rows)
    }

    fn move_selection(&mut self, step: isize, rows: usize) {
        if self.entries.is_empty() {
            return;
        }
        let next = self
            .selected
            .map(|index| index.saturating_add_signed(step))
            .unwrap_or(self.offset)
            .min(self.entries.len() - 1);
        self.selected = Some(next);
        if next < self.offset {
            self.offset = next;
        } else if next >= self.offset + rows {
            self.offset = next + 1 - rows;
        }
    }

    fn chosen_file(&self) -> Option<PathBuf> {
        let entry = self.entries.get(self.selected?)?;
        (!entry.folder).then(|| entry.path.clone())
    }
}

fn pictures_directory() -> PathBuf {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| "/".into());
    let configured = Appearance::user_path()
        .and_then(|path| Some(path.parent()?.parent()?.join("user-dirs.dirs")))
        .and_then(|path| fs::read_to_string(path).ok());
    let preferred = configured
        .as_deref()
        .and_then(|config| {
            config.lines().find_map(|line| {
                let value = line
                    .trim()
                    .strip_prefix("XDG_PICTURES_DIR=\"")?
                    .strip_suffix('"')?;
                if value == "$HOME" {
                    Some(home.clone())
                } else if let Some(relative) = value.strip_prefix("$HOME/") {
                    Some(home.join(relative))
                } else {
                    let path = PathBuf::from(value);
                    path.is_absolute().then_some(path)
                }
            })
        })
        .unwrap_or_else(|| home.join("Pictures"));
    if preferred.is_dir() { preferred } else { home }
}

#[derive(Clone, Default)]
pub struct PageHits {
    buttons: Vec<(Target, Rect)>,
    files: Vec<(usize, Rect)>,
    file_list: Rect,
    visible_rows: usize,
}

pub struct WallpaperPage {
    builtin: OnceCell<WallpaperImage>,
    current: Option<WallpaperImage>,
    picker: Option<Picker>,
    directory: Option<PathBuf>,
    focus: Option<Target>,
    pending: bool,
    warning: Option<&'static str>,
}

impl Default for WallpaperPage {
    fn default() -> Self {
        Self {
            builtin: OnceCell::new(),
            current: None,
            picker: None,
            directory: None,
            focus: None,
            pending: false,
            warning: None,
        }
    }
}

impl WallpaperPage {
    pub fn begin_load(&mut self) -> Option<Change> {
        if self.pending || self.picker.is_some() {
            return None;
        }
        self.pending = true;
        Some(Change::Load)
    }

    pub fn set_preview_state(&mut self, state: PreviewState) {
        match state {
            PreviewState::Custom => {
                let size = Rect(0, 0, 384, 216);
                if let Ok(mut surface) = render_offscreen(size.2, size.3, 1, |canvas| {
                    canvas.showcase_wallpaper(size, 0);
                }) {
                    for pixel in surface.pixels.as_chunks_mut::<4>().0 {
                        pixel.swap(0, 2);
                    }
                    self.current = WallpaperImage::from_opaque_rgba(
                        size.2 as u32,
                        size.3 as u32,
                        surface.pixels,
                    )
                    .ok();
                }
            }
            PreviewState::Picker => {
                let directory = PathBuf::from("/Pictures");
                let entries = ["Albums", "Coastline.jpg", "Forest.png"]
                    .into_iter()
                    .enumerate()
                    .map(|(index, label)| Entry {
                        path: directory.join(label),
                        label: label.to_owned(),
                        folder: index == 0,
                    })
                    .collect();
                self.picker = Some(Picker {
                    directory,
                    entries,
                    selected: Some(1),
                    offset: 0,
                });
                self.focus = Some(Target::Files);
            }
            PreviewState::Error => self.warning = Some("settings-wallpaper-invalid"),
        }
    }

    pub fn finish(&mut self, result: io::Result<Option<WallpaperImage>>) {
        self.pending = false;
        self.warning = match result {
            Ok(image) => {
                self.current = image;
                None
            }
            Err(error) => {
                eprintln!("astra-settings: wallpaper: {error}");
                Some(if error.kind() == io::ErrorKind::InvalidData {
                    "settings-wallpaper-invalid"
                } else {
                    "settings-wallpaper-error"
                })
            }
        };
    }

    pub fn leave(&mut self) {
        self.picker = None;
        self.focus = None;
    }

    fn open_directory(&mut self, directory: PathBuf) {
        match Picker::open(directory) {
            Ok(picker) => {
                self.directory = Some(picker.directory.clone());
                self.focus = Some(if picker.entries.is_empty() {
                    Target::Cancel
                } else {
                    Target::Files
                });
                self.picker = Some(picker);
                self.warning = None;
            }
            Err(_) => self.warning = Some("settings-wallpaper-folder-error"),
        }
    }

    fn active_targets(&self) -> Vec<Target> {
        if let Some(picker) = &self.picker {
            let mut targets = Vec::new();
            if picker.directory.parent().is_some() {
                targets.push(Target::Parent);
            }
            if !picker.entries.is_empty() {
                targets.push(Target::Files);
            }
            if picker.chosen_file().is_some() {
                targets.push(Target::Set);
            }
            targets.push(Target::Cancel);
            targets
        } else if self.pending {
            Vec::new()
        } else if self.current.is_some() {
            vec![Target::Browse, Target::Reset]
        } else {
            vec![Target::Browse]
        }
    }

    fn activate(&mut self, target: Target) -> Option<Change> {
        self.focus = Some(target);
        match target {
            Target::Browse => {
                let directory = self.directory.clone().unwrap_or_else(pictures_directory);
                self.open_directory(directory);
                None
            }
            Target::Reset => {
                self.pending = true;
                self.focus = Some(Target::Browse);
                self.warning = None;
                Some(Change::Reset)
            }
            Target::Parent => {
                if let Some(parent) = self.picker.as_ref().and_then(|p| p.directory.parent()) {
                    self.open_directory(parent.to_path_buf());
                }
                None
            }
            Target::Files => {
                let picker = self.picker.as_ref()?;
                let Some(entry) = picker.selected.and_then(|i| picker.entries.get(i)) else {
                    return None;
                };
                if entry.folder {
                    self.open_directory(entry.path.clone());
                    None
                } else {
                    self.activate(Target::Set)
                }
            }
            Target::Set => {
                let path = self.picker.as_ref()?.chosen_file()?;
                self.leave();
                self.focus = Some(Target::Browse);
                self.pending = true;
                self.warning = None;
                Some(Change::Install(path))
            }
            Target::Cancel => {
                self.leave();
                self.focus = Some(Target::Browse);
                self.warning = None;
                None
            }
        }
    }

    pub fn key(&mut self, key: Keysym, shift: bool, hits: &PageHits) -> Option<Option<Change>> {
        match key {
            Keysym::Tab | Keysym::ISO_Left_Tab => {
                let targets = self.active_targets();
                let last = targets.len().checked_sub(1)?;
                let reverse = shift || key == Keysym::ISO_Left_Tab;
                let current = targets
                    .iter()
                    .position(|target| Some(*target) == self.focus);
                let next = match (current, reverse) {
                    (Some(0) | None, true) => last,
                    (Some(i), true) => i - 1,
                    (Some(i), false) => (i + 1) % targets.len(),
                    (None, false) => 0,
                };
                self.focus = Some(targets[next]);
                if self.focus == Some(Target::Files)
                    && let Some(picker) = &mut self.picker
                    && picker.selected.is_none()
                {
                    picker.move_selection(0, hits.visible_rows.max(1));
                }
                Some(None)
            }
            Keysym::Escape if self.picker.is_some() => Some(self.activate(Target::Cancel)),
            Keysym::BackSpace if self.picker.is_some() => Some(self.activate(Target::Parent)),
            Keysym::Up | Keysym::Down if self.picker.is_some() => {
                self.focus = Some(Target::Files);
                let picker = self.picker.as_mut()?;
                picker.move_selection(
                    if key == Keysym::Up { -1 } else { 1 },
                    hits.visible_rows.max(1),
                );
                Some(None)
            }
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                let target = self.focus?;
                if !self.active_targets().contains(&target) {
                    return None;
                }
                Some(self.activate(target))
            }
            _ => None,
        }
    }

    pub fn pointer(
        &mut self,
        pointer: Pointer,
        x: i32,
        y: i32,
        hits: &PageHits,
    ) -> Option<Option<Change>> {
        if let Pointer::Scroll(delta) = pointer
            && let Some(picker) = &mut self.picker
            && hits.file_list.contains(x, y)
        {
            let step = if delta > 0.0 { 3 } else { -3 };
            picker.offset = picker
                .offset
                .saturating_add_signed(step)
                .min(picker.max_offset(hits.visible_rows));
            return Some(None);
        }
        if pointer != Pointer::Press {
            return None;
        }
        if let Some((target, _)) = hits.buttons.iter().find(|(_, rect)| rect.contains(x, y))
            && self.active_targets().contains(target)
        {
            return Some(self.activate(*target));
        }
        if let Some((index, _)) = hits.files.iter().find(|(_, rect)| rect.contains(x, y))
            && let Some(picker) = &mut self.picker
        {
            picker.selected = Some(*index);
            self.focus = Some(Target::Files);
            if picker.entries[*index].folder {
                return Some(self.activate(Target::Files));
            }
            return Some(None);
        }
        None
    }

    pub fn draw(&self, view: &mut PageView<'_, '_>, area: Rect) -> PageHits {
        let mut hits = PageHits::default();
        let Rect(x, mut y, w, h) = area;
        if let Some(warning) = self.warning {
            let warning = view.messages.get(warning);
            let lines = if view.canvas.measure_text(
                &warning,
                astra_ui::Face::Interface,
                Metrics::FONT_SECONDARY,
            ) > w - 58
            {
                2
            } else {
                1
            };
            let height = 42 + 18 * (lines - 1);
            draw_alert(
                view.canvas,
                view.a11y,
                Rect(x, y, w, height),
                WidgetId(779),
                AlertKind::Error,
                &warning,
                view.theme,
            );
            y += height + 10;
        }
        let area = Rect(x, y, w, (area.1 + h - y).max(1));
        if let Some(picker) = &self.picker {
            self.draw_picker(view, area, picker, &mut hits);
        } else {
            self.draw_preview(view, area, &mut hits);
        }
        hits
    }

    fn draw_preview(
        &self,
        view: &mut PageView<'_, '_>,
        Rect(x, y, width, height): Rect,
        hits: &mut PageHits,
    ) {
        let side_by_side = width >= 456;
        let card_top = y + 30;
        let footer_height = 55;
        let preview_width = if side_by_side {
            (width * 56 / 100).min(340)
        } else {
            (width - 32).min((height - 153).max(88) * 16 / 9)
        };
        let preview_height = preview_width * 9 / 16;
        let name = if self.pending {
            "settings-wallpaper-loading"
        } else if self.current.is_some() {
            "settings-wallpaper-custom"
        } else {
            "settings-wallpaper-builtin"
        };
        let name_y = if side_by_side {
            card_top + 16
        } else {
            card_top + 24 + preview_height
        };
        let name_x = if side_by_side {
            x + 32 + preview_width
        } else {
            x + 16
        };
        let preview_x = if side_by_side {
            x + 16
        } else {
            x + (width - preview_width) / 2
        };
        let divider_y = card_top + 16 + preview_height + if side_by_side { 16 } else { 52 };
        draw_preference_heading(
            view.canvas,
            Rect(x + 2, y, width - 4, 24),
            &view.messages.get("settings-wallpaper-current"),
            view.theme,
        );
        draw_preference_group(
            view.canvas,
            Rect(x, card_top, width, divider_y + footer_height - card_top),
            view.theme,
        );
        view.canvas.wallpaper_preview(
            Rect(preview_x, card_top + 16, preview_width, preview_height),
            self.current.as_ref().unwrap_or_else(|| {
                self.builtin
                    .get_or_init(|| WallpaperImage::builtin(384, 216))
            }),
        );
        let name = view.messages.get(name);
        view.canvas.wrapped_text(
            Rect(name_x, name_y, x + width - name_x - 14, 46),
            &name,
            Metrics::FONT_BODY,
            20,
            view.theme.text,
        );
        draw_settings_divider(
            view.canvas,
            Rect(x + 16, divider_y, width - 32, 1),
            view.theme,
        );

        let button_y = divider_y + 11;
        view.button(
            self,
            hits,
            Target::Browse,
            Rect(x + width - 164, button_y, 148, 33),
            "settings-wallpaper-browse",
            ButtonVariant::Primary,
        );
        if self.current.is_some() {
            view.button(
                self,
                hits,
                Target::Reset,
                Rect(x + 16, button_y, 168, 33),
                "settings-wallpaper-reset",
                ButtonVariant::Secondary,
            );
        }
    }

    fn draw_picker(
        &self,
        view: &mut PageView<'_, '_>,
        Rect(x, y, w, h): Rect,
        picker: &Picker,
        hits: &mut PageHits,
    ) {
        let list_height = picker.entries.len().clamp(3, 12) as i32 * ROW_HEIGHT;
        let height = (list_height + 116).min(h).clamp(210, 472);
        let inner = Rect(x + 8, y + 48, w - 16, height - 104);
        let max_rows = ((inner.3 - 12) / ROW_HEIGHT).max(1) as usize;
        let start = picker.offset.min(picker.max_offset(max_rows));
        hits.visible_rows = max_rows;
        hits.file_list = inner;
        draw_preference_group(view.canvas, Rect(x, y, w, height), view.theme);
        view.canvas.label(
            Rect(x + 16, y + 14, w - 162, 24),
            &picker.directory.display().to_string(),
            Metrics::FONT_BODY,
            view.theme.text,
        );
        view.button(
            self,
            hits,
            Target::Parent,
            Rect(x + w - 134, y + 12, 118, 28),
            "settings-wallpaper-parent",
            ButtonVariant::Secondary,
        );
        if picker.entries.is_empty() {
            view.canvas.label(
                Rect(inner.0 + 8, inner.1 + 12, inner.2 - 16, 25),
                &view.messages.get("settings-wallpaper-empty"),
                Metrics::FONT_BODY,
                view.theme.secondary,
            );
        }
        let items: Vec<_> = picker
            .entries
            .iter()
            .enumerate()
            .skip(start)
            .take(max_rows)
            .map(|(index, entry)| SidebarItem {
                id: WidgetId(FILE_ID + index as u64),
                label: &entry.label,
                icon: if entry.folder {
                    UiIcon::Folder
                } else {
                    UiIcon::Image
                },
                icon_color: None,
                badge: None,
                active: picker.selected == Some(index),
                disabled: false,
            })
            .collect();
        let hovered = view.pointer.and_then(|(px, py)| {
            let dy = py - inner.1 - 12;
            (inner.contains(px, py) && dy >= 0)
                .then(|| items.get((dy / ROW_HEIGHT) as usize).map(|item| item.id))
                .flatten()
        });
        let focused = (view.focused && self.focus == Some(Target::Files))
            .then(|| {
                picker
                    .selected
                    .map(|index| WidgetId(FILE_ID + index as u64))
            })
            .flatten();
        hits.files = draw_sidebar(
            view.canvas,
            view.a11y,
            inner,
            &SidebarSpec {
                id: Target::Files.id(),
                title: None,
                groups: &[SidebarGroup {
                    title: None,
                    items: &items,
                }],
                hovered,
                focused,
                collapsed: false,
                top_inset: 0,
                style: SidebarStyle::Integrated {
                    window_focused: view.focused,
                },
            },
            view.theme,
            view.appearance,
        )
        .item_rects
        .into_iter()
        .map(|(id, rect)| ((id.0 - FILE_ID) as usize, rect))
        .collect();
        draw_scrollbar(
            view.canvas,
            view.a11y,
            WidgetId(778),
            inner,
            ScrollState {
                offset: (start * ROW_HEIGHT as usize) as i32,
                content_size: picker
                    .entries
                    .len()
                    .saturating_mul(ROW_HEIGHT as usize)
                    .min(i32::MAX as usize) as i32,
                viewport_size: (max_rows * ROW_HEIGHT as usize) as i32,
            },
            view.theme,
        );
        let footer = y + height - 47;
        view.button(
            self,
            hits,
            Target::Cancel,
            Rect(x + 16, footer, 112, 32),
            "settings-wallpaper-cancel",
            ButtonVariant::Secondary,
        );
        view.button(
            self,
            hits,
            Target::Set,
            Rect(x + w - 164, footer, 148, 32),
            "settings-wallpaper-set",
            ButtonVariant::Primary,
        );
    }
}

pub struct PageView<'a, 'canvas> {
    pub canvas: &'a mut Canvas<'canvas>,
    pub a11y: &'a mut A11yTree,
    pub messages: &'a Messages,
    pub theme: Theme,
    pub appearance: Appearance,
    pub pointer: Option<(i32, i32)>,
    pub focused: bool,
}

impl PageView<'_, '_> {
    fn button(
        &mut self,
        page: &WallpaperPage,
        hits: &mut PageHits,
        target: Target,
        rect: Rect,
        label: &str,
        variant: ButtonVariant,
    ) {
        let label = self.messages.get(label);
        let enabled = page.active_targets().contains(&target);
        draw_button(
            self.canvas,
            self.a11y,
            rect,
            &ButtonSpec {
                id: target.id(),
                label: &label,
                variant,
                size: ControlSize::Compact,
                icon: None,
                state: ControlState {
                    disabled: !enabled,
                    focused: self.focused && page.focus == Some(target),
                    hovered: self.pointer.is_some_and(|(x, y)| rect.contains(x, y)),
                    ..Default::default()
                },
                spinner_tick: 0,
            },
            self.theme,
            self.appearance,
        );
        hits.buttons.push((target, rect));
    }
}
