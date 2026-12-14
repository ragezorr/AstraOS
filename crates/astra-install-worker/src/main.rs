mod alongside;
mod mounts;
mod steps;

use astra_install_core::{
    DiskWriteState, InstallStage, MAX_WORKER_REQUEST_BYTES, WorkerEvent, format_worker_event,
    parse_worker_request,
};
use std::io::{self, Read, Write};
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};

static INTERRUPTED: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_signal(_sig: libc::c_int) {
    INTERRUPTED.store(true, Ordering::SeqCst);
}

fn install_signal_handlers() {
    unsafe {
        libc::signal(
            libc::SIGINT,
            handle_signal as *const () as libc::sighandler_t,
        );
        libc::signal(
            libc::SIGTERM,
            handle_signal as *const () as libc::sighandler_t,
        );
    }
}

fn emit(event: &WorkerEvent) {
    let mut stdout = io::stdout().lock();
    let _ = writeln!(stdout, "{}", format_worker_event(event));
    let _ = stdout.flush();
}

fn read_bounded_stdin() -> Result<String, String> {
    let mut buf = Vec::new();
    let stdin = io::stdin();
    let mut limited = stdin.lock().take((MAX_WORKER_REQUEST_BYTES + 1) as u64);
    limited
        .read_to_end(&mut buf)
        .map_err(|e| format!("failed reading worker stdin: {e}"))?;
    if buf.len() > MAX_WORKER_REQUEST_BYTES {
        return Err("worker input exceeds 64 KiB limit".to_owned());
    }
    String::from_utf8(buf).map_err(|e| format!("worker input is not valid UTF-8: {e}"))
}

fn check_abort(fail_stage: Option<&str>, stage: InstallStage) -> Result<(), String> {
    if INTERRUPTED.load(Ordering::SeqCst) {
        return Err("installation interrupted by signal".to_owned());
    }
    if fail_stage == Some(stage.as_slug()) {
        return Err(format!(
            "injected test failure at stage {}",
            stage.as_slug()
        ));
    }
    Ok(())
}

fn run_stage<F>(
    stage: InstallStage,
    disk_state: DiskWriteState,
    fail_stage: Option<&str>,
    action: F,
) -> Result<(), ()>
where
    F: FnOnce() -> Result<(), String>,
{
    emit(&WorkerEvent::StageStarted {
        stage,
        percent: stage.percent(),
    });
    if let Err(message) = check_abort(fail_stage, stage).and_then(|()| action()) {
        emit(&WorkerEvent::Failed {
            stage,
            disk_state,
            message,
        });
        return Err(());
    }
    emit(&WorkerEvent::StageCompleted {
        stage,
        percent: stage.percent(),
    });
    Ok(())
}

fn main() -> ExitCode {
    if unsafe { libc::geteuid() } != 0 {
        emit(&WorkerEvent::Failed {
            stage: InstallStage::Preflight,
            disk_state: DiskWriteState::Untouched,
            message: "astra-install-worker must run as root".to_owned(),
        });
        return ExitCode::from(1);
    }

    install_signal_handlers();

    let mut raw_request = match read_bounded_stdin() {
        Ok(text) => text,
        Err(message) => {
            emit(&WorkerEvent::Failed {
                stage: InstallStage::Preflight,
                disk_state: DiskWriteState::Untouched,
                message,
            });
            return ExitCode::from(1);
        }
    };

    let parsed_request = parse_worker_request(&raw_request);
    // Wipe raw stdin request immediately so plaintext secrets do not remain in heap RAM.
    // SAFETY: writing 0x00 bytes preserves valid UTF-8 before immediate `clear()`.
    unsafe {
        for byte in raw_request.as_bytes_mut() {
            std::ptr::write_volatile(byte, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    raw_request.clear();
    drop(raw_request);

    let request = match parsed_request {
        Ok(req) => req,
        Err(message) => {
            emit(&WorkerEvent::Failed {
                stage: InstallStage::Preflight,
                disk_state: DiskWriteState::Untouched,
                message: format!("invalid worker request: {message}"),
            });
            return ExitCode::from(1);
        }
    };

    let fail_stage = std::env::var("ASTRA_INSTALL_FAIL_STAGE").ok();
    let fail_ref = fail_stage.as_deref();
    let mut state = steps::RuntimeState::new(&request.plan);

    if run_stage(
        InstallStage::Preflight,
        DiskWriteState::Untouched,
        fail_ref,
        || steps::preflight(&request.plan, &mut state),
    )
    .is_err()
    {
        return ExitCode::from(1);
    }

    if run_stage(
        InstallStage::Partition,
        DiskWriteState::ModifiedIncomplete,
        fail_ref,
        || steps::partition_disk(&request.plan, &state),
    )
    .is_err()
    {
        return ExitCode::from(1);
    }

    if run_stage(
        InstallStage::Format,
        DiskWriteState::ModifiedIncomplete,
        fail_ref,
        || steps::format_partitions(&request.plan, &mut state),
    )
    .is_err()
    {
        return ExitCode::from(1);
    }

    if run_stage(
        InstallStage::Mount,
        DiskWriteState::ModifiedIncomplete,
        fail_ref,
        || steps::mount_target(&mut state),
    )
    .is_err()
    {
        return ExitCode::from(1);
    }

    if run_stage(
        InstallStage::Extract,
        DiskWriteState::ModifiedIncomplete,
        fail_ref,
        || steps::extract_image(&state),
    )
    .is_err()
    {
        return ExitCode::from(1);
    }

    if run_stage(
        InstallStage::Configure,
        DiskWriteState::ModifiedIncomplete,
        fail_ref,
        || steps::configure_system(&request.plan, &request.secrets, &mut state),
    )
    .is_err()
    {
        return ExitCode::from(1);
    }

    if run_stage(
        InstallStage::Mkinitcpio,
        DiskWriteState::ModifiedIncomplete,
        fail_ref,
        || steps::build_initramfs(&state),
    )
    .is_err()
    {
        return ExitCode::from(1);
    }

    if run_stage(
        InstallStage::Bootloader,
        DiskWriteState::ModifiedIncomplete,
        fail_ref,
        || steps::install_bootloader(&request.plan, &mut state),
    )
    .is_err()
    {
        return ExitCode::from(1);
    }

    if run_stage(
        InstallStage::Finalize,
        DiskWriteState::ModifiedIncomplete,
        fail_ref,
        || steps::finalize_install(&mut state),
    )
    .is_err()
    {
        return ExitCode::from(1);
    }

    emit(&WorkerEvent::Completed {
        disk: request.plan.disk.device_path,
        root_uuid: state.root_uuid,
        efi_uuid: state.efi_uuid,
        machine_id: state.machine_id,
    });

    ExitCode::SUCCESS
}
