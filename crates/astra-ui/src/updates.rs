use std::{
    collections::HashMap,
    fs,
    io::ErrorKind,
    os::unix::fs::symlink,
    path::{Path, PathBuf},
    process::Command,
    time::{SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PackageUpdate {
    pub name: String,
    pub old_version: String,
    pub new_version: String,
    pub repo: String,
    pub is_astra: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateCheckResult {
    pub checked_at_epoch: u64,
    pub astra_updates: Vec<PackageUpdate>,
    pub arch_updates: Vec<PackageUpdate>,
    pub requires_reboot: bool,
    pub error: Option<String>,
}

impl UpdateCheckResult {
    pub fn total_count(&self) -> usize {
        self.astra_updates.len() + self.arch_updates.len()
    }

    pub fn signature(&self) -> String {
        update_signature(&self.astra_updates, &self.arch_updates)
    }
}

pub fn update_signature(astra_updates: &[PackageUpdate], arch_updates: &[PackageUpdate]) -> String {
    let mut items: Vec<String> = astra_updates
        .iter()
        .chain(arch_updates.iter())
        .map(|u| format!("{}:{}", u.name, u.new_version))
        .collect();
    items.sort();
    items.join("\n")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct UpdatesConfig {
    pub auto_check: bool,
    pub interval_hours: u32,
}

impl Default for UpdatesConfig {
    fn default() -> Self {
        Self {
            auto_check: true,
            interval_hours: 6,
        }
    }
}

impl UpdatesConfig {
    pub fn user_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|p| PathBuf::from(p).is_absolute())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("astraos/updates.toml"))
    }

    pub fn load() -> Self {
        Self::user_path()
            .and_then(|path| Self::load_from(&path))
            .unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Option<Self> {
        let raw = fs::read_to_string(path).ok()?;
        let table: toml::Table = toml::from_str(&raw).ok()?;
        let mut cfg = Self::default();
        if let Some(v) = table.get("auto_check").and_then(toml::Value::as_bool) {
            cfg.auto_check = v;
        }
        if let Some(v) = table.get("interval_hours").and_then(toml::Value::as_integer) {
            cfg.interval_hours = v.clamp(1, 168) as u32;
        }
        Some(cfg)
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::user_path().ok_or_else(|| {
            std::io::Error::new(ErrorKind::NotFound, "HOME/XDG_CONFIG_HOME unset")
        })?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = format!(
            "auto_check = {}\ninterval_hours = {}\n",
            self.auto_check,
            self.interval_hours.clamp(1, 168),
        );
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, content)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateCache {
    pub result: UpdateCheckResult,
    pub last_notified_signature: String,
}

impl UpdateCache {
    pub fn cache_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CACHE_HOME")
            .filter(|p| PathBuf::from(p).is_absolute())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))?;
        Some(base.join("astraos/updates.toml"))
    }

    pub fn load() -> Self {
        Self::cache_path()
            .and_then(|path| Self::load_from(&path))
            .unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Option<Self> {
        let raw = fs::read_to_string(path).ok()?;
        let table: toml::Table = toml::from_str(&raw).ok()?;
        let mut cache = Self::default();
        if let Some(v) = table
            .get("checked_at_epoch")
            .and_then(toml::Value::as_integer)
        {
            cache.result.checked_at_epoch = v.max(0) as u64;
        }
        if let Some(v) = table.get("requires_reboot").and_then(toml::Value::as_bool) {
            cache.result.requires_reboot = v;
        }
        if let Some(v) = table.get("error").and_then(toml::Value::as_str)
            && !v.is_empty()
        {
            cache.result.error = Some(v.to_owned());
        }
        if let Some(v) = table
            .get("last_notified_signature")
            .and_then(toml::Value::as_str)
        {
            cache.last_notified_signature = v.to_owned();
        }
        cache.result.astra_updates = parse_update_array(table.get("astra_updates"), true);
        cache.result.arch_updates = parse_update_array(table.get("arch_updates"), false);
        Some(cache)
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = Self::cache_path().ok_or_else(|| {
            std::io::Error::new(ErrorKind::NotFound, "HOME/XDG_CACHE_HOME unset")
        })?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut content = format!(
            "checked_at_epoch = {}\nrequires_reboot = {}\nlast_notified_signature = \"{}\"\n",
            self.result.checked_at_epoch,
            self.result.requires_reboot,
            escape_toml_str(&self.last_notified_signature),
        );
        if let Some(err) = &self.result.error {
            content.push_str(&format!("error = \"{}\"\n", escape_toml_str(err)));
        }
        append_update_array(&mut content, "astra_updates", &self.result.astra_updates);
        append_update_array(&mut content, "arch_updates", &self.result.arch_updates);
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, content)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }

    pub fn is_stale(&self, now_epoch: u64, interval_hours: u32) -> bool {
        if self.result.checked_at_epoch == 0 {
            return true;
        }
        let interval_secs = u64::from(interval_hours.max(1)) * 3600;
        now_epoch.saturating_sub(self.result.checked_at_epoch) >= interval_secs
    }
}

fn escape_toml_str(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

fn append_update_array(out: &mut String, key: &str, items: &[PackageUpdate]) {
    for item in items {
        out.push_str(&format!(
            "\n[[{key}]]\nname = \"{}\"\nold_version = \"{}\"\nnew_version = \"{}\"\nrepo = \"{}\"\nis_astra = {}\n",
            escape_toml_str(&item.name),
            escape_toml_str(&item.old_version),
            escape_toml_str(&item.new_version),
            escape_toml_str(&item.repo),
            item.is_astra,
        ));
    }
}

fn parse_update_array(val: Option<&toml::Value>, default_is_astra: bool) -> Vec<PackageUpdate> {
    let Some(arr) = val.and_then(toml::Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(tbl) = item.as_table() else {
            continue;
        };
        let Some(name) = tbl.get("name").and_then(toml::Value::as_str) else {
            continue;
        };
        let old_version = tbl
            .get("old_version")
            .and_then(toml::Value::as_str)
            .unwrap_or_default();
        let new_version = tbl
            .get("new_version")
            .and_then(toml::Value::as_str)
            .unwrap_or_default();
        let repo = tbl
            .get("repo")
            .and_then(toml::Value::as_str)
            .unwrap_or(if default_is_astra { "astraos" } else { "arch" });
        let is_astra = tbl
            .get("is_astra")
            .and_then(toml::Value::as_bool)
            .unwrap_or(default_is_astra);
        out.push(PackageUpdate {
            name: name.to_owned(),
            old_version: old_version.to_owned(),
            new_version: new_version.to_owned(),
            repo: repo.to_owned(),
            is_astra,
        });
    }
    out
}

pub fn now_epoch_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

pub fn parse_checkupdates_lines(stdout: &str) -> Vec<(String, String, String)> {
    let mut updates = Vec::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.ends_with("[ignored]") {
            continue;
        }
        let parts: Vec<&str> = trimmed.split_whitespace().collect();
        if parts.len() >= 4 && parts[2] == "->" {
            updates.push((
                parts[0].to_owned(),
                parts[1].to_owned(),
                parts[3].to_owned(),
            ));
        }
    }
    updates
}

pub fn parse_repo_map(pacman_sl_stdout: &str) -> HashMap<String, String> {
    let mut repos: HashMap<String, String> = HashMap::new();
    for line in pacman_sl_stdout.lines() {
        let mut parts = line.split_whitespace();
        let (Some(repo), Some(pkg)) = (parts.next(), parts.next()) else {
            continue;
        };
        match repos.get(pkg) {
            Some(existing) if existing == "astraos" => {}
            _ => {
                repos.insert(pkg.to_owned(), repo.to_owned());
            }
        }
    }
    repos
}

pub fn is_reboot_package(name: &str) -> bool {
    matches!(
        name,
        "linux" | "linux-lts" | "linux-zen" | "systemd" | "mesa" | "wayland" | "astra-compositor"
    )
}

pub fn classify_updates(
    raw: Vec<(String, String, String)>,
    repos: &HashMap<String, String>,
) -> (Vec<PackageUpdate>, Vec<PackageUpdate>, bool) {
    let mut astra_updates = Vec::new();
    let mut arch_updates = Vec::new();
    let mut requires_reboot = false;

    for (name, old_version, new_version) in raw {
        if is_reboot_package(&name) {
            requires_reboot = true;
        }
        let repo = repos
            .get(&name)
            .cloned()
            .unwrap_or_else(|| "arch".to_owned());
        let is_astra = repo == "astraos";
        let entry = PackageUpdate {
            name,
            old_version,
            new_version,
            repo,
            is_astra,
        };
        if is_astra {
            astra_updates.push(entry);
        } else {
            arch_updates.push(entry);
        }
    }
    astra_updates.sort_by(|a, b| a.name.cmp(&b.name));
    arch_updates.sort_by(|a, b| a.name.cmp(&b.name));
    (astra_updates, arch_updates, requires_reboot)
}

fn check_with_temp_db() -> Result<Vec<(String, String, String)>, String> {
    let local_db = Path::new("/var/lib/pacman/local");
    if local_db.is_dir()
        && let Ok(tmp) = tempfile::tempdir()
        && symlink(local_db, tmp.path().join("local")).is_ok()
    {
        let dbpath = tmp.path();
        if let Ok(sync) = Command::new("fakeroot")
            .args([
                "--",
                "pacman",
                "-Sy",
                "--dbpath",
                &dbpath.to_string_lossy(),
                "--logfile",
                "/dev/null",
                "--nocolor",
            ])
            .output()
            && sync.status.success()
            && let Ok(qu) = Command::new("pacman")
                .args(["-Qu", "--dbpath", &dbpath.to_string_lossy(), "--nocolor"])
                .output()
        {
            let stdout = String::from_utf8_lossy(&qu.stdout);
            if qu.status.success() {
                return Ok(parse_checkupdates_lines(&stdout));
            }
            if qu.status.code() == Some(1) && stdout.trim().is_empty() {
                return Ok(Vec::new());
            }
        }
    }

    // Read-only fallback against existing local sync db (never runs pacman -Sy on /var/lib/pacman).
    let qu = Command::new("pacman")
        .args(["-Qu", "--nocolor"])
        .output()
        .map_err(|e| format!("pacman -Qu unavailable: {e}"))?;
    let stdout = String::from_utf8_lossy(&qu.stdout);
    if qu.status.success() {
        Ok(parse_checkupdates_lines(&stdout))
    } else if qu.status.code() == Some(1) && stdout.trim().is_empty() {
        Ok(Vec::new())
    } else {
        let stderr = String::from_utf8_lossy(&qu.stderr).trim().to_owned();
        Err(if stderr.is_empty() {
            format!("pacman -Qu failed ({})", qu.status)
        } else {
            stderr
        })
    }
}

/// Safely queries pending updates using `checkupdates` (or an isolated temp DB / read-only `pacman -Qu`),
/// never modifying `/var/lib/pacman`.
pub fn check_system_updates() -> UpdateCheckResult {
    let checked_at_epoch = now_epoch_secs();
    let raw_result = match Command::new("checkupdates").arg("--nocolor").output() {
        Ok(out) => match out.status.code() {
            Some(0) => Ok(parse_checkupdates_lines(&String::from_utf8_lossy(
                &out.stdout,
            ))),
            Some(2) => Ok(Vec::new()),
            _ => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_owned();
                Err(if err.is_empty() {
                    format!("checkupdates failed ({})", out.status)
                } else {
                    err
                })
            }
        },
        Err(err) if err.kind() == ErrorKind::NotFound => check_with_temp_db(),
        Err(err) => Err(format!("checkupdates failed: {err}")),
    };

    match raw_result {
        Ok(raw) => {
            if raw.is_empty() {
                return UpdateCheckResult {
                    checked_at_epoch,
                    astra_updates: Vec::new(),
                    arch_updates: Vec::new(),
                    requires_reboot: false,
                    error: None,
                };
            }
            let repos = Command::new("pacman")
                .args(["-Sl", "--nocolor"])
                .output()
                .ok()
                .filter(|out| out.status.success())
                .map(|out| parse_repo_map(&String::from_utf8_lossy(&out.stdout)))
                .unwrap_or_default();
            let (astra_updates, arch_updates, requires_reboot) = classify_updates(raw, &repos);
            UpdateCheckResult {
                checked_at_epoch,
                astra_updates,
                arch_updates,
                requires_reboot,
                error: None,
            }
        }
        Err(err) => UpdateCheckResult {
            checked_at_epoch,
            astra_updates: Vec::new(),
            arch_updates: Vec::new(),
            requires_reboot: false,
            error: Some(err),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_checkupdates_and_classifies_astra_vs_arch_and_reboot() {
        let raw = parse_checkupdates_lines(
            "astra-shell 0.6.0-1 -> 0.6.1-1\nlinux 6.18.1-1 -> 6.18.2-1\nzsh 5.9-1 -> 5.9-2\nheld 1.0-1 -> 1.1-1 [ignored]\n",
        );
        assert_eq!(raw.len(), 3);

        let repos = parse_repo_map(
            "astraos astra-shell 0.6.1-1 [installed: 0.6.0-1]\ncore linux 6.18.2-1 [installed]\nextra zsh 5.9-2\n",
        );
        let (astra, arch, reboot) = classify_updates(raw, &repos);
        assert!(reboot);
        assert_eq!(astra.len(), 1);
        assert_eq!(astra[0].name, "astra-shell");
        assert!(astra[0].is_astra);
        assert_eq!(arch.len(), 2);
        assert_eq!(arch[0].repo, "core");
        assert_eq!(arch[1].repo, "extra");
        assert!(!arch[0].is_astra);
    }

    #[test]
    fn round_trips_updates_config_cache_and_signature_dedup() {
        let dir = tempfile::tempdir().unwrap();
        let cfg_path = dir.path().join("updates-cfg.toml");
        let cfg = UpdatesConfig {
            auto_check: false,
            interval_hours: 12,
        };
        cfg.save_to(&cfg_path).unwrap();
        assert_eq!(UpdatesConfig::load_from(&cfg_path), Some(cfg));

        let cache_path = dir.path().join("updates-cache.toml");
        let astra = PackageUpdate {
            name: "astra-settings".into(),
            old_version: "0.6.0-1".into(),
            new_version: "0.6.1-1".into(),
            repo: "astraos".into(),
            is_astra: true,
        };
        let arch = PackageUpdate {
            name: "mesa".into(),
            old_version: "25.0.0-1".into(),
            new_version: "25.0.1-1".into(),
            repo: "extra".into(),
            is_astra: false,
        };
        let result = UpdateCheckResult {
            checked_at_epoch: 1_700_000_000,
            astra_updates: vec![astra.clone()],
            arch_updates: vec![arch.clone()],
            requires_reboot: true,
            error: None,
        };
        let sig = result.signature();
        let cache = UpdateCache {
            result: result.clone(),
            last_notified_signature: sig.clone(),
        };
        cache.save_to(&cache_path).unwrap();
        let loaded = UpdateCache::load_from(&cache_path).unwrap();
        assert_eq!(loaded, cache);
        assert!(!loaded.is_stale(1_700_000_100, 6));
        assert!(loaded.is_stale(1_700_030_000, 6));

        // Signature stays order-invariant
        assert_eq!(update_signature(&[astra], &[arch]), sig);
    }
}
