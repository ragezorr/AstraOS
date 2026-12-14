use std::{ffi::OsStr, mem::MaybeUninit, os::unix::ffi::OsStrExt, path::Path};

use astra_ui::DockConfig;
use rustix::{fd::AsFd, fs::inotify, io};

use super::pins::{self, DockPin};

pub(super) fn watch(mut notify: impl FnMut(DockConfig, Vec<DockPin>) -> bool) -> io::Result<()> {
    let Some(user_path) = DockConfig::user_path() else {
        return Ok(());
    };
    let Some(pins_path) = pins::path() else {
        return Ok(());
    };
    let sys_path = Path::new("/etc/astraos/dock.toml");
    let fd = inotify::init(inotify::CreateFlags::CLOEXEC)?;
    let mut buffer = [MaybeUninit::uninit(); 4096];
    let mut watches = [
        watch_parent(&fd, &user_path),
        watch_parent(&fd, sys_path),
        watch_parent(&fd, &pins_path),
    ];
    let initial = (DockConfig::current(), pins::current());
    if !notify(initial.0, initial.1.clone()) {
        return Ok(());
    }
    let mut previous = Some(initial);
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
                if watches.iter().any(Option::is_none) {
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
                watch_parent(&fd, &user_path),
                watch_parent(&fd, sys_path),
                watch_parent(&fd, &pins_path),
            ];
        }
        let current = (DockConfig::current(), pins::current());
        if previous.as_ref() != Some(&current) {
            if !notify(current.0, current.1.clone()) {
                return Ok(());
            }
            previous = Some(current);
        }
    }
}

fn watch_parent(fd: impl AsFd, path: &Path) -> Option<(i32, Option<&OsStr>)> {
    let flags = inotify::WatchFlags::ONLYDIR
        | inotify::WatchFlags::CLOSE_WRITE
        | inotify::WatchFlags::CREATE
        | inotify::WatchFlags::DELETE
        | inotify::WatchFlags::MOVED_TO
        | inotify::WatchFlags::MOVED_FROM
        | inotify::WatchFlags::DELETE_SELF
        | inotify::WatchFlags::MOVE_SELF;
    let mut name = path.file_name();
    for ancestor in path.parent()?.ancestors() {
        if let Ok(wd) = inotify::add_watch(&fd, ancestor, flags) {
            return Some((wd, name));
        }
        name = ancestor.file_name();
    }
    None
}
