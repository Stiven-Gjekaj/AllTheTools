//! Find the file of each library, by the rules of the loader of its format.
//!
//! The search asks a [`Files`] whether a file exists, and never the disk
//! itself, so a test gives it a set of files in memory.
//!
//! This module makes no system call, so its tests run on every host.

use std::path::{Path, PathBuf};

use super::parse::{self, Binary, Kind};

/// The files that the search can see.
pub trait Files {
    fn is_file(&self, path: &Path) -> bool;
    /// The first `len` bytes of a file, or `None` when it cannot be read.
    fn head(&self, path: &Path, len: usize) -> Option<Vec<u8>>;
    /// True when this host has a dyld shared cache to ask, as macOS has.
    fn has_cache(&self) -> bool {
        false
    }
    /// True when the dyld shared cache holds the library. A host with no
    /// cache cannot know, and says true for each system library.
    fn in_cache(&self, _path: &Path) -> bool {
        true
    }
}

/// Where a library is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Found {
    /// The library is this file.
    File(PathBuf),
    /// macOS keeps its own libraries in the dyld shared cache, and not as
    /// files. The name is the whole answer.
    SharedCache,
    /// Windows maps an API set name to a real library when the program
    /// starts. No file has this name.
    ApiSet,
    NotFound,
}

/// What the search knows about the host.
#[derive(Debug, Clone, Default)]
pub struct Host {
    /// The directories in LD_LIBRARY_PATH.
    pub ld_library_path: Vec<String>,
    /// The directories of /etc/ld.so.conf, then the default directories.
    pub elf_dirs: Vec<String>,
    /// The directories that Windows searches for a 64-bit program, after the
    /// directory of the program: System32, the Windows directory, then PATH.
    pub windows_dirs_64: Vec<PathBuf>,
    /// The same for a 32-bit program, with SysWOW64 in place of System32.
    pub windows_dirs_32: Vec<PathBuf>,
}

/// The binary that asks for a library, and the program that started the
/// chain.
pub struct Loader<'a> {
    pub binary: &'a Binary,
    pub path: &'a Path,
    pub main_path: &'a Path,
    /// The search paths of each binary between this one and the program, as
    /// [`Loader::rpaths`] of its own loader gave them.
    pub inherited: &'a [String],
}

impl Loader<'_> {
    /// The search paths that count for a library of this binary: its own,
    /// then the ones of the binary that loaded it, up to the program. Each
    /// name of a directory in them is the directory of the binary that holds
    /// the path. ld.so and dyld both search in this order.
    pub fn rpaths(&self) -> Vec<String> {
        let own = match self.binary.kind {
            // DT_RUNPATH turns the DT_RPATH of the same binary off.
            Kind::Elf { .. } if !self.binary.runpath.is_empty() => &[][..],
            _ => &self.binary.rpath[..],
        };
        own.iter()
            .map(|path| self.expand(path))
            .chain(self.inherited.iter().cloned())
            .collect()
    }

    /// Put the real directories in place of the names that the loader of the
    /// format knows, such as `$ORIGIN` and `@loader_path`.
    fn expand(&self, path: &str) -> String {
        match self.binary.kind {
            Kind::Elf { is_64, .. } => {
                let origin = dir_of(self.path);
                let lib = if is_64 { "lib64" } else { "lib" };
                path.replace("${ORIGIN}", &origin)
                    .replace("$ORIGIN", &origin)
                    .replace("${LIB}", lib)
                    .replace("$LIB", lib)
            }
            Kind::MachO { .. } => {
                if let Some(rest) = path.strip_prefix("@loader_path") {
                    format!("{}{rest}", dir_of(self.path))
                } else if let Some(rest) = path.strip_prefix("@executable_path") {
                    format!("{}{rest}", dir_of(self.main_path))
                } else {
                    path.to_owned()
                }
            }
            Kind::Pe { .. } => path.to_owned(),
        }
    }
}

pub fn find(name: &str, loader: &Loader<'_>, host: &Host, files: &dyn Files) -> Found {
    match loader.binary.kind {
        Kind::Elf { .. } => elf(name, loader, host, files),
        Kind::MachO { .. } => mach(name, loader, files),
        Kind::Pe { is_64, machine } => pe(name, loader, host, files, is_64, machine),
    }
}

fn dir_of(path: &Path) -> String {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.to_string_lossy().into_owned(),
        _ => ".".to_owned(),
    }
}

fn join(dir: &str, name: &str) -> PathBuf {
    PathBuf::from(format!("{}/{}", dir.trim_end_matches('/'), name))
}

/// The order of ld.so: DT_RPATH of the binary and of each binary that loaded
/// it, when the binary has no DT_RUNPATH, then
/// LD_LIBRARY_PATH, then DT_RUNPATH, then the cache and the defaults.
fn elf(name: &str, loader: &Loader<'_>, host: &Host, files: &dyn Files) -> Found {
    let binary = loader.binary;
    if name.contains('/') {
        let path = PathBuf::from(name);
        return if files.is_file(&path) {
            Found::File(path)
        } else {
            Found::NotFound
        };
    }

    let mut dirs: Vec<String> = Vec::new();
    if binary.runpath.is_empty() {
        dirs.extend(loader.rpaths());
    }
    dirs.extend(host.ld_library_path.iter().cloned());
    dirs.extend(binary.runpath.iter().map(|d| loader.expand(d)));
    dirs.extend(host.elf_dirs.iter().cloned());

    for dir in dirs {
        let path = join(&dir, name);
        if !files.is_file(&path) {
            continue;
        }
        let kind = files.head(&path, 20).and_then(|h| parse::elf_kind(&h));
        if kind == Some(binary.kind) {
            return Found::File(path);
        }
    }
    Found::NotFound
}

/// The rules of dyld: @rpath, @loader_path and @executable_path, then an
/// absolute path. A system library that is not a file is in the shared
/// cache, when the cache holds it.
fn mach(name: &str, loader: &Loader<'_>, files: &dyn Files) -> Found {
    if let Some(rest) = name.strip_prefix("@rpath/") {
        let mut found = Found::NotFound;
        for rpath in loader.rpaths() {
            match locate(join(&rpath, rest), files) {
                Found::NotFound => {}
                // With no cache to ask, a file in a later path is better.
                Found::SharedCache if !files.has_cache() => found = Found::SharedCache,
                other => return other,
            }
        }
        return found;
    }
    locate(PathBuf::from(loader.expand(name)), files)
}

/// The file of a full path on macOS, or the shared cache.
fn locate(path: PathBuf, files: &dyn Files) -> Found {
    if files.is_file(&path) {
        Found::File(path)
    } else if system_folder(&path) && files.in_cache(&path) {
        Found::SharedCache
    } else {
        Found::NotFound
    }
}

/// True for a path in a folder whose libraries macOS keeps in the cache.
fn system_folder(path: &Path) -> bool {
    path.starts_with("/usr/lib") || path.starts_with("/System/Library")
}

/// The search of Windows for a program that is not packaged: an API set,
/// then the directory of the program, then the system directories and PATH.
/// The directory of a library that needs another library does not count. A
/// library for another machine cannot load, so it does not count too.
fn pe(
    name: &str,
    loader: &Loader<'_>,
    host: &Host,
    files: &dyn Files,
    is_64: bool,
    machine: u16,
) -> Found {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("api-ms-win-") || lower.starts_with("ext-ms-") {
        return Found::ApiSet;
    }
    let own = loader
        .main_path
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let system = if is_64 {
        &host.windows_dirs_64
    } else {
        &host.windows_dirs_32
    };
    for dir in std::iter::once(&own).chain(system) {
        let path = dir.join(name);
        if files.is_file(&path)
            && files
                .head(&path, 4096)
                .and_then(|head| parse::pe_machine(&head))
                .is_none_or(|found| pe_loads(machine, found))
        {
            return Found::File(path);
        }
    }
    Found::NotFound
}

/// True when a program for one machine loads a library for the other. The
/// system libraries of Windows on Arm hold code for x64 programs too, and
/// their header names Arm.
fn pe_loads(program: u16, library: u16) -> bool {
    const X64: u16 = 0x8664;
    const ARM64: u16 = 0xaa64;
    program == library || (program, library) == (X64, ARM64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    struct Memory(HashMap<PathBuf, Vec<u8>>);

    impl Files for Memory {
        fn is_file(&self, path: &Path) -> bool {
            self.0.contains_key(path)
        }
        fn head(&self, path: &Path, len: usize) -> Option<Vec<u8>> {
            self.0.get(path).map(|b| b[..len.min(b.len())].to_vec())
        }
    }

    fn elf_head(is_64: bool, machine: u16) -> Vec<u8> {
        let mut head = vec![0u8; 64];
        head[..4].copy_from_slice(b"\x7fELF");
        head[4] = if is_64 { 2 } else { 1 };
        head[5] = 1;
        head[18..20].copy_from_slice(&machine.to_le_bytes());
        head
    }

    fn binary(kind: Kind) -> Binary {
        Binary {
            kind,
            needed: Vec::new(),
            weak: Vec::new(),
            rpath: Vec::new(),
            runpath: Vec::new(),
            interpreter: None,
        }
    }

    const X86_64: Kind = Kind::Elf {
        is_64: true,
        machine: 0x3e,
    };

    fn loader<'a>(binary: &'a Binary, path: &'a Path) -> Loader<'a> {
        Loader {
            binary,
            path,
            main_path: path,
            inherited: &[],
        }
    }

    #[test]
    fn elf_skips_a_library_of_the_wrong_class() {
        let files = Memory(HashMap::from([
            (PathBuf::from("/usr/lib/libz.so.1"), elf_head(false, 3)),
            (PathBuf::from("/usr/lib64/libz.so.1"), elf_head(true, 0x3e)),
        ]));
        let host = Host {
            elf_dirs: vec!["/usr/lib".into(), "/usr/lib64".into()],
            ..Host::default()
        };
        let bin = binary(X86_64);
        let path = PathBuf::from("/usr/bin/tool");
        assert_eq!(
            find("libz.so.1", &loader(&bin, &path), &host, &files),
            Found::File(PathBuf::from("/usr/lib64/libz.so.1"))
        );
    }

    #[test]
    fn elf_expands_origin_in_the_runpath() {
        let files = Memory(HashMap::from([(
            PathBuf::from("/opt/app/bin/../lib/libapp.so"),
            elf_head(true, 0x3e),
        )]));
        let mut bin = binary(X86_64);
        bin.runpath = vec!["$ORIGIN/../lib".into()];
        let path = PathBuf::from("/opt/app/bin/app");
        assert_eq!(
            find("libapp.so", &loader(&bin, &path), &Host::default(), &files),
            Found::File(PathBuf::from("/opt/app/bin/../lib/libapp.so"))
        );
    }

    #[test]
    fn elf_reads_ld_library_path_before_runpath_and_after_rpath() {
        let files = Memory(HashMap::from([
            (PathBuf::from("/rpath/liba.so"), elf_head(true, 0x3e)),
            (PathBuf::from("/env/liba.so"), elf_head(true, 0x3e)),
            (PathBuf::from("/runpath/liba.so"), elf_head(true, 0x3e)),
        ]));
        let host = Host {
            ld_library_path: vec!["/env".into()],
            ..Host::default()
        };
        let path = PathBuf::from("/bin/tool");

        let mut with_rpath = binary(X86_64);
        with_rpath.rpath = vec!["/rpath".into()];
        assert_eq!(
            find("liba.so", &loader(&with_rpath, &path), &host, &files),
            Found::File(PathBuf::from("/rpath/liba.so"))
        );

        // DT_RUNPATH turns DT_RPATH off, so the environment comes first.
        let mut both = with_rpath.clone();
        both.runpath = vec!["/runpath".into()];
        assert_eq!(
            find("liba.so", &loader(&both, &path), &host, &files),
            Found::File(PathBuf::from("/env/liba.so"))
        );
    }

    #[test]
    fn elf_without_the_file_is_not_found() {
        let files = Memory(HashMap::new());
        let bin = binary(X86_64);
        let path = PathBuf::from("/bin/tool");
        let host = Host {
            elf_dirs: vec!["/lib".into()],
            ..Host::default()
        };
        assert_eq!(
            find("libnone.so", &loader(&bin, &path), &host, &files),
            Found::NotFound
        );
    }

    const ARM64: Kind = Kind::MachO {
        cputype: 0x0100_000c,
    };

    #[test]
    fn mach_o_reads_each_rpath_with_the_loader_path() {
        let files = Memory(HashMap::from([(
            PathBuf::from("/Applications/App.app/Contents/MacOS/../Frameworks/Lib.dylib"),
            Vec::new(),
        )]));
        let mut bin = binary(ARM64);
        bin.rpath = vec!["/nowhere".into(), "@loader_path/../Frameworks".into()];
        let path = PathBuf::from("/Applications/App.app/Contents/MacOS/App");
        assert_eq!(
            find(
                "@rpath/Lib.dylib",
                &loader(&bin, &path),
                &Host::default(),
                &files
            ),
            Found::File(PathBuf::from(
                "/Applications/App.app/Contents/MacOS/../Frameworks/Lib.dylib"
            ))
        );
    }

    #[test]
    fn mach_o_system_library_is_in_the_shared_cache() {
        let files = Memory(HashMap::new());
        let bin = binary(ARM64);
        let path = PathBuf::from("/usr/local/bin/tool");
        let found = |name| find(name, &loader(&bin, &path), &Host::default(), &files);
        assert_eq!(found("/usr/lib/libSystem.B.dylib"), Found::SharedCache);
        assert_eq!(
            found("/System/Library/Frameworks/IOKit.framework/Versions/A/IOKit"),
            Found::SharedCache
        );
        assert_eq!(found("/opt/homebrew/lib/libnone.dylib"), Found::NotFound);
        assert_eq!(found("@rpath/libnone.dylib"), Found::NotFound);
    }

    /// A Mac with these files, and with these libraries in its cache.
    struct Mac(&'static [&'static str], &'static [&'static str]);

    impl Files for Mac {
        fn is_file(&self, path: &Path) -> bool {
            self.0.iter().any(|p| Path::new(p) == path)
        }
        fn head(&self, _: &Path, _: usize) -> Option<Vec<u8>> {
            None
        }
        fn has_cache(&self) -> bool {
            true
        }
        fn in_cache(&self, path: &Path) -> bool {
            self.1.iter().any(|p| Path::new(p) == path)
        }
    }

    #[test]
    fn mach_o_system_library_that_the_cache_does_not_hold_is_not_found() {
        let mac = Mac(&[], &["/usr/lib/libSystem.B.dylib"]);
        let bin = binary(ARM64);
        let path = PathBuf::from("/usr/local/bin/tool");
        let found = |name| find(name, &loader(&bin, &path), &Host::default(), &mac);
        assert_eq!(found("/usr/lib/libSystem.B.dylib"), Found::SharedCache);
        assert_eq!(found("/usr/lib/libgone.dylib"), Found::NotFound);
    }

    #[test]
    fn mach_o_uses_the_rpaths_of_each_binary_in_the_chain() {
        let mac = Mac(&["/app/x/y/libD.dylib"], &[]);
        let main = PathBuf::from("/app/tool");
        let mut b = binary(ARM64);
        b.rpath = vec!["@loader_path/y".into()];
        let from_b = Loader {
            binary: &b,
            path: Path::new("/app/x/libB.dylib"),
            main_path: &main,
            inherited: &[],
        }
        .rpaths();
        let c = binary(ARM64);
        let from_c = Loader {
            binary: &c,
            path: Path::new("/app/x/y/libC.dylib"),
            main_path: &main,
            inherited: &from_b,
        };
        assert_eq!(
            find("@rpath/libD.dylib", &from_c, &Host::default(), &mac),
            Found::File(PathBuf::from("/app/x/y/libD.dylib"))
        );
    }

    #[test]
    fn mach_o_finds_a_library_of_an_rpath_in_the_shared_cache() {
        let name = "@rpath/libswift_Concurrency.dylib";
        let mut bin = binary(ARM64);
        bin.rpath = vec!["/usr/lib/swift".into(), "@loader_path".into()];
        let path = PathBuf::from("/app/tool");
        let copy = "/app/libswift_Concurrency.dylib";

        let mac = Mac(&[], &["/usr/lib/swift/libswift_Concurrency.dylib"]);
        let load = loader(&bin, &path);
        assert_eq!(
            find(name, &load, &Host::default(), &mac),
            Found::SharedCache
        );
        // An older macOS has no such library, and the program brings one.
        let old = Mac(&["/app/libswift_Concurrency.dylib"], &[]);
        assert_eq!(
            find(name, &load, &Host::default(), &old),
            Found::File(copy.into())
        );
        // Linux has no cache to ask, so the file that it sees is the answer.
        let linux = Memory(HashMap::from([(copy.into(), Vec::new())]));
        assert_eq!(
            find(name, &load, &Host::default(), &linux),
            Found::File(copy.into())
        );
    }

    #[test]
    fn elf_uses_the_rpath_of_each_binary_in_the_chain() {
        let files = Memory(HashMap::from([
            (PathBuf::from("/app/lib64/libc1.so"), elf_head(true, 0x3e)),
            (PathBuf::from("/mid/own/libc2.so"), elf_head(true, 0x3e)),
        ]));
        let main_path = PathBuf::from("/app/tool");
        let mut main = binary(X86_64);
        main.rpath = vec!["$ORIGIN/$LIB".into()];
        let from_main = loader(&main, &main_path).rpaths();
        let mut middle = binary(X86_64);
        middle.rpath = vec!["$ORIGIN/own".into()];
        let from_middle = Loader {
            binary: &middle,
            path: Path::new("/mid/libm.so"),
            main_path: &main_path,
            inherited: &from_main,
        }
        .rpaths();
        let last = binary(X86_64);
        let load = Loader {
            binary: &last,
            path: Path::new("/mid/own/liblast.so"),
            main_path: &main_path,
            inherited: &from_middle,
        };
        let found = |name| find(name, &load, &Host::default(), &files);
        assert_eq!(found("libc1.so"), Found::File("/app/lib64/libc1.so".into()));
        assert_eq!(found("libc2.so"), Found::File("/mid/own/libc2.so".into()));
    }

    #[test]
    fn pe_takes_the_directory_of_the_program_first() {
        let program_dir = PathBuf::from("C:/Program Files/App");
        let system = PathBuf::from("C:/Windows/System32");
        let files = Memory(HashMap::from([
            (program_dir.join("zlib1.dll"), Vec::new()),
            (system.join("zlib1.dll"), Vec::new()),
            (system.join("kernel32.dll"), Vec::new()),
        ]));
        let host = Host {
            windows_dirs_64: vec![system.clone()],
            ..Host::default()
        };
        let bin = binary(Kind::Pe {
            is_64: true,
            machine: 0x8664,
        });
        let path = program_dir.join("app.exe");
        let found = |name| find(name, &loader(&bin, &path), &host, &files);
        assert_eq!(
            found("zlib1.dll"),
            Found::File(program_dir.join("zlib1.dll"))
        );
        assert_eq!(
            found("kernel32.dll"),
            Found::File(system.join("kernel32.dll"))
        );
        assert_eq!(found("api-ms-win-crt-runtime-l1-1-0.dll"), Found::ApiSet);
        assert_eq!(found("missing.dll"), Found::NotFound);
    }

    fn pe_head(machine: u16) -> Vec<u8> {
        let mut head = vec![0u8; 0x100];
        head[..2].copy_from_slice(b"MZ");
        head[0x3c] = 0x80;
        head[0x80..0x84].copy_from_slice(b"PE\0\0");
        head[0x84..0x86].copy_from_slice(&machine.to_le_bytes());
        head
    }

    #[test]
    fn pe_library_of_a_library_is_in_the_directory_of_the_program() {
        let files = Memory(HashMap::from([
            (PathBuf::from("/app/b.dll"), Vec::new()),
            (PathBuf::from("/onpath/c.dll"), Vec::new()),
        ]));
        let bin = binary(Kind::Pe {
            is_64: true,
            machine: 0x8664,
        });
        let load = Loader {
            binary: &bin,
            path: Path::new("/onpath/a.dll"),
            main_path: Path::new("/app/app.exe"),
            inherited: &[],
        };
        let found = |name| find(name, &load, &Host::default(), &files);
        assert_eq!(found("b.dll"), Found::File("/app/b.dll".into()));
        assert_eq!(found("c.dll"), Found::NotFound, "beside a.dll only");
    }

    #[test]
    fn pe_skips_a_library_for_another_machine() {
        let files = Memory(HashMap::from([
            (PathBuf::from("/old/a.dll"), pe_head(0x14c)),
            (PathBuf::from("/new/a.dll"), pe_head(0x8664)),
            (PathBuf::from("/old/b.dll"), pe_head(0x14c)),
            (PathBuf::from("/new/arm.dll"), pe_head(0xaa64)),
        ]));
        let host = Host {
            windows_dirs_64: vec!["/old".into(), "/new".into()],
            ..Host::default()
        };
        let found = |machine, name| {
            let bin = binary(Kind::Pe {
                is_64: true,
                machine,
            });
            find(
                name,
                &loader(&bin, Path::new("/app/app.exe")),
                &host,
                &files,
            )
        };
        assert_eq!(found(0x8664, "a.dll"), Found::File("/new/a.dll".into()));
        assert_eq!(found(0x8664, "b.dll"), Found::NotFound);
        assert_eq!(found(0x8664, "arm.dll"), Found::File("/new/arm.dll".into()));
        assert_eq!(found(0xaa64, "a.dll"), Found::NotFound);
    }

    #[test]
    fn pe_of_32_bits_uses_its_own_directories() {
        let wow = PathBuf::from("C:/Windows/SysWOW64");
        let files = Memory(HashMap::from([(wow.join("user32.dll"), Vec::new())]));
        let host = Host {
            windows_dirs_32: vec![wow.clone()],
            windows_dirs_64: vec![PathBuf::from("C:/Windows/System32")],
            ..Host::default()
        };
        let bin = binary(Kind::Pe {
            is_64: false,
            machine: 0x14c,
        });
        let path = PathBuf::from("C:/app/app.exe");
        assert_eq!(
            find("user32.dll", &loader(&bin, &path), &host, &files),
            Found::File(wow.join("user32.dll"))
        );
    }
}
