//! Sizes for a person.
//!
//! This module makes no system call, so its tests run on every host.

/// A size the way the label on a drive gives it: powers of ten, one decimal.
///
/// A drive is sold in powers of ten, so a person recognises this number from
/// the box.
pub fn decimal(bytes: u64) -> String {
    scaled(bytes, 1000, ["kB", "MB", "GB", "TB", "PB", "EB"], " ")
}

/// A size in the largest unit that it fills, with one decimal. `units` are the
/// names of each power of `base`, and `gap` goes before the name.
pub fn scaled(bytes: u64, base: u32, units: [&str; 6], gap: &str) -> String {
    if bytes < u64::from(base) {
        return format!("{bytes}{gap}B");
    }
    let base = f64::from(base);
    let mut value = bytes as f64;
    let mut unit = "B";
    for next in units {
        if tenths(value) < base {
            break;
        }
        value /= base;
        unit = next;
    }
    format!("{value:.1}{gap}{unit}")
}

/// The value as the text shows it, with one decimal. The next unit starts
/// when this reaches it, so no text says 1000.0 kB.
fn tenths(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// A size in powers of two, one decimal, as memory and a partition tool give
/// it.
pub fn binary(bytes: u64) -> String {
    scaled(bytes, 1024, ["KiB", "MiB", "GiB", "TiB", "PiB", "EiB"], " ")
}

/// A size for a table: the number of bytes when `exact`, and [`binary`] when not.
pub fn cell(bytes: u64, exact: bool) -> String {
    if exact {
        bytes.to_string()
    } else {
        binary(bytes)
    }
}

/// A count with a comma between each group of three digits.
pub fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{binary, decimal, grouped};

    #[test]
    fn decimal_matches_the_label_on_the_box() {
        assert_eq!(decimal(0), "0 B");
        assert_eq!(decimal(999), "999 B");
        assert_eq!(decimal(1000), "1.0 kB");
        assert_eq!(decimal(62_521_344_000), "62.5 GB");
        assert_eq!(decimal(1_000_204_886_016), "1.0 TB");
    }

    #[test]
    fn binary_uses_powers_of_two() {
        assert_eq!(binary(1023), "1023 B");
        assert_eq!(binary(1024), "1.0 KiB");
        assert_eq!(binary(16 * 1024 * 1024 * 1024), "16.0 GiB");
    }

    #[test]
    fn a_size_never_shows_a_full_unit() {
        assert_eq!(decimal(999_949), "999.9 kB");
        assert_eq!(decimal(999_960), "1.0 MB");
        assert_eq!(binary(1024 * 1024 - 1), "1.0 MiB");
        assert_eq!(decimal(u64::MAX), "18.4 EB");
    }

    #[test]
    fn grouped_puts_a_comma_between_groups_of_three() {
        assert_eq!(grouped(0), "0");
        assert_eq!(grouped(999), "999");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(62_521_344_000), "62,521,344,000");
    }
}
