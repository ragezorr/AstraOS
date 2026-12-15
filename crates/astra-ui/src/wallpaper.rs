use std::{
    fs::{self, File},
    io::{self, Cursor, Read, Write},
    mem::MaybeUninit,
    os::fd::{AsFd, OwnedFd},
    path::{Path, PathBuf},
};

use rustix::fs::{Mode, OFlags, inotify};

use crate::Appearance;

const FILE_NAME: &str = "wallpaper-image";
const PRESET_FILE_NAME: &str = "wallpaper-preset";
const MAX_FILE: u64 = 32 * 1024 * 1024;
const MAX_PIXELS: usize = 24_000_000;
const BACKDROP: [u8; 3] = [12, 21, 34];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BuiltinWallpaper {
    #[default]
    Aurora,
    ObsidianBlades,
    GoldenDusk,
    SilverMist,
}

impl BuiltinWallpaper {
    pub const ALL: [Self; 4] = [
        Self::Aurora,
        Self::ObsidianBlades,
        Self::GoldenDusk,
        Self::SilverMist,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::Aurora => "aurora",
            Self::ObsidianBlades => "blades",
            Self::GoldenDusk => "sunset",
            Self::SilverMist => "mist",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id.trim() {
            "aurora" => Some(Self::Aurora),
            "blades" => Some(Self::ObsidianBlades),
            "sunset" => Some(Self::GoldenDusk),
            "mist" => Some(Self::SilverMist),
            _ => None,
        }
    }

    pub const fn label_key(self) -> &'static str {
        match self {
            Self::Aurora => "settings-wallpaper-preset-aurora",
            Self::ObsidianBlades => "settings-wallpaper-preset-blades",
            Self::GoldenDusk => "settings-wallpaper-preset-sunset",
            Self::SilverMist => "settings-wallpaper-preset-mist",
        }
    }

    pub fn render(self, width: u32, height: u32) -> WallpaperImage {
        match self {
            Self::Aurora => WallpaperImage::builtin(width, height),
            Self::ObsidianBlades => render_obsidian_blades(width, height),
            Self::GoldenDusk => render_golden_dusk(width, height),
            Self::SilverMist => render_silver_mist(width, height),
        }
    }
}

pub enum ConfiguredWallpaper {
    Default,
    Preset(BuiltinWallpaper),
    Custom(WallpaperImage),
}

pub struct WallpaperImage {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl WallpaperImage {
    pub fn from_opaque_rgba(width: u32, height: u32, rgba: Vec<u8>) -> io::Result<Self> {
        validate_dimensions(width, height)?;
        if rgba.len() != width as usize * height as usize * 4 {
            return Err(invalid_image("pixel count does not match image dimensions"));
        }
        Ok(Self {
            width,
            height,
            rgba,
        })
    }

    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn rgba(&self) -> &[u8] {
        &self.rgba
    }

    /// The same built-in desktop background in the compositor and its preview.
    pub fn builtin(width: u32, height: u32) -> Self {
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            let ny = (y as f32 + 0.5) / height as f32;
            for x in 0..width {
                let nx = (x as f32 + 0.5) / width as f32;
                let wave_a = ((nx * 3.1 + ny * 1.4).sin() * 0.5 + 0.5).powf(2.2);
                let wave_b = ((nx * 1.9 - ny * 2.5 + 0.7).cos() * 0.5 + 0.5).powf(2.6);
                let ridge = (1.0 - (ny - (0.58 - nx * 0.24 + (nx * 4.5).sin() * 0.08)).abs() * 3.4)
                    .clamp(0.0, 1.0)
                    .powf(1.8);
                let vignette = (1.0 - ((nx - 0.5).hypot(ny - 0.5) * 0.78)).clamp(0.28, 1.0);
                let r = (10.0 + wave_a * 16.0 + wave_b * 12.0 + ridge * 24.0) * vignette;
                let g = (18.0 + wave_a * 30.0 + wave_b * 26.0 + ridge * 52.0) * vignette;
                let b = (30.0 + wave_a * 42.0 + wave_b * 34.0 + ridge * 62.0) * vignette;
                rgba.extend_from_slice(&[
                    r.clamp(0.0, 68.0) as u8,
                    g.clamp(0.0, 92.0) as u8,
                    b.clamp(0.0, 96.0) as u8,
                    255,
                ]);
            }
        }
        Self {
            width,
            height,
            rgba,
        }
    }

    pub fn thumbnail(self) -> Self {
        const MAX_SIDE: u32 = 576;
        let side = self.width.max(self.height);
        if side <= MAX_SIDE {
            return self;
        }
        let width = (self.width * MAX_SIDE / side).max(1);
        let height = (self.height * MAX_SIDE / side).max(1);
        let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
        for y in 0..height {
            let row = ((2 * y + 1) * self.height / (2 * height)) as usize * self.width as usize;
            for x in 0..width {
                let index = (row + ((2 * x + 1) * self.width / (2 * width)) as usize) * 4;
                rgba.extend_from_slice(&self.rgba[index..index + 4]);
            }
        }
        Self {
            width,
            height,
            rgba,
        }
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        Self::decode(&read_image(path)?)
    }

    fn decode(bytes: &[u8]) -> io::Result<Self> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            let mut decoder = png::Decoder::new(Cursor::new(bytes));
            decoder.set_transformations(png::Transformations::normalize_to_color8());
            let mut reader = decoder.read_info().map_err(invalid_image)?;
            validate_dimensions(reader.info().width, reader.info().height)?;
            let mut pixels = vec![0; reader.output_buffer_size()];
            let frame = reader.next_frame(&mut pixels).map_err(invalid_image)?;
            pixels.truncate(frame.buffer_size());
            let rgba = match frame.color_type {
                png::ColorType::Rgb => expand::<3>(&pixels, |[r, g, b]| [r, g, b, 255]),
                png::ColorType::Grayscale => expand::<1>(&pixels, |[g]| [g, g, g, 255]),
                png::ColorType::GrayscaleAlpha => {
                    expand::<2>(&pixels, |[g, a]| opaque([g, g, g], a))
                }
                png::ColorType::Rgba => {
                    for [r, g, b, a] in pixels.as_chunks_mut::<4>().0 {
                        let blended = opaque([*r, *g, *b], *a);
                        [*r, *g, *b, *a] = blended;
                    }
                    pixels
                }
                png::ColorType::Indexed => return Err(invalid_image("unsupported PNG palette")),
            };
            return Self::from_opaque_rgba(frame.width, frame.height, rgba);
        }

        if bytes.starts_with(b"\xff\xd8") {
            use jpeg_decoder::PixelFormat;
            let mut decoder = jpeg_decoder::Decoder::new(Cursor::new(bytes));
            decoder.set_max_decoding_buffer_size(MAX_PIXELS * 4);
            decoder.read_info().map_err(invalid_image)?;
            let info = decoder
                .info()
                .ok_or_else(|| invalid_image("missing JPEG header"))?;
            let (width, height) = (u32::from(info.width), u32::from(info.height));
            validate_dimensions(width, height)?;
            let pixels = decoder.decode().map_err(invalid_image)?;
            let rgba = match info.pixel_format {
                PixelFormat::RGB24 => expand::<3>(&pixels, |[r, g, b]| [r, g, b, 255]),
                PixelFormat::L8 => expand::<1>(&pixels, |[g]| [g, g, g, 255]),
                PixelFormat::L16 => expand::<2>(&pixels, |bytes| {
                    let gray = (u16::from_ne_bytes(bytes) >> 8) as u8;
                    [gray, gray, gray, 255]
                }),
                PixelFormat::CMYK32 => expand::<4>(&pixels, |[c, m, y, k]| {
                    let rgb = [c, m, y]
                        .map(|ink| ((255 - u16::from(ink)) * (255 - u16::from(k)) / 255) as u8);
                    [rgb[0], rgb[1], rgb[2], 255]
                }),
            };
            return Self::from_opaque_rgba(width, height, rgba);
        }
        Err(invalid_image("expected a PNG or JPEG image"))
    }
}

fn expand<const CHANNELS: usize>(
    pixels: &[u8],
    convert: impl Fn([u8; CHANNELS]) -> [u8; 4],
) -> Vec<u8> {
    let mut rgba = Vec::with_capacity(pixels.len() / CHANNELS * 4);
    for pixel in pixels.as_chunks::<CHANNELS>().0 {
        rgba.extend_from_slice(&convert(*pixel));
    }
    rgba
}

fn opaque(rgb: [u8; 3], alpha: u8) -> [u8; 4] {
    let alpha = u16::from(alpha);
    let mix = |i: usize| {
        ((u16::from(rgb[i]) * alpha + u16::from(BACKDROP[i]) * (255 - alpha) + 127) / 255) as u8
    };
    [mix(0), mix(1), mix(2), 255]
}

fn invalid_image(error: impl std::fmt::Display) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, error.to_string())
}

fn validate_dimensions(width: u32, height: u32) -> io::Result<()> {
    if width == 0
        || height == 0
        || width.max(height) > 16_384
        || width as u64 * height as u64 > MAX_PIXELS as u64
    {
        return Err(invalid_image("image dimensions exceed the wallpaper limit"));
    }
    Ok(())
}

pub fn cover_crop(
    (width, height): (f64, f64),
    (target_w, target_h): (f64, f64),
) -> (f64, f64, f64, f64) {
    let scale = (target_w / width).max(target_h / height);
    let crop_w = target_w / scale;
    let crop_h = target_h / scale;
    (
        (width - crop_w) / 2.0,
        (height - crop_h) / 2.0,
        crop_w,
        crop_h,
    )
}

fn read_image(path: &Path) -> io::Result<Vec<u8>> {
    let fd = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NONBLOCK,
        Mode::empty(),
    )?;
    let file = File::from(fd);
    let metadata = file.metadata()?;
    if !metadata.is_file() || metadata.len() > MAX_FILE {
        return Err(invalid_image(
            "expected a regular image file no larger than 32 MiB",
        ));
    }
    let mut bytes = Vec::new();
    file.take(MAX_FILE + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE {
        return Err(invalid_image("image file exceeds 32 MiB"));
    }
    Ok(bytes)
}

fn render_obsidian_blades(width: u32, height: u32) -> WallpaperImage {
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let v = (y as f32 + 0.5) / height.max(1) as f32;
        for x in 0..width {
            let u = (x as f32 + 0.5) / width.max(1) as f32;
            let fan_dx = u - 0.82;
            let fan_dy = v + 0.16;
            let fan_ang = fan_dy.atan2(fan_dx);
            let fan_r = fan_dx.hypot(fan_dy);
            let blade = (fan_ang * 13.0 + fan_r * 4.2 + (u * 2.1).sin() * 0.6)
                .sin()
                .powi(2);
            let crest = (fan_ang * 13.0 + fan_r * 4.2 + 0.35).cos().clamp(0.0, 1.0);
            let depth = (1.0 - fan_r * 0.52).clamp(0.25, 1.0);
            let r = (10.0 + blade * 68.0 + crest * 40.0) * depth;
            let g = (14.0 + blade * 104.0 + crest * 54.0) * depth;
            let b = (22.0 + blade * 138.0 + crest * 64.0) * depth;
            rgba.extend_from_slice(&[
                r.clamp(0.0, 255.0) as u8,
                g.clamp(0.0, 255.0) as u8,
                b.clamp(0.0, 255.0) as u8,
                255,
            ]);
        }
    }
    WallpaperImage {
        width,
        height,
        rgba,
    }
}

fn render_golden_dusk(width: u32, height: u32) -> WallpaperImage {
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let ny = (y as f32 + 0.5) / height.max(1) as f32;
        for x in 0..width {
            let nx = (x as f32 + 0.5) / width.max(1) as f32;
            let glow = (1.0 - ((nx - 0.62) * 0.9).hypot((ny - 0.66) * 1.4)).clamp(0.0, 1.0);
            let horizon = (1.0 - ((ny - 0.56 + (nx * 3.4).sin() * 0.05) * 2.6).abs()).clamp(0.0, 1.0);
            let wave = ((nx * 2.8 - ny * 2.2).sin() * 0.5 + 0.5).powf(2.0);
            let r = 24.0 + ny * 92.0 + glow * 138.0 + horizon * 44.0 + wave * 18.0;
            let g = 28.0 + ny * 44.0 + glow * 86.0 + horizon * 28.0 + wave * 14.0;
            let b = 58.0 + (1.0 - ny) * 56.0 + wave * 34.0 - glow * 18.0;
            rgba.extend_from_slice(&[
                r.clamp(0.0, 255.0) as u8,
                g.clamp(0.0, 255.0) as u8,
                b.clamp(0.0, 255.0) as u8,
                255,
            ]);
        }
    }
    WallpaperImage {
        width,
        height,
        rgba,
    }
}

fn render_silver_mist(width: u32, height: u32) -> WallpaperImage {
    let mut rgba = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let ny = (y as f32 + 0.5) / height.max(1) as f32;
        for x in 0..width {
            let nx = (x as f32 + 0.5) / width.max(1) as f32;
            let ribbon_a = ((nx * 2.6 + ny * 1.7).sin() * 0.5 + 0.5).powf(1.8);
            let ribbon_b = ((nx * 1.8 - ny * 2.4 + 0.8).cos() * 0.5 + 0.5).powf(2.2);
            let sheen = (1.0 - (ny - 0.42 + (nx * 3.0).cos() * 0.06).abs() * 2.2).clamp(0.0, 1.0);
            let r = 186.0 + ribbon_a * 28.0 + ribbon_b * 18.0 + sheen * 20.0 - ny * 18.0;
            let g = 198.0 + ribbon_a * 26.0 + ribbon_b * 20.0 + sheen * 20.0 - ny * 14.0;
            let b = 216.0 + ribbon_a * 22.0 + ribbon_b * 18.0 + sheen * 16.0 - ny * 8.0;
            rgba.extend_from_slice(&[
                r.clamp(0.0, 255.0) as u8,
                g.clamp(0.0, 255.0) as u8,
                b.clamp(0.0, 255.0) as u8,
                255,
            ]);
        }
    }
    WallpaperImage {
        width,
        height,
        rgba,
    }
}

pub fn configured_path() -> Option<PathBuf> {
    Some(Appearance::user_path()?.with_file_name(FILE_NAME))
}

pub fn preset_path(image_path: &Path) -> PathBuf {
    image_path.with_file_name(PRESET_FILE_NAME)
}

pub fn configured_image(path: &Path) -> io::Result<Option<WallpaperImage>> {
    match WallpaperImage::load(path) {
        Ok(image) => Ok(Some(image)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn configured_wallpaper(image_path: &Path) -> io::Result<ConfiguredWallpaper> {
    if let Some(image) = configured_image(image_path)? {
        return Ok(ConfiguredWallpaper::Custom(image));
    }
    let preset_file = preset_path(image_path);
    match fs::read_to_string(preset_file) {
        Ok(id) => Ok(BuiltinWallpaper::from_id(&id)
            .filter(|preset| *preset != BuiltinWallpaper::Aurora)
            .map_or(ConfiguredWallpaper::Default, ConfiguredWallpaper::Preset)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(ConfiguredWallpaper::Default),
        Err(error) => Err(error),
    }
}

pub fn load_for_size(width: u32, height: u32) -> io::Result<Option<WallpaperImage>> {
    let Some(path) = configured_path() else {
        return Ok(None);
    };
    match configured_wallpaper(&path)? {
        ConfiguredWallpaper::Default => Ok(None),
        ConfiguredWallpaper::Preset(preset) => Ok(Some(preset.render(width, height))),
        ConfiguredWallpaper::Custom(image) => Ok(Some(image)),
    }
}

pub fn select_preset(preset: BuiltinWallpaper, image_path: &Path) -> io::Result<()> {
    match fs::remove_file(image_path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        result => result?,
    }
    let preset_file = preset_path(image_path);
    if preset == BuiltinWallpaper::Aurora {
        return match fs::remove_file(preset_file) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        };
    }
    let parent = preset_file
        .parent()
        .ok_or_else(|| io::Error::other("missing configuration directory"))?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(preset.id().as_bytes())?;
    temp.as_file().sync_all()?;
    temp.persist(&preset_file).map_err(|error| error.error)?;
    Ok(())
}

/// Validate the exact bytes saved, then atomically replace the managed copy.
pub fn install(source: &Path, destination: &Path) -> io::Result<WallpaperImage> {
    let bytes = read_image(source)?;
    let image = WallpaperImage::decode(&bytes)?;
    let parent = destination
        .parent()
        .ok_or_else(|| io::Error::other("missing configuration directory"))?;
    fs::create_dir_all(parent)?;
    let mut temp = tempfile::NamedTempFile::new_in(parent)?;
    temp.write_all(&bytes)?;
    temp.as_file().sync_all()?;
    temp.persist(destination).map_err(|error| error.error)?;
    match fs::remove_file(preset_path(destination)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        result => result?,
    }
    Ok(image)
}

pub fn reset(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        result => result?,
    }
    match fs::remove_file(preset_path(path)) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

pub fn watch(path: &Path) -> io::Result<OwnedFd> {
    use inotify::WatchFlags as Flags;
    let parent = path
        .parent()
        .ok_or_else(|| io::Error::other("missing configuration directory"))?;
    fs::create_dir_all(parent)?;
    let fd = inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
    inotify::add_watch(
        &fd,
        parent,
        Flags::ONLYDIR | Flags::CLOSE_WRITE | Flags::MOVED_TO | Flags::DELETE | Flags::MOVED_FROM,
    )?;
    Ok(fd)
}

pub fn wallpaper_changed(fd: impl AsFd) -> bool {
    use inotify::ReadFlags;
    let mut buffer = [MaybeUninit::uninit(); 4096];
    let mut events = inotify::Reader::new(fd, &mut buffer);
    let mut changed = false;
    loop {
        match events.next() {
            Ok(event) => {
                changed |= event.file_name().is_some_and(|name| {
                    let bytes = name.to_bytes();
                    bytes == FILE_NAME.as_bytes() || bytes == PRESET_FILE_NAME.as_bytes()
                }) || event.events().contains(ReadFlags::QUEUE_OVERFLOW);
            }
            Err(rustix::io::Errno::INTR) => continue,
            Err(_) => return changed,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_before_replacing_and_keeps_an_independent_copy() {
        let files = tempfile::tempdir().unwrap();
        let source = files.path().join("source.png");
        let saved = files.path().join(FILE_NAME);
        let pixels = [240, 180, 20, 255, 30, 80, 180, 255];
        crate::save_png_rgba(&source, 2, 1, &pixels).unwrap();
        let fd = watch(&saved).unwrap();
        assert!(!wallpaper_changed(&fd));

        let image = install(&source, &saved).unwrap();
        assert_eq!(image.rgba(), &pixels);
        assert!(wallpaper_changed(&fd));
        fs::write(&source, b"\x89PNG\r\n\x1a\ntruncated").unwrap();
        assert_eq!(
            install(&source, &saved).err().unwrap().kind(),
            io::ErrorKind::InvalidData
        );
        assert!(!wallpaper_changed(&fd));
        fs::remove_file(&source).unwrap();
        assert_eq!(configured_image(&saved).unwrap().unwrap().rgba(), &pixels);

        reset(&saved).unwrap();
        assert!(wallpaper_changed(&fd));
        assert!(configured_image(&saved).unwrap().is_none());
        reset(&saved).unwrap();
    }

    #[test]
    fn cover_preserves_proportions_and_centers_the_visible_region() {
        assert_eq!(
            cover_crop((1600.0, 900.0), (400.0, 600.0)),
            (500.0, 0.0, 600.0, 900.0),
        );
        assert_eq!(
            cover_crop((400.0, 800.0), (800.0, 400.0)),
            (0.0, 300.0, 400.0, 200.0),
        );
    }

    #[test]
    fn preset_selection_persists_watches_and_clears_cleanly() {
        let files = tempfile::tempdir().unwrap();
        let saved = files.path().join(FILE_NAME);
        let fd = watch(&saved).unwrap();
        assert!(!wallpaper_changed(&fd));

        assert!(matches!(
            configured_wallpaper(&saved).unwrap(),
            ConfiguredWallpaper::Default
        ));

        select_preset(BuiltinWallpaper::GoldenDusk, &saved).unwrap();
        assert!(wallpaper_changed(&fd));
        assert!(matches!(
            configured_wallpaper(&saved).unwrap(),
            ConfiguredWallpaper::Preset(BuiltinWallpaper::GoldenDusk)
        ));

        let source = files.path().join("source.png");
        let pixels = [10, 20, 30, 255, 40, 50, 60, 255];
        crate::save_png_rgba(&source, 2, 1, &pixels).unwrap();
        install(&source, &saved).unwrap();
        assert!(matches!(
            configured_wallpaper(&saved).unwrap(),
            ConfiguredWallpaper::Custom(_)
        ));
        assert!(!preset_path(&saved).exists());

        select_preset(BuiltinWallpaper::SilverMist, &saved).unwrap();
        assert!(!saved.exists());
        assert!(matches!(
            configured_wallpaper(&saved).unwrap(),
            ConfiguredWallpaper::Preset(BuiltinWallpaper::SilverMist)
        ));

        reset(&saved).unwrap();
        assert!(wallpaper_changed(&fd));
        assert!(matches!(
            configured_wallpaper(&saved).unwrap(),
            ConfiguredWallpaper::Default
        ));
    }
}
