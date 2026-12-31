//! `att ldd`: list the libraries that a binary needs.
//!
//! Linux has `ldd`. macOS has `otool -L`, which names only the libraries of
//! the first level and finds no file. Windows has `dumpbin`, which comes only
//! with Visual Studio. This tool reads ELF, Mach-O and PE on every host, and
//! finds each library by the rules of the loader of its format.
//!
//! It reads the binary and runs nothing. The `ldd` of Linux can run the
//! program, and this one cannot.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;

pub mod parse;
pub mod resolve;

use parse::{Binary, Kind};
use resolve::{Files, Found, Host, Loader};

/// List the libraries that a binary needs, and where each one is.
#[derive(Debug, clap::Args)]
pub struct Args {
    /// The binaries to read: a program or a library.
    #[arg(required = true)]
    pub files: Vec<PathBuf>,

    /// Show each library under the binary that needs it.
    #[arg(long, conflicts_with = "direct")]
    pub tree: bool,

    /// Show only the libraries that the binary names itself.
    #[arg(long)]
    pub direct: bool,

    /// Print JSON for a script, and not text for a person.
    #[arg(long)]
    pub json: bool,
}

/// One library in the result.
#[derive(Debug, Default, Serialize)]
pub struct Entry {
    pub name: String,
    pub path: Option<PathBuf>,
    pub status: &'static str,
    /// 1 for a library that the binary names, 2 for a library of that
    /// library, and so on.
    pub depth: usize,
    /// In a tree, the library is already in the tree above this line.
    pub repeat: bool,
    /// The program starts without the library, because each way to it goes
    /// through a weak link.
    pub optional: bool,
}

#[derive(Debug, Default, Serialize)]
pub(crate) struct Report {
    pub(crate) file: PathBuf,
    pub(crate) format: String,
    pub(crate) interpreter: Option<String>,
    pub(crate) libraries: Vec<Entry>,
}

pub fn run(args: Args) -> Result<i32> {
    let host = host();
    let mut missing = 0;
    let mut failed = false;
    let many = args.files.len() > 1;

    for file in &args.files {
        let report = match report(file, &host, &args) {
            Ok(report) => report,
            Err(e) => {
                eprintln!("att ldd: {}: {e:#}", file.display());
                failed = true;
                continue;
            }
        };
        missing += report
            .libraries
            .iter()
            .filter(|e| e.status == "not found" && !e.repeat && !e.optional)
            .count();
        if args.json {
            println!("{}", serde_json::to_string(&report)?);
        } else {
            print(&report, many, args.tree);
        }
        if report.libraries.is_empty() {
            eprintln!("att ldd: {} needs no library", file.display());
        }
    }

    if missing > 0 {
        eprintln!("att ldd: {missing} libraries were not found");
    }
    Ok(if failed || missing > 0 { 1 } else { 0 })
}

fn report(file: &Path, host: &Host, args: &Args) -> Result<Report> {
    let bytes = std::fs::read(file).context("could not read the file")?;
    let binary = parse::read(&bytes, parse::host_cputype())?;
    let libraries = if args.direct {
        walk(file, &binary, host, &Disk, Some(1), false)
    } else {
        walk(file, &binary, host, &Disk, None, args.tree)
    };
    Ok(Report {
        file: file.to_path_buf(),
        format: format_name(binary.kind),
        interpreter: binary.interpreter.clone(),
        libraries,
    })
}

fn print(report: &Report, many: bool, tree: bool) {
    if many {
        println!("{}:", report.file.display());
    }
    if let Some(interpreter) = &report.interpreter {
        println!("\t{interpreter} (interpreter)");
    }
    for entry in &report.libraries {
        let indent = if tree {
            "    ".repeat(entry.depth - 1)
        } else {
            String::new()
        };
        let place = match (entry.status, &entry.path) {
            ("found", Some(path)) => format!(" => {}", path.display()),
            ("shared cache", _) if cfg!(target_os = "macos") => {
                " (in the dyld shared cache)".to_owned()
            }
            ("shared cache", _) => {
                " (a system library of macOS, which this host cannot check)".to_owned()
            }
            ("API set", _) => " (API set, which Windows maps when the program starts)".to_owned(),
            _ if entry.optional => " => not found (optional)".to_owned(),
            _ => " => not found".to_owned(),
        };
        let seen = if entry.repeat { " (see above)" } else { "" };
        println!("\t{indent}{}{place}{seen}", entry.name);
    }
}

/// Walk the libraries. A flat walk goes level by level and names each
/// library one time. A tree walk goes depth first, and names a library again
/// with a mark when another binary needs it too.
pub fn walk(
    path: &Path,
    root: &Binary,
    host: &Host,
    files: &dyn Files,
    max_depth: Option<usize>,
    tree: bool,
) -> Vec<Entry> {
    let mut walk = Walk {
        main_path: path,
        kind: root.kind,
        host,
        files,
        seen: HashSet::new(),
        required: HashSet::new(),
        strong: HashMap::new(),
        out: Vec::new(),
    };
    let start = Node {
        path: path.to_path_buf(),
        binary: root.clone(),
        inherited: Vec::new(),
        depth: 1,
    };
    if tree {
        walk.visit(&start);
    } else {
        let mut queue = VecDeque::from([start]);
        while let Some(node) = queue.pop_front() {
            if max_depth.is_none_or(|max| node.depth <= max) {
                queue.extend(walk.level(&node));
            }
        }
    }
    walk.require(&root.needed, &root.weak);
    for entry in &mut walk.out {
        entry.optional = !walk.required.contains(&key(&entry.name, root.kind));
    }
    walk.out
}

/// One binary of the walk.
struct Node {
    path: PathBuf,
    binary: Binary,
    /// The search paths that it has from the binaries that loaded it.
    inherited: Vec<String>,
    depth: usize,
}

struct Walk<'a> {
    main_path: &'a Path,
    kind: Kind,
    host: &'a Host,
    files: &'a dyn Files,
    seen: HashSet<String>,
    /// The libraries that the program cannot start without.
    required: HashSet<String>,
    /// The libraries that each library cannot load without.
    strong: HashMap<String, Vec<String>>,
    out: Vec<Entry>,
}

impl Walk<'_> {
    /// Look for one library of a binary, and give it when it is new and can
    /// be read.
    fn step(&mut self, node: &Node, name: &str, repeat: bool) -> Option<Node> {
        let loader = Loader {
            binary: &node.binary,
            path: &node.path,
            main_path: self.main_path,
            inherited: &node.inherited,
        };
        let found = resolve::find(name, &loader, self.host, self.files);
        let child = match &found {
            Found::File(file) if !repeat => read_library(file, self.kind).map(|binary| Node {
                path: file.clone(),
                binary,
                inherited: loader.rpaths(),
                depth: node.depth + 1,
            }),
            _ => None,
        };
        if let Some(child) = &child {
            let strong = strong(&child.binary.needed, &child.binary.weak);
            self.strong.insert(key(name, self.kind), strong);
        }
        self.out.push(entry(name, found, node.depth, repeat));
        child
    }

    /// The new libraries of one binary.
    fn level(&mut self, node: &Node) -> Vec<Node> {
        let mut children = Vec::new();
        for name in &node.binary.needed {
            if self.seen.insert(key(name, self.kind)) {
                children.extend(self.step(node, name, false));
            }
        }
        children
    }

    /// Each library of one binary, with its own libraries under it.
    fn visit(&mut self, node: &Node) {
        for name in &node.binary.needed {
            let first = self.seen.insert(key(name, self.kind));
            if let Some(child) = self.step(node, name, !first) {
                self.visit(&child);
            }
        }
    }

    /// Mark the libraries that a program with these names cannot start
    /// without. A library that is missing under a weak library stops only
    /// the weak library.
    fn require(&mut self, needed: &[String], weak: &[String]) {
        let mut open = strong(needed, weak);
        while let Some(name) = open.pop() {
            let key = key(&name, self.kind);
            if let Some(next) = self.strong.get(&key)
                && !self.required.contains(&key)
            {
                open.extend(next.iter().cloned());
            }
            self.required.insert(key);
        }
    }
}

/// The names that are not weak.
fn strong(needed: &[String], weak: &[String]) -> Vec<String> {
    needed
        .iter()
        .filter(|name| !weak.contains(name))
        .cloned()
        .collect()
}

/// Windows names a library in any case, so the key of a PE library is in
/// small letters.
fn key(name: &str, kind: Kind) -> String {
    match kind {
        Kind::Pe { .. } => name.to_ascii_lowercase(),
        _ => name.to_owned(),
    }
}

fn read_library(path: &Path, kind: Kind) -> Option<Binary> {
    let bytes = std::fs::read(path).ok()?;
    let prefer = match kind {
        Kind::MachO { cputype } => Some(cputype),
        _ => None,
    };
    parse::read(&bytes, prefer).ok()
}

fn entry(name: &str, found: Found, depth: usize, repeat: bool) -> Entry {
    let (path, status) = match found {
        Found::File(path) => (Some(path), "found"),
        Found::SharedCache => (None, "shared cache"),
        Found::ApiSet => (None, "API set"),
        Found::NotFound => (None, "not found"),
    };
    Entry {
        name: name.to_owned(),
        path,
        status,
        depth,
        repeat,
        optional: false,
    }
}

fn format_name(kind: Kind) -> String {
    match kind {
        Kind::Elf { is_64, .. } => format!("ELF {}-bit", if is_64 { 64 } else { 32 }),
        Kind::MachO { .. } => "Mach-O".to_owned(),
        Kind::Pe { is_64, .. } => format!("PE {}-bit", if is_64 { 64 } else { 32 }),
    }
}

/// The files on the disk of this computer.
struct Disk;

impl Files for Disk {
    fn is_file(&self, path: &Path) -> bool {
        path.is_file()
    }

    fn head(&self, path: &Path, len: usize) -> Option<Vec<u8>> {
        use std::io::Read;
        let mut head = vec![0u8; len];
        let mut file = std::fs::File::open(path).ok()?;
        let read = file.read(&mut head).ok()?;
        head.truncate(read);
        Some(head)
    }

    #[cfg(target_os = "macos")]
    fn has_cache(&self) -> bool {
        true
    }

    #[cfg(target_os = "macos")]
    fn in_cache(&self, path: &Path) -> bool {
        // dyld gives the libraries of an iPad program under a second root.
        cache_holds(path)
            || path
                .strip_prefix("/")
                .is_ok_and(|rest| cache_holds(&Path::new("/System/iOSSupport").join(rest)))
    }
}

/// True when the shared cache of this Mac holds a library.
///
/// dyld has the question since macOS 11, so the function is looked up when
/// the program runs. An older macOS keeps each library as a file, and then
/// the cache holds nothing that the disk does not.
#[cfg(target_os = "macos")]
fn cache_holds(path: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(path) = std::ffi::CString::new(path.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: the name is a C string, and dlsym gives null for no symbol.
    #[allow(unsafe_code)]
    let symbol = unsafe {
        libc::dlsym(
            libc::RTLD_DEFAULT,
            c"_dyld_shared_cache_contains_path".as_ptr(),
        )
    };
    if symbol.is_null() {
        return false;
    }
    // SAFETY: mach-o/dyld.h declares the function with this type, and the
    // path is a C string that lives through the call.
    #[allow(unsafe_code)]
    unsafe {
        let holds: extern "C" fn(*const std::ffi::c_char) -> bool = std::mem::transmute(symbol);
        holds(path.as_ptr())
    }
}

/// What the search needs to know about this computer. Each host fills only
/// its own part. A binary of another host finds only the libraries next to
/// it.
fn host() -> Host {
    let mut host = Host::default();
    if cfg!(target_os = "linux") {
        if let Some(paths) = std::env::var_os("LD_LIBRARY_PATH") {
            host.ld_library_path = std::env::split_paths(&paths)
                .map(|p| p.to_string_lossy().into_owned())
                .collect();
        }
        let conf = std::fs::read_to_string("/etc/ld.so.conf").unwrap_or_default();
        host.elf_dirs = parse::ld_so_conf(&conf, &mut include);
        for dir in ["/lib64", "/usr/lib64", "/lib", "/usr/lib"] {
            if !host.elf_dirs.iter().any(|d| d == dir) {
                host.elf_dirs.push(dir.to_owned());
            }
        }
    }
    if cfg!(windows) {
        let root =
            PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_else(|| "C:\\Windows".into()));
        let path: Vec<PathBuf> = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).collect())
            .unwrap_or_default();
        host.windows_dirs_64 = [root.join("System32"), root.clone()]
            .into_iter()
            .chain(path.iter().cloned())
            .collect();
        host.windows_dirs_32 = [root.join("SysWOW64"), root]
            .into_iter()
            .chain(path)
            .collect();
    }
    host
}

/// The texts of the files that an `include` line of ld.so.conf names. A
/// relative pattern is relative to /etc, and `*` stands for any part of a
/// file name.
fn include(pattern: &str) -> Vec<String> {
    let pattern = if pattern.starts_with('/') {
        pattern.to_owned()
    } else {
        format!("/etc/{pattern}")
    };
    let (dir, name) = pattern.rsplit_once('/').unwrap_or(("/etc", &pattern));
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| wildcard(name, n))
        .collect();
    names.sort();
    names
        .iter()
        .filter_map(|n| std::fs::read_to_string(format!("{dir}/{n}")).ok())
        .collect()
}

/// True when `name` matches `pattern`, where `*` stands for any text.
fn wildcard(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    if parts.len() == 1 {
        return pattern == name;
    }
    let (first, last) = (parts[0], parts[parts.len() - 1]);
    if !name.starts_with(first) || !name[first.len()..].ends_with(last) {
        return false;
    }
    let mut rest = &name[first.len()..name.len() - last.len()];
    for middle in &parts[1..parts.len() - 1] {
        match rest.find(middle) {
            Some(at) => rest = &rest[at + middle.len()..],
            None => return false,
        }
    }
    true
}

#[cfg(test)]
mod tests {
    use super::parse::{Binary, Kind};
    use super::{Host, Walk, wildcard};

    /// The names that a program cannot start without, from the names that it
    /// needs and from the strong links of each library.
    fn required(needed: &[&str], weak: &[&str], strong: &[(&str, &[&str])]) -> Vec<String> {
        let owned = |names: &[&str]| names.iter().map(|n| (*n).to_owned()).collect::<Vec<_>>();
        let mut walk = Walk {
            main_path: "/app/tool".as_ref(),
            kind: Kind::MachO { cputype: 0 },
            host: &Host::default(),
            files: &super::Disk,
            seen: Default::default(),
            required: Default::default(),
            strong: strong
                .iter()
                .map(|(name, needs)| ((*name).to_owned(), owned(needs)))
                .collect(),
            out: Vec::new(),
        };
        walk.require(&owned(needed), &owned(weak));
        let mut names: Vec<String> = walk.required.into_iter().collect();
        names.sort();
        names
    }

    #[test]
    fn a_library_is_required_when_one_strong_way_reaches_it() {
        // The weak library needs c, and nothing else does.
        assert_eq!(required(&["a", "b"], &["b"], &[("b", &["c"])]), ["a"]);
        // The library a needs the weak library too, so b and c are required.
        let strong: &[(&str, &[&str])] = &[("a", &["b"]), ("b", &["c", "a"])];
        assert_eq!(required(&["a", "b"], &["b"], strong), ["a", "b", "c"]);
    }

    #[test]
    fn a_missing_weak_library_is_optional() {
        let binary = Binary {
            kind: Kind::MachO { cputype: 0 },
            needed: vec!["/none/a.dylib".to_owned(), "/none/b.dylib".to_owned()],
            weak: vec!["/none/b.dylib".to_owned()],
            rpath: Vec::new(),
            runpath: Vec::new(),
            interpreter: None,
        };
        for tree in [false, true] {
            let path = "/none/tool".as_ref();
            let entries = super::walk(path, &binary, &Host::default(), &super::Disk, None, tree);
            let optional: Vec<bool> = entries.iter().map(|e| e.optional).collect();
            assert_eq!(optional, [false, true]);
            assert!(entries.iter().all(|e| e.status == "not found"));
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn the_shared_cache_answers_for_each_library() {
        use super::Files;
        use std::path::Path;
        let holds = |path| super::Disk.in_cache(Path::new(path));
        assert!(holds("/usr/lib/libSystem.B.dylib"));
        assert!(
            holds("/System/Library/Frameworks/Foundation.framework/Foundation"),
            "the short name of a framework"
        );
        assert!(!holds("/usr/lib/libattgone.dylib"));
    }

    #[test]
    fn wildcard_matches_like_a_shell() {
        assert!(wildcard("*.conf", "libc.conf"));
        assert!(wildcard("*.conf", ".conf"));
        assert!(!wildcard("*.conf", "libc.conf.bak"));
        assert!(wildcard("x86*gnu.conf", "x86_64-linux-gnu.conf"));
        assert!(wildcard("a*b*c", "aXbYc"));
        assert!(!wildcard("a*b*c", "aXcYb"));
        assert!(wildcard("exact", "exact"));
        assert!(!wildcard("ab*ba", "aba"));
    }

    // The test binary is a binary of the host, so the walk reaches real
    // libraries. Each one that the walk names is found, because the test
    // started and the loader of the host found them all.
    #[test]
    fn the_test_binary_needs_nothing_that_is_missing() {
        let path = std::env::current_exe().unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let binary = super::parse::read(&bytes, super::parse::host_cputype()).unwrap();
        let entries = super::walk(&path, &binary, &super::host(), &super::Disk, None, false);
        assert!(!entries.is_empty());
        let missing: Vec<_> = entries.iter().filter(|e| e.status == "not found").collect();
        assert!(missing.is_empty(), "{missing:?}");
    }
}
