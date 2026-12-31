//! The decisions of `att eject`: which drive may go, and what to unmount
//! first.
//!
//! This module makes no system call, so its tests run on every host.

use anyhow::{Result, bail};

use crate::disks::Disk;
use crate::rawdev::guard;

/// What the host file does to eject one drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    /// The drive, as the list gives it.
    pub disk: Disk,
    /// The mounted devices of the drive, by path, and their mount points, in
    /// the order to unmount them: the newest mount first, because it can lie
    /// inside an older one.
    pub mounted: Vec<(String, String)>,
}

/// Check that the drive may be ejected, and list each of its mounts.
pub fn plan(disk: &Disk) -> Result<Plan> {
    if disk.system {
        bail!(
            "{} holds the running system, and att eject refuses it",
            disk.id
        );
    }
    if disk.root_unknown {
        bail!(
            "att cannot tell which drive holds the running system, so it does not eject {}",
            disk.id
        );
    }
    if disk.virtual_disk && !disk.removable {
        bail!(
            "{} is a virtual drive. Use att mount --detach to detach a disk image",
            disk.id
        );
    }
    if let Some(by) = disk.held.first() {
        bail!(
            "{} is in use by {by}. Close it first, and try again",
            disk.id
        );
    }
    let mounted = disk
        .mounted()
        .into_iter()
        .rev()
        .map(|m| (m.device, m.point))
        .collect();
    Ok(Plan {
        disk: disk.clone(),
        mounted,
    })
}

/// The device that Windows gets the request for. The device that holds the
/// drive, such as a USB stick, turns off as one piece, so it comes first.
/// When it also holds another drive, such as the second slot of a card
/// reader, only the drive itself goes.
///
/// `others` gives the devices above each other drive of the computer.
pub fn device_to_eject(drive: u32, parent: Option<u32>, others: &[Vec<u32>]) -> u32 {
    match parent {
        Some(parent) if !others.iter().any(|above| above.contains(&parent)) => parent,
        _ => drive,
    }
}

/// Check, in a new list, that the drive is the same one and that nothing uses
/// it any more. The host file calls this after it unmounts the volumes, and
/// before it removes the drive.
pub fn ready(chosen: &Plan, list: &[Disk]) -> Result<()> {
    let Some(now) = list.iter().find(|d| d.id == chosen.disk.id) else {
        bail!("{} is gone", chosen.disk.id);
    };
    guard::same(&chosen.disk, now)?;
    if let Some((device, point)) = plan(now)?.mounted.first() {
        bail!("{device} is still mounted at {point}, so the drive stays. Do not remove it");
    }
    Ok(())
}

/// The name of the drive for a person, as `disk4 (SanDisk Ultra, 62.5 GB)`.
pub fn describe(disk: &Disk) -> String {
    let size = crate::size::decimal(disk.size);
    match &disk.model {
        Some(model) => format!("{} ({model}, {size})", disk.id),
        None => format!("{} ({size})", disk.id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::disks::{Partition, parse::Mounted};

    fn stick() -> Disk {
        Disk {
            id: "sdb".to_owned(),
            size: 62_521_344_000,
            model: Some("SanDisk Ultra".to_owned()),
            removable: true,
            partitions: vec![
                Partition {
                    path: "/dev/sdb1".to_owned(),
                    mount: Some("/media/me/STICK".to_owned()),
                    ..Partition::default()
                },
                Partition {
                    path: "/dev/sdb2".to_owned(),
                    ..Partition::default()
                },
            ],
            ..Disk::default()
        }
    }

    #[test]
    fn plan_lists_each_mounted_partition() {
        let plan = plan(&stick()).unwrap();
        assert_eq!(
            plan.mounted,
            [("/dev/sdb1".to_owned(), "/media/me/STICK".to_owned())]
        );
    }

    #[test]
    fn plan_lists_each_mount_of_the_drive_the_newest_first() {
        let mount = |device: &str, point: &str| Mounted {
            device: device.to_owned(),
            point: point.to_owned(),
        };
        let mut disk = stick();
        disk.mounts = vec![
            mount("/dev/sdb", "/mnt/whole"),
            mount("/dev/sdb1", "/media/me/STICK"),
            mount("/dev/sdb1", "/media/me/STICK/inner"),
        ];
        let points: Vec<String> = plan(&disk)
            .unwrap()
            .mounted
            .into_iter()
            .map(|(_, point)| point)
            .collect();
        assert_eq!(
            points,
            ["/media/me/STICK/inner", "/media/me/STICK", "/mnt/whole"]
        );
    }

    #[test]
    fn plan_lists_the_mount_of_a_drive_with_no_partition_table() {
        let disk = Disk {
            path: "/dev/sdb".to_owned(),
            mount: Some("/mnt/whole".to_owned()),
            ..Disk::default()
        };
        assert_eq!(
            plan(&disk).unwrap().mounted,
            [("/dev/sdb".to_owned(), "/mnt/whole".to_owned())]
        );
    }

    #[test]
    fn the_system_drive_is_refused() {
        let mut disk = stick();
        disk.system = true;
        let error = plan(&disk).unwrap_err().to_string();
        assert!(error.contains("running system"), "{error}");
    }

    #[test]
    fn a_drive_is_refused_when_the_system_drive_is_not_known() {
        let mut disk = stick();
        disk.root_unknown = true;
        let error = plan(&disk).unwrap_err().to_string();
        assert!(error.contains("cannot tell which drive"), "{error}");
    }

    #[test]
    fn a_drive_that_another_device_uses_is_refused() {
        let mut disk = stick();
        disk.held = vec!["dm-3".to_owned()];
        let error = plan(&disk).unwrap_err().to_string();
        assert!(error.contains("in use by dm-3"), "{error}");
    }

    #[test]
    fn a_device_that_holds_another_drive_stays() {
        assert_eq!(device_to_eject(7, Some(3), &[]), 3);
        assert_eq!(device_to_eject(7, Some(3), &[vec![4, 1], vec![5, 1]]), 3);
        assert_eq!(device_to_eject(7, Some(3), &[vec![4, 1], vec![3, 1]]), 7);
        assert_eq!(
            device_to_eject(7, Some(3), &[vec![9, 3, 1]]),
            7,
            "the other drive can be further down"
        );
        assert_eq!(device_to_eject(7, None, &[]), 7);
    }

    #[test]
    fn a_drive_is_ready_only_when_no_mount_and_no_user_stays() {
        let chosen = plan(&stick()).unwrap();
        let error = ready(&chosen, &[stick()]).unwrap_err().to_string();
        assert!(error.contains("/media/me/STICK"), "{error}");

        let mut free = stick();
        free.partitions[0].mount = None;
        assert!(ready(&chosen, std::slice::from_ref(&free)).is_ok());
        assert!(ready(&chosen, &[]).is_err(), "the drive is gone");

        let mut held = free.clone();
        held.held = vec!["dm-3".to_owned()];
        assert!(ready(&chosen, &[held]).is_err());
        let mut other = free;
        other.size += 512;
        assert!(ready(&chosen, &[other]).is_err(), "it is another drive");
    }

    #[test]
    fn a_disk_image_goes_to_att_mount() {
        let mut disk = stick();
        disk.removable = false;
        disk.virtual_disk = true;
        assert!(plan(&disk).unwrap_err().to_string().contains("att mount"));
    }

    #[test]
    fn describe_names_the_model_and_the_size() {
        assert_eq!(describe(&stick()), "sdb (SanDisk Ultra, 62.5 GB)");
    }
}
