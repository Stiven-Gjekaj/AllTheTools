//! Read the small text files of /sys on Linux, which `att battery`,
//! `att lspci`, `att lsusb` and the list of drives share.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::path::Path;

use anyhow::{Context, Result};

/// The text of each of these files in a directory. A file that the directory
/// does not have is left out.
pub fn files(dir: &Path, names: &[&str]) -> BTreeMap<String, String> {
    names
        .iter()
        .filter_map(|name| {
            let text = std::fs::read_to_string(dir.join(name)).ok()?;
            Some(((*name).to_owned(), text))
        })
        .collect()
}

/// The name of each directory in `root`, with the text of these files in it.
///
/// A host with no such device, as a small board with no PCI bus, has no
/// `root`, and that gives an empty list.
pub fn devices(root: &str, names: &[&str]) -> Result<Vec<(String, BTreeMap<String, String>)>> {
    let entries = match std::fs::read_dir(root) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e).with_context(|| format!("could not read {root}")),
    };
    Ok(entries
        .flatten()
        .map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            (name, files(&entry.path(), names))
        })
        .collect())
}
