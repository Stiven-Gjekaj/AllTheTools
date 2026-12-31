//! The property list that `ioreg -a` gives, which the parsers of `att battery`,
//! `att lspci` and `att lsusb` share.
//!
//! This module makes no system call, so its tests run on every host.

use anyhow::{Context, Result};

/// The entries of the list. ioreg writes nothing at all when it finds no
/// entry.
pub fn entries(plist: &[u8]) -> Result<Vec<plist::Value>> {
    if plist.iter().all(u8::is_ascii_whitespace) {
        return Ok(Vec::new());
    }
    let value = plist::Value::from_reader_xml(plist)
        .context("ioreg gave a property list that is not valid")?;
    Ok(value.into_array().unwrap_or_default())
}
