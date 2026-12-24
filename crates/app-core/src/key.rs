//! Frontend-independent key chords (PLAN.md 6.1). A frontend translates its
//! native key event with [`KeyChord::new`]; keymap files write the chord as a
//! string such as `j`, `L`, `space`, `ctrl-l` or `shift-tab`.

use std::fmt;
use std::str::FromStr;

/// A key without modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Key {
    /// A printable character, already shifted (`'L'`, not shift-l). A space is [`Key::Space`].
    Char(char),
    Space,
    Enter,
    Esc,
    Tab,
    /// Shift-Tab. Written `shift-tab` (`backtab` is accepted too).
    BackTab,
    Backspace,
    /// The forward-delete key. In the keymap it deletes like `backspace`; text entry ignores it.
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    /// A function key, 1..=12.
    F(u8),
}

/// The modifier keys of a chord. `shift` is only kept for named keys.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Modifiers {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
}

/// A key plus modifiers, normalized by [`KeyChord::new`] so equal chords
/// compare equal whatever the frontend reported:
/// * shift is dropped for printable keys (the char is already shifted),
/// * a space is [`Key::Space`],
/// * Shift-Tab is [`Key::BackTab`] without the shift flag,
/// * ctrl with a letter uses the lowercase letter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct KeyChord {
    key: Key,
    mods: Modifiers,
}

impl KeyChord {
    /// Builds a normalized chord.
    #[must_use]
    pub fn new(key: Key, mut mods: Modifiers) -> Self {
        if matches!(key, Key::Char(_)) {
            mods.shift = false;
        }
        let key = match key {
            Key::Char(' ') => Key::Space,
            Key::Tab if mods.shift => Key::BackTab,
            Key::Char(c) if mods.ctrl => Key::Char(c.to_ascii_lowercase()),
            other => other,
        };
        if key == Key::BackTab {
            mods.shift = false;
        }
        Self { key, mods }
    }

    /// A plain key without modifiers.
    #[must_use]
    pub fn plain(key: Key) -> Self {
        Self::new(key, Modifiers::default())
    }

    /// A plain printable character.
    #[must_use]
    pub fn char(c: char) -> Self {
        Self::plain(Key::Char(c))
    }

    /// Ctrl plus a printable character.
    #[must_use]
    pub fn ctrl(c: char) -> Self {
        Self::new(
            Key::Char(c),
            Modifiers {
                ctrl: true,
                ..Modifiers::default()
            },
        )
    }

    #[must_use]
    pub fn key(self) -> Key {
        self.key
    }

    #[must_use]
    pub fn mods(self) -> Modifiers {
        self.mods
    }
}

/// What happened to a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyPhase {
    Press,
    /// The key is held and the terminal or window system sends it again.
    Repeat,
    Release,
}

/// One key event of a frontend.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyInput {
    pub chord: KeyChord,
    pub phase: KeyPhase,
}

/// Why a chord string was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChordError(pub String);

impl fmt::Display for ChordError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ChordError {}

const NAMED: [(&str, Key); 15] = [
    ("space", Key::Space),
    ("enter", Key::Enter),
    ("esc", Key::Esc),
    ("tab", Key::Tab),
    ("backtab", Key::BackTab),
    ("backspace", Key::Backspace),
    ("delete", Key::Delete),
    ("left", Key::Left),
    ("right", Key::Right),
    ("up", Key::Up),
    ("down", Key::Down),
    ("home", Key::Home),
    ("end", Key::End),
    ("pageup", Key::PageUp),
    ("pagedown", Key::PageDown),
];

fn parse_key(text: &str) -> Result<Key, ChordError> {
    let mut chars = text.chars();
    if let (Some(c), None) = (chars.next(), chars.next()) {
        return Ok(Key::Char(c));
    }
    let lower = text.to_ascii_lowercase();
    if let Some((_, key)) = NAMED.iter().find(|(name, _)| *name == lower) {
        return Ok(*key);
    }
    if let Some(n) = lower.strip_prefix('f').and_then(|n| n.parse::<u8>().ok())
        && (1..=12).contains(&n)
    {
        return Ok(Key::F(n));
    }
    Err(ChordError(format!("unknown key '{text}'")))
}

impl FromStr for KeyChord {
    type Err = ChordError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let mut mods = Modifiers::default();
        let mut rest = s;
        loop {
            let flag = [
                ("ctrl-", &mut mods.ctrl),
                ("alt-", &mut mods.alt),
                ("shift-", &mut mods.shift),
            ]
            .into_iter()
            .find(|(prefix, _)| rest.len() > prefix.len() && rest.starts_with(prefix));
            let Some((prefix, flag)) = flag else { break };
            *flag = true;
            rest = &rest[prefix.len()..];
        }
        let key = parse_key(rest)?;
        if mods.shift && matches!(key, Key::Char(_)) {
            return Err(ChordError(format!(
                "'{s}': shift is part of a printable key, write the shifted character instead"
            )));
        }
        Ok(Self::new(key, mods))
    }
}

impl fmt::Display for KeyChord {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.mods.ctrl {
            f.write_str("ctrl-")?;
        }
        if self.mods.alt {
            f.write_str("alt-")?;
        }
        if self.mods.shift || self.key == Key::BackTab {
            f.write_str("shift-")?;
        }
        match self.key {
            Key::Char(c) => write!(f, "{c}"),
            Key::BackTab => f.write_str("tab"),
            Key::F(n) => write!(f, "f{n}"),
            key => {
                let name = NAMED
                    .iter()
                    .find(|(_, k)| *k == key)
                    .map_or("?", |(n, _)| n);
                f.write_str(name)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(s: &str) -> KeyChord {
        s.parse().unwrap_or_else(|e| panic!("{s}: {e}"))
    }

    #[test]
    fn documented_examples_parse() {
        assert_eq!(parse("j"), KeyChord::char('j'));
        assert_eq!(parse("L"), KeyChord::char('L'));
        assert_eq!(parse("space"), KeyChord::plain(Key::Space));
        assert_eq!(parse("ctrl-l"), KeyChord::ctrl('l'));
        assert_eq!(parse("ctrl-r"), KeyChord::ctrl('r'));
        assert_eq!(parse("shift-tab"), KeyChord::plain(Key::BackTab));
        assert_eq!(parse("backtab"), parse("shift-tab"));
        assert_eq!(parse("-"), KeyChord::char('-'));
        assert_eq!(parse("ctrl--"), KeyChord::ctrl('-'));
        assert_eq!(parse("f12"), KeyChord::plain(Key::F(12)));
        assert_eq!(parse("Enter"), KeyChord::plain(Key::Enter));
        assert_eq!(parse("alt-ctrl-x"), parse("ctrl-alt-x"));
    }

    #[test]
    fn normalization() {
        let shift = Modifiers {
            shift: true,
            ..Modifiers::default()
        };
        assert_eq!(KeyChord::new(Key::Char('L'), shift), KeyChord::char('L'));
        assert_eq!(
            KeyChord::new(Key::Char(' '), shift),
            KeyChord::plain(Key::Space)
        );
        assert_eq!(
            KeyChord::new(Key::Tab, shift),
            KeyChord::plain(Key::BackTab)
        );
        assert_eq!(KeyChord::ctrl('L'), KeyChord::ctrl('l'));
        let c = KeyChord::new(Key::Left, shift);
        assert!(c.mods().shift, "shift stays on named keys");
        assert_eq!(c.to_string(), "shift-left");
    }

    #[test]
    fn display_and_parse_round_trip() {
        let mut keys: Vec<Key> = (0x21u8..0x7f).map(|b| Key::Char(char::from(b))).collect();
        keys.push(Key::Char('é'));
        keys.extend(NAMED.iter().map(|(_, k)| *k));
        keys.extend((1..=12).map(Key::F));
        for key in keys {
            for bits in 0..8u8 {
                let mods = Modifiers {
                    ctrl: bits & 1 != 0,
                    alt: bits & 2 != 0,
                    shift: bits & 4 != 0,
                };
                let chord = KeyChord::new(key, mods);
                let text = chord.to_string();
                assert_eq!(text.parse::<KeyChord>(), Ok(chord), "{text}");
            }
        }
    }

    #[test]
    fn bad_chords_are_errors() {
        for bad in [
            "",
            "ctrl-",
            "shift-a",
            "f13",
            "f0",
            "nope",
            "ctrl-nope",
            "ctrl-ctrl-",
        ] {
            assert!(bad.parse::<KeyChord>().is_err(), "{bad:?}");
        }
        assert!(
            "ctrl-"
                .parse::<KeyChord>()
                .unwrap_err()
                .to_string()
                .contains("ctrl-")
        );
    }
}
