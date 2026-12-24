//! Default names for new things ("Track 3", "Pattern 2", "Reverb 1") and
//! names as text of one character per terminal cell.

use unicode_width::UnicodeWidthChar;

/// The first "{prefix} N" that `used` does not contain, counting from 1.
pub(crate) fn first_unused_name<'a>(prefix: &str, used: impl Iterator<Item = &'a str>) -> String {
    let used: Vec<&str> = used.collect();
    (1..)
        .map(|n| format!("{prefix} {n}"))
        .find(|name| !used.contains(&name.as_str()))
        .unwrap_or_default()
}

/// `name` as one character per terminal cell, for text that is laid out by
/// counting characters: control characters become spaces, and characters that
/// are not exactly one cell wide (wide, zero-width, combining) become `?`.
#[must_use]
pub fn one_cell_name(name: &str) -> String {
    let one_cell = |c: char| match c.width() {
        _ if c.is_control() => ' ',
        Some(1) => c,
        _ => '?',
    };
    name.chars().map(one_cell).collect()
}

#[cfg(test)]
mod tests {
    use super::{first_unused_name, one_cell_name};

    #[test]
    fn a_name_takes_one_cell_per_character() {
        assert_eq!(one_cell_name("H\u{e4}ll 2"), "H\u{e4}ll 2");
        assert_eq!(one_cell_name("\u{9f13}a\u{301}\u{7}b"), "?a? b");
    }

    #[test]
    fn takes_the_lowest_free_number() {
        assert_eq!(first_unused_name("Reverb", [].into_iter()), "Reverb 1");
        let used = ["Reverb 1", "Reverb 3", "Delay 2"];
        assert_eq!(first_unused_name("Reverb", used.into_iter()), "Reverb 2");
        assert_eq!(first_unused_name("Delay", used.into_iter()), "Delay 1");
    }
}
