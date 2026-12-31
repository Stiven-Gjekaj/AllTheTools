//! Turn what each host says about its drives into one list.
//!
//! The disk tools share this list: lsblk shows it, eject and probe choose a
//! target from it, and probe refuses the drive that the system starts from.
//!
//! This module makes no system call and names no type of a host crate, so
//! its tests run on every host.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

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

// ---------------------------------------------------------------- Linux --

/// What the Linux host file reads for one block device in /sys/block.
#[derive(Debug, Clone, Default)]
pub struct SysBlock {
    pub name: String,
    /// The target of the link /sys/block/<name>, which names the bus.
    pub link: String,
    /// The files of the directory, and of its `device` directory with the
    /// prefix `device/`.
    pub files: BTreeMap<String, String>,
    pub partitions: Vec<SysPartition>,
}

#[derive(Debug, Clone, Default)]
pub struct SysPartition {
    pub name: String,
    pub files: BTreeMap<String, String>,
}

/// The bus of a block device, from the path of its link in sysfs.
pub fn linux_bus(link: &str) -> Option<String> {
    let bus = if link.contains("/usb") {
        "USB"
    } else if link.contains("/nvme") {
        "NVMe"
    } else if link.contains("/mmc") {
        "SD/MMC"
    } else if link.contains("/virtio") {
        "Virtio"
    } else if link.contains("/ata") {
        "SATA"
    } else if link.contains("/host") && link.contains("/target") {
        "SCSI"
    } else {
        return None;
    };
    Some(bus.to_owned())
}

/// Undo the escapes of a name in /proc. The kernel writes a space, a tab, a
/// line feed and a backslash as three octal digits, such as `\040`. One pass
/// from left to right reads each escape one time, so `\134040` gives the
/// text `\040` and not a space.
pub fn unescape(field: &str) -> String {
    let mut out = Vec::with_capacity(field.len());
    let mut rest = field.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        let escape = match rest {
            [b'\\', a @ b'0'..=b'3', b @ b'0'..=b'7', c @ b'0'..=b'7', ..] => {
                Some((a - b'0') * 64 + (b - b'0') * 8 + (c - b'0'))
            }
            _ => None,
        };
        match escape {
            Some(byte) => {
                out.push(byte);
                rest = &rest[4..];
            }
            None => {
                out.push(first);
                rest = after;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// One line of /proc/self/mountinfo.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinuxMount {
    /// The device number `major:minor`. A file system that is on no block
    /// device, or on more than one, has a number that starts with `0:`.
    pub dev: String,
    pub point: String,
    /// The type of the file system.
    pub kind: String,
    /// What the file system says that it comes from, such as `/dev/sda3`.
    pub source: String,
}

/// Read the mounts of /proc/self/mountinfo, the oldest first.
pub fn linux_mounts(mountinfo: &str) -> Vec<LinuxMount> {
    mountinfo
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(' ').collect();
            // A field with one hyphen ends the optional fields. The type and
            // the source come after it.
            let end = fields.iter().skip(6).position(|f| *f == "-").map(|n| n + 6);
            let after = |n: usize| {
                end.and_then(|end| fields.get(end + n))
                    .map(|f| unescape(f))
                    .unwrap_or_default()
            };
            Some(LinuxMount {
                dev: (*fields.get(2)?).to_owned(),
                point: unescape(fields.get(4)?),
                kind: after(1),
                source: after(2),
            })
        })
        .collect()
}

/// The active swap devices and swap files of /proc/swaps.
pub fn linux_swaps(swaps: &str) -> Vec<String> {
    swaps
        .lines()
        .filter_map(|line| line.split_whitespace().next())
        .filter(|name| name.starts_with('/'))
        .map(unescape)
        .collect()
}

/// Read the file system and its label from a database file of udev,
/// /run/udev/data/b<major>:<minor>.
pub fn linux_udev(data: &str) -> (Option<String>, Option<String>) {
    let mut kind = None;
    let mut label = None;
    let mut encoded = None;
    for line in data.lines() {
        if let Some(value) = line.strip_prefix("E:ID_FS_TYPE=") {
            kind = text(Some(value));
        } else if let Some(value) = line.strip_prefix("E:ID_FS_LABEL=") {
            label = text(Some(value));
        } else if let Some(value) = line.strip_prefix("E:ID_FS_LABEL_ENC=") {
            encoded = text(Some(&unescape_hex(value)));
        }
    }
    // The plain label has `_` for a space and for other characters.
    (kind, encoded.or(label))
}

/// Undo the escapes of a name of udev, such as `\x20` for a space.
fn unescape_hex(value: &str) -> String {
    let digit = |b: u8| (b as char).to_digit(16).map(|n| n as u8);
    let mut out = Vec::with_capacity(value.len());
    let mut rest = value.as_bytes();
    while let Some((&first, after)) = rest.split_first() {
        if let [b'\\', b'x', a, b, tail @ ..] = rest
            && let (Some(a), Some(b)) = (digit(*a), digit(*b))
        {
            out.push(a * 16 + b);
            rest = tail;
        } else {
            out.push(first);
            rest = after;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// What the Linux host file gives for the list, next to the block devices.
pub struct LinuxHost<'a> {
    /// The text of /proc/self/mountinfo.
    pub mountinfo: &'a str,
    /// The text of /proc/swaps.
    pub swaps: &'a str,
    /// The database text of udev for a device number.
    pub udev: &'a dyn Fn(&str) -> Option<String>,
    /// The devices under a device mapper or a RAID.
    pub slaves: &'a dyn Fn(&str) -> Vec<String>,
    /// The name in /sys of a device path, through each link: `dm-0` for
    /// `/dev/mapper/root`.
    pub device: &'a dyn Fn(&str) -> Option<String>,
    /// Each device of the btrfs file system that has this device.
    pub btrfs: &'a dyn Fn(&str) -> Vec<String>,
}

/// The mount points that hold a part of the running system.
const SYSTEM_POINTS: [&str; 10] = [
    "/",
    "/boot",
    "/boot/efi",
    "/boot/firmware",
    "/efi",
    "/usr",
    "/var",
    "/home",
    "/nix",
    "/sysroot",
];

/// The block devices of Linux, and what lies on them.
struct LinuxTree<'a> {
    blocks: &'a [SysBlock],
    host: &'a LinuxHost<'a>,
    mounts: Vec<LinuxMount>,
    /// The name of each drive and partition, by its device number.
    names: HashMap<String, String>,
}

impl<'a> LinuxTree<'a> {
    fn new(blocks: &'a [SysBlock], host: &'a LinuxHost<'a>) -> Self {
        let mut names = HashMap::new();
        for block in blocks {
            let parts = block.partitions.iter().map(|p| (&p.name, &p.files));
            for (name, files) in std::iter::once((&block.name, &block.files)).chain(parts) {
                if let Some(dev) = files.get("dev") {
                    names.insert(dev.trim().to_owned(), name.clone());
                }
            }
        }
        LinuxTree {
            blocks,
            host,
            mounts: linux_mounts(host.mountinfo),
            names,
        }
    }

    fn known(&self, name: &str) -> bool {
        self.names.values().any(|n| n == name)
    }

    /// The devices that hold a mount. It is empty when nothing says which.
    fn devices(&self, mount: &LinuxMount) -> Vec<String> {
        if let Some(name) = self.names.get(&mount.dev) {
            return vec![name.clone()];
        }
        match mount.kind.as_str() {
            // btrfs has a device number of its own, and names one of its
            // devices as the source.
            "btrfs" => {
                let Some(name) = (self.host.device)(&mount.source) else {
                    return Vec::new();
                };
                let mut all = (self.host.btrfs)(&name);
                all.push(name);
                all.sort();
                all.dedup();
                all.retain(|n| self.known(n));
                all
            }
            // bcachefs names each of its devices, with a colon between them.
            // The path of one device can hold a colon too.
            "bcachefs" => {
                let device = self.host.device;
                let mut all: Vec<String> = match device(&mount.source) {
                    Some(name) => vec![name],
                    None => mount.source.split(':').filter_map(device).collect(),
                };
                all.retain(|n| self.known(n));
                all
            }
            // The source of ZFS is a pool. Each member of a pool counts,
            // because nothing here says which pool has which member.
            "zfs" => {
                let mut all: Vec<String> = self
                    .names
                    .iter()
                    .filter(|(dev, _)| {
                        let data = (self.host.udev)(dev).unwrap_or_default();
                        linux_udev(&data).0.as_deref() == Some("zfs_member")
                    })
                    .map(|(_, name)| name.clone())
                    .collect();
                all.sort();
                all
            }
            _ => Vec::new(),
        }
    }

    /// The devices that hold a file, from the mount with the longest path
    /// that starts the path of the file.
    fn holders(&self, file: &str) -> Vec<String> {
        let file = std::path::Path::new(file);
        self.mounts
            .iter()
            .filter(|m| file.starts_with(&m.point))
            .max_by_key(|m| m.point.len())
            .map(|m| self.devices(m))
            .unwrap_or_default()
    }

    /// Each device under these devices, and these devices too. The second
    /// value is false when the way down stops before a real device.
    fn down(&self, names: Vec<String>) -> (HashSet<String>, bool) {
        let mut seen = HashSet::new();
        let mut complete = !names.is_empty();
        let mut queue = names;
        while let Some(name) = queue.pop() {
            if !seen.insert(name.clone()) {
                continue;
            }
            let block = self
                .blocks
                .iter()
                .find(|b| b.name == name || b.partitions.iter().any(|p| p.name == name));
            let mut under = (self.host.slaves)(&name);
            // A partition of a virtual device lies on that device.
            if let Some(block) = block
                && block.name != name
                && linux_virtual(&block.link)
            {
                under.push(block.name.clone());
            }
            if let Some(file) = block.and_then(|b| b.files.get("loop/backing_file")) {
                under.extend(self.holders(file.trim_end_matches('\n')));
            }
            if under.is_empty() && block.is_none_or(|b| linux_virtual(&b.link)) {
                complete = false;
            }
            queue.extend(under);
        }
        // A loop device whose file seems to lie on itself has no end.
        let real = self.blocks.iter().any(|b| {
            !linux_virtual(&b.link)
                && (seen.contains(&b.name) || b.partitions.iter().any(|p| seen.contains(&p.name)))
        });
        (seen, complete && real)
    }

    /// The devices of the running system. The second value is false when the
    /// drive of `/` is not known.
    fn system(&self) -> (HashSet<String>, bool) {
        // A later mount hides an earlier one at the same point.
        let last = |point: &str| self.mounts.iter().rev().find(|m| m.point == point);
        let mut root = last("/");
        // An image-based system has an overlay as `/`, and the real root at
        // /sysroot.
        if root.is_some_and(|m| m.kind == "overlay" && self.devices(m).is_empty()) {
            root = last("/sysroot");
        }
        let (mut all, known) = self.down(root.map(|m| self.devices(m)).unwrap_or_default());
        for mount in &self.mounts {
            if SYSTEM_POINTS.contains(&mount.point.as_str()) {
                all.extend(self.down(self.devices(mount)).0);
            }
        }
        for swap in linux_swaps(self.host.swaps) {
            let device = (self.host.device)(&swap).filter(|name| self.known(name));
            let names = device.map_or_else(|| self.holders(&swap), |name| vec![name]);
            all.extend(self.down(names).0);
        }
        (all, known)
    }
}

/// The device path of a name in /sys. The kernel writes `!` there for a slash
/// in the name.
fn linux_path(name: &str) -> String {
    format!("/dev/{}", name.replace('!', "/"))
}

/// True for a device that the kernel made, such as a loop device. A real
/// NVMe drive with more than one path is under /virtual/nvme-subsystem/.
fn linux_virtual(link: &str) -> bool {
    link.contains("/virtual/block/")
}

/// Make the list of drives of Linux.
///
/// A drive holds the system when `/`, another mount of the system, or a swap
/// is on it, down through each device mapper and loop device. When the drive
/// of `/` is not known, each drive with a mount counts as a system drive, and
/// each drive says that the root is not known.
pub fn linux(blocks: &[SysBlock], host: &LinuxHost<'_>) -> Vec<Disk> {
    let tree = LinuxTree::new(blocks, host);
    let (system_names, root_known) = tree.system();
    let udev = host.udev;
    // Each pair is a device and what uses it.
    let mut held: Vec<(String, String)> = blocks
        .iter()
        .flat_map(|b| {
            (host.slaves)(&b.name)
                .into_iter()
                .map(|under| (under, b.name.clone()))
        })
        .collect();
    if let Some(pool) = tree.mounts.iter().find(|m| m.kind == "zfs") {
        held.extend(
            tree.devices(pool)
                .into_iter()
                .map(|name| (name, "a pool of ZFS".to_owned())),
        );
    }
    let mounts: Vec<(Vec<String>, &str)> = tree
        .mounts
        .iter()
        // A mount of ZFS names no device, so nothing can unmount a device
        // for it.
        .filter(|m| m.kind != "zfs")
        .map(|m| (tree.devices(m), m.point.as_str()))
        .collect();

    let mut out = Vec::new();
    for block in blocks {
        let get = |name: &str| block.files.get(name).map(|v| v.trim());
        let number = |name: &str| get(name).and_then(|v| v.parse::<u64>().ok());
        let size = number("size").unwrap_or(0) * 512;
        if size == 0 || block.name.starts_with("ram") || block.name.starts_with("zram") {
            continue;
        }
        let model = match (text(get("device/vendor")), text(get("device/model"))) {
            (Some(vendor), Some(model)) if !model.starts_with(&vendor) => {
                Some(format!("{vendor} {model}"))
            }
            (_, Some(model)) => Some(model),
            (vendor, None) => vendor,
        };
        let own =
            |name: &String| *name == block.name || block.partitions.iter().any(|p| p.name == *name);
        let mounted: Vec<Mounted> = mounts
            .iter()
            .filter_map(|(names, point)| {
                Some(Mounted {
                    device: linux_path(names.iter().find(|n| own(n))?),
                    point: (*point).to_owned(),
                })
            })
            .collect();
        let first_mount = |path: &str| {
            mounted
                .iter()
                .find(|m| m.device == path)
                .map(|m| m.point.clone())
        };
        let (filesystem, label) = udev(get("dev").unwrap_or_default())
            .map(|d| linux_udev(&d))
            .unwrap_or_default();
        let partitions: Vec<Partition> = block
            .partitions
            .iter()
            .map(|part| {
                let dev = part
                    .files
                    .get("dev")
                    .map(|d| d.trim().to_owned())
                    .unwrap_or_default();
                let (filesystem, label) = udev(&dev).map(|d| linux_udev(&d)).unwrap_or_default();
                Partition {
                    id: part.name.clone(),
                    path: linux_path(&part.name),
                    size: part
                        .files
                        .get("size")
                        .and_then(|v| v.trim().parse::<u64>().ok())
                        .unwrap_or(0)
                        * 512,
                    filesystem,
                    label,
                    mount: first_mount(&linux_path(&part.name)),
                }
            })
            .collect();
        let is_virtual = linux_virtual(&block.link);
        let system =
            system_names.iter().any(own) || (!root_known && !is_virtual && !mounted.is_empty());
        let bus = linux_bus(&block.link);
        out.push(Disk {
            id: block.name.clone(),
            path: linux_path(&block.name),
            raw_path: linux_path(&block.name),
            size,
            model,
            serial: text(get("device/serial")),
            removable: get("removable") == Some("1") || bus.as_deref() == Some("USB"),
            system,
            read_only: get("ro") == Some("1"),
            virtual_disk: is_virtual,
            bus,
            filesystem,
            label,
            mount: first_mount(&linux_path(&block.name)),
            partitions,
            mounts: mounted,
            root_unknown: !root_known,
            held: held
                .iter()
                .filter(|(under, _)| own(under))
                .map(|(_, by)| by.clone())
                .collect(),
            sequence: text(get("diskseq")),
            ..Disk::default()
        });
    }
    out.sort_by(|a, b| natural_cmp(&a.id, &b.id));
    out
}

// ---------------------------------------------------------------- macOS --

fn plist_value(bytes: &[u8]) -> Result<plist::Value> {
    plist::Value::from_reader_xml(bytes).context("diskutil gave a property list that is not valid")
}

/// One whole disk of `diskutil list -plist`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacWhole {
    pub id: String,
    pub size: u64,
    pub partitions: Vec<Partition>,
    /// For an APFS container: the partitions that hold it.
    pub stores: Vec<String>,
}

/// Read the whole disks of `diskutil list -plist`, with their partitions and
/// their APFS volumes.
pub fn mac_list(bytes: &[u8]) -> Result<Vec<MacWhole>> {
    let value = plist_value(bytes)?;
    let all = value
        .as_dictionary()
        .and_then(|d| d.get("AllDisksAndPartitions"))
        .and_then(plist::Value::as_array)
        .context("diskutil gave no list of disks")?;
    let mut out = Vec::new();
    for entry in all {
        let Some(dict) = entry.as_dictionary() else {
            continue;
        };
        let string =
            |d: &plist::Dictionary, key: &str| text(d.get(key).and_then(plist::Value::as_string));
        let Some(id) = string(dict, "DeviceIdentifier") else {
            continue;
        };
        let mut partitions = Vec::new();
        for (key, apfs) in [("Partitions", false), ("APFSVolumes", true)] {
            for part in dict
                .get(key)
                .and_then(plist::Value::as_array)
                .into_iter()
                .flatten()
            {
                let Some(part) = part.as_dictionary() else {
                    continue;
                };
                let Some(part_id) = string(part, "DeviceIdentifier") else {
                    continue;
                };
                let filesystem = if apfs {
                    Some("apfs".to_owned())
                } else {
                    string(part, "Content").map(|c| mac_content(&c))
                };
                partitions.push(Partition {
                    path: format!("/dev/{part_id}"),
                    id: part_id,
                    size: part
                        .get("Size")
                        .and_then(plist::Value::as_unsigned_integer)
                        .unwrap_or(0),
                    filesystem,
                    label: string(part, "VolumeName"),
                    mount: string(part, "MountPoint"),
                });
            }
        }
        let stores = dict
            .get("APFSPhysicalStores")
            .and_then(plist::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|s| {
                s.as_dictionary()
                    .and_then(|s| string(s, "DeviceIdentifier"))
            })
            .collect();
        out.push(MacWhole {
            size: dict
                .get("Size")
                .and_then(plist::Value::as_unsigned_integer)
                .unwrap_or(0),
            id,
            partitions,
            stores,
        });
    }
    Ok(out)
}

/// A short name for the content of a partition of diskutil.
fn mac_content(content: &str) -> String {
    match content {
        "DOS_FAT_32" | "Windows_FAT_32" | "DOS_FAT_16" | "DOS_FAT_12" => "vfat",
        "Apple_HFS" => "hfs",
        "Apple_APFS" => "apfs container",
        "EFI" => "EFI",
        "Windows_NTFS" => "ntfs",
        "Linux" | "Linux Filesystem" => "linux",
        "Linux_Swap" => "swap",
        other => other,
    }
    .to_owned()
}

/// What `diskutil info -plist` says about one disk or one volume.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MacInfo {
    pub id: String,
    pub model: Option<String>,
    pub bus: Option<String>,
    pub internal: bool,
    pub removable: bool,
    pub writable: bool,
    pub virtual_disk: bool,
    pub parent: Option<String>,
    pub stores: Vec<String>,
    pub filesystem: Option<String>,
}

pub fn mac_info(bytes: &[u8]) -> Result<MacInfo> {
    let value = plist_value(bytes)?;
    let dict = value
        .as_dictionary()
        .context("diskutil gave no information")?;
    let string = |key: &str| text(dict.get(key).and_then(plist::Value::as_string));
    let flag = |key: &str| dict.get(key).and_then(plist::Value::as_boolean) == Some(true);
    let stores = dict
        .get("APFSPhysicalStores")
        .and_then(plist::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|s| {
            s.as_dictionary()
                .and_then(|s| s.get("APFSPhysicalStore"))
                .and_then(plist::Value::as_string)
                .map(str::to_owned)
        })
        .collect();
    Ok(MacInfo {
        id: string("DeviceIdentifier").unwrap_or_default(),
        model: string("MediaName"),
        bus: string("BusProtocol"),
        internal: flag("Internal"),
        removable: flag("Removable") || flag("RemovableMedia") || flag("Ejectable"),
        writable: flag("WritableMedia"),
        virtual_disk: string("VirtualOrPhysical").as_deref() == Some("Virtual")
            || string("BusProtocol").as_deref() == Some("Disk Image"),
        parent: string("ParentWholeDisk"),
        stores,
        filesystem: string("FilesystemType"),
    })
}

/// The whole disk of a partition name: disk0s2 gives disk0.
pub fn mac_whole(id: &str) -> String {
    match id[4.min(id.len())..].find('s') {
        Some(at) => id[..4 + at].to_owned(),
        None => id.to_owned(),
    }
}

/// Make the list of drives of macOS from the list, the information of each
/// whole disk, and the information of the volume `/`.
///
/// A disk with no information went away, and the list leaves it out. A disk
/// of the system stays in the list in each case.
pub fn mac(list: &[MacWhole], infos: &HashMap<String, MacInfo>, root: &MacInfo) -> Vec<Disk> {
    // The disk of `/`, and each disk that holds its APFS container.
    let mut system: HashSet<String> = HashSet::new();
    if let Some(parent) = &root.parent {
        system.insert(parent.clone());
    }
    for store in &root.stores {
        system.insert(mac_whole(store));
    }
    // Each other APFS container on the system drive, such as the one of
    // Recovery, is a part of the system too.
    let physical: Vec<String> = system.iter().cloned().collect();
    for whole in list {
        if whole
            .stores
            .iter()
            .any(|s| physical.contains(&mac_whole(s)))
        {
            system.insert(whole.id.clone());
        }
    }

    // The drive under `/` is known when a disk of the list that is not a
    // container is a part of the system.
    let root_known = list
        .iter()
        .any(|w| w.stores.is_empty() && system.contains(&w.id));

    // The mounts of a drive are those of its partitions, and those of each
    // container on it.
    let mounts = |whole: &MacWhole| -> Vec<Mounted> {
        let on = |w: &&MacWhole| {
            w.id == whole.id
                || w.stores
                    .iter()
                    .any(|s| whole.partitions.iter().any(|p| p.id == *s))
        };
        list.iter()
            .filter(on)
            .flat_map(|w| &w.partitions)
            .filter_map(|p| {
                Some(Mounted {
                    device: p.path.clone(),
                    point: p.mount.clone()?,
                })
            })
            .collect()
    };

    list.iter()
        .filter(|whole| infos.contains_key(&whole.id) || system.contains(&whole.id))
        .map(|whole| {
            let info = infos.get(&whole.id).cloned().unwrap_or_default();
            let bus = info.bus.clone().map(|b| match b.as_str() {
                "Apple Fabric" => "Apple Fabric".to_owned(),
                "PCI-Express" => "NVMe".to_owned(),
                "Secure Digital" => "SD".to_owned(),
                other => other.to_owned(),
            });
            Disk {
                path: format!("/dev/{}", whole.id),
                raw_path: format!("/dev/r{}", whole.id),
                size: whole.size,
                model: info.model.clone(),
                serial: None,
                removable: !info.internal && info.removable,
                system: system.contains(&whole.id),
                read_only: !info.writable && infos.contains_key(&whole.id),
                virtual_disk: info.virtual_disk || !whole.stores.is_empty(),
                bus,
                partitions: whole.partitions.clone(),
                id: whole.id.clone(),
                root_unknown: !root_known,
                stores: whole.stores.clone(),
                mounts: mounts(whole),
                ..Disk::default()
            }
        })
        .collect()
}

// -------------------------------------------------------------- Windows --

/// The JSON of the PowerShell script of the Windows host.
#[derive(Debug, Default, Deserialize)]
pub struct WindowsReport {
    #[serde(default)]
    pub disks: Vec<WinDisk>,
    #[serde(default)]
    pub partitions: Vec<WinPartition>,
    #[serde(default)]
    pub volumes: Vec<WinVolume>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WinDisk {
    pub number: u32,
    pub friendly_name: Option<String>,
    pub serial_number: Option<String>,
    pub size: Option<u64>,
    /// The bus as the name that ConvertTo-Json writes for the enum, or as
    /// its number.
    pub bus_type: Option<serde_json::Value>,
    pub is_boot: Option<bool>,
    pub is_system: Option<bool>,
    pub is_read_only: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WinPartition {
    pub disk_number: u32,
    pub partition_number: u32,
    pub size: Option<u64>,
    /// A letter as a number of a character, or as a string, or nothing.
    pub drive_letter: Option<serde_json::Value>,
    pub access_paths: Option<serde_json::Value>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "PascalCase")]
pub struct WinVolume {
    pub drive_letter: Option<serde_json::Value>,
    /// The name of the file system, such as NTFS. MSFT_Volume also has
    /// FileSystemType, a number, and the name is easier to trust.
    pub file_system: Option<String>,
    pub file_system_label: Option<String>,
}

/// The names of the values of the enum BusType of Windows Storage
/// Management.
fn windows_bus(value: &serde_json::Value) -> Option<String> {
    if let Some(name) = value.as_str() {
        return Some(name.to_owned());
    }
    let name = match value.as_u64()? {
        1 => "SCSI",
        2 => "ATAPI",
        3 => "ATA",
        4 => "1394",
        5 => "SSA",
        6 => "Fibre Channel",
        7 => "USB",
        8 => "RAID",
        9 => "iSCSI",
        10 => "SAS",
        11 => "SATA",
        12 => "SD",
        13 => "MMC",
        14 => "Virtual",
        15 => "File Backed Virtual",
        16 => "Storage Spaces",
        17 => "NVMe",
        _ => return None,
    };
    Some(name.to_owned())
}

/// A drive letter of PowerShell: a character as a number, as `"E"`, or as
/// nothing when the partition has no letter.
fn windows_letter(value: Option<&serde_json::Value>) -> Option<char> {
    let letter = match value? {
        serde_json::Value::Number(n) => char::from_u32(n.as_u64()? as u32)?,
        serde_json::Value::String(s) => s.chars().next()?,
        _ => return None,
    };
    letter
        .is_ascii_alphabetic()
        .then_some(letter.to_ascii_uppercase())
}

pub fn windows(json: &str) -> Result<Vec<Disk>> {
    let report: WindowsReport =
        serde_json::from_str(json).context("PowerShell gave JSON that is not a list of disks")?;
    let volumes: HashMap<char, &WinVolume> = report
        .volumes
        .iter()
        .filter_map(|v| windows_letter(v.drive_letter.as_ref()).map(|l| (l, v)))
        .collect();
    let mut out: Vec<Disk> = report
        .disks
        .iter()
        .map(|disk| {
            let bus = disk.bus_type.as_ref().and_then(windows_bus);
            let mut partitions: Vec<Partition> = report
                .partitions
                .iter()
                .filter(|p| p.disk_number == disk.number)
                .map(|p| {
                    let letter = windows_letter(p.drive_letter.as_ref());
                    let volume = letter.and_then(|l| volumes.get(&l));
                    Partition {
                        id: format!("{}", p.partition_number),
                        path: format!(
                            "\\\\?\\GLOBALROOT\\Device\\Harddisk{}\\Partition{}",
                            disk.number, p.partition_number
                        ),
                        size: p.size.unwrap_or(0),
                        filesystem: volume.and_then(|v| text(v.file_system.as_deref())),
                        label: volume.and_then(|v| text(v.file_system_label.as_deref())),
                        mount: letter.map(|l| format!("{l}:\\")),
                    }
                })
                .collect();
            partitions.sort_by_key(|p| p.id.parse::<u32>().unwrap_or(0));
            let removable = matches!(bus.as_deref(), Some("USB" | "SD" | "MMC"));
            Disk {
                id: disk.number.to_string(),
                path: format!("\\\\.\\PhysicalDrive{}", disk.number),
                raw_path: format!("\\\\.\\PhysicalDrive{}", disk.number),
                size: disk.size.unwrap_or(0),
                model: text(disk.friendly_name.as_deref()),
                serial: text(disk.serial_number.as_deref()),
                removable,
                system: disk.is_boot == Some(true) || disk.is_system == Some(true),
                read_only: disk.is_read_only == Some(true),
                virtual_disk: matches!(bus.as_deref(), Some("Virtual" | "File Backed Virtual")),
                bus,
                partitions,
                ..Disk::default()
            }
        })
        .collect();
    let root_known = out.iter().any(|d| d.system);
    for disk in &mut out {
        disk.root_unknown = !root_known;
    }
    out.sort_by_key(|d| d.id.parse::<u32>().unwrap_or(u32::MAX));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).to_owned(), format!("{v}\n")))
            .collect()
    }

    // Three lines in the form of /proc/self/mountinfo: the root on an
    // encrypted volume, a USB stick with a space in its mount point, and a
    // file system with no device.
    const MOUNTINFO: &str = "\
29 1 253:0 / / rw,relatime shared:1 - ext4 /dev/mapper/root rw
45 29 8:17 / /media/me/MY\\040STICK rw,nosuid shared:2 - vfat /dev/sdb1 rw
22 29 0:21 / /proc rw shared:3 - proc proc rw
";

    // A host with a mount table and nothing else. A test replaces what it
    // needs.
    fn host(mountinfo: &str) -> LinuxHost<'_> {
        LinuxHost {
            mountinfo,
            swaps: "",
            udev: &|_| None,
            slaves: &|_| Vec::new(),
            device: &|path| path.strip_prefix("/dev/").map(str::to_owned),
            btrfs: &|_| Vec::new(),
        }
    }

    // A real drive with one partition, `<name>1`.
    fn drive(name: &str, dev: &str, part_dev: &str) -> SysBlock {
        SysBlock {
            name: name.into(),
            link: format!("../devices/pci0/ata1/host0/target0:0:0/0:0:0:0/block/{name}"),
            files: files(&[("size", "1000000"), ("dev", dev)]),
            partitions: vec![SysPartition {
                name: format!("{name}1"),
                files: files(&[("size", "99999"), ("dev", part_dev)]),
            }],
        }
    }

    fn virtual_block(name: &str, dev: &str, extra: &[(&str, &str)]) -> SysBlock {
        let mut all = files(&[("size", "1000000"), ("dev", dev)]);
        all.extend(files(extra));
        SysBlock {
            name: name.into(),
            link: format!("../devices/virtual/block/{name}"),
            files: all,
            partitions: vec![],
        }
    }

    fn system_ids(disks: &[Disk]) -> Vec<&str> {
        disks
            .iter()
            .filter(|d| d.system)
            .map(|d| d.id.as_str())
            .collect()
    }

    #[test]
    fn a_btrfs_root_marks_each_of_its_drives_as_system() {
        let blocks = [
            drive("sda", "8:0", "8:1"),
            drive("sdb", "8:16", "8:17"),
            drive("sdc", "8:32", "8:33"),
        ];
        let info = "\
29 1 0:26 /root / rw,relatime shared:1 - btrfs /dev/sda1 rw,seclabel,subvol=/root
50 29 0:40 / /media/me/DATA rw shared:9 - btrfs /dev/sdc1 rw
";
        let disks = linux(
            &blocks,
            &LinuxHost {
                btrfs: &|name| match name {
                    "sda1" => vec!["sda1".to_owned(), "sdb1".to_owned()],
                    other => vec![other.to_owned()],
                },
                ..host(info)
            },
        );
        assert_eq!(system_ids(&disks), ["sda", "sdb"]);
        assert!(!disks[2].root_unknown);
        assert_eq!(
            disks[2].partitions[0].mount.as_deref(),
            Some("/media/me/DATA")
        );
    }

    #[test]
    fn a_btrfs_root_on_a_device_mapper_marks_the_drive_under_it() {
        let blocks = [
            drive("sda", "8:0", "8:1"),
            virtual_block("dm-0", "253:0", &[]),
        ];
        let disks = linux(
            &blocks,
            &LinuxHost {
                device: &|path| (path == "/dev/mapper/luks-1").then(|| "dm-0".to_owned()),
                slaves: &|name| match name {
                    "dm-0" => vec!["sda1".to_owned()],
                    _ => Vec::new(),
                },
                ..host("29 1 0:26 /root / rw - btrfs /dev/mapper/luks-1 rw\n")
            },
        );
        assert_eq!(system_ids(&disks), ["dm-0", "sda"]);
        assert!(!disks[0].root_unknown);
    }

    #[test]
    fn a_bcachefs_mount_is_on_each_device_that_it_names() {
        let blocks = [
            drive("sda", "8:0", "8:1"),
            drive("sdb", "8:16", "8:17"),
            drive("sdc", "8:32", "8:33"),
        ];
        let info = "\
29 1 0:26 / / rw - bcachefs /dev/sda1:/dev/sdb1 rw
50 29 0:40 / /media/me/DATA rw - bcachefs /dev/sdc1 rw
";
        let one = |path: &str| {
            let name = path.strip_prefix("/dev/")?;
            (!name.contains(':')).then(|| name.to_owned())
        };
        let disks = linux(
            &blocks,
            &LinuxHost {
                device: &one,
                ..host(info)
            },
        );
        assert_eq!(system_ids(&disks), ["sda", "sdb"]);
        assert_eq!(disks[2].mounted()[0].point, "/media/me/DATA");
        assert!(!disks[2].root_unknown);
    }

    #[test]
    fn a_zfs_root_marks_each_member_of_a_pool_as_system() {
        let blocks = [drive("sda", "8:0", "8:1"), drive("sdb", "8:16", "8:17")];
        let disks = linux(
            &blocks,
            &LinuxHost {
                udev: &|dev| (dev == "8:1").then(|| "E:ID_FS_TYPE=zfs_member\n".to_owned()),
                ..host("29 1 0:26 / / rw - zfs rpool/ROOT/ubuntu rw\n")
            },
        );
        assert_eq!(system_ids(&disks), ["sda"]);
        assert!(!disks[1].root_unknown);
        assert_eq!(disks[0].held, ["a pool of ZFS"]);
        assert!(disks[1].held.is_empty());
    }

    #[test]
    fn a_root_that_names_no_drive_makes_each_drive_unsure() {
        let blocks = [drive("sda", "8:0", "8:1"), drive("sdb", "8:16", "8:17")];
        for info in [
            "",
            "29 1 0:26 / / rw - overlay overlay rw\n",
            "29 1 0:26 / / rw - overlay /dev/sdb1 rw\n",
            "29 1 0:26 / / rw - nfs4 server:/root rw\n",
            "29 1 0:26 / / rw - zfs rpool/ROOT rw\n",
            "29 1 0:26 / / rw - btrfs /dev/root rw\n",
            "29 1 0:26 / / rw",
        ] {
            let disks = linux(&blocks, &host(info));
            assert!(disks.iter().all(|d| d.root_unknown), "{info}");
        }
        // The medium of a live system is mounted, and the list marks it.
        let info = "\
29 1 0:26 / / rw - overlay overlay rw
30 29 8:17 / /cdrom ro - iso9660 /dev/sdb1 ro
";
        let disks = linux(&blocks, &host(info));
        assert_eq!(system_ids(&disks), ["sdb"]);
        assert!(disks[0].root_unknown);
    }

    #[test]
    fn an_overlay_root_with_a_sysroot_has_a_known_drive() {
        let blocks = [drive("sda", "8:0", "8:1"), drive("sdb", "8:16", "8:17")];
        let info = "\
29 1 0:26 / / ro - overlay composefs ro
30 29 8:1 / /sysroot ro - xfs /dev/sda1 rw
";
        let disks = linux(&blocks, &host(info));
        assert_eq!(system_ids(&disks), ["sda"]);
        assert!(!disks[1].root_unknown);
    }

    #[test]
    fn the_last_mount_at_the_root_is_the_root() {
        let blocks = [drive("sda", "8:0", "8:1")];
        let info = "1 1 0:2 / / rw - rootfs rootfs rw\n29 1 8:1 / / rw - ext4 /dev/sda1 rw\n";
        let disks = linux(&blocks, &host(info));
        assert!(disks[0].system && !disks[0].root_unknown);
    }

    #[test]
    fn a_root_on_a_loop_device_marks_the_drive_of_the_file() {
        let blocks = [
            drive("sda", "8:0", "8:1"),
            virtual_block("loop0", "7:0", &[("loop/backing_file", "/host/root.img")]),
        ];
        let info =
            "29 1 7:0 / / rw - ext4 /dev/loop0 rw\n30 29 8:1 / /host rw - ntfs3 /dev/sda1 rw\n";
        let disks = linux(&blocks, &host(info));
        assert_eq!(system_ids(&disks), ["loop0", "sda"]);
        assert!(!disks[1].root_unknown);

        // With no mount for the file, the way down has no end.
        let disks = linux(&blocks, &host("29 1 7:0 / / rw - ext4 /dev/loop0 rw\n"));
        assert!(disks.iter().all(|d| d.root_unknown));
    }

    #[test]
    fn the_other_mounts_of_the_system_and_a_swap_are_system_too() {
        let blocks = [
            drive("sda", "8:0", "8:1"),
            drive("sdb", "8:16", "8:17"),
            drive("sdc", "8:32", "8:33"),
            drive("sdd", "8:48", "8:49"),
            drive("sde", "8:64", "8:65"),
        ];
        let info = "\
29 1 8:1 / / rw - ext4 /dev/sda1 rw
30 29 8:17 / /boot/efi rw - vfat /dev/sdb1 rw
31 29 8:49 / /srv/big\\040disk rw - ext4 /dev/sdd1 rw
32 29 8:65 / /media/me/STICK rw - vfat /dev/sde1 rw
";
        let swaps = "\
Filename\t\t\t\tType\t\tSize\t\tUsed\t\tPriority
/dev/sdc1                               partition\t8388604\t\t0\t\t-2
/srv/big\\040disk/swapfile                file\t\t8388604\t\t0\t\t-3
";
        let disks = linux(
            &blocks,
            &LinuxHost {
                swaps,
                ..host(info)
            },
        );
        assert_eq!(system_ids(&disks), ["sda", "sdb", "sdc", "sdd"]);
    }

    // A Raspberry Pi can start from an SD card and have its root on another
    // drive. NixOS keeps each program of the system in /nix.
    #[test]
    fn the_firmware_and_the_store_of_the_system_are_system_too() {
        let blocks = [
            drive("sda", "8:0", "8:1"),
            drive("sdb", "8:16", "8:17"),
            drive("sdc", "8:32", "8:33"),
        ];
        let info = "\
29 1 8:1 / / rw - ext4 /dev/sda1 rw
30 29 8:17 / /boot/firmware rw - vfat /dev/sdb1 rw
31 29 8:33 / /nix rw - ext4 /dev/sdc1 rw
";
        assert_eq!(
            system_ids(&linux(&blocks, &host(info))),
            ["sda", "sdb", "sdc"]
        );
    }

    fn blocks() -> Vec<SysBlock> {
        vec![
            SysBlock {
                name: "nvme0n1".into(),
                link: "../devices/pci0000:00/0000:00:1d.0/0000:02:00.0/nvme/nvme0/nvme0n1".into(),
                files: files(&[
                    ("size", "1000215216"),
                    ("removable", "0"),
                    ("ro", "0"),
                    ("dev", "259:0"),
                    ("device/model", "Samsung SSD 980 PRO 500GB"),
                ]),
                partitions: vec![SysPartition {
                    name: "nvme0n1p2".into(),
                    files: files(&[("size", "999165952"), ("dev", "259:2")]),
                }],
            },
            SysBlock {
                name: "sdb".into(),
                link: "../devices/pci0000:00/0000:00:14.0/usb2/2-1/2-1:1.0/host3/target3:0:0/3:0:0:0/block/sdb".into(),
                files: files(&[
                    ("size", "122142720"),
                    ("removable", "1"),
                    ("ro", "0"),
                    ("dev", "8:16"),
                    ("device/vendor", "SanDisk"),
                    ("device/model", "Ultra Fit"),
                    ("diskseq", "12"),
                ]),
                partitions: vec![SysPartition {
                    name: "sdb1".into(),
                    files: files(&[("size", "122140672"), ("dev", "8:17")]),
                }],
            },
            SysBlock {
                name: "dm-0".into(),
                link: "../devices/virtual/block/dm-0".into(),
                files: files(&[("size", "999133184"), ("dev", "253:0")]),
                partitions: vec![],
            },
            SysBlock {
                name: "loop0".into(),
                link: "../devices/virtual/block/loop0".into(),
                files: files(&[("size", "0"), ("dev", "7:0")]),
                partitions: vec![],
            },
        ]
    }

    #[test]
    fn linux_finds_the_system_drive_under_an_encrypted_root() {
        let udev = |dev: &str| {
            (dev == "8:17").then(|| "E:ID_FS_TYPE=vfat\nE:ID_FS_LABEL=MY STICK\n".to_owned())
        };
        let slaves = |name: &str| match name {
            "dm-0" => vec!["nvme0n1p2".to_owned()],
            _ => Vec::new(),
        };
        let disks = linux(
            &blocks(),
            &LinuxHost {
                udev: &udev,
                slaves: &slaves,
                ..host(MOUNTINFO)
            },
        );
        let ids: Vec<&str> = disks.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(
            ids,
            ["dm-0", "nvme0n1", "sdb"],
            "a device of size 0 is skipped"
        );

        let nvme = &disks[1];
        assert!(
            nvme.system,
            "the drive under the encrypted root holds the system"
        );
        assert_eq!(nvme.bus.as_deref(), Some("NVMe"));
        assert!(!nvme.removable);
        assert_eq!(nvme.size, 1000215216 * 512);

        let stick = &disks[2];
        assert!(!stick.system);
        assert!(stick.removable);
        assert_eq!(stick.sequence.as_deref(), Some("12"));
        assert_eq!(stick.bus.as_deref(), Some("USB"));
        assert_eq!(stick.model.as_deref(), Some("SanDisk Ultra Fit"));
        let part = &stick.partitions[0];
        assert_eq!(part.mount.as_deref(), Some("/media/me/MY STICK"));
        assert_eq!(part.filesystem.as_deref(), Some("vfat"));
        assert_eq!(part.label.as_deref(), Some("MY STICK"));

        assert!(disks[0].virtual_disk);
        assert!(disks[0].system);
        assert_eq!(nvme.held, ["dm-0"], "the open volume uses the drive");
        assert!(stick.held.is_empty());
    }

    #[test]
    fn an_nvme_drive_with_more_than_one_path_is_a_real_drive() {
        let mut block = drive("nvme0n1", "259:0", "259:1");
        block.link = "../devices/virtual/nvme-subsystem/nvme-subsys0/nvme0n1".into();
        let disks = linux(
            &[block],
            &host("29 1 259:1 / / rw - ext4 /dev/nvme0n1p1 rw\n"),
        );
        assert!(!disks[0].virtual_disk);
        assert_eq!(disks[0].bus.as_deref(), Some("NVMe"));
        assert!(disks[0].system && !disks[0].root_unknown);
    }

    #[test]
    fn a_name_with_a_slash_gives_a_path_that_exists() {
        let mut block = drive("cciss!c0d0", "104:0", "104:1");
        block.partitions[0].name = "cciss!c0d0p1".into();
        let disks = linux(
            &[block],
            &host("29 1 104:1 / /srv rw - ext4 /dev/cciss/c0d0p1 rw\n"),
        );
        assert_eq!(disks[0].id, "cciss!c0d0");
        assert_eq!(disks[0].path, "/dev/cciss/c0d0");
        assert_eq!(disks[0].raw_path, "/dev/cciss/c0d0");
        assert_eq!(disks[0].partitions[0].path, "/dev/cciss/c0d0p1");
        assert_eq!(disks[0].partitions[0].mount.as_deref(), Some("/srv"));
        for name in ["cciss!c0d0", "/dev/cciss/c0d0", "/dev/cciss/c0d0p1"] {
            assert_eq!(select(&disks, name).unwrap().id, "cciss!c0d0", "{name}");
        }
    }

    #[test]
    fn a_label_keeps_its_spaces() {
        let label = |data: &str| linux_udev(data).1;
        assert_eq!(
            label("E:ID_FS_LABEL=MY_STICK\nE:ID_FS_LABEL_ENC=MY\\x20STICK\n").as_deref(),
            Some("MY STICK")
        );
        assert_eq!(
            label("E:ID_FS_LABEL_ENC=a\\x5cx20\\x2\nE:ID_FS_LABEL=a_x20\n").as_deref(),
            Some("a\\x20\\x2"),
            "one pass reads each escape one time"
        );
        assert_eq!(label("E:ID_FS_LABEL=PLAIN\n").as_deref(), Some("PLAIN"));
    }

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
    fn unescape_reads_each_escape_one_time() {
        assert_eq!(unescape("My\\040Stick"), "My Stick");
        assert_eq!(unescape("a\\134b\\011c\\012d"), "a\\b\tc\nd");
        assert_eq!(unescape("a\\134040b"), "a\\040b");
        assert_eq!(unescape("end\\04"), "end\\04");
        assert_eq!(unescape("\\777"), "\\777", "777 is more than one byte");
        assert_eq!(unescape("caf\u{e9}"), "caf\u{e9}");
    }

    #[test]
    fn a_mount_point_with_escapes_is_the_true_path() {
        let mounts =
            linux_mounts("45 29 8:17 / /media/me/a\\134b\\011c\\012d rw - vfat /dev/sdb1 rw\n");
        assert_eq!(mounts[0].point, "/media/me/a\\b\tc\nd");
    }

    #[test]
    fn a_file_system_on_the_whole_drive_is_in_the_row_of_the_drive() {
        let block = SysBlock {
            name: "sdc".into(),
            link: "../devices/pci0000:00/usb2/2-1/host3/target3:0:0/3:0:0:0/block/sdc".into(),
            files: files(&[("size", "1000000"), ("dev", "8:32")]),
            partitions: vec![],
        };
        let info = "\
29 1 8:3 / / rw - ext4 /dev/sda3 rw
45 29 8:32 / /media/me/STICK rw - vfat /dev/sdc rw
46 29 8:32 / /srv/copy rw - vfat /dev/sdc rw
";
        let udev = |dev: &str| {
            (dev == "8:32").then(|| "E:ID_FS_TYPE=vfat\nE:ID_FS_LABEL=STICK\n".to_owned())
        };
        let disks = linux(
            &[block],
            &LinuxHost {
                udev: &udev,
                ..host(info)
            },
        );
        assert_eq!(disks[0].filesystem.as_deref(), Some("vfat"));
        assert_eq!(disks[0].label.as_deref(), Some("STICK"));
        assert_eq!(disks[0].mount.as_deref(), Some("/media/me/STICK"));
        let points: Vec<String> = disks[0].mounted().into_iter().map(|m| m.point).collect();
        assert_eq!(points, ["/media/me/STICK", "/srv/copy"]);
        for point in ["/media/me/STICK", "/srv/copy/"] {
            assert_eq!(select(&disks, point).unwrap().id, "sdc", "{point}");
        }
    }

    // Captured with `diskutil list -plist` on a MacBook with Apple silicon,
    // and cut down to the physical disk, its main APFS container, and the
    // keys that the parser reads, with the container of iSC on disk0s1. The
    // USB stick, disk4, is added in the same form.
    const LIST: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>AllDisksAndPartitions</key>
  <array>
    <dict>
      <key>Content</key><string>GUID_partition_scheme</string>
      <key>DeviceIdentifier</key><string>disk0</string>
      <key>Partitions</key>
      <array>
        <dict>
          <key>Content</key><string>Apple_APFS_ISC</string>
          <key>DeviceIdentifier</key><string>disk0s1</string>
          <key>Size</key><integer>576716800</integer>
        </dict>
        <dict>
          <key>Content</key><string>Apple_APFS</string>
          <key>DeviceIdentifier</key><string>disk0s2</string>
          <key>Size</key><integer>494332366848</integer>
        </dict>
      </array>
      <key>Size</key><integer>500277792768</integer>
    </dict>
    <dict>
      <key>APFSPhysicalStores</key>
      <array><dict><key>DeviceIdentifier</key><string>disk0s2</string></dict></array>
      <key>APFSVolumes</key>
      <array>
        <dict>
          <key>DeviceIdentifier</key><string>disk3s1s1</string>
          <key>MountPoint</key><string>/</string>
          <key>Size</key><integer>494332366848</integer>
          <key>VolumeName</key><string>Internal SSD</string>
        </dict>
        <dict>
          <key>DeviceIdentifier</key><string>disk3s5</string>
          <key>MountPoint</key><string>/System/Volumes/Data</string>
          <key>Size</key><integer>494332366848</integer>
          <key>VolumeName</key><string>Data</string>
        </dict>
      </array>
      <key>Content</key><string>Apple_APFS_Container</string>
      <key>DeviceIdentifier</key><string>disk3</string>
      <key>Size</key><integer>494332366848</integer>
    </dict>
    <dict>
      <key>APFSPhysicalStores</key>
      <array><dict><key>DeviceIdentifier</key><string>disk0s1</string></dict></array>
      <key>Content</key><string>Apple_APFS_Container</string>
      <key>DeviceIdentifier</key><string>disk1</string>
      <key>Size</key><integer>576716800</integer>
    </dict>
    <dict>
      <key>Content</key><string>FDisk_partition_scheme</string>
      <key>DeviceIdentifier</key><string>disk4</string>
      <key>Partitions</key>
      <array>
        <dict>
          <key>Content</key><string>DOS_FAT_32</string>
          <key>DeviceIdentifier</key><string>disk4s1</string>
          <key>MountPoint</key><string>/Volumes/STICK</string>
          <key>Size</key><integer>62513152000</integer>
          <key>VolumeName</key><string>STICK</string>
        </dict>
      </array>
      <key>Size</key><integer>62521344000</integer>
    </dict>
  </array>
</dict>
</plist>"#;

    fn info(id: &str, bus: &str, internal: bool, removable: bool, virtual_disk: bool) -> MacInfo {
        MacInfo {
            id: id.to_owned(),
            model: Some(format!("model of {id}")),
            bus: Some(bus.to_owned()),
            internal,
            removable,
            writable: true,
            virtual_disk,
            parent: Some(id.to_owned()),
            stores: Vec::new(),
            filesystem: None,
        }
    }

    #[test]
    fn mac_marks_the_container_of_root_and_the_disk_under_it() {
        let list = mac_list(LIST.as_bytes()).unwrap();
        assert_eq!(list.len(), 4);
        assert_eq!(list[1].stores, ["disk0s2"]);

        let infos = HashMap::from([
            (
                "disk0".to_owned(),
                info("disk0", "Apple Fabric", true, false, false),
            ),
            (
                "disk3".to_owned(),
                info("disk3", "Apple Fabric", true, false, true),
            ),
            ("disk4".to_owned(), info("disk4", "USB", false, true, false)),
        ]);
        let root = MacInfo {
            parent: Some("disk3".to_owned()),
            stores: vec!["disk0s2".to_owned()],
            ..MacInfo::default()
        };
        let disks = mac(&list, &infos, &root);
        assert!(disks[0].system, "disk0 holds the container of /");
        assert!(disks[1].system && disks[1].virtual_disk);
        assert!(disks[2].system, "the iSC container lives on disk0");
        let stick = &disks[3];
        assert!(!stick.system && stick.removable);
        assert_eq!(stick.raw_path, "/dev/rdisk4");
        assert_eq!(stick.partitions[0].filesystem.as_deref(), Some("vfat"));
        assert_eq!(stick.partitions[0].mount.as_deref(), Some("/Volumes/STICK"));
        assert_eq!(disks[1].partitions[0].mount.as_deref(), Some("/"));
        assert!(!disks[3].system);
        assert!(disks.iter().all(|d| !d.root_unknown));

        let mut fewer = infos.clone();
        fewer.remove("disk0");
        fewer.remove("disk4");
        let disks = mac(&list, &fewer, &root);
        let ids: Vec<&str> = disks.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(
            ids,
            ["disk0", "disk3", "disk1"],
            "a disk that went away is left out, and a disk of the system is not"
        );
        assert!(disks.iter().all(|d| d.system && !d.root_unknown));

        let disks = mac(&list, &infos, &MacInfo::default());
        assert!(
            disks.iter().all(|d| d.root_unknown),
            "a root with no disk makes each disk unsure"
        );
    }

    #[test]
    fn a_volume_of_an_apfs_container_gives_the_drive_under_it() {
        let whole = |id: &str, part: &str, mount: Option<&str>, stores: &[&str]| MacWhole {
            id: id.to_owned(),
            size: 64_000_000_000,
            partitions: vec![Partition {
                id: part.to_owned(),
                path: format!("/dev/{part}"),
                mount: mount.map(str::to_owned),
                ..Partition::default()
            }],
            stores: stores.iter().map(|s| (*s).to_owned()).collect(),
        };
        let list = [
            whole("disk0", "disk0s1", Some("/"), &[]),
            whole("disk4", "disk4s2", None, &[]),
            whole("disk5", "disk5s1", Some("/Volumes/STICK"), &["disk4s2"]),
        ];
        let infos = HashMap::from(["disk0", "disk4", "disk5"].map(|id| {
            let one = info(id, "USB", id == "disk0", true, id == "disk5");
            (id.to_owned(), one)
        }));
        let root = MacInfo {
            parent: Some("disk0".to_owned()),
            ..MacInfo::default()
        };
        let disks = mac(&list, &infos, &root);
        assert_eq!(select(&disks, "/Volumes/STICK").unwrap().id, "disk4");
        assert_eq!(select(&disks, "disk5").unwrap().stores, ["disk4s2"]);
        assert_eq!(disks[1].mounted()[0].point, "/Volumes/STICK");
        assert_eq!(disks[1].partitions[0].mount, None);
    }

    // Captured with `diskutil info -plist /` on the same MacBook, and cut
    // down to the keys that the parser reads.
    const ROOT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>APFSPhysicalStores</key>
  <array><dict><key>APFSPhysicalStore</key><string>disk0s2</string></dict></array>
  <key>BusProtocol</key><string>Apple Fabric</string>
  <key>DeviceIdentifier</key><string>disk3s1s1</string>
  <key>Ejectable</key><false/>
  <key>FilesystemType</key><string>apfs</string>
  <key>Internal</key><true/>
  <key>MediaName</key><string></string>
  <key>ParentWholeDisk</key><string>disk3</string>
  <key>Removable</key><false/>
  <key>RemovableMedia</key><false/>
  <key>WritableMedia</key><false/>
</dict>
</plist>"#;

    #[test]
    fn mac_info_reads_the_parent_and_the_stores() {
        let root = mac_info(ROOT.as_bytes()).unwrap();
        assert_eq!(root.parent.as_deref(), Some("disk3"));
        assert_eq!(root.stores, ["disk0s2"]);
        assert_eq!(root.model, None, "an empty name is no name");
        assert!(root.internal && !root.removable && !root.writable);
        assert_eq!(root.filesystem.as_deref(), Some("apfs"));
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

    #[test]
    fn mac_whole_strips_the_slice() {
        assert_eq!(mac_whole("disk0s2"), "disk0");
        assert_eq!(mac_whole("disk3s1s1"), "disk3");
        assert_eq!(mac_whole("disk12"), "disk12");
    }

    // The JSON of the PowerShell script, in the shape that ConvertTo-Json
    // gives: enums as numbers, and a drive letter as the number of its
    // character.
    const WINDOWS: &str = r#"{
      "disks": [
        {"Number":0,"FriendlyName":"Samsung SSD 980 PRO 1TB","SerialNumber":"S5GX","Size":1000204886016,"BusType":17,"IsBoot":true,"IsSystem":true,"IsReadOnly":false},
        {"Number":1,"FriendlyName":"SanDisk Ultra Fit","SerialNumber":"4C53","Size":61530439680,"BusType":7,"IsBoot":false,"IsSystem":false,"IsReadOnly":false}
      ],
      "partitions": [
        {"DiskNumber":0,"PartitionNumber":3,"Size":999000000000,"DriveLetter":67},
        {"DiskNumber":0,"PartitionNumber":1,"Size":104857600,"DriveLetter":0},
        {"DiskNumber":1,"PartitionNumber":1,"Size":61529391104,"DriveLetter":69}
      ],
      "volumes": [
        {"DriveLetter":67,"FileSystem":"NTFS","FileSystemLabel":"Windows"},
        {"DriveLetter":"E","FileSystem":"exFAT","FileSystemLabel":"STICK"}
      ]
    }"#;

    #[test]
    fn windows_with_no_system_disk_makes_each_disk_unsure() {
        assert!(windows(WINDOWS).unwrap().iter().all(|d| !d.root_unknown));
        let json = r#"{"disks":[{"Number":1,"Size":61530439680,"BusType":7}]}"#;
        assert!(windows(json).unwrap()[0].root_unknown);
    }

    #[test]
    fn windows_joins_disks_partitions_and_volumes() {
        let disks = windows(WINDOWS).unwrap();
        assert_eq!(disks.len(), 2);
        let system = &disks[0];
        assert!(system.system && !system.removable);
        assert_eq!(system.bus.as_deref(), Some("NVMe"));
        assert_eq!(system.path, "\\\\.\\PhysicalDrive0");
        assert_eq!(system.partitions[0].id, "1", "partitions are in order");
        assert_eq!(system.partitions[0].mount, None, "letter 0 is no letter");
        assert_eq!(system.partitions[1].mount.as_deref(), Some("C:\\"));
        assert_eq!(system.partitions[1].label.as_deref(), Some("Windows"));
        let stick = &disks[1];
        assert!(stick.removable && !stick.system);
        assert_eq!(stick.partitions[0].filesystem.as_deref(), Some("exFAT"));
        assert_eq!(stick.partitions[0].mount.as_deref(), Some("E:\\"));
    }
}
