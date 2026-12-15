use astra_i18n::Messages;
use astra_ui::{Rect, UiIcon};

#[derive(Clone, Copy)]
pub enum Preview {
    Controls(bool),
    Windows,
    Menus,
    Panel,
    Dock,
    Launcher,
    Centers,
    StatusIcons,
    Symbols,
    AppIcons,
    Cursors,
    Password(&'static str),
    Installer(&'static str),
    Session {
        locked: bool,
        state: &'static str,
    },
    App {
        binary: &'static str,
        args: &'static [&'static str],
        crop: Option<Rect>,
    },
}

pub struct Entry {
    pub id: &'static str,
    label: &'static str,
    state: Option<&'static str>,
    pub preview: Preview,
}

impl Entry {
    const fn new(id: &'static str, label: &'static str, preview: Preview) -> Self {
        Self {
            id,
            label,
            state: None,
            preview,
        }
    }

    const fn state(mut self, label: &'static str) -> Self {
        self.state = Some(label);
        self
    }

    pub fn title(&self, messages: &Messages) -> String {
        let label = messages.get(self.label);
        if let Some(state) = self.state {
            format!("{label} · {}", messages.get(state))
        } else {
            label
        }
    }
}

pub struct Category {
    pub label: &'static str,
    pub icon: UiIcon,
    pub entries: &'static [Entry],
}

const fn app(binary: &'static str, args: &'static [&'static str]) -> Preview {
    Preview::App {
        binary,
        args,
        crop: None,
    }
}

const fn shell_popup(args: &'static [&'static str], crop: Rect) -> Preview {
    Preview::App {
        binary: "astra-shell",
        args,
        crop: Some(crop),
    }
}

const CENTER: Rect = Rect(884, 16, 396, 592);
const CENTER_EXPANDED: Rect = Rect(884, 16, 396, 768);
const DOCK_MENU: Rect = Rect(495, 505, 290, 234);

pub const CATEGORIES: &[Category] = &[
    Category {
        label: "catalog-controls",
        icon: UiIcon::Sliders,
        entries: &[
            Entry::new("controls", "catalog-controls", Preview::Controls(false)),
            Entry::new("windows", "catalog-windows", Preview::Windows),
            Entry::new(
                "confirm-dialog",
                "catalog-confirmation",
                Preview::Controls(true),
            ),
        ],
    },
    Category {
        label: "catalog-menus",
        icon: UiIcon::More,
        entries: &[
            Entry::new("menu-states", "catalog-menu-states", Preview::Menus),
            Entry::new(
                "system-menu",
                "shell-system-menu",
                shell_popup(&["--system-menu"], Rect(0, 14, 286, 350)),
            ),
            Entry::new(
                "wifi",
                "shell-wifi",
                shell_popup(&["--status-popup", "wifi", "1100"], Rect(920, 14, 360, 365)),
            ),
            Entry::new(
                "bluetooth",
                "shell-bluetooth",
                shell_popup(
                    &["--status-popup", "bluetooth", "1100"],
                    Rect(920, 14, 360, 270),
                ),
            ),
            Entry::new(
                "battery",
                "shell-battery",
                shell_popup(
                    &["--status-popup", "battery", "1100"],
                    Rect(920, 14, 360, 270),
                ),
            ),
            Entry::new(
                "sound",
                "shell-sound",
                shell_popup(
                    &["--status-popup", "sound", "1100"],
                    Rect(920, 14, 360, 415),
                ),
            ),
            Entry::new(
                "input",
                "shell-input-sources",
                shell_popup(
                    &["--status-popup", "input", "1100"],
                    Rect(920, 14, 360, 300),
                ),
            ),
            Entry::new(
                "files-menu",
                "files-title",
                app("astra-files", &["--open-context-menu"]),
            )
            .state("catalog-context-menu"),
            Entry::new(
                "trash-menu",
                "files-trash",
                app("astra-files", &["--trash", "--open-context-menu"]),
            )
            .state("catalog-context-menu"),
            Entry::new(
                "terminal-menu",
                "terminal-menu",
                app("astra-terminal", &["--open-menu"]),
            ),
            Entry::new(
                "dock-menu",
                "catalog-dock-menu",
                shell_popup(
                    &[
                        "--dock-menu",
                        "files",
                        "above",
                        "613",
                        "714",
                        "54",
                        "86",
                        "yes",
                    ],
                    DOCK_MENU,
                ),
            )
            .state("catalog-state-open"),
            Entry::new(
                "dock-menu-minimized",
                "catalog-dock-menu",
                shell_popup(
                    &[
                        "--dock-menu",
                        "files",
                        "above",
                        "613",
                        "714",
                        "54",
                        "86",
                        "minimized",
                    ],
                    DOCK_MENU,
                ),
            )
            .state("catalog-state-minimized"),
            Entry::new(
                "dock-menu-closed",
                "catalog-dock-menu",
                shell_popup(
                    &[
                        "--dock-menu",
                        "files",
                        "above",
                        "613",
                        "714",
                        "54",
                        "86",
                        "no",
                    ],
                    DOCK_MENU,
                ),
            )
            .state("catalog-state-closed"),
            Entry::new(
                "dock-trash-empty",
                "files-trash",
                shell_popup(
                    &[
                        "--dock-menu",
                        "@trash",
                        "above",
                        "613",
                        "714",
                        "54",
                        "86",
                        "empty",
                    ],
                    DOCK_MENU,
                ),
            )
            .state("catalog-state-empty"),
            Entry::new(
                "dock-trash-full",
                "files-trash",
                shell_popup(
                    &[
                        "--dock-menu",
                        "@trash",
                        "above",
                        "613",
                        "714",
                        "54",
                        "86",
                        "full",
                    ],
                    DOCK_MENU,
                ),
            )
            .state("catalog-state-filled"),
        ],
    },
    Category {
        label: "catalog-desktop",
        icon: UiIcon::Display,
        entries: &[
            Entry::new("topbar", "catalog-topbar", Preview::Panel),
            Entry::new("dock", "catalog-dock", Preview::Dock),
            Entry::new("launcher", "shell-apps", Preview::Launcher),
            Entry::new(
                "control-center",
                "shell-control-center",
                shell_popup(&["--control-center"], Rect(858, 14, 422, 550)),
            ),
            Entry::new(
                "notification-center",
                "shell-notification-center",
                shell_popup(&["--notification-center"], CENTER),
            ),
            Entry::new(
                "notification-center-expanded",
                "shell-notification-center",
                shell_popup(&["--notification-center-expanded"], CENTER_EXPANDED),
            )
            .state("catalog-state-expanded"),
            Entry::new(
                "notification-banner",
                "catalog-banner",
                app("astra-shell", &["--notification-banner"]),
            ),
            Entry::new("center-states", "catalog-center-states", Preview::Centers),
            Entry::new(
                "screenshot",
                "shell-screenshot",
                app("astra-shell", &["--screenshot", "selection"]),
            ),
            Entry::new(
                "screenshot-options",
                "shell-screenshot",
                app("astra-shell", &["--screenshot", "options"]),
            )
            .state("shell-screenshot-options"),
            Entry::new(
                "screenshot-preview",
                "shell-screenshot",
                app("astra-shell", &["--screenshot-preview"]),
            )
            .state("catalog-state-preview"),
        ],
    },
    Category {
        label: "catalog-icons",
        icon: UiIcon::Apps,
        entries: &[
            Entry::new("status-icons", "catalog-status-icons", Preview::StatusIcons),
            Entry::new("symbols", "catalog-symbols", Preview::Symbols),
            Entry::new("app-icons", "catalog-app-icons", Preview::AppIcons),
            Entry::new("cursors", "catalog-cursors", Preview::Cursors),
        ],
    },
    Category {
        label: "catalog-session",
        icon: UiIcon::Lock,
        entries: &[
            Entry::new(
                "sign-in",
                "greeter-btn-signin",
                Preview::Session {
                    locked: false,
                    state: "ready",
                },
            ),
            Entry::new(
                "sign-in-error",
                "greeter-btn-signin",
                Preview::Session {
                    locked: false,
                    state: "error",
                },
            )
            .state("catalog-state-error"),
            Entry::new(
                "sign-in-revealed",
                "greeter-btn-signin",
                Preview::Session {
                    locked: false,
                    state: "revealed",
                },
            )
            .state("catalog-state-revealed"),
            Entry::new(
                "sign-in-busy",
                "greeter-btn-signin",
                Preview::Session {
                    locked: false,
                    state: "busy",
                },
            )
            .state("catalog-state-busy"),
            Entry::new(
                "lock",
                "shell-menu-lock",
                Preview::Session {
                    locked: true,
                    state: "ready",
                },
            ),
            Entry::new(
                "lock-error",
                "shell-menu-lock",
                Preview::Session {
                    locked: true,
                    state: "error",
                },
            )
            .state("catalog-state-error"),
            Entry::new(
                "lock-revealed",
                "shell-menu-lock",
                Preview::Session {
                    locked: true,
                    state: "revealed",
                },
            )
            .state("catalog-state-revealed"),
            Entry::new(
                "lock-busy",
                "shell-menu-lock",
                Preview::Session {
                    locked: true,
                    state: "busy",
                },
            )
            .state("catalog-state-busy"),
        ],
    },
    Category {
        label: "catalog-dialogs",
        icon: UiIcon::Info,
        entries: &[
            Entry::new(
                "wifi-password",
                "shell-wifi-join",
                Preview::Password("empty"),
            )
            .state("catalog-state-empty"),
            Entry::new(
                "wifi-password-filled",
                "shell-wifi-join",
                Preview::Password("filled"),
            )
            .state("catalog-state-filled"),
            Entry::new(
                "wifi-password-error",
                "shell-wifi-join",
                Preview::Password("error"),
            )
            .state("catalog-state-error"),
            Entry::new(
                "wifi-password-revealed",
                "shell-wifi-join",
                Preview::Password("revealed"),
            )
            .state("catalog-state-revealed"),
            Entry::new(
                "wifi-password-busy",
                "shell-wifi-join",
                Preview::Password("busy"),
            )
            .state("catalog-state-busy"),
            Entry::new(
                "new-folder",
                "files-dialog-new-folder-title",
                app("astra-files", &["--snapshot-dialog", "new-folder"]),
            ),
            Entry::new(
                "rename",
                "files-dialog-rename-title",
                app("astra-files", &["--snapshot-dialog", "rename"]),
            ),
            Entry::new(
                "file-conflict",
                "files-dialog-conflict-title",
                app("astra-files", &["--snapshot-dialog", "conflict"]),
            ),
            Entry::new(
                "empty-trash",
                "files-dialog-empty-trash-title",
                app(
                    "astra-files",
                    &["--trash", "--snapshot-dialog", "empty-trash"],
                ),
            ),
            Entry::new(
                "about",
                "shell-about-title",
                app("astra-shell", &["--about"]),
            ),
        ],
    },
    Category {
        label: "catalog-apps",
        icon: UiIcon::Folder,
        entries: &[
            Entry::new(
                "files-list",
                "files-title",
                app("astra-files", &["--view", "list"]),
            )
            .state("files-list-view"),
            Entry::new(
                "files-grid",
                "files-title",
                app("astra-files", &["--view", "grid"]),
            )
            .state("files-grid-view"),
            Entry::new(
                "files-columns",
                "files-title",
                app("astra-files", &["--view", "columns"]),
            )
            .state("files-columns-view"),
            Entry::new("trash", "files-trash", app("astra-files", &["--trash"])),
            Entry::new("terminal", "terminal-title", app("astra-terminal", &[])),
        ],
    },
    Category {
        label: "settings-title",
        icon: UiIcon::Settings,
        entries: &[
            Entry::new(
                "appearance",
                "settings-nav-appearance",
                app("astra-settings", &["--section", "appearance"]),
            ),
            Entry::new(
                "appearance-focus",
                "settings-title",
                app("astra-settings", &["--section", "appearance", "--appearance-focus"]),
            )
            .state("settings-appearance-theme-focus"),
            Entry::new(
                "appearance-glass-tinted",
                "settings-appearance-glass",
                app("astra-settings", &["--section", "appearance", "--glass-intensity", "100"]),
            )
            .state("catalog-state-glass-tinted"),
            Entry::new(
                "wallpaper",
                "settings-nav-wallpaper",
                app("astra-settings", &["--section", "wallpaper"]),
            ),
            Entry::new(
                "wallpaper-custom",
                "settings-nav-wallpaper",
                app("astra-settings", &["--section", "wallpaper", "--wallpaper-state", "custom"]),
            )
            .state("settings-wallpaper-custom"),
            Entry::new(
                "wallpaper-picker",
                "settings-nav-wallpaper",
                app("astra-settings", &["--section", "wallpaper", "--wallpaper-state", "picker"]),
            )
            .state("settings-wallpaper-browse"),
            Entry::new(
                "wallpaper-error",
                "settings-nav-wallpaper",
                app("astra-settings", &["--section", "wallpaper", "--wallpaper-state", "error"]),
            )
            .state("catalog-state-error"),
            Entry::new(
                "dock-settings",
                "settings-nav-dock",
                app("astra-settings", &["--section", "dock"]),
            ),
            Entry::new(
                "language",
                "settings-nav-language",
                app("astra-settings", &["--section", "language"]),
            ),
            Entry::new(
                "display",
                "settings-nav-display",
                app("astra-settings", &["--section", "display"]),
            ),
            Entry::new(
                "network",
                "settings-nav-network",
                app("astra-settings", &["--section", "network"]),
            ),
            Entry::new(
                "bluetooth-settings",
                "settings-nav-bluetooth",
                app("astra-settings", &["--section", "bluetooth"]),
            ),
            Entry::new(
                "sound-settings",
                "settings-nav-sound",
                app("astra-settings", &["--section", "sound"]),
            ),
            Entry::new(
                "power-settings",
                "settings-nav-power",
                app("astra-settings", &["--section", "power"]),
            ),
            Entry::new(
                "updates-settings",
                "settings-nav-updates",
                app("astra-settings", &["--section", "updates"]),
            ),
        ],
    },
    Category {
        label: "installer-title",
        icon: UiIcon::Disk,
        entries: &[
            Entry::new(
                "installer-language",
                "installer-step-language",
                Preview::Installer("1"),
            ),
            Entry::new(
                "installer-region",
                "installer-step-region",
                Preview::Installer("2"),
            ),
            Entry::new(
                "installer-disk",
                "installer-step-disk",
                Preview::Installer("3"),
            ),
            Entry::new(
                "installer-account",
                "installer-step-user",
                Preview::Installer("4"),
            ),
            Entry::new(
                "installer-review",
                "installer-step-confirm",
                Preview::Installer("5"),
            ),
            Entry::new(
                "installer-installing",
                "installer-step-install",
                Preview::Installer("6"),
            ),
            Entry::new(
                "installer-complete",
                "installer-step-complete",
                Preview::Installer("7"),
            ),
            Entry::new(
                "installer-confirm",
                "installer-dialog-erase-title",
                app(
                    "astra-installer",
                    &["--mock-disks", "--step", "5", "--confirm-dialog"],
                ),
            ),
        ],
    },
];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub category: usize,
    pub entry: usize,
}

impl Selection {
    pub fn find(id: &str) -> Option<Self> {
        CATEGORIES.iter().enumerate().find_map(|(category, group)| {
            let entry = group.entries.iter().position(|entry| entry.id == id)?;
            Some(Self { category, entry })
        })
    }

    pub fn entry(self) -> &'static Entry {
        &CATEGORIES[self.category].entries[self.entry]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    #[test]
    fn gallery_ids_resolve_to_unique_entries_and_labels() {
        let mut ids = BTreeSet::new();
        for (category, group) in CATEGORIES.iter().enumerate() {
            assert!(!group.entries.is_empty());
            for (entry, demo) in group.entries.iter().enumerate() {
                assert!(ids.insert(demo.id));
                assert_eq!(
                    Selection::find(demo.id),
                    Some(Selection { category, entry })
                );
                for locale in ["en", "uk", "ru"] {
                    let messages = Messages::new(locale);
                    for key in [Some(group.label), Some(demo.label), demo.state]
                        .into_iter()
                        .flatten()
                    {
                        assert_ne!(messages.get(key), key);
                    }
                }
            }
        }
    }
}
