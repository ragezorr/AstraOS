use crate::alongside;
use crate::mounts::MountGuard;
use astra_install_core::{
    EFI_PART_SIZE_MIB, InstallPlan, InstallSecrets, discover_disks, format_system_config_toml,
    generate_fstab, generate_locale_gen_entries, partition_path, validate_plan,
};
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::{FileTypeExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

const LIVE_SOURCE_IMAGES: &[&str] = &[
    "/run/archiso/copytoram/airootfs.sfs",
    "/run/archiso/bootmnt/astraos/x86_64/airootfs.sfs",
];
const REQUIRED_HOST_TOOLS: &[&str] = &[
    "wipefs",
    "sfdisk",
    "udevadm",
    "mkfs.fat",
    "mkfs.ext4",
    "blkid",
    "mount",
    "umount",
    "unsquashfs",
    "chroot",
];

pub struct RuntimeState {
    pub source_sfs: PathBuf,
    pub shared_efi: bool,
    pub efi_part: String,
    pub root_part: String,
    pub efi_uuid: String,
    pub root_uuid: String,
    pub machine_id: String,
    pub mounts: Option<MountGuard>,
    disk_lock: Option<File>,
}

impl RuntimeState {
    pub fn new(plan: &InstallPlan) -> Self {
        Self {
            source_sfs: PathBuf::new(),
            shared_efi: plan.alongside.is_some(),
            efi_part: partition_path(&plan.disk.device_path, 1),
            root_part: partition_path(
                &plan.disk.device_path,
                if plan.alongside.is_some() { 3 } else { 2 },
            ),
            efi_uuid: String::new(),
            root_uuid: String::new(),
            machine_id: String::new(),
            mounts: None,
            disk_lock: None,
        }
    }
}

fn revalidate_plan(plan: &InstallPlan) -> Result<(), String> {
    let disks = discover_disks().map_err(|e| format!("disk discovery failed: {e}"))?;
    validate_plan(plan, &disks, Path::new("/usr/share/zoneinfo")).map_err(|errs| {
        errs.into_iter()
            .map(|e| e.to_string())
            .collect::<Vec<_>>()
            .join("; ")
    })?;
    Ok(())
}

pub fn preflight(plan: &InstallPlan, state: &mut RuntimeState) -> Result<(), String> {
    let metadata = fs::metadata(&plan.disk.device_path)
        .map_err(|e| format!("Could not check the target disk device: {e}"))?;
    if !metadata.file_type().is_block_device() {
        return Err("The target is not a block device".into());
    }
    let lock = File::options()
        .write(true)
        .create(true)
        .truncate(false)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(format!("/run/astra-disk-{}.lock", metadata.rdev()))
        .map_err(|e| format!("Could not open the installer lock: {e}"))?;
    lock.try_lock()
        .map_err(|e| format!("The target disk cannot be locked for installation: {e}"))?;
    state.disk_lock = Some(lock);
    revalidate_plan(plan)?;
    let explicit_source = plan.source_image.as_deref();
    let candidates = match explicit_source {
        Some(_) => explicit_source.as_slice(),
        None => LIVE_SOURCE_IMAGES,
    };
    state.source_sfs = candidates
        .iter()
        .map(Path::new)
        .find(|path| path.is_file())
        .map(Path::to_path_buf)
        .ok_or_else(|| format!("base squashfs image not found: {}", candidates.join(", ")))?;

    for tool in REQUIRED_HOST_TOOLS {
        if !command_exists(tool) {
            return Err(format!("required host tool missing: {tool}"));
        }
    }

    if let Some(alongside) = &plan.alongside {
        alongside::check(&plan.disk.device_path, alongside)?;
    }
    Ok(())
}

pub fn partition_disk(plan: &InstallPlan, state: &RuntimeState) -> Result<(), String> {
    let disk = &plan.disk.device_path;
    revalidate_plan(plan)?;
    if let Some(alongside) = &plan.alongside {
        alongside::partition(disk, alongside)?;
        wait_for_block_node(&state.root_part)?;
        if !alongside.matches_partitioned_disk(disk) {
            return Err("The resulting partition table differs from the confirmed plan".into());
        }
        return Ok(());
    }
    run_cmd("wipefs", &["-a", disk], None)?;

    let script = format!(
        "label: gpt\n\
         size={EFI_PART_SIZE_MIB}M, type=C12A7328-F81F-11D2-BA4B-00A0C93EC93B, name=\"EFI\"\n\
         type=4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709, name=\"AstraOS\"\n"
    );
    run_cmd(
        "sfdisk",
        &["--wipe", "always", "--wipe-partitions", "always", disk],
        Some(script.as_bytes()),
    )?;
    let _ = run_cmd("udevadm", &["settle", "--timeout=15"], None);

    wait_for_block_node(&state.efi_part)?;
    wait_for_block_node(&state.root_part)?;
    Ok(())
}

pub fn format_partitions(plan: &InstallPlan, state: &mut RuntimeState) -> Result<(), String> {
    if let Some(alongside) = &plan.alongside
        && !alongside.matches_partitioned_disk(&plan.disk.device_path)
    {
        return Err("The resulting partition table changed before formatting".into());
    }
    if !state.shared_efi {
        run_cmd(
            "mkfs.fat",
            &["-F", "32", "-n", "ASTRA_EFI", &state.efi_part],
            None,
        )?;
    }
    run_cmd(
        "mkfs.ext4",
        &["-F", "-L", "astraos-root", &state.root_part],
        None,
    )?;
    let _ = run_cmd("udevadm", &["settle", "--timeout=15"], None);

    state.efi_uuid = query_uuid(&state.efi_part)?;
    state.root_uuid = query_uuid(&state.root_part)?;
    Ok(())
}

pub fn mount_target(state: &mut RuntimeState) -> Result<(), String> {
    let mut guard = MountGuard::new()?;
    let target = guard.root().to_path_buf();
    guard.mount(&state.root_part, &target, Some("ext4"), false)?;
    if !state.shared_efi {
        let efi_dir = target.join("boot/efi");
        guard.mount(&state.efi_part, &efi_dir, Some("vfat"), false)?;
    }
    state.mounts = Some(guard);
    Ok(())
}

pub fn extract_image(state: &RuntimeState) -> Result<(), String> {
    let target = target_root(state)?;
    let target_str = target.to_string_lossy().into_owned();
    let sfs_str = state.source_sfs.to_string_lossy().into_owned();
    run_cmd(
        "unsquashfs",
        &["-f", "-no-progress", "-d", &target_str, &sfs_str],
        None,
    )?;

    restore_vmlinuz(target)?;

    if !target.join("var/lib/pacman/local").is_dir() {
        return Err("extracted image is missing /var/lib/pacman/local".to_owned());
    }

    cleanup_live_artifacts(target)?;
    Ok(())
}

pub fn configure_system(
    plan: &InstallPlan,
    secrets: &InstallSecrets,
    state: &mut RuntimeState,
) -> Result<(), String> {
    let target = target_root(state)?.to_path_buf();

    write_file_mode(
        &target.join("etc/fstab"),
        &generate_fstab(&state.efi_uuid, &state.root_uuid),
        0o644,
    )?;
    write_file_mode(
        &target.join("etc/hostname"),
        &format!("{}\n", plan.hostname),
        0o644,
    )?;
    let hosts = format!(
        "127.0.0.1\tlocalhost\n::1\t\tlocalhost\n127.0.1.1\t{0}.localdomain\t{0}\n",
        plan.hostname
    );
    write_file_mode(&target.join("etc/hosts"), &hosts, 0o644)?;

    let localtime = target.join("etc/localtime");
    if localtime.symlink_metadata().is_ok() {
        fs::remove_file(&localtime)
            .map_err(|e| format!("failed to replace /etc/localtime: {e}"))?;
    }
    symlink(format!("/usr/share/zoneinfo/{}", plan.timezone), &localtime)
        .map_err(|e| format!("failed to symlink /etc/localtime: {e}"))?;

    write_file_mode(
        &target.join("etc/locale.gen"),
        &generate_locale_gen_entries(&plan.locale),
        0o644,
    )?;
    write_file_mode(
        &target.join("etc/locale.conf"),
        &format!("LANG={}\n", plan.locale),
        0o644,
    )?;
    write_file_mode(
        &target.join("etc/vconsole.conf"),
        &format!("KEYMAP={}\n", plan.console_keymap),
        0o644,
    )?;
    write_file_mode(
        &target.join("etc/astraos/system.toml"),
        &format_system_config_toml(plan),
        0o644,
    )?;
    write_file_mode(
        &target.join("etc/astraos/appearance.toml"),
        "theme = \"light\"\nreduced_motion = false\nreduced_transparency = false\n",
        0o644,
    )?;
    let has_plymouth = target.join("usr/lib/initcpio/install/plymouth").is_file()
        && target
            .join("usr/share/plymouth/themes/astraos/astraos.plymouth")
            .is_file();
    write_file_mode(
        &target.join("etc/greetd/config.toml"),
        "[terminal]\nvt = 1\n\n[default_session]\ncommand = \"/usr/bin/astra-greeter-session\"\nuser = \"greeter\"\n",
        0o644,
    )?;
    let greetd_pam_path = target.join("etc/pam.d/greetd");
    let existing_pam = fs::read_to_string(&greetd_pam_path).unwrap_or_else(|_| {
        "#%PAM-1.0\n\nauth       required     pam_securetty.so\nauth       requisite    pam_nologin.so\nauth       include      system-local-login\naccount    include      system-local-login\nsession    include      system-local-login\n".to_owned()
    });
    write_file_mode(&greetd_pam_path, &patch_greetd_pam(&existing_pam), 0o644)?;
    write_file_mode(
        &target.join("etc/systemd/system/greetd.service.d/astraos.conf"),
        "[Unit]\nWants=seatd.service\nAfter=seatd.service systemd-user-sessions.service plymouth-quit-wait.service\n",
        0o644,
    )?;
    if has_plymouth {
        write_file_mode(
            &target.join("etc/plymouth/plymouthd.conf"),
            "[Daemon]\nTheme=astraos\nShowDelay=0\nDeviceTimeout=8\n",
            0o644,
        )?;
        write_file_mode(
            &target.join("etc/systemd/system/plymouth-quit.service.d/astraos.conf"),
            "[Service]\nExecStart=\nExecStart=-/usr/bin/plymouth quit --retain-splash\n",
            0o644,
        )?;
    }
    write_file_mode(
        &target.join("etc/mkinitcpio.conf.d/astraos.conf"),
        &format_mkinitcpio_conf(has_plymouth),
        0o644,
    )?;

    let sudoers_dir = target.join("etc/sudoers.d");
    fs::create_dir_all(&sudoers_dir)
        .map_err(|e| format!("failed to create /etc/sudoers.d: {e}"))?;
    let _ = fs::set_permissions(&sudoers_dir, fs::Permissions::from_mode(0o750));
    write_file_mode(
        &sudoers_dir.join("10-astra-wheel"),
        "%wheel ALL=(ALL:ALL) ALL\n",
        0o440,
    )?;

    {
        let guard = state
            .mounts
            .as_mut()
            .ok_or_else(|| "target mount guard missing".to_owned())?;
        guard.mount("proc", &target.join("proc"), Some("proc"), false)?;
        guard.mount("sysfs", &target.join("sys"), Some("sysfs"), false)?;
        let host_efivars = Path::new("/sys/firmware/efi/efivars");
        if host_efivars.is_dir() {
            guard.mount(
                "/sys/firmware/efi/efivars",
                &target.join("sys/firmware/efi/efivars"),
                None,
                true,
            )?;
        }
        guard.mount("/dev", &target.join("dev"), None, true)?;
        guard.mount("/dev/pts", &target.join("dev/pts"), None, true)?;
        guard.mount("tmpfs", &target.join("run"), Some("tmpfs"), false)?;
    }

    run_chroot(&target, &["/usr/bin/systemd-machine-id-setup"], None)?;
    let machine_id = fs::read_to_string(target.join("etc/machine-id"))
        .map_err(|e| format!("failed to read generated /etc/machine-id: {e}"))?
        .trim()
        .to_owned();
    if machine_id.len() != 32 || !machine_id.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("invalid generated machine-id: {machine_id}"));
    }
    if let Ok(live_id) = fs::read_to_string("/etc/machine-id")
        && live_id.trim() == machine_id
    {
        return Err("generated machine-id matches live host machine-id".to_owned());
    }
    let dbus_id = target.join("var/lib/dbus/machine-id");
    if let Some(parent) = dbus_id.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("failed to create /var/lib/dbus: {e}"))?;
    }
    if dbus_id.symlink_metadata().is_ok() {
        let _ = fs::remove_file(&dbus_id);
    }
    symlink("/etc/machine-id", &dbus_id)
        .map_err(|e| format!("failed to link /var/lib/dbus/machine-id: {e}"))?;
    state.machine_id = machine_id;

    run_chroot(&target, &["/usr/bin/locale-gen"], None)?;

    if !target.join("etc/pacman.d/gnupg/pubring.gpg").is_file()
        && target.join("usr/bin/pacman-key").is_file()
    {
        let initialized =
            run_chroot(&target, &["/usr/bin/pacman-key", "--init"], None).and_then(|_| {
                run_chroot(
                    &target,
                    &["/usr/bin/pacman-key", "--populate", "archlinux"],
                    None,
                )
            });
        // pacman-key leaves an agent holding the chroot and its /dev open.
        let stopped = run_chroot(
            &target,
            &[
                "/usr/bin/gpgconf",
                "--homedir",
                "/etc/pacman.d/gnupg",
                "--kill",
                "all",
            ],
            None,
        );
        initialized?;
        stopped?;
    }

    let groups = if plan.user.admin {
        "wheel,seat,audio"
    } else {
        "seat,audio"
    };
    run_chroot(
        &target,
        &[
            "/usr/bin/useradd",
            "-m",
            "-s",
            "/bin/bash",
            "-c",
            plan.user.full_name.trim(),
            "-G",
            groups,
            &plan.user.username,
        ],
        None,
    )?;

    let mut chpasswd_payload = format!(
        "{}:{}\n",
        plan.user.username,
        secrets.user_password.expose()
    );
    let chpasswd_res = run_chroot(
        &target,
        &["/usr/bin/chpasswd"],
        Some(chpasswd_payload.as_bytes()),
    );
    // Wipe temporary payload buffer regardless of chpasswd result.
    unsafe {
        for byte in chpasswd_payload.as_bytes_mut() {
            std::ptr::write_volatile(byte, 0);
        }
    }
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    chpasswd_res?;

    run_chroot(&target, &["/usr/bin/passwd", "-l", "root"], None)?;
    if run_chroot(&target, &["/usr/bin/id", "-u", "greeter"], None).is_err() {
        let _ = run_chroot(&target, &["/usr/bin/systemd-sysusers"], None);
    }
    if run_chroot(&target, &["/usr/bin/id", "-u", "greeter"], None).is_ok() {
        run_chroot(
            &target,
            &["/usr/bin/usermod", "-aG", "seat,video", "greeter"],
            None,
        )?;
    }
    run_chroot(
        &target,
        &[
            "/usr/bin/systemctl",
            "enable",
            "seatd.service",
            "greetd.service",
            "NetworkManager.service",
        ],
        None,
    )?;
    Ok(())
}

pub fn build_initramfs(state: &RuntimeState) -> Result<(), String> {
    let target = target_root(state)?;
    run_chroot(target, &["/usr/bin/mkinitcpio", "-P"], None)?;
    let initramfs = target.join("boot/initramfs-linux.img");
    let meta = fs::metadata(&initramfs).map_err(|e| {
        format!(
            "generated initramfs missing at {}: {e}",
            initramfs.display()
        )
    })?;
    if meta.len() == 0 {
        return Err("generated initramfs-linux.img is empty".to_owned());
    }
    Ok(())
}

pub fn install_bootloader(plan: &InstallPlan, state: &mut RuntimeState) -> Result<(), String> {
    if state.shared_efi {
        let guard = state
            .mounts
            .as_mut()
            .ok_or("Target filesystem is not mounted")?;
        let efi = guard.root().join("boot/efi");
        guard.mount(&state.efi_part, &efi, Some("vfat"), false)?;
        alongside::check_efi_directory(&efi)?;
    }
    let target = target_root(state)?;
    let has_plymouth = target.join("usr/lib/initcpio/install/plymouth").is_file()
        && target
            .join("usr/share/plymouth/themes/astraos/astraos.plymouth")
            .is_file();
    let has_grub_theme = target
        .join("usr/share/grub/themes/astraos/theme.txt")
        .is_file();
    let grub_default = format_grub_default(has_plymouth, has_grub_theme);
    write_file_mode(&target.join("etc/default/grub"), &grub_default, 0o644)?;

    if state.shared_efi {
        let loader_id = format!("--bootloader-id={}", alongside::bootloader_id());
        run_chroot(
            target,
            &[
                "/usr/bin/grub-install",
                "--target=x86_64-efi",
                "--efi-directory=/boot/efi",
                &loader_id,
                "--no-nvram",
                "--recheck",
            ],
            None,
        )?;
    } else {
        let primary_res = run_chroot(
            target,
            &[
                "/usr/bin/grub-install",
                "--target=x86_64-efi",
                "--efi-directory=/boot/efi",
                "--bootloader-id=AstraOS",
                "--recheck",
            ],
            None,
        );
        if primary_res.is_err() {
            run_chroot(
                target,
                &[
                    "/usr/bin/grub-install",
                    "--target=x86_64-efi",
                    "--efi-directory=/boot/efi",
                    "--bootloader-id=AstraOS",
                    "--recheck",
                    "--no-nvram",
                ],
                None,
            )?;
        }

        run_chroot(
            target,
            &[
                "/usr/bin/grub-install",
                "--target=x86_64-efi",
                "--efi-directory=/boot/efi",
                "--removable",
                "--no-nvram",
            ],
            None,
        )?;
    }

    run_chroot(
        target,
        &["/usr/bin/grub-mkconfig", "-o", "/boot/grub/grub.cfg"],
        None,
    )?;

    let grub_cfg = fs::read_to_string(target.join("boot/grub/grub.cfg"))
        .map_err(|e| format!("failed to read generated /boot/grub/grub.cfg: {e}"))?;
    if !grub_cfg.contains("vmlinuz-linux")
        || !grub_cfg.contains("initramfs-linux.img")
        || !grub_cfg.contains(&state.root_uuid)
    {
        return Err("generated grub.cfg is missing kernel, initramfs, or root UUID".to_owned());
    }
    if state.shared_efi {
        let loader = target
            .join("boot/efi/EFI")
            .join(alongside::bootloader_id())
            .join("grubx64.efi");
        if !loader.is_file() {
            return Err("The separate AstraOS EFI loader was not created".into());
        }
        run_cmd("sync", &["-f", &loader.to_string_lossy()], None)?;
        alongside::register_bootloader(&plan.disk.device_path)?;
    } else if !target.join("boot/efi/EFI/BOOT/BOOTX64.EFI").is_file() {
        return Err(
            "removable fallback EFI binary /boot/efi/EFI/BOOT/BOOTX64.EFI missing".to_owned(),
        );
    }
    Ok(())
}

pub fn finalize_install(state: &mut RuntimeState) -> Result<(), String> {
    if let Some(guard) = state.mounts.as_mut() {
        let target = guard.root().to_path_buf();
        clean_tmp_dir(&target.join("tmp"))?;
        clean_tmp_dir(&target.join("var/tmp"))?;
        guard.unmount_all()?;
    }
    unsafe {
        libc::sync();
    }
    Ok(())
}

fn target_root(state: &RuntimeState) -> Result<&Path, String> {
    state
        .mounts
        .as_ref()
        .map(MountGuard::root)
        .ok_or_else(|| "target filesystem is not mounted".to_owned())
}

fn restore_vmlinuz(target: &Path) -> Result<(), String> {
    let modules_dir = target.join("usr/lib/modules");
    let mut found = Vec::new();
    let entries = fs::read_dir(&modules_dir)
        .map_err(|e| format!("failed to inspect {}: {e}", modules_dir.display()))?;
    for entry in entries.flatten() {
        let candidate = entry.path().join("vmlinuz");
        if candidate.is_file() {
            found.push(candidate);
        }
    }
    if found.len() != 1 {
        return Err(format!(
            "expected 1 kernel image under {}, found {}",
            modules_dir.display(),
            found.len()
        ));
    }
    let dest = target.join("boot/vmlinuz-linux");
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("failed to create /boot: {e}"))?;
    }
    fs::copy(&found[0], &dest).map_err(|e| format!("failed to restore vmlinuz-linux: {e}"))?;
    fs::set_permissions(&dest, fs::Permissions::from_mode(0o644))
        .map_err(|e| format!("failed to chmod vmlinuz-linux: {e}"))?;
    Ok(())
}

fn cleanup_live_artifacts(target: &Path) -> Result<(), String> {
    let live_files = [
        "etc/mkinitcpio.conf.d/archiso.conf",
        "etc/systemd/system/multi-user.target.wants/astra-live-ready.service",
        "etc/systemd/system/multi-user.target.wants/astra-live-graphical.service",
        "etc/systemd/system/multi-user.target.wants/astra-live-setup.service",
        "etc/systemd/system/multi-user.target.wants/astra-live-serial.service",
        "etc/systemd/system/astra-live-ready.service",
        "etc/systemd/system/astra-live-graphical.service",
        "etc/systemd/system/astra-live-setup.service",
        "etc/systemd/system/astra-live-serial.service",
        "etc/systemd/system/systemd-firstboot.service",
        "etc/sysusers.d/astra-live.conf",
        "etc/tmpfiles.d/astra-live.conf",
        "etc/sudoers.d/90-astra-live-installer",
        "etc/polkit-1/rules.d/49-astra-live-power.rules",
        "usr/share/applications/astra-installer.desktop",
        "etc/machine-id",
        "var/lib/dbus/machine-id",
    ];
    for rel in live_files {
        let path = target.join(rel);
        if path.symlink_metadata().is_ok() {
            fs::remove_file(&path)
                .map_err(|e| format!("failed to remove live file {}: {e}", path.display()))?;
        }
    }
    let live_dir = target.join("usr/share/astraos/live");
    if live_dir.exists() {
        fs::remove_dir_all(&live_dir)
            .map_err(|e| format!("failed to remove {}: {e}", live_dir.display()))?;
    }
    Ok(())
}

fn clean_tmp_dir(dir: &Path) -> Result<(), String> {
    if !dir.is_dir() {
        return Ok(());
    }
    for entry in fs::read_dir(dir).map_err(|e| format!("failed to list {}: {e}", dir.display()))? {
        let entry = entry.map_err(|e| format!("failed to read entry in {}: {e}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() && !path.is_symlink() {
            fs::remove_dir_all(&path)
                .map_err(|e| format!("failed to remove {}: {e}", path.display()))?;
        } else {
            fs::remove_file(&path)
                .map_err(|e| format!("failed to remove {}: {e}", path.display()))?;
        }
    }
    let _ = fs::set_permissions(dir, fs::Permissions::from_mode(0o1777));
    Ok(())
}

fn write_file_mode(path: &Path, content: &str, mode: u32) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("failed to create {}: {e}", parent.display()))?;
    }
    fs::write(path, content).map_err(|e| format!("failed to write {}: {e}", path.display()))?;
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
        .map_err(|e| format!("failed to chmod {}: {e}", path.display()))?;
    Ok(())
}

fn wait_for_block_node(device: &str) -> Result<(), String> {
    for _ in 0..25 {
        if Path::new(device).exists() {
            return Ok(());
        }
        thread::sleep(Duration::from_millis(200));
    }
    Err(format!("partition device node did not appear: {device}"))
}

pub(crate) fn query_uuid(device: &str) -> Result<String, String> {
    let out = run_cmd("blkid", &["-s", "UUID", "-o", "value", device], None)?;
    let uuid = out.trim().to_owned();
    if uuid.is_empty() {
        return Err(format!("could not read UUID for {device}"));
    }
    Ok(uuid)
}

fn command_exists(program: &str) -> bool {
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}

pub(crate) fn run_cmd(
    program: &str,
    args: &[&str],
    stdin_data: Option<&[u8]>,
) -> Result<String, String> {
    run_command_inner(program, args, stdin_data, false, &[0])
}

pub(crate) fn run_cmd_allow_codes(
    program: &str,
    args: &[&str],
    stdin_data: Option<&[u8]>,
    allowed_codes: &[i32],
) -> Result<String, String> {
    run_command_inner(program, args, stdin_data, false, allowed_codes)
}

fn run_chroot(target: &Path, args: &[&str], stdin_data: Option<&[u8]>) -> Result<String, String> {
    let target_str = target.to_string_lossy().into_owned();
    let mut full_args = Vec::with_capacity(args.len() + 1);
    full_args.push(target_str.as_str());
    full_args.extend_from_slice(args);
    run_command_inner("chroot", &full_args, stdin_data, true, &[0])
}

fn run_command_inner(
    program: &str,
    args: &[&str],
    stdin_data: Option<&[u8]>,
    clean_env: bool,
    allowed_codes: &[i32],
) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd.env("LC_ALL", "C");
    if clean_env {
        cmd.env_clear();
        cmd.env("PATH", "/usr/local/sbin:/usr/local/bin:/usr/bin");
        cmd.env("LC_ALL", "C");
        cmd.env("HOME", "/root");
    }
    if stdin_data.is_some() {
        cmd.stdin(Stdio::piped());
    } else {
        cmd.stdin(Stdio::null());
    }
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("failed to start {program}: {e}"))?;
    let stdin_pipe = child.stdin.take();
    let (write_res, output_res) = std::thread::scope(|scope| {
        let writer = stdin_data.zip(stdin_pipe).map(|(data, mut stdin)| {
            scope.spawn(move || -> std::io::Result<()> {
                match stdin.write_all(data) {
                    Ok(()) => Ok(()),
                    Err(err) if err.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                    Err(err) => Err(err),
                }
            })
        });
        let output = child.wait_with_output();
        let write_res = match writer {
            Some(handle) => handle
                .join()
                .unwrap_or_else(|_| Err(std::io::Error::other("stdin writer thread panicked"))),
            None => Ok(()),
        };
        (write_res, output)
    });
    let output = output_res.map_err(|e| format!("failed waiting for {program}: {e}"))?;
    let ok_status = output.status.success()
        || output
            .status
            .code()
            .is_some_and(|code| allowed_codes.contains(&code));
    if !ok_status {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let stdout = String::from_utf8_lossy(&output.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        return Err(format!("{program} exited with {}: {detail}", output.status));
    }
    write_res.map_err(|e| format!("failed writing stdin to {program}: {e}"))?;
    Ok(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn format_mkinitcpio_conf(has_plymouth: bool) -> String {
    if has_plymouth {
        "HOOKS=(base udev autodetect modconf kms keyboard keymap plymouth block filesystems fsck)\nCOMPRESSION=\"zstd\"\n"
            .to_owned()
    } else {
        "HOOKS=(base udev autodetect modconf kms keyboard keymap block filesystems fsck)\nCOMPRESSION=\"zstd\"\n"
            .to_owned()
    }
}

fn format_grub_default(has_plymouth: bool, has_grub_theme: bool) -> String {
    let cmdline_default = if has_plymouth {
        "quiet splash loglevel=3 rd.udev.log_priority=3 vt.global_cursor_default=0 plymouth.ignore-serial-consoles"
    } else {
        "loglevel=3"
    };
    let mut out = format!(
        "\
GRUB_DEFAULT=0
GRUB_TIMEOUT=2
GRUB_DISTRIBUTOR=\"AstraOS\"
GRUB_CMDLINE_LINUX_DEFAULT=\"{cmdline_default}\"
GRUB_CMDLINE_LINUX=\"console=tty0 console=ttyS0,115200n8\"
GRUB_GFXMODE=auto
GRUB_GFXPAYLOAD_LINUX=keep
GRUB_PRELOAD_MODULES=\"part_gpt part_msdos\"
GRUB_DISABLE_RECOVERY=true
"
    );
    if has_grub_theme {
        out.push_str("GRUB_THEME=\"/usr/share/grub/themes/astraos/theme.txt\"\n");
    }
    out
}

fn patch_greetd_pam(existing: &str) -> String {
    let mut lines: Vec<String> = existing.lines().map(str::to_owned).collect();
    let auth_line = "-auth      optional     pam_gnome_keyring.so";
    let session_line = "-session   optional     pam_gnome_keyring.so auto_start";
    if !lines
        .iter()
        .any(|l| l.contains("pam_gnome_keyring.so") && l.contains("auth"))
    {
        if let Some(pos) = lines.iter().rposition(|l| l.trim_start().starts_with("auth")) {
            lines.insert(pos + 1, auth_line.to_owned());
        } else {
            lines.push(auth_line.to_owned());
        }
    }
    if !lines
        .iter()
        .any(|l| l.contains("pam_gnome_keyring.so") && l.contains("session"))
    {
        if let Some(pos) = lines
            .iter()
            .rposition(|l| l.trim_start().starts_with("session"))
        {
            lines.insert(pos + 1, session_line.to_owned());
        } else {
            lines.push(session_line.to_owned());
        }
    }
    let mut out = lines.join("\n");
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mkinitcpio_places_plymouth_after_kms_and_keymap_before_block() {
        let with_plymouth = format_mkinitcpio_conf(true);
        assert!(with_plymouth.contains("kms keyboard keymap plymouth block filesystems"));
        let without_plymouth = format_mkinitcpio_conf(false);
        assert!(!without_plymouth.contains("plymouth"));
    }

    #[test]
    fn grub_default_enables_plymouth_without_breaking_serial_console() {
        let cfg = format_grub_default(true, true);
        assert!(cfg.contains("quiet splash"));
        assert!(cfg.contains("plymouth.ignore-serial-consoles"));
        assert!(cfg.contains("console=tty0 console=ttyS0,115200n8"));
        assert!(cfg.contains("GRUB_GFXMODE=auto"));
        assert!(cfg.contains("GRUB_GFXPAYLOAD_LINUX=keep"));
        assert!(cfg.contains("GRUB_THEME=\"/usr/share/grub/themes/astraos/theme.txt\""));

        let fallback = format_grub_default(false, false);
        assert!(!fallback.contains("splash"));
        assert!(!fallback.contains("GRUB_THEME="));
    }

    #[test]
    fn patch_greetd_pam_adds_gnome_keyring_idempotently() {
        let arch_default = "#%PAM-1.0\n\nauth       required     pam_securetty.so\nauth       requisite    pam_nologin.so\nauth       include      system-local-login\naccount    include      system-local-login\nsession    include      system-local-login\n";
        let once = patch_greetd_pam(arch_default);
        assert!(once.contains("-auth      optional     pam_gnome_keyring.so"));
        assert!(once.contains("-session   optional     pam_gnome_keyring.so auto_start"));
        assert!(once.contains("account    include      system-local-login"));

        let twice = patch_greetd_pam(&once);
        assert_eq!(once, twice);
    }
}
