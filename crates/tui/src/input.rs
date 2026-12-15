//! Native input to [`Action`] translation. M7 replaces this with the
//! data-driven keymap (PLAN.md 6.1, 6.5).

use app_core::{Action, Screen};
use ratatui::crossterm::event::{Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

pub fn map_event(event: &Event) -> Option<Action> {
    match event {
        Event::Key(key) if key.kind != KeyEventKind::Release => map_key(*key),
        _ => None,
    }
}

fn map_key(key: KeyEvent) -> Option<Action> {
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    Some(match key.code {
        KeyCode::Char('c') if ctrl => Action::Quit,
        _ if ctrl => return None,
        KeyCode::Char('q') => Action::Quit,
        KeyCode::Char('1') => Action::ShowScreen(Screen::Arrangement),
        KeyCode::Char('2') => Action::ShowScreen(Screen::Pattern),
        KeyCode::Char('3') => Action::ShowScreen(Screen::Instrument),
        KeyCode::Char('4') => Action::ShowScreen(Screen::Mixer),
        KeyCode::Tab => Action::NextScreen,
        KeyCode::BackTab => Action::PrevScreen,
        // M1 test-tone bindings; the data-driven keymap replaces these in M7.
        KeyCode::Char(' ') => Action::ToggleTone,
        KeyCode::Char('[') => Action::TransposeTone(-1),
        KeyCode::Char(']') => Action::TransposeTone(1),
        KeyCode::Char('{') => Action::TransposeTone(-12),
        KeyCode::Char('}') => Action::TransposeTone(12),
        KeyCode::Char('-') => Action::NudgeMasterFader(-1.0),
        KeyCode::Char('+' | '=') => Action::NudgeMasterFader(1.0),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, modifiers))
    }

    #[test]
    fn quit_keys() {
        assert_eq!(
            map_event(&key(KeyCode::Char('q'), KeyModifiers::NONE)),
            Some(Action::Quit)
        );
        assert_eq!(
            map_event(&key(KeyCode::Char('c'), KeyModifiers::CONTROL)),
            Some(Action::Quit)
        );
    }

    #[test]
    fn ctrl_does_not_leak_into_plain_keys() {
        assert_eq!(
            map_event(&key(KeyCode::Char('q'), KeyModifiers::CONTROL)),
            None
        );
        assert_eq!(
            map_event(&key(KeyCode::Char('1'), KeyModifiers::CONTROL)),
            None
        );
    }

    #[test]
    fn screens() {
        assert_eq!(
            map_event(&key(KeyCode::Char('4'), KeyModifiers::NONE)),
            Some(Action::ShowScreen(Screen::Mixer))
        );
        assert_eq!(
            map_event(&key(KeyCode::Tab, KeyModifiers::NONE)),
            Some(Action::NextScreen)
        );
        assert_eq!(
            map_event(&key(KeyCode::BackTab, KeyModifiers::SHIFT)),
            Some(Action::PrevScreen)
        );
    }

    #[test]
    fn tone_keys() {
        let plain = |c| map_event(&key(KeyCode::Char(c), KeyModifiers::NONE));
        assert_eq!(plain(' '), Some(Action::ToggleTone));
        assert_eq!(plain(']'), Some(Action::TransposeTone(1)));
        assert_eq!(plain('{'), Some(Action::TransposeTone(-12)));
        assert_eq!(plain('='), Some(Action::NudgeMasterFader(1.0)));
        assert_eq!(plain('-'), Some(Action::NudgeMasterFader(-1.0)));
    }

    #[test]
    fn key_release_is_ignored() {
        let mut release = KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE);
        release.kind = KeyEventKind::Release;
        assert_eq!(map_event(&Event::Key(release)), None);
    }
}
