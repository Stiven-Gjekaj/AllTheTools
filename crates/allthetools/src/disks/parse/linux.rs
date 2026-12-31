//! Turn /sys/block, the mount table and the database of udev into the list of
//! drives.

use std::collections::{BTreeMap, HashMap, HashSet};

use super::{Disk, Mounted, Partition, natural_cmp};
use crate::text::filled;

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
            kind = filled(Some(value));
        } else if let Some(value) = line.strip_prefix("E:ID_FS_LABEL=") {
            label = filled(Some(value));
        } else if let Some(value) = line.strip_prefix("E:ID_FS_LABEL_ENC=") {
            encoded = filled(Some(&unescape_hex(value)));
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
        let model = match (filled(get("device/vendor")), filled(get("device/model"))) {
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
            serial: filled(get("device/serial")),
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
            sequence: filled(get("diskseq")),
            ..Disk::default()
        });
    }
    out.sort_by(|a, b| natural_cmp(&a.id, &b.id));
    out
}

#[cfg(test)]
mod tests {
    use super::super::select;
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
}
