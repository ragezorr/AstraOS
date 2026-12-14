use fluent_bundle::{FluentArgs, FluentBundle, FluentResource};

const TERMINAL_EN: &str = include_str!("../../../locales/en/terminal.ftl");
const TERMINAL_UK: &str = include_str!("../../../locales/uk/terminal.ftl");
const TERMINAL_RU: &str = include_str!("../../../locales/ru/terminal.ftl");

const INSTALLER_EN: &str = include_str!("../../../locales/en/installer.ftl");
const INSTALLER_UK: &str = include_str!("../../../locales/uk/installer.ftl");
const INSTALLER_RU: &str = include_str!("../../../locales/ru/installer.ftl");

const CATALOG_EN: &str = include_str!("../../../locales/en/catalog.ftl");
const CATALOG_UK: &str = include_str!("../../../locales/uk/catalog.ftl");
const CATALOG_RU: &str = include_str!("../../../locales/ru/catalog.ftl");

const GREETER_EN: &str = include_str!("../../../locales/en/greeter.ftl");
const GREETER_UK: &str = include_str!("../../../locales/uk/greeter.ftl");
const GREETER_RU: &str = include_str!("../../../locales/ru/greeter.ftl");

const FILES_EN: &str = include_str!("../../../locales/en/files.ftl");
const FILES_UK: &str = include_str!("../../../locales/uk/files.ftl");
const FILES_RU: &str = include_str!("../../../locales/ru/files.ftl");

const SHELL_EN: &str = include_str!("../../../locales/en/shell.ftl");
const SHELL_UK: &str = include_str!("../../../locales/uk/shell.ftl");
const SHELL_RU: &str = include_str!("../../../locales/ru/shell.ftl");

const SETTINGS_EN: &str = include_str!("../../../locales/en/settings.ftl");
const SETTINGS_UK: &str = include_str!("../../../locales/uk/settings.ftl");
const SETTINGS_RU: &str = include_str!("../../../locales/ru/settings.ftl");

pub struct Messages {
    current: FluentBundle<FluentResource>,
    fallback: FluentBundle<FluentResource>,
}

impl Messages {
    pub fn from_environment() -> Self {
        let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()));
        Self::new(locale.as_deref().unwrap_or("en"))
    }

    pub fn new(locale: &str) -> Self {
        let (language, sources) = match locale.split(['_', '-', '.', '@']).next() {
            Some("uk") => (
                "uk",
                [
                    TERMINAL_UK,
                    INSTALLER_UK,
                    CATALOG_UK,
                    GREETER_UK,
                    FILES_UK,
                    SHELL_UK,
                    SETTINGS_UK,
                ],
            ),
            Some("ru") => (
                "ru",
                [
                    TERMINAL_RU,
                    INSTALLER_RU,
                    CATALOG_RU,
                    GREETER_RU,
                    FILES_RU,
                    SHELL_RU,
                    SETTINGS_RU,
                ],
            ),
            _ => (
                "en",
                [
                    TERMINAL_EN,
                    INSTALLER_EN,
                    CATALOG_EN,
                    GREETER_EN,
                    FILES_EN,
                    SHELL_EN,
                    SETTINGS_EN,
                ],
            ),
        };
        Self {
            current: bundle(language, &sources),
            fallback: bundle(
                "en",
                &[
                    TERMINAL_EN,
                    INSTALLER_EN,
                    CATALOG_EN,
                    GREETER_EN,
                    FILES_EN,
                    SHELL_EN,
                    SETTINGS_EN,
                ],
            ),
        }
    }

    pub fn get(&self, key: &str) -> String {
        self.format(key, None)
    }

    pub fn get_with_args(&self, key: &str, pairs: &[(&str, &str)]) -> String {
        let mut args = FluentArgs::new();
        for &(name, value) in pairs {
            args.set(name, value);
        }
        self.format(key, Some(&args))
    }

    fn format(&self, key: &str, args: Option<&FluentArgs<'_>>) -> String {
        [&self.current, &self.fallback]
            .into_iter()
            .find_map(|bundle| {
                let message = bundle.get_message(key)?.value()?;
                Some(
                    bundle
                        .format_pattern(message, args, &mut Vec::new())
                        .into_owned(),
                )
            })
            .unwrap_or_else(|| key.to_owned())
    }
}

fn bundle(language: &str, sources: &[&str]) -> FluentBundle<FluentResource> {
    let mut bundle = FluentBundle::new(vec![language.parse().expect("built-in language tag")]);
    // Disable directional isolation marks around interpolated ASCII identifiers in CLI/logs.
    bundle.set_use_isolating(false);
    for source in sources {
        bundle
            .add_resource(
                FluentResource::try_new((*source).to_owned()).expect("built-in Fluent catalog"),
            )
            .expect("unique keys across built-in catalogs");
    }
    bundle
}

/// Format a localized weekday + day + month string (e.g. "Tuesday, 8 December" /
/// "Вівторок, 8 грудня" / "Вторник, 8 декабря") independent of host `LC_TIME`.
/// `weekday_sun0` is 0=Sunday..=6=Saturday; `month1` is 1=January..=12=December.
pub fn format_date_parts(locale: &str, weekday_sun0: usize, day: u32, month1: usize) -> String {
    let lang = locale.split(['_', '-', '.', '@']).next().unwrap_or("en");
    let (weekdays, months) = match lang {
        "uk" => (
            [
                "Неділя",
                "Понеділок",
                "Вівторок",
                "Середа",
                "Четвер",
                "П’ятниця",
                "Субота",
            ],
            [
                "січня",
                "лютого",
                "березня",
                "квітня",
                "травня",
                "червня",
                "липня",
                "серпня",
                "вересня",
                "жовтня",
                "листопада",
                "грудня",
            ],
        ),
        "ru" => (
            [
                "Воскресенье",
                "Понедельник",
                "Вторник",
                "Среда",
                "Четверг",
                "Пятница",
                "Суббота",
            ],
            [
                "января",
                "февраля",
                "марта",
                "апреля",
                "мая",
                "июня",
                "июля",
                "августа",
                "сентября",
                "октября",
                "ноября",
                "декабря",
            ],
        ),
        _ => (
            [
                "Sunday",
                "Monday",
                "Tuesday",
                "Wednesday",
                "Thursday",
                "Friday",
                "Saturday",
            ],
            [
                "January",
                "February",
                "March",
                "April",
                "May",
                "June",
                "July",
                "August",
                "September",
                "October",
                "November",
                "December",
            ],
        ),
    };
    let wd = weekdays[weekday_sun0 % 7];
    let mo = months[month1.saturating_sub(1).min(11)];
    format!("{wd}, {day} {mo}")
}

/// Format a compact menu-bar date (e.g. "Wed 9 Dec" / "Ср 9 гру" / "Ср 9 дек").
pub fn format_panel_date_parts(
    locale: &str,
    weekday_sun0: usize,
    day: u32,
    month1: usize,
) -> String {
    let lang = locale.split(['_', '-', '.', '@']).next().unwrap_or("en");
    let (weekdays, months) = match lang {
        "uk" => (
            ["Нд", "Пн", "Вт", "Ср", "Чт", "Пт", "Сб"],
            [
                "січ", "лют", "бер", "кві", "тра", "чер", "лип", "сер", "вер", "жов", "лис", "гру",
            ],
        ),
        "ru" => (
            ["Вс", "Пн", "Вт", "Ср", "Чт", "Пт", "Сб"],
            [
                "янв", "фев", "мар", "апр", "май", "июн", "июл", "авг", "сен", "окт", "ноя", "дек",
            ],
        ),
        _ => (
            ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"],
            [
                "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
            ],
        ),
    };
    let wd = weekdays[weekday_sun0 % 7];
    let mo = months[month1.saturating_sub(1).min(11)];
    format!("{wd} {day} {mo}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, BTreeSet};

    fn catalog_variables(source: &str) -> BTreeMap<String, BTreeSet<String>> {
        let resource = FluentResource::try_new(source.to_owned()).expect("valid FTL");
        let mut map = BTreeMap::new();
        for entry in resource.entries() {
            if let fluent_syntax::ast::Entry::Message(msg) = entry {
                let mut vars = BTreeSet::new();
                if let Some(pattern) = &msg.value {
                    collect_pattern_vars(pattern, &mut vars);
                }
                map.insert(msg.id.name.to_owned(), vars);
            }
        }
        map
    }

    fn collect_pattern_vars(
        pattern: &fluent_syntax::ast::Pattern<&str>,
        vars: &mut BTreeSet<String>,
    ) {
        for element in &pattern.elements {
            if let fluent_syntax::ast::PatternElement::Placeable { expression } = element {
                collect_expression_vars(expression, vars);
            }
        }
    }

    fn collect_expression_vars(
        expr: &fluent_syntax::ast::Expression<&str>,
        vars: &mut BTreeSet<String>,
    ) {
        match expr {
            fluent_syntax::ast::Expression::Inline(inline) => {
                collect_inline_vars(inline, vars);
            }
            fluent_syntax::ast::Expression::Select { selector, variants } => {
                collect_inline_vars(selector, vars);
                for variant in variants {
                    collect_pattern_vars(&variant.value, vars);
                }
            }
        }
    }

    fn collect_inline_vars(
        inline: &fluent_syntax::ast::InlineExpression<&str>,
        vars: &mut BTreeSet<String>,
    ) {
        match inline {
            fluent_syntax::ast::InlineExpression::VariableReference { id } => {
                vars.insert(id.name.to_owned());
            }
            fluent_syntax::ast::InlineExpression::Placeable { expression } => {
                collect_expression_vars(expression, vars);
            }
            fluent_syntax::ast::InlineExpression::FunctionReference { arguments, .. } => {
                for pos in &arguments.positional {
                    collect_inline_vars(pos, vars);
                }
                for named in &arguments.named {
                    collect_inline_vars(&named.value, vars);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn terminal_catalogs_contain_every_label_and_matching_variables() {
        let en = catalog_variables(TERMINAL_EN);
        let uk = catalog_variables(TERMINAL_UK);
        let ru = catalog_variables(TERMINAL_RU);
        assert!(!en.is_empty());
        assert_eq!(en, uk, "en vs uk terminal keys/variables mismatch");
        assert_eq!(en, ru, "en vs ru terminal keys/variables mismatch");
    }

    #[test]
    fn installer_catalogs_contain_every_label_and_matching_variables() {
        let en = catalog_variables(INSTALLER_EN);
        let uk = catalog_variables(INSTALLER_UK);
        let ru = catalog_variables(INSTALLER_RU);
        assert!(!en.is_empty());
        assert_eq!(en, uk, "en vs uk installer keys/variables mismatch");
        assert_eq!(en, ru, "en vs ru installer keys/variables mismatch");
    }

    #[test]
    fn catalog_catalogs_contain_every_label_and_matching_variables() {
        let en = catalog_variables(CATALOG_EN);
        let uk = catalog_variables(CATALOG_UK);
        let ru = catalog_variables(CATALOG_RU);
        assert!(!en.is_empty());
        assert_eq!(en, uk, "en vs uk catalog keys/variables mismatch");
        assert_eq!(en, ru, "en vs ru catalog keys/variables mismatch");
    }

    #[test]
    fn greeter_catalogs_contain_every_label_and_matching_variables() {
        let en = catalog_variables(GREETER_EN);
        let uk = catalog_variables(GREETER_UK);
        let ru = catalog_variables(GREETER_RU);
        assert!(!en.is_empty());
        assert_eq!(en, uk, "en vs uk greeter keys/variables mismatch");
        assert_eq!(en, ru, "en vs ru greeter keys/variables mismatch");
    }

    #[test]
    fn files_catalogs_contain_every_label_and_matching_variables() {
        let en = catalog_variables(FILES_EN);
        let uk = catalog_variables(FILES_UK);
        let ru = catalog_variables(FILES_RU);
        assert!(!en.is_empty());
        assert_eq!(en, uk, "en vs uk files keys/variables mismatch");
        assert_eq!(en, ru, "en vs ru files keys/variables mismatch");
    }

    #[test]
    fn shell_catalogs_contain_every_label_and_matching_variables() {
        let en = catalog_variables(SHELL_EN);
        let uk = catalog_variables(SHELL_UK);
        let ru = catalog_variables(SHELL_RU);
        assert!(!en.is_empty());
        assert_eq!(en, uk, "en vs uk shell keys/variables mismatch");
        assert_eq!(en, ru, "en vs ru shell keys/variables mismatch");
    }

    #[test]
    fn settings_catalogs_contain_every_label_and_matching_variables() {
        let en = catalog_variables(SETTINGS_EN);
        let uk = catalog_variables(SETTINGS_UK);
        let ru = catalog_variables(SETTINGS_RU);
        assert!(!en.is_empty());
        assert_eq!(en, uk, "en vs uk settings keys/variables mismatch");
        assert_eq!(en, ru, "en vs ru settings keys/variables mismatch");
    }

    #[test]
    fn locale_accepts_system_formats_and_defaults_to_english() {
        assert_eq!(Messages::new("uk_UA.UTF-8").get("new-tab"), "Нова вкладка");
        assert_eq!(Messages::new("ru-RU").get("new-tab"), "Новая вкладка");
        assert_eq!(Messages::new("C.UTF-8").get("new-tab"), "New tab");
        assert_eq!(Messages::new("fr_FR").get("new-tab"), "New tab");
    }

    #[test]
    fn formats_parameterized_installer_messages() {
        for locale in ["en", "uk", "ru"] {
            let messages = Messages::new(locale);
            let warning = messages.get_with_args(
                "installer-erase-warning",
                &[
                    ("device", "/dev/vda"),
                    ("model", "QEMU HARDDISK"),
                    ("size", "12.0 GiB"),
                    ("disk-id", "virtio-ASTRA-TARGET-01"),
                ],
            );
            assert!(warning.contains("/dev/vda"), "{locale}: {warning}");
            assert!(warning.contains("QEMU HARDDISK"), "{locale}: {warning}");
            assert!(warning.contains("12.0 GiB"), "{locale}: {warning}");
            assert!(
                warning.contains("virtio-ASTRA-TARGET-01"),
                "{locale}: {warning}"
            );
        }
    }

    #[test]
    fn formats_localized_dates_across_three_locales() {
        assert_eq!(
            format_date_parts("en_US.UTF-8", 2, 8, 12),
            "Tuesday, 8 December"
        );
        assert_eq!(
            format_date_parts("uk_UA.UTF-8", 2, 8, 12),
            "Вівторок, 8 грудня"
        );
        assert_eq!(
            format_date_parts("ru_RU.UTF-8", 2, 8, 12),
            "Вторник, 8 декабря"
        );
        assert_eq!(
            format_panel_date_parts("en_US.UTF-8", 3, 9, 12),
            "Wed 9 Dec"
        );
        assert_eq!(format_panel_date_parts("uk_UA.UTF-8", 3, 9, 12), "Ср 9 гру");
        assert_eq!(format_panel_date_parts("ru_RU.UTF-8", 3, 9, 12), "Ср 9 дек");
    }
}
