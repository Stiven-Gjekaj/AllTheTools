//! `att unquarantine`: remove the mark that a browser puts on a download.
//!
//! macOS keeps the mark in the attribute `com.apple.quarantine`, and
//! Windows keeps it in the stream `Zone.Identifier`. Each host has its own
//! command to remove it: `xattr -d` and `Unblock-File`. This tool is the same
//! command on each host, and it can say what the mark holds first.

use std::path::{Path, PathBuf};

use anyhow::Result;

pub mod parse;

#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
use linux as host;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(target_os = "macos")]
use macos as host;
#[cfg(windows)]
mod windows;
#[cfg(windows)]
use windows as host;

/// Remove the download mark from files, so the system starts them without a
/// warning.
#[derive(Debug, clap::Args)]
pub struct Args {
    /// The files or directories.
    #[arg(required = true)]
    pub paths: Vec<PathBuf>,

    /// Go into each directory, and into each directory in it.
    #[arg(short, long)]
    pub recursive: bool,

    /// Say what each mark holds, and remove nothing.
    #[arg(long)]
    pub check: bool,
}

pub fn run(args: Args) -> Result<i32> {
    let mut paths = Vec::new();
    let mut failed = false;
    for path in &args.paths {
        let mut errors = Vec::new();
        collect(path, args.recursive, &mut paths, &mut errors);
        for (path, e) in errors {
            eprintln!("att unquarantine: {}: {e}", path.display());
            failed = true;
        }
    }

    let mut marked = 0usize;
    for path in &paths {
        let result = if args.check {
            host::read(path).map(|mark| {
                if let Some(mark) = mark {
                    println!("{}: {}", path.display(), parse::describe(&mark));
                    true
                } else {
                    false
                }
            })
        } else {
            host::remove(path).inspect(|removed| {
                if *removed {
                    println!("Removed the download mark from {}.", path.display());
                }
            })
        };
        match result {
            Ok(true) => marked += 1,
            Ok(false) => {}
            Err(e) => {
                eprintln!("att unquarantine: {}: {e}", path.display());
                failed = true;
            }
        }
    }

    let files = paths.len();
    let none = files - marked;
    if files == 0 {
        // Each path failed, and each failure has its line already.
    } else if args.check {
        println!("{marked} of {files} files have a download mark.");
    } else if marked == 0 {
        println!("No file had a download mark.");
    } else if none > 0 {
        println!("{none} other files had no download mark.");
    }
    Ok(if failed { 1 } else { 0 })
}

/// The path, and with `recursive` each path inside it. A link inside is left
/// out, because the mark of its target is on a file that the person did not
/// name. A folder or an entry that cannot be read goes to `errors`, and the
/// walk continues.
fn collect(
    path: &Path,
    recursive: bool,
    out: &mut Vec<PathBuf>,
    errors: &mut Vec<(PathBuf, std::io::Error)>,
) {
    if let Err(e) = std::fs::symlink_metadata(path) {
        errors.push((path.to_path_buf(), e));
        return;
    }
    let mut waiting = vec![path.to_path_buf()];
    while let Some(path) = waiting.pop() {
        out.push(path.clone());
        if !recursive || !path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
            continue;
        }
        let entries = match std::fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(e) => {
                errors.push((path, e));
                continue;
            }
        };
        let mut inside = Vec::new();
        for entry in entries {
            match entry.and_then(|e| Ok((e.file_type()?, e.path()))) {
                Ok((kind, _)) if kind.is_symlink() => {}
                Ok((_, entry)) => inside.push(entry),
                Err(e) => errors.push((path.clone(), e)),
            }
        }
        // The last one of the list is the next one of the walk.
        inside.sort_by(|a, b| b.cmp(a));
        waiting.append(&mut inside);
    }
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::os::unix::fs::{PermissionsExt, symlink};

    /// A new folder for one test, which goes away with the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("att-unquarantine-{}-{name}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::create_dir_all(&path).unwrap();
            Folder(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// The names of the paths and of the errors, without the folder.
    fn walk(path: &Path, base: &Path) -> (Vec<String>, Vec<String>) {
        let (mut out, mut errors) = (Vec::new(), Vec::new());
        collect(path, true, &mut out, &mut errors);
        let name = |p: &Path| p.strip_prefix(base).unwrap().display().to_string();
        (
            out.iter().map(|p| name(p)).collect(),
            errors.iter().map(|(p, _)| name(p)).collect(),
        )
    }

    #[test]
    fn a_folder_that_cannot_be_read_does_not_stop_the_walk() {
        let folder = Folder::new("locked");
        let locked = folder.0.join("tree/locked");
        std::fs::create_dir_all(&locked).unwrap();
        std::fs::write(folder.0.join("tree/a"), "").unwrap();
        std::fs::write(folder.0.join("tree/z"), "").unwrap();
        std::fs::set_permissions(&locked, PermissionsExt::from_mode(0o000)).unwrap();
        // The user root reads each folder, so there is nothing to test.
        let root = std::fs::read_dir(&locked).is_ok();
        let (paths, errors) = walk(&folder.0.join("tree"), &folder.0);
        std::fs::set_permissions(&locked, PermissionsExt::from_mode(0o700)).unwrap();
        assert_eq!(paths, ["tree", "tree/a", "tree/locked", "tree/z"]);
        if !root {
            assert_eq!(errors, ["tree/locked"]);
        }
    }

    #[test]
    fn a_link_inside_is_left_out_and_a_named_link_is_not() {
        let folder = Folder::new("links");
        std::fs::create_dir(folder.0.join("tree")).unwrap();
        std::fs::write(folder.0.join("outside"), "").unwrap();
        symlink("../outside", folder.0.join("tree/link")).unwrap();
        symlink("nowhere", folder.0.join("tree/dangling")).unwrap();
        symlink("outside", folder.0.join("named")).unwrap();
        let (paths, errors) = walk(&folder.0.join("tree"), &folder.0);
        assert_eq!(paths, ["tree"]);
        assert!(errors.is_empty(), "{errors:?}");
        assert_eq!(walk(&folder.0.join("named"), &folder.0).0, ["named"]);
    }
}
