use crate::mounts::MountGuard;
use crate::steps::{query_uuid, run_cmd, run_cmd_allow_codes};
use astra_install_core::{AlongsidePlan, partition_path};
use std::fs;
use std::path::Path;

const BOOTLOADER_ID: &str = "AstraOS-Secondary";
const EFI_LOADER: &str = "\\EFI\\AstraOS-Secondary\\grubx64.efi";
const LINUX_ROOT_TYPE: &str = "4F68BCE3-E8CD-4DB1-96E7-FBCAF984B709";

pub fn check(disk: &str, plan: &AlongsidePlan) -> Result<(), String> {
    if !Path::new("/sys/firmware/efi/efivars").is_dir() {
        return Err("Installing alongside requires a live session booted in UEFI mode".into());
    }
    let existing = partition_path(disk, 2);
    let efi = partition_path(disk, 1);
    for path in [&efi, &existing] {
        let name = Path::new(path)
            .file_name()
            .ok_or("Invalid partition name")?;
        if fs::read_dir(Path::new("/sys/class/block").join(name).join("holders"))
            .map_err(|e| format!("Could not inspect active users of {path}: {e}"))?
            .next()
            .is_some()
        {
            return Err(format!(
                "Partition {path} has an active block device on top of it"
            ));
        }
    }
    let geometry = plan
        .geometry()
        .ok_or("Invalid space requested for AstraOS")?;
    for (path, fs_type, uuid) in [
        (&existing, "ext4", &plan.layout.existing.uuid),
        (&efi, "vfat", &plan.layout.efi.uuid),
    ] {
        let actual_type = run_cmd("blkid", &["-p", "-s", "TYPE", "-o", "value", path], None)?;
        if actual_type.trim() != fs_type || query_uuid(path)? != *uuid {
            return Err(format!("Filesystem on {path} changed since preview"));
        }
    }
    run_cmd("sfdisk", &["--verify", disk], None)?;
    let script = partition_script(disk, plan)?;
    run_cmd(
        "sfdisk",
        &[
            "--no-act",
            "--wipe",
            "never",
            "--wipe-partitions",
            "never",
            disk,
        ],
        Some(script.as_bytes()),
    )?;
    run_cmd("e2fsck", &["-fn", &existing], None)?;
    let properties = run_cmd("dumpe2fs", &["-h", &existing], None)?;
    let block_size = number_after(&properties, "Block size:")?;
    const SHRINK_SAFETY_MARGIN_BYTES: u64 = 256 * 1024 * 1024;
    let minimum = run_cmd("resize2fs", &["-P", &existing], None)?;
    let minimum_blocks = number_after(&minimum, "Estimated minimum size of the filesystem:")?;
    let required_bytes = minimum_blocks
        .checked_mul(block_size)
        .and_then(|bytes| bytes.checked_add(SHRINK_SAFETY_MARGIN_BYTES));
    if required_bytes.is_none_or(|bytes| bytes >= geometry.existing_sectors * 512) {
        return Err("The existing ext4 filesystem cannot be shrunk by the amount requested".into());
    }

    let mut guard = MountGuard::new()?;
    let esp = guard.root().to_path_buf();
    guard.mount_read_only(&efi, &esp, "vfat")?;
    check_efi_directory(&esp)?;
    guard.unmount_all()?;
    let _ = run_cmd("efibootmgr", &[], None)?;
    Ok(())
}

pub fn partition(disk: &str, plan: &AlongsidePlan) -> Result<(), String> {
    let geometry = plan
        .geometry()
        .ok_or("Invalid space requested for AstraOS")?;
    let script = partition_script(disk, plan)?;
    let existing = partition_path(disk, 2);
    let size = format!("{}s", geometry.existing_sectors);
    // e2fsck -fp returns 0 (clean) or 1 (filesystem errors corrected).
    run_cmd_allow_codes("e2fsck", &["-fp", &existing], None, &[0, 1])?;
    run_cmd("resize2fs", &[&existing, &size], None)?;
    // Update the table only after the filesystem fits inside the smaller partition.
    run_cmd(
        "sfdisk",
        &["--wipe", "never", "--wipe-partitions", "never", disk],
        Some(script.as_bytes()),
    )?;
    run_cmd("udevadm", &["settle", "--timeout=15"], None)?;
    run_cmd("sfdisk", &["--verify", disk], None)?;
    Ok(())
}

fn partition_script(disk: &str, plan: &AlongsidePlan) -> Result<String, String> {
    let geometry = plan
        .geometry()
        .ok_or("Invalid space requested for AstraOS")?;
    let dump = run_cmd("sfdisk", &["--dump", disk], None)?;
    let existing = partition_path(disk, 2);
    let mut result = String::new();
    let mut found = false;
    for line in dump.lines() {
        if let Some((device, fields)) = line.split_once(':')
            && device.trim() == existing
        {
            let mut fields = fields.splitn(3, ',');
            let start = fields.next().ok_or("Missing partition start")?;
            let size = fields.next().ok_or("Missing partition length")?;
            let rest = fields.next().ok_or("Missing partition metadata")?;
            if !start.trim_start().starts_with("start=") || !size.trim_start().starts_with("size=")
            {
                return Err("Unexpected GPT partition geometry".into());
            }
            result.push_str(&format!(
                "{device}:{start}, size={},{}\n",
                geometry.existing_sectors, rest
            ));
            found = true;
        } else {
            result.push_str(line);
            result.push('\n');
        }
    }
    if !found {
        return Err("Could not locate the existing ext4 partition in the GPT table".into());
    }
    result.push_str(&format!(
        "{} : start={}, size={}, type={LINUX_ROOT_TYPE}, name=\"AstraOS\"\n",
        partition_path(disk, 3),
        geometry.new_start,
        geometry.new_sectors
    ));
    Ok(result)
}

fn number_after(output: &str, label: &str) -> Result<u64, String> {
    output
        .lines()
        .find_map(|line| line.strip_prefix(label))
        .and_then(|value| value.trim().parse().ok())
        .filter(|number| *number > 0)
        .ok_or_else(|| format!("Could not read ext4 information: {label}"))
}

pub fn check_efi_directory(esp: &Path) -> Result<(), String> {
    let efi = esp.join("EFI");
    if !efi.is_dir() || efi.join(BOOTLOADER_ID).exists() {
        return Err(
            "The EFI partition is missing its EFI directory or already has AstraOS-Secondary"
                .into(),
        );
    }
    Ok(())
}

pub fn bootloader_id() -> &'static str {
    BOOTLOADER_ID
}

fn boot_order(output: &str) -> Option<&str> {
    output
        .lines()
        .find_map(|line| line.strip_prefix("BootOrder:"))
        .map(str::trim)
        .filter(|order| {
            !order.is_empty()
                && order
                    .split(',')
                    .all(|id| id.len() == 4 && id.bytes().all(|b| b.is_ascii_hexdigit()))
        })
}

fn entries(output: &str) -> impl Iterator<Item = &str> {
    output
        .lines()
        .filter_map(|line| line.strip_prefix("Boot")?.get(..4))
        .filter(|id| id.bytes().all(|b| b.is_ascii_hexdigit()))
}

pub fn register_bootloader(disk: &str) -> Result<(), String> {
    let before = run_cmd("efibootmgr", &[], None)?;
    let existing_count = boot_order(&before).map_or(0, |order| order.split(',').count());
    let index = existing_count.to_string();
    // Indexed creation preserves firmware entries that efibootmgr --bootorder would reject.
    let mut args = vec!["--create"];
    if existing_count > 0 {
        args.extend(["--index", &index]);
    }
    args.extend([
        "--disk",
        disk,
        "--part",
        "1",
        "--label",
        BOOTLOADER_ID,
        "--loader",
        EFI_LOADER,
    ]);
    let after = run_cmd("efibootmgr", &args, None)?;
    let mut new = entries(&after).filter(|id| !entries(&before).any(|old| old == *id));
    let id = new.next().ok_or("Could not identify the new UEFI entry")?;
    if let Some(after_order) = boot_order(&after)
        && !after_order.split(',').any(|entry| entry == id)
    {
        return Err("New AstraOS UEFI entry is missing from BootOrder".into());
    }
    Ok(())
}
