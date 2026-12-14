use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn trash_root() -> PathBuf {
    let data = std::env::var_os("XDG_DATA_HOME")
        .filter(|path| PathBuf::from(path).is_absolute())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/share")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    data.join("Trash")
}

pub fn trash_has_items(files: &Path) -> bool {
    fs::read_dir(files)
        .ok()
        .is_some_and(|mut entries| entries.any(|entry| entry.is_ok()))
}
