mod gui;

use astra_i18n::Messages;
use astra_install_core::{
    ALONGSIDE_PLAN_VERSION, AlongsideLayout, AlongsidePlan, DiskInfo, DiskRejectReason,
    DiskWriteState, InstallPlan, InstallPreview, InstallSecrets, InstallStage, SecretString,
    TargetDiskSpec, UserSpec, WorkerEvent, WorkerRequest, check_disk_eligibility,
    default_console_keymap, default_keymap_for_language, default_locale_for_language,
    discover_disks, encode_worker_request, format_disks_toml, format_size_gib, parse_plan_toml,
    parse_worker_event, validate_password, validate_plan,
};
use std::fs::{self, File};
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::fd::FromRawFd;
use std::path::Path;
use std::process::{Command, ExitCode, Stdio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiskFormat {
    Text,
    Toml,
}

#[derive(Debug, Clone)]
enum PasswordSource {
    Prompt,
    Stdin,
    Fd(i32),
}

#[derive(Default)]
struct PlanArgs {
    plan_file: Option<String>,
    disk: Option<String>,
    language: Option<String>,
    locale: Option<String>,
    keymap: Option<String>,
    console_keymap: Option<String>,
    timezone: Option<String>,
    hostname: Option<String>,
    username: Option<String>,
    full_name: Option<String>,
    source_image: Option<String>,
    alongside_gib: Option<u64>,
    admin: bool,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return gui::run_cli(&[]);
    }
    if matches!(args[0].as_str(), "-h" | "--help" | "help") {
        print_usage();
        return ExitCode::SUCCESS;
    }

    match args[0].as_str() {
        "gui" => gui::run_cli(&args[1..]),
        first if first.starts_with("--") => gui::run_cli(&args),
        "disks" => cmd_disks(&args[1..]),
        "preview" => cmd_preview(&args[1..]),
        "install" => cmd_install(&args[1..]),
        other => {
            eprintln!("unknown subcommand: {other}");
            print_usage();
            ExitCode::from(1)
        }
    }
}

fn print_usage() {
    println!(
        "astra-installer [gui|disks|preview|install] [options]\n\n\
         Subcommands:\n\
         \t(default) Launch graphical installation wizard\n\
         \tgui [--locale en|uk|ru] [--theme light|dark] [--mock-disks] [--snapshot FILE]\n\
         \tdisks [--format text|toml]\n\
         \tpreview [--plan FILE | --disk DEV --username USER [--alongside-gib GIB] ...]\n\
         \tinstall [--plan FILE | --disk DEV --username USER [--alongside-gib GIB] ...] [--yes] [--password-fd N | --password-stdin]"
    );
}

fn cmd_disks(args: &[String]) -> ExitCode {
    let mut format = DiskFormat::Text;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--format" => {
                let Some(val) = args.get(i + 1) else {
                    eprintln!("missing value for --format");
                    return ExitCode::from(1);
                };
                format = match val.as_str() {
                    "text" => DiskFormat::Text,
                    "toml" => DiskFormat::Toml,
                    other => {
                        eprintln!("unsupported format: {other}");
                        return ExitCode::from(1);
                    }
                };
                i += 2;
            }
            other => {
                eprintln!("unknown flag for disks: {other}");
                return ExitCode::from(1);
            }
        }
    }

    let disks = match discover_disks() {
        Ok(d) => d,
        Err(err) => {
            eprintln!("failed to discover disks: {err}");
            return ExitCode::from(1);
        }
    };

    match format {
        DiskFormat::Toml => print!("{}", format_disks_toml(&disks)),
        DiskFormat::Text => {
            let messages = Messages::from_environment();
            for disk in &disks {
                let eligibility = check_disk_eligibility(disk);
                let status = if eligibility.is_eligible() {
                    "eligible".to_owned()
                } else {
                    let reasons: Vec<String> = eligibility
                        .reasons()
                        .iter()
                        .map(|r| reject_reason_label(&messages, r))
                        .collect();
                    format!("ineligible ({})", reasons.join(", "))
                };
                println!(
                    "{}\t{}\t{}\t{}\t{}",
                    disk.device_path,
                    format_size_gib(disk.size_bytes),
                    disk.model,
                    disk.disk_id,
                    status
                );
            }
        }
    }
    ExitCode::SUCCESS
}

fn cmd_preview(args: &[String]) -> ExitCode {
    let plan_args = match parse_plan_flags(args, false) {
        Ok((p, _, _)) => p,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(1);
        }
    };

    let disks = match discover_disks() {
        Ok(d) => d,
        Err(err) => {
            eprintln!("failed to discover disks: {err}");
            return ExitCode::from(1);
        }
    };

    let (plan, preview) =
        match build_and_validate_plan(&plan_args, &disks, Path::new("/usr/share/zoneinfo")) {
            Ok(pair) => pair,
            Err(exit) => return exit,
        };

    let messages = Messages::new(&plan.language);
    print_preview(&messages, &plan, &preview);
    ExitCode::SUCCESS
}

fn cmd_install(args: &[String]) -> ExitCode {
    let disks = match discover_disks() {
        Ok(d) => d,
        Err(err) => {
            eprintln!("failed to discover disks: {err}");
            return ExitCode::from(1);
        }
    };
    let mut stdin = io::stdin().lock();
    let mut stdout = io::stdout().lock();
    cmd_install_with(
        args,
        &disks,
        Path::new("/usr/share/zoneinfo"),
        None,
        &mut stdin,
        &mut stdout,
    )
}

fn cmd_install_with(
    args: &[String],
    disks: &[DiskInfo],
    zoneinfo_dir: &Path,
    worker_override: Option<&Path>,
    input: &mut dyn BufRead,
    output: &mut dyn Write,
) -> ExitCode {
    let (plan_args, auto_yes, password_source) = match parse_plan_flags(args, true) {
        Ok(v) => v,
        Err(msg) => {
            eprintln!("{msg}");
            return ExitCode::from(1);
        }
    };

    if matches!(password_source, PasswordSource::Stdin) && !auto_yes {
        eprintln!("--password-stdin requires --yes so stdin is not reused for confirmation");
        return ExitCode::from(1);
    }

    let (plan, preview) = match build_and_validate_plan(&plan_args, disks, zoneinfo_dir) {
        Ok(pair) => pair,
        Err(exit) => return exit,
    };

    let messages = Messages::new(&plan.language);
    write_preview(output, &messages, &preview);

    if !auto_yes {
        let key = if plan.alongside.is_some() {
            "installer-alongside-confirm-prompt"
        } else {
            "installer-confirm-prompt"
        };
        let _ = write!(output, "{} ", messages.get(key));
        let _ = output.flush();
        let mut reply = String::new();
        let read_ok = input.read_line(&mut reply).is_ok();
        let confirmed = read_ok && reply.trim().eq_ignore_ascii_case("yes");
        if !confirmed {
            let state = disk_state_label(&messages, DiskWriteState::Untouched);
            let _ = writeln!(
                output,
                "{}",
                messages.get_with_args("installer-cancelled", &[("state", &state)])
            );
            let _ = writeln!(output, "disk_state=untouched");
            return ExitCode::from(2);
        }
    }

    let password = match read_password(&password_source, input) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("{err}");
            let _ = writeln!(output, "disk_state=untouched");
            return ExitCode::from(1);
        }
    };

    let request = WorkerRequest {
        plan: plan.clone(),
        secrets: InstallSecrets {
            user_password: password,
        },
    };
    let encoded_request = encode_worker_request(&request);

    execute_worker(&messages, &plan, encoded_request, worker_override, output)
}

fn parse_plan_flags(
    args: &[String],
    allow_install_flags: bool,
) -> Result<(PlanArgs, bool, PasswordSource), String> {
    let mut plan = PlanArgs {
        admin: true,
        ..PlanArgs::default()
    };
    let mut auto_yes = false;
    let mut password_source = PasswordSource::Prompt;
    let mut password_set = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--plan" => {
                plan.plan_file = Some(take_value(args, &mut i, "--plan")?);
            }
            "--disk" => {
                plan.disk = Some(take_value(args, &mut i, "--disk")?);
            }
            "--alongside-gib" => {
                let raw = take_value(args, &mut i, "--alongside-gib")?;
                plan.alongside_gib = Some(raw.parse().map_err(|_| "invalid --alongside-gib")?);
            }
            "--language" => {
                plan.language = Some(take_value(args, &mut i, "--language")?);
            }
            "--locale" => {
                plan.locale = Some(take_value(args, &mut i, "--locale")?);
            }
            "--keymap" => {
                plan.keymap = Some(take_value(args, &mut i, "--keymap")?);
            }
            "--console-keymap" => {
                plan.console_keymap = Some(take_value(args, &mut i, "--console-keymap")?);
            }
            "--timezone" => {
                plan.timezone = Some(take_value(args, &mut i, "--timezone")?);
            }
            "--hostname" => {
                plan.hostname = Some(take_value(args, &mut i, "--hostname")?);
            }
            "--username" => {
                plan.username = Some(take_value(args, &mut i, "--username")?);
            }
            "--full-name" => {
                plan.full_name = Some(take_value(args, &mut i, "--full-name")?);
            }
            "--source-image" => {
                plan.source_image = Some(take_value(args, &mut i, "--source-image")?);
            }
            "--non-admin" => {
                plan.admin = false;
                i += 1;
            }
            "--yes" if allow_install_flags => {
                auto_yes = true;
                i += 1;
            }
            "--password-stdin" if allow_install_flags => {
                if password_set {
                    return Err("only one password input source may be specified".to_owned());
                }
                password_source = PasswordSource::Stdin;
                password_set = true;
                i += 1;
            }
            "--password-fd" if allow_install_flags => {
                if password_set {
                    return Err("only one password input source may be specified".to_owned());
                }
                let raw = take_value(args, &mut i, "--password-fd")?;
                let fd: i32 = raw
                    .parse()
                    .map_err(|_| format!("invalid --password-fd value: {raw}"))?;
                if fd < 0 {
                    return Err(format!("invalid --password-fd value: {fd}"));
                }
                password_source = PasswordSource::Fd(fd);
                password_set = true;
                continue;
            }
            "--password" => {
                return Err(
                    "--password CLI argument is forbidden; use --password-fd, --password-stdin, or interactive prompt"
                        .to_owned(),
                );
            }
            other => return Err(format!("unknown flag: {other}")),
        }
    }
    Ok((plan, auto_yes, password_source))
}

fn take_value(args: &[String], index: &mut usize, flag: &str) -> Result<String, String> {
    let val = args
        .get(*index + 1)
        .ok_or_else(|| format!("missing value for {flag}"))?
        .clone();
    *index += 2;
    Ok(val)
}

fn build_and_validate_plan(
    args: &PlanArgs,
    disks: &[DiskInfo],
    zoneinfo_dir: &Path,
) -> Result<(InstallPlan, InstallPreview), ExitCode> {
    let plan = if let Some(path) = &args.plan_file {
        if args.alongside_gib.is_some() {
            eprintln!("--alongside-gib cannot override the layout in --plan");
            return Err(ExitCode::from(1));
        }
        let content = match fs::read_to_string(path) {
            Ok(c) => c,
            Err(err) => {
                eprintln!("failed to read plan {path}: {err}");
                return Err(ExitCode::from(1));
            }
        };
        match parse_plan_toml(&content) {
            Ok(p) => p,
            Err(err) => {
                eprintln!("invalid plan TOML in {path}: {err}");
                return Err(ExitCode::from(1));
            }
        }
    } else {
        let Some(disk_dev) = args.disk.as_ref() else {
            eprintln!("either --plan or --disk is required");
            return Err(ExitCode::from(1));
        };
        let Some(username) = args.username.as_ref() else {
            eprintln!("either --plan or --username is required");
            return Err(ExitCode::from(1));
        };
        let language = args.language.clone().unwrap_or_else(|| "en".to_owned());
        let locale = args
            .locale
            .clone()
            .unwrap_or_else(|| default_locale_for_language(&language).to_owned());
        let keymap = args
            .keymap
            .clone()
            .unwrap_or_else(|| default_keymap_for_language(&language).to_owned());
        let console_keymap = args
            .console_keymap
            .clone()
            .unwrap_or_else(|| default_console_keymap(&keymap).to_owned());
        let timezone = args.timezone.clone().unwrap_or_else(|| "UTC".to_owned());
        let hostname = args
            .hostname
            .clone()
            .unwrap_or_else(|| "astraos".to_owned());
        let full_name = args.full_name.clone().unwrap_or_else(|| username.clone());

        let matched = disks.iter().find(|d| d.device_path == *disk_dev);
        let disk_spec = match matched {
            Some(disk) => TargetDiskSpec {
                device_path: disk.device_path.clone(),
                expected_disk_id: disk.disk_id.clone(),
                expected_size_bytes: disk.size_bytes,
                expected_model: disk.model.clone(),
            },
            None => {
                eprintln!("target disk not found: {disk_dev}");
                return Err(ExitCode::from(1));
            }
        };

        let alongside = match args.alongside_gib {
            Some(size_gib) => {
                let Some(layout) = AlongsideLayout::inspect(disk_dev) else {
                    let messages = Messages::new(&language);
                    eprintln!("{}", messages.get("installer-alongside-unavailable"));
                    return Err(ExitCode::from(1));
                };
                Some(AlongsidePlan { size_gib, layout })
            }
            None => None,
        };
        InstallPlan {
            version: if alongside.is_some() {
                ALONGSIDE_PLAN_VERSION
            } else {
                astra_install_core::plan::PLAN_VERSION
            },
            language,
            locale,
            keymap,
            console_keymap,
            timezone,
            hostname,
            disk: disk_spec,
            user: UserSpec {
                username: username.clone(),
                full_name,
                admin: args.admin,
            },
            source_image: args.source_image.clone(),
            alongside,
        }
    };

    match validate_plan(&plan, disks, zoneinfo_dir) {
        Ok(preview) => Ok((plan, preview)),
        Err(errors) => {
            let messages = Messages::new(&plan.language);
            for err in errors {
                eprintln!("{}", format_validation_error(&messages, &err));
            }
            Err(ExitCode::from(1))
        }
    }
}

fn print_preview(messages: &Messages, _plan: &InstallPlan, preview: &InstallPreview) {
    let mut stdout = io::stdout().lock();
    write_preview(&mut stdout, messages, preview);
}

fn write_preview(output: &mut dyn Write, messages: &Messages, preview: &InstallPreview) {
    let _ = writeln!(output, "{}", messages.get("installer-preview-title"));
    let _ = writeln!(
        output,
        "{}",
        messages.get_with_args(
            "installer-target-disk",
            &[
                ("device", &preview.target.device_path),
                ("model", &preview.target.model),
                ("size", &preview.summary_size),
                ("disk-id", &preview.target.disk_id),
            ]
        )
    );
    let _ = writeln!(output, "{}", messages.get("installer-partitions-header"));
    if let Some(text) = alongside_warning(messages, preview) {
        let _ = writeln!(output, "  {text}");
        return;
    }
    let _ = writeln!(output, "  {}", messages.get("installer-partition-efi"));
    let _ = writeln!(output, "  {}", messages.get("installer-partition-root"));
    let _ = writeln!(
        output,
        "{}",
        messages.get_with_args(
            "installer-erase-warning",
            &[
                ("device", &preview.target.device_path),
                ("model", &preview.target.model),
                ("size", &preview.summary_size),
                ("disk-id", &preview.target.disk_id),
            ]
        )
    );
}

fn alongside_warning(messages: &Messages, preview: &InstallPreview) -> Option<String> {
    let plan = preview.alongside.as_ref()?;
    let disk = &preview.target.device_path;
    Some(messages.get_with_args(
        "installer-alongside-warning",
        &[
            ("device", &astra_install_core::partition_path(disk, 2)),
            ("size", &plan.size_gib.to_string()),
            ("root", &astra_install_core::partition_path(disk, 3)),
            ("efi", &astra_install_core::partition_path(disk, 1)),
        ],
    ))
}

fn read_password(source: &PasswordSource, input: &mut dyn BufRead) -> Result<SecretString, String> {
    let raw = match source {
        PasswordSource::Fd(fd) => {
            if *fd <= 2 {
                return Err(format!(
                    "--password-fd must be greater than 2 (got {fd}); use --password-stdin for stdin"
                ));
            }
            let mut file = unsafe { File::from_raw_fd(*fd) };
            let mut text = String::new();
            file.read_to_string(&mut text)
                .map_err(|e| format!("failed reading password from fd {fd}: {e}"))?;
            text.trim_end_matches(['\r', '\n']).to_owned()
        }
        PasswordSource::Stdin => {
            let mut line = String::new();
            input
                .read_line(&mut line)
                .map_err(|e| format!("failed reading password from stdin: {e}"))?;
            line.trim_end_matches(['\r', '\n']).to_owned()
        }
        PasswordSource::Prompt => read_password_prompt()?,
    };
    let secret = SecretString::new(raw);
    validate_password(&secret).map_err(|e| e.to_string())?;
    Ok(secret)
}

fn read_password_prompt() -> Result<String, String> {
    eprint!("Password for new user: ");
    let _ = io::stderr().flush();
    let fd = libc::STDIN_FILENO;
    let is_tty = unsafe { libc::isatty(fd) } == 1;
    let mut orig: libc::termios = unsafe { std::mem::zeroed() };
    if is_tty && unsafe { libc::tcgetattr(fd, &mut orig) } == 0 {
        let mut no_echo = orig;
        no_echo.c_lflag &= !libc::ECHO;
        unsafe {
            libc::tcsetattr(fd, libc::TCSANOW, &no_echo);
        }
    }
    let mut line = String::new();
    let read_res = io::stdin().read_line(&mut line);
    if is_tty {
        unsafe {
            libc::tcsetattr(fd, libc::TCSANOW, &orig);
        }
        eprintln!();
    }
    read_res.map_err(|e| format!("failed reading password: {e}"))?;
    Ok(line.trim_end_matches(['\r', '\n']).to_owned())
}

fn execute_worker(
    messages: &Messages,
    plan: &InstallPlan,
    mut encoded_request: String,
    worker_override: Option<&Path>,
    output: &mut dyn Write,
) -> ExitCode {
    let wipe_secret = |s: &mut String| {
        // SAFETY: writing 0x00 bytes preserves valid UTF-8 before immediate `clear()`.
        unsafe {
            for byte in s.as_bytes_mut() {
                std::ptr::write_volatile(byte, 0);
            }
        }
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
        s.clear();
    };
    let mut cmd = if let Some(path) = worker_override {
        Command::new(path)
    } else if let Ok(custom) = std::env::var("ASTRA_INSTALL_WORKER")
        && !custom.is_empty()
    {
        Command::new(custom)
    } else if unsafe { libc::geteuid() } == 0 {
        Command::new("/usr/bin/astra-install-worker")
    } else {
        let mut sudo = Command::new("sudo");
        sudo.args(["-n", "/usr/bin/astra-install-worker"]);
        sudo
    };

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            wipe_secret(&mut encoded_request);
            eprintln!("failed to launch installer worker: {err}");
            let _ = writeln!(output, "disk_state=untouched");
            return ExitCode::from(1);
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let write_res = stdin.write_all(encoded_request.as_bytes());
        drop(stdin);
        if let Err(err) = write_res {
            eprintln!("failed to send installation request to worker: {err}");
        }
    }
    wipe_secret(&mut encoded_request);

    let mut final_event: Option<WorkerEvent> = None;
    let mut reached_destructive_stage = false;
    if let Some(stdout) = child.stdout.take() {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            if let Some(event) = parse_worker_event(&line) {
                match &event {
                    WorkerEvent::StageStarted { stage, percent } => {
                        if *stage != InstallStage::Preflight {
                            reached_destructive_stage = true;
                        }
                        let _ = writeln!(
                            output,
                            "[{percent:3}%] {}",
                            messages.get(&format!("installer-stage-{}", stage.as_slug()))
                        );
                    }
                    WorkerEvent::StageCompleted { .. } => {}
                    WorkerEvent::Completed { .. } | WorkerEvent::Failed { .. } => {
                        final_event = Some(event);
                    }
                }
            }
        }
    }

    let status = child.wait();
    match final_event {
        Some(WorkerEvent::Completed {
            disk,
            root_uuid,
            efi_uuid,
            machine_id,
        }) => {
            let state = disk_state_label(messages, DiskWriteState::Installed);
            let _ = writeln!(
                output,
                "{}",
                messages.get_with_args(
                    "installer-completed",
                    &[("device", &disk), ("state", &state)]
                )
            );
            let _ = writeln!(output, "disk_state=installed");
            let _ = writeln!(output, "machine_id={machine_id}");
            let _ = writeln!(output, "root_uuid={root_uuid}");
            let _ = writeln!(output, "efi_uuid={efi_uuid}");
            ExitCode::SUCCESS
        }
        Some(WorkerEvent::Failed {
            stage,
            disk_state,
            message,
        }) => {
            let state = disk_state_label(messages, disk_state);
            let stage_name = stage_label(messages, stage);
            let _ = writeln!(
                output,
                "{}",
                messages.get_with_args(
                    "installer-failed",
                    &[
                        ("stage", &stage_name),
                        ("error", &message),
                        ("state", &state),
                    ]
                )
            );
            let _ = writeln!(output, "disk_state={}", disk_state.as_slug());
            ExitCode::from(1)
        }
        None => {
            let code = status.map_or(1, |s| s.code().unwrap_or(1));
            let disk_state = if reached_destructive_stage {
                DiskWriteState::ModifiedIncomplete
            } else {
                DiskWriteState::Untouched
            };
            let _ = writeln!(
                output,
                "installer worker terminated unexpectedly on {} (exit {code})",
                plan.disk.device_path
            );
            let _ = writeln!(output, "disk_state={}", disk_state.as_slug());
            ExitCode::from(1)
        }
        _ => ExitCode::from(1),
    }
}

pub(crate) fn disk_state_label(messages: &Messages, state: DiskWriteState) -> String {
    messages.get(&format!("installer-disk-state-{}", state.as_slug()))
}

pub(crate) fn stage_label(messages: &Messages, stage: InstallStage) -> String {
    messages.get(&format!("installer-stage-{}", stage.as_slug()))
}

pub(crate) fn reject_reason_label(messages: &Messages, reason: &DiskRejectReason) -> String {
    messages.get(&format!("installer-reject-{}", reason.as_code()))
}

pub(crate) fn format_validation_error(
    messages: &Messages,
    err: &astra_install_core::ValidationError,
) -> String {
    use astra_install_core::ValidationError as E;
    match err {
        E::InvalidLanguage(v) => {
            messages.get_with_args("installer-err-invalid-language", &[("value", v)])
        }
        E::InvalidLocale(v) => {
            messages.get_with_args("installer-err-invalid-locale", &[("value", v)])
        }
        E::InvalidKeymap(v) => {
            messages.get_with_args("installer-err-invalid-keymap", &[("value", v)])
        }
        E::InvalidTimezone(v) => {
            messages.get_with_args("installer-err-invalid-timezone", &[("value", v)])
        }
        E::InvalidHostname(v) => {
            messages.get_with_args("installer-err-invalid-hostname", &[("value", v)])
        }
        E::InvalidUsername(v) => {
            messages.get_with_args("installer-err-invalid-username", &[("value", v)])
        }
        E::InvalidFullName => messages.get("installer-err-invalid-fullname"),
        E::DiskNotFound(v) => {
            messages.get_with_args("installer-err-disk-not-found", &[("device", v)])
        }
        E::DiskMismatch(v) => {
            messages.get_with_args("installer-err-disk-mismatch", &[("device", v)])
        }
        E::AlongsideLayout => messages.get("installer-alongside-unavailable"),
        E::AlongsideSize => messages.get("installer-alongside-invalid-size"),
        E::DiskIneligible(v) => {
            messages.get_with_args("installer-err-disk-ineligible", &[("reason", v)])
        }
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::os::unix::fs::PermissionsExt;
    use tempfile::TempDir;

    fn test_disk() -> DiskInfo {
        DiskInfo {
            device_path: "/dev/vda".to_owned(),
            disk_id: "virtio-TEST-01".to_owned(),
            model: "QEMU HARDDISK".to_owned(),
            serial: Some("TEST-01".to_owned()),
            size_bytes: 12 * 1024 * 1024 * 1024,
            transport: "virtio".to_owned(),
            removable: false,
            read_only: false,
            is_live_media: false,
            mounted_partitions: Vec::new(),
            existing_partitions: Vec::new(),
        }
    }

    fn setup_zoneinfo() -> TempDir {
        let dir = TempDir::new().unwrap();
        fs::write(dir.path().join("UTC"), b"TZif2").unwrap();
        dir
    }

    fn write_mock_worker(dir: &Path, script: &str) -> std::path::PathBuf {
        let path = dir.join("mock-worker.sh");
        fs::write(&path, script).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        path
    }

    fn make_pipe_with_secret(secret: &str) -> i32 {
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        let read_fd = fds[0];
        let mut write_file = unsafe { File::from_raw_fd(fds[1]) };
        write_file.write_all(secret.as_bytes()).unwrap();
        drop(write_file);
        read_fd
    }

    #[test]
    fn rejects_cli_password_flag() {
        let args = vec![
            "--disk".to_owned(),
            "/dev/vda".to_owned(),
            "--password".to_owned(),
            "secret".to_owned(),
        ];
        let err = parse_plan_flags(&args, true).err().unwrap();
        assert!(err.contains("forbidden"));
    }

    #[test]
    fn parses_password_fd_flag() {
        let args = vec![
            "--disk".to_owned(),
            "/dev/vda".to_owned(),
            "--username".to_owned(),
            "danylo".to_owned(),
            "--password-fd".to_owned(),
            "3".to_owned(),
            "--yes".to_owned(),
        ];
        let (plan, auto_yes, pw) = parse_plan_flags(&args, true).unwrap();
        assert_eq!(plan.disk.as_deref(), Some("/dev/vda"));
        assert_eq!(plan.username.as_deref(), Some("danylo"));
        assert!(auto_yes);
        assert!(matches!(pw, PasswordSource::Fd(3)));
    }

    #[test]
    fn cancels_before_invoking_worker_and_reports_untouched() {
        let zones = setup_zoneinfo();
        let tmp = TempDir::new().unwrap();
        let marker = tmp.path().join("worker-ran");
        let worker = write_mock_worker(
            tmp.path(),
            &format!("#!/bin/sh\ntouch {}\n", marker.display()),
        );
        let fd = make_pipe_with_secret("hunter2");
        let args = vec![
            "--disk".to_owned(),
            "/dev/vda".to_owned(),
            "--username".to_owned(),
            "danylo".to_owned(),
            "--password-fd".to_owned(),
            fd.to_string(),
        ];
        let mut input = Cursor::new(b"n\n".to_vec());
        let mut output = Vec::new();
        let code = cmd_install_with(
            &args,
            &[test_disk()],
            zones.path(),
            Some(&worker),
            &mut input,
            &mut output,
        );
        unsafe { libc::close(fd) };
        assert_eq!(code, ExitCode::from(2));
        assert!(!marker.exists(), "worker must not run when cancelled");
        let text = String::from_utf8(output).unwrap();
        assert!(text.contains("disk_state=untouched"));
    }

    #[test]
    fn pipes_password_fd_to_worker_without_exposing_secret() {
        let zones = setup_zoneinfo();
        let tmp = TempDir::new().unwrap();
        let captured = tmp.path().join("stdin.txt");
        let worker = write_mock_worker(
            tmp.path(),
            &format!(
                "#!/bin/sh\n\
                 cat > {}\n\
                 printf 'ASTRA_EVENT\\tstage-started\\tpreflight\\t5\\n'\n\
                 printf 'ASTRA_EVENT\\tcompleted\\t/dev/vda\\troot-uuid\\tefi-uuid\\t0123456789abcdef0123456789abcdef\\n'\n",
                captured.display()
            ),
        );
        let secret = "AstraSecret!99";
        let fd = make_pipe_with_secret(secret);
        let args = vec![
            "--disk".to_owned(),
            "/dev/vda".to_owned(),
            "--username".to_owned(),
            "danylo".to_owned(),
            "--password-fd".to_owned(),
            fd.to_string(),
            "--yes".to_owned(),
        ];
        let mut input = Cursor::new(Vec::new());
        let mut output = Vec::new();
        let code = cmd_install_with(
            &args,
            &[test_disk()],
            zones.path(),
            Some(&worker),
            &mut input,
            &mut output,
        );
        assert_eq!(code, ExitCode::SUCCESS);
        let out_text = String::from_utf8(output).unwrap();
        assert!(!out_text.contains(secret));
        assert!(out_text.contains("disk_state=installed"));
        let worker_stdin = fs::read_to_string(&captured).unwrap();
        assert!(worker_stdin.contains(secret));
    }

    #[test]
    fn reports_modified_incomplete_on_worker_failure() {
        let zones = setup_zoneinfo();
        let tmp = TempDir::new().unwrap();
        let worker = write_mock_worker(
            tmp.path(),
            "#!/bin/sh\n\
             cat >/dev/null\n\
             printf 'ASTRA_EVENT\\tstage-started\\textract\\t45\\n'\n\
             printf 'ASTRA_EVENT\\tfailed\\textract\\tmodified-incomplete\\tinjected extract error\\n'\n\
             exit 1\n",
        );
        let fd = make_pipe_with_secret("AstraSecret!99");
        let args = vec![
            "--disk".to_owned(),
            "/dev/vda".to_owned(),
            "--username".to_owned(),
            "danylo".to_owned(),
            "--password-fd".to_owned(),
            fd.to_string(),
            "--yes".to_owned(),
        ];
        let mut input = Cursor::new(Vec::new());
        let mut output = Vec::new();
        let code = cmd_install_with(
            &args,
            &[test_disk()],
            zones.path(),
            Some(&worker),
            &mut input,
            &mut output,
        );
        assert_eq!(code, ExitCode::from(1));
        let out_text = String::from_utf8(output).unwrap();
        assert!(out_text.contains("disk_state=modified-incomplete"));
        assert!(out_text.contains("injected extract error"));
    }

    #[test]
    fn reports_untouched_when_worker_exits_before_destructive_stage() {
        let zones = setup_zoneinfo();
        let tmp = TempDir::new().unwrap();
        let worker = write_mock_worker(tmp.path(), "#!/bin/sh\nexit 1\n");
        let fd = make_pipe_with_secret("AstraSecret!99");
        let args = vec![
            "--disk".to_owned(),
            "/dev/vda".to_owned(),
            "--username".to_owned(),
            "danylo".to_owned(),
            "--password-fd".to_owned(),
            fd.to_string(),
            "--yes".to_owned(),
        ];
        let mut input = Cursor::new(Vec::new());
        let mut output = Vec::new();
        let code = cmd_install_with(
            &args,
            &[test_disk()],
            zones.path(),
            Some(&worker),
            &mut input,
            &mut output,
        );
        assert_eq!(code, ExitCode::from(1));
        let out_text = String::from_utf8(output).unwrap();
        assert!(out_text.contains("disk_state=untouched"));
    }

    #[test]
    fn resolves_all_installer_enums_across_locales() {
        let reasons = [
            DiskRejectReason::TooSmall,
            DiskRejectReason::IsLiveMedia,
            DiskRejectReason::ReadOnly,
            DiskRejectReason::HasMountedPartitions,
        ];
        let stages = [
            InstallStage::Preflight,
            InstallStage::Partition,
            InstallStage::Format,
            InstallStage::Mount,
            InstallStage::Extract,
            InstallStage::Configure,
            InstallStage::Mkinitcpio,
            InstallStage::Bootloader,
            InstallStage::Finalize,
        ];
        let states = [
            DiskWriteState::Untouched,
            DiskWriteState::ModifiedIncomplete,
            DiskWriteState::Installed,
        ];

        for locale in ["en", "uk", "ru"] {
            let messages = Messages::new(locale);
            for reason in &reasons {
                let text = reject_reason_label(&messages, reason);
                assert!(!text.starts_with("installer-"), "{locale}: {text}");
            }
            for stage in stages {
                let text = stage_label(&messages, stage);
                assert!(!text.starts_with("installer-"), "{locale}: {text}");
            }
            for state in states {
                let text = disk_state_label(&messages, state);
                assert!(!text.starts_with("installer-"), "{locale}: {text}");
            }
        }
    }
}
