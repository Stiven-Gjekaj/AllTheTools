//! The host file of the drive list on macOS: `diskutil list` and
//! `diskutil info`, in property lists.

use std::collections::HashMap;

use anyhow::Result;

use super::parse::{Disk, macos};
use crate::host;

fn diskutil(args: &[&str]) -> Result<Vec<u8>> {
    host::output("diskutil", args, None)
}

pub fn list() -> Result<Vec<Disk>> {
    let mut wholes = macos::mac_list(&diskutil(&["list", "-plist"])?)?;
    let mut infos = HashMap::new();
    for whole in &wholes {
        // A disk can go away after the list. macos::mac leaves it out.
        if let Ok(bytes) = diskutil(&["info", "-plist", &whole.id])
            && let Ok(info) = macos::mac_info(&bytes)
        {
            infos.insert(whole.id.clone(), info);
        }
    }
    // A partition of an external drive names its file system only in
    // diskutil info. An internal drive has many volumes, and APFS names
    // them already, so the extra calls are for the external drives only.
    for whole in &mut wholes {
        if infos.get(&whole.id).is_none_or(|i| i.internal) {
            continue;
        }
        for part in &mut whole.partitions {
            if let Ok(bytes) = diskutil(&["info", "-plist", &part.id])
                && let Ok(info) = macos::mac_info(&bytes)
                && info.filesystem.is_some()
            {
                part.filesystem = info.filesystem;
            }
        }
    }
    let root = macos::mac_info(&diskutil(&["info", "-plist", "/"])?)?;
    Ok(macos::mac(&wholes, &infos, &root))
}
