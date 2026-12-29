//! Text for the plain terminal, outside the TUI.

/// `text` with every control character but a line break escaped: a file name
/// or what a song file says must not send commands to the terminal.
pub fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        if c.is_control() && c != '\n' {
            out.extend(c.escape_default());
        } else {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::plain;

    #[test]
    fn only_control_characters_are_escaped() {
        assert_eq!(plain("Näin \"a\".ron\nb"), "Näin \"a\".ron\nb");
        assert_eq!(
            plain("\x1b]0;x\x07\r\u{9b}2J\x7f"),
            "\\u{1b}]0;x\\u{7}\\r\\u{9b}2J\\u{7f}"
        );
    }
}
