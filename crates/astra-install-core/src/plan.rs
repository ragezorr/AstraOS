use crate::alongside::{ALONGSIDE_PLAN_VERSION, AlongsideLayout, AlongsidePlan};
use crate::disk::{
    DiskEligibility, DiskInfo, DiskRejectReason, EFI_PART_SIZE_MIB, check_disk_eligibility,
    partition_path,
};
use serde::{Deserialize, Serialize};
use std::fmt::Write as _;
use std::path::Path;
use thiserror::Error;

pub const PLAN_VERSION: u32 = 1;

const SUPPORTED_LANGUAGES: &[&str] = &["en", "uk", "ru"];
const RESERVED_USERNAMES: &[&str] = &[
    "root",
    "astra",
    "greeter",
    "daemon",
    "bin",
    "sys",
    "nobody",
    "alpm",
    "avahi",
    "seatd",
    "dbus",
    "polkitd",
    "rtkit",
    "tss",
    "colord",
    "geoclue",
    "git",
    "systemd-network",
    "systemd-resolve",
    "systemd-timesync",
    "systemd-oom",
    "systemd-coredump",
    "systemd-journal-remote",
    "http",
    "mail",
    "ftp",
    "uuidd",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetDiskSpec {
    pub device_path: String,
    pub expected_disk_id: String,
    pub expected_size_bytes: u64,
    pub expected_model: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UserSpec {
    pub username: String,
    pub full_name: String,
    pub admin: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallPlan {
    pub version: u32,
    pub language: String,
    pub locale: String,
    pub keymap: String,
    pub console_keymap: String,
    pub timezone: String,
    pub hostname: String,
    pub disk: TargetDiskSpec,
    pub user: UserSpec,
    pub source_image: Option<String>,
    #[serde(default)]
    pub alongside: Option<AlongsidePlan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PartitionPlan {
    pub number: u32,
    pub device_path: String,
    pub label: String,
    pub filesystem: String,
    pub size_mib: Option<u64>,
    pub mountpoint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPreview {
    pub target: DiskInfo,
    pub partitions: Vec<PartitionPlan>,
    pub summary_size: String,
    pub alongside: Option<AlongsidePlan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ValidationError {
    #[error("unsupported plan version: {0}")]
    UnsupportedVersion(u32),
    #[error("unsupported language: {0}")]
    InvalidLanguage(String),
    #[error("invalid locale: {0}")]
    InvalidLocale(String),
    #[error("invalid keyboard layout: {0}")]
    InvalidKeymap(String),
    #[error("invalid console keymap: {0}")]
    InvalidConsoleKeymap(String),
    #[error("invalid timezone: {0}")]
    InvalidTimezone(String),
    #[error("invalid hostname: {0}")]
    InvalidHostname(String),
    #[error("invalid or reserved username: {0}")]
    InvalidUsername(String),
    #[error("invalid full name")]
    InvalidFullName,
    #[error("target disk not found: {0}")]
    DiskNotFound(String),
    #[error("target disk metadata changed since preview: {0}")]
    DiskMismatch(String),
    #[error("target disk is not eligible ({0})")]
    DiskIneligible(String),
    #[error("the existing GPT/EFI/ext4 layout changed or is unsupported")]
    AlongsideLayout,
    #[error("invalid space requested for AstraOS")]
    AlongsideSize,
}

pub fn default_locale_for_language(language: &str) -> &'static str {
    match language {
        "uk" => "uk_UA.UTF-8",
        "ru" => "ru_RU.UTF-8",
        _ => "en_US.UTF-8",
    }
}

pub fn default_keymap_for_language(language: &str) -> &'static str {
    match language {
        "uk" => "us,ua",
        "ru" => "us,ru",
        _ => "us",
    }
}

pub fn default_console_keymap(xkb_keymap: &str) -> &'static str {
    let primary = xkb_keymap.split(',').next().unwrap_or("us").trim();
    match primary {
        "ua" => "ua-utf",
        "ru" => "ru",
        _ => "us",
    }
}

pub fn format_size_gib(bytes: u64) -> String {
    let tenths = (bytes.saturating_mul(10) / (1024 * 1024 * 1024)) as f64 / 10.0;
    format!("{tenths:.1} GiB")
}

pub fn validate_plan(
    plan: &InstallPlan,
    disks: &[DiskInfo],
    zoneinfo_dir: &Path,
) -> Result<InstallPreview, Vec<ValidationError>> {
    let mut errors = Vec::new();

    let expected_version = if plan.alongside.is_some() {
        ALONGSIDE_PLAN_VERSION
    } else {
        PLAN_VERSION
    };
    if plan.version != expected_version {
        errors.push(ValidationError::UnsupportedVersion(plan.version));
    }
    if !SUPPORTED_LANGUAGES.contains(&plan.language.as_str()) {
        errors.push(ValidationError::InvalidLanguage(plan.language.clone()));
    }
    if !is_valid_locale(&plan.locale) {
        errors.push(ValidationError::InvalidLocale(plan.locale.clone()));
    }
    if !is_valid_xkb_keymap(&plan.keymap) {
        errors.push(ValidationError::InvalidKeymap(plan.keymap.clone()));
    }
    if !is_valid_console_keymap(&plan.console_keymap) {
        errors.push(ValidationError::InvalidConsoleKeymap(
            plan.console_keymap.clone(),
        ));
    }
    if !is_valid_timezone(&plan.timezone, zoneinfo_dir) {
        errors.push(ValidationError::InvalidTimezone(plan.timezone.clone()));
    }
    if !is_valid_hostname(&plan.hostname) {
        errors.push(ValidationError::InvalidHostname(plan.hostname.clone()));
    }
    if !is_valid_username(&plan.user.username) {
        errors.push(ValidationError::InvalidUsername(plan.user.username.clone()));
    }
    if !is_valid_full_name(&plan.user.full_name) {
        errors.push(ValidationError::InvalidFullName);
    }

    let matched_disk = disks
        .iter()
        .find(|disk| disk.device_path == plan.disk.device_path);
    match matched_disk {
        None => errors.push(ValidationError::DiskNotFound(plan.disk.device_path.clone())),
        Some(disk) => {
            if disk.disk_id != plan.disk.expected_disk_id
                || disk.size_bytes != plan.disk.expected_size_bytes
                || disk.model != plan.disk.expected_model
            {
                errors.push(ValidationError::DiskMismatch(plan.disk.device_path.clone()));
            }
            if let DiskEligibility::Ineligible(reasons) = check_disk_eligibility(disk) {
                let joined = reasons
                    .iter()
                    .map(DiskRejectReason::as_code)
                    .collect::<Vec<_>>()
                    .join(",");
                errors.push(ValidationError::DiskIneligible(joined));
            }
        }
    }

    if errors.is_empty()
        && let Some(alongside) = &plan.alongside
    {
        if AlongsideLayout::inspect(&plan.disk.device_path).as_ref() != Some(&alongside.layout) {
            errors.push(ValidationError::AlongsideLayout);
        }
        if alongside.geometry().is_none() {
            errors.push(ValidationError::AlongsideSize);
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }

    Ok(preview_plan(plan, matched_disk.expect("verified above")))
}

pub fn preview_plan(plan: &InstallPlan, disk: &DiskInfo) -> InstallPreview {
    let target = disk.clone();
    let alongside = plan.alongside.clone();
    let root_number = if alongside.is_some() { 3 } else { 2 };
    let partitions = vec![
        PartitionPlan {
            number: 1,
            device_path: partition_path(&target.device_path, 1),
            label: "EFI".to_owned(),
            filesystem: "FAT32".to_owned(),
            size_mib: Some(EFI_PART_SIZE_MIB),
            mountpoint: "/boot/efi".to_owned(),
        },
        PartitionPlan {
            number: root_number,
            device_path: partition_path(&target.device_path, root_number),
            label: "AstraOS".to_owned(),
            filesystem: "ext4".to_owned(),
            size_mib: alongside.as_ref().map(|plan| plan.size_gib * 1024),
            mountpoint: "/".to_owned(),
        },
    ];
    let summary_size = format_size_gib(target.size_bytes);

    InstallPreview {
        target,
        partitions,
        summary_size,
        alongside,
    }
}

fn is_valid_locale(locale: &str) -> bool {
    let trimmed = locale.trim();
    if trimmed.is_empty() || trimmed.len() > 64 || trimmed != locale {
        return false;
    }
    let Some(base) = trimmed.strip_suffix(".UTF-8") else {
        return false;
    };
    let Some((lang, territory)) = base.split_once('_') else {
        return false;
    };
    (2..=3).contains(&lang.len())
        && lang.chars().all(|c| c.is_ascii_lowercase())
        && territory.len() == 2
        && territory.chars().all(|c| c.is_ascii_uppercase())
}

fn is_valid_xkb_keymap(keymap: &str) -> bool {
    let parts: Vec<&str> = keymap.split(',').collect();
    if parts.is_empty() || parts.len() > 4 {
        return false;
    }
    parts.iter().all(|part| {
        (1..=32).contains(&part.len())
            && part
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    })
}

fn is_valid_console_keymap(keymap: &str) -> bool {
    (1..=48).contains(&keymap.len())
        && keymap
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

fn is_valid_timezone(timezone: &str, zoneinfo_dir: &Path) -> bool {
    if timezone.is_empty()
        || timezone.starts_with('/')
        || timezone.contains('\\')
        || timezone
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return false;
    }
    if !timezone
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+'))
    {
        return false;
    }
    zoneinfo_dir.join(timezone).is_file()
}

fn is_valid_hostname(hostname: &str) -> bool {
    let len = hostname.len();
    if !(1..=63).contains(&len) {
        return false;
    }
    if hostname.starts_with('-') || hostname.ends_with('-') {
        return false;
    }
    hostname
        .chars()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn is_valid_username(username: &str) -> bool {
    if username.is_empty() || username.len() > 32 || RESERVED_USERNAMES.contains(&username) {
        return false;
    }
    let mut chars = username.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_ascii_lowercase() || first == '_') {
        return false;
    }
    chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
}

fn is_valid_full_name(full_name: &str) -> bool {
    let trimmed = full_name.trim();
    if trimmed.is_empty() || trimmed.chars().count() > 128 {
        return false;
    }
    !trimmed
        .chars()
        .any(|c| c == ':' || c == '\n' || c == '\r' || c.is_control())
}

pub fn parse_plan_toml(input: &str) -> Result<InstallPlan, toml::de::Error> {
    toml::from_str(input)
}

pub fn format_plan_toml(plan: &InstallPlan) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "version = {}", plan.version);
    let _ = writeln!(out, "language = {}", toml_quote(&plan.language));
    let _ = writeln!(out, "locale = {}", toml_quote(&plan.locale));
    let _ = writeln!(out, "keymap = {}", toml_quote(&plan.keymap));
    let _ = writeln!(out, "console_keymap = {}", toml_quote(&plan.console_keymap));
    let _ = writeln!(out, "timezone = {}", toml_quote(&plan.timezone));
    let _ = writeln!(out, "hostname = {}", toml_quote(&plan.hostname));
    if let Some(source) = &plan.source_image {
        let _ = writeln!(out, "source_image = {}", toml_quote(source));
    }
    let _ = writeln!(out, "\n[disk]");
    let _ = writeln!(out, "device_path = {}", toml_quote(&plan.disk.device_path));
    let _ = writeln!(
        out,
        "expected_disk_id = {}",
        toml_quote(&plan.disk.expected_disk_id)
    );
    let _ = writeln!(
        out,
        "expected_size_bytes = {}",
        plan.disk.expected_size_bytes
    );
    let _ = writeln!(
        out,
        "expected_model = {}",
        toml_quote(&plan.disk.expected_model)
    );
    let _ = writeln!(out, "\n[user]");
    let _ = writeln!(out, "username = {}", toml_quote(&plan.user.username));
    let _ = writeln!(out, "full_name = {}", toml_quote(&plan.user.full_name));
    let _ = writeln!(out, "admin = {}", plan.user.admin);
    if let Some(alongside) = &plan.alongside {
        let _ = writeln!(out, "\n[alongside]\nsize_gib = {}", alongside.size_gib);
        let layout = &alongside.layout;
        let _ = writeln!(
            out,
            "\n[alongside.layout]\ndisk_uuid = {}",
            toml_quote(&layout.disk_uuid)
        );
        for (name, partition) in [("efi", &layout.efi), ("existing", &layout.existing)] {
            let _ = writeln!(out, "\n[alongside.layout.{name}]");
            let _ = writeln!(out, "uuid = {}", toml_quote(&partition.uuid));
            let _ = writeln!(out, "part_uuid = {}", toml_quote(&partition.part_uuid));
            let _ = writeln!(
                out,
                "start = {}\nsectors = {}",
                partition.start, partition.sectors
            );
        }
    }
    out
}

pub fn format_disks_toml(disks: &[DiskInfo]) -> String {
    let mut out = String::new();
    for disk in disks {
        let eligibility = check_disk_eligibility(disk);
        let reasons: Vec<&str> = eligibility
            .reasons()
            .iter()
            .map(DiskRejectReason::as_code)
            .collect();
        let _ = writeln!(out, "[[disks]]");
        let _ = writeln!(out, "device_path = {}", toml_quote(&disk.device_path));
        let _ = writeln!(out, "disk_id = {}", toml_quote(&disk.disk_id));
        let _ = writeln!(out, "model = {}", toml_quote(&disk.model));
        if let Some(serial) = &disk.serial {
            let _ = writeln!(out, "serial = {}", toml_quote(serial));
        }
        let _ = writeln!(out, "size_bytes = {}", disk.size_bytes);
        let _ = writeln!(
            out,
            "size_human = {}",
            toml_quote(&format_size_gib(disk.size_bytes))
        );
        let _ = writeln!(out, "transport = {}", toml_quote(&disk.transport));
        let _ = writeln!(out, "removable = {}", disk.removable);
        let _ = writeln!(out, "read_only = {}", disk.read_only);
        let _ = writeln!(out, "is_live_media = {}", disk.is_live_media);
        let _ = writeln!(out, "eligible = {}", eligibility.is_eligible());
        let quoted_reasons: Vec<String> = reasons.into_iter().map(toml_quote).collect();
        let _ = writeln!(out, "reject_reasons = [{}]", quoted_reasons.join(", "));
        let _ = writeln!(out);
    }
    out
}

pub fn format_system_config_toml(plan: &InstallPlan) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "language = {}", toml_quote(&plan.language));
    let _ = writeln!(out, "locale = {}", toml_quote(&plan.locale));
    let _ = writeln!(out, "xkb_layout = {}", toml_quote(&plan.keymap));
    let _ = writeln!(out, "console_keymap = {}", toml_quote(&plan.console_keymap));
    let _ = writeln!(out, "timezone = {}", toml_quote(&plan.timezone));
    out
}

pub fn generate_fstab(efi_uuid: &str, root_uuid: &str) -> String {
    format!(
        "# Generated by AstraOS installer\n\
         UUID={root_uuid}\t/\text4\trw,relatime\t0 1\n\
         UUID={efi_uuid}\t/boot/efi\tvfat\trw,relatime,fmask=0077,dmask=0077,codepage=437,iocharset=ascii,shortname=mixed,utf8,errors=remount-ro\t0 2\n"
    )
}

pub fn generate_locale_gen_entries(locale: &str) -> String {
    let mut entries = vec!["en_US.UTF-8 UTF-8".to_owned()];
    let requested = format!("{locale} UTF-8");
    if requested != entries[0] {
        entries.push(requested);
    }
    entries.join("\n") + "\n"
}

pub(crate) fn toml_quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for ch in value.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{:04X}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use tempfile::TempDir;

    fn sample_disk() -> DiskInfo {
        DiskInfo {
            device_path: "/dev/vda".to_owned(),
            disk_id: "virtio-ASTRA-TARGET-01".to_owned(),
            model: "QEMU HARDDISK".to_owned(),
            serial: Some("ASTRA-TARGET-01".to_owned()),
            size_bytes: 12 * 1024 * 1024 * 1024,
            transport: "virtio".to_owned(),
            removable: false,
            read_only: false,
            is_live_media: false,
            mounted_partitions: Vec::new(),
            existing_partitions: Vec::new(),
        }
    }

    fn sample_plan(disk: &DiskInfo) -> InstallPlan {
        InstallPlan {
            version: PLAN_VERSION,
            language: "uk".to_owned(),
            locale: "uk_UA.UTF-8".to_owned(),
            keymap: "us,ua".to_owned(),
            console_keymap: "ua-utf".to_owned(),
            timezone: "Europe/Kyiv".to_owned(),
            hostname: "astra-test".to_owned(),
            disk: TargetDiskSpec {
                device_path: disk.device_path.clone(),
                expected_disk_id: disk.disk_id.clone(),
                expected_size_bytes: disk.size_bytes,
                expected_model: disk.model.clone(),
            },
            user: UserSpec {
                username: "danylo".to_owned(),
                full_name: "Danylo Test".to_owned(),
                admin: true,
            },
            source_image: None,
            alongside: None,
        }
    }

    fn fake_zoneinfo() -> TempDir {
        let dir = TempDir::new().unwrap();
        let kyiv = dir.path().join("Europe/Kyiv");
        fs::create_dir_all(kyiv.parent().unwrap()).unwrap();
        fs::write(kyiv, b"TZif2").unwrap();
        fs::write(dir.path().join("UTC"), b"TZif2").unwrap();
        dir
    }

    #[test]
    fn round_trips_plan_toml_and_validates() {
        let zones = fake_zoneinfo();
        let disk = sample_disk();
        let plan = sample_plan(&disk);

        let serialized = format_plan_toml(&plan);
        assert!(!serialized.contains("password"));
        let parsed = parse_plan_toml(&serialized).unwrap();
        assert_eq!(parsed, plan);

        let preview = validate_plan(&parsed, &[disk], zones.path()).unwrap();
        assert_eq!(preview.partitions.len(), 2);
        assert_eq!(preview.partitions[0].device_path, "/dev/vda1");
        assert_eq!(preview.partitions[1].device_path, "/dev/vda2");
    }

    #[test]
    fn rejects_invalid_plan_fields_and_disk_mismatch() {
        let zones = fake_zoneinfo();
        let mut disk = sample_disk();
        let mut plan = sample_plan(&disk);
        plan.language = "de".to_owned();
        plan.locale = "invalid".to_owned();
        plan.keymap = "us;rm -rf /".to_owned();
        plan.timezone = "../etc/passwd".to_owned();
        plan.hostname = "-bad-host".to_owned();
        plan.user.username = "astra".to_owned();
        plan.user.full_name = "Bad:Name".to_owned();
        disk.disk_id = "changed-id".to_owned();
        disk.is_live_media = true;

        let errs = validate_plan(&plan, &[disk], zones.path()).unwrap_err();
        assert!(
            errs.iter()
                .any(|e| matches!(e, ValidationError::InvalidLanguage(_)))
        );
        assert!(
            errs.iter()
                .any(|e| matches!(e, ValidationError::InvalidLocale(_)))
        );
        assert!(
            errs.iter()
                .any(|e| matches!(e, ValidationError::InvalidKeymap(_)))
        );
        assert!(
            errs.iter()
                .any(|e| matches!(e, ValidationError::InvalidTimezone(_)))
        );
        assert!(
            errs.iter()
                .any(|e| matches!(e, ValidationError::InvalidHostname(_)))
        );
        assert!(
            errs.iter()
                .any(|e| matches!(e, ValidationError::InvalidUsername(_)))
        );
        assert!(
            errs.iter()
                .any(|e| matches!(e, ValidationError::InvalidFullName))
        );
        assert!(
            errs.iter()
                .any(|e| matches!(e, ValidationError::DiskMismatch(_)))
        );
        assert!(
            errs.iter()
                .any(|e| matches!(e, ValidationError::DiskIneligible(_)))
        );
    }

    #[test]
    fn alongside_round_trips_without_downgrading_to_an_erase_plan() {
        use crate::alongside::PartitionIdentity;
        let disk = sample_disk();
        let mut plan = sample_plan(&disk);
        let efi = PartitionIdentity {
            uuid: "1234-5678".into(),
            part_uuid: "e1".into(),
            start: 2048,
            sectors: 1048576,
        };
        let mut existing = efi.clone();
        existing.part_uuid = "e2".into();
        existing.start = 1050624;
        existing.sectors = 200000000;
        plan.alongside = Some(AlongsidePlan {
            size_gib: 50,
            layout: AlongsideLayout {
                disk_uuid: "abc".into(),
                efi,
                existing,
            },
        });
        assert!(
            validate_plan(&plan, std::slice::from_ref(&disk), fake_zoneinfo().path())
                .unwrap_err()
                .contains(&ValidationError::UnsupportedVersion(PLAN_VERSION))
        );
        plan.version = ALONGSIDE_PLAN_VERSION;
        let encoded = format_plan_toml(&plan);
        assert_eq!(parse_plan_toml(&encoded).unwrap(), plan);
        let preview = preview_plan(&plan, &disk);
        assert_eq!(preview.partitions[1].number, 3);
        assert_eq!(preview.partitions[1].size_mib, Some(50 * 1024));
    }

    #[test]
    fn generates_fstab_and_locale_gen_correctly() {
        let fstab = generate_fstab("ABCD-1234", "1111-2222-3333");
        assert!(fstab.contains("UUID=1111-2222-3333\t/\text4"));
        assert!(fstab.contains("UUID=ABCD-1234\t/boot/efi\tvfat"));

        assert_eq!(
            generate_locale_gen_entries("en_US.UTF-8"),
            "en_US.UTF-8 UTF-8\n"
        );
        assert_eq!(
            generate_locale_gen_entries("uk_UA.UTF-8"),
            "en_US.UTF-8 UTF-8\nuk_UA.UTF-8 UTF-8\n"
        );
    }
}
