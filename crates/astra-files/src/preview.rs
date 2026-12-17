use std::{
    fs::{self, File},
    io::Read,
    path::Path,
    process::Command,
};

use astra_ui::wallpaper::WallpaperImage;

use crate::{open_with, ops};

const MAX_IMAGE_BYTES: u64 = 32 * 1024 * 1024;
const MAX_TEXT_BYTES: usize = 64 * 1024;
const MAX_TEXT_LINES: usize = 120;
const MAX_ARCHIVE_ENTRIES: usize = 80;
const MAX_DIR_ITEMS: usize = 5_000;

pub enum PreviewContent {
    Image(WallpaperImage),
    Text { lines: Vec<String>, truncated: bool },
    Archive { entries: Vec<String>, total: usize },
    Directory { item_count: usize },
    Binary,
}

pub struct QuickLookData {
    pub size: u64,
    pub mime_hint: String,
    pub content: PreviewContent,
}

pub fn load_quick_look(path: &Path) -> QuickLookData {
    let meta = fs::metadata(path).ok();
    let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
    let size = meta.as_ref().map_or(0, |m| m.len());
    let mime_hint = open_with::guess_mime_type(path);

    let content = if is_dir {
        let mut item_count = 0;
        if let Ok(read_dir) = fs::read_dir(path) {
            for entry in read_dir.flatten() {
                let _ = entry;
                item_count += 1;
                if item_count >= MAX_DIR_ITEMS {
                    break;
                }
            }
        }
        PreviewContent::Directory { item_count }
    } else if is_image_ext(path)
        && size <= MAX_IMAGE_BYTES
        && let Ok(img) = WallpaperImage::load(path)
    {
        PreviewContent::Image(img)
    } else if ops::is_archive_path(path)
        && let Some((entries, total)) = list_archive_entries(path)
    {
        PreviewContent::Archive { entries, total }
    } else if let Some((lines, truncated)) = read_text_preview(path) {
        PreviewContent::Text { lines, truncated }
    } else {
        PreviewContent::Binary
    };

    QuickLookData {
        size,
        mime_hint,
        content,
    }
}

fn is_image_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp"
    )
}

fn list_archive_entries(path: &Path) -> Option<(Vec<String>, usize)> {
    let out = Command::new("bsdtar").arg("-tf").arg(path).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut entries = Vec::new();
    let mut total = 0usize;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        total += 1;
        if entries.len() < MAX_ARCHIVE_ENTRIES {
            entries.push(trimmed.to_owned());
        }
    }
    Some((entries, total))
}

fn read_text_preview(path: &Path) -> Option<(Vec<String>, bool)> {
    let mut file = File::open(path).ok()?;
    let mut buf = vec![0u8; MAX_TEXT_BYTES + 1];
    let n = file.read(&mut buf).ok()?;
    buf.truncate(n);
    let has_more_bytes = buf.len() > MAX_TEXT_BYTES;
    if has_more_bytes {
        buf.truncate(MAX_TEXT_BYTES);
    }
    if buf.contains(&0) {
        return None;
    }
    let valid_text = match std::str::from_utf8(&buf) {
        Ok(s) => s,
        Err(err) => {
            if has_more_bytes && err.valid_up_to() > 0 && buf.len() - err.valid_up_to() < 4 {
                std::str::from_utf8(&buf[..err.valid_up_to()]).ok()?
            } else {
                return None;
            }
        }
    };

    let mut lines = Vec::new();
    let mut hit_line_cap = false;
    for raw_line in valid_text.lines() {
        if lines.len() >= MAX_TEXT_LINES {
            hit_line_cap = true;
            break;
        }
        lines.push(raw_line.replace('\t', "    "));
    }
    Some((lines, has_more_bytes || hit_line_cap))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_text_archive_directory_and_binary_previews() {
        let tmp = tempfile::tempdir().unwrap();

        let txt = tmp.path().join("notes.txt");
        fs::write(&txt, "line 1\n\tindented line 2\n").unwrap();
        let ql_txt = load_quick_look(&txt);
        match ql_txt.content {
            PreviewContent::Text { lines, truncated } => {
                assert!(!truncated);
                assert_eq!(lines, vec!["line 1", "    indented line 2"]);
            }
            _ => panic!("expected text preview"),
        }

        let bin = tmp.path().join("blob.bin");
        fs::write(&bin, [0x7f, b'E', b'L', b'F', 0x00, 0x01]).unwrap();
        let ql_bin = load_quick_look(&bin);
        assert!(matches!(ql_bin.content, PreviewContent::Binary));

        let sub = tmp.path().join("folder");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("a.txt"), "a").unwrap();
        fs::write(sub.join("b.txt"), "b").unwrap();
        let ql_dir = load_quick_look(&sub);
        assert!(matches!(
            ql_dir.content,
            PreviewContent::Directory { item_count: 2 }
        ));

        let tgz = ops::compress_paths_to_archive(
            std::slice::from_ref(&txt),
            tmp.path(),
            ops::ArchiveFormat::TarGz,
        )
        .unwrap();
        let ql_arc = load_quick_look(&tgz);
        match ql_arc.content {
            PreviewContent::Archive { entries, total } => {
                assert_eq!(total, 1);
                assert_eq!(entries, vec!["notes.txt"]);
            }
            _ => panic!("expected archive preview"),
        }

        let png = tmp.path().join("sample.png");
        let rgba = [20, 120, 240, 255].repeat(4 * 4);
        astra_ui::save_png_rgba(&png, 4, 4, &rgba).unwrap();
        let ql_img = load_quick_look(&png);
        assert!(matches!(ql_img.content, PreviewContent::Image(_)));
    }
}
