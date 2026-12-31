//! Turn what each host says about its drives into one list.
//!
//! The disk tools share this list: lsblk shows it, eject and probe choose a
//! target from it, and probe refuses the drive that the system starts from.
//!
//! This module makes no system call and names no type of a host crate, so
//! its tests run on every host.

use anyhow::Result;
use serde::Serialize;

pub mod linux;
pub mod macos;
pub mod windows;

/// One whole drive.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Disk {
    /// The name that the host gives: sda, disk4, or 2 for PhysicalDrive2.
    pub id: String,
    /// The path of the device, as a person types it.
    pub path: String,
    /// The path to read and write the drive with no cache of the host.
    pub raw_path: String,
    pub size: u64,
    pub model: Option<String>,
    pub serial: Option<String>,
    /// USB, SATA, NVMe, SD, and so on.
    pub bus: Option<String>,
    pub removable: bool,
    /// The drive holds the running system, or a part of it.
    pub system: bool,
    pub read_only: bool,
    /// The drive is a file or a container that the host made, and not a
    /// device.
    pub virtual_disk: bool,
    /// The file system on the whole drive, when it has no partition table.
    pub filesystem: Option<String>,
    pub label: Option<String>,
    pub mount: Option<String>,
    pub partitions: Vec<Partition>,
    /// Each mount of the drive and of its partitions, the oldest first. The
    /// `mount` fields show only the first mount of each device.
    #[serde(skip)]
    pub mounts: Vec<Mounted>,
    /// The host did not say which drive holds `/`, so this drive can be the
    /// one, also when `system` is false.
    #[serde(skip)]
    pub root_unknown: bool,
    /// For an APFS container: the partitions that hold it. The container is
    /// a part of another drive, and not a drive.
    #[serde(skip)]
    pub stores: Vec<String>,
    /// The devices that use the drive or a partition of it, such as an open
    /// encrypted volume, a RAID, or a pool of ZFS.
    #[serde(skip)]
    pub held: Vec<String>,
    /// A number that the host gives to each drive that it attaches, and
    /// never gives again. Linux 5.15 and later have it.
    #[serde(skip)]
    pub sequence: Option<String>,
}

/// One mount of a device.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mounted {
    /// The path of the device, such as `/dev/sdb1`.
    pub device: String,
    pub point: String,
}

impl Disk {
    /// Each mount of the drive and of its partitions, the oldest first. A
    /// host that gives only one mount for each device fills the `mount`
    /// fields only, and those are the answer then.
    pub fn mounted(&self) -> Vec<Mounted> {
        if !self.mounts.is_empty() {
            return self.mounts.clone();
        }
        std::iter::once((&self.path, &self.mount))
            .chain(self.partitions.iter().map(|p| (&p.path, &p.mount)))
            .filter_map(|(device, point)| {
                Some(Mounted {
                    device: device.clone(),
                    point: point.clone()?,
                })
            })
            .collect()
    }
}

/// One partition or volume of a drive.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Partition {
    pub id: String,
    pub path: String,
    pub size: u64,
    pub filesystem: Option<String>,
    pub label: Option<String>,
    pub mount: Option<String>,
}

fn text(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// Find the drive that a person names. Each form that a tool of the host
/// shows is accepted: `sdb` and `/dev/sdb`, `disk4`, `/dev/disk4` and
/// `/dev/rdisk4`, `2`, `PhysicalDrive2` and `\\.\PhysicalDrive2`. A name of a
/// partition, or its mount point such as `/Volumes/STICK` or `E:`, gives the
/// drive that holds it.
///
/// A mount point that is the same to the letter comes before one that
/// differs in the case only. When more than one drive has the mount point,
/// none is chosen, because a tool can erase the drive. A volume of an APFS
/// container gives the drive that the container is on.
pub fn select<'a>(disks: &'a [Disk], name: &str) -> Result<&'a Disk> {
    let name = name.trim();
    let bare = name
        .trim_start_matches("\\\\.\\")
        .trim_start_matches("/dev/r")
        .trim_start_matches("/dev/");
    let lower = bare.to_ascii_lowercase();
    let bare = lower.strip_prefix("physicaldrive").unwrap_or(&lower);
    let point = name.trim_end_matches(['/', '\\']);
    let mounted_at = |same: &dyn Fn(&str) -> bool| -> Vec<&Disk> {
        let at = |m: &Mounted| {
            let m = m.point.trim_end_matches(['/', '\\']);
            !m.is_empty() && same(m)
        };
        let mut found: Vec<&Disk> = Vec::new();
        for disk in disks.iter().filter(|d| d.mounted().iter().any(at)) {
            for drive in under(disks, disk) {
                if !found.iter().any(|f| f.id == drive.id) {
                    found.push(drive);
                }
            }
        }
        found
    };
    let matches = |disk: &Disk| {
        disk.id.eq_ignore_ascii_case(bare)
            || disk.path.eq_ignore_ascii_case(name)
            || disk.raw_path.eq_ignore_ascii_case(name)
            || disk
                .partitions
                .iter()
                .any(|p| p.id.eq_ignore_ascii_case(bare) || p.path.eq_ignore_ascii_case(name))
                && !disk.partitions.iter().any(|p| p.id.parse::<u32>().is_ok())
    };
    if let Some(disk) = disks.iter().find(|d| matches(d)) {
        return Ok(disk);
    }
    let mut found = mounted_at(&|m| m == point);
    if found.is_empty() {
        found = mounted_at(&|m| m.eq_ignore_ascii_case(point));
    }
    match found[..] {
        [disk] => Ok(disk),
        [] => anyhow::bail!("no drive has the name `{name}`. `att lsblk` lists the drives"),
        _ => {
            let ids: Vec<&str> = found.iter().map(|d| d.id.as_str()).collect();
            anyhow::bail!(
                "`{name}` is the mount point of more than one drive: {}. Give the name of the drive",
                ids.join(", ")
            )
        }
    }
}

/// The drives that hold an APFS container, or the disk itself when it is not
/// a container. A container on a drive that is not in the list gives the
/// container, and the tools that write refuse it.
fn under<'a>(disks: &'a [Disk], disk: &'a Disk) -> Vec<&'a Disk> {
    let drives: Vec<&Disk> = disks
        .iter()
        .filter(|d| d.partitions.iter().any(|p| disk.stores.contains(&p.id)))
        .collect();
    if drives.is_empty() {
        vec![disk]
    } else {
        drives
    }
}

/// Compare two names so that a number in them counts as a number: sda2
/// comes before sda10.
pub fn natural_cmp(a: &str, b: &str) -> std::cmp::Ordering {
    let split = |s: &str| {
        let digits = s.len() - s.trim_end_matches(|c: char| c.is_ascii_digit()).len();
        let (head, tail) = s.split_at(s.len() - digits);
        (head.to_owned(), tail.parse::<u64>().unwrap_or(0))
    };
    split(a).cmp(&split(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn select_takes_the_exact_mount_point_first() {
        let disk = |id: &str, mount: &str| Disk {
            id: id.to_owned(),
            partitions: vec![Partition {
                id: format!("{id}1"),
                mount: Some(mount.to_owned()),
                ..Partition::default()
            }],
            ..Disk::default()
        };
        let disks = [disk("sdb", "/mnt/Backup"), disk("sdc", "/mnt/backup")];
        assert_eq!(select(&disks, "/mnt/backup").unwrap().id, "sdc");
        assert_eq!(select(&disks, "/mnt/Backup/").unwrap().id, "sdb");
        let error = select(&disks, "/mnt/BACKUP").unwrap_err().to_string();
        assert!(error.contains("sdb, sdc"), "{error}");
        assert_eq!(select(&disks[..1], "/mnt/BACKUP").unwrap().id, "sdb");

        let twice = [disk("sdb", "/mnt/x"), disk("sdc", "/mnt/x")];
        assert!(select(&twice, "/mnt/x").is_err());
    }

    #[test]
    fn select_takes_each_form_of_a_name() {
        let disk = |id: &str, path: &str, raw: &str, part: &str| Disk {
            id: id.to_owned(),
            path: path.to_owned(),
            raw_path: raw.to_owned(),
            partitions: vec![Partition {
                id: part.to_owned(),
                path: format!("/dev/{part}"),
                ..Partition::default()
            }],
            ..Disk::default()
        };
        let disks = [
            disk("disk4", "/dev/disk4", "/dev/rdisk4", "disk4s1"),
            disk("sdb", "/dev/sdb", "/dev/sdb", "sdb1"),
            disk("2", "\\\\.\\PhysicalDrive2", "\\\\.\\PhysicalDrive2", "1"),
        ];
        for name in [
            "disk4",
            "/dev/disk4",
            "/dev/rdisk4",
            "disk4s1",
            "/dev/disk4s1",
        ] {
            assert_eq!(select(&disks, name).unwrap().id, "disk4", "{name}");
        }
        for name in ["sdb", "/dev/sdb", "sdb1"] {
            assert_eq!(select(&disks, name).unwrap().id, "sdb", "{name}");
        }
        for name in [
            "2",
            "PhysicalDrive2",
            "\\\\.\\PhysicalDrive2",
            "physicaldrive2",
        ] {
            assert_eq!(select(&disks, name).unwrap().id, "2", "{name}");
        }
        assert!(
            select(&disks, "1").is_err(),
            "a partition number of Windows is no drive"
        );
        assert!(select(&disks, "sdc").is_err());
    }

    #[test]
    fn natural_cmp_counts_the_number_at_the_end() {
        let mut names = vec!["sda10", "sda2", "sda1", "nvme0n1"];
        names.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(names, ["nvme0n1", "sda1", "sda2", "sda10"]);
    }
}
