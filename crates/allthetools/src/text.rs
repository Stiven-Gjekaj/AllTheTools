//! Text from a device, a file name or a network, for the terminal of a
//! person.
//!
//! This module makes no system call, so its tests run on every host.

/// True for a character that a terminal obeys and does not show: a control
/// character, or a mark that turns the direction of the text.
pub fn is_command(c: char) -> bool {
    c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
}

/// A name on one line, with `?` in place of each character that a terminal
/// obeys, as `ls` shows it.
pub fn clean(name: &str) -> String {
    name.chars()
        .map(|c| if is_command(c) { '?' } else { c })
        .collect()
}

/// As [`clean`], for text of more than one line. A line feed and a tab stay.
pub fn clean_lines(text: &str) -> String {
    text.chars()
        .map(|c| {
            if is_command(c) && c != '\n' && c != '\t' {
                '?'
            } else {
                c
            }
        })
        .collect()
}

/// The value with no space at its ends. An empty value gives None.
pub fn filled(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    (!value.is_empty()).then(|| value.to_owned())
}

/// Text for a call of Windows: UTF-16 with a null at the end.
pub fn utf16(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Text from a buffer of Windows, up to the first null.
pub fn from_utf16(units: &[u16]) -> String {
    let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

/// The bytes as pairs of hex digits in small letters, with `between` between
/// the pairs.
pub fn hex(bytes: &[u8], between: &str) -> String {
    let pairs: Vec<String> = bytes.iter().map(|b| format!("{b:02x}")).collect();
    pairs.join(between)
}

/// The characters that take no column: the marks that go onto the letter
/// before them, and the joiners. macOS writes `é` in a file name as `e` and a
/// mark.
const NO_COLUMN: [(char, char); 7] = [
    ('\u{300}', '\u{36f}'),
    ('\u{1160}', '\u{11ff}'),
    ('\u{200b}', '\u{200f}'),
    ('\u{20d0}', '\u{20ff}'),
    ('\u{3099}', '\u{309a}'),
    ('\u{fe00}', '\u{fe0f}'),
    ('\u{fe20}', '\u{fe2f}'),
];

/// The blocks of Unicode whose characters take two columns: the scripts of
/// China, Japan and Korea, and the emoji.
const TWO_COLUMNS: [(char, char); 14] = [
    ('\u{1100}', '\u{115f}'),
    ('\u{2e80}', '\u{303e}'),
    ('\u{3041}', '\u{a4c6}'),
    ('\u{a960}', '\u{a97c}'),
    ('\u{ac00}', '\u{d7a3}'),
    ('\u{f900}', '\u{faff}'),
    ('\u{fe30}', '\u{fe6b}'),
    ('\u{ff01}', '\u{ff60}'),
    ('\u{ffe0}', '\u{ffe6}'),
    ('\u{1f300}', '\u{1f320}'),
    ('\u{1f330}', '\u{1f64f}'),
    ('\u{1f680}', '\u{1f6fc}'),
    ('\u{1f900}', '\u{1faff}'),
    ('\u{20000}', '\u{3fffd}'),
];

/// The columns that a character takes in a terminal.
///
/// This knows the large blocks, and not each symbol that some terminals draw
/// wide.
pub fn columns(c: char) -> usize {
    let is_in = |ranges: &[(char, char)]| ranges.iter().any(|(a, b)| (*a..=*b).contains(&c));
    if c.is_ascii() {
        1
    } else if is_in(&NO_COLUMN) {
        0
    } else if is_in(&TWO_COLUMNS) {
        2
    } else {
        1
    }
}

/// The columns that a text takes in a terminal.
pub fn width(text: &str) -> usize {
    text.chars().map(columns).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_give_a_command_to_the_terminal() {
        assert_eq!(clean("a\x1b]0;x\x07b"), "a?]0;x?b");
        assert_eq!(clean("a\nb\rc\td"), "a?b?c?d");
        // The control characters above ASCII, and a turn of the direction.
        assert_eq!(clean("\u{9b}2J\u{202e}x"), "?2J?x");
    }

    #[test]
    fn from_utf16_stops_at_the_first_null() {
        assert_eq!(from_utf16(&[104, 105, 0, 120]), "hi");
        assert_eq!(from_utf16(&[104, 105]), "hi");
    }

    #[test]
    fn a_name_in_any_language_stays() {
        let name = "caf\u{e9} \u{65e5}\u{672c} \u{5d0}\u{5d1} \u{1f600}";
        assert_eq!(clean(name), name);
    }

    #[test]
    fn the_width_is_the_columns_of_the_terminal() {
        assert_eq!(width("abc"), 3);
        assert_eq!(width("caf\u{e9}"), 4);
        assert_eq!(width("cafe\u{301}"), 4);
        assert_eq!(width("\u{65e5}\u{672c}"), 4);
        assert_eq!(width("\u{d55c}\u{ae00}"), 4);
        assert_eq!(width("\u{1f600}"), 2);
    }

    #[test]
    fn lines_and_tabs_stay_in_a_text() {
        assert_eq!(clean_lines("a\tb\n\x1b[2Jc\r\n"), "a\tb\n?[2Jc?\n");
    }
}
