use std::{
    fs,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LidCloseAction {
    #[default]
    Suspend,
    Lock,
    Nothing,
}

impl LidCloseAction {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Suspend => "suspend",
            Self::Lock => "lock",
            Self::Nothing => "nothing",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "suspend" | "sleep" => Some(Self::Suspend),
            "lock" => Some(Self::Lock),
            "nothing" | "ignore" => Some(Self::Nothing),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PowerConfig {
    pub screen_off_secs: u32,
    pub auto_lock_secs: u32,
    pub suspend_secs: u32,
    pub lock_on_suspend: bool,
    pub lid_close_action: LidCloseAction,
}

impl Default for PowerConfig {
    fn default() -> Self {
        Self {
            screen_off_secs: 300,
            auto_lock_secs: 300,
            suspend_secs: 1800,
            lock_on_suspend: true,
            lid_close_action: LidCloseAction::Suspend,
        }
    }
}

impl PowerConfig {
    pub fn user_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|p| PathBuf::from(p).is_absolute())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("astraos/power.toml"))
    }

    pub fn current() -> Self {
        Self::user_path()
            .and_then(|path| Self::load_from(&path))
            .or_else(|| Self::load_from(Path::new("/etc/astraos/power.toml")))
            .unwrap_or_default()
    }

    pub fn load_from(path: &Path) -> Option<Self> {
        let raw = fs::read_to_string(path).ok()?;
        let table: toml::Table = toml::from_str(&raw).ok()?;
        let mut cfg = Self::default();
        if let Some(v) = table
            .get("screen_off_secs")
            .and_then(toml::Value::as_integer)
        {
            cfg.screen_off_secs = v.clamp(0, 86_400) as u32;
        }
        if let Some(v) = table.get("auto_lock_secs").and_then(toml::Value::as_integer) {
            cfg.auto_lock_secs = v.clamp(0, 86_400) as u32;
        }
        if let Some(v) = table.get("suspend_secs").and_then(toml::Value::as_integer) {
            cfg.suspend_secs = v.clamp(0, 86_400) as u32;
        }
        if let Some(v) = table.get("lock_on_suspend").and_then(toml::Value::as_bool) {
            cfg.lock_on_suspend = v;
        }
        if let Some(v) = table.get("lid_close_action").and_then(toml::Value::as_str)
            && let Some(action) = LidCloseAction::parse(v)
        {
            cfg.lid_close_action = action;
        }
        Some(cfg)
    }

    pub fn save_user(&self) -> std::io::Result<()> {
        let path = Self::user_path().ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::NotFound, "HOME/XDG_CONFIG_HOME unset")
        })?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let content = format!(
            "screen_off_secs = {}\nauto_lock_secs = {}\nsuspend_secs = {}\nlock_on_suspend = {}\nlid_close_action = \"{}\"\n",
            self.screen_off_secs.min(86_400),
            self.auto_lock_secs.min(86_400),
            self.suspend_secs.min(86_400),
            self.lock_on_suspend,
            self.lid_close_action.as_str(),
        );
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, content)?;
        fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_power_config_and_clamps_invalid_values() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("power.toml");
        let cfg = PowerConfig {
            screen_off_secs: 600,
            auto_lock_secs: 0,
            suspend_secs: 3600,
            lock_on_suspend: false,
            lid_close_action: LidCloseAction::Lock,
        };
        cfg.save_to(&path).unwrap();
        assert_eq!(PowerConfig::load_from(&path), Some(cfg));

        fs::write(
            &path,
            "screen_off_secs = -10\nauto_lock_secs = 999999\nlid_close_action = \"unknown\"\n",
        )
        .unwrap();
        let parsed = PowerConfig::load_from(&path).unwrap();
        assert_eq!(parsed.screen_off_secs, 0);
        assert_eq!(parsed.auto_lock_secs, 86_400);
        assert_eq!(parsed.lid_close_action, LidCloseAction::Suspend);
    }
}
