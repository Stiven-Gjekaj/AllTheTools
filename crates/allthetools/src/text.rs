//! Text from a device, a file name or a network, for the terminal of a
//! person.
//!
//! This module makes no system call, so its tests run on every host.

/// True for a character that a terminal obeys and does not show: a control
/// character, or a mark that turns the direction of the text.
fn is_command(c: char) -> bool {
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
    fn a_name_in_any_language_stays() {
        let name = "caf\u{e9} \u{65e5}\u{672c} \u{5d0}\u{5d1} \u{1f600}";
        assert_eq!(clean(name), name);
    }

    #[test]
    fn lines_and_tabs_stay_in_a_text() {
        assert_eq!(clean_lines("a\tb\n\x1b[2Jc\r\n"), "a\tb\n?[2Jc?\n");
    }
}
