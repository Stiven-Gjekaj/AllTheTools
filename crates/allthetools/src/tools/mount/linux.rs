//! The host file of `att mount` on Linux.
//!
//! A desktop has udisks, and `udisksctl` attaches an image to a loop device
//! and mounts it with no root. With no udisks, root attaches it with
//! `losetup` and mounts each volume under /mnt/att.

use std::path::Path;

use anyhow::{Context, Result, bail};

use super::parse::{self, Attached, Kind};
use crate::{disks, host};

fn is_root() -> bool {
    // SAFETY: geteuid has no precondition.
    #[allow(unsafe_code)]
    unsafe {
        libc::geteuid() == 0
    }
}

/// The partitions of a loop device, as the drive list gives them, after the
/// kernel has had a moment to read the partition table.
fn volumes(device: &str) -> Result<Vec<disks::Partition>> {
    std::thread::sleep(std::time::Duration::from_millis(500));
    let list = disks::list()?;
    let disk = disks::parse::select(&list, device)?;
    Ok(disk.partitions.clone())
}

/// The first mount point of a device now. A desktop can mount a volume
/// before att does.
fn mount_of(device: &str) -> Option<String> {
    let list = disks::list().ok()?;
    list.iter()
        .flat_map(disks::Disk::mounted)
        .find(|m| m.device == device)
        .map(|m| m.point)
}

/// Say on the error stream when the image has no mounted volume. An image
/// with no volume can be what the person wants, so it is no error.
fn note(attached: Vec<Attached>) -> Vec<Attached> {
    if let Some(text) = parse::nothing_mounted(&attached) {
        eprintln!("att mount: {text}");
    }
    attached
}

pub fn attach(image: &Path, kind: Kind, read_only: bool) -> Result<Vec<Attached>> {
    if matches!(kind, Kind::Dmg | Kind::Vhd | Kind::Vhdx) {
        bail!(
            "Linux attaches an ISO or a raw image. Convert a DMG, a VHD or a VHDX to a raw image first"
        );
    }
    let path = image.to_string_lossy();
    let mut out = Vec::new();
    if host::on_path("udisksctl") {
        let mut args = vec!["loop-setup", "--file", &path];
        if read_only {
            args.push("--read-only");
        }
        let text = host::text("udisksctl", &args, None)?;
        let device = parse::udisks_loop(&text).context("udisksctl named no loop device")?;
        let mount =
            |part: &str| match host::text("udisksctl", &["mount", "--block-device", part], None) {
                Ok(text) => parse::udisks_mount(&text),
                Err(error) => mount_of(part).or_else(|| {
                    eprintln!("att mount: could not mount {part}: {error:#}");
                    None
                }),
            };
        let parts = volumes(&device)?;
        // A disc image has its file system on the loop device itself, so the
        // device is the one line, with its mount point.
        if parts.is_empty() {
            out.push(Attached {
                mount: mount(&device),
                device,
                filesystem: None,
            });
            return Ok(note(out));
        }
        out.push(Attached {
            device,
            ..Attached::default()
        });
        for part in parts {
            out.push(Attached {
                mount: part.mount.clone().or_else(|| mount(&part.path)),
                device: part.path,
                filesystem: part.filesystem,
            });
        }
        return Ok(note(out));
    }

    if !is_root() {
        bail!("this host has no udisksctl. Run att mount as root, or install the package udisks2");
    }
    let mut args = vec!["--find", "--show", "--partscan"];
    if read_only {
        args.push("--read-only");
    }
    args.push(&path);
    let device = host::text("losetup", &args, None)?.trim().to_owned();
    let mut parts: Vec<String> = volumes(&device)?.into_iter().map(|p| p.path).collect();
    if parts.is_empty() {
        // A disc image: the device itself is the one line.
        parts.push(device.clone());
    } else {
        out.push(Attached {
            device: device.clone(),
            ..Attached::default()
        });
    }
    for part in parts {
        let name = part.trim_start_matches("/dev/");
        let point = format!("/mnt/att/{name}");
        std::fs::create_dir_all(&point)?;
        let mut args = vec![part.as_str(), point.as_str()];
        if read_only {
            args.splice(0..0, ["-o", "ro"]);
        }
        let mounted = match host::output("mount", &args, None) {
            Ok(_) => true,
            Err(error) => {
                eprintln!("att mount: could not mount {part}: {error:#}");
                let _ = std::fs::remove_dir(&point);
                false
            }
        };
        out.push(Attached {
            device: part.clone(),
            mount: mounted.then_some(point),
            filesystem: None,
        });
    }
    Ok(note(out))
}

/// The image file of a loop device. A device with no image has none.
fn backing_file(name: &str) -> Option<String> {
    std::fs::read_to_string(format!("/sys/block/{name}/loop/backing_file")).ok()
}

/// The loop device of an image file, from the backing file of each loop
/// device in sysfs.
fn loop_of(image: &Path) -> Result<Option<String>> {
    let full = std::fs::canonicalize(image)?;
    for entry in std::fs::read_dir("/sys/block")?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !name.starts_with("loop") {
            continue;
        }
        if let Some(backing) = backing_file(&name)
            && Path::new(backing.trim()) == full
        {
            return Ok(Some(format!("/dev/{name}")));
        }
    }
    Ok(None)
}

pub fn detach(target: &str) -> Result<String> {
    let path = Path::new(target);
    let device = if path.is_file() {
        match loop_of(path)? {
            Some(device) => device,
            None => bail!("{target} is not attached"),
        }
    } else {
        target.to_owned()
    };
    let list = disks::list()?;
    let disk = disks::parse::select(&list, &device)?;
    let mounted = parse::detachable(disk)?;
    let backing = backing_file(&disk.id);
    let udisks = host::on_path("udisksctl");
    let mut failed = None;
    for mount in &mounted {
        let result = if udisks {
            let args = ["unmount", "--block-device", &mount.device];
            host::output("udisksctl", &args, None)
        } else {
            host::output("umount", &[&mount.point], None)
        };
        match result {
            Ok(_) if mount.point.starts_with("/mnt/att/") => {
                let _ = std::fs::remove_dir(&mount.point);
            }
            Ok(_) => {}
            Err(error) => failed = failed.or(Some(error)),
        }
    }
    // Another program can unmount a volume first, and that is no fault. So
    // the new list decides, and not the error of the command.
    if let Some(mount) = parse::still_mounted(&disk.id, &disks::list()?) {
        let text = format!(
            "{} is still mounted at {}, so the image stays attached",
            mount.device, mount.point
        );
        return Err(match failed {
            Some(error) => error.context(text),
            None => anyhow::anyhow!(text),
        });
    }
    if udisks {
        let args = ["loop-delete", "--block-device", &disk.path];
        host::output("udisksctl", &args, None)?;
    } else {
        host::output("losetup", &["--detach", &disk.path], None)?;
    }
    // The kernel gives success for a device that is in use, and detaches it
    // after the last program closes it.
    for _ in 0..20 {
        if backing.is_none() || backing_file(&disk.id) != backing {
            return Ok(disk.path.clone());
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    bail!(
        "a program still uses {}. The kernel detaches it when that program closes it. Do not change the image before that",
        disk.path
    )
}
