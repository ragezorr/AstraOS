use std::{
    fs, io,
    path::{Path, PathBuf},
};

pub const XKB_TOGGLE_OPTIONS: &[&str] = &[
    "grp:alt_shift_toggle",
    "grp:win_space_toggle",
    "grp:ctrl_shift_toggle",
    "grp:caps_toggle",
];

#[must_use]
pub fn sanitize_xkb_toggle(raw: &str) -> &'static str {
    let trimmed = raw.trim();
    XKB_TOGGLE_OPTIONS
        .iter()
        .copied()
        .find(|opt| *opt == trimmed)
        .unwrap_or("grp:alt_shift_toggle")
}

#[derive(Clone, Debug, PartialEq)]
pub struct InputConfig {
    pub tap_to_click: bool,
    pub natural_scroll: bool,
    pub disable_while_typing: bool,
    pub pointer_speed: f32,
    pub xkb_toggle: String,
}

impl Default for InputConfig {
    fn default() -> Self {
        Self {
            tap_to_click: true,
            natural_scroll: true,
            disable_while_typing: true,
            pointer_speed: 0.0,
            xkb_toggle: "grp:alt_shift_toggle".to_owned(),
        }
    }
}

impl InputConfig {
    #[must_use]
    pub fn user_path() -> Option<PathBuf> {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|val| !val.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
        Some(base.join("astraos").join("input.toml"))
    }

    #[must_use]
    pub fn current() -> Self {
        Self::user_path()
            .map(|p| Self::load_from(&p))
            .unwrap_or_default()
    }

    #[must_use]
    pub fn load_from(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        Self::from_toml_str(&raw)
    }

    #[must_use]
    pub fn from_toml_str(raw: &str) -> Self {
        let mut cfg = Self::default();
        let Ok(table) = toml::from_str::<toml::Table>(raw) else {
            return cfg;
        };
        if let Some(v) = table.get("tap_to_click").and_then(toml::Value::as_bool) {
            cfg.tap_to_click = v;
        }
        if let Some(v) = table.get("natural_scroll").and_then(toml::Value::as_bool) {
            cfg.natural_scroll = v;
        }
        if let Some(v) = table
            .get("disable_while_typing")
            .and_then(toml::Value::as_bool)
        {
            cfg.disable_while_typing = v;
        }
        if let Some(v) = table.get("pointer_speed") {
            let speed = match v {
                toml::Value::Float(f) => *f as f32,
                toml::Value::Integer(i) => *i as f32,
                _ => cfg.pointer_speed,
            };
            cfg.pointer_speed = clamp_pointer_speed(speed);
        }
        if let Some(v) = table.get("xkb_toggle").and_then(toml::Value::as_str) {
            cfg.xkb_toggle = sanitize_xkb_toggle(v).to_owned();
        }
        cfg
    }

    #[must_use]
    pub fn sanitized(&self) -> Self {
        Self {
            tap_to_click: self.tap_to_click,
            natural_scroll: self.natural_scroll,
            disable_while_typing: self.disable_while_typing,
            pointer_speed: clamp_pointer_speed(self.pointer_speed),
            xkb_toggle: sanitize_xkb_toggle(&self.xkb_toggle).to_owned(),
        }
    }

    #[must_use]
    pub fn to_toml_string(&self) -> String {
        let cfg = self.sanitized();
        format!(
            "tap_to_click = {}\nnatural_scroll = {}\ndisable_while_typing = {}\npointer_speed = {:.2}\nxkb_toggle = \"{}\"\n",
            cfg.tap_to_click,
            cfg.natural_scroll,
            cfg.disable_while_typing,
            cfg.pointer_speed,
            cfg.xkb_toggle,
        )
    }

    pub fn save_user(&self) -> io::Result<()> {
        let path = Self::user_path()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "HOME not set"))?;
        self.save_to(&path)
    }

    pub fn save_to(&self, path: &Path) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let tmp = path.with_extension("toml.tmp");
        fs::write(&tmp, self.to_toml_string())?;
        fs::rename(&tmp, path)
    }
}

fn clamp_pointer_speed(speed: f32) -> f32 {
    if speed.is_finite() {
        (speed.clamp(-1.0, 1.0) * 100.0).round() / 100.0
    } else {
        0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_clamps_input_config() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("astraos/input.toml");
        let cfg = InputConfig {
            tap_to_click: false,
            natural_scroll: false,
            disable_while_typing: true,
            pointer_speed: 2.5,
            xkb_toggle: "grp:win_space_toggle".to_owned(),
        };
        cfg.save_to(&path).expect("save input.toml");
        let loaded = InputConfig::load_from(&path);
        assert!(!loaded.tap_to_click);
        assert!(!loaded.natural_scroll);
        assert!(loaded.disable_while_typing);
        assert_eq!(loaded.pointer_speed, 1.0);
        assert_eq!(loaded.xkb_toggle, "grp:win_space_toggle");
    }

    #[test]
    fn invalid_values_fall_back_to_safe_defaults() {
        let parsed = InputConfig::from_toml_str(
            "pointer_speed = nan\nxkb_toggle = \"grp:bogus\"\ntap_to_click = false\n",
        );
        assert!(!parsed.tap_to_click);
        assert_eq!(parsed.pointer_speed, 0.0);
        assert_eq!(parsed.xkb_toggle, "grp:alt_shift_toggle");
    }
}
