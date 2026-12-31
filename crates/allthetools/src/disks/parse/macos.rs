//! Turn the property lists of diskutil into the list of drives.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, Result};

use super::{Disk, Mounted, Partition};
use crate::text::filled;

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
            |d: &plist::Dictionary, key: &str| filled(d.get(key).and_then(plist::Value::as_string));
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
    let string = |key: &str| filled(dict.get(key).and_then(plist::Value::as_string));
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

#[cfg(test)]
mod tests {
    use super::super::select;
    use super::*;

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
    fn mac_whole_strips_the_slice() {
        assert_eq!(mac_whole("disk0s2"), "disk0");
        assert_eq!(mac_whole("disk3s1s1"), "disk3");
        assert_eq!(mac_whole("disk12"), "disk12");
    }
}
