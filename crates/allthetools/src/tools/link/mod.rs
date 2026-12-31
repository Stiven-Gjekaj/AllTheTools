//! `att link`: make the familiar names of the tools run att.
//!
//! A package of att installs one binary, and no other name. So the package
//! never takes a name that the host or another package owns. This command
//! adds the familiar names on request, and it skips each name that the host
//! has already.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};

use crate::alias::ALIASES;
use crate::host;

/// Make the familiar names, such as lsusb and f3probe, run att.
#[derive(Debug, clap::Args)]
pub struct Args {
    /// The directory for the names. The default is the directory of att.
    pub dir: Option<PathBuf>,

    /// Make a name that another program on PATH has already.
    #[arg(long)]
    pub force: bool,

    /// Remove each name that runs att, and nothing else.
    #[arg(long, conflicts_with = "force")]
    pub remove: bool,
}

pub fn run(args: Args) -> Result<i32> {
    let exe = std::env::current_exe().context("could not find the path of att")?;
    let att = if cfg!(windows) {
        plain(std::fs::canonicalize(&exe).unwrap_or(exe))
    } else {
        started_as(&exe, std::env::args_os().next(), &path_dirs())
    };
    let dir = match args.dir {
        Some(dir) => dir,
        None => att.parent().context("att has no directory")?.to_path_buf(),
    };
    if !args.remove {
        println!("The names go into {}.", dir.display());
        if !on_path(&dir, &path_dirs()) {
            eprintln!(
                "att link: WARNING: {} is not on PATH, so a shell does not find the names",
                dir.display()
            );
        }
    }
    let mut failed = false;
    for (name, words) in ALIASES {
        let path = dir.join(file_name(name));
        let result = if args.remove {
            remove(&path, &att).map(|done| done.then(|| format!("Removed {}.", path.display())))
        } else {
            make(&path, name, words, &att, args.force)
        };
        match result {
            Ok(Some(line)) => println!("{line}"),
            Ok(None) => {}
            Err(e) => {
                eprintln!("att link: {}: {e:#}", path.display());
                failed = true;
            }
        }
    }
    Ok(if failed { 1 } else { 0 })
}

fn path_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH").map_or_else(Vec::new, |path| std::env::split_paths(&path).collect())
}

/// True when `dir` is one of the folders of PATH.
fn on_path(dir: &Path, dirs: &[PathBuf]) -> bool {
    let real = |p: &Path| std::fs::canonicalize(p).ok();
    let dir = real(dir);
    dir.is_some() && dirs.iter().any(|d| real(d) == dir)
}

/// The path of att as the person starts it. Homebrew puts a link to att on
/// PATH, and the program itself is in a folder of its version, which is not
/// on PATH and goes away with an upgrade. So the names belong beside the link.
///
/// `first` is the first word of the command line. It is a path when the
/// person gave one, and else the shell found att on PATH.
fn started_as(exe: &Path, first: Option<OsString>, dirs: &[PathBuf]) -> PathBuf {
    let real = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.to_path_buf());
    first
        .map(PathBuf::from)
        .filter(|first| first.components().count() > 1)
        .into_iter()
        .chain(dirs.iter().map(|dir| dir.join("att")))
        .find(|path| std::fs::canonicalize(path).is_ok_and(|p| p == real))
        .and_then(|path| std::path::absolute(path).ok())
        .unwrap_or(real)
}

/// canonicalize gives the \\?\ form on Windows, and cmd.exe cannot start a
/// program with that form, so the shim gets the plain path.
fn plain(path: PathBuf) -> PathBuf {
    let text = path.to_string_lossy();
    match text.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => PathBuf::from(rest),
        _ => path,
    }
}

fn file_name(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.cmd")
    } else {
        name.to_owned()
    }
}

/// True when the file at `path` runs att.
fn runs_att(path: &Path, att: &Path) -> bool {
    if cfg!(windows) {
        std::fs::read_to_string(path)
            .is_ok_and(|text| crate::alias::is_shim(&text, &att.to_string_lossy()))
    } else {
        std::fs::canonicalize(path)
            .is_ok_and(|target| std::fs::canonicalize(att).is_ok_and(|att| att == target))
    }
}

/// True for a link to an att that is no longer there. An upgrade removes the
/// folder of the old version, and leaves such a link.
fn dead_name(path: &Path) -> bool {
    !path.exists()
        && std::fs::read_link(path).is_ok_and(|target| target.file_name() == Some("att".as_ref()))
}

fn make(
    path: &Path,
    name: &str,
    words: &[&str],
    att: &Path,
    force: bool,
) -> Result<Option<String>> {
    if runs_att(path, att) {
        return Ok(None);
    }
    if dead_name(path) {
        std::fs::remove_file(path).context("could not remove the old link")?;
    }
    if path.exists() || path.symlink_metadata().is_ok() {
        return Ok(Some(format!(
            "Skipped {name}: {} exists, and it is not att.",
            path.display()
        )));
    }
    if !force && host::on_path(name) {
        return Ok(Some(format!(
            "Skipped {name}: the host has a program of that name. Add --force to make it anyway."
        )));
    }
    #[cfg(unix)]
    std::os::unix::fs::symlink(att, path).context("could not make the link")?;
    #[cfg(windows)]
    std::fs::write(path, crate::alias::shim(&att.to_string_lossy(), words))
        .context("could not write the file")?;
    Ok(Some(format!("{name} runs att {}.", words.join(" "))))
}

fn remove(path: &Path, att: &Path) -> Result<bool> {
    if !runs_att(path, att) && !dead_name(path) {
        return Ok(false);
    }
    std::fs::remove_file(path).context("could not remove the file")?;
    Ok(true)
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    /// A new folder for one test, in the form of Homebrew: `bin/att` is a
    /// link to the program of one version. It goes away with the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("att-link-{}-{name}", std::process::id());
            let path = std::env::temp_dir().join(name);
            std::fs::create_dir_all(path.join("bin")).unwrap();
            std::fs::create_dir_all(path.join("Cellar/1.0")).unwrap();
            std::fs::write(path.join("Cellar/1.0/att"), "").unwrap();
            symlink("../Cellar/1.0/att", path.join("bin/att")).unwrap();
            Folder(path)
        }

        fn at(&self, path: &str) -> PathBuf {
            self.0.join(path)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_names_go_beside_the_att_that_the_person_starts() {
        let folder = Folder::new("start");
        let (exe, bin) = (folder.at("Cellar/1.0/att"), folder.at("bin"));
        let dirs = [folder.at("missing"), bin.clone()];
        // The shell found att on PATH.
        let found = started_as(&exe, Some("att".into()), &dirs);
        assert_eq!(found, bin.join("att"));
        // The person gave the path.
        let found = started_as(&exe, Some(bin.join("att").into()), &[]);
        assert_eq!(found, bin.join("att"));
        // Another att on PATH is not this one.
        std::fs::write(folder.at("missing"), "").unwrap();
        let found = started_as(&exe, Some("att".into()), &[folder.at("Cellar")]);
        assert_eq!(found, exe.canonicalize().unwrap());
    }

    #[test]
    fn a_folder_is_on_path_also_behind_a_link() {
        let folder = Folder::new("path");
        symlink("bin", folder.at("other")).unwrap();
        assert!(on_path(&folder.at("bin"), &[folder.at("other")]));
        assert!(!on_path(&folder.at("bin"), &[folder.at("Cellar")]));
        assert!(!on_path(&folder.at("none"), &[folder.at("none")]));
    }

    #[test]
    fn a_name_is_made_one_time_and_removed() {
        let folder = Folder::new("names");
        let (att, name) = (folder.at("bin/att"), folder.at("bin/att-test-name"));
        let make = || make(&name, "att-test-name", &["free"], &att, false).unwrap();
        assert!(make().is_some());
        assert_eq!(std::fs::read_link(&name).unwrap(), att);
        assert_eq!(make(), None, "the name runs att already");
        assert!(remove(&name, &att).unwrap());
        assert!(name.symlink_metadata().is_err());
    }

    #[test]
    fn a_name_of_a_version_that_is_gone_is_repaired_and_removed() {
        let folder = Folder::new("upgrade");
        let (att, name) = (folder.at("bin/att"), folder.at("bin/att-test-name"));
        for old in ["../Cellar/0.9/att", "/no/such/folder/att"] {
            symlink(old, &name).unwrap();
            assert!(remove(&name, &att).unwrap(), "{old}");
            symlink(old, &name).unwrap();
            make(&name, "att-test-name", &["free"], &att, false).unwrap();
            assert_eq!(std::fs::read_link(&name).unwrap(), att);
            assert!(remove(&name, &att).unwrap());
        }
        // A dead link to another program is not a name of att.
        symlink("/no/such/folder/other", &name).unwrap();
        assert!(!remove(&name, &att).unwrap());
        let line = make(&name, "att-test-name", &["free"], &att, false).unwrap();
        assert!(line.unwrap().starts_with("Skipped"));
    }
}
