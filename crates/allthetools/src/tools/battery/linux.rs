//! The host file of `att battery` on Linux: the directories of
//! /sys/class/power_supply.

use anyhow::Result;

use super::parse::SysfsSupply;
use crate::sysfs;

const FILES: [&str; 18] = [
    "type",
    "scope",
    "status",
    "capacity",
    "energy_now",
    "energy_full",
    "energy_full_design",
    "charge_now",
    "charge_full",
    "charge_full_design",
    "cycle_count",
    "voltage_now",
    "temp",
    "manufacturer",
    "model_name",
    "serial_number",
    "technology",
    "present",
];

pub fn read() -> Result<Vec<SysfsSupply>> {
    let devices = sysfs::devices("/sys/class/power_supply", &FILES)?;
    Ok(devices.into_iter().map(|(_, files)| files).collect())
}
