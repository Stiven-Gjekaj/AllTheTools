//! The screen of `att watch`: the title, the lines cut to the terminal, and
//! the marks on the characters that changed.
//!
//! This module makes no system call, so its tests run on every host.

use std::time::Duration;

use crate::text::columns;

/// The control sequence that starts a mark, and the one that ends it.
pub const MARK: &str = "\x1b[7m";
pub const PLAIN: &str = "\x1b[0m";

/// The title line: the interval and the command, as `watch` shows them.
pub fn title(interval: Duration, command: &str, code: Option<i32>) -> String {
    let mut text = format!(
        "Every {:.1}s: {}",
        interval.as_secs_f64(),
        crate::text::clean(command)
    );
    match code {
        Some(0) => {}
        Some(code) => text.push_str(&format!("  (exit {code})")),
        None => text.push_str("  (stopped by a signal)"),
    }
    text
}

/// The text with no control sequence, such as a color, as `watch` shows it.
///
/// A sequence takes no column, so a cut in one would leave its color on, and
/// a mark in one would break it. A backspace takes the character before it.
fn plain(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.peek().copied() {
                // A sequence with parameters: it ends with a letter or a
                // sign from `@` to `~`.
                Some('[') => {
                    chars.next();
                    while chars.next_if(|c| matches!(c, ' '..='?')).is_some() {}
                    chars.next_if(|c| matches!(c, '@'..='~'));
                }
                // A text for the terminal, such as its title: it ends with
                // BEL, or with ESC and a backslash.
                Some(']' | 'P' | 'X' | '^' | '_') => {
                    while let Some(c) = chars.next_if(|c| *c != '\n') {
                        if c == '\x07' || (c == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                // A short sequence, such as the choice of a character set.
                _ => {
                    while chars.next_if(|c| matches!(c, ' '..='/')).is_some() {}
                    chars.next_if(|c| matches!(c, '0'..='~'));
                }
            },
            '\x08' => {
                if !out.ends_with('\n') {
                    out.pop();
                }
            }
            '\n' | '\t' => out.push(c),
            c if crate::text::is_command(c) => {}
            c => out.push(c),
        }
    }
    out
}

/// Turn tabs into spaces to the next column that is a multiple of 8, so a
/// line has the width that it shows.
fn expand(line: &str) -> String {
    let mut out = String::new();
    let mut column = 0;
    for c in line.chars() {
        if c == '\t' {
            let next = (column / 8 + 1) * 8;
            out.extend(std::iter::repeat_n(' ', next - column));
            column = next;
        } else {
            out.push(c);
            column += columns(c);
        }
    }
    out
}

/// The start of a line that fits in `cols` columns.
pub fn cut(line: &str, cols: usize) -> String {
    let mut used = 0;
    line.chars()
        .take_while(|c| {
            used += columns(*c);
            used <= cols
        })
        .collect()
}

/// The output stream, then the error stream on a line of its own.
pub fn join(output: String, errors: &str) -> String {
    let mut text = output;
    if !text.is_empty() && !text.ends_with('\n') && !errors.is_empty() {
        text.push('\n');
    }
    text.push_str(errors);
    text
}

/// The lines of the output that fit in `rows` lines of `cols` columns. A
/// longer line is cut, and the lines past the last row are dropped, as
/// `watch` does.
pub fn fit(output: &str, rows: usize, cols: usize) -> Vec<String> {
    plain(output)
        .lines()
        .take(rows)
        .map(|line| cut(&expand(line), cols))
        .collect()
}

/// The lines with a mark on each character that is not the same as the
/// character at the same place before.
pub fn mark(before: &[String], now: &[String]) -> Vec<String> {
    now.iter()
        .enumerate()
        .map(|(i, line)| {
            let old: Vec<char> = before
                .get(i)
                .map(|l| l.chars().collect())
                .unwrap_or_default();
            let mut out = String::new();
            let mut on = false;
            for (j, c) in line.chars().enumerate() {
                let changed = old.get(j) != Some(&c);
                if changed != on {
                    out.push_str(if changed { MARK } else { PLAIN });
                    on = changed;
                }
                out.push(c);
            }
            if on {
                out.push_str(PLAIN);
            }
            out
        })
        .collect()
}

/// The full text of one frame: the control sequences that clear the screen,
/// the title with an empty line, and the lines.
///
/// No line feed comes after the last line. On a full screen it would move
/// the first line out of the terminal.
pub fn frame(title: Option<&str>, lines: &[String]) -> String {
    let mut out = String::from("\x1b[H\x1b[2J");
    if let Some(title) = title {
        out.push_str(title);
        out.push_str("\n\n");
    }
    out.push_str(&lines.join("\n"));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_title_gives_the_interval_the_command_and_a_failure() {
        let every = Duration::from_secs(2);
        assert_eq!(title(every, "ls -l", Some(0)), "Every 2.0s: ls -l");
        assert_eq!(
            title(Duration::from_millis(500), "df", Some(3)),
            "Every 0.5s: df  (exit 3)"
        );
        assert_eq!(title(every, "a\nb", Some(0)), "Every 2.0s: a?b");
        assert!(title(every, "x", None).contains("signal"));
    }

    #[test]
    fn fit_cuts_long_lines_and_extra_rows() {
        let lines = fit("abcdef\nxy\nthird\n", 2, 4);
        assert_eq!(lines, ["abcd", "xy"]);
    }

    #[test]
    fn a_control_sequence_does_not_reach_the_screen() {
        assert_eq!(fit("\x1b[31mred\x1b[0m\n", 1, 5), ["red"]);
        assert_eq!(fit("\x1b]0;title\x07a\x1b]8;;u\x1b\\b\n", 1, 9), ["ab"]);
        assert_eq!(fit("\x1b(Ba\x1b7b\x07c\n", 1, 9), ["abc"]);
        // A sequence with no end takes its own line only.
        assert_eq!(fit("a\x1b]0;x\nb\n\x1b[3", 3, 9), ["a", "b"]);
    }

    #[test]
    fn a_backspace_takes_the_character_before_it() {
        assert_eq!(fit("N\x08NA\x08A\n", 1, 9), ["NA"]);
    }

    #[test]
    fn a_wide_character_takes_two_columns() {
        assert_eq!(
            fit("\u{65e5}\u{672c}\u{8a9e}\n", 1, 5),
            ["\u{65e5}\u{672c}"]
        );
        assert_eq!(fit("\u{65e5}\tx\n", 1, 9), ["\u{65e5}      x"]);
    }

    #[test]
    fn the_error_stream_starts_on_its_own_line() {
        assert_eq!(join("50 %".to_owned(), "failed\n"), "50 %\nfailed\n");
        assert_eq!(join("a\n".to_owned(), "b"), "a\nb");
        assert_eq!(join(String::new(), "b"), "b");
        assert_eq!(join("a".to_owned(), ""), "a");
    }

    #[test]
    fn a_full_frame_does_not_scroll_the_terminal() {
        let feeds = |text: &str| text.matches('\n').count();
        let lines = fit("1\n2\n3\n4\n5\n6\n7\n", 4, 20);
        assert_eq!(feeds(&frame(Some("title"), &lines)), 5, "6 rows");
        assert_eq!(feeds(&frame(None, &lines)), 3, "4 rows");
    }

    #[test]
    fn a_tab_becomes_spaces_to_the_next_stop() {
        assert_eq!(fit("a\tb\r\n", 5, 80), ["a       b"]);
        assert_eq!(fit("12345678\tx", 5, 80), ["12345678        x"]);
    }

    #[test]
    fn only_the_changed_characters_get_a_mark() {
        let before = vec!["load 0.10".to_owned()];
        let now = vec!["load 0.25".to_owned(), "new".to_owned()];
        let marked = mark(&before, &now);
        assert_eq!(marked[0], format!("load 0.{MARK}25{PLAIN}"));
        assert_eq!(marked[1], format!("{MARK}new{PLAIN}"));
    }

    #[test]
    fn the_same_lines_get_no_mark() {
        let lines = vec!["same".to_owned()];
        assert_eq!(mark(&lines, &lines), lines);
    }
}
