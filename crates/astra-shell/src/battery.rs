use std::{fs, path::Path};

use astra_i18n::Messages;
use astra_ui::UiIcon;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChargeState {
    Charging,
    Discharging,
    Full,
    Idle,
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Battery {
    pub percent: u8,
    pub state: ChargeState,
    pub ac_online: bool,
}

impl Battery {
    pub fn icon(self, show_percentage: bool) -> UiIcon {
        let charging = self.state == ChargeState::Charging;
        if show_percentage || charging {
            UiIcon::Battery(self.percent, charging)
        } else {
            UiIcon::BatteryWithLevel(self.percent, false)
        }
    }

    pub fn on_ac_power(self) -> bool {
        self.ac_online
            || matches!(
                self.state,
                ChargeState::Charging | ChargeState::Full | ChargeState::Idle
            )
    }

    pub fn power_source_label(self, messages: &Messages) -> String {
        messages.get(if self.on_ac_power() {
            "shell-battery-power-source-adapter"
        } else {
            "shell-battery-power-source-battery"
        })
    }

    pub fn status(self, messages: &Messages) -> String {
        messages.get(match self.state {
            ChargeState::Charging => "shell-battery-charging",
            ChargeState::Discharging => "shell-battery-discharging",
            ChargeState::Full => "shell-battery-full",
            ChargeState::Idle => "shell-battery-idle",
            ChargeState::Unknown => "shell-battery-unknown",
        })
    }
}

pub fn probe() -> Option<Battery> {
    read_battery(Path::new("/sys/class/power_supply"))
}

fn read_battery(supplies: &Path) -> Option<Battery> {
    let mut count = 0;
    let mut percent = 0u32;
    let mut state = ChargeState::Unknown;
    let mut ac_online = false;
    for entry in fs::read_dir(supplies).ok()?.flatten() {
        let path = entry.path();
        let attr = |key| {
            fs::read_to_string(path.join(key))
                .ok()
                .map(|s| s.trim().to_owned())
        };
        if attr("type").as_deref() == Some("Mains") {
            if attr("online").as_deref() == Some("1") {
                ac_online = true;
            }
            continue;
        }
        if attr("type").as_deref() != Some("Battery")
            || attr("present").as_deref() == Some("0")
            || attr("scope").as_deref() == Some("Device")
        {
            continue;
        }
        let Some(capacity) = attr("capacity")
            .and_then(|s| s.parse::<u8>().ok())
            .filter(|&v| v <= 100)
        else {
            continue;
        };
        percent += u32::from(capacity);
        count += 1;
        // If several packs are installed, prefer a state that indicates current flow.
        state = match (state, attr("status").as_deref()) {
            (ChargeState::Charging, _) | (_, Some("Charging")) => ChargeState::Charging,
            (ChargeState::Discharging, _) | (_, Some("Discharging")) => ChargeState::Discharging,
            (_, Some("Not charging")) | (ChargeState::Idle, _) => ChargeState::Idle,
            (_, Some("Full")) => ChargeState::Full,
            (previous, _) => previous,
        };
    }
    Some(Battery {
        percent: (percent + count / 2).checked_div(count)? as u8,
        state,
        ac_online,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_absent_and_peripheral_batteries() {
        let root = std::env::temp_dir().join(format!("astra-power-test-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let add = |name: &str, scope: &str, present: &str| {
            let path = root.join(name);
            std::fs::create_dir_all(&path).unwrap();
            for (key, value) in [
                ("type", "Battery"),
                ("scope", scope),
                ("present", present),
                ("capacity", "67"),
                ("status", "Charging"),
            ] {
                std::fs::write(path.join(key), value).unwrap();
            }
        };
        add("Mouse", "Device", "1");
        add("Absent", "System", "0");
        assert_eq!(read_battery(&root), None);
        add("BAT1", "System", "1");
        assert_eq!(
            read_battery(&root),
            Some(Battery {
                percent: 67,
                state: ChargeState::Charging,
                ac_online: false,
            })
        );
        std::fs::remove_dir_all(root).unwrap();
    }
}
