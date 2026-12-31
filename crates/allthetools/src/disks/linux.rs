//! The host file of the drive list on Linux: /sys/block, the database of
//! udev in /run/udev/data, /proc/self/mountinfo, /proc/swaps, and
//! /sys/fs/btrfs. A standard user reads each one.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};

use super::parse::linux::{self, LinuxHost, SysBlock, SysPartition};
use super::parse::{Disk, natural_cmp};

const FILES: [&str; 9] = [
    "size",
    "removable",
    "ro",
    "dev",
    "device/model",
    "device/vendor",
    "device/serial",
    "loop/backing_file",
    "diskseq",
];

fn read_files(dir: &Path, names: &[&str]) -> BTreeMap<String, String> {
    names
        .iter()
        .filter_map(|name| {
            std::fs::read_to_string(dir.join(name))
                .ok()
                .map(|v| ((*name).to_owned(), v))
        })
        .collect()
}

/// The names in a directory. A directory that does not exist has none.
fn names_in(dir: &Path) -> Vec<String> {
    std::fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default()
}

pub fn list() -> Result<Vec<Disk>> {
    let root = Path::new("/sys/block");
    let mut blocks = Vec::new();
    for entry in std::fs::read_dir(root)
        .context("could not read /sys/block")?
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        let dir = entry.path();
        let link = std::fs::read_link(&dir)
            .map(|l| l.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut partitions = Vec::new();
        if let Ok(inside) = std::fs::read_dir(&dir) {
            for part in inside.flatten() {
                if part.path().join("partition").is_file() {
                    partitions.push(SysPartition {
                        name: part.file_name().to_string_lossy().into_owned(),
                        files: read_files(&part.path(), &["size", "dev"]),
                    });
                }
            }
        }
        partitions.sort_by(|a, b| natural_cmp(&a.name, &b.name));
        blocks.push(SysBlock {
            name,
            link,
            files: read_files(&dir, &FILES),
            partitions,
        });
    }
    let mountinfo = std::fs::read_to_string("/proc/self/mountinfo").unwrap_or_default();
    let udev = |dev: &str| std::fs::read_to_string(format!("/run/udev/data/b{dev}")).ok();
    let swaps = std::fs::read_to_string("/proc/swaps").unwrap_or_default();
    let slaves = |name: &str| names_in(Path::new(&format!("/sys/class/block/{name}/slaves")));
    let device = |path: &str| {
        let full = std::fs::canonicalize(path).ok()?;
        // The kernel writes `!` in /sys for a slash in a name.
        let name = full.strip_prefix("/dev").ok()?.to_string_lossy();
        Some(name.replace('/', "!"))
    };
    let btrfs_root = Path::new("/sys/fs/btrfs");
    let btrfs = |name: &str| {
        names_in(btrfs_root)
            .iter()
            .map(|id| names_in(&btrfs_root.join(id).join("devices")))
            .find(|devices| devices.iter().any(|d| d == name))
            .unwrap_or_default()
    };
    Ok(linux::linux(
        &blocks,
        &LinuxHost {
            mountinfo: &mountinfo,
            swaps: &swaps,
            udev: &udev,
            slaves: &slaves,
            device: &device,
            btrfs: &btrfs,
        },
    ))
}
