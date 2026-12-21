//! Native input to [`KeyChord`] translation. The keymap (app-core) maps the
//! chord to an action.

use app_core::{Key, KeyChord, Modifiers};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

/// The chord of a key press or repeat; releases and other events give `None`.
pub fn map_event(event: &Event) -> Option<KeyChord> {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => map_key(*key),
        _ => None,
    }
}

fn map_key(key: KeyEvent) -> Option<KeyChord> {
    let code = match key.code {
        KeyCode::Char(c) => Key::Char(c),
        KeyCode::Enter => Key::Enter,
        KeyCode::Esc => Key::Esc,
        KeyCode::Tab => Key::Tab,
        KeyCode::BackTab => Key::BackTab,
        KeyCode::Backspace => Key::Backspace,
        KeyCode::Left => Key::Left,
        KeyCode::Right => Key::Right,
        KeyCode::Up => Key::Up,
        KeyCode::Down => Key::Down,
        KeyCode::Home => Key::Home,
        KeyCode::End => Key::End,
        KeyCode::PageUp => Key::PageUp,
        KeyCode::PageDown => Key::PageDown,
        KeyCode::F(n) if (1..=12).contains(&n) => Key::F(n),
        _ => return None,
    };
    let mods = Modifiers {
        ctrl: key.modifiers.contains(KeyModifiers::CONTROL),
        alt: key.modifiers.contains(KeyModifiers::ALT),
        shift: key.modifiers.contains(KeyModifiers::SHIFT),
    };
    Some(KeyChord::new(code, mods))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, modifiers))
    }

    fn chord(code: KeyCode, modifiers: KeyModifiers) -> Option<String> {
        map_event(&key(code, modifiers)).map(|c| c.to_string())
    }

    #[test]
    fn keys_become_chords() {
        assert_eq!(
            chord(KeyCode::Char('q'), KeyModifiers::NONE).as_deref(),
            Some("q")
        );
        assert_eq!(
            chord(KeyCode::Char('c'), KeyModifiers::CONTROL).as_deref(),
            Some("ctrl-c")
        );
        assert_eq!(
            chord(KeyCode::Char('L'), KeyModifiers::SHIFT).as_deref(),
            Some("L")
        );
        assert_eq!(
            chord(KeyCode::Char(' '), KeyModifiers::NONE).as_deref(),
            Some("space")
        );
        assert_eq!(
            chord(KeyCode::BackTab, KeyModifiers::SHIFT).as_deref(),
            Some("shift-tab")
        );
        assert_eq!(
            chord(KeyCode::Tab, KeyModifiers::SHIFT).as_deref(),
            Some("shift-tab")
        );
        assert_eq!(
            chord(KeyCode::Enter, KeyModifiers::NONE).as_deref(),
            Some("enter")
        );
        assert_eq!(
            chord(KeyCode::F(5), KeyModifiers::ALT).as_deref(),
            Some("alt-f5")
        );
        assert_eq!(chord(KeyCode::F(13), KeyModifiers::NONE), None);
        assert_eq!(chord(KeyCode::Null, KeyModifiers::NONE), None);
    }

    #[test]
    fn every_named_key_maps_to_its_own_chord() {
        for (code, name) in [
            (KeyCode::Home, "home"),
            (KeyCode::End, "end"),
            (KeyCode::PageUp, "pageup"),
            (KeyCode::PageDown, "pagedown"),
            (KeyCode::Left, "left"),
            (KeyCode::Right, "right"),
            (KeyCode::Up, "up"),
            (KeyCode::Down, "down"),
            (KeyCode::Backspace, "backspace"),
            (KeyCode::Esc, "esc"),
            (KeyCode::Tab, "tab"),
            (KeyCode::Enter, "enter"),
            (KeyCode::F(1), "f1"),
            (KeyCode::F(12), "f12"),
        ] {
            assert_eq!(
                chord(code, KeyModifiers::NONE).as_deref(),
                Some(name),
                "{code:?}"
            );
        }
        assert_eq!(chord(KeyCode::F(0), KeyModifiers::NONE), None);
    }

    #[test]
    fn shift_arrows_map_to_chords() {
        for (code, name) in [
            (KeyCode::Left, "shift-left"),
            (KeyCode::Right, "shift-right"),
            (KeyCode::Up, "shift-up"),
            (KeyCode::Down, "shift-down"),
        ] {
            let chord = chord(code, KeyModifiers::SHIFT);
            assert_eq!(chord.as_deref(), Some(name));
            assert_eq!(
                name.parse::<KeyChord>()
                    .ok()
                    .map(|c| c.to_string())
                    .as_deref(),
                chord.as_deref(),
                "the keymap spelling matches"
            );
        }
        assert_eq!(
            chord(KeyCode::Left, KeyModifiers::NONE).as_deref(),
            Some("left"),
            "plain arrows are unchanged"
        );
    }

    #[test]
    fn key_release_is_ignored() {
        let mut release = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE);
        release.kind = KeyEventKind::Release;
        assert_eq!(map_event(&Event::Key(release)), None);
    }

    #[test]
    fn repeat_counts_as_a_press() {
        let mut repeat = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE);
        repeat.kind = KeyEventKind::Repeat;
        assert!(map_event(&Event::Key(repeat)).is_some());
    }
}
