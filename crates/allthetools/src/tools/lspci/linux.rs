//! The host file of `att lspci` on Linux: the directories of
//! /sys/bus/pci/devices, and the names in pci.ids when the host has it.

use anyhow::Result;

use super::parse::SysfsDevice;
use crate::sysfs;

const FILES: [&str; 4] = ["vendor", "device", "class", "revision"];

/// The places where a distribution puts pci.ids.
const PCI_IDS: [&str; 3] = [
    "/usr/share/hwdata/pci.ids",
    "/usr/share/misc/pci.ids",
    "/usr/share/pci.ids",
];

pub fn read() -> Result<Vec<SysfsDevice>> {
    let devices = sysfs::devices("/sys/bus/pci/devices", &FILES)?;
    Ok(devices
        .into_iter()
        .map(|(slot, mut files)| {
            files.insert("slot".to_owned(), slot);
            files
        })
        .collect())
}

/// The text of pci.ids, or `None` when the host has no copy.
pub fn pci_ids() -> Option<String> {
    PCI_IDS
        .iter()
        .find_map(|path| std::fs::read_to_string(path).ok())
}
