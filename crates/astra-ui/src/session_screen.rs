use std::{
    process::Command,
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use crate::{
    A11yTree, AlertKind, Appearance, ButtonSpec, ButtonVariant, Canvas, Color, ControlSize,
    ControlState, Face, GlassStyle, Metrics, Rect, ShadowLevel, TextFieldSpec, TextInputState,
    Theme, UiIcon, WidgetId, channel, draw_alert, draw_button, draw_lock_clock, draw_text_field,
};

pub struct SessionClock {
    pub time: String,
    day: Option<(usize, u32, usize)>,
}

impl SessionClock {
    pub fn read() -> Self {
        let output = Command::new("date").arg("+%H:%M %w %d %m").output();
        let mut clock = Self::default();
        if let Ok(output) = output
            && output.status.success()
            && let Ok(value) = std::str::from_utf8(&output.stdout)
        {
            let mut parts = value.split_whitespace();
            if let Some(time) = parts.next() {
                clock.time = time.to_owned();
            }
            clock.day = (|| {
                Some((
                    parts.next()?.parse().ok()?,
                    parts.next()?.parse().ok()?,
                    parts.next()?.parse().ok()?,
                ))
            })();
        }
        clock
    }

    pub fn date(&self, locale: &str) -> String {
        self.day
            .map(|(weekday, day, month)| astra_i18n::format_date_parts(locale, weekday, day, month))
            .unwrap_or_default()
    }

    pub fn watch<M: Send + 'static>(sender: channel::Sender<M>, message: fn(Self) -> M) {
        thread::spawn(move || {
            loop {
                let millis = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as u64;
                thread::sleep(Duration::from_millis(60_000 - millis % 60_000));
                if sender.send(message(Self::read())).is_err() {
                    break;
                }
            }
        });
    }
}

impl Default for SessionClock {
    fn default() -> Self {
        Self {
            time: "--:--".to_owned(),
            day: None,
        }
    }
}

pub mod session_ids {
    use crate::WidgetId;

    pub const LANGUAGE: WidgetId = WidgetId(1);
    pub const LAYOUT: WidgetId = WidgetId(2);
    pub const USERNAME: WidgetId = WidgetId(3);
    pub const PASSWORD: WidgetId = WidgetId(4);
    pub const SUBMIT: WidgetId = WidgetId(5);
    pub const REBOOT: WidgetId = WidgetId(6);
    pub const POWEROFF: WidgetId = WidgetId(7);
    pub const ALERT: WidgetId = WidgetId(8);
    pub const MENU: WidgetId = WidgetId(9);
}

use session_ids as ids;

pub enum SessionAccount<'a> {
    SignIn {
        username: &'a TextInputState,
        placeholder: &'a str,
    },
    Locked {
        username: &'a str,
        status: &'a str,
    },
}

pub struct SessionScreenSpec<'a> {
    pub time: &'a str,
    pub date: &'a str,
    pub account: SessionAccount<'a>,
    pub password: &'a TextInputState,
    pub password_placeholder: &'a str,
    pub action: &'a str,
    pub pending_action: &'a str,
    pub error: Option<&'a str>,
    pub language: &'a str,
    pub layout: &'a str,
    pub reboot: &'a str,
    pub poweroff: &'a str,
    pub busy: bool,
    pub pointer: Option<(i32, i32)>,
    pub wallpaper: Option<&'a crate::wallpaper::WallpaperImage>,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct SessionScreenHits {
    pub language: Rect,
    pub layout: Rect,
    pub username: Rect,
    pub password: Rect,
    pub reveal: Option<Rect>,
    pub submit: Rect,
    pub reboot: Rect,
    pub poweroff: Rect,
}

impl SessionScreenHits {
    pub fn widget_at(self, x: i32, y: i32) -> Option<WidgetId> {
        [
            (self.language, ids::LANGUAGE),
            (self.layout, ids::LAYOUT),
            (self.username, ids::USERNAME),
            (self.password, ids::PASSWORD),
            (self.submit, ids::SUBMIT),
            (self.reboot, ids::REBOOT),
            (self.poweroff, ids::POWEROFF),
        ]
        .into_iter()
        .find_map(|(rect, id)| rect.contains(x, y).then_some(id))
    }
}

/// Shared desktop entry surface. The caller owns focus, menus and authentication.
pub fn draw_session_screen(
    canvas: &mut Canvas<'_>,
    a11y: &mut A11yTree,
    spec: &SessionScreenSpec<'_>,
    theme: Theme,
    appearance: Appearance,
    control_state: impl Fn(WidgetId, Rect) -> ControlState,
) -> SessionScreenHits {
    let (w, h) = canvas.logical_size();
    if let Some(image) = spec.wallpaper {
        canvas.wallpaper_cover(Rect(0, 0, w, h), image);
        canvas.alpha_fill(Rect(0, 0, w, h), Color(0, 0, 0), 36);
    } else {
        canvas.showcase_wallpaper(Rect(0, 0, w, h), 0);
    }

    let card_w = 356.min((w - 32).max(0));
    let inner_w = (card_w - 32).max(0);
    let error_h = spec.error.map_or(0, |error| {
        let lines = canvas
            .wrap_text(
                error,
                inner_w - 58,
                Face::Interface,
                Metrics::FONT_SECONDARY,
            )
            .len() as i32;
        24 + lines.clamp(1, 3) * 18
    });
    let card_h = 132 + error_h;
    let card_bottom = h - (h / 10).max(68);
    let card = Rect((w - card_w) / 2, card_bottom - card_h, card_w, card_h);

    let clock_y = (h / 10).clamp(56, 112);
    let clock_h = ((card.1 - clock_y - 12).min(h / 5 + 20)).clamp(68, 172);
    draw_lock_clock(
        canvas,
        Rect(0, clock_y, w, clock_h),
        spec.time,
        spec.date,
        theme,
    );

    canvas.glass_surface(
        card,
        GlassStyle {
            radius: Metrics::RADIUS_DIALOG,
            tint: theme.panel,
            alpha: if theme.is_dark() { 220 } else { 228 },
            blur: 14,
            elevated: true,
            reduced_transparency: appearance.reduced_transparency,
            refraction: true,
            pointer: None,
            shadow: ShadowLevel::Overlay,
            sheen_intensity: 78,
        }
        .with_appearance(appearance),
        theme,
    );

    let label_width = |canvas: &Canvas<'_>, label| {
        canvas.measure_text(label, Face::Interface, Metrics::FONT_SECONDARY) + 56
    };
    let layout_w = label_width(canvas, spec.layout).clamp(84, 208);
    let language_w = label_width(canvas, spec.language).clamp(96, 168);
    let poweroff_w = label_width(canvas, spec.poweroff).max(96);
    let reboot_w = label_width(canvas, spec.reboot).max(96);
    let layout = Rect(w - 16 - layout_w, 16, layout_w, 32);
    let poweroff = Rect(w - 16 - poweroff_w, h - 48, poweroff_w, 32);
    let mut hits = SessionScreenHits {
        language: Rect(layout.0 - 8 - language_w, 16, language_w, 32),
        layout,
        reboot: Rect(poweroff.0 - 8 - reboot_w, poweroff.1, reboot_w, 32),
        poweroff,
        ..Default::default()
    };
    for (id, rect, label, icon) in [
        (ids::LANGUAGE, hits.language, spec.language, UiIcon::Globe),
        (ids::LAYOUT, hits.layout, spec.layout, UiIcon::Keyboard),
        (ids::REBOOT, hits.reboot, spec.reboot, UiIcon::Reboot),
        (ids::POWEROFF, hits.poweroff, spec.poweroff, UiIcon::Power),
    ] {
        draw_button(
            canvas,
            a11y,
            rect,
            &ButtonSpec {
                id,
                label,
                variant: ButtonVariant::GlassOnDark,
                size: ControlSize::Default,
                icon: Some(icon),
                state: control_state(id, rect),
                spinner_tick: 0,
            },
            theme,
            appearance,
        );
    }

    let header = Rect(card.0 + 16, card.1 + 16, inner_w, 44);
    let (badge, identity) = header.split_left(44, 12);
    let sign_in = matches!(spec.account, SessionAccount::SignIn { .. });
    let badge_tint = theme
        .panel
        .mix(theme.accent, if theme.is_dark() { 62 } else { 40 });
    canvas.rounded_aa(badge, 12, badge_tint, 255);
    canvas.specular_rim(badge, 12, theme, true);
    canvas.icon(
        badge.center_in(24, 24),
        if sign_in { UiIcon::User } else { UiIcon::Lock },
        theme.text,
    );
    match &spec.account {
        SessionAccount::SignIn {
            username,
            placeholder,
        } => {
            hits.username = Rect(identity.0, identity.1 + 2, identity.2, 40);
            draw_text_field(
                canvas,
                a11y,
                hits.username,
                username,
                &TextFieldSpec {
                    id: ids::USERNAME,
                    label: "",
                    placeholder,
                    error: None,
                    size: ControlSize::Large,
                    focused: control_state(ids::USERNAME, hits.username).focused,
                    disabled: spec.busy,
                    reveal_hovered: false,
                },
                theme,
                appearance,
            );
        }
        SessionAccount::Locked { username, status } => {
            canvas.label(
                Rect(identity.0, identity.1, identity.2, 24),
                username,
                17,
                theme.text,
            );
            canvas.label(
                Rect(identity.0, identity.1 + 24, identity.2, 18),
                status,
                13,
                theme.secondary,
            );
        }
    }

    let row = Rect(header.0, card.1 + 72, inner_w, 40);
    let action_w = (canvas
        .measure_text(spec.action, Face::Interface, Metrics::FONT_BODY)
        .max(canvas.measure_text(spec.pending_action, Face::Interface, Metrics::FONT_BODY) + 24)
        + 32)
        .clamp(96, 152);
    (hits.password, hits.submit) = row.split_right(action_w, 12);
    let reveal = Rect(
        hits.password.0 + hits.password.2 - 36,
        hits.password.1 + 4,
        32,
        32,
    );
    hits.reveal = draw_text_field(
        canvas,
        a11y,
        hits.password,
        spec.password,
        &TextFieldSpec {
            id: ids::PASSWORD,
            label: "",
            placeholder: spec.password_placeholder,
            error: None,
            size: ControlSize::Large,
            focused: control_state(ids::PASSWORD, hits.password).focused,
            disabled: spec.busy,
            reveal_hovered: !spec.busy && spec.pointer.is_some_and(|(x, y)| reveal.contains(x, y)),
        },
        theme,
        appearance,
    );
    draw_button(
        canvas,
        a11y,
        hits.submit,
        &ButtonSpec {
            id: ids::SUBMIT,
            label: if spec.busy {
                spec.pending_action
            } else {
                spec.action
            },
            variant: ButtonVariant::Primary,
            size: ControlSize::Large,
            icon: None,
            state: ControlState {
                loading: spec.busy,
                ..control_state(ids::SUBMIT, hits.submit)
            },
            spinner_tick: 0,
        },
        theme,
        appearance,
    );
    if let Some(error) = spec.error {
        draw_alert(
            canvas,
            a11y,
            Rect(header.0, row.1 + 48, inner_w, error_h - 4),
            ids::ALERT,
            AlertKind::Error,
            error,
            theme,
        );
    }
    hits
}
