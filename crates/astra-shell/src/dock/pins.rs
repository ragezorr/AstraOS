use std::{
    fs::{self, OpenOptions},
    io,
    path::{Path, PathBuf},
};

use astra_ui::DockConfig;
use rustix::fs::{FlockOperation, flock};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct DockPin {
    pub key: String,
    pub desktop_id: String,
}

pub(super) fn path() -> Option<PathBuf> {
    Some(DockConfig::user_path()?.with_file_name("dock-pins.list"))
}

fn read(path: &Path) -> io::Result<Vec<DockPin>> {
    let content = match fs::read_to_string(path) {
        Ok(content) => content,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut pins: Vec<DockPin> = Vec::new();
    for (key, desktop_id) in content.lines().filter_map(|line| line.split_once('\t')) {
        if !key.is_empty()
            && key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
            && super::builtin_slot(key).is_none()
            && crate::sys::valid_desktop_id(desktop_id)
            && !pins.iter().any(|pin| pin.key == key)
        {
            pins.push(DockPin {
                key: key.to_owned(),
                desktop_id: desktop_id.to_owned(),
            });
        }
    }
    Ok(pins)
}

pub(crate) fn current() -> Vec<DockPin> {
    path()
        .map(|path| read(&path).unwrap_or_default())
        .unwrap_or_default()
}

pub(crate) fn set(pin: &DockPin, pinned: bool) -> io::Result<()> {
    let path = path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME/XDG_CONFIG_HOME unset"))?;
    fs::create_dir_all(path.parent().unwrap())?;
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(path.with_extension("lock"))?;
    flock(&lock, FlockOperation::LockExclusive)?;

    let mut pins = read(&path)?;
    if let Some(index) = pins.iter().position(|saved| saved.key == pin.key) {
        if pinned {
            return Ok(());
        }
        pins.remove(index);
    } else if pinned {
        pins.push(pin.clone());
    } else {
        return Ok(());
    }
    let mut content = String::new();
    for pin in pins {
        content.push_str(&pin.key);
        content.push('\t');
        content.push_str(&pin.desktop_id);
        content.push('\n');
    }
    let temporary = path.with_extension("tmp");
    fs::write(&temporary, content)?;
    fs::rename(temporary, path)
}
