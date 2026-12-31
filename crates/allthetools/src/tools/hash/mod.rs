//! `att hash`: give the checksum of files, and check a list of checksums.
//!
//! Linux has `sha256sum` and its family, and macOS has `shasum`. Windows has
//! `certutil -hashfile` and `Get-FileHash`, which take one file and cannot
//! check the `SHA256SUMS` file of a download. This tool writes the form of
//! `sha256sum`, and `-c` checks a list in the form of GNU or of BSD.

use std::fs::File;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;

use anyhow::{Context, Result, bail};

pub mod check;
pub mod digest;

use digest::Algorithm;

/// Give the checksum of files, or check a list of checksums.
#[derive(Debug, clap::Args)]
pub struct Args {
    /// The files. With none, or with `-`, the input stream.
    pub files: Vec<String>,

    /// The algorithm.
    #[arg(short, long, value_enum, default_value_t = Algorithm::Sha256)]
    pub algorithm: Algorithm,

    /// Read each file as a list of checksums, and check each file that it
    /// names. The algorithm of each line comes from its length or its tag.
    #[arg(short, long)]
    pub check: bool,

    /// With --check, name only the files that fail.
    #[arg(short, long, requires = "check")]
    pub quiet: bool,

    /// With --check, skip a file of the list that does not exist.
    #[arg(long, requires = "check")]
    pub ignore_missing: bool,
}

fn open(name: &str) -> Result<Box<dyn Read>> {
    if name == "-" {
        return Ok(Box::new(io::stdin().lock()));
    }
    let file = File::open(name).with_context(|| format!("could not open {name}"))?;
    Ok(Box::new(file))
}

fn digest_of(mut input: impl Read, algorithm: Algorithm) -> io::Result<String> {
    let mut hasher = algorithm.hasher();
    let mut buffer = vec![0u8; 1 << 20];
    loop {
        match input.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buffer[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(hasher.hex())
}

pub fn run(args: Args) -> Result<i32> {
    let files = if args.files.is_empty() {
        vec!["-".to_owned()]
    } else {
        args.files.clone()
    };
    if args.check {
        return check_lists(&files, &args);
    }
    let mut failed = false;
    for name in &files {
        if crate::out::closed() {
            break;
        }
        let result = open(name).and_then(|input| Ok(digest_of(input, args.algorithm)?));
        match result {
            Ok(hex) => {
                let (name, escaped) = check::escape(name, cfg!(windows));
                println!("{}{hex}  {name}", if escaped { "\\" } else { "" });
            }
            Err(e) => {
                eprintln!("att: {e:#}");
                failed = true;
            }
        }
    }
    Ok(if failed { 1 } else { 0 })
}

/// What the check found in all of the lists.
#[derive(Default)]
struct Count {
    checked: u64,
    bad: u64,
    missing: u64,
}

/// Check each list. One that att cannot read does not stop the others, so a
/// file that does not match always has its line.
fn check_lists(lists: &[String], args: &Args) -> Result<i32> {
    let mut count = Count::default();
    let mut failed = false;
    for list in lists {
        if let Err(e) = check_list(list, args, &mut count) {
            eprintln!("att: {e:#}");
            failed = true;
        }
    }
    if count.bad > 0 {
        eprintln!(
            "att: {} of {} files did not match",
            count.bad, count.checked
        );
    }
    if count.missing > 0 {
        eprintln!("att: {} files could not be read", count.missing);
    }
    if count.checked == 0 && count.missing == 0 && !failed {
        bail!("no file of the list exists here");
    }
    // Exit code 2 says that the check ran and a file did not match.
    Ok(if count.bad > 0 {
        2
    } else if count.missing > 0 || failed {
        1
    } else {
        0
    })
}

/// The lines of a list as bytes. A list in UTF-16 comes back in UTF-8.
fn lines_of(mut input: Box<dyn Read>) -> io::Result<impl Iterator<Item = io::Result<Vec<u8>>>> {
    let mut start = Vec::new();
    input.by_ref().take(2).read_to_end(&mut start)?;
    let input: Box<dyn Read> = if check::utf_16(&start).is_some() {
        input.read_to_end(&mut start)?;
        let text = check::utf_16(&start).unwrap_or_default();
        Box::new(io::Cursor::new(text))
    } else {
        Box::new(io::Cursor::new(start).chain(input))
    };
    Ok(BufReader::new(input).split(b'\n'))
}

/// Check one list. The names in a list are relative to the folder of the
/// list, as a SHA256SUMS file next to its downloads expects.
fn check_list(list: &str, args: &Args, count: &mut Count) -> Result<()> {
    let base = if list == "-" {
        Path::new(".").to_path_buf()
    } else {
        Path::new(list)
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_default()
    };
    let unreadable = || format!("could not read {list}");
    let (mut found, mut unknown) = (0u64, 0u64);
    for text in lines_of(open(list)?).with_context(unreadable)? {
        let line = match check::line(&text.with_context(unreadable)?) {
            check::Read::Line(line) => line,
            check::Read::Nothing => continue,
            check::Read::Unknown => {
                unknown += 1;
                continue;
            }
        };
        found += 1;
        // The name for the results. An escaped one stays on its line, so a
        // name cannot look like the result of another file.
        let (text, escaped) = check::escape(&line.name.to_string_lossy(), cfg!(windows));
        let name = format!("{}{text}", if escaped { "\\" } else { "" });
        let file = match File::open(base.join(&line.name)) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound && args.ignore_missing => continue,
            Err(e) => {
                println!("{name}: FAILED to open ({e})");
                count.missing += 1;
                continue;
            }
        };
        match digest_of(file, line.algorithm) {
            Ok(digest) if digest == line.digest => {
                count.checked += 1;
                if !args.quiet {
                    println!("{name}: OK");
                }
            }
            Ok(_) => {
                println!("{name}: FAILED");
                count.checked += 1;
                count.bad += 1;
            }
            Err(e) => {
                println!("{name}: FAILED to read ({e})");
                count.missing += 1;
            }
        }
    }
    if unknown > 0 {
        eprintln!(
            "att: WARNING: {unknown} lines of {list} are not checksum lines, and att did not check them"
        );
    }
    if found == 0 {
        bail!("{list} holds no line of a checksum");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A new folder for one test, which goes away with the test.
    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let path = std::env::temp_dir().join(format!("att-hash-{}-{name}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Folder(path)
        }

        fn write(&self, name: &str, bytes: impl AsRef<[u8]>) -> String {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).unwrap();
            path.to_string_lossy().into_owned()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn sum(bytes: &[u8]) -> String {
        digest_of(bytes, Algorithm::Sha256).unwrap()
    }

    /// The exit code of `att hash -c` for these lists.
    fn check(lists: &[&str]) -> i32 {
        run(Args {
            files: lists.iter().map(|l| (*l).to_owned()).collect(),
            algorithm: Algorithm::Sha256,
            check: true,
            quiet: false,
            ignore_missing: false,
        })
        .unwrap_or(1)
    }

    #[test]
    fn a_list_with_a_byte_order_mark_finds_a_changed_first_file() {
        let folder = Folder::new("bom");
        folder.write("a", "changed");
        folder.write("b", "two");
        let text = format!("\u{feff}{}  a\n{}  b\n", sum(b"one"), sum(b"two"));
        assert_eq!(check(&[&folder.write("SUMS", text)]), 2);
    }

    #[test]
    fn a_name_that_cannot_be_read_does_not_hide_a_changed_file() {
        let folder = Folder::new("folder");
        std::fs::create_dir(folder.0.join("dir")).unwrap();
        folder.write("b", "changed");
        let text = format!("{}  dir\n{}  b\n", sum(b"x"), sum(b"two"));
        assert_eq!(check(&[&folder.write("SUMS", text)]), 2);
        let text = format!("{}  dir\n", sum(b"x"));
        assert_eq!(check(&[&folder.write("SUMS", text)]), 1);
    }

    #[test]
    fn a_list_that_cannot_be_read_does_not_hide_the_next_list() {
        let folder = Folder::new("lists");
        folder.write("b", "changed");
        let bad = folder.write("BAD", format!("{}  b\n", sum(b"two")));
        let good = folder.write("GOOD", format!("{}  b\n", sum(b"changed")));
        let empty = folder.write("EMPTY", "no checksum here\n");
        let missing = folder.0.join("missing").to_string_lossy().into_owned();
        let dir = folder.0.to_string_lossy().into_owned();
        for first in [&missing, &empty, &dir] {
            assert_eq!(check(&[first, &bad]), 2, "{first}");
            assert_eq!(check(&[first, &good]), 1, "{first}");
        }
    }

    #[test]
    fn a_name_that_is_not_utf_8_does_not_stop_the_list() {
        let folder = Folder::new("latin");
        folder.write("b", "changed");
        let mut text = format!("{}  caf", sum(b"x")).into_bytes();
        text.extend(b"\xe9\n");
        text.extend(format!("{}  b\n", sum(b"two")).bytes());
        assert_eq!(check(&[&folder.write("SUMS", text)]), 2);
    }

    #[test]
    fn a_list_in_utf_16_is_read() {
        let folder = Folder::new("utf16");
        folder.write("a", "one");
        folder.write("b", "changed");
        for (second, code) in [("two", 2), ("changed", 0)] {
            let text = format!(
                "\u{feff}{}  a\r\n{}  b\r\n",
                sum(b"one"),
                sum(second.as_bytes())
            );
            let little: Vec<u8> = text.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let big: Vec<u8> = text.encode_utf16().flat_map(u16::to_be_bytes).collect();
            assert_eq!(check(&[&folder.write("LE", little)]), code);
            assert_eq!(check(&[&folder.write("BE", big)]), code);
        }
    }
}
