//! The host file of `att lsusb` on Linux: the directories of
//! /sys/bus/usb/devices.

use anyhow::Result;

use super::parse::SysfsDevice;
use crate::sysfs;

/// The files that parse.rs reads. A file that a device does not have is left
/// out.
const FILES: [&str; 9] = [
    "busnum",
    "devnum",
    "idVendor",
    "idProduct",
    "manufacturer",
    "product",
    "serial",
    "speed",
    "bDeviceClass",
];

pub fn read() -> Result<Vec<SysfsDevice>> {
    let devices = sysfs::devices("/sys/bus/usb/devices", &FILES)?;
    Ok(devices.into_iter().map(|(_, files)| files).collect())
}
