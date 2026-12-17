use std::{
    collections::{HashSet, VecDeque},
    fs,
    io::{self, Read},
    os::unix::fs::{MetadataExt, PermissionsExt},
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
    pub is_executable: bool,
    pub size: u64,
    pub hidden: bool,
    pub relative_dir: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutableFormat {
    ElfBinary,
    ShebangScript,
    Other,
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
        let entry = build_file_entry(name, item.path(), hidden, None);
        entries.push(entry);
    }
    entries.sort_by_cached_key(|e| (!e.is_dir, e.name.to_lowercase(), e.name.clone()));
    Ok(entries)
}

fn build_file_entry(
    name: String,
    path: PathBuf,
    hidden: bool,
    relative_dir: Option<String>,
) -> FileEntry {
    let sym_meta = fs::symlink_metadata(&path).ok();
    let is_symlink = sym_meta
        .as_ref()
        .is_some_and(|m| m.file_type().is_symlink());
    let meta = if is_symlink {
        fs::metadata(&path).ok().or(sym_meta)
    } else {
        sym_meta
    };
    let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
    let is_executable = meta
        .as_ref()
        .is_some_and(|m| !is_dir && (m.mode() & 0o111) != 0);
    let size = meta
        .as_ref()
        .map_or(0, |m| if is_dir { 0 } else { m.len() });
    FileEntry {
        name,
        path,
        is_dir,
        is_symlink,
        is_executable,
        size,
        hidden,
        relative_dir,
    }
}

fn is_pseudo_root_child(root: &Path, child: &Path) -> bool {
    root == Path::new("/")
        && matches!(
            child.to_str(),
            Some("/proc" | "/sys" | "/dev" | "/run")
        )
}

/// Recursively search `root` in breadth-first order for entries matching `query`.
/// Returns `(entries, truncated)` when `max_results` is reached.
pub fn search_directory_recursive(
    root: &Path,
    query: &str,
    show_hidden: bool,
    cancel: &Arc<AtomicBool>,
    max_results: usize,
) -> (Vec<FileEntry>, bool) {
    let needle = query.trim().to_lowercase();
    if needle.is_empty() || max_results == 0 || cancel.load(Ordering::Relaxed) {
        return (Vec::new(), false);
    }

    let mut queue: VecDeque<(PathBuf, Option<String>)> = VecDeque::new();
    queue.push_back((root.to_path_buf(), None));
    let mut results = Vec::new();
    let mut truncated = false;

    while let Some((dir, rel_dir)) = queue.pop_front() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Ok(read) = fs::read_dir(&dir) else {
            continue;
        };
        let mut children: Vec<_> = read.flatten().collect();
        children.sort_by_cached_key(|entry| entry.file_name().to_string_lossy().to_lowercase());

        for item in children {
            if cancel.load(Ordering::Relaxed) {
                return (results, truncated);
            }
            let name = item.file_name().to_string_lossy().into_owned();
            let hidden = name.starts_with('.');
            if hidden && !show_hidden {
                continue;
            }
            let path = item.path();
            if is_pseudo_root_child(root, &path) {
                continue;
            }
            let file_type = item.file_type().ok();
            let is_symlink = file_type.as_ref().is_some_and(|ft| ft.is_symlink());
            let is_real_dir = file_type.as_ref().is_some_and(|ft| ft.is_dir());

            if name.to_lowercase().contains(&needle) {
                if results.len() >= max_results {
                    truncated = true;
                    return (results, truncated);
                }
                results.push(build_file_entry(name.clone(), path.clone(), hidden, rel_dir.clone()));
            }

            if !is_symlink && is_real_dir {
                let next_rel = match &rel_dir {
                    Some(prefix) => format!("{prefix}/{name}"),
                    None => name,
                };
                queue.push_back((path, Some(next_rel)));
            }
        }
    }

    (results, truncated)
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
    unique_copy_path_where(dest_dir, name, |path| path.symlink_metadata().is_ok())
}

fn unique_copy_path_where(
    dest_dir: &Path,
    name: &str,
    occupied: impl Fn(&Path) -> bool,
) -> PathBuf {
    let candidate = dest_dir.join(name);
    if !occupied(&candidate) {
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
        if !occupied(&p) {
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
    let destination = dest_dir.canonicalize()?;
    let mut targets = HashSet::new();
    let mut plan = Vec::with_capacity(sources.len());
    for src in sources {
        if cancel.load(Ordering::Relaxed) {
            return Err(OpError::Cancelled);
        }
        let name = src.file_name().ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "source has no file name")
        })?;
        let source_meta = fs::symlink_metadata(src)?;
        if source_meta.is_dir() && destination.starts_with(src.canonicalize()?) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "destination is inside the source directory",
            )
            .into());
        }
        let mut target = destination.join(name);
        let mut existing = entry_id(&target)?;
        let same_entry = existing == Some((source_meta.dev(), source_meta.ino()));
        if existing.is_some() || targets.contains(&target) {
            match policy {
                ConflictPolicy::KeepBoth => {
                    target =
                        unique_copy_path_where(&destination, &name.to_string_lossy(), |path| {
                            path.symlink_metadata().is_ok() || targets.contains(path)
                        });
                    existing = None;
                }
                ConflictPolicy::Replace if same_entry => {
                    target =
                        unique_copy_path_where(&destination, &name.to_string_lossy(), |path| {
                            path.symlink_metadata().is_ok() || targets.contains(path)
                        });
                    existing = None;
                }
                ConflictPolicy::Replace if !targets.contains(&target) => {}
                _ => return Err(OpError::Conflict(name.to_string_lossy().into_owned())),
            }
        }
        targets.insert(target.clone());
        plan.push((src, target, existing));
    }

    let total = count_entries(sources);
    let mut done = 0;
    on_progress(0, total);
    let workspace = tempfile::Builder::new()
        .prefix(".astra-copy-")
        .tempdir_in(&destination)?;
    let mut copies = Vec::with_capacity(plan.len());
    for (index, (src, target, existing)) in plan.into_iter().enumerate() {
        let staged = workspace.path().join(index.to_string());
        copy_recursive(src, &staged, cancel, &mut done, total, &mut on_progress)?;
        copies.push(StagedCopy::new(staged, target, existing)?);
    }
    if cancel.load(Ordering::Relaxed) {
        return Err(OpError::Cancelled);
    }
    publish_copies(workspace, copies).map_err(OpError::from)
}

struct StagedCopy {
    staged: PathBuf,
    target: PathBuf,
    previous: Option<(u64, u64)>,
    incoming: (u64, u64),
}

impl StagedCopy {
    fn new(staged: PathBuf, target: PathBuf, previous: Option<(u64, u64)>) -> io::Result<Self> {
        let incoming = entry_id(&staged)?.ok_or(io::ErrorKind::NotFound)?;
        Ok(Self {
            staged,
            target,
            previous,
            incoming,
        })
    }
}

fn publish_copies(
    workspace: tempfile::TempDir,
    copies: Vec<StagedCopy>,
) -> io::Result<Vec<PathBuf>> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};

    let changed = || {
        io::Error::new(
            io::ErrorKind::AlreadyExists,
            "destination changed while copying",
        )
    };
    let mut published = 0;
    let result = (|| {
        for copy in &copies {
            if entry_id(&copy.target)? != copy.previous {
                return Err(changed());
            }
            let flags = if copy.previous.is_some() {
                RenameFlags::EXCHANGE
            } else {
                RenameFlags::NOREPLACE
            };
            // Exchanging paths leaves the previous entry available for rollback.
            renameat_with(CWD, &copy.staged, CWD, &copy.target, flags).map_err(io::Error::from)?;
            published += 1;
            if entry_id(&copy.staged)? != copy.previous {
                return Err(changed());
            }
        }
        Ok(())
    })();
    if let Err(error) = result {
        let mut restored_all = true;
        for copy in copies[..published].iter().rev() {
            let flags = if copy.previous.is_some() {
                RenameFlags::EXCHANGE
            } else {
                RenameFlags::NOREPLACE
            };
            let still_ours = entry_id(&copy.target).is_ok_and(|id| id == Some(copy.incoming));
            if !still_ours || renameat_with(CWD, &copy.target, CWD, &copy.staged, flags).is_err() {
                restored_all = false;
            }
        }
        if !restored_all {
            let recovery = workspace.keep();
            return Err(io::Error::new(
                error.kind(),
                format!("{error}; recovery files kept in {}", recovery.display()),
            ));
        }
        return Err(error);
    }
    Ok(copies.into_iter().map(|item| item.target).collect())
}

fn entry_id(path: &Path) -> io::Result<Option<(u64, u64)>> {
    match fs::symlink_metadata(path) {
        Ok(meta) => Ok(Some((meta.dev(), meta.ino()))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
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
    } else if meta.is_file() {
        fs::copy(src, dst)?;
        *done += 1;
        on_progress(*done, total);
    } else {
        return Err(
            io::Error::new(io::ErrorKind::InvalidInput, "source is not a regular file").into(),
        );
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

fn is_shared_library_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name.ends_with(".so") {
        return true;
    }
    if let Some(idx) = name.rfind(".so.") {
        let ver = &name[idx + 4..];
        return !ver.is_empty() && ver.chars().all(|c| c.is_ascii_digit() || c == '.');
    }
    false
}

pub fn sniff_executable_format(path: &Path) -> ExecutableFormat {
    let Ok(mut file) = fs::File::open(path) else {
        return ExecutableFormat::Other;
    };
    let mut buf = [0u8; 20];
    let Ok(n) = file.read(&mut buf) else {
        return ExecutableFormat::Other;
    };
    let head = &buf[..n];
    if head.len() >= 18 && head.starts_with(b"\x7fELF") {
        let e_type = match head[5] {
            1 => u16::from_le_bytes([head[16], head[17]]),
            2 => u16::from_be_bytes([head[16], head[17]]),
            _ => return ExecutableFormat::Other,
        };
        if e_type == 2 || (e_type == 3 && !is_shared_library_name(path)) {
            return ExecutableFormat::ElfBinary;
        }
        return ExecutableFormat::Other;
    }
    if head.starts_with(b"#!") {
        return ExecutableFormat::ShebangScript;
    }
    ExecutableFormat::Other
}

pub fn set_executable(path: &Path, executable: bool) -> io::Result<()> {
    let mode = fs::metadata(path)?.mode();
    let new_mode = if executable {
        mode | 0o100 | ((mode & 0o040) >> 2) | ((mode & 0o004) >> 2)
    } else {
        mode & !0o111
    };
    fs::set_permissions(path, fs::Permissions::from_mode(new_mode))
}

pub fn program_command(path: &Path) -> Command {
    let mut cmd = Command::new(path);
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        cmd.current_dir(parent);
    }
    cmd
}

pub fn terminal_command_for_program(path: &Path, exit_prompt: &str) -> Command {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("/"));
    let mut cmd = terminal_command_for_dir(parent);
    cmd.arg("-e")
        .arg("/bin/sh")
        .arg("-c")
        .arg("\"$1\"; status=$?; printf '\\n[%s] %s ' \"$status\" \"$2\"; read -r _")
        .arg("--")
        .arg(path)
        .arg(exit_prompt);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArchiveFormat {
    TarGz,
    Zip,
}

const ARCHIVE_SUFFIXES: &[&str] = &[
    ".tar.gz",
    ".tar.xz",
    ".tar.zst",
    ".tar.bz2",
    ".tgz",
    ".txz",
    ".tzst",
    ".tbz2",
    ".tar",
    ".zip",
    ".7z",
    ".rar",
];

pub fn is_archive_path(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let lower = name.to_ascii_lowercase();
    ARCHIVE_SUFFIXES.iter().any(|ext| lower.ends_with(ext))
}

pub fn archive_stem(path: &Path) -> String {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return "archive".to_owned();
    };
    let lower = name.to_ascii_lowercase();
    for ext in ARCHIVE_SUFFIXES {
        if lower.ends_with(ext) && name.len() > ext.len() {
            return name[..name.len() - ext.len()].to_owned();
        }
    }
    path.file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("archive")
        .to_owned()
}

fn validate_archive_members(archive: &Path) -> Result<(), OpError> {
    let out = Command::new("bsdtar").arg("-tf").arg(archive).output()?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(OpError::Io(io::Error::other(if msg.is_empty() {
            "bsdtar failed reading archive".to_owned()
        } else {
            msg
        })));
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let mut has_entry = false;
    for line in text.lines() {
        let entry = line.trim();
        if entry.is_empty() {
            continue;
        }
        has_entry = true;
        let p = Path::new(entry);
        if p.is_absolute()
            || p.components().any(|c| {
                matches!(
                    c,
                    std::path::Component::ParentDir
                        | std::path::Component::RootDir
                        | std::path::Component::Prefix(_)
                )
            })
        {
            return Err(OpError::Io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("unsafe archive path: {entry}"),
            )));
        }
    }
    if !has_entry {
        return Err(OpError::Io(io::Error::new(
            io::ErrorKind::InvalidData,
            "archive is empty",
        )));
    }
    Ok(())
}

pub fn extract_archive_to_dir(archive: &Path, dest_parent: &Path) -> Result<PathBuf, OpError> {
    validate_archive_members(archive)?;
    let staging = tempfile::Builder::new()
        .prefix(".astra-extract-")
        .tempdir_in(dest_parent)?;
    let out = Command::new("bsdtar")
        .arg("-xf")
        .arg(archive)
        .arg("-C")
        .arg(staging.path())
        .output()?;
    if !out.status.success() {
        let msg = String::from_utf8_lossy(&out.stderr).trim().to_owned();
        return Err(OpError::Io(io::Error::other(if msg.is_empty() {
            "bsdtar extraction failed".to_owned()
        } else {
            msg
        })));
    }

    let mut top: Vec<fs::DirEntry> = Vec::new();
    for entry in fs::read_dir(staging.path())? {
        top.push(entry?);
    }
    if top.len() == 1 {
        let only = top.remove(0);
        let name = only.file_name().to_string_lossy().into_owned();
        let target = unique_copy_path(dest_parent, &name);
        fs::rename(only.path(), &target)?;
        Ok(target)
    } else {
        let target = unique_copy_path(dest_parent, &archive_stem(archive));
        let staging_path = staging.keep();
        if let Err(err) = fs::rename(&staging_path, &target) {
            let _ = fs::remove_dir_all(&staging_path);
            return Err(OpError::Io(err));
        }
        Ok(target)
    }
}

pub fn compress_paths_to_archive(
    sources: &[PathBuf],
    dest_dir: &Path,
    format: ArchiveFormat,
) -> Result<PathBuf, OpError> {
    if sources.is_empty() {
        return Err(OpError::Io(io::Error::new(
            io::ErrorKind::InvalidInput,
            "no source paths to compress",
        )));
    }
    let stem = if sources.len() == 1 {
        let p = &sources[0];
        if p.is_dir() {
            p.file_name()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("archive")
                .to_owned()
        } else {
            archive_stem(p)
        }
    } else {
        dest_dir
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("archive")
            .to_owned()
    };
    let ext = match format {
        ArchiveFormat::TarGz => "tar.gz",
        ArchiveFormat::Zip => "zip",
    };
    let target = unique_copy_path(dest_dir, &format!("{stem}.{ext}"));
    let tmp_name = format!(
        ".astra-pack-{}.part",
        target
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("archive")
    );
    let tmp = dest_dir.join(tmp_name);

    let mut cmd = Command::new("bsdtar");
    match format {
        ArchiveFormat::TarGz => {
            cmd.arg("-czf").arg(&tmp);
        }
        ArchiveFormat::Zip => {
            cmd.arg("--format").arg("zip").arg("-cf").arg(&tmp);
        }
    }
    for src in sources {
        let parent = src
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or_else(|| Path::new("/"));
        let name = src.file_name().ok_or_else(|| {
            OpError::Io(io::Error::new(
                io::ErrorKind::InvalidInput,
                "source path missing filename",
            ))
        })?;
        cmd.arg("-C").arg(parent).arg(name);
    }

    let out = cmd.output();
    match out {
        Ok(output) if output.status.success() => {
            if let Err(err) = fs::rename(&tmp, &target) {
                let _ = fs::remove_file(&tmp);
                return Err(OpError::Io(err));
            }
            Ok(target)
        }
        Ok(output) => {
            let _ = fs::remove_file(&tmp);
            let msg = String::from_utf8_lossy(&output.stderr).trim().to_owned();
            Err(OpError::Io(io::Error::other(if msg.is_empty() {
                "bsdtar compression failed".to_owned()
            } else {
                msg
            })))
        }
        Err(err) => {
            let _ = fs::remove_file(&tmp);
            Err(OpError::Io(err))
        }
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
    fn replacement_preserves_previous_content_on_cancel_and_copy_error() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("original/project");
        let destination = fixture.path().join("destination");
        let previous = destination.join("project");
        fs::create_dir_all(&source).unwrap();
        fs::create_dir_all(&previous).unwrap();
        fs::write(previous.join("keep.txt"), "keep").unwrap();
        fs::write(source.join("new.txt"), "new").unwrap();
        let cancel = Arc::new(AtomicBool::new(false));
        let copy = |callback: &mut dyn FnMut(usize, usize)| {
            copy_paths_with_progress(
                std::slice::from_ref(&source),
                &destination,
                ConflictPolicy::Replace,
                &cancel,
                callback,
            )
        };

        let result = copy(&mut |done, total| {
            if done == total {
                cancel.store(true, Ordering::Relaxed);
            }
        });
        assert!(matches!(result, Err(OpError::Cancelled)));
        assert_eq!(
            fs::read_to_string(previous.join("keep.txt")).unwrap(),
            "keep"
        );

        cancel.store(false, Ordering::Relaxed);
        let socket_path = source.join("socket");
        let socket = std::os::unix::net::UnixListener::bind(&socket_path).unwrap();
        assert!(matches!(copy(&mut |_, _| {}), Err(OpError::Io(_))));
        assert_eq!(
            fs::read_to_string(previous.join("keep.txt")).unwrap(),
            "keep"
        );
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 1);
        drop(socket);
        fs::remove_file(socket_path).unwrap();

        copy(&mut |_, _| {}).unwrap();
        assert_eq!(fs::read_to_string(previous.join("new.txt")).unwrap(), "new");
        assert!(!previous.join("keep.txt").exists());
        assert_eq!(fs::read_dir(&destination).unwrap().count(), 1);
    }

    #[test]
    fn publishing_rolls_back_previous_items_if_a_later_destination_changes() {
        let destination = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir_in(destination.path()).unwrap();
        let mut copies = Vec::new();
        for name in ["first", "second"] {
            let staged = staging.path().join(name);
            let target = destination.path().join(name);
            fs::write(&staged, "incoming").unwrap();
            fs::write(&target, "original").unwrap();
            copies
                .push(StagedCopy::new(staged, target.clone(), entry_id(&target).unwrap()).unwrap());
        }
        let unrelated = destination.path().join("unrelated");
        fs::write(&unrelated, "another writer").unwrap();
        fs::rename(&unrelated, destination.path().join("second")).unwrap();
        assert!(publish_copies(staging, copies).is_err());
        assert_eq!(
            fs::read_to_string(destination.path().join("first")).unwrap(),
            "original"
        );
        assert_eq!(
            fs::read_to_string(destination.path().join("second")).unwrap(),
            "another writer"
        );
        assert_eq!(fs::read_dir(destination.path()).unwrap().count(), 2);
    }

    #[test]
    fn rejects_copy_into_a_child_even_through_a_directory_symlink() {
        let fixture = tempfile::tempdir().unwrap();
        let source = fixture.path().join("project");
        let nested = source.join("nested");
        fs::create_dir_all(&nested).unwrap();
        let alias = fixture.path().join("alias");
        std::os::unix::fs::symlink(&nested, &alias).unwrap();
        let result = copy_paths_with_progress(
            &[source],
            &alias,
            ConflictPolicy::KeepBoth,
            &Arc::new(AtomicBool::new(false)),
            |_, _| {},
        );
        assert!(
            matches!(result, Err(OpError::Io(ref e)) if e.kind() == io::ErrorKind::InvalidInput)
        );
        assert_eq!(fs::read_dir(nested).unwrap().count(), 0);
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

    #[test]
    fn recursive_search_finds_nested_files_and_tracks_relative_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let sub = tmp.path().join("docs").join("nested");
        fs::create_dir_all(&sub).unwrap();
        fs::write(tmp.path().join("report-top.txt"), "top").unwrap();
        fs::write(sub.join("Report-Deep.md"), "deep").unwrap();
        let hidden_dir = tmp.path().join(".secret");
        fs::create_dir(&hidden_dir).unwrap();
        fs::write(hidden_dir.join("report-hidden.txt"), "hidden").unwrap();

        let cancel = Arc::new(AtomicBool::new(false));
        let (found, truncated) =
            search_directory_recursive(tmp.path(), "report", false, &cancel, 100);
        assert!(!truncated);
        assert_eq!(found.len(), 2);
        assert_eq!(found[0].name, "report-top.txt");
        assert_eq!(found[0].relative_dir, None);
        assert_eq!(found[1].name, "Report-Deep.md");
        assert_eq!(found[1].relative_dir.as_deref(), Some("docs/nested"));

        let (found_hidden, _) =
            search_directory_recursive(tmp.path(), "report", true, &cancel, 100);
        assert_eq!(found_hidden.len(), 3);
        assert!(
            found_hidden
                .iter()
                .any(|e| e.name == "report-hidden.txt" && e.relative_dir.as_deref() == Some(".secret"))
        );
    }

    #[test]
    fn recursive_search_skips_symlink_cycles_and_honors_cancel_and_limit() {
        let tmp = tempfile::tempdir().unwrap();
        let dir_a = tmp.path().join("a");
        fs::create_dir(&dir_a).unwrap();
        fs::write(dir_a.join("match-1.txt"), "1").unwrap();
        fs::write(dir_a.join("match-2.txt"), "2").unwrap();
        fs::write(dir_a.join("match-3.txt"), "3").unwrap();
        std::os::unix::fs::symlink(tmp.path(), dir_a.join("loop")).unwrap();

        let cancel = Arc::new(AtomicBool::new(false));
        let (limited, truncated) =
            search_directory_recursive(tmp.path(), "match", false, &cancel, 2);
        assert!(truncated);
        assert_eq!(limited.len(), 2);

        let cancelled = Arc::new(AtomicBool::new(true));
        let (empty, trunc_cancel) =
            search_directory_recursive(tmp.path(), "match", false, &cancelled, 100);
        assert!(!trunc_cancel);
        assert!(empty.is_empty());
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

    #[test]
    fn sniffs_elf_pie_shared_lib_shebang_and_plain_files() {
        let tmp = tempfile::tempdir().unwrap();
        let make_elf = |ei_data: u8, e_type: u16| -> Vec<u8> {
            let mut bytes = vec![0u8; 20];
            bytes[0..4].copy_from_slice(b"\x7fELF");
            bytes[4] = 2; // ELF64
            bytes[5] = ei_data;
            let t = if ei_data == 1 {
                e_type.to_le_bytes()
            } else {
                e_type.to_be_bytes()
            };
            bytes[16..18].copy_from_slice(&t);
            bytes
        };

        let exec_bin = tmp.path().join("mytool");
        fs::write(&exec_bin, make_elf(1, 2)).unwrap();
        assert_eq!(sniff_executable_format(&exec_bin), ExecutableFormat::ElfBinary);

        let pie_bin = tmp.path().join("pietool");
        fs::write(&pie_bin, make_elf(1, 3)).unwrap();
        assert_eq!(sniff_executable_format(&pie_bin), ExecutableFormat::ElfBinary);

        let be_bin = tmp.path().join("betool");
        fs::write(&be_bin, make_elf(2, 2)).unwrap();
        assert_eq!(sniff_executable_format(&be_bin), ExecutableFormat::ElfBinary);

        let so_lib = tmp.path().join("libfoo.so");
        fs::write(&so_lib, make_elf(1, 3)).unwrap();
        assert_eq!(sniff_executable_format(&so_lib), ExecutableFormat::Other);

        let so_ver = tmp.path().join("libfoo.so.1.2");
        fs::write(&so_ver, make_elf(1, 3)).unwrap();
        assert_eq!(sniff_executable_format(&so_ver), ExecutableFormat::Other);

        let script = tmp.path().join("run.sh");
        fs::write(&script, "#!/bin/sh\necho ok\n").unwrap();
        assert_eq!(sniff_executable_format(&script), ExecutableFormat::ShebangScript);

        let txt = tmp.path().join("notes.txt");
        fs::write(&txt, "hello world").unwrap();
        assert_eq!(sniff_executable_format(&txt), ExecutableFormat::Other);
    }

    #[test]
    fn list_directory_tracks_executable_bit_and_set_executable_toggles_it() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("app");
        fs::write(&bin, b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x02\0\x3e\0").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o644)).unwrap();

        let entries = list_directory(tmp.path(), false, "").unwrap();
        assert_eq!(entries.len(), 1);
        assert!(!entries[0].is_executable);

        set_executable(&bin, true).unwrap();
        assert_eq!(fs::metadata(&bin).unwrap().mode() & 0o111, 0o111);
        let entries = list_directory(tmp.path(), false, "").unwrap();
        assert!(entries[0].is_executable);

        set_executable(&bin, false).unwrap();
        assert_eq!(fs::metadata(&bin).unwrap().mode() & 0o111, 0);

        let cmd = program_command(&bin);
        assert_eq!(cmd.get_program(), bin.as_os_str());
        assert_eq!(cmd.get_current_dir(), Some(tmp.path()));

        let tcmd = terminal_command_for_program(&bin, "Press Enter");
        let args: Vec<_> = tcmd.get_args().collect();
        assert_eq!(args[0], "--working-directory");
        assert_eq!(args[1], tmp.path().as_os_str());
        assert_eq!(args[2], "-e");
        assert_eq!(args[3], "/bin/sh");
        assert!(args.contains(&bin.as_os_str()));
        assert!(args.contains(&std::ffi::OsStr::new("Press Enter")));
    }

    #[test]
    fn compresses_and_extracts_tar_gz_and_zip_safely() {
        assert!(is_archive_path(Path::new("/tmp/foo.tar.gz")));
        assert!(is_archive_path(Path::new("/tmp/FOO.ZIP")));
        assert!(!is_archive_path(Path::new("/tmp/readme.txt")));
        assert_eq!(archive_stem(Path::new("/tmp/project.tar.gz")), "project");
        assert_eq!(archive_stem(Path::new("/tmp/photos.zip")), "photos");

        let tmp = tempfile::tempdir().unwrap();
        let src_dir = tmp.path().join("bundle");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("hello.txt"), "Привіт AstraOS\n").unwrap();
        let second = tmp.path().join("notes.md");
        fs::write(&second, "# Release notes\n").unwrap();

        // Single directory -> .tar.gz -> extract -> collision-safe rename on second extract
        let tgz = compress_paths_to_archive(
            std::slice::from_ref(&src_dir),
            tmp.path(),
            ArchiveFormat::TarGz,
        )
        .expect("tar.gz compression");
        assert!(tgz.exists());
        assert_eq!(tgz.file_name().unwrap(), "bundle.tar.gz");

        let extract_dir = tmp.path().join("out");
        fs::create_dir_all(&extract_dir).unwrap();
        let first_out = extract_archive_to_dir(&tgz, &extract_dir).expect("extract 1");
        assert_eq!(first_out.file_name().unwrap(), "bundle");
        assert_eq!(
            fs::read_to_string(first_out.join("hello.txt")).unwrap(),
            "Привіт AstraOS\n"
        );
        let second_out = extract_archive_to_dir(&tgz, &extract_dir).expect("extract 2");
        assert_ne!(second_out, first_out);
        assert!(second_out.join("hello.txt").exists());

        // Multi-file -> .zip -> extract into stem folder
        let zip = compress_paths_to_archive(&[src_dir, second], tmp.path(), ArchiveFormat::Zip)
            .expect("zip compression");
        assert!(zip.exists());
        assert!(zip.file_name().unwrap().to_string_lossy().ends_with(".zip"));

        let zip_out = extract_archive_to_dir(&zip, &extract_dir).expect("zip extract");
        assert!(zip_out.join("bundle/hello.txt").exists());
        assert_eq!(
            fs::read_to_string(zip_out.join("notes.md")).unwrap(),
            "# Release notes\n"
        );
    }
}
