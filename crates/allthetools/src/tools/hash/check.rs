//! The lines of a list of checksums, in the two forms that the tools of the
//! hosts write:
//!
//! - GNU: `<digest>  <name>`, with `*` before the name in binary mode.
//! - BSD: `SHA256 (<name>) = <digest>`.
//!
//! A backslash before the line says that the name has escapes: `\\` for a
//! backslash, `\n` for a line feed and `\r` for a carriage return.
//!
//! This module makes no system call, so its tests run on every host.

use std::ffi::OsString;

use super::digest::Algorithm;

/// One line of a list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub algorithm: Algorithm,
    pub digest: String,
    pub name: OsString,
}

/// What one line of a list says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Read {
    /// A checksum and its file.
    Line(Line),
    /// A blank line or a comment.
    Nothing,
    /// Text of another form. The person must know about it, because it can
    /// be a checksum with an error in it.
    Unknown,
}

/// Read one line. A name on Linux and macOS is bytes and not always text, so
/// the line is bytes too.
pub fn line(line: &(impl AsRef<[u8]> + ?Sized)) -> Read {
    let line = line.as_ref();
    // Some programs of Windows start a file with a byte order mark.
    let line = line.strip_prefix(b"\xef\xbb\xbf").unwrap_or(line);
    // One character for each byte, which `name_of` turns back. Each mark of
    // the two forms is ASCII, so no other byte can look like one.
    let text: String = line.iter().map(|&b| char::from(b)).collect();
    let text = text.trim_end_matches(['\r', '\n']);
    if text.trim().is_empty() || text.starts_with('#') {
        return Read::Nothing;
    }
    let parts = match text.strip_prefix('\\') {
        // Without the backslash at the start, a backslash in the name is a
        // character as each other.
        None => checksum(text).map(|(algorithm, digest, name)| (algorithm, digest, name.into())),
        Some(text) => checksum(text)
            .and_then(|(algorithm, digest, name)| Some((algorithm, digest, unescape(name)?))),
    };
    parts
        .and_then(|(algorithm, digest, name)| {
            Some(Line {
                algorithm,
                digest: digest.to_ascii_lowercase(),
                name: name_of(&name)?,
            })
        })
        .map_or(Read::Unknown, Read::Line)
}

/// The name behind one character for each byte. On Windows a name is text,
/// so bytes that are not UTF-8 give None there.
fn name_of(name: &str) -> Option<OsString> {
    let bytes = name.chars().map(|c| c as u8).collect();
    #[cfg(unix)]
    return Some(std::os::unix::ffi::OsStringExt::from_vec(bytes));
    #[cfg(not(unix))]
    return String::from_utf8(bytes).ok().map(OsString::from);
}

/// The text of a list in UTF-16, which a redirection of Windows PowerShell
/// writes. None is a list in another encoding.
pub fn utf_16(list: &[u8]) -> Option<String> {
    let read: fn([u8; 2]) -> u16 = match list {
        [0xff, 0xfe, ..] => u16::from_le_bytes,
        [0xfe, 0xff, ..] => u16::from_be_bytes,
        _ => return None,
    };
    let units: Vec<u16> = list[2..]
        .chunks_exact(2)
        .map(|pair| read([pair[0], pair[1]]))
        .collect();
    Some(String::from_utf16_lossy(&units))
}

/// The name behind its escapes. It reads the name one time from left to
/// right, so `\\n` is a backslash and the letter n. An escape of another
/// kind gives None.
fn unescape(name: &str) -> Option<String> {
    let mut out = String::with_capacity(name.len());
    let mut chars = name.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next()? {
                '\\' => '\\',
                'n' => '\n',
                'r' => '\r',
                _ => return None,
            },
            c => c,
        });
    }
    Some(out)
}

/// The name for one line of output, and true when it has escapes. The line
/// then starts with a backslash.
///
/// On Windows a backslash is between the folders of each path, so there it
/// does not start the escapes.
pub fn escape(name: &str, windows: bool) -> (String, bool) {
    if name.contains(['\n', '\r']) || (name.contains('\\') && !windows) {
        let name = name
            .replace('\\', "\\\\")
            .replace('\n', "\\n")
            .replace('\r', "\\r");
        (name, true)
    } else {
        (name.to_owned(), false)
    }
}

/// The algorithm, the digest and the name of a line.
fn checksum(text: &str) -> Option<(Algorithm, &str, &str)> {
    // BSD: TAG (name) = digest
    if let Some((left, digest)) = text.rsplit_once(") = ")
        && let Some((tag, name)) = left.split_once(" (")
        && let Some(algorithm) = Algorithm::from_tag(tag)
        && is_hex(digest, algorithm)
    {
        return Some((algorithm, digest, name));
    }
    // GNU: digest, a space, a space or a star, name
    let (digest, rest) = text.split_once(' ')?;
    let name = rest.strip_prefix([' ', '*'])?;
    let algorithm = Algorithm::from_hex_len(digest.len())?;
    if !is_hex(digest, algorithm) || name.is_empty() {
        return None;
    }
    Some((algorithm, digest, name))
}

fn is_hex(digest: &str, algorithm: Algorithm) -> bool {
    Algorithm::from_hex_len(digest.len()) == Some(algorithm)
        && digest.bytes().all(|b| b.is_ascii_hexdigit())
}

#[cfg(test)]
mod tests {
    use super::*;

    const DIGEST: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    /// The checksum of a line that has one.
    fn good(text: &str) -> Line {
        match line(text) {
            Read::Line(line) => line,
            other => panic!("{text:?} gives {other:?}"),
        }
    }

    #[test]
    fn the_gnu_form_is_read_in_text_and_in_binary_mode() {
        let expected = Line {
            algorithm: Algorithm::Sha256,
            digest: DIGEST.to_owned(),
            name: "my file.iso".into(),
        };
        assert_eq!(good(&format!("{DIGEST}  my file.iso")), expected);
        assert_eq!(good(&format!("{DIGEST} *my file.iso\r\n")), expected);
    }

    #[test]
    fn the_bsd_form_is_read() {
        let got = good(&format!("SHA256 (a (1).iso) = {}", DIGEST.to_uppercase()));
        assert_eq!(got.algorithm, Algorithm::Sha256);
        assert_eq!(got.name, "a (1).iso");
        assert_eq!(got.digest, DIGEST);
        let md5 = good("MD5 (x) = d41d8cd98f00b204e9800998ecf8427e");
        assert_eq!(md5.algorithm, Algorithm::Md5);
    }

    #[test]
    fn a_blank_line_and_a_comment_say_nothing() {
        assert_eq!(line(""), Read::Nothing);
        assert_eq!(line(" \r\n"), Read::Nothing);
        assert_eq!(line("# a comment"), Read::Nothing);
    }

    #[test]
    fn a_line_of_another_form_is_not_the_same_as_a_blank_line() {
        assert_eq!(line("not a checksum"), Read::Unknown);
        assert_eq!(line(&format!("{}  x", &DIGEST[..63])), Read::Unknown);
        assert_eq!(line(&format!("{}zz  x", &DIGEST[..62])), Read::Unknown);
        assert_eq!(line(&format!("{DIGEST}x name")), Read::Unknown);
    }

    #[test]
    fn a_byte_order_mark_does_not_hide_the_first_line() {
        assert_eq!(good(&format!("\u{feff}{DIGEST}  a")).name, "a");
    }

    #[test]
    fn a_name_keeps_its_characters_that_are_not_ascii() {
        assert_eq!(
            good(&format!("{DIGEST}  caf\u{e9} \u{4e16}")).name,
            "caf\u{e9} \u{4e16}"
        );
        let text = format!(r"\{DIGEST}  \\caf") + "\u{e9}";
        assert_eq!(good(&text).name, "\\caf\u{e9}");
    }

    #[test]
    fn a_backslash_before_the_line_starts_the_escapes() {
        let name = |text: String| good(&text).name;
        assert_eq!(
            name(format!(r"\{DIGEST}  back\\slash.txt")),
            r"back\slash.txt"
        );
        assert_eq!(
            name(format!(r"\{DIGEST}  two\nlines.txt")),
            "two\nlines.txt"
        );
        assert_eq!(name(format!(r"\{DIGEST} *a\\nb\rc")), "a\\nb\rc");
        assert_eq!(
            name(format!(r"\SHA256 (back\\slash.txt) = {DIGEST}")),
            r"back\slash.txt"
        );
        assert_eq!(
            name(format!(r"{DIGEST}  back\nslash.txt")),
            r"back\nslash.txt"
        );
        assert_eq!(line(&format!(r"\{DIGEST}  bad\escape")), Read::Unknown);
        assert_eq!(line(&format!(r"\{DIGEST}  end\")), Read::Unknown);
    }

    #[test]
    fn an_escaped_name_reads_back_the_same() {
        for name in [
            r"back\slash",
            "two\nlines",
            "a\\nb",
            "a\rb",
            "end\r",
            "plain name",
        ] {
            let (text, escaped) = escape(name, false);
            assert!(!text.contains(['\n', '\r']));
            let start = if escaped { "\\" } else { "" };
            assert_eq!(good(&format!("{start}{DIGEST}  {text}")).name, name);
        }
        assert_eq!(escape("plain", false), ("plain".to_owned(), false));
        assert_eq!(escape(r"C:\a\b", true), (r"C:\a\b".to_owned(), false));
    }
}
