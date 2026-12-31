//! The parts of the trash of the freedesktop.org specification, which the
//! file managers of Linux share: the name of an entry, and the info file
//! that says where the entry came from.
//!
//! This module makes no system call, so its tests run on every host.

/// A local date and time, as the info file gives it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// The bytes of a path in the form of a URL: each byte that is not a
/// letter, a digit, a slash or one of `-._~` becomes `%XX`.
pub fn encode(path: &[u8]) -> String {
    let mut out = String::new();
    for &b in path {
        if b.is_ascii_alphanumeric() || b"/-._~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// The text of the info file of one entry. `path` is absolute for the trash
/// in the home folder, and relative to the top of the volume for the trash
/// of another volume.
pub fn info(path: &[u8], when: Stamp) -> String {
    format!(
        "[Trash Info]\nPath={}\nDeletionDate={:04}-{:02}-{:02}T{:02}:{:02}:{:02}\n",
        encode(path),
        when.year,
        when.month,
        when.day,
        when.hour,
        when.minute,
        when.second
    )
}

/// The name of an entry in the trash. The first try is the name of the
/// file. Each next try puts a number before the extension, as `gio trash`
/// does: `notes.txt`, `notes.2.txt`, `notes.3.txt`.
///
/// A long name loses characters before the number or the extension, so the
/// name of the info file is not too long. `Path=` keeps the full name.
pub fn candidate(name: &str, attempt: u32) -> String {
    // A name has at most 255 bytes, and `.trashinfo` takes 10 of them.
    const LIMIT: usize = 245;
    let number = match attempt {
        0 | 1 => String::new(),
        n => format!(".{n}"),
    };
    let (stem, extension) = match name.rfind('.') {
        // A long end is not an extension that a person needs.
        Some(dot) if dot > 0 && name.len() - dot <= 32 => name.split_at(dot),
        _ => (name, ""),
    };
    let mut end = stem.len().min(LIMIT - number.len() - extension.len());
    while !stem.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{number}{extension}", &stem[..end])
}

/// True when the text of a path names a folder by its place and not by its
/// name: `.`, `..`, the root, or the root of a drive on Windows. A person who
/// writes `att trash .*` does not want the folder above in the trash.
/// `Path::components` hides a last `.`, so this looks at the bytes.
pub fn no_name(path: &[u8], windows: bool) -> bool {
    let slash = |b: &u8| *b == b'/' || (windows && *b == b'\\');
    let Some(end) = path.iter().rposition(|b| !slash(b)) else {
        return true;
    };
    // `C:..` is a path of Windows too.
    let last = path[..=end]
        .rsplit(|b| slash(b) || (windows && *b == b':'))
        .next()
        .unwrap_or_default();
    // Windows removes a space at the end of a name.
    let last = if windows { last.trim_ascii_end() } else { last };
    matches!(last, b"" | b"." | b"..")
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHEN: Stamp = Stamp {
        year: 2026,
        month: 10,
        day: 16,
        hour: 9,
        minute: 5,
        second: 7,
    };

    #[test]
    fn the_info_file_follows_the_specification() {
        assert_eq!(
            info(b"/home/me/My Notes.txt", WHEN),
            "[Trash Info]\nPath=/home/me/My%20Notes.txt\nDeletionDate=2026-10-16T09:05:07\n"
        );
    }

    #[test]
    fn each_byte_outside_the_safe_set_is_encoded() {
        assert_eq!(encode(b"a b%c"), "a%20b%25c");
        assert_eq!(encode("\u{e9}".as_bytes()), "%C3%A9");
        assert_eq!(encode(b"dir/x-y_z.~"), "dir/x-y_z.~");
    }

    #[test]
    fn a_later_try_puts_a_number_before_the_extension() {
        assert_eq!(candidate("notes.txt", 1), "notes.txt");
        assert_eq!(candidate("notes.txt", 2), "notes.2.txt");
        assert_eq!(candidate("archive.tar.gz", 3), "archive.tar.3.gz");
        assert_eq!(candidate("README", 2), "README.2");
        assert_eq!(candidate(".bashrc", 2), ".bashrc.2");
    }

    #[test]
    fn a_path_with_no_name_of_its_own_is_found() {
        for path in [".", "..", "./", "a/..", "a/../", "a/.", "a//.//", "/", "//"] {
            assert!(no_name(path.as_bytes(), false), "{path}");
            assert!(no_name(path.as_bytes(), true), "{path}");
        }
        for path in [r"a\..", r"..\", r"C:\", "C:", "C:..", r"C:\a\.", ".. "] {
            assert!(no_name(path.as_bytes(), true), "{path}");
        }
        for path in ["a", ".bashrc", "../a", "./a/", "...a", "a..", "..a", "/tmp"] {
            assert!(!no_name(path.as_bytes(), false), "{path}");
            assert!(!no_name(path.as_bytes(), true), "{path}");
        }
        // On Linux and macOS these are characters of a name.
        for path in [r"a\..", "C:", ".. "] {
            assert!(!no_name(path.as_bytes(), false), "{path}");
        }
    }

    #[test]
    fn a_long_name_leaves_space_for_the_end_of_the_info_file() {
        let long = |c: &str, end: &str| format!("{}{end}", c.repeat((255 - end.len()) / c.len()));
        for name in [
            long("a", ""),
            long("a", ".txt"),
            long("\u{e9}", ".txt"),
            long("\u{4e16}", ""),
            format!("a.{}", "b".repeat(253)),
        ] {
            for attempt in [1, 2, 9999] {
                let entry = candidate(&name, attempt);
                assert!(entry.len() + ".trashinfo".len() <= 255, "{entry}");
                assert!(entry.len() > 235, "{entry} lost too much");
            }
            assert_ne!(candidate(&name, 1), candidate(&name, 2));
        }
        assert!(candidate(&long("a", ".txt"), 2).ends_with("a.2.txt"));
        assert_eq!(candidate(&"a".repeat(245), 1), "a".repeat(245));
    }
}
