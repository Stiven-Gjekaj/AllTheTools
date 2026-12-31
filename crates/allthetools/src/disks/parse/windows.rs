//! Turn the JSON of the PowerShell script into the list of drives.

use std::collections::HashMap;

use anyhow::{Context, Result};
use serde::Deserialize;

use super::{Disk, Partition};
use crate::text::filled;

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
                        filesystem: volume.and_then(|v| filled(v.file_system.as_deref())),
                        label: volume.and_then(|v| filled(v.file_system_label.as_deref())),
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
                model: filled(disk.friendly_name.as_deref()),
                serial: filled(disk.serial_number.as_deref()),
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
