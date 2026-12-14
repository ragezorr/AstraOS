use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

pub const MIN_DISK_BYTES: u64 = 8 * 1024 * 1024 * 1024; // 8 GiB
pub const EFI_PART_SIZE_MIB: u64 = 512;

const LIVE_MOUNTPOINTS: &[&str] = &[
    "/run/archiso/bootmnt",
    "/run/archiso/img_dev",
    "/run/archiso/sfs/airootfs",
    "/run/archiso/airootfs",
    "/",
];
const LIVE_RAM_MOUNTPOINT: &str = "/run/archiso/copytoram";
const LIVE_USB_LABEL_LINK: &str = "/dev/disk/by-label/ASTRAOS_LIVE";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MountedPartition {
    pub device: String,
    pub mountpoint: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartitionInfo {
    pub device_path: String,
    pub number: u32,
    pub size_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiskInfo {
    pub device_path: String,
    pub disk_id: String,
    pub model: String,
    pub serial: Option<String>,
    pub size_bytes: u64,
    pub transport: String,
    pub removable: bool,
    pub read_only: bool,
    pub is_live_media: bool,
    pub mounted_partitions: Vec<MountedPartition>,
    pub existing_partitions: Vec<PartitionInfo>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiskRejectReason {
    TooSmall,
    IsLiveMedia,
    ReadOnly,
    HasMountedPartitions,
}

impl DiskRejectReason {
    pub fn as_code(&self) -> &'static str {
        match self {
            Self::TooSmall => "too-small",
            Self::IsLiveMedia => "live-media",
            Self::ReadOnly => "read-only",
            Self::HasMountedPartitions => "mounted-partitions",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DiskEligibility {
    Eligible,
    Ineligible(Vec<DiskRejectReason>),
}

impl DiskEligibility {
    pub fn is_eligible(&self) -> bool {
        matches!(self, Self::Eligible)
    }

    pub fn reasons(&self) -> &[DiskRejectReason] {
        match self {
            Self::Eligible => &[],
            Self::Ineligible(reasons) => reasons,
        }
    }
}

pub fn partition_path(disk_path: &str, number: u32) -> String {
    let needs_p = disk_path
        .chars()
        .last()
        .is_some_and(|ch| ch.is_ascii_digit());
    if needs_p {
        format!("{disk_path}p{number}")
    } else {
        format!("{disk_path}{number}")
    }
}

pub fn check_disk_eligibility(disk: &DiskInfo) -> DiskEligibility {
    let mut reasons = Vec::new();
    if disk.is_live_media {
        reasons.push(DiskRejectReason::IsLiveMedia);
    }
    if disk.read_only {
        reasons.push(DiskRejectReason::ReadOnly);
    }
    if disk.size_bytes < MIN_DISK_BYTES {
        reasons.push(DiskRejectReason::TooSmall);
    }
    if !disk.mounted_partitions.is_empty() {
        reasons.push(DiskRejectReason::HasMountedPartitions);
    }
    if reasons.is_empty() {
        DiskEligibility::Eligible
    } else {
        DiskEligibility::Ineligible(reasons)
    }
}

pub fn discover_disks() -> io::Result<Vec<DiskInfo>> {
    let mounts_text = fs::read_to_string("/proc/mounts").unwrap_or_default();
    let swaps_text = fs::read_to_string("/proc/swaps").unwrap_or_default();
    let by_id = Path::new("/dev/disk/by-id");
    discover_disks_from_with_swaps(
        Path::new("/sys"),
        &mounts_text,
        &swaps_text,
        by_id.is_dir().then_some(by_id),
        Path::new("/dev"),
    )
}

pub fn discover_disks_from(
    sysfs_root: &Path,
    proc_mounts: &str,
    by_id_dir: Option<&Path>,
    dev_root: &Path,
) -> io::Result<Vec<DiskInfo>> {
    discover_disks_from_with_swaps(sysfs_root, proc_mounts, "", by_id_dir, dev_root)
}

pub fn discover_disks_from_with_swaps(
    sysfs_root: &Path,
    proc_mounts: &str,
    proc_swaps: &str,
    by_id_dir: Option<&Path>,
    dev_root: &Path,
) -> io::Result<Vec<DiskInfo>> {
    let sys_block = sysfs_root.join("block");
    let entries = fs::read_dir(&sys_block)?;

    let mut disk_names = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        if should_ignore_block_device(&name) {
            continue;
        }
        disk_names.push(name);
    }
    disk_names.sort();

    // Map partition device names (e.g. "vda1", "nvme0n1p1") -> whole disk name ("vda", "nvme0n1").
    let mut part_to_disk: BTreeMap<String, String> = BTreeMap::new();
    let mut raw_disks = Vec::new();

    for name in disk_names {
        let block_dir = sys_block.join(&name);
        let sectors = read_u64(&block_dir.join("size")).unwrap_or(0);
        let size_bytes = sectors.saturating_mul(512);
        if size_bytes == 0 {
            continue;
        }

        let removable = read_u64(&block_dir.join("removable")).unwrap_or(0) != 0;
        let read_only = read_u64(&block_dir.join("ro")).unwrap_or(0) != 0 || name.starts_with("sr");
        let model = read_trimmed(&block_dir.join("device/model"))
            .or_else(|| read_trimmed(&block_dir.join("model")))
            .unwrap_or_else(|| "Generic Disk".to_owned());
        let serial = read_trimmed(&block_dir.join("serial"))
            .or_else(|| read_trimmed(&block_dir.join("device/serial")));
        let transport = detect_transport(&block_dir, &name);

        let mut existing_partitions = Vec::new();
        if let Ok(sub_entries) = fs::read_dir(&block_dir) {
            for sub in sub_entries.flatten() {
                let sub_name = sub.file_name().to_string_lossy().into_owned();
                if !sub_name.starts_with(&name) || sub_name == name {
                    continue;
                }
                let sub_path = sub.path();
                if let Some(part_num) = read_u64(&sub_path.join("partition")) {
                    let part_sectors = read_u64(&sub_path.join("size")).unwrap_or(0);
                    part_to_disk.insert(sub_name.clone(), name.clone());
                    existing_partitions.push(PartitionInfo {
                        device_path: format!("/dev/{sub_name}"),
                        number: part_num as u32,
                        size_bytes: part_sectors.saturating_mul(512),
                    });
                }
            }
        }
        existing_partitions.sort_by_key(|p| p.number);
        part_to_disk.insert(name.clone(), name.clone());

        raw_disks.push((
            name,
            model,
            serial,
            size_bytes,
            transport,
            removable,
            read_only,
            existing_partitions,
        ));
    }

    let mounts = parse_mounts(proc_mounts);
    let mut disk_mounts: BTreeMap<String, Vec<MountedPartition>> = BTreeMap::new();
    let mut live_disks: BTreeSet<String> = BTreeSet::new();

    // Detect active device-mapper / LUKS / LVM / MD-RAID holders on each disk and partition,
    // and map holders back to their backing whole disks so mounted/swap holders are caught too.
    let mut holder_to_disks: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (name, _, _, _, _, _, _, existing_partitions) in &raw_disks {
        let mut sources = vec![(name.clone(), sys_block.join(name))];
        for part in existing_partitions {
            if let Some(part_name) = part.device_path.strip_prefix("/dev/") {
                sources.push((part_name.to_owned(), sys_block.join(name).join(part_name)));
            }
        }
        for (src_name, src_dir) in sources {
            let holders = collect_block_holders(&sys_block, &src_dir);
            for holder in holders {
                holder_to_disks
                    .entry(holder.clone())
                    .or_default()
                    .push(name.clone());
                disk_mounts
                    .entry(name.clone())
                    .or_default()
                    .push(MountedPartition {
                        device: format!("/dev/{src_name}"),
                        mountpoint: format!("holder:{holder}"),
                    });
            }
        }
    }

    for mount in &mounts {
        if let Some(dev_name) = resolve_device_name(&mount.source, dev_root) {
            if let Some(whole_disk) = part_to_disk.get(&dev_name) {
                disk_mounts
                    .entry(whole_disk.clone())
                    .or_default()
                    .push(MountedPartition {
                        device: format!("/dev/{dev_name}"),
                        mountpoint: mount.mountpoint.clone(),
                    });
            }
            if let Some(backing_disks) = holder_to_disks.get(&dev_name) {
                for whole_disk in backing_disks {
                    disk_mounts
                        .entry(whole_disk.clone())
                        .or_default()
                        .push(MountedPartition {
                            device: format!("/dev/{dev_name}"),
                            mountpoint: mount.mountpoint.clone(),
                        });
                }
            }
        }

        if LIVE_MOUNTPOINTS.contains(&mount.mountpoint.as_str())
            && let Some(live_disk) =
                trace_live_disk(&mount.source, &mounts, &part_to_disk, &sys_block, dev_root)
        {
            live_disks.insert(live_disk);
        }
    }

    for swap_source in parse_swaps(proc_swaps) {
        if let Some(dev_name) = resolve_device_name(&swap_source, dev_root) {
            if let Some(whole_disk) = part_to_disk.get(&dev_name) {
                disk_mounts
                    .entry(whole_disk.clone())
                    .or_default()
                    .push(MountedPartition {
                        device: format!("/dev/{dev_name}"),
                        mountpoint: "[SWAP]".to_owned(),
                    });
            }
            if let Some(backing_disks) = holder_to_disks.get(&dev_name) {
                for whole_disk in backing_disks {
                    disk_mounts
                        .entry(whole_disk.clone())
                        .or_default()
                        .push(MountedPartition {
                            device: format!("/dev/{dev_name}"),
                            mountpoint: "[SWAP]".to_owned(),
                        });
                }
            }
        }
    }

    // Archiso releases the boot mount after copying the filesystem to RAM.
    if mounts
        .iter()
        .any(|mount| mount.mountpoint == LIVE_RAM_MOUNTPOINT)
        && let Some(live_disk) = trace_live_disk(
            LIVE_USB_LABEL_LINK,
            &mounts,
            &part_to_disk,
            &sys_block,
            dev_root,
        )
    {
        live_disks.insert(live_disk);
    }

    let by_id_map = collect_by_id_map(by_id_dir, dev_root);

    let mut result = Vec::with_capacity(raw_disks.len());
    for (name, model, serial, size_bytes, transport, removable, read_only, existing_partitions) in
        raw_disks
    {
        let device_path = format!("/dev/{name}");
        let disk_id = by_id_map
            .get(&name)
            .cloned()
            .unwrap_or_else(|| fallback_disk_id(&transport, &model, serial.as_deref(), size_bytes));
        let mut mounted = disk_mounts.remove(&name).unwrap_or_default();
        mounted.sort_by(|a, b| {
            a.device
                .cmp(&b.device)
                .then(a.mountpoint.cmp(&b.mountpoint))
        });
        mounted.dedup();

        result.push(DiskInfo {
            device_path,
            disk_id,
            model,
            serial,
            size_bytes,
            transport,
            removable,
            read_only,
            is_live_media: live_disks.contains(&name),
            mounted_partitions: mounted,
            existing_partitions,
        });
    }

    Ok(result)
}

#[derive(Debug, Clone)]
struct MountEntry {
    source: String,
    mountpoint: String,
}

fn parse_mounts(proc_mounts: &str) -> Vec<MountEntry> {
    proc_mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split_whitespace();
            let source = unescape_mount_field(fields.next()?);
            let mountpoint = unescape_mount_field(fields.next()?);
            Some(MountEntry { source, mountpoint })
        })
        .collect()
}

fn unescape_mount_field(raw: &str) -> String {
    raw.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

fn parse_swaps(proc_swaps: &str) -> Vec<String> {
    proc_swaps
        .lines()
        .skip(1)
        .filter_map(|line| {
            let source = line.split_whitespace().next()?;
            source
                .starts_with("/dev/")
                .then(|| unescape_mount_field(source))
        })
        .collect()
}

fn collect_block_holders(sys_block: &Path, start_dir: &Path) -> Vec<String> {
    let mut found = Vec::new();
    let mut visited = BTreeSet::new();
    let mut queue = vec![start_dir.join("holders")];
    while let Some(holders_dir) = queue.pop() {
        let Ok(entries) = fs::read_dir(&holders_dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if visited.insert(name.clone()) {
                found.push(name.clone());
                queue.push(sys_block.join(&name).join("holders"));
            }
        }
    }
    found
}

fn trace_live_disk(
    source: &str,
    mounts: &[MountEntry],
    part_to_disk: &BTreeMap<String, String>,
    sys_block: &Path,
    dev_root: &Path,
) -> Option<String> {
    let mut visited = BTreeSet::new();
    trace_live_disk_inner(
        source,
        mounts,
        part_to_disk,
        sys_block,
        dev_root,
        &mut visited,
    )
}

fn trace_live_disk_inner(
    source: &str,
    mounts: &[MountEntry],
    part_to_disk: &BTreeMap<String, String>,
    sys_block: &Path,
    dev_root: &Path,
    visited: &mut BTreeSet<String>,
) -> Option<String> {
    let dev_name = resolve_device_name(source, dev_root)?;
    if !visited.insert(dev_name.clone()) {
        return None;
    }
    if let Some(whole) = part_to_disk.get(&dev_name) {
        return Some(whole.clone());
    }
    if dev_name.starts_with("loop") {
        let backing = read_trimmed(&sys_block.join(&dev_name).join("loop/backing_file"))?;
        let mut best_mount: Option<&MountEntry> = None;
        for candidate in mounts {
            if candidate.mountpoint == "/" && backing.starts_with('/') {
                if best_mount.is_none() {
                    best_mount = Some(candidate);
                }
                continue;
            }
            if backing == candidate.mountpoint
                || (backing.starts_with(&candidate.mountpoint)
                    && backing.as_bytes().get(candidate.mountpoint.len()).copied() == Some(b'/'))
            {
                let replace = best_mount
                    .is_none_or(|prev| candidate.mountpoint.len() > prev.mountpoint.len());
                if replace {
                    best_mount = Some(candidate);
                }
            }
        }
        if let Some(backing_mount) = best_mount
            && backing_mount.source != source
        {
            return trace_live_disk_inner(
                &backing_mount.source,
                mounts,
                part_to_disk,
                sys_block,
                dev_root,
                visited,
            );
        }
    }
    None
}

fn resolve_device_name(source: &str, dev_root: &Path) -> Option<String> {
    if !source.starts_with("/dev/") {
        return None;
    }
    let rel = source.strip_prefix("/dev/")?;
    let candidate = dev_root.join(rel);
    if let Ok(resolved) = fs::canonicalize(&candidate)
        && let Some(name) = resolved.file_name().and_then(|n| n.to_str())
    {
        return Some(name.to_owned());
    }
    if let Ok(target) = fs::read_link(&candidate) {
        let joined = candidate
            .parent()
            .map_or_else(|| target.clone(), |parent| parent.join(&target));
        if let Some(name) = joined.file_name().and_then(|n| n.to_str()) {
            return Some(name.to_owned());
        }
    }
    Path::new(source)
        .file_name()
        .and_then(|n| n.to_str())
        .map(ToOwned::to_owned)
}

fn collect_by_id_map(by_id_dir: Option<&Path>, dev_root: &Path) -> BTreeMap<String, String> {
    let mut candidates: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let Some(dir) = by_id_dir else {
        return BTreeMap::new();
    };
    let Ok(entries) = fs::read_dir(dir) else {
        return BTreeMap::new();
    };

    for entry in entries.flatten() {
        let id_name = entry.file_name().to_string_lossy().into_owned();
        if is_partition_by_id(&id_name) {
            continue;
        }
        let link_path = entry.path();
        let resolved = fs::canonicalize(&link_path).or_else(|_| {
            fs::read_link(&link_path).map(|target| {
                if target.is_absolute() {
                    target
                } else {
                    normalize_relative(dir.join(target), dev_root)
                }
            })
        });
        if let Ok(path) = resolved
            && let Some(dev_name) = path.file_name().and_then(|n| n.to_str())
        {
            candidates
                .entry(dev_name.to_owned())
                .or_default()
                .push(id_name);
        }
    }

    let mut chosen = BTreeMap::new();
    for (dev_name, mut ids) in candidates {
        ids.sort_by_key(|id| (by_id_rank(id), id.clone()));
        if let Some(first) = ids.into_iter().next() {
            chosen.insert(dev_name, first);
        }
    }
    chosen
}

fn normalize_relative(path: PathBuf, _dev_root: &Path) -> PathBuf {
    let mut stack = Vec::new();
    for comp in path.components() {
        match comp {
            std::path::Component::ParentDir => {
                stack.pop();
            }
            std::path::Component::CurDir => {}
            other => stack.push(other),
        }
    }
    stack.iter().collect()
}

fn is_partition_by_id(name: &str) -> bool {
    if let Some((_, suffix)) = name.rsplit_once("-part") {
        !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit())
    } else {
        false
    }
}

fn by_id_rank(name: &str) -> u8 {
    if name.starts_with("virtio-") {
        0
    } else if name.starts_with("nvme-") {
        1
    } else if name.starts_with("ata-") {
        2
    } else if name.starts_with("scsi-") {
        3
    } else if name.starts_with("usb-") {
        4
    } else if name.starts_with("wwn-") {
        6
    } else {
        5
    }
}

fn fallback_disk_id(transport: &str, model: &str, serial: Option<&str>, size_bytes: u64) -> String {
    let model_slug: String = model.split_whitespace().collect::<Vec<_>>().join("_");
    let serial_part = serial.filter(|s| !s.is_empty()).unwrap_or("none");
    format!("{transport}:{model_slug}:{serial_part}:{size_bytes}")
}

fn should_ignore_block_device(name: &str) -> bool {
    ["loop", "ram", "zram", "dm-", "nbd", "fd", "mtd"]
        .iter()
        .any(|prefix| name.starts_with(prefix))
}

fn detect_transport(block_dir: &Path, name: &str) -> String {
    if name.starts_with("sr") {
        return "optical".to_owned();
    }
    if name.starts_with("nvme") {
        return "nvme".to_owned();
    }
    if name.starts_with("vd") {
        return "virtio".to_owned();
    }
    if name.starts_with("mmcblk") {
        return "mmc".to_owned();
    }
    let inspected = fs::canonicalize(block_dir.join("device"))
        .or_else(|_| fs::read_link(block_dir.join("device")))
        .or_else(|_| fs::canonicalize(block_dir))
        .unwrap_or_else(|_| block_dir.to_path_buf());
    let text = inspected.to_string_lossy();
    if text.contains("/usb") {
        "usb".to_owned()
    } else if text.contains("virtio") {
        "virtio".to_owned()
    } else if text.contains("nvme") {
        "nvme".to_owned()
    } else if text.contains("/ata") {
        "ata".to_owned()
    } else if text.contains("mmc") {
        "mmc".to_owned()
    } else if text.contains("scsi") {
        "scsi".to_owned()
    } else {
        "block".to_owned()
    }
}

fn read_trimmed(path: &Path) -> Option<String> {
    let content = fs::read_to_string(path).ok()?;
    let trimmed = content.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn read_u64(path: &Path) -> Option<u64> {
    read_trimmed(path)?.parse::<u64>().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;
    use tempfile::TempDir;

    fn write_file(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    #[test]
    fn partition_path_handles_nvme_and_virtio() {
        assert_eq!(partition_path("/dev/vda", 1), "/dev/vda1");
        assert_eq!(partition_path("/dev/sda", 2), "/dev/sda2");
        assert_eq!(partition_path("/dev/nvme0n1", 1), "/dev/nvme0n1p1");
        assert_eq!(partition_path("/dev/mmcblk0", 2), "/dev/mmcblk0p2");
    }

    #[test]
    fn discovers_disks_detects_live_loop_small_and_mounted_disks() {
        let tmp = TempDir::new().unwrap();
        let sys = tmp.path().join("sys");
        let dev = tmp.path().join("dev");
        let by_id = dev.join("disk/by-id");
        fs::create_dir_all(&by_id).unwrap();

        // /dev/sda: 1 GiB USB live stick mounted at /run/archiso/img_dev, loop0 backed by file on it
        let sda = sys.join("block/sda");
        write_file(&sda.join("size"), &(2 * 1024 * 1024).to_string()); // 1 GiB
        write_file(&sda.join("ro"), "0");
        write_file(&sda.join("removable"), "1");
        write_file(&sda.join("device/model"), "QEMU USB HARDDRIVE\n");
        write_file(&sda.join("sda1/partition"), "1");
        write_file(&sda.join("sda1/size"), &(2 * 1024 * 1000).to_string());
        write_file(&dev.join("sda"), "");
        write_file(&dev.join("sda1"), "");
        symlink("../../sda", by_id.join("usb-QEMU_LIVE_01")).unwrap();
        symlink("../../sda1", by_id.join("usb-QEMU_LIVE_01-part1")).unwrap();

        // /dev/loop0 backing file on /run/archiso/img_dev/astraos.iso
        write_file(
            &sys.join("block/loop0/loop/backing_file"),
            "/run/archiso/img_dev/astraos.iso\n",
        );
        write_file(&dev.join("loop0"), "");

        // /dev/vda: 12 GiB clean target disk
        let vda = sys.join("block/vda");
        write_file(&vda.join("size"), &(24 * 1024 * 1024).to_string()); // 12 GiB
        write_file(&vda.join("ro"), "0");
        write_file(&vda.join("removable"), "0");
        write_file(&vda.join("serial"), "ASTRA-TARGET-01\n");
        write_file(&vda.join("device/model"), "QEMU HARDDISK\n");
        write_file(&dev.join("vda"), "");
        symlink("../../vda", by_id.join("virtio-ASTRA-TARGET-01")).unwrap();

        // /dev/vdb: 2 GiB too-small disk
        let vdb = sys.join("block/vdb");
        write_file(&vdb.join("size"), &(4 * 1024 * 1024).to_string()); // 2 GiB
        write_file(&vdb.join("ro"), "0");
        write_file(&vdb.join("removable"), "0");
        write_file(&vdb.join("serial"), "ASTRA-SMALL-03\n");
        write_file(&vdb.join("device/model"), "QEMU HARDDISK\n");
        write_file(&dev.join("vdb"), "");
        symlink("../../vdb", by_id.join("virtio-ASTRA-SMALL-03")).unwrap();

        let proc_mounts = "\
/dev/sda1 /run/archiso/img_dev vfat ro 0 0
/dev/loop0 /run/archiso/bootmnt iso9660 ro 0 0
overlay / overlay rw 0 0
";
        let disks = discover_disks_from(&sys, proc_mounts, Some(&by_id), &dev).unwrap();
        assert_eq!(disks.len(), 3);

        let sda_info = disks.iter().find(|d| d.device_path == "/dev/sda").unwrap();
        assert!(sda_info.is_live_media);
        assert_eq!(sda_info.disk_id, "usb-QEMU_LIVE_01");
        assert_eq!(
            check_disk_eligibility(sda_info),
            DiskEligibility::Ineligible(vec![
                DiskRejectReason::IsLiveMedia,
                DiskRejectReason::TooSmall,
                DiskRejectReason::HasMountedPartitions,
            ])
        );

        let vda_info = disks.iter().find(|d| d.device_path == "/dev/vda").unwrap();
        assert!(!vda_info.is_live_media);
        assert_eq!(vda_info.disk_id, "virtio-ASTRA-TARGET-01");
        assert_eq!(vda_info.serial.as_deref(), Some("ASTRA-TARGET-01"));
        assert_eq!(check_disk_eligibility(vda_info), DiskEligibility::Eligible);

        let vdb_info = disks.iter().find(|d| d.device_path == "/dev/vdb").unwrap();
        assert_eq!(
            check_disk_eligibility(vdb_info),
            DiskEligibility::Ineligible(vec![DiskRejectReason::TooSmall])
        );
    }

    #[test]
    fn detects_active_luks_lvm_holders_and_swap_partitions() {
        let tmp = TempDir::new().unwrap();
        let sys = tmp.path().join("sys");
        let dev = tmp.path().join("dev");
        fs::create_dir_all(&dev).unwrap();

        // /dev/vda: 20 GiB disk with /dev/vda2 held by dm-0 (LUKS/LVM)
        let vda = sys.join("block/vda");
        write_file(&vda.join("size"), &(40 * 1024 * 1024).to_string());
        write_file(&vda.join("ro"), "0");
        write_file(&vda.join("removable"), "0");
        write_file(&vda.join("vda2/partition"), "2");
        write_file(&vda.join("vda2/size"), &(38 * 1024 * 1024).to_string());
        write_file(&vda.join("vda2/holders/dm-0"), "");
        write_file(&dev.join("vda"), "");
        write_file(&dev.join("dm-0"), "");

        // /dev/vdb: 20 GiB disk with active swap on /dev/vdb1
        let vdb = sys.join("block/vdb");
        write_file(&vdb.join("size"), &(40 * 1024 * 1024).to_string());
        write_file(&vdb.join("ro"), "0");
        write_file(&vdb.join("removable"), "0");
        write_file(&vdb.join("vdb1/partition"), "1");
        write_file(&vdb.join("vdb1/size"), &(4 * 1024 * 1024).to_string());
        write_file(&dev.join("vdb"), "");
        write_file(&dev.join("vdb1"), "");

        let swaps = "Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority\n\
                     /dev/vdb1                               partition\t2097148\t\t0\t\t-2\n";
        let disks =
            discover_disks_from_with_swaps(&sys, "/dev/dm-0 /mnt ext4 rw 0 0\n", swaps, None, &dev)
                .unwrap();

        let vda_info = disks.iter().find(|d| d.device_path == "/dev/vda").unwrap();
        assert_eq!(
            check_disk_eligibility(vda_info),
            DiskEligibility::Ineligible(vec![DiskRejectReason::HasMountedPartitions])
        );
        let vdb_info = disks.iter().find(|d| d.device_path == "/dev/vdb").unwrap();
        assert_eq!(
            check_disk_eligibility(vdb_info),
            DiskEligibility::Ineligible(vec![DiskRejectReason::HasMountedPartitions])
        );
    }
}
