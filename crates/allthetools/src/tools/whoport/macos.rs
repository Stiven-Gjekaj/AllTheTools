//! The host file of `att whoport` on macOS: `lsof`, which ships with macOS.
//!
//! A standard user sees the sockets of their own processes only.

use std::process::{Command, Stdio};

use anyhow::{Context, Result, bail};

use super::parse::{self, Socket};
pub use super::unix::Process;

pub fn sockets() -> Result<Vec<Socket>> {
    let out = Command::new("lsof")
        .args(["-nP", "-i", "-F", "pcftPnT"])
        // With no locale, lsof writes each byte of `é` as \xc3\xa9.
        .env("LC_ALL", "en_US.UTF-8")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .context("could not start lsof")?;
    // lsof gives exit code 1 when it finds no socket at all.
    if !out.status.success() && !out.stdout.is_empty() {
        bail!("lsof failed ({})", out.status);
    }
    Ok(parse::lsof(&String::from_utf8_lossy(&out.stdout)))
}
