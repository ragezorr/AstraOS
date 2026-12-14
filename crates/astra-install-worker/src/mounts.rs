use std::fs;
use std::io::ErrorKind;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

static MOUNT_DIR_SEQ: AtomicU64 = AtomicU64::new(0);

/// RAII guard that creates a unique private install root and unmounts all mounts in reverse order.
pub struct MountGuard {
    root: PathBuf,
    mounts: Vec<PathBuf>,
    cleaned: bool,
}

impl MountGuard {
    pub fn new() -> Result<Self, String> {
        let pid = std::process::id();
        let mut root = None;
        for _ in 0..64 {
            let seq = MOUNT_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = PathBuf::from(format!("/run/astra-install.{pid}.{seq}"));
            match fs::create_dir(&candidate) {
                Ok(()) => {
                    root = Some(candidate);
                    break;
                }
                Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(format!("failed to create {}: {err}", candidate.display()));
                }
            }
        }
        let root = root.ok_or_else(|| "failed to allocate unique install mount root".to_owned())?;
        fs::set_permissions(&root, fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("failed to set permissions on {}: {e}", root.display()))?;
        Ok(Self {
            root,
            mounts: Vec::new(),
            cleaned: false,
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn mount(
        &mut self,
        source: &str,
        target: &Path,
        fstype: Option<&str>,
        bind: bool,
    ) -> Result<(), String> {
        let mut options = Vec::new();
        if bind {
            options.push("--bind");
        } else if let Some(fs_name) = fstype {
            options.extend(["-t", fs_name]);
        }
        self.mount_with_options(source, target, &options)?;
        if bind {
            let output = Command::new("mount")
                .args(["--make-rslave"])
                .arg(target)
                .output()
                .map_err(|e| format!("failed to mark {} rslave: {e}", target.display()))?;
            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr);
                return Err(format!(
                    "mount --make-rslave {} failed: {}",
                    target.display(),
                    stderr.trim()
                ));
            }
        }
        Ok(())
    }

    pub fn mount_read_only(
        &mut self,
        source: &str,
        target: &Path,
        fstype: &str,
    ) -> Result<(), String> {
        self.mount_with_options(source, target, &["-t", fstype, "-o", "ro"])
    }

    fn mount_with_options(
        &mut self,
        source: &str,
        target: &Path,
        options: &[&str],
    ) -> Result<(), String> {
        fs::create_dir_all(target)
            .map_err(|e| format!("failed to create mountpoint {}: {e}", target.display()))?;
        let mut cmd = Command::new("mount");
        cmd.args(options).arg(source).arg(target);

        let output = cmd
            .output()
            .map_err(|e| format!("failed to invoke mount for {}: {e}", target.display()))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "mount {} -> {} failed: {}",
                source,
                target.display(),
                stderr.trim()
            ));
        }
        self.mounts.push(target.to_path_buf());
        Ok(())
    }

    pub fn unmount_all(&mut self) -> Result<(), String> {
        if self.cleaned {
            return Ok(());
        }
        let mut first_err: Option<String> = None;
        let mut remaining = Vec::new();
        while let Some(path) = self.mounts.pop() {
            if let Err(err) = unmount_with_retry(&path) {
                remaining.push(path);
                if first_err.is_none() {
                    first_err = Some(err);
                }
            }
        }
        remaining.reverse();
        self.mounts = remaining;
        if first_err.is_none()
            && self.root.exists()
            && let Err(err) = fs::remove_dir(&self.root)
        {
            first_err = Some(format!(
                "failed to remove mount directory {}: {err}",
                self.root.display()
            ));
        }
        self.cleaned = first_err.is_none();
        match first_err {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }
}

impl Drop for MountGuard {
    fn drop(&mut self) {
        if !self.cleaned && self.unmount_all().is_err() {
            for path in self.mounts.drain(..).rev() {
                let _ = Command::new("umount").args(["-l"]).arg(&path).output();
            }
            let _ = fs::remove_dir(&self.root);
        }
    }
}

fn unmount_with_retry(target: &Path) -> Result<(), String> {
    let mut last_err = String::new();
    for attempt in 0..5 {
        let output = Command::new("umount").arg(target).output();
        match output {
            Ok(out) if out.status.success() => return Ok(()),
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                if stderr.contains("not mounted") {
                    return Ok(());
                }
                last_err = stderr;
            }
            Err(err) => last_err = err.to_string(),
        }
        if attempt < 4 {
            thread::sleep(Duration::from_millis(200));
        }
    }
    Err(format!(
        "failed to unmount {}: {last_err}",
        target.display()
    ))
}
