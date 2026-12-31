//! The host file of `att whoport` on macOS: `lsof`, which ships with macOS.
//!
//! A standard user sees the sockets of their own processes only.

use anyhow::{Result, bail};

use super::parse::{self, Socket};
pub use super::unix::Process;
use crate::host;

pub fn sockets() -> Result<Vec<Socket>> {
    let out = host::lsof(&["-nP", "-i", "-F", "pcftPnT"])?;
    // lsof gives exit code 1 when it finds no socket at all.
    if !out.status.success() && !out.stdout.is_empty() {
        bail!("lsof failed ({})", out.status);
    }
    Ok(parse::lsof(&String::from_utf8_lossy(&out.stdout)))
}
