use crate::plan::{InstallPlan, format_plan_toml, toml_quote};
use crate::secret::SecretString;
use serde::Deserialize;
use std::fmt;
use thiserror::Error;

pub const MAX_WORKER_REQUEST_BYTES: usize = 64 * 1024;
const EVENT_PREFIX: &str = "ASTRA_EVENT";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallSecrets {
    pub user_password: SecretString,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum SecretValidationError {
    #[error("password must be at least 4 bytes")]
    TooShort,
    #[error("password contains disallowed control characters")]
    ControlCharacters,
}

pub fn validate_password(password: &SecretString) -> Result<(), SecretValidationError> {
    let raw = password.expose();
    if raw.len() < 4 {
        return Err(SecretValidationError::TooShort);
    }
    if raw.bytes().any(|b| b == 0 || b == b'\n' || b == b'\r') {
        return Err(SecretValidationError::ControlCharacters);
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkerRequest {
    pub plan: InstallPlan,
    pub secrets: InstallSecrets,
}

#[derive(Deserialize)]
struct RawSecrets {
    user_password: String,
}

#[derive(Deserialize)]
struct RawWorkerRequest {
    #[serde(flatten)]
    plan: InstallPlan,
    secrets: RawSecrets,
}

pub fn encode_worker_request(request: &WorkerRequest) -> String {
    let mut out = format_plan_toml(&request.plan);
    out.push_str("\n[secrets]\nuser_password = ");
    out.push_str(&toml_quote(request.secrets.user_password.expose()));
    out.push('\n');
    out
}

pub fn parse_worker_request(input: &str) -> Result<WorkerRequest, String> {
    if input.len() > MAX_WORKER_REQUEST_BYTES {
        return Err("worker request exceeds maximum allowed size".to_owned());
    }
    let raw: RawWorkerRequest = toml::from_str(input)
        .map_err(|err| format!("malformed worker request: {}", err.message()))?;
    let secrets = InstallSecrets {
        user_password: SecretString::new(raw.secrets.user_password),
    };
    validate_password(&secrets.user_password).map_err(|err| err.to_string())?;
    Ok(WorkerRequest {
        plan: raw.plan,
        secrets,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallStage {
    Preflight,
    Partition,
    Format,
    Mount,
    Extract,
    Configure,
    Mkinitcpio,
    Bootloader,
    Finalize,
}

impl InstallStage {
    pub fn as_slug(self) -> &'static str {
        match self {
            Self::Preflight => "preflight",
            Self::Partition => "partition",
            Self::Format => "format",
            Self::Mount => "mount",
            Self::Extract => "extract",
            Self::Configure => "configure",
            Self::Mkinitcpio => "mkinitcpio",
            Self::Bootloader => "bootloader",
            Self::Finalize => "finalize",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "preflight" => Some(Self::Preflight),
            "partition" => Some(Self::Partition),
            "format" => Some(Self::Format),
            "mount" => Some(Self::Mount),
            "extract" => Some(Self::Extract),
            "configure" => Some(Self::Configure),
            "mkinitcpio" => Some(Self::Mkinitcpio),
            "bootloader" => Some(Self::Bootloader),
            "finalize" => Some(Self::Finalize),
            _ => None,
        }
    }

    pub fn percent(self) -> u8 {
        match self {
            Self::Preflight => 5,
            Self::Partition => 10,
            Self::Format => 20,
            Self::Mount => 25,
            Self::Extract => 45,
            Self::Configure => 65,
            Self::Mkinitcpio => 80,
            Self::Bootloader => 92,
            Self::Finalize => 100,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiskWriteState {
    Untouched,
    ModifiedIncomplete,
    Installed,
}

impl DiskWriteState {
    pub fn as_slug(self) -> &'static str {
        match self {
            Self::Untouched => "untouched",
            Self::ModifiedIncomplete => "modified-incomplete",
            Self::Installed => "installed",
        }
    }

    pub fn from_slug(slug: &str) -> Option<Self> {
        match slug {
            "untouched" => Some(Self::Untouched),
            "modified-incomplete" => Some(Self::ModifiedIncomplete),
            "installed" => Some(Self::Installed),
            _ => None,
        }
    }
}

impl fmt::Display for DiskWriteState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_slug())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkerEvent {
    StageStarted {
        stage: InstallStage,
        percent: u8,
    },
    StageCompleted {
        stage: InstallStage,
        percent: u8,
    },
    Completed {
        disk: String,
        root_uuid: String,
        efi_uuid: String,
        machine_id: String,
    },
    Failed {
        stage: InstallStage,
        disk_state: DiskWriteState,
        message: String,
    },
}

pub fn format_worker_event(event: &WorkerEvent) -> String {
    match event {
        WorkerEvent::StageStarted { stage, percent } => {
            format!(
                "{EVENT_PREFIX}\tstage-started\t{}\t{percent}",
                stage.as_slug()
            )
        }
        WorkerEvent::StageCompleted { stage, percent } => {
            format!(
                "{EVENT_PREFIX}\tstage-completed\t{}\t{percent}",
                stage.as_slug()
            )
        }
        WorkerEvent::Completed {
            disk,
            root_uuid,
            efi_uuid,
            machine_id,
        } => {
            format!(
                "{EVENT_PREFIX}\tcompleted\t{}\t{}\t{}\t{}",
                sanitize_field(disk),
                sanitize_field(root_uuid),
                sanitize_field(efi_uuid),
                sanitize_field(machine_id)
            )
        }
        WorkerEvent::Failed {
            stage,
            disk_state,
            message,
        } => {
            format!(
                "{EVENT_PREFIX}\tfailed\t{}\t{}\t{}",
                stage.as_slug(),
                disk_state.as_slug(),
                sanitize_field(message)
            )
        }
    }
}

pub fn parse_worker_event(line: &str) -> Option<WorkerEvent> {
    let trimmed = line.trim_end_matches(['\r', '\n']);
    let mut fields = trimmed.split('\t');
    if fields.next()? != EVENT_PREFIX {
        return None;
    }
    match fields.next()? {
        "stage-started" => {
            let stage = InstallStage::from_slug(fields.next()?)?;
            let percent = fields.next()?.parse::<u8>().ok()?;
            Some(WorkerEvent::StageStarted { stage, percent })
        }
        "stage-completed" => {
            let stage = InstallStage::from_slug(fields.next()?)?;
            let percent = fields.next()?.parse::<u8>().ok()?;
            Some(WorkerEvent::StageCompleted { stage, percent })
        }
        "completed" => {
            let disk = fields.next()?.to_owned();
            let root_uuid = fields.next()?.to_owned();
            let efi_uuid = fields.next()?.to_owned();
            let machine_id = fields.next()?.to_owned();
            Some(WorkerEvent::Completed {
                disk,
                root_uuid,
                efi_uuid,
                machine_id,
            })
        }
        "failed" => {
            let stage = InstallStage::from_slug(fields.next()?)?;
            let disk_state = DiskWriteState::from_slug(fields.next()?)?;
            let message = fields.collect::<Vec<_>>().join(" ");
            Some(WorkerEvent::Failed {
                stage,
                disk_state,
                message,
            })
        }
        _ => None,
    }
}

fn sanitize_field(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' => ' ',
            other => other,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::{PLAN_VERSION, TargetDiskSpec, UserSpec};

    #[test]
    fn round_trips_worker_request_and_redacts_secret_debug() {
        let req = WorkerRequest {
            plan: InstallPlan {
                version: PLAN_VERSION,
                language: "en".to_owned(),
                locale: "en_US.UTF-8".to_owned(),
                keymap: "us".to_owned(),
                console_keymap: "us".to_owned(),
                timezone: "UTC".to_owned(),
                hostname: "astraos".to_owned(),
                disk: TargetDiskSpec {
                    device_path: "/dev/vda".to_owned(),
                    expected_disk_id: "virtio-1".to_owned(),
                    expected_size_bytes: 12 * 1024 * 1024 * 1024,
                    expected_model: "QEMU".to_owned(),
                },
                user: UserSpec {
                    username: "user1".to_owned(),
                    full_name: "User One".to_owned(),
                    admin: true,
                },
                source_image: None,
                alongside: None,
            },
            secrets: InstallSecrets {
                user_password: SecretString::new("pass\"with\\specials!"),
            },
        };

        assert!(!format!("{req:?}").contains("pass\"with"));
        let encoded = encode_worker_request(&req);
        let decoded = parse_worker_request(&encoded).unwrap();
        assert_eq!(decoded.plan, req.plan);
        assert_eq!(
            decoded.secrets.user_password.expose(),
            "pass\"with\\specials!"
        );
    }

    #[test]
    fn round_trips_worker_events() {
        let events = [
            WorkerEvent::StageStarted {
                stage: InstallStage::Extract,
                percent: 45,
            },
            WorkerEvent::StageCompleted {
                stage: InstallStage::Extract,
                percent: 45,
            },
            WorkerEvent::Completed {
                disk: "/dev/vda".to_owned(),
                root_uuid: "uuid-root".to_owned(),
                efi_uuid: "uuid-efi".to_owned(),
                machine_id: "0123456789abcdef0123456789abcdef".to_owned(),
            },
            WorkerEvent::Failed {
                stage: InstallStage::Extract,
                disk_state: DiskWriteState::ModifiedIncomplete,
                message: "injected\tfailure\nline".to_owned(),
            },
        ];

        for event in events {
            let line = format_worker_event(&event);
            let parsed = parse_worker_event(&line).unwrap();
            match (&event, &parsed) {
                (
                    WorkerEvent::Failed {
                        stage: s1,
                        disk_state: d1,
                        ..
                    },
                    WorkerEvent::Failed {
                        stage: s2,
                        disk_state: d2,
                        message: m2,
                    },
                ) => {
                    assert_eq!(s1, s2);
                    assert_eq!(d1, d2);
                    assert_eq!(m2, "injected failure line");
                }
                _ => assert_eq!(event, parsed),
            }
        }
    }

    #[test]
    fn parse_worker_request_errors_never_leak_secret_line() {
        let malformed = "[secrets]\nuser_password = \"SuperSecret!42\n";
        let err = parse_worker_request(malformed).unwrap_err();
        assert!(
            !err.contains("SuperSecret!42"),
            "TOML parse error must not include plaintext secret: {err}"
        );
    }
}
