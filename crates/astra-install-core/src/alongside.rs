use crate::disk::partition_path;
use serde::{Deserialize, Serialize};
use std::process::Command;

pub const ALONGSIDE_PLAN_VERSION: u32 = 2;
pub const MIN_ALONGSIDE_GIB: u64 = 8;

const SECTORS_PER_MIB: u64 = 2048;
const EFI_TYPE: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
const LINUX_TYPE: &str = "0fc63daf-8483-4772-8e79-3d69d8477de4";
const LINUX_ROOT_TYPE: &str = "4f68bce3-e8cd-4db1-96e7-fbcaf984b709";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PartitionIdentity {
    pub uuid: String,
    pub part_uuid: String,
    pub start: u64,
    pub sectors: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlongsideLayout {
    pub disk_uuid: String,
    pub efi: PartitionIdentity,
    pub existing: PartitionIdentity,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlongsidePlan {
    pub size_gib: u64,
    pub layout: AlongsideLayout,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AlongsideGeometry {
    pub existing_sectors: u64,
    pub new_start: u64,
    pub new_sectors: u64,
}

impl AlongsideLayout {
    pub fn inspect(disk: &str) -> Option<Self> {
        let output = disk_rows(disk)?;
        let mut rows = output.lines();
        let layout = read_layout(disk, &mut rows)?;
        rows.next().is_none().then_some(layout)
    }

    pub fn max_gib(&self) -> u64 {
        self.existing.sectors.saturating_sub(SECTORS_PER_MIB) / (1024 * SECTORS_PER_MIB)
    }
}

impl AlongsidePlan {
    pub fn geometry(&self) -> Option<AlongsideGeometry> {
        if !(MIN_ALONGSIDE_GIB..=self.layout.max_gib()).contains(&self.size_gib) {
            return None;
        }
        let new_sectors = self.size_gib * 1024 * SECTORS_PER_MIB;
        let existing = &self.layout.existing;
        let available = existing.sectors.checked_sub(new_sectors)?;
        let new_start =
            (existing.start.checked_add(available)? / SECTORS_PER_MIB) * SECTORS_PER_MIB;
        let existing_sectors = new_start.checked_sub(existing.start)?;
        (existing_sectors > 0).then_some(AlongsideGeometry {
            existing_sectors,
            new_start,
            new_sectors,
        })
    }

    pub fn matches_partitioned_disk(&self, disk: &str) -> bool {
        let Some(geometry) = self.geometry() else {
            return false;
        };
        let Some(output) = disk_rows(disk) else {
            return false;
        };
        let mut rows = output.lines();
        let Some(layout) = read_layout(disk, &mut rows) else {
            return false;
        };
        let Some(new) = rows.next() else { return false };
        let mut expected = self.layout.clone();
        expected.existing.sectors = geometry.existing_sectors;
        layout == expected
            && field(new, "NAME") == Some(partition_path(disk, 3).as_str())
            && field(new, "TYPE") == Some("part")
            && field(new, "RO") == Some("0")
            && field(new, "PARTTYPE") == Some(LINUX_ROOT_TYPE)
            && field(new, "FSTYPE") == Some("")
            && number(new, "START") == Some(geometry.new_start)
            && number(new, "SIZE") == geometry.new_sectors.checked_mul(512)
            && rows.next().is_none()
    }
}

fn disk_rows(disk: &str) -> Option<String> {
    let output = Command::new("lsblk")
        .args([
            "--pairs",
            "--bytes",
            "--paths",
            "--output",
            "NAME,TYPE,PTTYPE,PTUUID,PARTTYPE,PARTUUID,FSTYPE,UUID,START,SIZE,LOG-SEC,RO",
            "--",
            disk,
        ])
        .output()
        .ok()?;
    output.status.success().then_some(())?;
    String::from_utf8(output.stdout).ok()
}

fn read_layout(disk: &str, rows: &mut std::str::Lines<'_>) -> Option<AlongsideLayout> {
    let disk_row = rows.next()?;
    let efi = rows.next()?;
    let existing = rows.next()?;
    if field(disk_row, "NAME") != Some(disk)
        || field(disk_row, "TYPE") != Some("disk")
        || field(disk_row, "PTTYPE") != Some("gpt")
        || field(disk_row, "LOG-SEC") != Some("512")
        || field(disk_row, "RO") != Some("0")
        || field(efi, "PARTTYPE") != Some(EFI_TYPE)
        || !matches!(
            field(existing, "PARTTYPE"),
            Some(LINUX_TYPE | LINUX_ROOT_TYPE)
        )
    {
        return None;
    }
    let layout = AlongsideLayout {
        disk_uuid: identifier(disk_row, "PTUUID")?,
        efi: read_partition(efi, &partition_path(disk, 1), "vfat")?,
        existing: read_partition(existing, &partition_path(disk, 2), "ext4")?,
    };
    let disk_sectors = number(disk_row, "SIZE")? / 512;
    (layout.efi.start.checked_add(layout.efi.sectors)? <= layout.existing.start
        && layout.existing.start.checked_add(layout.existing.sectors)? <= disk_sectors)
        .then_some(layout)
}

fn read_partition(row: &str, path: &str, filesystem: &str) -> Option<PartitionIdentity> {
    if field(row, "NAME") != Some(path)
        || field(row, "TYPE") != Some("part")
        || field(row, "FSTYPE") != Some(filesystem)
        || field(row, "RO") != Some("0")
    {
        return None;
    }
    let size = number(row, "SIZE")?;
    if size == 0 || size % 512 != 0 {
        return None;
    }
    Some(PartitionIdentity {
        uuid: identifier(row, "UUID")?,
        part_uuid: identifier(row, "PARTUUID")?,
        start: number(row, "START")?,
        sectors: size / 512,
    })
}

fn field<'a>(row: &'a str, key: &str) -> Option<&'a str> {
    row.split_ascii_whitespace().find_map(|pair| {
        let (name, value) = pair.split_once('=')?;
        (name == key)
            .then_some(value)?
            .strip_prefix('"')?
            .strip_suffix('"')
    })
}

fn number(row: &str, key: &str) -> Option<u64> {
    field(row, key)?.parse().ok()
}

fn identifier(row: &str, key: &str) -> Option<String> {
    let value = field(row, key)?;
    (!value.is_empty() && value.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-'))
        .then(|| value.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn makes_room_for_exact_size_and_keeps_the_old_partition_start() {
        let partition = PartitionIdentity {
            uuid: "a".into(),
            part_uuid: "b".into(),
            start: 1050624,
            sectors: 999161856,
        };
        let mut plan = AlongsidePlan {
            size_gib: 100,
            layout: AlongsideLayout {
                disk_uuid: "c".into(),
                efi: partition.clone(),
                existing: partition,
            },
        };
        let geometry = plan.geometry().unwrap();
        assert_eq!(geometry.new_sectors, 100 * 2097152);
        assert_eq!(geometry.new_start, 1050624 + geometry.existing_sectors);
        assert_eq!(geometry.new_start % 2048, 0);
        assert!(geometry.new_start + geometry.new_sectors <= 1050624 + 999161856);
        plan.size_gib = u64::MAX;
        assert!(plan.geometry().is_none());
    }
}
