use std::{ffi::OsStr, fs, mem::MaybeUninit, os::unix::ffi::OsStrExt, path::Path};

use rustix::{fd::AsFd, fs::inotify, io};

pub(super) fn is_full(files: &Path) -> bool {
    fs::read_dir(files)
        .ok()
        .is_some_and(|mut entries| entries.any(|entry| entry.is_ok()))
}

pub(super) fn watch(files: &Path, mut notify: impl FnMut(bool) -> bool) -> io::Result<()> {
    let root = files.parent().expect("trash files directory");
    let fd = inotify::init(inotify::CreateFlags::CLOEXEC)?;
    let mut buffer = [MaybeUninit::uninit(); 4096];
    let mut watches = [
        watch_path(&fd, files, None),
        watch_path(&fd, root, files.file_name()),
        root.parent()
            .and_then(|parent| watch_path(&fd, parent, root.file_name())),
    ];
    let full = is_full(files);
    if !notify(full) {
        return Ok(());
    }
    let mut previous = Some(full);
    if watches.iter().all(Option::is_none) {
        return Ok(());
    }

    let mut reader = inotify::Reader::new(&fd, &mut buffer);
    loop {
        let mut matched = false;
        let mut rearm = false;
        loop {
            let event = match reader.next() {
                Ok(event) => event,
                Err(io::Errno::INTR) => continue,
                Err(error) => return Err(error),
            };
            let flags = event.events();
            if flags.intersects(
                inotify::ReadFlags::QUEUE_OVERFLOW
                    | inotify::ReadFlags::DELETE_SELF
                    | inotify::ReadFlags::MOVE_SELF
                    | inotify::ReadFlags::IGNORED,
            ) {
                matched = true;
                rearm = true;
            } else if watches.iter().flatten().any(|&(wd, name)| {
                wd == event.wd()
                    && name.is_none_or(|name| {
                        event
                            .file_name()
                            .is_none_or(|file| file.to_bytes() == name.as_bytes())
                    })
            }) {
                matched = true;
                if watches[0].is_none() || watches[1].is_none() {
                    rearm = true;
                }
            }
            if !reader.is_buffer_empty() {
                continue;
            }
            if matched {
                break;
            }
        }
        if rearm {
            watches = [
                watch_path(&fd, files, None),
                watch_path(&fd, root, files.file_name()),
                root.parent()
                    .and_then(|parent| watch_path(&fd, parent, root.file_name())),
            ];
        }
        let full = is_full(files);
        if previous != Some(full) {
            if !notify(full) {
                return Ok(());
            }
            previous = Some(full);
        }
    }
}

fn watch_path<'a>(
    fd: impl AsFd,
    path: &'a Path,
    mut name: Option<&'a OsStr>,
) -> Option<(i32, Option<&'a OsStr>)> {
    let flags = inotify::WatchFlags::ONLYDIR
        | inotify::WatchFlags::CREATE
        | inotify::WatchFlags::DELETE
        | inotify::WatchFlags::MOVED_FROM
        | inotify::WatchFlags::MOVED_TO
        | inotify::WatchFlags::DELETE_SELF
        | inotify::WatchFlags::MOVE_SELF;
    for ancestor in path.ancestors() {
        if let Ok(wd) = inotify::add_watch(&fd, ancestor, flags) {
            return Some((wd, name));
        }
        name = ancestor.file_name();
    }
    None
}
