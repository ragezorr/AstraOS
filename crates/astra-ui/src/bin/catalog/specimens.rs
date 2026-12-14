use std::error::Error;

use astra_i18n::Messages;
use astra_ui::{
    A11yTree, AppBadgeKind, Appearance, Canvas, CursorShape, Face, MenuItem, MenuPlacement,
    MenuState, Metrics, OffscreenSurface, Rect, Theme, ThemeMode, UiIcon, WidgetId, draw_dock_menu,
    draw_menu, render_offscreen,
};

pub fn menus(mode: ThemeMode, locale: &str) -> Result<OffscreenSurface, Box<dyn Error>> {
    let appearance = Appearance {
        mode,
        ..Appearance::default()
    };
    let theme = Theme::for_mode(mode);
    let messages = Messages::new(locale);
    render_offscreen(1160, 420, 1, |canvas| {
        canvas.wallpaper(Rect(0, 0, 1160, 420), theme);
        for (i, (label, anchor, placement, bubble)) in [
            (
                "catalog-menu-below",
                Rect(56, 92, 191, 32),
                MenuPlacement::Auto,
                false,
            ),
            (
                "catalog-menu-above",
                Rect(336, 336, 191, 32),
                MenuPlacement::Above,
                false,
            ),
            (
                "catalog-context-menu",
                Rect(592, 148, 24, 32),
                MenuPlacement::Right,
                false,
            ),
            (
                "catalog-dock-menu",
                Rect(967, 324, 54, 16),
                MenuPlacement::Above,
                true,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let card_x = 24 + 280 * i as i32;
            canvas.card(
                Rect(card_x, 24, 260, 372),
                16,
                theme,
                true,
                appearance.reduced_transparency,
            );
            canvas.label(
                Rect(card_x + 18, 33, 224, 29),
                &messages.get(label),
                Metrics::FONT_BODY,
                theme.text,
            );
            let mut items: Vec<_> = if bubble {
                [
                    ("shell-dock-show", None, None),
                    ("shell-dock-new-window", None, None),
                    ("shell-dock-minimize", None, None),
                    ("shell-dock-close-windows", None, None),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (key, icon, shortcut))| MenuItem {
                    id: index as u32,
                    label: messages.get(key),
                    shortcut,
                    icon,
                    disabled: false,
                    checked: false,
                    separator_before: index == 3,
                })
                .collect()
            } else {
                [
                    ("files-action-new-folder", Some(UiIcon::FolderPlus), None),
                    ("copy", Some(UiIcon::Copy), Some("Ctrl+C")),
                    ("paste", Some(UiIcon::Paste), Some("Ctrl+V")),
                    ("catalog-menu-item-disabled", None, None),
                ]
                .into_iter()
                .enumerate()
                .map(|(index, (label, icon, shortcut))| MenuItem {
                    id: index as u32,
                    label: messages.get(label),
                    shortcut: shortcut.map(str::to_owned),
                    icon,
                    disabled: index == 3,
                    checked: false,
                    separator_before: index == 3,
                })
                .collect()
            };
            if i == 0 {
                items[0].checked = true;
            }
            let mut state = MenuState::default();
            if i < 2 {
                state.open_at(anchor, items);
            } else {
                state.open_context_at(anchor, items, placement, true);
            }
            state.set_highlighted(Some(1), true);
            if bubble {
                draw_dock_menu(
                    canvas,
                    &mut A11yTree::default(),
                    WidgetId(1 + i as u64),
                    &state,
                    theme,
                    appearance,
                );
            } else {
                draw_menu(
                    canvas,
                    &mut A11yTree::default(),
                    WidgetId(1 + i as u64),
                    &state,
                    theme,
                    appearance,
                );
            }
        }
    })
}

pub fn symbols(mode: ThemeMode) -> Result<OffscreenSurface, Box<dyn Error>> {
    let icons = [
        UiIcon::Check,
        UiIcon::ChevronDown,
        UiIcon::ChevronsUpDown,
        UiIcon::ChevronRight,
        UiIcon::ChevronLeft,
        UiIcon::Search,
        UiIcon::Sidebar,
        UiIcon::Eye,
        UiIcon::EyeOff,
        UiIcon::Warning,
        UiIcon::Error,
        UiIcon::Lock,
        UiIcon::Power,
        UiIcon::Reboot,
        UiIcon::Globe,
        UiIcon::Disk,
        UiIcon::User,
        UiIcon::Close,
        UiIcon::Spinner(0),
        UiIcon::Spinner(3),
        UiIcon::Spinner(6),
        UiIcon::Spinner(9),
        UiIcon::Plus,
        UiIcon::Minus,
        UiIcon::More,
        UiIcon::Folder,
        UiIcon::File,
        UiIcon::Home,
        UiIcon::Trash,
        UiIcon::TrashFull,
        UiIcon::Star,
        UiIcon::List,
        UiIcon::Grid,
        UiIcon::FolderPlus,
        UiIcon::Copy,
        UiIcon::Paste,
        UiIcon::Edit,
        UiIcon::Refresh,
        UiIcon::Terminal,
        UiIcon::Apps,
        UiIcon::Display,
        UiIcon::Dock,
        UiIcon::Palette,
        UiIcon::Settings,
        UiIcon::Keyboard,
        UiIcon::Logout,
        UiIcon::Sun,
        UiIcon::Moon,
        UiIcon::Info,
        UiIcon::Columns,
        UiIcon::Download,
        UiIcon::Image,
    ];
    grid(mode, &icons, (126, 65), |canvas, rect, icon, theme| {
        let bounds = Rect(rect.0, rect.1 + 3, rect.2, 33);
        if matches!(icon, UiIcon::Image) {
            canvas.large_icon(bounds.center_in(28, 28), *icon, theme.text, theme);
        } else {
            canvas.icon(bounds, *icon, theme.text);
        }
        format!("{icon:?}")
    })
}

pub fn app_icons(mode: ThemeMode) -> Result<OffscreenSurface, Box<dyn Error>> {
    use AppBadgeKind as Badge;
    let icons = [
        Badge::Files,
        Badge::Terminal,
        Badge::Settings,
        Badge::Installer,
        Badge::Graphics,
        Badge::Browser,
        Badge::Chat,
        Badge::Code,
        Badge::Media,
        Badge::Camera,
        Badge::Calculator,
        Badge::Calendar,
        Badge::Clock,
        Badge::Monitor,
        Badge::Disk,
        Badge::Store,
        Badge::Assistant,
        Badge::Generic(0),
        Badge::Generic(1),
        Badge::Generic(2),
        Badge::Generic(3),
    ];
    grid(mode, &icons, (126, 112), |canvas, rect, icon, theme| {
        canvas.launcher_app_icon(
            Rect(rect.0 + (rect.2 - 68) / 2, rect.1 + 6, 68, 68),
            *icon,
            'A',
            1.0,
            theme,
        );
        format!("{icon:?}")
    })
}

pub fn cursors(mode: ThemeMode) -> Result<OffscreenSurface, Box<dyn Error>> {
    grid(
        mode,
        CursorShape::ALL,
        (126, 86),
        |canvas, rect, shape, _| {
            let sprite = shape.sprite(2);
            canvas.draw_pixels(
                Rect(rect.0 + (rect.2 - 44) / 2, rect.1 + 8, 44, 44),
                (sprite.width, sprite.height),
                sprite.pixels,
            );
            format!("{shape:?}")
        },
    )
}

fn grid<T>(
    mode: ThemeMode,
    items: &[T],
    cell: (i32, i32),
    draw_item: impl Fn(&mut Canvas<'_>, Rect, &T, Theme) -> String,
) -> Result<OffscreenSurface, Box<dyn Error>> {
    const COLUMNS: usize = 7;
    let theme = Theme::for_mode(mode);
    let w = 28 + cell.0 * COLUMNS as i32;
    let h = 28 + cell.1 * items.len().div_ceil(COLUMNS) as i32;
    render_offscreen(w, h, 1, |canvas| {
        canvas.fill(Rect(0, 0, w, h), theme.background);
        for (index, item) in items.iter().enumerate() {
            let rect = Rect(
                14 + (index % COLUMNS) as i32 * cell.0,
                14 + (index / COLUMNS) as i32 * cell.1,
                cell.0 - 6,
                cell.1 - 6,
            );
            canvas.rounded(rect, 10, theme.panel);
            let name = draw_item(canvas, rect, item, theme);
            canvas.text_centered(
                Rect(rect.0, rect.1 + rect.3 - 22, rect.2, 18),
                &name,
                Face::Interface,
                Metrics::FONT_CAPTION,
                theme.secondary,
            );
        }
    })
}
