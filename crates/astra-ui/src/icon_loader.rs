use std::{
    env,
    fs::{self, File},
    io::{BufReader, Read},
    path::{Path, PathBuf},
};

use crate::AppIconImage;

const SVG_RASTER_SIZE: u32 = 128;

fn decode_file_uri(raw: &str) -> String {
    let Some(rest) = raw.strip_prefix("file://") else {
        return raw.to_owned();
    };
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(val) = u8::from_str_radix(hex, 16)
        {
            out.push(val);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| rest.to_owned())
}

#[derive(Clone, Copy)]
enum SniffedKind {
    Png,
    Svg,
}

fn sniff_icon_kind(path: &Path) -> Option<SniffedKind> {
    let mut file = File::open(path).ok()?;
    let mut head = [0u8; 64];
    let n = file.read(&mut head).ok()?;
    let slice = &head[..n];
    if slice.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Some(SniffedKind::Png);
    }
    let trimmed = std::str::from_utf8(slice).ok()?.trim_start();
    if trimmed.starts_with("<svg") || trimmed.starts_with("<?xml") {
        return Some(SniffedKind::Svg);
    }
    None
}

/// Resolves a freedesktop `.desktop` `Icon=` value to a concrete `.png` or `.svg` file path.
///
/// Follows the freedesktop icon lookup order: absolute paths (or `file://` URIs) first, then `hicolor`
/// `apps` icons (preferring crisp 128/256/scalable assets), pixmaps, other installed
/// icon themes (including symlinked theme directories), and finally non-`apps` categories.
pub fn resolve_icon_path(icon_name: &str) -> Option<PathBuf> {
    let decoded = decode_file_uri(icon_name.trim());
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        return None;
    }

    let as_path = Path::new(trimmed);
    if as_path.is_absolute() {
        return (is_supported_icon_file(as_path)
            || (as_path.is_file() && sniff_icon_kind(as_path).is_some()))
        .then(|| as_path.to_path_buf());
    }

    let (icon_roots, pixmap_roots) = freedesktop_icon_dirs();
    resolve_icon_path_in_dirs(trimmed, &icon_roots, &pixmap_roots)
}

/// Loads and normalizes a desktop icon by `.desktop` `Icon=` name or absolute file path.
pub fn load_desktop_icon(icon_name: &str) -> Option<AppIconImage> {
    let path = resolve_icon_path(icon_name)?;
    load_icon_from_path(&path)
}

/// Loads a desktop or StatusNotifierItem icon by name or absolute path, searching an optional
/// custom theme directory (`IconThemePath`) before falling back to system icon themes.
pub fn load_desktop_icon_with_theme_path(
    icon_name: &str,
    theme_path: Option<&Path>,
) -> Option<AppIconImage> {
    let decoded = decode_file_uri(icon_name.trim());
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        return None;
    }
    if Path::new(trimmed).is_absolute() {
        let path = resolve_icon_path(trimmed)?;
        return load_icon_from_path(&path);
    }
    if let Some(dir) = theme_path.filter(|d| d.is_dir()) {
        let direct = dir.join(trimmed);
        if (is_supported_icon_file(&direct)
            || (direct.is_file() && sniff_icon_kind(&direct).is_some()))
            && let Some(img) = load_icon_from_path(&direct)
        {
            return Some(img);
        }
        let stem = strip_known_ext(trimmed);
        for ext in ["png", "svg", "svgz"] {
            let candidate = dir.join(format!("{stem}.{ext}"));
            if candidate.is_file()
                && let Some(img) = load_icon_from_path(&candidate)
            {
                return Some(img);
            }
        }
        if let Some(found) = find_in_theme(
            dir,
            stem,
            &[
                "status",
                "apps",
                "panel",
                "categories",
                "devices",
                "places",
                "actions",
            ],
        ) && let Some(img) = load_icon_from_path(&found)
        {
            return Some(img);
        }
        let dirs = [dir.to_path_buf()];
        if let Some(found) = resolve_icon_path_in_dirs(trimmed, &dirs, &dirs)
            && let Some(img) = load_icon_from_path(&found)
        {
            return Some(img);
        }
    }
    load_desktop_icon(trimmed)
}

/// Loads a `.png`, `.svg`, or `.svgz` icon file (including extensionless temp PNG/SVG files)
/// into an `AppIconImage` ready for AstraOS tile framing.
pub fn load_icon_from_path(path: &Path) -> Option<AppIconImage> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(str::to_ascii_lowercase);
    match ext.as_deref() {
        Some("png") => decode_png_file(path),
        Some("svg" | "svgz") => decode_svg_file(path),
        _ => match sniff_icon_kind(path)? {
            SniffedKind::Png => decode_png_file(path),
            SniffedKind::Svg => decode_svg_file(path),
        },
    }
}

/// Writes an 8-bit RGBA image to a PNG file (creating parent directories if needed).
pub fn save_rgba_png(
    path: &Path,
    width: u32,
    height: u32,
    rgba: &[u8],
) -> Result<(), Box<dyn std::error::Error>> {
    if rgba.len() != (width as usize) * (height as usize) * 4 {
        return Err("RGBA buffer length mismatch".into());
    }
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let file = File::create(path)?;
    let mut encoder = png::Encoder::new(file, width, height);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header()?;
    writer.write_image_data(rgba)?;
    Ok(())
}

/// Decodes raw SVG bytes into an `AppIconImage` ready for AstraOS tile framing.
pub fn load_svg_icon_bytes(data: &[u8]) -> Option<AppIconImage> {
    decode_svg_bytes(data)
}

/// Returns the embedded official AstraOS system icon (`assets/brand/astraos-icon.svg`).
pub fn astraos_brand_icon() -> AppIconImage {
    const SVG: &[u8] = include_bytes!("../assets/brand/astraos-icon.svg");
    decode_svg_bytes(SVG).expect("embedded AstraOS brand icon SVG must decode")
}

fn is_supported_icon_file(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    matches!(
        path.extension()
            .and_then(|e| e.to_str())
            .map(str::to_ascii_lowercase)
            .as_deref(),
        Some("png" | "svg" | "svgz")
    )
}

fn freedesktop_icon_dirs() -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut icon_roots = Vec::new();
    let mut pixmap_roots = Vec::new();

    let home = env::var_os("HOME").map(PathBuf::from);
    if let Some(xdg_data_home) = env::var_os("XDG_DATA_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| home.as_ref().map(|h| h.join(".local/share")))
    {
        icon_roots.push(xdg_data_home.join("icons"));
        pixmap_roots.push(xdg_data_home.join("pixmaps"));
    }

    if let Some(home) = &home {
        icon_roots.push(home.join(".icons"));
    }

    let xdg_data_dirs = env::var("XDG_DATA_DIRS")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "/usr/local/share:/usr/share".to_owned());
    for dir in xdg_data_dirs.split(':').filter(|s| !s.is_empty()) {
        let base = PathBuf::from(dir);
        icon_roots.push(base.join("icons"));
        pixmap_roots.push(base.join("pixmaps"));
    }

    for fallback in [Path::new("/usr/local/share"), Path::new("/usr/share")] {
        let icons = fallback.join("icons");
        if !icon_roots.contains(&icons) {
            icon_roots.push(icons);
        }
        let pixmaps = fallback.join("pixmaps");
        if !pixmap_roots.contains(&pixmaps) {
            pixmap_roots.push(pixmaps);
        }
    }

    (icon_roots, pixmap_roots)
}

fn strip_known_ext(name: &str) -> &str {
    for suffix in [".png", ".svg", ".svgz", ".PNG", ".SVG", ".SVGZ"] {
        if let Some(stem) = name.strip_suffix(suffix) {
            return stem;
        }
    }
    name
}

fn find_in_theme(theme_dir: &Path, stem: &str, categories: &[&str]) -> Option<PathBuf> {
    const SIZES_AND_EXTS: &[(&str, &str)] = &[
        ("128x128", "png"),
        ("128x128@2", "png"),
        ("256x256", "png"),
        ("scalable", "svg"),
        ("scalable", "svgz"),
        ("64x64@2", "png"),
        ("96x96", "png"),
        ("64x64", "png"),
        ("512x512", "png"),
        ("48x48@2", "png"),
        ("48x48", "png"),
        ("32x32", "png"),
        ("256x256@2", "png"),
        ("24x24", "png"),
        ("22x22", "png"),
        ("16x16", "png"),
        ("24x24", "svg"),
        ("22x22", "svg"),
        ("16x16", "svg"),
        ("symbolic", "svg"),
    ];

    for &cat in categories {
        for &(size_dir, ext) in SIZES_AND_EXTS {
            let candidate = theme_dir
                .join(size_dir)
                .join(cat)
                .join(format!("{stem}.{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
            // Some themes place category before size (`apps/scalable`, `apps/128`, `apps/64`).
            let alt = theme_dir
                .join(cat)
                .join(size_dir)
                .join(format!("{stem}.{ext}"));
            if alt.is_file() {
                return Some(alt);
            }
        }
        for numeric in ["128", "64", "48", "scalable", "32", "24", "22", "16", "symbolic"] {
            for ext in ["svg", "png"] {
                let candidate = theme_dir
                    .join(cat)
                    .join(numeric)
                    .join(format!("{stem}.{ext}"));
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    None
}

fn resolve_icon_path_in_dirs(
    icon_name: &str,
    icon_roots: &[PathBuf],
    pixmap_roots: &[PathBuf],
) -> Option<PathBuf> {
    let stem = strip_known_ext(icon_name);
    let primary_cats = &["apps"];
    let fallback_cats = &[
        "categories",
        "devices",
        "places",
        "mimetypes",
        "actions",
        "status",
        "panel",
    ];

    // 1. Standard `hicolor` apps icons (where almost all third-party apps install official logos).
    for root in icon_roots {
        let hicolor = root.join("hicolor");
        if hicolor.is_dir()
            && let Some(found) = find_in_theme(&hicolor, stem, primary_cats)
        {
            return Some(found);
        }
    }

    // 2. Pixmaps (common for standalone binary application packages).
    for pixmaps in pixmap_roots {
        if !pixmaps.is_dir() {
            continue;
        }
        let exact = pixmaps.join(icon_name);
        if is_supported_icon_file(&exact) {
            return Some(exact);
        }
        for ext in ["png", "svg", "svgz"] {
            let candidate = pixmaps.join(format!("{stem}.{ext}"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    // 3. Other installed icon themes (including symlinked theme directories).
    let mut extra_themes = Vec::new();
    let mut legacy_themes = Vec::new();
    for root in icon_roots {
        let Ok(entries) = fs::read_dir(root) else {
            continue;
        };
        let mut names: Vec<(String, PathBuf)> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if !path.is_dir() {
                    return None;
                }
                let name = entry.file_name().to_str()?.to_owned();
                if name == "hicolor" || name == "default" {
                    return None;
                }
                Some((name, path))
            })
            .collect();
        names.sort_by(|a, b| a.0.cmp(&b.0));
        for (name, path) in names {
            if name.to_ascii_lowercase().contains("legacy") {
                legacy_themes.push(path);
            } else {
                extra_themes.push(path);
            }
        }
    }

    for theme_dir in extra_themes.iter().chain(legacy_themes.iter()) {
        if let Some(found) = find_in_theme(theme_dir, stem, primary_cats) {
            return Some(found);
        }
    }

    // 4. Non-`apps` categories in `hicolor` and other themes (e.g. `security-medium`, `application-exit`).
    for root in icon_roots {
        let hicolor = root.join("hicolor");
        if hicolor.is_dir()
            && let Some(found) = find_in_theme(&hicolor, stem, fallback_cats)
        {
            return Some(found);
        }
    }
    for theme_dir in extra_themes.iter().chain(legacy_themes.iter()) {
        if let Some(found) = find_in_theme(theme_dir, stem, fallback_cats) {
            return Some(found);
        }
    }

    // 5. Symbolic SVG last resort (skip only if full-color icons were already found above).
    let mut symbolic_themes: Vec<PathBuf> = icon_roots
        .iter()
        .map(|root| root.join("hicolor"))
        .filter(|dir| dir.is_dir())
        .collect();
    symbolic_themes.extend(extra_themes.iter().cloned());
    symbolic_themes.extend(legacy_themes.iter().cloned());
    for theme_dir in symbolic_themes {
        let sym_dir = theme_dir.join("symbolic");
        for cat in ["apps", "categories", "status", "actions", "devices"] {
            let candidate = sym_dir.join(cat).join(format!("{stem}.svg"));
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }

    None
}

pub fn load_png_image(path: &Path) -> Option<AppIconImage> {
    decode_png_file(path)
}

fn decode_png_file(path: &Path) -> Option<AppIconImage> {
    const MAX_PNG_PIXELS: usize = 4096 * 4096;
    const MAX_PNG_BYTES: usize = MAX_PNG_PIXELS * 4;

    let file = File::open(path).ok()?;
    let mut decoder = png::Decoder::new_with_limits(
        BufReader::new(file),
        png::Limits {
            bytes: MAX_PNG_BYTES,
        },
    );
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let header_info = reader.info();
    let header_px = (header_info.width as usize).checked_mul(header_info.height as usize)?;
    let output_size = reader.output_buffer_size();
    if header_px == 0
        || header_px > MAX_PNG_PIXELS
        || output_size == 0
        || output_size > MAX_PNG_BYTES
    {
        return None;
    }
    let mut buf = vec![0u8; output_size];
    let info = reader.next_frame(&mut buf).ok()?;
    let bytes = &buf[..info.buffer_size()];
    let width = info.width;
    let height = info.height;
    let px_count = (width as usize).checked_mul(height as usize)?;
    if px_count == 0 || px_count > MAX_PNG_PIXELS {
        return None;
    }

    let rgba = match info.color_type {
        png::ColorType::Rgba => bytes.to_vec(),
        png::ColorType::Rgb => {
            let mut out = Vec::with_capacity(px_count * 4);
            for chunk in bytes.as_chunks::<3>().0 {
                out.extend_from_slice(&[chunk[0], chunk[1], chunk[2], 255]);
            }
            out
        }
        png::ColorType::GrayscaleAlpha => {
            let mut out = Vec::with_capacity(px_count * 4);
            for chunk in bytes.as_chunks::<2>().0 {
                out.extend_from_slice(&[chunk[0], chunk[0], chunk[0], chunk[1]]);
            }
            out
        }
        png::ColorType::Grayscale => {
            let mut out = Vec::with_capacity(px_count * 4);
            for &g in bytes {
                out.extend_from_slice(&[g, g, g, 255]);
            }
            out
        }
        png::ColorType::Indexed => return None,
    };

    AppIconImage::from_rgba(width, height, rgba)
}

fn decode_svg_file(path: &Path) -> Option<AppIconImage> {
    let data = fs::read(path).ok()?;
    decode_svg_bytes(&data)
}

fn decode_svg_bytes(data: &[u8]) -> Option<AppIconImage> {
    let opts = resvg::usvg::Options::default();
    let tree = resvg::usvg::Tree::from_data(data, &opts).ok()?;
    let src_size = tree.size();
    let sw = src_size.width();
    let sh = src_size.height();
    if sw <= 0.0 || sh <= 0.0 {
        return None;
    }

    let scale = (SVG_RASTER_SIZE as f32 / sw.max(sh)).min(32.0);
    let pw = (sw * scale).round().clamp(1.0, SVG_RASTER_SIZE as f32) as u32;
    let ph = (sh * scale).round().clamp(1.0, SVG_RASTER_SIZE as f32) as u32;
    let mut pixmap = resvg::tiny_skia::Pixmap::new(pw, ph)?;
    let transform = resvg::tiny_skia::Transform::from_scale(pw as f32 / sw, ph as f32 / sh);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    // Convert tiny-skia premultiplied RGBA8888 into straight-alpha RGBA8888.
    let raw = pixmap.data();
    let mut rgba = Vec::with_capacity(raw.len());
    for px in raw.as_chunks::<4>().0 {
        let a = px[3];
        if a == 0 {
            rgba.extend_from_slice(&[0, 0, 0, 0]);
        } else if a == 255 {
            rgba.extend_from_slice(px);
        } else {
            let a16 = u16::from(a);
            let r = ((u16::from(px[0]) * 255 + a16 / 2) / a16).min(255) as u8;
            let g = ((u16::from(px[1]) * 255 + a16 / 2) / a16).min(255) as u8;
            let b = ((u16::from(px[2]) * 255 + a16 / 2) / a16).min(255) as u8;
            rgba.extend_from_slice(&[r, g, b, a]);
        }
    }

    AppIconImage::from_rgba(pw, ph, rgba)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_and_decodes_png_and_svg_icons_in_theme_order() {
        let tmp = tempfile::tempdir().unwrap();
        let icons_dir = tmp.path().join("icons");
        let pixmaps_dir = tmp.path().join("pixmaps");
        let hicolor_apps = icons_dir.join("hicolor/scalable/apps");
        fs::create_dir_all(&hicolor_apps).unwrap();
        fs::create_dir_all(&pixmaps_dir).unwrap();

        let svg_path = hicolor_apps.join("demo-app.svg");
        fs::write(
            &svg_path,
            r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">
                <circle cx="32" cy="32" r="26" fill="#e87d0d"/>
            </svg>"##,
        )
        .unwrap();

        let found = resolve_icon_path_in_dirs(
            "demo-app",
            std::slice::from_ref(&icons_dir),
            std::slice::from_ref(&pixmaps_dir),
        );
        assert_eq!(found.as_deref(), Some(svg_path.as_path()));

        let decoded = load_icon_from_path(&svg_path).expect("svg icon decodes");
        assert!(decoded.width() > 0 && decoded.height() > 0);
        assert!(
            !decoded.is_full_bleed(),
            "circle emblem must be framed onto AstraOS tile"
        );

        // Write a full-bleed square PNG into pixmaps and confirm priority + classification.
        let png_path = pixmaps_dir.join("square-app.png");
        let file = File::create(&png_path).unwrap();
        let mut encoder = png::Encoder::new(file, 32, 32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().unwrap();
        let mut data = Vec::with_capacity(32 * 32 * 4);
        for _ in 0..(32 * 32) {
            data.extend_from_slice(&[40, 120, 240, 255]);
        }
        writer.write_image_data(&data).unwrap();
        writer.finish().unwrap();

        let found_png = resolve_icon_path_in_dirs("square-app", &[icons_dir], &[pixmaps_dir]);
        assert_eq!(found_png.as_deref(), Some(png_path.as_path()));
        let decoded_png = load_icon_from_path(&png_path).expect("png icon decodes");
        assert!(
            decoded_png.is_full_bleed(),
            "solid square icon must be clipped directly to AstraOS tile"
        );
    }

    #[test]
    fn brand_svg_assets_decode_cleanly_in_resvg() {
        let brand_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/brand");
        let logo = load_icon_from_path(&brand_dir.join("astraos-logo.svg"))
            .expect("astraos-logo.svg decodes");
        assert_eq!((logo.width(), logo.height()), (128, 128));
        assert!(
            !logo.is_full_bleed(),
            "emblem must keep transparent background"
        );

        let icon = load_icon_from_path(&brand_dir.join("astraos-icon.svg"))
            .expect("astraos-icon.svg decodes");
        assert_eq!((icon.width(), icon.height()), (128, 128));
        assert!(
            icon.is_full_bleed(),
            "rounded tile icon must classify as full-bleed"
        );

        let symbolic = load_icon_from_path(&brand_dir.join("astraos-symbolic.svg"))
            .expect("astraos-symbolic.svg decodes");
        assert_eq!((symbolic.width(), symbolic.height()), (128, 128));
        assert!(!symbolic.is_full_bleed());
    }

    #[test]
    fn loads_file_uri_and_extensionless_png_icons() {
        let dir = tempfile::tempdir().unwrap();
        let raw_path = dir.path().join("chrome temp icon");
        let rgba = [40u8, 140, 255, 255].repeat(16 * 16);
        save_rgba_png(&raw_path, 16, 16, &rgba).unwrap();

        let uri = format!("file://{}", raw_path.to_str().unwrap().replace(' ', "%20"));
        let resolved = resolve_icon_path(&uri).expect("file:// URI resolves extensionless PNG");
        assert_eq!(resolved, raw_path);
        let img = load_desktop_icon(&uri).expect("extensionless PNG decodes");
        assert_eq!((img.width(), img.height()), (16, 16));
    }

    #[test]
    fn rejects_oversized_png_header_without_allocating_frame() {
        let dir = tempfile::tempdir().unwrap();
        let bad_path = dir.path().join("bomb.png");
        // Valid PNG signature + IHDR declaring 65536x65536 RGBA (16 GiB) with valid CRC.
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);
        bytes.extend_from_slice(&13u32.to_be_bytes());
        let mut ihdr = Vec::from(&b"IHDR"[..]);
        ihdr.extend_from_slice(&65_536u32.to_be_bytes());
        ihdr.extend_from_slice(&65_536u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut crc = 0xFFFF_FFFFu32;
        for &b in &ihdr {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if (crc & 1) != 0 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
        bytes.extend_from_slice(&ihdr);
        bytes.extend_from_slice(&(!crc).to_be_bytes());
        fs::write(&bad_path, bytes).unwrap();

        assert!(decode_png_file(&bad_path).is_none());
    }

    #[test]
    fn loads_icon_from_custom_theme_path_and_small_panel_sizes() {
        let dir = tempfile::tempdir().unwrap();
        let custom_theme = dir.path().join("tray-icons");
        let status_dir = custom_theme.join("22x22/status");
        fs::create_dir_all(&status_dir).unwrap();

        let rgba = [30u8, 200, 120, 255].repeat(22 * 22);
        save_rgba_png(&status_dir.join("sync-ok.png"), 22, 22, &rgba).unwrap();
        save_rgba_png(&custom_theme.join("direct-badge.png"), 16, 16, &[255, 40, 40, 255].repeat(16 * 16)).unwrap();

        let from_status =
            load_desktop_icon_with_theme_path("sync-ok", Some(&custom_theme)).expect("loads 22x22/status");
        assert_eq!((from_status.width(), from_status.height()), (22, 22));

        let from_direct =
            load_desktop_icon_with_theme_path("direct-badge", Some(&custom_theme)).expect("loads direct file");
        assert_eq!((from_direct.width(), from_direct.height()), (16, 16));
    }
}
