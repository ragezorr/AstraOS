use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::UNIX_EPOCH,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileEntry {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub is_symlink: bool,
    pub size: u64,
    pub hidden: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConflictPolicy {
    Fail,
    Replace,
    KeepBoth,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NameError {
    Empty,
    InvalidSlash,
    AlreadyExists,
}

#[derive(Debug)]
pub enum OpError {
    Conflict(String),
    Cancelled,
    Io(io::Error),
    InvalidName(NameError),
}

impl From<io::Error> for OpError {
    fn from(err: io::Error) -> Self {
        Self::Io(err)
    }
}

impl std::fmt::Display for OpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Conflict(name) => write!(f, "name conflict: {name}"),
            Self::Cancelled => write!(f, "cancelled"),
            Self::Io(err) => write!(f, "{err}"),
            Self::InvalidName(err) => write!(f, "invalid name: {err:?}"),
        }
    }
}

pub fn validate_name(raw: &str) -> Result<&str, NameError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
        return Err(NameError::Empty);
    }
    if trimmed.contains('/') || trimmed.contains('\0') {
        return Err(NameError::InvalidSlash);
    }
    Ok(trimmed)
}

pub fn list_directory(
    dir: &Path,
    show_hidden: bool,
    filter: &str,
) -> Result<Vec<FileEntry>, io::Error> {
    let needle = filter.trim().to_lowercase();
    let mut entries = Vec::new();
    for item in fs::read_dir(dir)? {
        let item = match item {
            Ok(i) => i,
            Err(_) => continue,
        };
        let name = item.file_name().to_string_lossy().into_owned();
        let hidden = name.starts_with('.');
        if hidden && !show_hidden {
            continue;
        }
        if !needle.is_empty() && !name.to_lowercase().contains(&needle) {
            continue;
        }
        let path = item.path();
        let sym_meta = fs::symlink_metadata(&path).ok();
        let meta = fs::metadata(&path).ok().or(sym_meta.clone());
        let is_symlink = sym_meta
            .as_ref()
            .is_some_and(|m| m.file_type().is_symlink());
        let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
        let size = meta
            .as_ref()
            .map_or(0, |m| if is_dir { 0 } else { m.len() });
        entries.push(FileEntry {
            name,
            path,
            is_dir,
            is_symlink,
            size,
            hidden,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.name.cmp(&b.name))
    });
    Ok(entries)
}

pub fn create_folder(parent: &Path, name: &str) -> Result<PathBuf, OpError> {
    let valid = validate_name(name).map_err(OpError::InvalidName)?;
    let target = parent.join(valid);
    if target.exists() {
        return Err(OpError::InvalidName(NameError::AlreadyExists));
    }
    fs::create_dir(&target)?;
    Ok(target)
}

pub fn rename_entry(src: &Path, new_name: &str) -> Result<PathBuf, OpError> {
    let valid = validate_name(new_name).map_err(OpError::InvalidName)?;
    let parent = src.parent().ok_or_else(|| {
        OpError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "cannot rename root",
        ))
    })?;
    let target = parent.join(valid);
    if target == src {
        return Ok(target);
    }
    if target.exists() {
        return Err(OpError::InvalidName(NameError::AlreadyExists));
    }
    fs::rename(src, &target)?;
    Ok(target)
}

pub fn unique_copy_path(dest_dir: &Path, name: &str) -> PathBuf {
    let candidate = dest_dir.join(name);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(name);
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(name);
    let ext = path.extension().and_then(|s| s.to_str());
    for n in 2..=9999 {
        let next = match ext {
            Some(ext) if !name.starts_with('.') => format!("{stem} ({n}).{ext}"),
            _ => format!("{name} ({n})"),
        };
        let p = dest_dir.join(next);
        if !p.exists() {
            return p;
        }
    }
    dest_dir.join(format!("{name}_copy"))
}

pub fn count_entries(paths: &[PathBuf]) -> usize {
    let mut total = 0usize;
    for path in paths {
        total += count_one(path);
    }
    total.max(1)
}

fn count_one(path: &Path) -> usize {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 1;
    };
    if !meta.is_dir() || meta.file_type().is_symlink() {
        return 1;
    }
    let mut count = 1usize;
    if let Ok(read) = fs::read_dir(path) {
        for entry in read.flatten() {
            count += count_one(&entry.path());
        }
    }
    count
}

pub fn copy_paths_with_progress<F>(
    sources: &[PathBuf],
    dest_dir: &Path,
    policy: ConflictPolicy,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<Vec<PathBuf>, OpError>
where
    F: FnMut(usize, usize),
{
    let total = count_entries(sources);
    let mut done = 0usize;
    let mut created = Vec::new();
    on_progress(0, total);

    for src in sources {
        if cancel.load(Ordering::Relaxed) {
            return Err(OpError::Cancelled);
        }
        let name = src
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .ok_or_else(|| {
                OpError::Io(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "source has no file name",
                ))
            })?;
        let mut target = dest_dir.join(&name);
        if target.exists() {
            // Prevent copying a directory into itself
            if src == &target && policy == ConflictPolicy::Replace {
                target = unique_copy_path(dest_dir, &name);
            } else {
                match policy {
                    ConflictPolicy::Fail => return Err(OpError::Conflict(name)),
                    ConflictPolicy::KeepBoth => target = unique_copy_path(dest_dir, &name),
                    ConflictPolicy::Replace => {
                        if target.is_dir() {
                            fs::remove_dir_all(&target)?;
                        } else {
                            fs::remove_file(&target)?;
                        }
                    }
                }
            }
        }
        copy_recursive(src, &target, cancel, &mut done, total, &mut on_progress)?;
        created.push(target);
    }
    Ok(created)
}

fn copy_recursive<F>(
    src: &Path,
    dst: &Path,
    cancel: &Arc<AtomicBool>,
    done: &mut usize,
    total: usize,
    on_progress: &mut F,
) -> Result<(), OpError>
where
    F: FnMut(usize, usize),
{
    if cancel.load(Ordering::Relaxed) {
        return Err(OpError::Cancelled);
    }
    let meta = fs::symlink_metadata(src)?;
    if meta.file_type().is_symlink() {
        let link_target = fs::read_link(src)?;
        std::os::unix::fs::symlink(link_target, dst)?;
        *done += 1;
        on_progress(*done, total);
        return Ok(());
    }
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        *done += 1;
        on_progress(*done, total);
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let child_dst = dst.join(entry.file_name());
            copy_recursive(&entry.path(), &child_dst, cancel, done, total, on_progress)?;
        }
    } else {
        fs::copy(src, dst)?;
        *done += 1;
        on_progress(*done, total);
    }
    Ok(())
}

pub use astra_files::trash_root;

pub fn trash_files_dir(root: &Path) -> PathBuf {
    root.join("files")
}

pub fn move_to_trash_in(src: &Path, root: &Path) -> Result<PathBuf, OpError> {
    let files_dir = root.join("files");
    let info_dir = root.join("info");
    fs::create_dir_all(&files_dir)?;
    fs::create_dir_all(&info_dir)?;
    let orig_name = src
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| {
            OpError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cannot trash root path",
            ))
        })?;
    let target = unique_copy_path(&files_dir, &orig_name);
    let trash_name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or(orig_name);
    let info_path = info_dir.join(format!("{trash_name}.trashinfo"));
    let secs = std::time::SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let info_content = format!(
        "[Trash Info]\nPath={}\nDeletionDate={secs}\n",
        src.to_string_lossy()
    );
    fs::write(&info_path, info_content)?;
    if fs::rename(src, &target).is_err() {
        let cancel = Arc::new(AtomicBool::new(false));
        let mut done = 0;
        let total = count_one(src);
        copy_recursive(src, &target, &cancel, &mut done, total, &mut |_, _| {})?;
        if src.is_dir() && !fs::symlink_metadata(src)?.file_type().is_symlink() {
            fs::remove_dir_all(src)?;
        } else {
            fs::remove_file(src)?;
        }
    }
    Ok(target)
}

pub fn restore_from_trash_in(trash_item: &Path, root: &Path) -> Result<PathBuf, OpError> {
    let name = trash_item
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .ok_or_else(|| OpError::Io(io::Error::new(io::ErrorKind::InvalidInput, "bad item")))?;
    let info_path = root.join("info").join(format!("{name}.trashinfo"));
    let info = fs::read_to_string(&info_path)?;
    let orig_str = info
        .lines()
        .find_map(|line| line.strip_prefix("Path="))
        .ok_or_else(|| {
            OpError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                "missing original Path in trashinfo",
            ))
        })?;
    let orig = PathBuf::from(orig_str);
    let dest = if orig.exists() {
        let parent = orig.parent().unwrap_or_else(|| Path::new("/"));
        let fname = orig
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| name.clone());
        unique_copy_path(parent, &fname)
    } else {
        if let Some(parent) = orig.parent() {
            fs::create_dir_all(parent)?;
        }
        orig
    };
    fs::rename(trash_item, &dest)?;
    let _ = fs::remove_file(&info_path);
    Ok(dest)
}

pub fn empty_trash_in<F>(
    root: &Path,
    cancel: &Arc<AtomicBool>,
    mut on_progress: F,
) -> Result<(), OpError>
where
    F: FnMut(usize, usize),
{
    let files_dir = root.join("files");
    let info_dir = root.join("info");
    if !files_dir.exists() {
        return Ok(());
    }
    let items: Vec<PathBuf> = fs::read_dir(&files_dir)?
        .flatten()
        .map(|e| e.path())
        .collect();
    let total = items.len().max(1);
    on_progress(0, total);
    for (idx, item) in items.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err(OpError::Cancelled);
        }
        if item.is_dir()
            && !fs::symlink_metadata(item)
                .map(|m| m.file_type().is_symlink())
                .unwrap_or(false)
        {
            fs::remove_dir_all(item)?;
        } else {
            fs::remove_file(item)?;
        }
        if let Some(fname) = item.file_name() {
            let _ =
                fs::remove_file(info_dir.join(format!("{}.trashinfo", fname.to_string_lossy())));
        }
        on_progress(idx + 1, total);
    }
    Ok(())
}

pub fn terminal_command_for_dir(dir: &Path) -> Command {
    let program = std::env::var_os("ASTRA_TERMINAL").unwrap_or_else(|| "astra-terminal".into());
    let mut cmd = Command::new(program);
    cmd.arg("--working-directory").arg(dir);
    cmd
}

pub fn format_size(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = KIB * 1024.0;
    const GIB: f64 = MIB * 1024.0;
    let b = bytes as f64;
    if b >= GIB {
        format!("{:.1} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn validates_names_and_creates_renames_and_lists_entries() {
        assert_eq!(validate_name(""), Err(NameError::Empty));
        assert_eq!(validate_name(".."), Err(NameError::Empty));
        assert_eq!(validate_name("a/b"), Err(NameError::InvalidSlash));
        assert_eq!(validate_name("Нова тека"), Ok("Нова тека"));

        let tmp = tempfile::tempdir().unwrap();
        let dir = create_folder(tmp.path(), "Папка Київ").unwrap();
        assert!(dir.is_dir());
        assert!(matches!(
            create_folder(tmp.path(), "Папка Київ"),
            Err(OpError::InvalidName(NameError::AlreadyExists))
        ));

        let file = tmp.path().join("note.txt");
        fs::write(&file, "hello").unwrap();
        fs::write(tmp.path().join(".hidden"), "x").unwrap();

        let visible = list_directory(tmp.path(), false, "").unwrap();
        assert_eq!(visible.len(), 2);
        assert!(visible[0].is_dir);
        assert_eq!(visible[0].name, "Папка Київ");
        assert_eq!(visible[1].name, "note.txt");

        let with_hidden = list_directory(tmp.path(), true, "").unwrap();
        assert_eq!(with_hidden.len(), 3);

        let renamed = rename_entry(&file, "нотатка.txt").unwrap();
        assert!(renamed.exists());
        assert!(!file.exists());
    }

    #[test]
    fn copy_handles_conflicts_cancellation_and_recursive_dirs() {
        let tmp = tempfile::tempdir().unwrap();
        let src_dir = tmp.path().join("src");
        let dst_dir = tmp.path().join("dst");
        fs::create_dir_all(src_dir.join("sub")).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();
        fs::write(src_dir.join("sub/a.txt"), "one").unwrap();
        fs::write(src_dir.join("b.txt"), "two").unwrap();
        fs::write(dst_dir.join("b.txt"), "existing").unwrap();

        let cancel = Arc::new(AtomicBool::new(false));
        // Conflict detection on Fail policy
        let res = copy_paths_with_progress(
            &[src_dir.join("b.txt")],
            &dst_dir,
            ConflictPolicy::Fail,
            &cancel,
            |_, _| {},
        );
        assert!(matches!(res, Err(OpError::Conflict(ref n)) if n == "b.txt"));

        // KeepBoth creates "b (2).txt" and preserves existing
        let kept = copy_paths_with_progress(
            &[src_dir.join("b.txt")],
            &dst_dir,
            ConflictPolicy::KeepBoth,
            &cancel,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(kept[0].file_name().unwrap(), "b (2).txt");
        assert_eq!(
            fs::read_to_string(dst_dir.join("b.txt")).unwrap(),
            "existing"
        );
        assert_eq!(fs::read_to_string(&kept[0]).unwrap(), "two");

        // Replace overwrites existing
        copy_paths_with_progress(
            &[src_dir.join("b.txt")],
            &dst_dir,
            ConflictPolicy::Replace,
            &cancel,
            |_, _| {},
        )
        .unwrap();
        assert_eq!(fs::read_to_string(dst_dir.join("b.txt")).unwrap(), "two");

        // Cancellation aborts immediately
        let cancelled = Arc::new(AtomicBool::new(true));
        let abort = copy_paths_with_progress(
            &[src_dir.join("sub")],
            &dst_dir,
            ConflictPolicy::KeepBoth,
            &cancelled,
            |_, _| {},
        );
        assert!(matches!(abort, Err(OpError::Cancelled)));
    }

    #[test]
    fn trash_move_restore_and_empty_work_cleanly() {
        let tmp = tempfile::tempdir().unwrap();
        let trash = tmp.path().join("Trash");
        let work = tmp.path().join("work");
        fs::create_dir_all(&work).unwrap();
        let f = work.join("документ.txt");
        fs::write(&f, "data").unwrap();

        let trashed = move_to_trash_in(&f, &trash).unwrap();
        assert!(!f.exists());
        assert!(trashed.exists());

        let restored = restore_from_trash_in(&trashed, &trash).unwrap();
        assert_eq!(restored, f);
        assert_eq!(fs::read_to_string(&restored).unwrap(), "data");

        let trashed2 = move_to_trash_in(&restored, &trash).unwrap();
        assert!(trashed2.exists());
        let cancel = Arc::new(AtomicBool::new(false));
        empty_trash_in(&trash, &cancel, |_, _| {}).unwrap();
        assert!(
            list_directory(&trash_files_dir(&trash), true, "")
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn permission_denied_is_reported_and_terminal_arg_preserves_spaces_and_cyrillic() {
        let tmp = tempfile::tempdir().unwrap();
        let locked = tmp.path().join("locked");
        fs::create_dir(&locked).unwrap();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
        // Root ignores chmod 000, normal user gets PermissionDenied
        let err = list_directory(&locked, false, "");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        if libc_geteuid() != 0 {
            assert!(err.is_err());
        }

        let dir = PathBuf::from("/tmp/Папка з пробілами Київ 2026");
        let cmd = terminal_command_for_dir(&dir);
        let args: Vec<_> = cmd.get_args().collect();
        assert_eq!(args.len(), 2);
        assert_eq!(args[0], "--working-directory");
        assert_eq!(args[1], dir.as_os_str());
    }

    fn libc_geteuid() -> u32 {
        fs::read_to_string("/proc/self/status")
            .ok()
            .and_then(|s| {
                s.lines()
                    .find(|l| l.starts_with("Uid:"))
                    .and_then(|l| l.split_whitespace().nth(2))
                    .and_then(|v| v.parse().ok())
            })
            .unwrap_or(1000)
    }
}
