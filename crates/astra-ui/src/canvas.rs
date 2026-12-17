use std::{collections::HashMap, path::Path, path::PathBuf};

use fontdue::{Font, FontSettings, Metrics as GlyphMetrics};

use crate::Error;

mod app_icons;
pub(crate) mod dock_glass;
mod status_icons;
mod status_svg;
mod vector_icons;

pub use app_icons::{AppBadgeKind, AppIconImage};

pub struct Metrics;

impl Metrics {
    pub const CONTROL_COMPACT: i32 = 28;
    pub const CONTROL_DEFAULT: i32 = 32;
    pub const CONTROL_LARGE: i32 = 40;

    pub const RADIUS_WINDOW: i32 = 16;
    pub const RADIUS_CONTROL: i32 = 16;
    pub const RADIUS_SIDEBAR: i32 = 16;
    pub const RADIUS_SIDEBAR_ITEM: i32 = 8;
    pub const RADIUS_MENU: i32 = 14;
    pub const RADIUS_MENU_ITEM: i32 = 8;
    pub const RADIUS_CARD: i32 = 16;
    pub const RADIUS_DIALOG: i32 = 26;
    pub const RADIUS_CHECKBOX: i32 = 6;
    pub const RADIUS_PROGRESS: i32 = 3;

    pub const SPACE_XS: i32 = 4;
    pub const SPACE_SM: i32 = 8;
    pub const SPACE_MD: i32 = 12;
    pub const SPACE_LG: i32 = 16;
    pub const SPACE_XL: i32 = 24;

    pub const FONT_CAPTION: u16 = 12;
    pub const FONT_SECONDARY: u16 = 13;
    pub const FONT_BODY: u16 = 14;
    pub const FONT_TITLE: u16 = 16;
    pub const FONT_STEP_TITLE: u16 = 26;

    pub const ICON_SMALL: i32 = 16;
    pub const ICON_LARGE: i32 = 20;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u8, pub u8, pub u8);

impl Color {
    pub fn mix(self, other: Self, amount: u8) -> Self {
        let amount = u16::from(amount);
        let mix = |start, end| {
            ((u16::from(start) * (255 - amount) + u16::from(end) * amount + 127) / 255) as u8
        };
        Self(
            mix(self.0, other.0),
            mix(self.1, other.1),
            mix(self.2, other.2),
        )
    }

    pub fn relative_luminance(self) -> f32 {
        fn channel(byte: u8) -> f32 {
            let srgb = f32::from(byte) / 255.0;
            if srgb <= 0.04045 {
                srgb / 12.92
            } else {
                ((srgb + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * channel(self.0) + 0.7152 * channel(self.1) + 0.0722 * channel(self.2)
    }

    pub fn contrast_ratio(self, other: Self) -> f32 {
        let l1 = self.relative_luminance();
        let l2 = other.relative_luminance();
        let (bright, dark) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (bright + 0.05) / (dark + 0.05)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Rect(pub i32, pub i32, pub i32, pub i32);

impl Rect {
    pub fn contains(self, x: i32, y: i32) -> bool {
        x >= self.0 && y >= self.1 && x < self.0 + self.2 && y < self.1 + self.3
    }

    pub fn intersection(self, other: Self) -> Self {
        let x = self.0.max(other.0);
        let y = self.1.max(other.1);
        let right = (self.0 + self.2).min(other.0 + other.2);
        let bottom = (self.1 + self.3).min(other.1 + other.3);
        Self(x, y, (right - x).max(0), (bottom - y).max(0))
    }

    pub fn inset(self, dx: i32, dy: i32) -> Self {
        Self(
            self.0 + dx,
            self.1 + dy,
            (self.2 - 2 * dx).max(0),
            (self.3 - 2 * dy).max(0),
        )
    }

    pub fn split_left(self, width: i32, gap: i32) -> (Self, Self) {
        let total_w = self.2.max(0);
        let left_w = width.clamp(0, total_w);
        let right_x = self.0 + (left_w + gap).min(total_w);
        let right_w = (self.0 + total_w - right_x).max(0);
        (
            Self(self.0, self.1, left_w, self.3),
            Self(right_x, self.1, right_w, self.3),
        )
    }

    pub fn split_right(self, width: i32, gap: i32) -> (Self, Self) {
        let total_w = self.2.max(0);
        let right_w = width.clamp(0, total_w);
        let right_x = self.0 + total_w - right_w;
        let left_w = (right_w + gap).min(total_w);
        (
            Self(self.0, self.1, (total_w - left_w).max(0), self.3),
            Self(right_x, self.1, right_w, self.3),
        )
    }

    pub fn split_top(self, height: i32, gap: i32) -> (Self, Self) {
        let total_h = self.3.max(0);
        let top_h = height.clamp(0, total_h);
        let bottom_y = self.1 + (top_h + gap).min(total_h);
        let bottom_h = (self.1 + total_h - bottom_y).max(0);
        (
            Self(self.0, self.1, self.2, top_h),
            Self(self.0, bottom_y, self.2, bottom_h),
        )
    }

    pub fn split_bottom(self, height: i32, gap: i32) -> (Self, Self) {
        let total_h = self.3.max(0);
        let bottom_h = height.clamp(0, total_h);
        let bottom_y = self.1 + total_h - bottom_h;
        let top_h = (total_h - bottom_h - gap).max(0);
        (
            Self(self.0, self.1, self.2, top_h),
            Self(self.0, bottom_y, self.2, bottom_h),
        )
    }

    pub fn center_in(self, width: i32, height: i32) -> Self {
        let w = width.min(self.2).max(0);
        let h = height.min(self.3).max(0);
        Self(self.0 + (self.2 - w) / 2, self.1 + (self.3 - h) / 2, w, h)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeMode {
    Light,
    Dark,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Appearance {
    pub mode: ThemeMode,
    pub reduced_motion: bool,
    pub reduced_transparency: bool,
    /// Glass surface intensity: 0 = Clear, 50 = Balanced, 100 = Tinted/Opaque.
    pub glass_intensity: u8,
    /// Window control style: `false` = glass plates (default), `true` = colored traffic lights.
    pub colored_window_controls: bool,
    /// Top menu bar backdrop: `false` = transparent over wallpaper, `true` = tinted translucent fill.
    pub menu_bar_background: bool,
    /// Show battery percentage label beside the top bar battery icon.
    pub show_battery_percentage: bool,
    /// Pin the Sound control in the top menu bar.
    pub show_menu_bar_sound: bool,
    /// Pin the keyboard input indicator in the top menu bar.
    pub show_menu_bar_input: bool,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            mode: ThemeMode::Light,
            reduced_motion: false,
            reduced_transparency: false,
            glass_intensity: 50,
            colored_window_controls: false,
            menu_bar_background: false,
            show_battery_percentage: false,
            show_menu_bar_sound: false,
            show_menu_bar_input: true,
        }
    }
}

impl Appearance {
    pub fn user_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|path| PathBuf::from(path).is_absolute())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))?;
        Some(base.join("astraos/appearance.toml"))
    }

    pub fn current() -> Self {
        let user_cfg = Self::user_path().and_then(|path| read_appearance(&path));
        user_cfg
            .or_else(|| read_appearance(Path::new("/etc/astraos/appearance.toml")))
            .unwrap_or_default()
    }

    pub fn effective_glass_alpha(self, base_alpha: u8) -> u8 {
        if self.reduced_transparency {
            return 255;
        }
        let intensity = i32::from(self.glass_intensity.min(100));
        let base = i32::from(base_alpha);
        let scaled = if intensity <= 50 {
            let min_a = (base * 62 / 100).max(68).min(base);
            min_a + ((base - min_a) * intensity) / 50
        } else {
            let max_a = base.max(246);
            base + ((max_a - base) * (intensity - 50)) / 50
        };
        scaled.clamp(0, 255) as u8
    }

    pub fn effective_glass_blur(self, base_blur: i32) -> i32 {
        if self.reduced_transparency || base_blur <= 0 {
            return 0;
        }
        let intensity = i32::from(self.glass_intensity.min(100));
        let factor_pct = 70 + (intensity * 70) / 100;
        ((base_blur * factor_pct + 50) / 100).clamp(1, 24)
    }

    pub fn save_user(&self) -> std::io::Result<()> {
        let path = Self::user_path().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "HOME/XDG_CONFIG_HOME unset")
        })?;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mode = match self.mode {
            ThemeMode::Light => "light",
            ThemeMode::Dark => "dark",
        };
        let content = format!(
            "theme = \"{mode}\"\nreduced_motion = {}\nreduced_transparency = {}\nglass_intensity = {}\ncolored_window_controls = {}\nmenu_bar_background = {}\nshow_battery_percentage = {}\nshow_menu_bar_sound = {}\nshow_menu_bar_input = {}\n",
            self.reduced_motion,
            self.reduced_transparency,
            self.glass_intensity.min(100),
            self.colored_window_controls,
            self.menu_bar_background,
            self.show_battery_percentage,
            self.show_menu_bar_sound,
            self.show_menu_bar_input
        );
        let tmp = path.with_extension("toml.tmp");
        std::fs::write(&tmp, content)?;
        std::fs::rename(&tmp, &path)?;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Theme {
    pub background: Color,
    pub panel: Color,
    pub sidebar: Color,
    pub highlight: Color,
    pub border: Color,
    pub separator: Color,
    pub text: Color,
    pub secondary: Color,
    pub tertiary: Color,
    pub accent: Color,
    pub accent_fill: Color,
    pub on_accent: Color,
    pub danger: Color,
    pub danger_fill: Color,
    pub success: Color,
    pub warning: Color,
}

impl Theme {
    pub fn current() -> Self {
        Self::for_mode(Appearance::current().mode)
    }

    pub const fn light() -> Self {
        Self::LIGHT
    }

    pub const fn dark() -> Self {
        Self::DARK
    }

    pub const fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::LIGHT,
            ThemeMode::Dark => Self::DARK,
        }
    }

    /// Translucent hairline separator matching macOS `separatorColor`.
    pub const fn separator_tint(self) -> (Color, u8) {
        if self.background.0 < 128 {
            (Color(255, 255, 255), 32)
        } else {
            (Color(0, 0, 0), 26)
        }
    }

    /// Settings uses a raised surface for its full window of grouped controls.
    pub const fn for_settings(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self {
                background: Color(245, 245, 245),
                panel: Color(255, 255, 255),
                ..Self::LIGHT
            },
            ThemeMode::Dark => Self {
                background: Color(42, 42, 42),
                ..Self::DARK
            },
        }
    }

    /// Text and status indicators that stay legible over the translucent menu tint.
    pub const fn for_status_popover(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self {
                secondary: Color(82, 82, 82),
                accent: Color(0, 106, 208),
                ..Self::LIGHT
            },
            ThemeMode::Dark => Self {
                secondary: Color(217, 217, 217),
                accent: Color(98, 188, 255),
                ..Self::DARK
            },
        }
    }

    pub fn is_dark(self) -> bool {
        self.background.relative_luminance() < 0.2
    }

    const LIGHT: Self = Self {
        background: Color(255, 255, 255),
        panel: Color(250, 250, 250),
        sidebar: Color(238, 238, 238),
        highlight: Color(255, 255, 255),
        border: Color(220, 220, 220),
        separator: Color(230, 230, 230),
        text: Color(26, 26, 26),
        secondary: Color(98, 98, 98),
        tertiary: Color(138, 138, 138),
        accent: Color(0, 136, 255),
        accent_fill: Color(0, 100, 225),
        on_accent: Color(255, 255, 255),
        danger: Color(255, 56, 60),
        danger_fill: Color(215, 38, 46),
        success: Color(52, 199, 89),
        warning: Color(255, 149, 0),
    };

    const DARK: Self = Self {
        background: Color(30, 30, 30),
        panel: Color(48, 48, 48),
        sidebar: Color(45, 45, 45),
        highlight: Color(62, 62, 62),
        border: Color(71, 71, 71),
        separator: Color(56, 56, 56),
        text: Color(242, 242, 242),
        secondary: Color(185, 185, 185),
        tertiary: Color(130, 130, 130),
        accent: Color(0, 145, 255),
        accent_fill: Color(0, 89, 209),
        on_accent: Color(255, 255, 255),
        danger: Color(255, 66, 69),
        danger_fill: Color(217, 44, 50),
        success: Color(48, 209, 88),
        warning: Color(255, 159, 10),
    };
}

fn read_appearance(path: &Path) -> Option<Appearance> {
    let text = std::fs::read_to_string(path).ok()?;
    let value = text.parse::<toml::Table>().ok()?;
    let mode = match value.get("theme").and_then(|v| v.as_str()) {
        Some("dark") => ThemeMode::Dark,
        Some("light") => ThemeMode::Light,
        _ => return None,
    };
    let reduced_motion = value
        .get("reduced_motion")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let reduced_transparency = value
        .get("reduced_transparency")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let glass_intensity = value
        .get("glass_intensity")
        .and_then(|v| v.as_integer())
        .map(|v| v.clamp(0, 100) as u8)
        .unwrap_or(50);
    let colored_window_controls = value
        .get("colored_window_controls")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let menu_bar_background = value
        .get("menu_bar_background")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let show_battery_percentage = value
        .get("show_battery_percentage")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let show_menu_bar_sound = value
        .get("show_menu_bar_sound")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let show_menu_bar_input = value
        .get("show_menu_bar_input")
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    Some(Appearance {
        mode,
        reduced_motion,
        reduced_transparency,
        glass_intensity,
        colored_window_controls,
        menu_bar_background,
        show_battery_percentage,
        show_menu_bar_sound,
        show_menu_bar_input,
    })
}

#[derive(Clone, Copy, Hash, PartialEq, Eq)]
pub enum Face {
    Interface,
    InterfaceMedium,
    InterfaceSemibold,
    Mono,
}

pub(crate) struct Fonts {
    sans: Font,
    sans_medium: std::cell::OnceCell<Option<Font>>,
    sans_semibold: std::cell::OnceCell<Option<Font>>,
    mono: std::cell::OnceCell<Font>,
    cache: HashMap<(Face, char, u16), (GlyphMetrics, Vec<u8>)>,
}

const SANS_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/inter/InterVariable.ttf",
    "/usr/share/fonts/inter/Inter.ttc",
    "/usr/share/fonts/noto/NotoSans-Regular.ttf",
];

const INTER_TTC_PATH: &str = "/usr/share/fonts/inter/Inter.ttc";
const INTER_TTC_MEDIUM_INDEX: u32 = 10;
const INTER_TTC_SEMIBOLD_INDEX: u32 = 12;

const MONO_CANDIDATES: &[&str] = &[
    "/usr/share/fonts/TTF/JetBrainsMono-Regular.ttf",
    "/usr/share/fonts/TTF/JetBrainsMonoNL-Regular.ttf",
    "/usr/share/fonts/noto/NotoSansMono-Regular.ttf",
];

impl Fonts {
    fn load_first(candidates: &[&str]) -> Result<Font, Error> {
        let mut last_err = None;
        for path_str in candidates {
            let path = Path::new(path_str);
            match std::fs::read(path) {
                Ok(bytes) => {
                    return Font::from_bytes(bytes, FontSettings::default())
                        .map_err(|error| format!("{path_str}: {error}").into());
                }
                Err(error) => {
                    last_err = Some(format!("{path_str}: {error}"));
                }
            }
        }
        Err(last_err
            .unwrap_or_else(|| "no font candidates".to_owned())
            .into())
    }

    fn load_ttc_face(index: u32) -> Option<Font> {
        let bytes = std::fs::read(INTER_TTC_PATH).ok()?;
        Font::from_bytes(
            bytes,
            FontSettings {
                collection_index: index,
                ..FontSettings::default()
            },
        )
        .ok()
    }

    pub(crate) fn load() -> Result<Self, Error> {
        Ok(Self {
            sans: Self::load_first(SANS_CANDIDATES)?,
            sans_medium: std::cell::OnceCell::new(),
            sans_semibold: std::cell::OnceCell::new(),
            mono: std::cell::OnceCell::new(),
            cache: HashMap::new(),
        })
    }

    fn font_for(&self, face: Face) -> &Font {
        match face {
            Face::Interface => &self.sans,
            Face::InterfaceMedium => self
                .sans_medium
                .get_or_init(|| Self::load_ttc_face(INTER_TTC_MEDIUM_INDEX))
                .as_ref()
                .unwrap_or(&self.sans),
            Face::InterfaceSemibold => self
                .sans_semibold
                .get_or_init(|| Self::load_ttc_face(INTER_TTC_SEMIBOLD_INDEX))
                .as_ref()
                .unwrap_or(&self.sans),
            Face::Mono => self.mono.get_or_init(|| {
                Self::load_first(MONO_CANDIDATES).unwrap_or_else(|_| self.sans.clone())
            }),
        }
    }

    fn has_semibold(&self) -> bool {
        self.sans_semibold
            .get_or_init(|| Self::load_ttc_face(INTER_TTC_SEMIBOLD_INDEX))
            .is_some()
    }
}

pub struct OffscreenSurface {
    pub width: i32,
    pub height: i32,
    pub scale: i32,
    pub pixels: Vec<u8>,
}

impl OffscreenSurface {
    pub fn save_png(&self, path: &Path) -> Result<(), Error> {
        save_png_bgra(path, self.width as u32, self.height as u32, &self.pixels)
    }
}

#[derive(Default)]
pub(crate) struct RenderScratch {
    sharp_rgb: Vec<u8>,
    ds_rgb: Vec<u8>,
    blur_tmp: Vec<u8>,
    blur_out: Vec<u8>,
    blur_pass_tmp: Vec<u8>,
    wallpaper_key: Option<(i32, i32, i32, i32, bool)>,
    wallpaper_bgra: Vec<u8>,
    shadow_buf: Vec<u8>,
    shadow_alpha: Vec<u8>,
    shadow_blur: Vec<u8>,
    shadow_tmp: Vec<u8>,
}

/// Reusable font & pixel scratch cache for zero-allocation multi-frame offscreen rendering.
pub struct FrameCache {
    fonts: Fonts,
    scratch: RenderScratch,
}

impl FrameCache {
    pub fn new() -> Result<Self, Error> {
        Ok(Self {
            fonts: Fonts::load()?,
            scratch: RenderScratch::default(),
        })
    }

    pub fn render_into<F>(
        &mut self,
        pixels: &mut [u8],
        logical_width: i32,
        logical_height: i32,
        scale: i32,
        draw: F,
    ) where
        F: FnOnce(&mut Canvas<'_>),
    {
        let scale = scale.clamp(1, 4);
        let width = logical_width.max(1) * scale;
        let height = logical_height.max(1) * scale;
        debug_assert_eq!(pixels.len(), (width as usize) * (height as usize) * 4);
        let mut canvas = Canvas::new(
            pixels,
            &mut self.fonts,
            &mut self.scratch,
            width,
            height,
            scale,
        );
        draw(&mut canvas);
    }

    pub fn render_offscreen<F>(
        &mut self,
        logical_width: i32,
        logical_height: i32,
        scale: i32,
        draw: F,
    ) -> OffscreenSurface
    where
        F: FnOnce(&mut Canvas<'_>),
    {
        let scale = scale.clamp(1, 4);
        let width = logical_width.max(1) * scale;
        let height = logical_height.max(1) * scale;
        let mut pixels = vec![0u8; (width as usize) * (height as usize) * 4];
        self.render_into(&mut pixels, logical_width, logical_height, scale, draw);
        OffscreenSurface {
            width,
            height,
            scale,
            pixels,
        }
    }
}

pub fn render_offscreen<F>(
    logical_width: i32,
    logical_height: i32,
    scale: i32,
    draw: F,
) -> Result<OffscreenSurface, Error>
where
    F: FnOnce(&mut Canvas<'_>),
{
    let mut cache = FrameCache::new()?;
    Ok(cache.render_offscreen(logical_width, logical_height, scale, draw))
}

pub struct WindowSidebar {
    pub width: i32,
    pub toolbar_scrolled: bool,
}

pub struct Canvas<'a> {
    pixels: &'a mut [u8],
    fonts: &'a mut Fonts,
    scratch: &'a mut RenderScratch,
    width: i32,
    height: i32,
    scale: i32,
    clip: Rect,
}

impl<'a> Canvas<'a> {
    pub(crate) fn new(
        pixels: &'a mut [u8],
        fonts: &'a mut Fonts,
        scratch: &'a mut RenderScratch,
        width: i32,
        height: i32,
        scale: i32,
    ) -> Self {
        Self {
            pixels,
            fonts,
            scratch,
            width,
            height,
            scale,
            clip: Rect(0, 0, width, height),
        }
    }

    pub fn logical_size(&self) -> (i32, i32) {
        (self.width / self.scale, self.height / self.scale)
    }

    /// Draws premultiplied BGRA pixels into a logical rectangle, clipped to the canvas.
    pub fn draw_pixels(&mut self, rect: Rect, size: (i32, i32), pixels: &[u8]) {
        let (w, h) = size;
        if rect.2 <= 0
            || rect.3 <= 0
            || w <= 0
            || h <= 0
            || (w as usize)
                .checked_mul(h as usize)
                .and_then(|n| n.checked_mul(4))
                != Some(pixels.len())
        {
            return;
        }
        let s = self.scale;
        let target = Rect(rect.0 * s, rect.1 * s, rect.2 * s, rect.3 * s);
        let clip = target.intersection(self.clip);
        let same_size = (target.2, target.3) == size;
        let x_step = w as f32 / target.2 as f32;
        let y_step = h as f32 / target.3 as f32;
        let pixel = |x, y| {
            let offset = (y as usize * w as usize + x as usize) * 4;
            &pixels[offset..offset + 4]
        };
        for y in clip.1..clip.1 + clip.3 {
            let py = ((y - target.1) as f32 + 0.5) * y_step - 0.5;
            let py = py.clamp(0.0, (h - 1) as f32);
            let y0 = py as i32;
            let y1 = (y0 + 1).min(h - 1);
            let wy = (py.fract() * 256.0).round() as u32;

            for x in clip.0..clip.0 + clip.2 {
                let to = ((y * self.width + x) * 4) as usize;
                let dst = &mut self.pixels[to..to + 4];
                let sample;
                let src = if same_size {
                    pixel(x - target.0, y - target.1)
                } else {
                    let px = ((x - target.0) as f32 + 0.5) * x_step - 0.5;
                    let px = px.clamp(0.0, (w - 1) as f32);
                    let x0 = px as i32;
                    let x1 = (x0 + 1).min(w - 1);
                    let wx = (px.fract() * 256.0).round() as u32;
                    let p00 = pixel(x0, y0);
                    let p10 = pixel(x1, y0);
                    let p01 = pixel(x0, y1);
                    let p11 = pixel(x1, y1);
                    sample = std::array::from_fn::<_, 4, _>(|channel| {
                        let top =
                            u32::from(p00[channel]) * (256 - wx) + u32::from(p10[channel]) * wx;
                        let bottom =
                            u32::from(p01[channel]) * (256 - wx) + u32::from(p11[channel]) * wx;
                        ((top * (256 - wy) + bottom * wy + 32768) / 65536) as u8
                    });
                    &sample
                };
                let inv = 255 - u16::from(src[3]);
                if inv == 0 {
                    dst.copy_from_slice(src);
                } else if src[3] != 0 {
                    for (out, src) in dst.iter_mut().zip(src.iter()) {
                        *out = (u16::from(*src) + (u16::from(*out) * inv + 127) / 255) as u8;
                    }
                }
            }
        }
    }

    pub fn clear_transparent(&mut self) {
        self.pixels.fill(0);
    }

    /// Restricts drawing to a logical rectangle, keeping coordinates relative to the window.
    pub fn with_clip(&mut self, Rect(x, y, w, h): Rect, draw: impl FnOnce(&mut Self)) {
        let previous = self.clip;
        let scale = self.scale;
        self.clip = previous.intersection(Rect(x * scale, y * scale, w * scale, h * scale));
        draw(self);
        self.clip = previous;
    }

    pub fn fill(&mut self, rect: Rect, color: Color) {
        let (x, y, w, h) = (
            rect.0 * self.scale,
            rect.1 * self.scale,
            rect.2 * self.scale,
            rect.3 * self.scale,
        );
        let Rect(x, y, w, h) = self.clip.intersection(Rect(x, y, w, h));
        if w == 0 || h == 0 {
            return;
        }
        let pixel = [color.2, color.1, color.0, 255];
        for row in y..y + h {
            let start = (row * self.width + x) as usize * 4;
            let end = start + w as usize * 4;
            for dst in self.pixels[start..end].as_chunks_mut::<4>().0 {
                *dst = pixel;
            }
        }
    }

    pub fn alpha_fill(&mut self, rect: Rect, color: Color, alpha: u8) {
        if alpha == 0 {
            return;
        }
        if alpha == 255 {
            self.fill(rect, color);
            return;
        }
        let (x, y, w, h) = (
            rect.0 * self.scale,
            rect.1 * self.scale,
            rect.2 * self.scale,
            rect.3 * self.scale,
        );
        self.alpha_fill_scaled(x, y, w, h, color, alpha);
    }

    fn alpha_fill_scaled(&mut self, x: i32, y: i32, w: i32, h: i32, color: Color, alpha: u8) {
        let Rect(x, y, w, h) = self.clip.intersection(Rect(x, y, w, h));
        if w == 0 || h == 0 {
            return;
        }
        let a = u16::from(alpha);
        let inv = 255 - a;
        let src = [u16::from(color.2), u16::from(color.1), u16::from(color.0)];
        for row in y..y + h {
            let start = (row * self.width + x) as usize * 4;
            let end = start + w as usize * 4;
            for dst in self.pixels[start..end].as_chunks_mut::<4>().0 {
                dst[0] = ((u16::from(dst[0]) * inv + src[0] * a + 127) / 255) as u8;
                dst[1] = ((u16::from(dst[1]) * inv + src[1] * a + 127) / 255) as u8;
                dst[2] = ((u16::from(dst[2]) * inv + src[2] * a + 127) / 255) as u8;
                dst[3] = ((u16::from(dst[3]) * inv + 255 * a + 127) / 255) as u8;
            }
        }
    }

    pub fn rounded(&mut self, rect: Rect, radius: i32, color: Color) {
        self.rounded_aa(rect, radius, color, 255);
    }

    pub fn alpha_rounded(&mut self, rect: Rect, radius: i32, color: Color, alpha: u8) {
        self.rounded_aa(rect, radius, color, alpha);
    }

    /// Anti-aliased rounded rectangle fill via exact signed distance field with horizontal span fast path.
    pub fn rounded_aa(&mut self, Rect(x, y, w, h): Rect, radius: i32, color: Color, alpha: u8) {
        if w <= 0 || h <= 0 || alpha == 0 {
            return;
        }
        let sx = x * self.scale;
        let sy = y * self.scale;
        let sw = w * self.scale;
        let sh = h * self.scale;
        let sr_i = radius.clamp(0, (w.min(h) / 2).max(0)) * self.scale;
        let sr = sr_i as f32;
        let half_w = sw as f32 * 0.5;
        let half_h = sh as f32 * 0.5;
        let src = [u16::from(color.2), u16::from(color.1), u16::from(color.0)];
        let base_a = f32::from(alpha);

        let y0 = sy.max(self.clip.1);
        let y1 = (sy + sh).min(self.clip.1 + self.clip.3);
        let x0 = sx.max(self.clip.0);
        let x1 = (sx + sw).min(self.clip.0 + self.clip.2);
        if x0 >= x1 || y0 >= y1 {
            return;
        }

        let inner_y0 = (sy + sr_i + 1).clamp(y0, y1);
        let inner_y1 = (sy + sh - sr_i - 1).clamp(y0, y1);
        let span_x0 = (sx + sr_i + 1).clamp(x0, x1);
        let span_x1 = (sx + sw - sr_i - 1).clamp(x0, x1);
        let mid_x0 = (sx + 1).clamp(x0, x1);
        let mid_x1 = (sx + sw - 1).clamp(x0, x1);
        let solid_pixel = [color.2, color.1, color.0, 255];

        for py in y0..y1 {
            let dy = ((py - sy) as f32 + 0.5 - half_h).abs();
            let in_mid_y = py >= inner_y0 && py < inner_y1;
            let (row_x0, row_x1, row_a) = if in_mid_y {
                (mid_x0, mid_x1, u16::from(alpha))
            } else {
                let row_cov = (0.5 - (dy - half_h)).clamp(0.0, 1.0);
                (span_x0, span_x1, (row_cov * base_a).round() as u16)
            };

            let row_off = (py * self.width) as usize;
            if row_x0 < row_x1 && row_a > 0 {
                let start = (row_off + row_x0 as usize) * 4;
                let end = (row_off + row_x1 as usize) * 4;
                if row_a == 255 {
                    for dst in self.pixels[start..end].as_chunks_mut::<4>().0 {
                        *dst = solid_pixel;
                    }
                } else {
                    let inv = 255 - row_a;
                    for dst in self.pixels[start..end].as_chunks_mut::<4>().0 {
                        dst[0] = ((u16::from(dst[0]) * inv + src[0] * row_a + 128) >> 8) as u8;
                        dst[1] = ((u16::from(dst[1]) * inv + src[1] * row_a + 128) >> 8) as u8;
                        dst[2] = ((u16::from(dst[2]) * inv + src[2] * row_a + 128) >> 8) as u8;
                        dst[3] = ((u16::from(dst[3]) * inv + 255 * row_a + 127) / 255) as u8;
                    }
                }
            }

            let left_end = if row_x0 < row_x1 { row_x0 } else { x1 };
            for px in x0..left_end {
                let dx = ((px - sx) as f32 + 0.5 - half_w).abs();
                let cov = (0.5 - sdf_box(dx, dy, half_w, half_h, sr)).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let a = (cov * base_a).round() as u16;
                if a == 0 {
                    continue;
                }
                let i = (row_off + px as usize) * 4;
                if a == 255 {
                    self.pixels[i..i + 4].copy_from_slice(&solid_pixel);
                } else {
                    let inv = 255 - a;
                    self.pixels[i] =
                        ((u16::from(self.pixels[i]) * inv + src[0] * a + 128) >> 8) as u8;
                    self.pixels[i + 1] =
                        ((u16::from(self.pixels[i + 1]) * inv + src[1] * a + 128) >> 8) as u8;
                    self.pixels[i + 2] =
                        ((u16::from(self.pixels[i + 2]) * inv + src[2] * a + 128) >> 8) as u8;
                    self.pixels[i + 3] =
                        ((u16::from(self.pixels[i + 3]) * inv + 255 * a + 127) / 255) as u8;
                }
            }
            if row_x0 < row_x1 {
                for px in row_x1..x1 {
                    let dx = ((px - sx) as f32 + 0.5 - half_w).abs();
                    let cov = (0.5 - sdf_box(dx, dy, half_w, half_h, sr)).clamp(0.0, 1.0);
                    if cov <= 0.0 {
                        continue;
                    }
                    let a = (cov * base_a).round() as u16;
                    if a == 0 {
                        continue;
                    }
                    let i = (row_off + px as usize) * 4;
                    if a == 255 {
                        self.pixels[i..i + 4].copy_from_slice(&solid_pixel);
                    } else {
                        let inv = 255 - a;
                        self.pixels[i] =
                            ((u16::from(self.pixels[i]) * inv + src[0] * a + 128) >> 8) as u8;
                        self.pixels[i + 1] =
                            ((u16::from(self.pixels[i + 1]) * inv + src[1] * a + 128) >> 8) as u8;
                        self.pixels[i + 2] =
                            ((u16::from(self.pixels[i + 2]) * inv + src[2] * a + 128) >> 8) as u8;
                        self.pixels[i + 3] =
                            ((u16::from(self.pixels[i + 3]) * inv + 255 * a + 127) / 255) as u8;
                    }
                }
            }
        }
    }

    pub fn stroke_rounded(&mut self, rect: Rect, radius: i32, thickness: i32, color: Color) {
        self.alpha_stroke_rounded(rect, radius, thickness, color, 255);
    }

    pub fn alpha_stroke_rounded(
        &mut self,
        Rect(x, y, w, h): Rect,
        radius: i32,
        thickness: i32,
        color: Color,
        alpha: u8,
    ) {
        if w <= 0 || h <= 0 || thickness <= 0 || alpha == 0 {
            return;
        }
        let sx = x * self.scale;
        let sy = y * self.scale;
        let sw = w * self.scale;
        let sh = h * self.scale;
        let t_i = thickness * self.scale;
        let t = t_i as f32;
        let sr_i = radius.clamp(0, (w.min(h) / 2).max(0)) * self.scale;
        let r = sr_i as f32;
        let half_w = sw as f32 * 0.5;
        let half_h = sh as f32 * 0.5;
        let src = [u16::from(color.2), u16::from(color.1), u16::from(color.0)];
        let base_a = f32::from(alpha);

        let y0 = sy.max(self.clip.1);
        let y1 = (sy + sh).min(self.clip.1 + self.clip.3);
        let x0 = sx.max(self.clip.0);
        let x1 = (sx + sw).min(self.clip.0 + self.clip.2);
        if x0 >= x1 || y0 >= y1 {
            return;
        }

        let band = t_i + 2;
        let span_x0 = (sx + sr_i + 1).clamp(x0, x1);
        let span_x1 = (sx + sw - sr_i - 1).clamp(x0, x1);
        let in_x0 = (sx + band).clamp(x0, x1);
        let in_x1 = (sx + sw - band).clamp(x0, x1);
        let in_y0 = (sy + sr_i + band).clamp(y0, y1);
        let in_y1 = (sy + sh - sr_i - band).clamp(y0, y1);

        for py in y0..y1 {
            let dy = ((py - sy) as f32 + 0.5 - half_h).abs();
            let row_off = (py * self.width) as usize;
            let in_mid_y = py >= in_y0 && py < in_y1 && in_x0 < in_x1;
            let mut px = x0;
            while px < x1 {
                if in_mid_y && px >= in_x0 && px < in_x1 {
                    px = in_x1;
                    continue;
                }
                if !in_mid_y && span_x0 < span_x1 && px >= span_x0 && px < span_x1 {
                    let sdf = dy - half_h;
                    if sdf <= 0.5 && sdf >= -t - 0.5 {
                        let outer = (0.5 - sdf).clamp(0.0, 1.0);
                        let inner = (sdf + t + 0.5).clamp(0.0, 1.0);
                        let cov = (outer.min(inner) * base_a).round() as u16;
                        if cov > 0 {
                            let inv = 255 - cov;
                            let start = (row_off + px as usize) * 4;
                            let end = (row_off + span_x1 as usize) * 4;
                            for dst in self.pixels[start..end].as_chunks_mut::<4>().0 {
                                dst[0] =
                                    ((u16::from(dst[0]) * inv + src[0] * cov + 127) / 255) as u8;
                                dst[1] =
                                    ((u16::from(dst[1]) * inv + src[1] * cov + 127) / 255) as u8;
                                dst[2] =
                                    ((u16::from(dst[2]) * inv + src[2] * cov + 127) / 255) as u8;
                                dst[3] = ((u16::from(dst[3]) * inv + 255 * cov + 127) / 255) as u8;
                            }
                        }
                    }
                    px = span_x1;
                    continue;
                }
                let dx = ((px as f32 + 0.5) - (sx as f32 + half_w)).abs();
                let sdf = sdf_box(dx, dy, half_w, half_h, r);
                if sdf <= 0.5 && sdf >= -t - 0.5 {
                    let outer = (0.5 - sdf).clamp(0.0, 1.0);
                    let inner = (sdf + t + 0.5).clamp(0.0, 1.0);
                    let cov = (outer.min(inner) * base_a).round() as u16;
                    if cov > 0 {
                        let i = (row_off + px as usize) * 4;
                        let inv = 255 - cov;
                        self.pixels[i] =
                            ((u16::from(self.pixels[i]) * inv + src[0] * cov + 127) / 255) as u8;
                        self.pixels[i + 1] =
                            ((u16::from(self.pixels[i + 1]) * inv + src[1] * cov + 127) / 255)
                                as u8;
                        self.pixels[i + 2] =
                            ((u16::from(self.pixels[i + 2]) * inv + src[2] * cov + 127) / 255)
                                as u8;
                        self.pixels[i + 3] =
                            ((u16::from(self.pixels[i + 3]) * inv + 255 * cov + 127) / 255) as u8;
                    }
                }
                px += 1;
            }
        }
    }

    /// Colored circular window control ("traffic light") button:
    /// 14px flat circular fill, inset 0.5px `#000000@12%` rim,
    /// and 14x14 rounded-cap hover glyphs (`#000000@60%`).
    #[allow(clippy::too_many_arguments)]
    pub fn traffic_light(
        &mut self,
        rect: Rect,
        fill: Color,
        fill_alpha: u8,
        rim_alpha: u8,
        glyph_col: Color,
        glyph_alpha: u8,
        glyph: Option<u8>,
    ) {
        let scale = self.scale as f32;
        let radius = rect.2.min(rect.3) as f32 * 0.5;
        if radius <= 0.0 {
            return;
        }
        let cx = rect.0 as f32 + rect.2 as f32 * 0.5;
        let cy = rect.1 as f32 + rect.3 as f32 * 0.5;
        let bounds = self.clip.intersection(Rect(
            (rect.0 - 1) * self.scale,
            (rect.1 - 1) * self.scale,
            (rect.2 + 2) * self.scale,
            (rect.3 + 2) * self.scale,
        ));
        if bounds.2 == 0 || bounds.3 == 0 {
            return;
        }
        // Map dot-local coordinates into the 14x14 glyph viewBox.
        let svg_scale = 14.0 / (radius * 2.0);
        let rim_width = 0.5_f32;

        for py in bounds.1..bounds.1 + bounds.3 {
            let ly = (py as f32 + 0.5) / scale - cy;
            for px in bounds.0..bounds.0 + bounds.2 {
                let lx = (px as f32 + 0.5) / scale - cx;
                let dist = lx.hypot(ly) - radius;
                let fill_cov = (0.5 - dist * scale).clamp(0.0, 1.0);
                if fill_cov <= 0.0 {
                    continue;
                }
                if fill_alpha > 0 {
                    let a = (fill_cov * f32::from(fill_alpha)).round() as u8;
                    if a > 0 {
                        self.alpha_fill_scaled(px, py, 1, 1, fill, a);
                    }
                }

                // Inset 0.5px `#000000@12%` circular rim.
                if rim_alpha > 0 {
                    let inner_cov = (0.5 - (dist + rim_width) * scale).clamp(0.0, 1.0);
                    let ring = (fill_cov - inner_cov).clamp(0.0, 1.0);
                    if ring > 0.0 {
                        let a = (ring * f32::from(rim_alpha)).round() as u8;
                        if a > 0 {
                            self.alpha_fill_scaled(px, py, 1, 1, Color(0, 0, 0), a);
                        }
                    }
                }

                // 14x14 rounded-cap hover glyphs.
                if let Some(kind) = glyph
                    && glyph_alpha > 0
                {
                    let sx = lx * svg_scale + 7.0;
                    let sy = ly * svg_scale + 7.0;
                    let g_dist = window_control_glyph_sdf(kind, sx, sy) / svg_scale;
                    let g_cov = (0.5 - g_dist * scale).clamp(0.0, 1.0).min(fill_cov);
                    if g_cov > 0.0 {
                        let a = (g_cov * f32::from(glyph_alpha)).round() as u8;
                        if a > 0 {
                            self.alpha_fill_scaled(px, py, 1, 1, glyph_col, a);
                        }
                    }
                }
            }
        }
    }

    /// Default circular glass plate window control with always-visible centered glyph.
    #[allow(clippy::too_many_arguments)]
    pub fn window_control_plate(
        &mut self,
        rect: Rect,
        glyph: u8,
        dark: bool,
        active: bool,
        enabled: bool,
        hovered: bool,
        pressed: bool,
    ) {
        const DARK_TOP_LIGHT: [(f32, f32); 13] = [
            (0.25, 58.0),
            (0.75, 38.0),
            (1.25, 14.0),
            (1.75, 11.0),
            (2.25, 8.0),
            (2.75, 7.0),
            (3.25, 5.5),
            (3.75, 4.5),
            (4.25, 3.0),
            (5.25, 3.0),
            (6.25, 2.0),
            (7.25, 1.0),
            (8.0, 0.0),
        ];
        const DARK_BOTTOM_LIGHT: [(f32, f32); 11] = [
            (0.25, 82.0),
            (0.75, 41.0),
            (1.25, 11.0),
            (1.75, 9.0),
            (2.25, 7.0),
            (2.75, 5.0),
            (3.25, 4.0),
            (3.75, 3.0),
            (4.25, 2.0),
            (6.25, 1.0),
            (8.0, 0.0),
        ];
        const LIGHT_SPECULAR: [(f32, f32); 10] = [
            (0.0, 1.0),
            (0.035, 1.0),
            (0.07, 0.5),
            (0.12, 0.25),
            (0.25, 0.0),
            (0.85, 0.0),
            (0.93, 0.3),
            (0.955, 0.6),
            (0.97, 1.0),
            (1.0, 1.0),
        ];

        let scale = self.scale as f32;
        let side = rect.2.min(rect.3) as f32;
        let radius = side * 0.5;
        if radius <= 0.0 {
            return;
        }
        let cx = rect.0 as f32 + rect.2 as f32 * 0.5;
        let cy = rect.1 as f32 + rect.3 as f32 * 0.5;
        let margin = if dark { 2 } else { 5 };
        let bounds = self.clip.intersection(Rect(
            (rect.0 - margin) * self.scale,
            (rect.1 - margin) * self.scale,
            (rect.2 + margin * 2) * self.scale,
            (rect.3 + margin * 2) * self.scale,
        ));
        if bounds.2 == 0 || bounds.3 == 0 {
            return;
        }

        let opacity = if enabled { 1.0_f32 } else { 0.35_f32 };
        let body = if dark { 0.25_f32 } else { 1.0_f32 };
        let lit = enabled && (hovered || pressed);
        let overlay = if lit {
            if pressed { 0.08_f32 } else { 0.04_f32 }
        } else {
            0.0
        };
        let overlay_col = if dark {
            Color(255, 255, 255)
        } else {
            Color(0, 0, 0)
        };
        let ink = if dark {
            Color(255, 255, 255)
        } else {
            Color(12, 12, 12)
        };
        let ink_alpha = if active || hovered { 1.0_f32 } else { 0.5_f32 } * opacity;
        let line_w = 0.5 * scale;
        let shadow_sigma = side * 0.1;
        let shadow_dy = side * 0.06;
        let svg_scale = 22.0 / side;

        for py in bounds.1..bounds.1 + bounds.3 {
            let ly = (py as f32 + 0.5) / scale - cy;
            let v = ((ly + radius) / side).clamp(0.0, 1.0);
            let v_a = if v <= 0.3 {
                0.0
            } else if v >= 0.75 {
                body * 0.32
            } else {
                body * 0.32 * (v - 0.3) / 0.45
            };
            let spec_a = if dark {
                0.0
            } else {
                interp_stops(&LIGHT_SPECULAR, v)
            };
            let light_rim_a = if v < 0.5 {
                0.10 + (0.32 - 0.10) * (v / 0.5)
            } else {
                0.32 + (0.14 - 0.32) * ((v - 0.5) / 0.5)
            };

            for px in bounds.0..bounds.0 + bounds.2 {
                let lx = (px as f32 + 0.5) / scale - cx;
                let r_len = lx.hypot(ly);
                let dist_dev = (r_len - radius) * scale;
                let fill_cov = (0.5 - dist_dev).clamp(0.0, 1.0);
                let upright = if r_len > 1e-4 {
                    (ly * ly) / (r_len * r_len)
                } else {
                    0.0
                };

                // Light mode faint downward outer shadow before plate body.
                if !dark {
                    let s_dist = lx.hypot(ly - shadow_dy) - radius;
                    if s_dist < shadow_sigma * 3.0 {
                        let shadow_cov = 1.0 / (1.0 + (1.6 * s_dist / shadow_sigma).exp());
                        let a = (shadow_cov * 0.04 * opacity * 255.0).round() as u8;
                        if a > 0 {
                            self.alpha_fill_scaled(px, py, 1, 1, Color(0, 0, 0), a);
                        }
                    }
                }

                if fill_cov > 0.0 {
                    let u = ((lx + radius) / side).clamp(0.0, 1.0);
                    let h_a = body * (0.04 + 0.16 * (1.0 - (2.0 * u - 1.0).abs()));
                    let mut white_a = h_a + v_a * (1.0 - h_a);
                    if !dark {
                        white_a += spec_a * (1.0 - white_a);
                    }
                    let wa = (white_a * fill_cov * opacity * 255.0).round() as u8;
                    if wa > 0 {
                        self.alpha_fill_scaled(px, py, 1, 1, Color(255, 255, 255), wa);
                    }
                    if overlay > 0.0 {
                        let oa = (overlay * fill_cov * opacity * 255.0).round() as u8;
                        if oa > 0 {
                            self.alpha_fill_scaled(px, py, 1, 1, overlay_col, oa);
                        }
                    }
                }

                // Edge lighting & rim.
                if dark {
                    let depth = (-dist_dev).max(0.0) / scale;
                    if fill_cov > 0.0 && depth < 8.0 {
                        let table = if v < 0.5 {
                            &DARK_TOP_LIGHT[..]
                        } else {
                            &DARK_BOTTOM_LIGHT[..]
                        };
                        let add = (fill_cov * upright * interp_stops(table, depth) * opacity)
                            .round() as u8;
                        if add > 0 {
                            let i = (py * self.width + px) as usize * 4;
                            self.pixels[i] = self.pixels[i].saturating_add(add);
                            self.pixels[i + 1] = self.pixels[i + 1].saturating_add(add);
                            self.pixels[i + 2] = self.pixels[i + 2].saturating_add(add);
                            self.pixels[i + 3] = self.pixels[i + 3].saturating_add(add);
                        }
                    }
                    let band =
                        ((dist_dev + 0.5).min(line_w) - (dist_dev - 0.5).max(0.0)).clamp(0.0, 1.0);
                    let la = (band * 0.65 * (1.0 - upright) * opacity * 255.0).round() as u8;
                    if la > 0 {
                        self.alpha_fill_scaled(px, py, 1, 1, Color(0, 0, 0), la);
                    }
                } else {
                    let band =
                        ((dist_dev + 0.5).min(0.0) - (dist_dev - 0.5).max(-line_w)).clamp(0.0, 1.0);
                    let ra = (band * light_rim_a * opacity * 255.0).round() as u8;
                    if ra > 0 {
                        self.alpha_fill_scaled(px, py, 1, 1, Color(0, 0, 0), ra);
                    }
                }

                // Always-visible centered 14x14 vector glyph.
                if fill_cov > 0.0 && lx.abs() <= 8.0 && ly.abs() <= 8.0 {
                    let sx = lx * svg_scale + 7.0;
                    let sy = ly * svg_scale + 7.0;
                    let g_dist = window_control_glyph_sdf(glyph, sx, sy) / svg_scale;
                    let g_cov = (0.5 - g_dist * scale).clamp(0.0, 1.0);
                    if g_cov > 0.0 {
                        let a = (g_cov * ink_alpha * 255.0).round() as u8;
                        if a > 0 {
                            self.alpha_fill_scaled(px, py, 1, 1, ink, a);
                        }
                    }
                }
            }
        }
    }

    pub fn circle(&mut self, cx: i32, cy: i32, radius: i32, color: Color) {
        if radius <= 0 {
            return;
        }
        let scx = cx * self.scale;
        let scy = cy * self.scale;
        let sr = (radius * self.scale) as f32;
        let r_ceil = radius * self.scale + 1;
        let src = [u16::from(color.2), u16::from(color.1), u16::from(color.0)];
        for py in (scy - r_ceil).max(self.clip.1)..(scy + r_ceil + 1).min(self.clip.1 + self.clip.3)
        {
            let dy = py as f32 + 0.5 - scy as f32;
            for px in
                (scx - r_ceil).max(self.clip.0)..(scx + r_ceil + 1).min(self.clip.0 + self.clip.2)
            {
                let dx = px as f32 + 0.5 - scx as f32;
                let dist = (dx * dx + dy * dy).sqrt();
                let cov = ((sr + 0.5 - dist).clamp(0.0, 1.0) * 255.0).round() as u16;
                if cov > 0 {
                    let i = (py * self.width + px) as usize * 4;
                    let inv = 255 - cov;
                    for (dst, c) in self.pixels[i..i + 3].iter_mut().zip(src) {
                        *dst = ((u16::from(*dst) * inv + c * cov + 127) / 255) as u8;
                    }
                }
            }
        }
    }

    /// Antialiased filled circle in logical float coordinates with alpha compositing.
    pub fn circle_aa(&mut self, cx: f32, cy: f32, radius: f32, color: Color, alpha: u8) {
        if radius <= 0.0 || alpha == 0 {
            return;
        }
        let scale = self.scale as f32;
        let scx = cx * scale;
        let scy = cy * scale;
        let sr = radius * scale;
        let r_ceil = sr.ceil() as i32 + 1;
        let y0 = ((scy.floor() as i32) - r_ceil).max(self.clip.1);
        let y1 = ((scy.ceil() as i32) + r_ceil + 1).min(self.clip.1 + self.clip.3);
        let x0 = ((scx.floor() as i32) - r_ceil).max(self.clip.0);
        let x1 = ((scx.ceil() as i32) + r_ceil + 1).min(self.clip.0 + self.clip.2);
        for py in y0..y1 {
            let dy = py as f32 + 0.5 - scy;
            for px in x0..x1 {
                let dx = px as f32 + 0.5 - scx;
                let cov = (sr + 0.5 - dx.hypot(dy)).clamp(0.0, 1.0);
                let a = (cov * f32::from(alpha)).round() as u8;
                if a > 0 {
                    self.alpha_fill_scaled(px, py, 1, 1, color, a);
                }
            }
        }
    }

    /// Antialiased rounded-cap line segment in logical float coordinates.
    #[allow(clippy::too_many_arguments)]
    pub fn capsule_line_aa(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thickness: f32,
        color: Color,
        alpha: u8,
    ) {
        if thickness <= 0.0 || alpha == 0 {
            return;
        }
        let scale = self.scale as f32;
        let ax = x0 * scale;
        let ay = y0 * scale;
        let bx = x1 * scale;
        let by = y1 * scale;
        let half = thickness * scale * 0.5;
        let pad = half.ceil() as i32 + 2;
        let min_x = (ax.min(bx).floor() as i32 - pad).max(self.clip.0);
        let max_x = (ax.max(bx).ceil() as i32 + pad + 1).min(self.clip.0 + self.clip.2);
        let min_y = (ay.min(by).floor() as i32 - pad).max(self.clip.1);
        let max_y = (ay.max(by).ceil() as i32 + pad + 1).min(self.clip.1 + self.clip.3);
        let abx = bx - ax;
        let aby = by - ay;
        let ab_len2 = abx * abx + aby * aby;
        for py in min_y..max_y {
            let fy = py as f32 + 0.5 - ay;
            for px in min_x..max_x {
                let fx = px as f32 + 0.5 - ax;
                let t = if ab_len2 > 1e-6 {
                    ((fx * abx + fy * aby) / ab_len2).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let dist = (fx - abx * t).hypot(fy - aby * t) - half;
                let cov = (0.5 - dist).clamp(0.0, 1.0);
                let a = (cov * f32::from(alpha)).round() as u8;
                if a > 0 {
                    self.alpha_fill_scaled(px, py, 1, 1, color, a);
                }
            }
        }
    }

    /// Draws an RGBA image scaled to fit inside a smooth antialiased rounded rect.
    pub fn rounded_image(&mut self, rect: Rect, radius: i32, image: &AppIconImage) {
        self.rounded_rgba(
            rect,
            radius,
            (image.width(), image.height()),
            image.premul_rgba(),
        );
    }

    /// Draws an RGBA icon image centered and aspect-ratio-preserved (contain-fit) inside `rect`.
    pub fn icon_image(&mut self, rect: Rect, image: &AppIconImage) {
        let (iw, ih) = (image.width(), image.height());
        if rect.2 <= 0 || rect.3 <= 0 || iw == 0 || ih == 0 {
            return;
        }
        let scale_fit = (rect.2 as f32 / iw as f32).min(rect.3 as f32 / ih as f32);
        let draw_w = (iw as f32 * scale_fit).round().max(1.0) as i32;
        let draw_h = (ih as f32 * scale_fit).round().max(1.0) as i32;
        let dst = Rect(
            rect.0 + (rect.2 - draw_w) / 2,
            rect.1 + (rect.3 - draw_h) / 2,
            draw_w,
            draw_h,
        );
        self.blit_premul_rgba(dst, 0, (iw, ih), image.premul_rgba(), (0.0, 0.0, iw as f32, ih as f32));
    }

    pub fn wallpaper_preview(&mut self, rect: Rect, image: &crate::wallpaper::WallpaperImage) {
        self.rounded_rgba(rect, Metrics::RADIUS_CARD, image.size(), image.rgba());
    }

    /// Draws a `WallpaperImage` centered and aspect-ratio-preserved (contain-fit) inside `rect`.
    pub fn image_contain(
        &mut self,
        rect: Rect,
        radius: i32,
        image: &crate::wallpaper::WallpaperImage,
    ) {
        let (sw, sh) = image.size();
        if rect.2 <= 0 || rect.3 <= 0 || sw == 0 || sh == 0 {
            return;
        }
        let rw = rect.2 as f64;
        let rh = rect.3 as f64;
        let iw = f64::from(sw);
        let ih = f64::from(sh);
        let scale = (rw / iw).min(rh / ih);
        let dw = (iw * scale).round().clamp(1.0, rw) as i32;
        let dh = (ih * scale).round().clamp(1.0, rh) as i32;
        let dx = rect.0 + (rect.2 - dw) / 2;
        let dy = rect.1 + (rect.3 - dh) / 2;
        self.blit_premul_rgba(
            Rect(dx, dy, dw, dh),
            radius,
            (sw, sh),
            image.rgba(),
            (0.0, 0.0, sw as f32, sh as f32),
        );
    }

    pub fn wallpaper_preview_rounded(
        &mut self,
        rect: Rect,
        radius: i32,
        image: &crate::wallpaper::WallpaperImage,
    ) {
        self.rounded_rgba(rect, radius, image.size(), image.rgba());
    }

    pub fn wallpaper_cover(&mut self, rect: Rect, image: &crate::wallpaper::WallpaperImage) {
        self.rounded_rgba(rect, 0, image.size(), image.rgba());
    }

    fn rounded_rgba(&mut self, rect: Rect, radius: i32, (width, height): (u32, u32), rgba: &[u8]) {
        if rect.2 <= 0 || rect.3 <= 0 || width == 0 || height == 0 {
            return;
        }
        let (crop_x, crop_y, crop_w, crop_h) = crate::wallpaper::cover_crop(
            (f64::from(width), f64::from(height)),
            (f64::from(rect.2), f64::from(rect.3)),
        );
        self.blit_premul_rgba(
            rect,
            radius,
            (width, height),
            rgba,
            (crop_x as f32, crop_y as f32, crop_w as f32, crop_h as f32),
        );
    }

    fn blit_premul_rgba(
        &mut self,
        rect: Rect,
        radius: i32,
        (width, height): (u32, u32),
        rgba: &[u8],
        (crop_x, crop_y, crop_w, crop_h): (f32, f32, f32, f32),
    ) {
        if rect.2 <= 0 || rect.3 <= 0 || width == 0 || height == 0 {
            return;
        }
        let scale = self.scale;
        let bounds = self.clip.intersection(Rect(
            rect.0 * scale,
            rect.1 * scale,
            rect.2 * scale,
            rect.3 * scale,
        ));
        if bounds.2 == 0 || bounds.3 == 0 {
            return;
        }
        let fscale = scale as f32;
        let half_w = rect.2 as f32 * 0.5;
        let half_h = rect.3 as f32 * 0.5;
        let cx = rect.0 as f32 + half_w;
        let cy = rect.1 as f32 + half_h;
        let rad = (radius.min(rect.2 / 2).min(rect.3 / 2).max(0)) as f32;
        let iw = width as usize;
        let ih = height as usize;

        for py in bounds.1..bounds.1 + bounds.3 {
            let wy = (py as f32 + 0.5) / fscale;
            let ry = (wy - cy).abs();
            let v = ((wy - rect.1 as f32) / rect.3.max(1) as f32).clamp(0.0, 1.0);
            let sy = (crop_y + v * crop_h - 0.5).clamp(0.0, (ih - 1) as f32);
            let y0 = sy.floor() as usize;
            let y1 = (y0 + 1).min(ih - 1);
            let fy = sy - y0 as f32;

            for px in bounds.0..bounds.0 + bounds.2 {
                let wx = (px as f32 + 0.5) / fscale;
                let cov = if rad <= 0.0 {
                    1.0
                } else {
                    let rx = (wx - cx).abs();
                    let d = sdf_box(rx, ry, half_w, half_h, rad);
                    (0.5 - d * fscale).clamp(0.0, 1.0)
                };
                if cov <= 0.0 {
                    continue;
                }
                let u = ((wx - rect.0 as f32) / rect.2.max(1) as f32).clamp(0.0, 1.0);
                let sx = (crop_x + u * crop_w - 0.5).clamp(0.0, (iw - 1) as f32);
                let x0 = sx.floor() as usize;
                let x1 = (x0 + 1).min(iw - 1);
                let fx = sx - x0 as f32;

                let sample = |x: usize, y: usize| {
                    let i = (y * iw + x) * 4;
                    (
                        f32::from(rgba[i]),
                        f32::from(rgba[i + 1]),
                        f32::from(rgba[i + 2]),
                        f32::from(rgba[i + 3]),
                    )
                };
                let c00 = sample(x0, y0);
                let c10 = sample(x1, y0);
                let c01 = sample(x0, y1);
                let c11 = sample(x1, y1);
                let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
                let r = mix(mix(c00.0, c10.0, fx), mix(c01.0, c11.0, fx), fy);
                let g = mix(mix(c00.1, c10.1, fx), mix(c01.1, c11.1, fx), fy);
                let b = mix(mix(c00.2, c10.2, fx), mix(c01.2, c11.2, fx), fy);
                let a = mix(mix(c00.3, c10.3, fx), mix(c01.3, c11.3, fx), fy);
                let out_a = (cov * a).clamp(0.0, 255.0).round() as u8;
                if out_a > 0 {
                    let unpremul = |c: f32| {
                        if a > 1.0 {
                            (c * 255.0 / a).clamp(0.0, 255.0).round() as u8
                        } else {
                            0
                        }
                    };
                    self.alpha_fill_scaled(
                        px,
                        py,
                        1,
                        1,
                        Color(unpremul(r), unpremul(g), unpremul(b)),
                        out_a,
                    );
                }
            }
        }
    }

    pub fn shadow(&mut self, rect: Rect, radius: i32, theme: Theme) {
        self.shadow_level_inner(rect, radius, ShadowLevel::Medium, 1.0, theme, false);
    }

    /// Single-pass analytical SDF dual-layer soft shadow (contact + ambient) with zero step banding.
    pub fn shadow_level(
        &mut self,
        rect: Rect,
        radius: i32,
        level: ShadowLevel,
        intensity: f32,
        theme: Theme,
    ) {
        self.shadow_level_inner(rect, radius, level, intensity, theme, false);
    }

    fn shadow_level_inner(
        &mut self,
        Rect(x, y, w, h): Rect,
        radius: i32,
        level: ShadowLevel,
        intensity: f32,
        theme: Theme,
        skip_interior: bool,
    ) {
        if w <= 0 || h <= 0 || level == ShadowLevel::None || intensity <= 0.01 {
            return;
        }
        let dark = theme.is_dark();
        let (con_y, con_blur, con_alpha, amb_y, amb_blur, amb_alpha) = match level {
            ShadowLevel::None => return,
            ShadowLevel::Subtle => (
                1,
                3,
                if dark { 28.0 } else { 16.0 },
                if dark { 4 } else { 3 },
                if dark { 12 } else { 10 },
                if dark { 26.0 } else { 10.0 },
            ),
            ShadowLevel::Medium => (
                if dark { 2 } else { 1 },
                if dark { 5 } else { 4 },
                if dark { 38.0 } else { 14.0 },
                if dark { 8 } else { 6 },
                if dark { 22 } else { 18 },
                if dark { 58.0 } else { 20.0 },
            ),
            ShadowLevel::Overlay => (
                2,
                if dark { 6 } else { 5 },
                if dark { 48.0 } else { 18.0 },
                if dark { 14 } else { 12 },
                if dark { 38 } else { 34 },
                if dark { 96.0 } else { 32.0 },
            ),
        };
        let sx = x * self.scale;
        let sy = y * self.scale;
        let sw = w * self.scale;
        let sh = h * self.scale;
        let sr_i = radius.clamp(0, (w.min(h) / 2).max(0)) * self.scale;
        let sr = sr_i as f32;
        let half_w = sw as f32 * 0.5;
        let half_h = sh as f32 * 0.5;
        let con_off_y = (con_y * self.scale) as f32;
        let amb_off_y = (amb_y * self.scale) as f32;
        let con_blur_f = (con_blur * self.scale) as f32;
        let amb_blur_f = (amb_blur * self.scale) as f32;
        let con_reach = (con_blur_f * 1.25).ceil() as i32;
        let amb_reach = (amb_blur_f * 1.25).ceil() as i32;
        let scale_intensity = intensity.clamp(0.0, 1.0);

        let x0 = (sx - amb_reach).max(self.clip.0);
        let x1 = (sx + sw + amb_reach).min(self.clip.0 + self.clip.2);
        let y0 = (sy + amb_y * self.scale - amb_reach)
            .min(sy + con_y * self.scale - con_reach)
            .max(self.clip.1);
        let y1 = (sy + sh + amb_y * self.scale + amb_reach)
            .max(sy + sh + con_y * self.scale + con_reach)
            .min(self.clip.1 + self.clip.3);
        if x0 >= x1 || y0 >= y1 {
            return;
        }

        let con_x0 = (sx - con_reach).max(x0);
        let con_x1 = (sx + sw + con_reach).min(x1);
        let con_y0 = (sy + con_y * self.scale - con_reach).max(y0);
        let con_y1 = (sy + sh + con_y * self.scale + con_reach).min(y1);

        let span_x0 = (sx + sr_i).clamp(x0, x1);
        let span_x1 = (sx + sw - sr_i).clamp(x0, x1);
        let has_center_span = span_x0 < span_x1;

        let occ_pad = self.scale;
        let occ_x0 = (sx + occ_pad).clamp(x0, x1);
        let occ_x1 = (sx + sw - occ_pad).clamp(x0, x1);
        let occ_y0 = (sy + sr_i + occ_pad).clamp(y0, y1);
        let occ_y1 = (sy + sh - sr_i - occ_pad).clamp(y0, y1);
        let can_skip = skip_interior && occ_x0 < occ_x1 && occ_y0 < occ_y1;

        let center_x = sx as f32 + half_w;
        let self_center_y = sy as f32 + half_h;
        let con_center_y = sy as f32 + con_off_y + half_h;
        let amb_center_y = sy as f32 + amb_off_y + half_h;
        let inv_amb = 1.0 / (amb_blur_f * 1.25);
        let inv_con = 1.0 / (con_blur_f * 1.25);

        let eval_alpha = |d_amb: f32, d_con: f32, eval_con: bool| -> u16 {
            let t_amb = ((amb_blur_f - d_amb) * inv_amb).clamp(0.0, 1.0);
            let a_amb = if t_amb > 0.0 {
                let s = t_amb * t_amb * (3.0 - 2.0 * t_amb);
                amb_alpha * scale_intensity * s * s
            } else {
                0.0
            };
            let a_con = if eval_con {
                let t_con = ((con_blur_f - d_con) * inv_con).clamp(0.0, 1.0);
                if t_con > 0.0 {
                    let s = t_con * t_con * (3.0 - 2.0 * t_con);
                    con_alpha * scale_intensity * s * s
                } else {
                    0.0
                }
            } else {
                0.0
            };
            (a_amb + a_con * (1.0 - a_amb / 255.0))
                .clamp(0.0, 255.0)
                .round() as u16
        };

        for py in y0..y1 {
            let py_f = py as f32 + 0.5;
            let dy_self = (py_f - self_center_y).abs();
            let dy_amb = (py_f - amb_center_y).abs();
            let in_con_y = py >= con_y0 && py < con_y1;
            let dy_con = (py_f - con_center_y).abs();
            let row_skip = can_skip && py >= occ_y0 && py < occ_y1;
            let row_base = (py * self.width) as usize;
            let span_outside = if skip_interior {
                ((dy_self - half_h) + 0.5).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let span_total = if !row_skip && has_center_span && span_outside > 0.0 {
                let raw = eval_alpha(dy_amb - half_h, dy_con - half_h, in_con_y);
                (f32::from(raw) * span_outside).round() as u16
            } else {
                0
            };

            let mut px = x0;
            while px < x1 {
                if row_skip && px >= occ_x0 && px < occ_x1 {
                    px = occ_x1;
                    continue;
                }
                if !row_skip && has_center_span && px >= span_x0 && px < span_x1 {
                    if span_total > 0 {
                        let inv = 255 - span_total;
                        let start = (row_base + px as usize) * 4;
                        let end = (row_base + span_x1 as usize) * 4;
                        for dst in self.pixels[start..end].as_chunks_mut::<4>().0 {
                            dst[0] = ((u16::from(dst[0]) * inv + 128) >> 8) as u8;
                            dst[1] = ((u16::from(dst[1]) * inv + 128) >> 8) as u8;
                            dst[2] = ((u16::from(dst[2]) * inv + 128) >> 8) as u8;
                            dst[3] =
                                ((u16::from(dst[3]) * inv + 255 * span_total + 127) / 255) as u8;
                        }
                    }
                    px = span_x1;
                    continue;
                }
                let dx = ((px as f32 + 0.5) - center_x).abs();
                let outside_cov = if skip_interior {
                    (sdf_box(dx, dy_self, half_w, half_h, sr) + 0.5).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                if outside_cov <= 0.0 {
                    px += 1;
                    continue;
                }
                let d_amb = sdf_box(dx, dy_amb, half_w, half_h, sr);
                let d_con = if in_con_y && px >= con_x0 && px < con_x1 {
                    sdf_box(dx, dy_con, half_w, half_h, sr)
                } else {
                    con_blur_f
                };
                let raw = eval_alpha(d_amb, d_con, in_con_y && px >= con_x0 && px < con_x1);
                let total = (f32::from(raw) * outside_cov).round() as u16;
                if total > 0 {
                    let inv = 255 - total;
                    let i = (row_base + px as usize) * 4;
                    self.pixels[i] = ((u16::from(self.pixels[i]) * inv + 128) >> 8) as u8;
                    self.pixels[i + 1] = ((u16::from(self.pixels[i + 1]) * inv + 128) >> 8) as u8;
                    self.pixels[i + 2] = ((u16::from(self.pixels[i + 2]) * inv + 128) >> 8) as u8;
                    self.pixels[i + 3] =
                        ((u16::from(self.pixels[i + 3]) * inv + 255 * total + 127) / 255) as u8;
                }
                px += 1;
            }
        }
    }

    /// Blurs existing pixels inside the rounded rectangle using a fast 2-pass separable box blur.
    pub fn blur_backdrop(&mut self, rect: Rect, radius: i32, blur_px: i32) {
        self.blur_backdrop_refracted(rect, radius, blur_px, false);
    }

    /// Blurs backdrop pixels (with instant uniform-backdrop skip & 2x downsampling) and applies curved bevel lens refraction.
    pub fn blur_backdrop_refracted(
        &mut self,
        Rect(x, y, w, h): Rect,
        radius: i32,
        blur_px: i32,
        refraction: bool,
    ) {
        if w <= 0 || h <= 0 || (blur_px <= 0 && !refraction) {
            return;
        }
        let sx = x * self.scale;
        let sy = y * self.scale;
        let sw = w * self.scale;
        let sh = h * self.scale;
        let x0 = sx.max(self.clip.0);
        let y0 = sy.max(self.clip.1);
        let x1 = (sx + sw).min(self.clip.0 + self.clip.2);
        let y1 = (sy + sh).min(self.clip.1 + self.clip.3);
        if x0 >= x1 || y0 >= y1 {
            return;
        }

        let margin = if refraction { 10 * self.scale } else { 0 };
        let mx0 = (x0 - margin).max(0);
        let my0 = (y0 - margin).max(0);
        let mx1 = (x1 + margin).min(self.width);
        let my1 = (y1 + margin).min(self.height);
        let mw = (mx1 - mx0) as usize;
        let mh = (my1 - my0) as usize;
        if mw == 0 || mh == 0 {
            return;
        }

        // Fast-exit when the underlying backdrop is a flat uniform solid color.
        let i0 = (my0 as usize * self.width as usize + mx0 as usize) * 4;
        let (ref_b, ref_g, ref_r) = (self.pixels[i0], self.pixels[i0 + 1], self.pixels[i0 + 2]);
        let mut uniform = true;
        for sy_i in 0..5 {
            let py = my0 as usize + (sy_i * (mh - 1)) / 4;
            let row_off = py * self.width as usize + mx0 as usize;
            for sx_i in 0..9 {
                let px = (sx_i * (mw - 1)) / 8;
                let idx = (row_off + px) * 4;
                if self.pixels[idx].abs_diff(ref_b) > 1
                    || self.pixels[idx + 1].abs_diff(ref_g) > 1
                    || self.pixels[idx + 2].abs_diff(ref_r) > 1
                {
                    uniform = false;
                    break;
                }
            }
            if !uniform {
                break;
            }
        }
        if uniform {
            return;
        }

        let need_len = mw * mh * 3;
        self.scratch.sharp_rgb.resize(need_len, 0);
        for row in 0..mh {
            let py = (my0 as usize) + row;
            let row_start = py * self.width as usize + mx0 as usize;
            let dst_off = row * mw * 3;
            for col in 0..mw {
                let si = (row_start + col) * 4;
                let di = dst_off + col * 3;
                self.scratch.sharp_rgb[di] = self.pixels[si + 2];
                self.scratch.sharp_rgb[di + 1] = self.pixels[si + 1];
                self.scratch.sharp_rgb[di + 2] = self.pixels[si];
            }
        }

        let mut downsampled = false;
        let (bw, bh) = if blur_px <= 0 {
            self.scratch.blur_out.resize(need_len, 0);
            self.scratch
                .blur_out
                .copy_from_slice(&self.scratch.sharp_rgb);
            (mw, mh)
        } else if blur_px * self.scale >= 4 && mw >= 8 && mh >= 8 {
            downsampled = true;
            let dw = (mw / 2).max(2);
            let dh = (mh / 2).max(2);
            let dlen = dw * dh * 3;
            self.scratch.ds_rgb.resize(dlen, 0);
            for row in 0..dh {
                let sy0 = (row * 2).min(mh - 1);
                let sy1 = (sy0 + 1).min(mh - 1);
                for col in 0..dw {
                    let sx0 = (col * 2).min(mw - 1);
                    let sx1 = (sx0 + 1).min(mw - 1);
                    let i00 = (sy0 * mw + sx0) * 3;
                    let i10 = (sy0 * mw + sx1) * 3;
                    let i01 = (sy1 * mw + sx0) * 3;
                    let i11 = (sy1 * mw + sx1) * 3;
                    let di = (row * dw + col) * 3;
                    for c in 0..3 {
                        self.scratch.ds_rgb[di + c] = ((u16::from(self.scratch.sharp_rgb[i00 + c])
                            + u16::from(self.scratch.sharp_rgb[i10 + c])
                            + u16::from(self.scratch.sharp_rgb[i01 + c])
                            + u16::from(self.scratch.sharp_rgb[i11 + c])
                            + 2)
                            >> 2) as u8;
                    }
                }
            }
            self.scratch.blur_tmp.resize(dlen, 0);
            self.scratch.blur_out.resize(dlen, 0);
            self.scratch.blur_pass_tmp.resize(dlen, 0);
            let r = ((blur_px * self.scale) / 2).clamp(1, 14);
            box_blur_pass(
                &self.scratch.ds_rgb,
                &mut self.scratch.blur_tmp,
                &mut self.scratch.blur_pass_tmp,
                dw,
                dh,
                r,
            );
            box_blur_pass(
                &self.scratch.blur_tmp,
                &mut self.scratch.blur_out,
                &mut self.scratch.blur_pass_tmp,
                dw,
                dh,
                r,
            );
            (dw, dh)
        } else {
            self.scratch.blur_out.resize(need_len, 0);
            self.scratch.blur_pass_tmp.resize(need_len, 0);
            let r = (blur_px * self.scale).clamp(1, 12);
            box_blur_pass(
                &self.scratch.sharp_rgb,
                &mut self.scratch.blur_out,
                &mut self.scratch.blur_pass_tmp,
                mw,
                mh,
                r,
            );
            (mw, mh)
        };

        let sr = (radius.clamp(0, (w.min(h) / 2).max(0)) * self.scale) as f32;
        let half_w = sw as f32 * 0.5;
        let half_h = sh as f32 * 0.5;
        let bevel_px = (9.0 * self.scale as f32)
            .min(sr * 0.65)
            .max(4.0 * self.scale as f32);
        let shift_scale = 7.5 * self.scale as f32;
        let bevel_i = bevel_px.ceil() as i32 + 2 * self.scale;
        let flat_x0 = (sx + bevel_i).max(x0);
        let flat_x1 = (sx + sw - bevel_i).min(x1);
        let flat_y0 = (sy + bevel_i).max(y0);
        let flat_y1 = (sy + sh - bevel_i).min(y1);
        let has_flat = flat_x0 < flat_x1 && flat_y0 < flat_y1;
        let sat = if refraction { 1.75 } else { 1.24 };
        let gain = if refraction { 1.06 } else { 1.0 };

        let sharp_rgb = &self.scratch.sharp_rgb;
        let blur_out = &self.scratch.blur_out;

        for py in y0..y1 {
            let rel_y = (py - sy) as f32 + 0.5 - half_h;
            let dy = rel_y.abs();
            let in_flat_y = has_flat && py >= flat_y0 && py < flat_y1;
            let b_row = if downsampled {
                ((py - my0) as usize / 2).min(bh - 1)
            } else {
                (py - my0) as usize
            };
            for px in x0..x1 {
                let b_col = if downsampled {
                    ((px - mx0) as usize / 2).min(bw - 1)
                } else {
                    (px - mx0) as usize
                };
                let bi = (b_row * bw + b_col) * 3;
                if in_flat_y && px >= flat_x0 && px < flat_x1 {
                    let r_c = f32::from(blur_out[bi]) * gain;
                    let g_c = f32::from(blur_out[bi + 1]) * gain;
                    let b_c = f32::from(blur_out[bi + 2]) * gain;
                    let luma = 0.299 * r_c + 0.587 * g_c + 0.114 * b_c;
                    let si = (py * self.width + px) as usize * 4;
                    self.pixels[si] = (luma + (b_c - luma) * sat).clamp(0.0, 255.0) as u8;
                    self.pixels[si + 1] = (luma + (g_c - luma) * sat).clamp(0.0, 255.0) as u8;
                    self.pixels[si + 2] = (luma + (r_c - luma) * sat).clamp(0.0, 255.0) as u8;
                    continue;
                }

                let rel_x = (px - sx) as f32 + 0.5 - half_w;
                let dx = rel_x.abs();
                let sdf = sdf_box(dx, dy, half_w, half_h, sr);
                let cov = (0.5 - sdf).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }

                let br_r = f32::from(blur_out[bi]);
                let br_g = f32::from(blur_out[bi + 1]);
                let br_b = f32::from(blur_out[bi + 2]);
                let (r_c, g_c, b_c) = if refraction && sdf > -bevel_px {
                    let qx = dx - (half_w - sr);
                    let qy = dy - (half_h - sr);
                    let (mut nx, mut ny) = if qx > 0.0 && qy > 0.0 {
                        let len = (qx * qx + qy * qy).sqrt().max(0.001);
                        (qx / len, qy / len)
                    } else if qx > qy {
                        (1.0, 0.0)
                    } else {
                        (0.0, 1.0)
                    };
                    if rel_x < 0.0 {
                        nx = -nx;
                    }
                    if rel_y < 0.0 {
                        ny = -ny;
                    }
                    let mx = (px - mx0) as f32;
                    let my = (py - my0) as f32;
                    let edge_t = (1.0 - (-sdf).max(0.0) / bevel_px).clamp(0.0, 1.0);
                    let lens = edge_t * edge_t;
                    let shift = lens * shift_scale;
                    let (sh_r, _, _) = sample_rgb_bilinear(
                        sharp_rgb,
                        mw,
                        mh,
                        mx - nx * shift * 1.22,
                        my - ny * shift * 1.22,
                    );
                    let (_, sh_g, _) =
                        sample_rgb_bilinear(sharp_rgb, mw, mh, mx - nx * shift, my - ny * shift);
                    let (_, _, sh_b) = sample_rgb_bilinear(
                        sharp_rgb,
                        mw,
                        mh,
                        mx - nx * shift * 0.78,
                        my - ny * shift * 0.78,
                    );
                    let sharp_mix = 0.25 + lens * 0.55;
                    (
                        (br_r + (sh_r - br_r) * sharp_mix) * gain,
                        (br_g + (sh_g - br_g) * sharp_mix) * gain,
                        (br_b + (sh_b - br_b) * sharp_mix) * gain,
                    )
                } else {
                    (br_r * gain, br_g * gain, br_b * gain)
                };

                let luma = 0.299 * r_c + 0.587 * g_c + 0.114 * b_c;
                let br = (luma + (r_c - luma) * sat).clamp(0.0, 255.0) as u16;
                let bg = (luma + (g_c - luma) * sat).clamp(0.0, 255.0) as u16;
                let bb = (luma + (b_c - luma) * sat).clamp(0.0, 255.0) as u16;

                let si = (py * self.width + px) as usize * 4;
                let a = (cov * 255.0).round() as u16;
                let inv = 255 - a;
                self.pixels[si] = ((u16::from(self.pixels[si]) * inv + bb * a + 128) >> 8) as u8;
                self.pixels[si + 1] =
                    ((u16::from(self.pixels[si + 1]) * inv + bg * a + 128) >> 8) as u8;
                self.pixels[si + 2] =
                    ((u16::from(self.pixels[si + 2]) * inv + br * a + 128) >> 8) as u8;
            }
        }
    }

    fn inner_glass_depth(
        &mut self,
        Rect(x, y, w, h): Rect,
        radius: i32,
        theme: Theme,
        opacity: f32,
    ) {
        if w <= 0 || h <= 0 || opacity <= 0.005 {
            return;
        }
        let sx = x * self.scale;
        let sy = y * self.scale;
        let sw = w * self.scale;
        let sh = h * self.scale;
        let depth_h = (6 * self.scale).min(sh / 3).max(1);
        let sr_i = radius.clamp(0, (w.min(h) / 2).max(0)) * self.scale;
        let sr = sr_i as f32;
        let half_w = sw as f32 * 0.5;
        let half_h = sh as f32 * 0.5;
        let y0 = sy.max(self.clip.1);
        let y1 = (sy + depth_h).min(self.clip.1 + self.clip.3);
        let x0 = sx.max(self.clip.0);
        let x1 = (sx + sw).min(self.clip.0 + self.clip.2);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let span_x0 = (sx + sr_i + 1).clamp(x0, x1);
        let span_x1 = (sx + sw - sr_i - 1).clamp(x0, x1);
        let peak = (if theme.is_dark() { 24.0 } else { 42.0 }) * opacity.clamp(0.0, 1.0);
        for py in y0..y1 {
            let t = 1.0 - (py - sy) as f32 / depth_h as f32;
            let row_alpha = peak * t * t;
            if row_alpha < 0.5 {
                continue;
            }
            let dy = ((py - sy) as f32 + 0.5 - half_h).abs();
            let row_off = (py * self.width) as usize;
            let span_a = ((0.5 - (dy - half_h)).clamp(0.0, 1.0) * row_alpha).round() as u16;
            if span_x0 < span_x1 && span_a > 0 {
                let inv = 255 - span_a;
                let add = 255 * span_a + 128;
                let start = (row_off + span_x0 as usize) * 4;
                let end = (row_off + span_x1 as usize) * 4;
                for dst in self.pixels[start..end].as_chunks_mut::<4>().0 {
                    dst[0] = ((u16::from(dst[0]) * inv + add) >> 8) as u8;
                    dst[1] = ((u16::from(dst[1]) * inv + add) >> 8) as u8;
                    dst[2] = ((u16::from(dst[2]) * inv + add) >> 8) as u8;
                    dst[3] = ((u16::from(dst[3]) * inv + add) >> 8) as u8;
                }
            }
            let left_end = if span_x0 < span_x1 { span_x0 } else { x1 };
            for px in x0..left_end {
                let dx = ((px - sx) as f32 + 0.5 - half_w).abs();
                let cov = (0.5 - sdf_box(dx, dy, half_w, half_h, sr)).clamp(0.0, 1.0);
                if cov <= 0.0 {
                    continue;
                }
                let a = (cov * row_alpha).round() as u16;
                if a == 0 {
                    continue;
                }
                let inv = 255 - a;
                let add = 255 * a + 128;
                let i = (row_off + px as usize) * 4;
                self.pixels[i] = ((u16::from(self.pixels[i]) * inv + add) >> 8) as u8;
                self.pixels[i + 1] = ((u16::from(self.pixels[i + 1]) * inv + add) >> 8) as u8;
                self.pixels[i + 2] = ((u16::from(self.pixels[i + 2]) * inv + add) >> 8) as u8;
                self.pixels[i + 3] = ((u16::from(self.pixels[i + 3]) * inv + add) >> 8) as u8;
            }
            if span_x0 < span_x1 {
                for px in span_x1..x1 {
                    let dx = ((px - sx) as f32 + 0.5 - half_w).abs();
                    let cov = (0.5 - sdf_box(dx, dy, half_w, half_h, sr)).clamp(0.0, 1.0);
                    if cov <= 0.0 {
                        continue;
                    }
                    let a = (cov * row_alpha).round() as u16;
                    if a == 0 {
                        continue;
                    }
                    let inv = 255 - a;
                    let add = 255 * a + 128;
                    let i = (row_off + px as usize) * 4;
                    self.pixels[i] = ((u16::from(self.pixels[i]) * inv + add) >> 8) as u8;
                    self.pixels[i + 1] = ((u16::from(self.pixels[i + 1]) * inv + add) >> 8) as u8;
                    self.pixels[i + 2] = ((u16::from(self.pixels[i + 2]) * inv + add) >> 8) as u8;
                    self.pixels[i + 3] = ((u16::from(self.pixels[i + 3]) * inv + add) >> 8) as u8;
                }
            }
        }
    }

    /// Directional glass bevel catchlight + hairline outer contour around a rounded rect.
    pub fn specular_rim(&mut self, rect: Rect, radius: i32, theme: Theme, strong: bool) {
        self.specular_rim_alpha(rect, radius, theme, strong, 1.0);
    }

    pub fn specular_rim_alpha(
        &mut self,
        Rect(x, y, w, h): Rect,
        radius: i32,
        theme: Theme,
        strong: bool,
        opacity: f32,
    ) {
        let opacity = opacity.clamp(0.0, 1.0);
        if w <= 0 || h <= 0 || opacity <= 0.005 {
            return;
        }
        let sx = x * self.scale;
        let sy = y * self.scale;
        let sw = w * self.scale;
        let sh = h * self.scale;
        let sr_i = radius.clamp(0, (w.min(h) / 2).max(0)) * self.scale;
        let sr = sr_i as f32;
        let half_w = sw as f32 * 0.5;
        let half_h = sh as f32 * 0.5;
        let band = (2 * self.scale).max(2);
        let dark = theme.is_dark();

        let y0 = sy.max(self.clip.1);
        let y1 = (sy + sh).min(self.clip.1 + self.clip.3);
        let x0 = sx.max(self.clip.0);
        let x1 = (sx + sw).min(self.clip.0 + self.clip.2);
        if x0 >= x1 || y0 >= y1 {
            return;
        }

        let top_peak = (if strong {
            if dark { 145.0 } else { 205.0 }
        } else if dark {
            88.0
        } else {
            165.0
        }) * opacity;
        let bot_peak = (if dark { 46.0 } else { 85.0 }) * opacity;
        let outer_alpha = (if dark { 34.0 } else { 28.0 }) * opacity;
        let outer_ink = if dark { 255u16 } else { 0u16 };

        let span_x0 = (sx + sr_i.max(band) + 1).clamp(x0, x1);
        let span_x1 = (sx + sw - sr_i.max(band) - 1).clamp(x0, x1);
        let sdf_outer = 0.7 * self.scale as f32;
        let sdf_inner = -2.2 * self.scale as f32;
        let inv_inner_band = 1.0 / (1.3 * self.scale as f32);
        let inv_rim = 1.0 / (0.65 * self.scale as f32);

        for py in y0..y1 {
            let rel_y = (py - sy) as f32 + 0.5 - half_h;
            let dy = rel_y.abs();
            let near_tb = (py - sy) < sr_i + band || (sy + sh - 1 - py) < sr_i + band;
            let straight_tb = (py - sy) < band || (sy + sh - 1 - py) < band;
            let row_off = (py * self.width) as usize;
            let mut px = x0;
            while px < x1 {
                if !near_tb && (px - sx) >= band && (sx + sw - 1 - px) >= band {
                    px = (sx + sw - band).clamp(x0, x1);
                    if px <= sx + band {
                        break;
                    }
                    continue;
                }
                if span_x0 < span_x1 && px >= span_x0 && px < span_x1 {
                    if straight_tb {
                        let sdf = dy - half_h;
                        if sdf <= sdf_outer && sdf >= sdf_inner {
                            let ny = if rel_y < 0.0 { -1.0 } else { 1.0 };
                            let tl = -ny * 0.707;
                            let inner_band = (1.0
                                - (sdf + 0.8 * self.scale as f32).abs() * inv_inner_band)
                                .clamp(0.0, 1.0)
                                * (0.4 - sdf).clamp(0.0, 1.0);
                            let spec_alpha = if tl >= 0.0 {
                                tl * (1.18 - 0.18 * tl) * top_peak * inner_band
                            } else {
                                let nt = -tl;
                                nt * nt * bot_peak * inner_band
                            };
                            let rim_cov = (1.0 - sdf.abs() * inv_rim).clamp(0.0, 1.0);
                            let rim_a = (rim_cov * outer_alpha).round() as u16;
                            let spec_a = if spec_alpha >= 1.0 {
                                spec_alpha.min(255.0).round() as u16
                            } else {
                                0
                            };
                            let start = (row_off + span_x0 as usize) * 4;
                            let end = (row_off + span_x1 as usize) * 4;
                            if rim_a > 0 || spec_a > 0 {
                                let r_inv = 255 - rim_a;
                                let r_add = outer_ink * rim_a + 128;
                                let s_inv = 255 - spec_a;
                                let s_add = 255 * spec_a + 128;
                                for dst in self.pixels[start..end].as_chunks_mut::<4>().0 {
                                    if rim_a > 0 {
                                        dst[0] = ((u16::from(dst[0]) * r_inv + r_add) >> 8) as u8;
                                        dst[1] = ((u16::from(dst[1]) * r_inv + r_add) >> 8) as u8;
                                        dst[2] = ((u16::from(dst[2]) * r_inv + r_add) >> 8) as u8;
                                        dst[3] = ((u16::from(dst[3]) * r_inv + 255 * rim_a + 127)
                                            / 255)
                                            as u8;
                                    }
                                    if spec_a > 0 {
                                        dst[0] = ((u16::from(dst[0]) * s_inv + s_add) >> 8) as u8;
                                        dst[1] = ((u16::from(dst[1]) * s_inv + s_add) >> 8) as u8;
                                        dst[2] = ((u16::from(dst[2]) * s_inv + s_add) >> 8) as u8;
                                        dst[3] = ((u16::from(dst[3]) * s_inv + 255 * spec_a + 127)
                                            / 255)
                                            as u8;
                                    }
                                }
                            }
                        }
                    }
                    px = span_x1;
                    continue;
                }
                let rel_x = (px - sx) as f32 + 0.5 - half_w;
                let dx = rel_x.abs();
                let sdf = sdf_box(dx, dy, half_w, half_h, sr);
                if sdf > sdf_outer || sdf < sdf_inner {
                    px += 1;
                    continue;
                }

                // Compute outward unit normal (nx, ny)
                let qx = dx - (half_w - sr);
                let qy = dy - (half_h - sr);
                let (mut nx, mut ny) = if qx > 0.0 && qy > 0.0 {
                    let len = (qx * qx + qy * qy).sqrt().max(0.001);
                    (qx / len, qy / len)
                } else if qx > qy {
                    (1.0, 0.0)
                } else {
                    (0.0, 1.0)
                };
                if rel_x < 0.0 {
                    nx = -nx;
                }
                if rel_y < 0.0 {
                    ny = -ny;
                }

                // Directional specular: top-left catchlight + softer bottom-right bounce
                let tl = (-nx - ny) * 0.707;
                let inner_band = (1.0 - (sdf + 0.8 * self.scale as f32).abs() * inv_inner_band)
                    .clamp(0.0, 1.0)
                    * (0.4 - sdf).clamp(0.0, 1.0);
                let spec_alpha = if tl >= 0.0 {
                    tl * (1.18 - 0.18 * tl) * top_peak * inner_band
                } else {
                    let nt = -tl;
                    nt * nt * bot_peak * inner_band
                };

                let rim_cov = (1.0 - sdf.abs() * inv_rim).clamp(0.0, 1.0);
                let i = (row_off + px as usize) * 4;

                if rim_cov > 0.0 {
                    let a = (rim_cov * outer_alpha).round() as u16;
                    let inv = 255 - a;
                    for ch in 0..3 {
                        self.pixels[i + ch] =
                            ((u16::from(self.pixels[i + ch]) * inv + outer_ink * a + 128) >> 8)
                                as u8;
                    }
                    self.pixels[i + 3] =
                        ((u16::from(self.pixels[i + 3]) * inv + 255 * a + 127) / 255) as u8;
                }
                if spec_alpha >= 1.0 {
                    let a = spec_alpha.min(255.0).round() as u16;
                    let inv = 255 - a;
                    for ch in 0..3 {
                        self.pixels[i + ch] =
                            ((u16::from(self.pixels[i + ch]) * inv + 255 * a + 128) >> 8) as u8;
                    }
                    self.pixels[i + 3] =
                        ((u16::from(self.pixels[i + 3]) * inv + 255 * a + 127) / 255) as u8;
                }
                px += 1;
            }
        }
    }

    pub fn glass_surface(&mut self, rect: Rect, style: GlassStyle, theme: Theme) {
        self.glass_surface_alpha(rect, style, 1.0, theme);
    }

    pub fn glass_surface_alpha(
        &mut self,
        rect: Rect,
        style: GlassStyle,
        opacity: f32,
        theme: Theme,
    ) {
        let opacity = opacity.clamp(0.0, 1.0);
        if opacity <= 0.005 {
            return;
        }
        let shadow = if style.shadow != ShadowLevel::None {
            style.shadow
        } else if style.elevated {
            ShadowLevel::Subtle
        } else {
            ShadowLevel::None
        };
        if shadow != ShadowLevel::None {
            self.shadow_level_inner(rect, style.radius, shadow, opacity, theme, true);
        }
        if style.reduced_transparency {
            let a = (255.0 * opacity).round() as u8;
            self.rounded_aa(rect, style.radius, theme.border, a);
            self.rounded_aa(rect.inset(1, 1), (style.radius - 1).max(0), style.tint, a);
            return;
        }
        let blur = (style.blur as f32 * opacity).round() as i32;
        if blur > 0 || (style.refraction && opacity > 0.25) {
            self.blur_backdrop_refracted(
                rect,
                style.radius,
                blur,
                style.refraction && opacity > 0.25,
            );
        }
        let fill_alpha = (f32::from(style.alpha) * opacity).round() as u8;
        self.rounded_aa(rect, style.radius, style.tint, fill_alpha);
        self.inner_glass_depth(rect, style.radius, theme, opacity);
        self.specular_rim_alpha(rect, style.radius, theme, false, opacity);
    }

    pub fn card(
        &mut self,
        rect: Rect,
        radius: i32,
        theme: Theme,
        elevated: bool,
        reduced_transparency: bool,
    ) {
        let tint = if theme.is_dark() {
            Color(34, 34, 34)
        } else {
            Color(250, 250, 250)
        };
        let alpha = if elevated { 226 } else { 208 };
        let blur = if elevated { 12 } else { 8 };
        self.glass_surface(
            rect,
            GlassStyle {
                radius,
                tint,
                alpha,
                blur,
                elevated,
                reduced_transparency,
                refraction: true,
                pointer: None,
                shadow: if elevated {
                    ShadowLevel::Medium
                } else {
                    ShadowLevel::None
                },
                sheen_intensity: 0,
            },
            theme,
        );
    }

    /// Procedural AstraOS abstract glass-ribbon backdrop for live glass refraction previews.
    pub fn wallpaper(&mut self, rect: Rect, theme: Theme) {
        self.wallpaper_rounded(rect, 0, theme);
    }

    /// High-contrast sculpted 3D cyan-blue/silver blades over deep obsidian troughs (cached in scratch).
    pub fn showcase_wallpaper(&mut self, rect: Rect, radius: i32) {
        self.blit_blades_wallpaper(rect, radius, true);
    }

    pub fn wallpaper_rounded(&mut self, rect: Rect, radius: i32, theme: Theme) {
        self.blit_blades_wallpaper(rect, radius, theme.is_dark());
    }

    fn blit_blades_wallpaper(&mut self, Rect(x, y, w, h): Rect, radius: i32, high_contrast: bool) {
        if w <= 0 || h <= 0 {
            return;
        }
        let sx = x * self.scale;
        let sy = y * self.scale;
        let sw = w * self.scale;
        let sh = h * self.scale;
        let sr_i = radius.clamp(0, (w.min(h) / 2).max(0)) * self.scale;
        let key = (sw, sh, sr_i, self.scale, high_contrast);

        if self.scratch.wallpaper_key != Some(key)
            || self.scratch.wallpaper_bgra.len() != (sw as usize) * (sh as usize) * 4
        {
            self.scratch
                .wallpaper_bgra
                .resize((sw as usize) * (sh as usize) * 4, 0);
            let sr = sr_i as f32;
            let half_w = sw as f32 * 0.5;
            let half_h = sh as f32 * 0.5;
            for py in 0..sh {
                let v = py as f32 / sh as f32;
                let dy = (py as f32 + 0.5 - half_h).abs();
                for px in 0..sw {
                    let dx = (px as f32 + 0.5 - half_w).abs();
                    let cov = if sr > 0.0 {
                        (0.5 - sdf_box(dx, dy, half_w, half_h, sr)).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    let di = (py * sw + px) as usize * 4;
                    if cov <= 0.0 {
                        self.scratch.wallpaper_bgra[di + 3] = 0;
                        continue;
                    }
                    let u = px as f32 / sw as f32;
                    let fan_dx = u - 0.82;
                    let fan_dy = v + 0.16;
                    let angle = fan_dy.atan2(-fan_dx);
                    let dist = (fan_dx * fan_dx + fan_dy * fan_dy).sqrt();
                    let wave = (angle * 8.2 + dist * 4.2 + (u * 2.5 - v * 1.4).sin() * 0.35).sin();
                    let wave2 = (angle * 15.0 - dist * 3.1).cos();
                    let blade = ((wave * 0.5 + 0.5).powf(1.55) * 0.78
                        + (wave2 * 0.5 + 0.5).powf(2.4) * 0.22)
                        .clamp(0.0, 1.0);
                    let crest = (1.0 - (wave - 0.76).abs() * 4.5).clamp(0.0, 1.0);
                    let trough = (wave + 0.35).clamp(0.0, 1.0);

                    let (r, g, b) = if high_contrast {
                        let base_r = trough * (12.0 + blade * 145.0) + crest * crest * 110.0;
                        let base_g = trough * (34.0 + blade * 185.0) + crest * crest * 65.0;
                        let base_b = trough * (52.0 + blade * 195.0) + crest * crest * 32.0;
                        (
                            base_r.clamp(0.0, 255.0) as u8,
                            base_g.clamp(0.0, 255.0) as u8,
                            base_b.clamp(0.0, 255.0) as u8,
                        )
                    } else {
                        (
                            (188.0 + blade * 58.0 + crest * 12.0).clamp(0.0, 255.0) as u8,
                            (212.0 + blade * 38.0 + crest * 10.0).clamp(0.0, 255.0) as u8,
                            (240.0 + blade * 15.0 + crest * 5.0).clamp(0.0, 255.0) as u8,
                        )
                    };
                    self.scratch.wallpaper_bgra[di] = b;
                    self.scratch.wallpaper_bgra[di + 1] = g;
                    self.scratch.wallpaper_bgra[di + 2] = r;
                    self.scratch.wallpaper_bgra[di + 3] = (cov * 255.0).round() as u8;
                }
            }
            self.scratch.wallpaper_key = Some(key);
        }

        let x0 = sx.max(self.clip.0);
        let y0 = sy.max(self.clip.1);
        let x1 = (sx + sw).min(self.clip.0 + self.clip.2);
        let y1 = (sy + sh).min(self.clip.1 + self.clip.3);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let cache = &self.scratch.wallpaper_bgra;
        for py in y0..y1 {
            let cy = (py - sy) as usize;
            let row_in_corners = (cy as i32) < sr_i + 1 || (cy as i32) >= sh - sr_i - 1;
            if !row_in_corners && x0 >= 0 && x1 <= self.width {
                let src_start = (cy * sw as usize + (x0 - sx) as usize) * 4;
                let src_end = (cy * sw as usize + (x1 - sx) as usize) * 4;
                let dst_start = (py * self.width + x0) as usize * 4;
                let dst_end = (py * self.width + x1) as usize * 4;
                self.pixels[dst_start..dst_end].copy_from_slice(&cache[src_start..src_end]);
            } else {
                for px in x0..x1 {
                    let cx = (px - sx) as usize;
                    let si = (cy * sw as usize + cx) * 4;
                    let a = u16::from(cache[si + 3]);
                    if a == 0 {
                        continue;
                    }
                    let di = (py * self.width + px) as usize * 4;
                    if a == 255 {
                        self.pixels[di..di + 4].copy_from_slice(&cache[si..si + 4]);
                    } else {
                        let inv = 255 - a;
                        self.pixels[di] =
                            ((u16::from(self.pixels[di]) * inv + u16::from(cache[si]) * a + 127)
                                / 255) as u8;
                        self.pixels[di + 1] = ((u16::from(self.pixels[di + 1]) * inv
                            + u16::from(cache[si + 1]) * a
                            + 127)
                            / 255) as u8;
                        self.pixels[di + 2] = ((u16::from(self.pixels[di + 2]) * inv
                            + u16::from(cache[si + 2]) * a
                            + 127)
                            / 255) as u8;
                    }
                }
            }
        }
    }

    pub fn window(&mut self, width: i32, height: i32, header: i32, theme: Theme) {
        self.window_chrome(width, height, header, None, theme, Appearance::default());
    }

    /// Single-pass antialiased top-rounded horizontal band (flat bottom edge, optional TL/TR rounding).
    fn rounded_top_band_aa(
        &mut self,
        Rect(x, y, w, h): Rect,
        radius: i32,
        color: Color,
        alpha: u8,
        round_tl: bool,
        round_tr: bool,
    ) {
        if w <= 0 || h <= 0 || alpha == 0 {
            return;
        }
        let sx = x * self.scale;
        let sy = y * self.scale;
        let sw = w * self.scale;
        let sh = h * self.scale;
        let sr_i = radius.clamp(0, (w / 2).min(h).max(0)) * self.scale;
        let sr = sr_i as f32;

        let x0 = sx.max(self.clip.0);
        let x1 = (sx + sw).min(self.clip.0 + self.clip.2);
        let y0 = sy.max(self.clip.1);
        let y1 = (sy + sh).min(self.clip.1 + self.clip.3);
        if x0 >= x1 || y0 >= y1 {
            return;
        }

        let src = [u16::from(color.2), u16::from(color.1), u16::from(color.0)];
        let solid_pixel = [color.2, color.1, color.0, 255];
        let base_a = f32::from(alpha);
        let corner_y_end = (sy + sr_i).min(y1);
        let tl_cx = sx as f32 + sr;
        let tr_cx = (sx + sw) as f32 - sr;
        let cy = sy as f32 + sr;

        for py in y0..y1 {
            let row_off = (py * self.width) as usize;
            let in_top_corners = py < corner_y_end && sr_i > 0 && (round_tl || round_tr);
            let left_end = if in_top_corners && round_tl {
                (sx + sr_i).clamp(x0, x1)
            } else {
                x0
            };
            let right_start = if in_top_corners && round_tr {
                (sx + sw - sr_i).clamp(left_end, x1)
            } else {
                x1
            };

            // Center unrounded span
            if left_end < right_start {
                let start = (row_off + left_end as usize) * 4;
                let end = (row_off + right_start as usize) * 4;
                if alpha == 255 {
                    for dst in self.pixels[start..end].as_chunks_mut::<4>().0 {
                        *dst = solid_pixel;
                    }
                } else {
                    let a = u16::from(alpha);
                    let inv = 255 - a;
                    for dst in self.pixels[start..end].as_chunks_mut::<4>().0 {
                        dst[0] = ((u16::from(dst[0]) * inv + src[0] * a + 128) >> 8) as u8;
                        dst[1] = ((u16::from(dst[1]) * inv + src[1] * a + 128) >> 8) as u8;
                        dst[2] = ((u16::from(dst[2]) * inv + src[2] * a + 128) >> 8) as u8;
                        dst[3] = ((u16::from(dst[3]) * inv + 255 * a + 127) / 255) as u8;
                    }
                }
            }

            // Antialiased top-left arc
            if x0 < left_end {
                let dy = cy - (py as f32 + 0.5);
                for px in x0..left_end {
                    let dx = tl_cx - (px as f32 + 0.5);
                    let dist = (dx * dx + dy * dy).sqrt() - sr;
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    let a = (cov * base_a).round() as u16;
                    if a == 0 {
                        continue;
                    }
                    let i = (row_off + px as usize) * 4;
                    if a == 255 {
                        self.pixels[i..i + 4].copy_from_slice(&solid_pixel);
                    } else {
                        let inv = 255 - a;
                        self.pixels[i] =
                            ((u16::from(self.pixels[i]) * inv + src[0] * a + 128) >> 8) as u8;
                        self.pixels[i + 1] =
                            ((u16::from(self.pixels[i + 1]) * inv + src[1] * a + 128) >> 8) as u8;
                        self.pixels[i + 2] =
                            ((u16::from(self.pixels[i + 2]) * inv + src[2] * a + 128) >> 8) as u8;
                        self.pixels[i + 3] =
                            ((u16::from(self.pixels[i + 3]) * inv + 255 * a + 127) / 255) as u8;
                    }
                }
            }

            // Antialiased top-right arc
            if right_start < x1 {
                let dy = cy - (py as f32 + 0.5);
                for px in right_start..x1 {
                    let dx = (px as f32 + 0.5) - tr_cx;
                    let dist = (dx * dx + dy * dy).sqrt() - sr;
                    let cov = (0.5 - dist).clamp(0.0, 1.0);
                    let a = (cov * base_a).round() as u16;
                    if a == 0 {
                        continue;
                    }
                    let i = (row_off + px as usize) * 4;
                    if a == 255 {
                        self.pixels[i..i + 4].copy_from_slice(&solid_pixel);
                    } else {
                        let inv = 255 - a;
                        self.pixels[i] =
                            ((u16::from(self.pixels[i]) * inv + src[0] * a + 128) >> 8) as u8;
                        self.pixels[i + 1] =
                            ((u16::from(self.pixels[i + 1]) * inv + src[1] * a + 128) >> 8) as u8;
                        self.pixels[i + 2] =
                            ((u16::from(self.pixels[i + 2]) * inv + src[2] * a + 128) >> 8) as u8;
                        self.pixels[i + 3] =
                            ((u16::from(self.pixels[i + 3]) * inv + 255 * a + 127) / 255) as u8;
                    }
                }
            }
        }
    }

    /// Draws a rounded window with an optional full-height navigation surface.
    pub fn window_chrome(
        &mut self,
        width: i32,
        height: i32,
        header: i32,
        sidebar: Option<WindowSidebar>,
        theme: Theme,
        appearance: Appearance,
    ) {
        let r = Metrics::RADIUS_WINDOW;
        let bounds = Rect(0, 0, width, height);
        let (navigation, content) =
            bounds.split_left(sidebar.as_ref().map_or(0, |panel| panel.width), 0);
        if navigation.2 > 0 {
            let tint = theme
                .background
                .mix(theme.sidebar, appearance.effective_glass_alpha(218));
            self.with_clip(navigation, |canvas| canvas.rounded(bounds, r, tint));
            self.with_clip(content, |canvas| {
                canvas.rounded(bounds, r, theme.background)
            });
        } else {
            self.rounded(bounds, r, theme.background);
        }
        if header > 0 {
            let hx = content.0;
            let hw = content.2;
            if hw > 0 {
                let has_sidebar = navigation.2 > 0;
                let scrolled = sidebar.is_some_and(|panel| panel.toolbar_scrolled);
                let base_alpha = match (has_sidebar, theme.is_dark()) {
                    (true, true) => 112,
                    (true, false) => 176,
                    (false, true) => 228,
                    (false, false) => 242,
                };
                let header_alpha = if scrolled {
                    255
                } else if appearance.reduced_transparency {
                    if has_sidebar { 160 } else { 255 }
                } else {
                    appearance.effective_glass_alpha(base_alpha)
                };
                let top_rect = if hx == 0 {
                    Rect(
                        1,
                        1,
                        (width - 2).max(0),
                        (header - 1).min(height - 1).max(0),
                    )
                } else {
                    Rect(hx, 1, (hw - 1).max(0), (header - 1).min(height - 1).max(0))
                };
                let header_tint = if scrolled {
                    theme.panel.mix(theme.sidebar, 64)
                } else {
                    theme.panel
                };
                self.rounded_top_band_aa(
                    top_rect,
                    (r - 1).max(0),
                    header_tint,
                    header_alpha,
                    hx == 0,
                    true,
                );
                let line_x = if hx == 0 { 1 } else { hx };
                let line_w = (width - line_x - 1).max(0);
                self.alpha_fill(
                    Rect(line_x, header, line_w, 1),
                    theme.border,
                    if scrolled {
                        230
                    } else if theme.is_dark() {
                        165
                    } else {
                        180
                    },
                );
            }
        }
        if navigation.2 > 0 && content.2 > 0 {
            self.alpha_fill(Rect(content.0, 1, 1, height - 2), theme.border, 160);
        }
        let rim = if theme.is_dark() {
            Color(255, 255, 255).mix(theme.border, 195)
        } else {
            theme.border
        };
        self.stroke_rounded(bounds, r, 1, rim);
    }

    pub fn gradient(&mut self, Rect(x, y, w, h): Rect, radius: i32, top: Color, bottom: Color) {
        if w <= 0 || h <= 0 {
            return;
        }
        let radius = radius.clamp(0, (w.min(h) / 2).max(0));
        for row in 0..h {
            let edge = row.min(h - 1 - row);
            let inset = if edge < radius {
                let dy = (radius - edge) as f32 - 0.5;
                radius - ((radius * radius) as f32 - dy * dy).sqrt().round() as i32
            } else {
                0
            };
            let color = top.mix(bottom, (255 * row / (h - 1).max(1)) as u8);
            self.fill(Rect(x + inset, y + row, w - 2 * inset, 1), color);
        }
    }

    pub fn glass(&mut self, rect: Rect, radius: i32, theme: Theme, focused: bool) {
        let rim = theme.border.mix(theme.highlight, 105);
        self.gradient(
            rect,
            radius,
            if focused { theme.accent } else { rim },
            if focused { theme.accent } else { theme.border },
        );
        self.gradient(
            Rect(rect.0 + 1, rect.1 + 1, rect.2 - 2, rect.3 - 2),
            (radius - 1).max(0),
            theme.highlight,
            theme.panel,
        );
    }

    pub fn button(&mut self, rect: Rect, label: &str, theme: Theme, hovered: bool, focused: bool) {
        self.glass(rect, 8, theme, focused);
        if hovered {
            self.rounded(
                Rect(rect.0 + 2, rect.1 + 2, rect.2 - 4, rect.3 - 4),
                6,
                theme.highlight.mix(theme.panel, 35),
            );
        }
        self.text(
            Rect(rect.0 + 10, rect.1, rect.2 - 20, rect.3),
            label,
            Face::Interface,
            13,
            theme.text,
        );
    }

    pub fn toolbar_icon(
        &mut self,
        rect: Rect,
        icon: ToolbarIcon,
        theme: Theme,
        hovered: bool,
        focused: bool,
    ) {
        if focused {
            self.glass(rect, 12, theme, true);
        } else if hovered {
            self.rounded(rect, 12, theme.highlight);
        }
        let x = rect.0 + (rect.2 - 12) / 2;
        let y = rect.1 + (rect.3 - 9) / 2;
        let ink = theme.text;
        match icon {
            ToolbarIcon::Add => {
                self.fill(Rect(x + 1, y + 4, 10, 1), ink);
                self.fill(Rect(x + 5, y, 1, 9), ink);
            }
            ToolbarIcon::Menu => {
                for offset in [0, 4, 8] {
                    self.fill(Rect(x, y + offset, 12, 1), ink);
                }
            }
            ToolbarIcon::Close => {
                for offset in 0..9 {
                    self.fill(Rect(x + 2 + offset, y + offset, 1, 1), ink);
                    self.fill(Rect(x + 10 - offset, y + offset, 1, 1), ink);
                }
            }
        }
    }

    pub fn icon(&mut self, rect: Rect, icon: UiIcon, color: Color) {
        let cx = rect.0 + rect.2 / 2;
        let cy = rect.1 + rect.3 / 2;
        if vector_icons::draw_vector_icon(self, cx, cy, icon, color)
            || status_svg::draw_svg_status(self, cx, cy, icon, color)
        {
            return;
        }
        match icon {
            UiIcon::Check => {
                for i in 0..4 {
                    self.fill(Rect(cx - 5 + i, cy + i, 2, 2), color);
                }
                for i in 0..7 {
                    self.fill(Rect(cx - 2 + i, cy + 3 - i, 2, 2), color);
                }
            }
            UiIcon::ChevronDown => {
                for i in 0..5 {
                    self.fill(Rect(cx - 4 + i, cy - 2 + i, 2, 2), color);
                    self.fill(Rect(cx + 3 - i, cy - 2 + i, 2, 2), color);
                }
            }
            UiIcon::ChevronsUpDown => {
                for i in 0..4 {
                    self.fill(Rect(cx - 3 + i, cy - 2 - i, 2, 1), color);
                    self.fill(Rect(cx + 2 - i, cy - 2 - i, 2, 1), color);
                    self.fill(Rect(cx - 3 + i, cy + 2 + i, 2, 1), color);
                    self.fill(Rect(cx + 2 - i, cy + 2 + i, 2, 1), color);
                }
            }
            UiIcon::ChevronRight => {
                for i in 0..5 {
                    self.fill(Rect(cx - 2 + i, cy - 4 + i, 2, 2), color);
                    self.fill(Rect(cx - 2 + i, cy + 3 - i, 2, 2), color);
                }
            }
            UiIcon::Search => {
                self.stroke_rounded(Rect(cx - 6, cy - 6, 10, 10), 5, 1, color);
                for i in 0..4 {
                    self.fill(Rect(cx + 2 + i, cy + 2 + i, 2, 2), color);
                }
            }
            UiIcon::Sidebar => {
                self.stroke_rounded(Rect(cx - 7, cy - 6, 14, 12), 3, 1, color);
                self.fill(Rect(cx - 2, cy - 5, 1, 10), color);
            }
            UiIcon::Eye | UiIcon::EyeOff => {
                self.stroke_rounded(Rect(cx - 7, cy - 4, 14, 8), 4, 1, color);
                self.circle(cx, cy, 2, color);
                if matches!(icon, UiIcon::EyeOff) {
                    for i in 0..10 {
                        self.fill(Rect(cx - 5 + i, cy + 4 - i, 2, 1), color);
                    }
                }
            }
            UiIcon::Warning => {
                for row in 0..11 {
                    let half = (row * 6) / 10;
                    self.fill(Rect(cx - half, cy - 5 + row, half * 2 + 1, 1), color);
                }
                let cut = Color(255, 255, 255);
                self.fill(Rect(cx - 1, cy - 2, 2, 4), cut);
                self.fill(Rect(cx - 1, cy + 3, 2, 2), cut);
            }
            UiIcon::Error => {
                self.circle(cx, cy, 7, color);
                let cut = Color(255, 255, 255);
                self.fill(Rect(cx - 1, cy - 4, 2, 5), cut);
                self.fill(Rect(cx - 1, cy + 2, 2, 2), cut);
            }
            UiIcon::Lock => {
                self.stroke_rounded(Rect(cx - 4, cy - 6, 8, 7), 4, 1, color);
                self.rounded(Rect(cx - 5, cy - 1, 10, 8), 2, color);
            }
            UiIcon::Power => {
                self.stroke_rounded(Rect(cx - 6, cy - 5, 12, 12), 6, 2, color);
                self.fill(Rect(cx - 1, cy - 7, 2, 6), color);
            }
            UiIcon::Reboot => {
                self.stroke_rounded(Rect(cx - 6, cy - 6, 12, 12), 6, 2, color);
                self.fill(Rect(cx + 2, cy - 6, 4, 4), color);
            }
            UiIcon::Globe => {
                self.stroke_rounded(Rect(cx - 7, cy - 7, 14, 14), 7, 1, color);
                self.fill(Rect(cx - 6, cy, 12, 1), color);
                self.stroke_rounded(Rect(cx - 3, cy - 7, 6, 14), 3, 1, color);
            }
            UiIcon::Disk => {
                self.stroke_rounded(Rect(cx - 7, cy - 5, 14, 10), 2, 1, color);
                self.fill(Rect(cx - 5, cy + 1, 10, 2), color);
                self.fill(Rect(cx + 3, cy - 3, 2, 2), color);
            }
            UiIcon::User => {
                self.circle(cx, cy - 3, 3, color);
                self.rounded(Rect(cx - 6, cy + 2, 12, 5), 3, color);
            }
            UiIcon::Close => {
                for offset in 0..9 {
                    self.fill(Rect(cx - 4 + offset, cy - 4 + offset, 2, 1), color);
                    self.fill(Rect(cx + 4 - offset, cy - 4 + offset, 2, 1), color);
                }
            }
            UiIcon::Spinner(phase) => {
                let dots = [
                    (0, -5),
                    (4, -4),
                    (5, 0),
                    (4, 4),
                    (0, 5),
                    (-4, 4),
                    (-5, 0),
                    (-4, -4),
                ];
                let active = usize::from(phase % 8);
                for (idx, (dx, dy)) in dots.into_iter().enumerate() {
                    let dist = (idx + 8 - active) % 8;
                    let sz = if dist < 3 { 2 } else { 1 };
                    self.fill(Rect(cx + dx - 1, cy + dy - 1, sz, sz), color);
                }
            }
            UiIcon::ChevronLeft => {
                for i in 0..5 {
                    self.fill(Rect(cx + 2 - i, cy - 4 + i, 2, 2), color);
                    self.fill(Rect(cx + 2 - i, cy + 3 - i, 2, 2), color);
                }
            }
            UiIcon::Plus => {
                self.fill(Rect(cx - 5, cy - 1, 11, 2), color);
                self.fill(Rect(cx - 1, cy - 5, 2, 11), color);
            }
            UiIcon::Minus => {
                self.fill(Rect(cx - 5, cy - 1, 11, 2), color);
            }
            UiIcon::More => {
                self.circle(cx - 5, cy, 1, color);
                self.circle(cx, cy, 1, color);
                self.circle(cx + 5, cy, 1, color);
            }
            UiIcon::Folder => {
                self.rounded(Rect(cx - 7, cy - 5, 6, 3), 1, color);
                self.stroke_rounded(Rect(cx - 7, cy - 3, 14, 9), 2, 1, color);
                self.fill(Rect(cx - 6, cy - 2, 12, 7), color);
            }
            UiIcon::File => {
                self.stroke_rounded(Rect(cx - 5, cy - 7, 10, 14), 2, 1, color);
                self.fill(Rect(cx - 3, cy - 2, 6, 1), color);
                self.fill(Rect(cx - 3, cy + 1, 6, 1), color);
                self.fill(Rect(cx - 3, cy + 4, 4, 1), color);
            }
            UiIcon::Home => {
                for i in 0..6 {
                    self.fill(Rect(cx - i, cy - 6 + i, 2, 2), color);
                    self.fill(Rect(cx + i - 1, cy - 6 + i, 2, 2), color);
                }
                self.stroke_rounded(Rect(cx - 5, cy - 1, 10, 7), 1, 1, color);
                self.fill(Rect(cx - 1, cy + 2, 3, 4), color);
            }
            UiIcon::Trash | UiIcon::TrashFull => {
                self.fill(Rect(cx - 6, cy - 5, 12, 1), color);
                self.fill(Rect(cx - 2, cy - 7, 4, 2), color);
                self.stroke_rounded(Rect(cx - 5, cy - 4, 10, 10), 2, 1, color);
                self.fill(Rect(cx - 2, cy - 1, 1, 5), color);
                self.fill(Rect(cx + 1, cy - 1, 1, 5), color);
            }
            UiIcon::Star => {
                self.fill(Rect(cx - 1, cy - 6, 2, 12), color);
                self.fill(Rect(cx - 6, cy - 1, 12, 2), color);
                self.fill(Rect(cx - 4, cy - 4, 8, 8), color);
            }
            UiIcon::List => {
                for row in [-4, 0, 4] {
                    self.fill(Rect(cx - 6, cy + row - 1, 2, 2), color);
                    self.fill(Rect(cx - 2, cy + row - 1, 8, 2), color);
                }
            }
            UiIcon::Grid => {
                for dy in [-5, 1] {
                    for dx in [-5, 1] {
                        self.rounded(Rect(cx + dx, cy + dy, 4, 4), 1, color);
                    }
                }
            }
            UiIcon::FolderPlus => {
                self.stroke_rounded(Rect(cx - 7, cy - 4, 14, 10), 2, 1, color);
                self.fill(Rect(cx - 7, cy - 6, 6, 2), color);
                self.fill(Rect(cx - 3, cy + 1, 6, 1), color);
                self.fill(Rect(cx, cy - 2, 1, 6), color);
            }
            UiIcon::Copy => {
                self.stroke_rounded(Rect(cx - 5, cy - 6, 8, 9), 1, 1, color);
                self.stroke_rounded(Rect(cx - 2, cy - 3, 8, 9), 1, 1, color);
            }
            UiIcon::Paste => {
                self.stroke_rounded(Rect(cx - 5, cy - 5, 10, 12), 2, 1, color);
                self.rounded(Rect(cx - 3, cy - 7, 6, 3), 1, color);
            }
            UiIcon::Edit => {
                for i in 0..8 {
                    self.fill(Rect(cx - 4 + i, cy + 3 - i, 2, 2), color);
                }
                self.fill(Rect(cx - 6, cy + 5, 12, 1), color);
            }
            UiIcon::Refresh => {
                self.stroke_rounded(Rect(cx - 6, cy - 6, 12, 12), 6, 1, color);
                self.fill(Rect(cx + 2, cy - 6, 4, 3), color);
            }
            UiIcon::Terminal => {
                self.stroke_rounded(Rect(cx - 7, cy - 6, 14, 12), 2, 1, color);
                for i in 0..3 {
                    self.fill(Rect(cx - 4 + i, cy - 2 + i, 2, 1), color);
                    self.fill(Rect(cx - 4 + i, cy + 2 - i, 2, 1), color);
                }
                self.fill(Rect(cx, cy + 2, 4, 1), color);
            }
            UiIcon::Apps => {
                for dy in [-5, -1, 3] {
                    for dx in [-5, -1, 3] {
                        self.fill(Rect(cx + dx, cy + dy, 2, 2), color);
                    }
                }
            }
            UiIcon::AstraMark
            | UiIcon::Wifi
            | UiIcon::WifiOff
            | UiIcon::WifiSignal(_)
            | UiIcon::WifiAlert
            | UiIcon::Ethernet
            | UiIcon::Volume
            | UiIcon::VolumeMid
            | UiIcon::VolumeLow
            | UiIcon::VolumeZero
            | UiIcon::VolumeMute
            | UiIcon::Battery(_, _)
            | UiIcon::BatteryWithLevel(_, _)
            | UiIcon::BatteryLow
            | UiIcon::ControlCenter
            | UiIcon::InputMenu
            | UiIcon::Bluetooth
            | UiIcon::Contrast
            | UiIcon::SunSmall
            | UiIcon::MediaPrev
            | UiIcon::MediaPlay
            | UiIcon::MediaPause
            | UiIcon::MediaNext
            | UiIcon::AudioCast
            | UiIcon::Screenshot
            | UiIcon::Overview
            | UiIcon::ScreenMirror
            | UiIcon::Sliders => {}
            UiIcon::Display => {
                self.stroke_rounded(Rect(cx - 7, cy - 6, 14, 9), 2, 1, color);
                self.fill(Rect(cx - 1, cy + 3, 2, 2), color);
                self.fill(Rect(cx - 4, cy + 5, 8, 1), color);
            }
            UiIcon::Dock => {
                self.stroke_rounded(Rect(cx - 7, cy - 6, 14, 12), 2, 1, color);
                self.rounded_aa(Rect(cx - 5, cy + 1, 10, 3), 1, color, 235);
            }
            UiIcon::Palette => {
                self.stroke_rounded(Rect(cx - 6, cy - 6, 12, 12), 6, 1, color);
                self.circle(cx - 2, cy - 2, 1, color);
                self.circle(cx + 2, cy - 2, 1, color);
                self.circle(cx - 2, cy + 2, 1, color);
            }
            UiIcon::Settings => {
                self.stroke_rounded(Rect(cx - 5, cy - 5, 10, 10), 5, 2, color);
                self.circle(cx, cy, 2, color);
                self.fill(Rect(cx - 1, cy - 7, 2, 2), color);
                self.fill(Rect(cx - 1, cy + 5, 2, 2), color);
                self.fill(Rect(cx - 7, cy - 1, 2, 2), color);
                self.fill(Rect(cx + 5, cy - 1, 2, 2), color);
            }
            UiIcon::Keyboard => {
                self.stroke_rounded(Rect(cx - 7, cy - 5, 14, 10), 2, 1, color);
                for dx in [-4, -1, 2] {
                    self.fill(Rect(cx + dx, cy - 2, 2, 2), color);
                }
                self.fill(Rect(cx - 4, cy + 2, 8, 1), color);
            }
            UiIcon::Logout => {
                self.stroke_rounded(Rect(cx - 6, cy - 6, 8, 12), 2, 1, color);
                self.fill(Rect(cx - 1, cy - 1, 7, 2), color);
                for i in 0..4 {
                    self.fill(Rect(cx + 3 + i, cy - 3 + i, 1, 1), color);
                    self.fill(Rect(cx + 3 + i, cy + 3 - i, 1, 1), color);
                }
            }
            UiIcon::Sun => {
                self.circle(cx, cy, 3, color);
                self.fill(Rect(cx - 1, cy - 7, 2, 2), color);
                self.fill(Rect(cx - 1, cy + 5, 2, 2), color);
                self.fill(Rect(cx - 7, cy - 1, 2, 2), color);
                self.fill(Rect(cx + 5, cy - 1, 2, 2), color);
            }
            UiIcon::Moon => {
                self.stroke_rounded(Rect(cx - 5, cy - 5, 10, 10), 5, 2, color);
                self.fill(Rect(cx + 1, cy - 5, 4, 6), color);
            }
            UiIcon::Info => {
                self.stroke_rounded(Rect(cx - 6, cy - 6, 12, 12), 6, 1, color);
                self.fill(Rect(cx - 1, cy - 3, 2, 1), color);
                self.fill(Rect(cx - 1, cy - 1, 2, 5), color);
            }
            UiIcon::Columns => {
                self.stroke_rounded(Rect(cx - 7, cy - 6, 14, 12), 2, 1, color);
                self.fill(Rect(cx - 2, cy - 5, 1, 10), color);
                self.fill(Rect(cx + 2, cy - 5, 1, 10), color);
            }
            UiIcon::Download => {
                self.fill(Rect(cx - 1, cy - 6, 2, 8), color);
                for i in 0..4 {
                    self.fill(Rect(cx - 3 + i, cy - 1 + i, 2, 1), color);
                    self.fill(Rect(cx + 2 - i, cy - 1 + i, 2, 1), color);
                }
                self.fill(Rect(cx - 6, cy + 5, 12, 2), color);
            }
            UiIcon::Image => {}
        }
    }

    /// Sculpted large icon (40..64 px) for file-grid tiles and App Launcher badges.
    pub fn large_icon(&mut self, rect: Rect, icon: UiIcon, color: Color, theme: Theme) {
        let size = rect.2.min(rect.3).max(28);
        let x = rect.0 + (rect.2 - size) / 2;
        let y = rect.1 + (rect.3 - size) / 2;
        let dark = theme.is_dark();

        match icon {
            UiIcon::Folder => {
                let fw = size;
                let fh = (size * 82) / 100;
                let fy = y + (size - fh) / 2;
                let r = (fw / 7).clamp(5, 10);
                // Soft drop shadow
                self.shadow_level(
                    Rect(x + 1, fy + 4, fw - 2, fh - 4),
                    r,
                    ShadowLevel::Subtle,
                    0.8,
                    theme,
                );
                // Back folder silhouette & tab
                let back_col = color.mix(Color(0, 0, 0), if dark { 58 } else { 42 });
                let tab_w = (fw * 42) / 100;
                let tab_h = (fh * 24) / 100;
                self.rounded_aa(Rect(x, fy, tab_w, tab_h + 6), (r - 1).max(3), back_col, 255);
                self.rounded_aa(
                    Rect(x, fy + tab_h - 2, fw, fh - tab_h + 2),
                    r,
                    back_col,
                    255,
                );
                // Subtle recessed crease above front flap
                let front_y = fy + (fh * 22) / 100;
                let front_h = fh - (fh * 22) / 100;
                self.alpha_fill(Rect(x + 2, front_y - 1, fw - 4, 2), Color(0, 0, 0), 38);
                // Front folder body with luminous top gloss
                let front_rect = Rect(x, front_y, fw, front_h);
                let top_col = color.mix(Color(255, 255, 255), if dark { 46 } else { 62 });
                let bot_col = color.mix(Color(0, 0, 0), if dark { 20 } else { 14 });
                self.gradient(front_rect, r, top_col, bot_col);
                // Glossy top lip highlight
                self.alpha_rounded(
                    Rect(x + 2, front_y + 1, fw - 4, 2),
                    1,
                    Color(255, 255, 255),
                    if dark { 86 } else { 130 },
                );
                self.alpha_stroke_rounded(
                    front_rect,
                    r,
                    1,
                    color.mix(Color(0, 0, 0), 55),
                    if dark { 90 } else { 75 },
                );
            }
            UiIcon::File => {
                // Detailed document sheet with a true 45-degree clipped dog-ear corner & fold shadow.
                let dw = (size * 76) / 100;
                let dh = (size * 92) / 100;
                let dx = x + (size - dw) / 2;
                let dy = y + (size - dh) / 2;
                let r = (dw / 7).clamp(4, 7) as f32;
                let fold = (dw * 28 / 100).clamp(9, 14) as f32;
                let sheet = Rect(dx, dy, dw, dh);
                self.shadow_level(sheet, r as i32, ShadowLevel::Subtle, 0.75, theme);

                let paper_top = if dark {
                    Color(50, 53, 63)
                } else {
                    Color(254, 254, 255)
                };
                let paper_bot = if dark {
                    Color(38, 41, 49)
                } else {
                    Color(240, 243, 249)
                };
                let fold_col = if dark {
                    Color(74, 79, 92)
                } else {
                    Color(220, 226, 238)
                };
                let scale = self.scale as f32;
                let hw = dw as f32 * 0.5;
                let hh = dh as f32 * 0.5;
                let cx = dx as f32 + hw;
                let cy = dy as f32 + hh;
                let cut_offset = hw + hh - fold;
                let bounds = self.clip.intersection(Rect(
                    dx * self.scale,
                    dy * self.scale,
                    dw * self.scale,
                    dh * self.scale,
                ));
                for py in bounds.1..bounds.1 + bounds.3 {
                    let ly = (py as f32 + 0.5) / scale - cy;
                    let vf = ((ly + hh) / dh as f32).clamp(0.0, 1.0);
                    let paper = paper_top.mix(paper_bot, (vf * 255.0).round() as u8);
                    for px in bounds.0..bounds.0 + bounds.2 {
                        let lx = (px as f32 + 0.5) / scale - cx;
                        let base = sdf_box(lx.abs(), ly.abs(), hw, hh, r);
                        let cut = (lx - ly - cut_offset) * std::f32::consts::FRAC_1_SQRT_2;
                        let page = base.max(cut);
                        let fill = (0.5 - page * scale).clamp(0.0, 1.0);
                        if fill <= 0.0 {
                            continue;
                        }
                        self.alpha_fill_scaled(px, py, 1, 1, paper, (fill * 255.0).round() as u8);
                        // Folded dog-ear triangle and subtle shadow under its bottom edge
                        let in_fold_x = lx >= hw - fold;
                        let in_fold_y = ly <= -hh + fold;
                        if in_fold_x && in_fold_y {
                            let fx = (lx - (hw - fold)).clamp(0.0, fold);
                            let fy = (-hh + fold - ly).clamp(0.0, fold);
                            let fold_d = (0.5 - (-fx).max(-fy) * scale).clamp(0.0, 1.0);
                            self.alpha_fill_scaled(
                                px,
                                py,
                                1,
                                1,
                                fold_col,
                                (fill * fold_d * 245.0).round() as u8,
                            );
                        } else if in_fold_x && ly > -hh + fold && ly < -hh + fold + 3.0 {
                            let sh = (1.0 - (ly - (-hh + fold)) / 3.0) * fill;
                            self.alpha_fill_scaled(
                                px,
                                py,
                                1,
                                1,
                                Color(0, 0, 0),
                                (sh * if dark { 42.0 } else { 24.0 }).round() as u8,
                            );
                        }
                        let rim = fill - (0.5 - (page + 0.9) * scale).clamp(0.0, 1.0);
                        if rim > 0.0 {
                            self.alpha_fill_scaled(
                                px,
                                py,
                                1,
                                1,
                                theme.border,
                                (rim * 210.0).round() as u8,
                            );
                        }
                    }
                }
                // Accent header bar + crisp document content lines
                let lx = dx + 7;
                let lw = (dw - 14).max(8);
                let accent_bar = color.mix(theme.text, 40);
                self.rounded_aa(Rect(lx, dy + 9, (lw * 42) / 100, 3), 1, accent_bar, 185);
                let line_col = if dark {
                    Color(148, 156, 172)
                } else {
                    Color(160, 168, 184)
                };
                for (i, frac) in [(0, 96), (1, 100), (2, 84), (3, 66)] {
                    let ly = dy + fold as i32 + 6 + i * 6;
                    if ly + 2 < dy + dh - 6 {
                        self.rounded_aa(Rect(lx, ly, (lw * frac) / 100, 2), 1, line_col, 175);
                    }
                }
            }
            UiIcon::Image => {
                // Detailed thumbnail photo frame for images in Grid view
                let pw = (size * 92) / 100;
                let ph = (size * 78) / 100;
                let px0 = x + (size - pw) / 2;
                let py0 = y + (size - ph) / 2;
                let r = (pw / 7).clamp(5, 8);
                let frame = Rect(px0, py0, pw, ph);
                self.shadow_level(frame, r, ShadowLevel::Subtle, 0.8, theme);
                let mat = if dark {
                    Color(44, 48, 58)
                } else {
                    Color(252, 253, 255)
                };
                self.rounded_aa(frame, r, mat, 255);
                let inner = frame.inset(3, 3);
                let ir = (r - 2).max(2);
                self.gradient(
                    inner,
                    ir,
                    Color(92, 168, 255),
                    color.mix(Color(255, 206, 128), 110),
                );
                // Sun + mountain peaks inside photo frame
                let sx = inner.0 + inner.2 / 4;
                let sy = inner.1 + inner.3 / 3;
                self.rounded_aa(Rect(sx - 4, sy - 4, 8, 8), 4, Color(255, 245, 198), 240);
                self.with_clip(inner, |c| {
                    let base_y = inner.1 + inner.3;
                    for dy_i in 0..(inner.3 * 55 / 100) {
                        let y_row = base_y - 1 - dy_i;
                        let half = (inner.3 * 55 / 100) - dy_i;
                        let pk1 = inner.0 + inner.2 * 34 / 100;
                        c.alpha_fill(
                            Rect(pk1 - half, y_row, half * 2, 1),
                            Color(46, 78, 128),
                            210,
                        );
                        let pk2 = inner.0 + inner.2 * 70 / 100;
                        let half2 = ((inner.3 * 65 / 100) - dy_i).max(0);
                        if half2 > 0 {
                            c.alpha_fill(
                                Rect(pk2 - half2, y_row, half2 * 2, 1),
                                Color(32, 56, 98),
                                230,
                            );
                        }
                    }
                });
                self.alpha_stroke_rounded(frame, r, 1, theme.border, 195);
            }
            _ => {
                // Rounded-square glass app icon tile
                let tile = Rect(x, y, size, size);
                let r = (size * 26) / 100;
                self.shadow_level(tile, r, ShadowLevel::Subtle, 0.85, theme);
                let top_col = color.mix(Color(255, 255, 255), 52);
                let bot_col = color.mix(Color(0, 0, 0), 22);
                self.gradient(tile, r, top_col, bot_col);
                self.alpha_rounded(
                    Rect(x + 2, y + 1, size - 4, (size / 3).max(4)),
                    (r - 2).max(2),
                    Color(255, 255, 255),
                    34,
                );
                self.specular_rim(tile, r, theme, false);
                self.icon(tile, icon, Color(255, 255, 255));
            }
        }
    }

    pub fn tab_surface(&mut self, rect: Rect, theme: Theme, selected: bool, hovered: bool) {
        if selected {
            self.glass(rect, 12, theme, false);
            self.rounded(
                Rect(rect.0 + 11, rect.1 + rect.3 - 3, rect.2 - 22, 2),
                1,
                theme.accent,
            );
        } else if hovered {
            self.rounded(rect, 12, theme.panel);
        }
    }

    pub fn measure_text(&self, text: &str, face: Face, size: u16) -> i32 {
        let font = self.fonts.font_for(face);
        let pixel_size = f32::from(size);
        let width: f32 = text
            .chars()
            .map(|ch| font.metrics(ch, pixel_size).advance_width)
            .sum();
        width.ceil() as i32
    }

    pub fn wrap_text(&self, text: &str, max_width: i32, face: Face, size: u16) -> Vec<String> {
        let max_width = max_width.max(24);
        let mut lines = Vec::new();
        for paragraph in text.lines() {
            let mut current = String::new();
            for word in paragraph.split_whitespace() {
                let candidate = if current.is_empty() {
                    word.to_owned()
                } else {
                    format!("{current} {word}")
                };
                if self.measure_text(&candidate, face, size) <= max_width {
                    current = candidate;
                } else {
                    if !current.is_empty() {
                        lines.push(current);
                    }
                    if self.measure_text(word, face, size) <= max_width {
                        current = word.to_owned();
                    } else {
                        current = String::new();
                        for ch in word.chars() {
                            let next = format!("{current}{ch}");
                            if !current.is_empty()
                                && self.measure_text(&next, face, size) > max_width
                            {
                                lines.push(current);
                                current = ch.to_string();
                            } else {
                                current = next;
                            }
                        }
                    }
                }
            }
            if !current.is_empty() || paragraph.is_empty() {
                lines.push(current);
            }
        }
        if lines.is_empty() {
            lines.push(String::new());
        }
        lines
    }

    pub fn wrapped_text(
        &mut self,
        rect: Rect,
        text: &str,
        size: u16,
        line_height: i32,
        color: Color,
    ) -> i32 {
        let lines = self.wrap_text(text, rect.2, Face::Interface, size);
        let mut y = rect.1;
        for line in &lines {
            if y + line_height > rect.1 + rect.3 {
                break;
            }
            self.text(
                Rect(rect.0, y, rect.2, line_height),
                line,
                Face::Interface,
                size,
                color,
            );
            y += line_height;
        }
        y - rect.1
    }

    pub fn text_centered(&mut self, rect: Rect, text: &str, face: Face, size: u16, color: Color) {
        let width = self.measure_text(text, face, size);
        if width >= rect.2 {
            self.label(rect, text, size, color);
            return;
        }
        let x = rect.0 + (rect.2 - width) / 2;
        self.text(
            Rect(x, rect.1, rect.2 - (x - rect.0), rect.3),
            text,
            face,
            size,
            color,
        );
    }

    pub fn label(&mut self, rect: Rect, label: &str, size: u16, color: Color) {
        self.label_with_face_alpha(rect, label, Face::Interface, size, color, 255);
    }

    pub fn label_with_face(
        &mut self,
        rect: Rect,
        label: &str,
        face: Face,
        size: u16,
        color: Color,
    ) {
        self.label_with_face_alpha(rect, label, face, size, color, 255);
    }

    /// Semibold-emphasized single-line label for notification headers and widget titles.
    pub fn label_semibold(&mut self, rect: Rect, label: &str, size: u16, color: Color) {
        if self.fonts.has_semibold() {
            self.label_with_face_alpha(rect, label, Face::InterfaceSemibold, size, color, 255);
        } else {
            self.label_alpha(rect, label, size, color, 255);
            self.label_alpha(
                Rect(rect.0 + 1, rect.1, rect.2.saturating_sub(1), rect.3),
                label,
                size,
                color,
                115,
            );
        }
    }

    pub fn label_alpha(&mut self, rect: Rect, label: &str, size: u16, color: Color, alpha: u8) {
        self.label_with_face_alpha(rect, label, Face::Interface, size, color, alpha);
    }

    pub fn label_with_face_alpha(
        &mut self,
        rect: Rect,
        label: &str,
        face: Face,
        size: u16,
        color: Color,
        alpha: u8,
    ) {
        if alpha == 0 {
            return;
        }
        let shortened = {
            let font = self.fonts.font_for(face);
            let pixel_size = f32::from(size) * self.scale as f32;
            let available = (rect.2 * self.scale) as f32;
            let ellipsis = font.metrics('…', pixel_size).advance_width;
            let mut width = 0.0;
            let mut cut = 0;
            let mut overflow = false;
            for (index, character) in label.char_indices() {
                width += font.metrics(character, pixel_size).advance_width;
                if width > available {
                    overflow = true;
                    break;
                }
                if width + ellipsis <= available {
                    cut = index + character.len_utf8();
                }
            }
            overflow.then(|| format!("{}…", &label[..cut]))
        };
        let text = shortened.as_deref().unwrap_or(label);
        self.text_alpha(rect, text, face, size, color, alpha);
    }

    /// Renders `draw` at `bounds` with a soft Gaussian-like blurred black drop shadow underneath.
    pub fn draw_with_soft_shadow(
        &mut self,
        bounds: Rect,
        blur_px: i32,
        offset_y: i32,
        shadow_alpha: u8,
        mut draw: impl FnMut(&mut Canvas<'_>, i32, i32),
    ) {
        if shadow_alpha == 0 || blur_px <= 0 || bounds.2 <= 0 || bounds.3 <= 0 {
            draw(self, bounds.0, bounds.1);
            return;
        }
        let pad = blur_px * 2 + offset_y.abs() + 2;
        let lw = bounds.2 + pad * 2;
        let lh = bounds.3 + pad * 2;
        let pw = (lw * self.scale) as usize;
        let ph = (lh * self.scale) as usize;
        let mut mask_pixels = std::mem::take(&mut self.scratch.shadow_buf);
        mask_pixels.resize(pw * ph * 4, 0);
        mask_pixels.fill(0);
        {
            let mut off = Canvas::new(
                &mut mask_pixels,
                self.fonts,
                self.scratch,
                pw as i32,
                ph as i32,
                self.scale,
            );
            draw(&mut off, pad, pad);
        }
        let mut alpha_in = std::mem::take(&mut self.scratch.shadow_alpha);
        let mut alpha_blur = std::mem::take(&mut self.scratch.shadow_blur);
        let mut alpha_tmp = std::mem::take(&mut self.scratch.shadow_tmp);
        alpha_in.resize(pw * ph, 0);
        alpha_blur.resize(pw * ph, 0);
        alpha_tmp.resize(pw * ph, 0);
        for (dst, px) in alpha_in.iter_mut().zip(mask_pixels.as_chunks::<4>().0) {
            *dst = px[3];
        }
        let r = (blur_px * self.scale).clamp(1, 8);
        box_blur_alpha_pass(&alpha_in, &mut alpha_blur, &mut alpha_tmp, pw, ph, r);
        if shadow_alpha < 120 {
            box_blur_alpha_pass(&alpha_blur, &mut alpha_in, &mut alpha_tmp, pw, ph, r);
        } else {
            // Tighter 1px second pass preserves soft edges while keeping high contrast on white/black splits.
            let r2 = self.scale.clamp(1, 4);
            box_blur_alpha_pass(&alpha_blur, &mut alpha_in, &mut alpha_tmp, pw, ph, r2);
        }

        let dst_x0 = (bounds.0 - pad) * self.scale;
        let dst_y0 = (bounds.1 - pad + offset_y) * self.scale;
        let x0 = dst_x0.max(self.clip.0);
        let y0 = dst_y0.max(self.clip.1);
        let x1 = (dst_x0 + pw as i32).min(self.clip.0 + self.clip.2);
        let y1 = (dst_y0 + ph as i32).min(self.clip.1 + self.clip.3);
        let gain = if shadow_alpha >= 120 { 3u16 } else { 1u16 };
        let scale_a = u16::from(shadow_alpha);
        for py in y0..y1 {
            let sy = (py - dst_y0) as usize;
            let src_row = sy * pw;
            let dst_row = (py * self.width) as usize;
            for px in x0..x1 {
                let sx = (px - dst_x0) as usize;
                let ma = (u16::from(alpha_in[src_row + sx]) * gain).min(255);
                if ma == 0 {
                    continue;
                }
                let a = (ma * scale_a + 127) / 255;
                if a == 0 {
                    continue;
                }
                let inv = 255 - a;
                let di = (dst_row + px as usize) * 4;
                self.pixels[di] = ((u16::from(self.pixels[di]) * inv + 127) / 255) as u8;
                self.pixels[di + 1] = ((u16::from(self.pixels[di + 1]) * inv + 127) / 255) as u8;
                self.pixels[di + 2] = ((u16::from(self.pixels[di + 2]) * inv + 127) / 255) as u8;
                self.pixels[di + 3] =
                    ((u16::from(self.pixels[di + 3]) * inv + 255 * a + 127) / 255) as u8;
            }
        }

        self.scratch.shadow_buf = mask_pixels;
        self.scratch.shadow_alpha = alpha_in;
        self.scratch.shadow_blur = alpha_blur;
        self.scratch.shadow_tmp = alpha_tmp;
        draw(self, bounds.0, bounds.1);
    }

    pub fn text(&mut self, rect: Rect, text: &str, face: Face, size: u16, color: Color) {
        self.text_alpha(rect, text, face, size, color, 255);
    }

    pub fn text_alpha(
        &mut self,
        rect: Rect,
        text: &str,
        face: Face,
        size: u16,
        color: Color,
        opacity: u8,
    ) {
        if opacity == 0 {
            return;
        }
        let mut pen = (rect.0 * self.scale) as f32;
        let baseline = (rect.1 + (rect.3 + i32::from(size)) / 2 - 2) * self.scale;
        let clip = Rect(
            rect.0 * self.scale,
            rect.1 * self.scale,
            rect.2 * self.scale,
            rect.3 * self.scale,
        );
        let pixel_size = size * self.scale as u16;
        let op = u16::from(opacity);
        for character in text.chars() {
            let fonts = &mut self.fonts;
            if fonts.cache.len() >= 2048 {
                fonts.cache.clear();
            }
            let key = (face, character, pixel_size);
            let (metrics, bitmap) = if let Some(entry) = fonts.cache.get(&key) {
                entry
            } else {
                let rendered = fonts
                    .font_for(face)
                    .rasterize(character, f32::from(pixel_size));
                fonts.cache.entry(key).or_insert(rendered)
            };
            let x = pen.round() as i32 + metrics.xmin;
            let y = baseline - metrics.ymin - metrics.height as i32;
            for (row, alpha_row) in bitmap.chunks(metrics.width.max(1)).enumerate() {
                for (column, alpha) in alpha_row.iter().copied().enumerate() {
                    let (x, y) = (x + column as i32, y + row as i32);
                    if alpha == 0 || !self.clip.contains(x, y) || !clip.contains(x, y) {
                        continue;
                    }
                    let a = if op == 255 {
                        u16::from(alpha)
                    } else {
                        (u16::from(alpha) * op + 127) / 255
                    };
                    if a == 0 {
                        continue;
                    }
                    let i = (y * self.width + x) as usize * 4;
                    let inv = 255 - a;
                    for (destination, channel) in self.pixels[i..i + 3]
                        .iter_mut()
                        .zip([color.2, color.1, color.0])
                    {
                        *destination =
                            ((u16::from(*destination) * inv + u16::from(channel) * a + 127) / 255)
                                as u8;
                    }
                    self.pixels[i + 3] =
                        ((u16::from(self.pixels[i + 3]) * inv + 255 * a + 127) / 255) as u8;
                }
            }
            pen += metrics.advance_width;
            if pen >= (clip.0 + clip.2) as f32 {
                break;
            }
        }
    }
}

fn sample_rgb_bilinear(buf: &[u8], w: usize, h: usize, fx: f32, fy: f32) -> (f32, f32, f32) {
    let cx = fx.clamp(0.0, (w - 1) as f32);
    let cy = fy.clamp(0.0, (h - 1) as f32);
    let x0 = cx.floor() as usize;
    let y0 = cy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = cx - x0 as f32;
    let ty = cy - y0 as f32;
    let w00 = (1.0 - tx) * (1.0 - ty);
    let w10 = tx * (1.0 - ty);
    let w01 = (1.0 - tx) * ty;
    let w11 = tx * ty;
    let i00 = (y0 * w + x0) * 3;
    let i10 = (y0 * w + x1) * 3;
    let i01 = (y1 * w + x0) * 3;
    let i11 = (y1 * w + x1) * 3;
    let r = f32::from(buf[i00]) * w00
        + f32::from(buf[i10]) * w10
        + f32::from(buf[i01]) * w01
        + f32::from(buf[i11]) * w11;
    let g = f32::from(buf[i00 + 1]) * w00
        + f32::from(buf[i10 + 1]) * w10
        + f32::from(buf[i01 + 1]) * w01
        + f32::from(buf[i11 + 1]) * w11;
    let b = f32::from(buf[i00 + 2]) * w00
        + f32::from(buf[i10 + 2]) * w10
        + f32::from(buf[i01 + 2]) * w01
        + f32::from(buf[i11 + 2]) * w11;
    (r, g, b)
}

fn sdf_box(dx: f32, dy: f32, half_w: f32, half_h: f32, r: f32) -> f32 {
    let qx = dx - (half_w - r);
    let qy = dy - (half_h - r);
    if qx > 0.0 && qy > 0.0 {
        (qx * qx + qy * qy).sqrt() - r
    } else {
        qx.max(qy) - r
    }
}

fn box_blur_pass(
    src: &[u8],
    dst: &mut [u8],
    temp: &mut [u8],
    width: usize,
    height: usize,
    radius: i32,
) {
    let r = radius as isize;
    let win = (2 * r + 1) as u32;
    let w = width as isize;
    let h = height as isize;

    // Horizontal pass
    for row in 0..height {
        let row_off = row * width * 3;
        let mut sums = [0u32; 3];
        for k in -r..=r {
            let cx = k.clamp(0, w - 1) as usize;
            let idx = row_off + cx * 3;
            sums[0] += u32::from(src[idx]);
            sums[1] += u32::from(src[idx + 1]);
            sums[2] += u32::from(src[idx + 2]);
        }
        for col in 0..width {
            let out_idx = row_off + col * 3;
            temp[out_idx] = (sums[0] / win) as u8;
            temp[out_idx + 1] = (sums[1] / win) as u8;
            temp[out_idx + 2] = (sums[2] / win) as u8;

            let left_x = (col as isize - r).clamp(0, w - 1) as usize;
            let right_x = (col as isize + r + 1).clamp(0, w - 1) as usize;
            let li = row_off + left_x * 3;
            let ri = row_off + right_x * 3;
            sums[0] = sums[0] + u32::from(src[ri]) - u32::from(src[li]);
            sums[1] = sums[1] + u32::from(src[ri + 1]) - u32::from(src[li + 1]);
            sums[2] = sums[2] + u32::from(src[ri + 2]) - u32::from(src[li + 2]);
        }
    }

    // Vertical pass
    for col in 0..width {
        let mut sums = [0u32; 3];
        for k in -r..=r {
            let cy = k.clamp(0, h - 1) as usize;
            let idx = (cy * width + col) * 3;
            sums[0] += u32::from(temp[idx]);
            sums[1] += u32::from(temp[idx + 1]);
            sums[2] += u32::from(temp[idx + 2]);
        }
        for row in 0..height {
            let out_idx = (row * width + col) * 3;
            dst[out_idx] = (sums[0] / win) as u8;
            dst[out_idx + 1] = (sums[1] / win) as u8;
            dst[out_idx + 2] = (sums[2] / win) as u8;

            let top_y = (row as isize - r).clamp(0, h - 1) as usize;
            let bot_y = (row as isize + r + 1).clamp(0, h - 1) as usize;
            let ti = (top_y * width + col) * 3;
            let bi = (bot_y * width + col) * 3;
            sums[0] = sums[0] + u32::from(temp[bi]) - u32::from(temp[ti]);
            sums[1] = sums[1] + u32::from(temp[bi + 1]) - u32::from(temp[ti + 1]);
            sums[2] = sums[2] + u32::from(temp[bi + 2]) - u32::from(temp[ti + 2]);
        }
    }
}

fn box_blur_alpha_pass(
    src: &[u8],
    dst: &mut [u8],
    temp: &mut [u8],
    width: usize,
    height: usize,
    radius: i32,
) {
    let r = radius as isize;
    let win = (2 * r + 1) as u32;
    let w = width as isize;
    let h = height as isize;

    for row in 0..height {
        let row_off = row * width;
        let mut sum = 0u32;
        for k in -r..=r {
            sum += u32::from(src[row_off + k.clamp(0, w - 1) as usize]);
        }
        for col in 0..width {
            temp[row_off + col] = (sum / win) as u8;
            let lx = (col as isize - r).clamp(0, w - 1) as usize;
            let rx = (col as isize + r + 1).clamp(0, w - 1) as usize;
            sum = sum + u32::from(src[row_off + rx]) - u32::from(src[row_off + lx]);
        }
    }

    for col in 0..width {
        let mut sum = 0u32;
        for k in -r..=r {
            sum += u32::from(temp[k.clamp(0, h - 1) as usize * width + col]);
        }
        for row in 0..height {
            dst[row * width + col] = (sum / win) as u8;
            let ty = (row as isize - r).clamp(0, h - 1) as usize;
            let by = (row as isize + r + 1).clamp(0, h - 1) as usize;
            sum = sum + u32::from(temp[by * width + col]) - u32::from(temp[ty * width + col]);
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShadowLevel {
    #[default]
    None,
    Subtle,
    Medium,
    Overlay,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GlassStyle {
    pub radius: i32,
    pub tint: Color,
    pub alpha: u8,
    pub blur: i32,
    pub elevated: bool,
    pub reduced_transparency: bool,
    pub refraction: bool,
    pub pointer: Option<(i32, i32)>,
    pub shadow: ShadowLevel,
    pub sheen_intensity: u8,
}

impl GlassStyle {
    /// Applies user `Appearance` settings (`reduced_transparency` and `glass_intensity`).
    pub fn with_appearance(mut self, appearance: Appearance) -> Self {
        self.reduced_transparency = appearance.reduced_transparency;
        self.alpha = appearance.effective_glass_alpha(self.alpha);
        self.blur = appearance.effective_glass_blur(self.blur);
        self
    }
}

#[derive(Clone, Copy)]
pub enum ToolbarIcon {
    Add,
    Menu,
    Close,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UiIcon {
    Check,
    ChevronDown,
    ChevronsUpDown,
    ChevronRight,
    Search,
    Sidebar,
    Eye,
    EyeOff,
    Warning,
    Error,
    Lock,
    Power,
    Reboot,
    Globe,
    Disk,
    User,
    Close,
    Spinner(u8),
    ChevronLeft,
    Plus,
    Minus,
    More,
    Folder,
    File,
    Home,
    Trash,
    TrashFull,
    Star,
    List,
    Grid,
    FolderPlus,
    Copy,
    Paste,
    Edit,
    Refresh,
    Terminal,
    Apps,
    AstraMark,
    Wifi,
    WifiOff,
    WifiSignal(u8),
    WifiAlert,
    Ethernet,
    Volume,
    VolumeMid,
    VolumeLow,
    VolumeZero,
    VolumeMute,
    Battery(u8, bool),
    BatteryWithLevel(u8, bool),
    BatteryLow,
    ControlCenter,
    InputMenu,
    Bluetooth,
    Contrast,
    Display,
    Dock,
    Palette,
    Settings,
    Keyboard,
    Logout,
    Sun,
    SunSmall,
    Moon,
    Sliders,
    Info,
    Columns,
    Download,
    Image,
    MediaPrev,
    MediaPlay,
    MediaPause,
    MediaNext,
    AudioCast,
    Screenshot,
    Overview,
    ScreenMirror,
}

impl UiIcon {
    /// Logical width reserved for this icon in horizontal rows such as the menu bar.
    pub const fn logical_width(self) -> i32 {
        match self {
            Self::Battery(_, _) => 24,
            Self::BatteryWithLevel(_, _) => 26,
            Self::BatteryLow
            | Self::Wifi
            | Self::WifiOff
            | Self::WifiSignal(_)
            | Self::WifiAlert
            | Self::Ethernet
            | Self::Volume
            | Self::VolumeMid
            | Self::VolumeLow
            | Self::VolumeMute
            | Self::InputMenu => 18,
            Self::Contrast | Self::Overview | Self::ScreenMirror | Self::Screenshot => 20,
            _ => Metrics::ICON_SMALL,
        }
    }
}

pub fn save_png_bgra(path: &Path, width: u32, height: u32, bgra: &[u8]) -> Result<(), Error> {
    let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
    for px in bgra.as_chunks::<4>().0 {
        rgb.push(px[2]);
        rgb.push(px[1]);
        rgb.push(px[0]);
    }
    write_rgb_png(path, width, height, &rgb)
}

pub fn save_png_rgba(path: &Path, width: u32, height: u32, rgba: &[u8]) -> Result<(), Error> {
    let mut rgb = Vec::with_capacity((width as usize) * (height as usize) * 3);
    for px in rgba.as_chunks::<4>().0 {
        rgb.push(px[0]);
        rgb.push(px[1]);
        rgb.push(px[2]);
    }
    write_rgb_png(path, width, height, &rgb)
}

fn write_rgb_png(path: &Path, width: u32, height: u32, rgb: &[u8]) -> Result<(), Error> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let file = std::fs::File::create(path)?;
    let writer = std::io::BufWriter::new(file);
    let mut encoder = png::Encoder::new(writer, width, height);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let mut png_writer = encoder.write_header()?;
    png_writer.write_image_data(rgb)?;
    Ok(())
}

fn window_control_glyph_sdf(kind: u8, sx: f32, sy: f32) -> f32 {
    match kind {
        // window-control-close.svg: M3.967 3.967 L10.033 10.033 M10.033 3.967 L3.967 10.033
        0 => {
            let d1 = status_icons::line((sx, sy), (3.967, 3.967), (10.033, 10.033), 0.56);
            let d2 = status_icons::line((sx, sy), (10.033, 3.967), (3.967, 10.033), 0.56);
            d1.min(d2)
        }
        // window-control-minimize.svg: M3.267 6.4 H10.733
        1 => status_icons::line((sx, sy), (3.267, 6.4), (10.733, 6.4), 0.56),
        // window-control-maximize.svg: M7.5 3.6 H10.4 V6.5 M6.5 10.4 H3.6 V7.5
        2 => {
            let tr_h = status_icons::line((sx, sy), (7.5, 3.6), (10.4, 3.6), 0.56);
            let tr_v = status_icons::line((sx, sy), (10.4, 3.6), (10.4, 6.5), 0.56);
            let bl_h = status_icons::line((sx, sy), (6.5, 10.4), (3.6, 10.4), 0.56);
            let bl_v = status_icons::line((sx, sy), (3.6, 10.4), (3.6, 7.5), 0.56);
            tr_h.min(tr_v).min(bl_h).min(bl_v)
        }
        // window-control-restore.svg: M8.45 3.05 V5.55 H10.95 M5.55 10.95 V8.45 H3.05
        _ => {
            let tr_v = status_icons::line((sx, sy), (8.45, 3.05), (8.45, 5.55), 0.60);
            let tr_h = status_icons::line((sx, sy), (8.45, 5.55), (10.95, 5.55), 0.60);
            let bl_v = status_icons::line((sx, sy), (5.55, 10.95), (5.55, 8.45), 0.60);
            let bl_h = status_icons::line((sx, sy), (5.55, 8.45), (3.05, 8.45), 0.60);
            tr_v.min(tr_h).min(bl_v).min(bl_h)
        }
    }
}

fn interp_stops(table: &[(f32, f32)], x: f32) -> f32 {
    if x <= table[0].0 {
        return table[0].1;
    }
    for pair in table.windows(2) {
        if x <= pair[1].0 {
            let t = (x - pair[0].0) / (pair[1].0 - pair[0].0);
            return pair[0].1 + t * (pair[1].1 - pair[0].1);
        }
    }
    table.last().map_or(0.0, |entry| entry.1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::TempDir;

    #[test]
    fn preview_pixels_preserve_thin_details_when_scaled_down() {
        let preview = render_offscreen(1, 1, 1, |canvas| {
            canvas.draw_pixels(
                Rect(0, 0, 1, 1),
                (2, 1),
                &[0, 0, 0, 255, 255, 255, 255, 255],
            );
        })
        .unwrap();
        assert_eq!(preview.pixels, [128, 128, 128, 255]);
    }

    #[test]
    fn themes_meet_wcag_contrast_targets() {
        for theme in [
            Theme::light(),
            Theme::dark(),
            Theme::for_settings(ThemeMode::Light),
            Theme::for_settings(ThemeMode::Dark),
        ] {
            assert!(theme.text.contrast_ratio(theme.background) >= 4.5);
            assert!(theme.text.contrast_ratio(theme.panel) >= 4.5);
            assert!(theme.text.contrast_ratio(theme.sidebar) >= 4.5);
            assert!(theme.secondary.contrast_ratio(theme.background) >= 4.5);
            assert!(theme.secondary.contrast_ratio(theme.panel) >= 4.5);
            assert!(theme.secondary.contrast_ratio(theme.sidebar) >= 4.5);
            assert!(theme.on_accent.contrast_ratio(theme.accent) >= 3.0);
            assert!(theme.on_accent.contrast_ratio(theme.accent_fill) >= 4.5);
            assert!(theme.on_accent.contrast_ratio(theme.danger) >= 3.0);
            assert!(theme.on_accent.contrast_ratio(theme.danger_fill) >= 4.5);
            assert!(theme.accent.contrast_ratio(theme.background) >= 3.0);
            assert_eq!(theme.on_accent, Color(255, 255, 255));
        }
    }

    #[test]
    fn dark_settings_surfaces_use_neutral_grays() {
        for theme in [
            Theme::light(),
            Theme::dark(),
            Theme::for_settings(ThemeMode::Light),
            Theme::for_settings(ThemeMode::Dark),
        ] {
            for Color(r, g, b) in [
                theme.background,
                theme.sidebar,
                theme.panel,
                theme.highlight,
                theme.border,
                theme.separator,
                theme.text,
                theme.secondary,
                theme.tertiary,
            ] {
                assert_eq!((r, g), (g, b));
            }
        }
        let light_settings = Theme::for_settings(ThemeMode::Light);
        assert!(
            light_settings.sidebar.relative_luminance()
                < light_settings.background.relative_luminance()
        );
        assert!(
            light_settings.background.relative_luminance()
                < light_settings.panel.relative_luminance()
        );
        let theme = Theme::for_settings(ThemeMode::Dark);
        assert!(Theme::dark().background.relative_luminance() < theme.background.relative_luminance());
        assert!(theme.background.relative_luminance() < theme.panel.relative_luminance());
    }

    #[test]
    fn rect_layout_helpers_split_and_center() {
        let area = Rect(10, 20, 400, 300);
        let (left, right) = area.split_left(180, 12);
        assert_eq!(left, Rect(10, 20, 180, 300));
        assert_eq!(right, Rect(202, 20, 208, 300));
        assert_eq!(area.center_in(100, 80), Rect(160, 130, 100, 80));
    }

    #[test]
    fn offscreen_surface_renders_and_writes_valid_png() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("sample.png");
        let surface = render_offscreen(120, 80, 2, |canvas| {
            canvas.wallpaper(Rect(0, 0, 120, 80), Theme::dark());
            canvas.card(Rect(10, 10, 100, 60), 20, Theme::dark(), true, false);
        })
        .unwrap();
        assert_eq!(surface.width, 240);
        assert_eq!(surface.height, 160);
        surface.save_png(&path).unwrap();
        let bytes = std::fs::read(&path).unwrap();
        assert!(bytes.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(bytes.windows(4).any(|w| w == b"IEND"));
    }

    #[test]
    fn refraction_handles_edge_clipped_rects_safely() {
        let surface = render_offscreen(100, 80, 1, |canvas| {
            canvas.wallpaper(Rect(0, 0, 100, 80), Theme::dark());
            canvas.glass_surface(
                Rect(-10, -5, 60, 40),
                GlassStyle {
                    radius: 16,
                    tint: Color(90, 90, 96),
                    alpha: 160,
                    blur: 8,
                    elevated: true,
                    reduced_transparency: false,
                    refraction: true,
                    pointer: Some((15, 15)),
                    shadow: ShadowLevel::Medium,
                    sheen_intensity: 0,
                },
                Theme::dark(),
            );
        })
        .unwrap();
        assert!(surface.pixels.iter().any(|&p| p > 0));
    }

    #[test]
    fn glass_surface_has_no_pointer_glow() {
        let render = |pointer: Option<(i32, i32)>| {
            render_offscreen(100, 60, 1, |canvas| {
                canvas.fill(Rect(0, 0, 100, 60), Color(20, 24, 32));
                canvas.glass_surface(
                    Rect(10, 10, 80, 40),
                    GlassStyle {
                        radius: 20,
                        tint: Color(80, 80, 88),
                        alpha: 150,
                        blur: 6,
                        elevated: false,
                        reduced_transparency: false,
                        refraction: true,
                        pointer,
                        shadow: ShadowLevel::None,
                        sheen_intensity: 200,
                    },
                    Theme::dark(),
                );
            })
            .unwrap()
        };
        let without = render(None);
        let with_pointer = render(Some((50, 30)));
        assert_eq!(with_pointer.pixels, without.pixels);
    }

    #[test]
    fn analytical_shadow_decays_monotonically() {
        let surface = render_offscreen(140, 140, 1, |canvas| {
            canvas.fill(Rect(0, 0, 140, 140), Color(255, 255, 255));
            canvas.shadow_level(
                Rect(40, 20, 60, 40),
                16,
                ShadowLevel::Overlay,
                1.0,
                Theme::light(),
            );
        })
        .unwrap();
        let mut prev = 0u8;
        for y in 62..110 {
            let idx = (y * 140 + 70) * 4;
            let brightness = surface.pixels[idx];
            assert!(
                brightness >= prev,
                "shadow brightness should increase monotonically away from card: y={y} prev={prev} cur={brightness}"
            );
            prev = brightness;
        }
    }

    #[test]
    fn appearance_glass_intensity_scales_and_parses_backwards_compatibly() {
        let clear = Appearance {
            glass_intensity: 0,
            ..Appearance::default()
        };
        let balanced = Appearance::default();
        let tinted = Appearance {
            glass_intensity: 100,
            ..balanced
        };
        let solid = Appearance {
            reduced_transparency: true,
            ..clear
        };
        assert_eq!(balanced.effective_glass_alpha(200), 200);
        assert!(clear.effective_glass_alpha(200) < balanced.effective_glass_alpha(200));
        assert!(tinted.effective_glass_alpha(200) > balanced.effective_glass_alpha(200));
        assert_eq!(solid.effective_glass_alpha(200), 255);
        assert_eq!(solid.effective_glass_blur(12), 0);
        assert!(clear.effective_glass_blur(12) < tinted.effective_glass_blur(12));

        let dir = TempDir::new().unwrap();
        let legacy = dir.path().join("legacy.toml");
        std::fs::write(
            &legacy,
            "theme = \"dark\"\nreduced_motion = true\nreduced_transparency = false\n",
        )
        .unwrap();
        let parsed = read_appearance(&legacy).unwrap();
        assert_eq!(parsed.mode, ThemeMode::Dark);
        assert!(parsed.reduced_motion);
        assert_eq!(parsed.glass_intensity, 50);
        assert!(!parsed.colored_window_controls);
        assert!(!parsed.menu_bar_background);
        assert!(!parsed.show_battery_percentage);
        assert!(!parsed.show_menu_bar_sound);
        assert!(parsed.show_menu_bar_input);

        let full = dir.path().join("full.toml");
        std::fs::write(
            &full,
            "theme = \"light\"\nreduced_motion = false\nreduced_transparency = false\nglass_intensity = 82\ncolored_window_controls = true\nmenu_bar_background = true\nshow_battery_percentage = true\nshow_menu_bar_sound = true\nshow_menu_bar_input = false\n",
        )
        .unwrap();
        let parsed_full = read_appearance(&full).unwrap();
        assert_eq!(parsed_full.glass_intensity, 82);
        assert!(parsed_full.colored_window_controls);
        assert!(parsed_full.menu_bar_background);
        assert!(parsed_full.show_battery_percentage);
        assert!(parsed_full.show_menu_bar_sound);
        assert!(!parsed_full.show_menu_bar_input);
    }

    #[test]
    fn window_chrome_and_large_icons_render_cleanly() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = Theme::for_mode(mode);
            let surface = render_offscreen(420, 260, 1, |canvas| {
                canvas.clear_transparent();
                canvas.window_chrome(
                    420,
                    260,
                    52,
                    Some(WindowSidebar {
                        width: 140,
                        toolbar_scrolled: true,
                    }),
                    theme,
                    Appearance::default(),
                );
                canvas.large_icon(Rect(160, 80, 52, 52), UiIcon::Folder, theme.accent, theme);
                canvas.large_icon(Rect(230, 80, 52, 52), UiIcon::File, theme.secondary, theme);
                canvas.large_icon(Rect(300, 80, 52, 52), UiIcon::Terminal, theme.accent, theme);
            })
            .unwrap();
            // Corner pixel outside rounded window radius must remain transparent
            assert_eq!(surface.pixels[3], 0);
            // Center pixel must be opaque
            let mid = (130 * 420 + 210) * 4;
            assert_eq!(surface.pixels[mid + 3], 255);
            let sidebar_edge = (130 * 420 + 3) * 4;
            assert_ne!(
                &surface.pixels[sidebar_edge..sidebar_edge + 3],
                &surface.pixels[mid..mid + 3],
            );
            let header = (28 * 420 + 210) * 4;
            let toolbar = theme.panel.mix(theme.sidebar, 64);
            assert_eq!(
                &surface.pixels[header..header + 4],
                &[toolbar.2, toolbar.1, toolbar.0, 255],
            );
        }
    }

    #[test]
    fn text_alpha_traffic_lights_and_vector_icons_work() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            let theme = Theme::for_mode(mode);
            let surface = render_offscreen(360, 220, 2, |canvas| {
                canvas.clear_transparent();
                canvas.rounded_aa(Rect(0, 0, 360, 220), 14, theme.background, 168);
                canvas.traffic_light(
                    Rect(14, 19, 14, 14),
                    Color(238, 90, 106),
                    255,
                    31,
                    Color(0, 0, 0),
                    153,
                    Some(0),
                );
                canvas.traffic_light(
                    Rect(37, 19, 14, 14),
                    Color(244, 182, 63),
                    255,
                    31,
                    Color(0, 0, 0),
                    153,
                    Some(1),
                );
                canvas.traffic_light(
                    Rect(60, 19, 14, 14),
                    Color(60, 198, 138),
                    255,
                    31,
                    Color(0, 0, 0),
                    153,
                    Some(2),
                );
                canvas.text(
                    Rect(24, 80, 310, 24),
                    "AstraOS · Київ іїєґ · Ёжъ",
                    Face::Interface,
                    14,
                    theme.text,
                );
                canvas.text(
                    Rect(24, 112, 310, 24),
                    "echo 'їєґ ёъ'",
                    Face::Mono,
                    15,
                    theme.text,
                );
                for (i, icon) in [
                    UiIcon::Folder,
                    UiIcon::File,
                    UiIcon::Image,
                    UiIcon::Home,
                    UiIcon::Display,
                    UiIcon::Download,
                    UiIcon::Trash,
                    UiIcon::Disk,
                    UiIcon::List,
                    UiIcon::Grid,
                    UiIcon::Columns,
                    UiIcon::Search,
                    UiIcon::ChevronLeft,
                    UiIcon::ChevronRight,
                    UiIcon::More,
                ]
                .into_iter()
                .enumerate()
                {
                    canvas.icon(Rect(16 + i as i32 * 22, 160, 16, 16), icon, theme.accent);
                }
            })
            .unwrap();
            // Translucent rounded surface stays at 168 alpha, and text over it raises alpha cleanly.
            let body_px = ((195 * 2) * surface.width + (300 * 2)) as usize * 4;
            let body_a = surface.pixels[body_px + 3];
            assert_eq!(body_a, 168);
            let mut max_text_a = 0u8;
            for py in (80 * 2)..(104 * 2) {
                for px in (24 * 2)..(300 * 2) {
                    let a = surface.pixels[((py * surface.width + px) * 4 + 3) as usize];
                    max_text_a = max_text_a.max(a);
                }
            }
            assert!(
                max_text_a > body_a,
                "glyph alpha ({max_text_a}) must composite above translucent body ({body_a})"
            );
            // Close dot off-glyph pixel matches flat #EE5A6A (RGB 238, 90, 106).
            let dot_px = ((26 * 2) * surface.width + (17 * 2)) as usize * 4;
            assert_eq!(surface.pixels[dot_px + 3], 255);
            assert_eq!(surface.pixels[dot_px + 2], 238);
            assert_eq!(surface.pixels[dot_px + 1], 90);
            assert_eq!(surface.pixels[dot_px], 106);
        }
    }

    #[test]
    fn dock_tray_keeps_its_highlight_on_the_upper_edge() {
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for scale in [1, 2] {
                let tray = Rect(12, 12, 120, 52);
                let frame = render_offscreen(144, 76, scale, |canvas| {
                    canvas.clear_transparent();
                    canvas.dock_glass(
                        tray,
                        16,
                        None,
                        None,
                        Appearance {
                            mode,
                            ..Appearance::default()
                        },
                        false,
                    );
                })
                .unwrap();
                let center_x = (tray.0 + tray.2 / 2) * scale;
                let gray = |y| i32::from(frame.pixels[((y * frame.width + center_x) * 4) as usize]);
                let center = gray((tray.1 + tray.3 / 2) * scale);
                let upper_highlight = gray(tray.1 * scale) - center;
                let lower_highlight = gray((tray.1 + tray.3) * scale - 1) - center;
                assert!(upper_highlight > 24);
                assert!(lower_highlight * 5 < upper_highlight);
            }
        }
    }

    #[test]
    fn translucent_glass_surface_has_no_top_or_bottom_shadow_bands() {
        for theme in [Theme::light(), Theme::dark()] {
            let tint = if theme.is_dark() {
                Color(38, 38, 42)
            } else {
                Color(255, 255, 255)
            };
            let menu = Rect(40, 40, 200, 260);
            let surface = render_offscreen(300, 340, 1, |canvas| {
                canvas.clear_transparent();
                canvas.glass_surface(
                    menu,
                    GlassStyle {
                        radius: Metrics::RADIUS_MENU,
                        tint,
                        alpha: 214,
                        blur: 12,
                        elevated: true,
                        reduced_transparency: false,
                        refraction: true,
                        pointer: None,
                        shadow: ShadowLevel::Overlay,
                        sheen_intensity: 95,
                    },
                    theme,
                );
            })
            .unwrap();

            let px = |x: i32, y: i32| -> [u8; 4] {
                let i = (y * surface.width + x) as usize * 4;
                [
                    surface.pixels[i],
                    surface.pixels[i + 1],
                    surface.pixels[i + 2],
                    surface.pixels[i + 3],
                ]
            };

            // Well below the 6px top inner-depth highlight and above the 2px bottom rim,
            // pixels inside the radius-height bands (y = 50, 286) must match the middle (y = 170)
            // with zero shadow bleed-through into the translucent menu interior.
            let mid = px(140, 170);
            let top_band = px(140, 50);
            let bot_band = px(140, 286);
            assert_eq!(mid[3], 214, "menu interior must preserve translucent alpha");
            assert_eq!(
                top_band, mid,
                "top radius band must match interior without shadow stripe"
            );
            assert_eq!(
                bot_band, mid,
                "bottom radius band must match interior without shadow stripe"
            );

            // Drop shadow outside the menu bounds must still render cleanly.
            assert!(
                px(140, menu.1 + menu.3 + 8)[3] > 0,
                "outer drop shadow below menu must remain visible"
            );

            // Straight top/bottom rim pixels must maintain valid premultiplied alpha (rgb <= a).
            for y in [menu.1, menu.1 + 1, menu.1 + menu.3 - 2, menu.1 + menu.3 - 1] {
                let p = px(140, y);
                assert!(
                    p[0] <= p[3] && p[1] <= p[3] && p[2] <= p[3],
                    "straight rim pixel at y={y} must have valid premultiplied alpha: {p:?}"
                );
            }
        }
    }

    #[test]
    fn off_clip_specular_rim_and_negative_rect_splits_do_not_panic() {
        let neg = Rect(10, 20, -15, -8);
        assert_eq!(neg.split_left(44, 12).0.2, 0);
        assert_eq!(neg.split_right(44, 12).1.2, 0);
        assert_eq!(neg.split_top(44, 12).0.3, 0);
        assert_eq!(neg.split_bottom(44, 12).1.3, 0);

        let surface = render_offscreen(120, 80, 1, |canvas| {
            let theme = Theme::light();
            // Horizontally off-clip to the right and left must be a safe no-op.
            canvas.specular_rim(Rect(200, 10, 60, 32), 10, theme, true);
            canvas.specular_rim(Rect(-100, 10, 60, 32), 10, theme, false);
            canvas.with_clip(Rect(20, 20, 40, 40), |c| {
                c.specular_rim(Rect(80, 20, 40, 40), 8, theme, true);
                c.specular_rim(Rect(0, 20, 10, 40), 8, theme, true);
            });
        })
        .unwrap();
        assert_eq!((surface.width, surface.height), (120, 80));
    }

    #[test]
    fn inter_medium_semibold_weights_and_soft_shadow_render() {
        let render_text = |face| {
            render_offscreen(90, 30, 1, |canvas| {
                canvas.clear_transparent();
                canvas.label_with_face(Rect(8, 0, 74, 30), "Astra", face, 13, Color(255, 255, 255));
            })
            .unwrap()
        };
        let regular = render_text(Face::Interface);
        let medium = render_text(Face::InterfaceMedium);
        let semibold = render_text(Face::InterfaceSemibold);
        let coverage = |s: &OffscreenSurface| -> u64 {
            s.pixels
                .as_chunks::<4>()
                .0
                .iter()
                .map(|px| u64::from(px[3]))
                .sum()
        };
        if Path::new(INTER_TTC_PATH).exists() {
            assert!(coverage(&medium) > coverage(&regular));
            assert!(coverage(&semibold) > coverage(&medium));
        }

        let shadowed = render_offscreen(60, 30, 1, |canvas| {
            canvas.fill(Rect(0, 0, 60, 30), Color(245, 241, 238));
            canvas.draw_with_soft_shadow(Rect(10, 0, 40, 30), 2, 1, 135, |canvas, ox, oy| {
                canvas.label_with_face(
                    Rect(ox, oy, 40, 30),
                    "EN",
                    Face::InterfaceSemibold,
                    13,
                    Color(255, 255, 255),
                );
            });
        })
        .unwrap();
        let min_luma = shadowed
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .map(|px| Color(px[2], px[1], px[0]).relative_luminance())
            .fold(1.0_f32, f32::min);
        assert!(min_luma < 0.72, "soft shadow must darken around white glyphs, got min luma {min_luma}");
    }

    #[test]
    fn icon_image_contain_fits_wide_aspect_without_cropping() {
        // 16x8 solid orange icon rendered inside a 16x16 square should keep top/bottom margins empty.
        let wide = AppIconImage::from_rgba(16, 8, [255, 128, 0, 255].repeat(16 * 8)).unwrap();
        let surface = render_offscreen(16, 16, 1, |canvas| {
            canvas.clear_transparent();
            canvas.icon_image(Rect(0, 0, 16, 16), &wide);
        })
        .unwrap();
        // Top row (y = 0) and bottom row (y = 15) must remain transparent; center (8, 8) opaque.
        assert_eq!(surface.pixels[3], 0);
        assert_eq!(surface.pixels[(15 * 16) * 4 + 3], 0);
        assert!(surface.pixels[(8 * 16 + 8) * 4 + 3] > 200);
    }

    #[test]
    fn image_contain_fits_wide_aspect_without_cropping() {
        let wide = crate::wallpaper::WallpaperImage::from_opaque_rgba(
            16,
            8,
            [255, 128, 0, 255].repeat(16 * 8),
        )
        .unwrap();
        let surface = render_offscreen(16, 16, 1, |canvas| {
            canvas.clear_transparent();
            canvas.image_contain(Rect(0, 0, 16, 16), 0, &wide);
        })
        .unwrap();
        // Top row (y = 0) and bottom row (y = 15) must remain transparent; center (8, 8) opaque.
        assert_eq!(surface.pixels[3], 0);
        assert_eq!(surface.pixels[(15 * 16) * 4 + 3], 0);
        assert!(surface.pixels[(8 * 16 + 8) * 4 + 3] > 200);
    }
}
