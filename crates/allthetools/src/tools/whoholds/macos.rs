//! The host file of `att whoholds` on macOS: `lsof`, which ships with macOS.
//!
//! lsof reads a mount point as the whole volume, a folder with +D as each
//! file inside it, and a file as that file.

use std::os::unix::fs::MetadataExt;
use std::path::Path;

use anyhow::{Result, bail};

use super::parse::{self, Holder};
use crate::host;

/// True when the path is the root of a volume: its parent is on another
/// device.
fn mount_point(path: &Path) -> bool {
    let (Ok(own), Some(Ok(parent))) = (
        std::fs::metadata(path),
        path.parent().map(std::fs::metadata),
    ) else {
        return path.parent().is_none();
    };
    own.dev() != parent.dev()
}

pub fn holders(target: &Path) -> Result<Vec<Holder>> {
    let path = target.to_string_lossy().into_owned();
    let mut args = vec!["-n", "-P", "-F", "pcfn"];
    if target.is_dir() && !mount_point(target) {
        args.push("+D");
    }
    args.push(&path);
    let out = host::lsof(&args)?;
    // lsof gives exit code 1 when no process holds the path. With +D it gives
    // 1 also when it found one, so an answer counts more than the code.
    if out.stdout.is_empty() && !matches!(out.status.code(), Some(0 | 1)) {
        bail!("lsof failed ({})", out.status);
    }
    Ok(parse::lsof(&String::from_utf8_lossy(&out.stdout)))
}
