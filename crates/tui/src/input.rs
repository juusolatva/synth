//! Native input to [`KeyInput`] translation. The keymap (app-core) maps the
//! chord to an action.

use app_core::{Button, Key, KeyChord, KeyInput, KeyPhase, Modifiers, Pointer, PointerKind, Wheel};
use ratatui::crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};

/// The chord and phase of a key event; other events give `None`. Repeats and
/// releases only arrive while the kitty keyboard flags are pushed.
pub fn map_event(event: &Event) -> Option<KeyInput> {
    let Event::Key(key) = event else {
        return None;
    };
    let phase = match key.kind {
        KeyEventKind::Press => KeyPhase::Press,
        KeyEventKind::Repeat => KeyPhase::Repeat,
        KeyEventKind::Release => KeyPhase::Release,
    };
    map_key(*key).map(|chord| KeyInput { chord, phase })
}

/// The pointer event of a mouse event. Middle-button and plain motion events
/// give `None`: the app has no gesture for them.
pub fn map_mouse(event: &MouseEvent) -> Option<Pointer> {
    let button = |b: MouseButton| match b {
        MouseButton::Left => Some(Button::Left),
        MouseButton::Right => Some(Button::Right),
        MouseButton::Middle => None,
    };
    let kind = match event.kind {
        MouseEventKind::Down(b) => PointerKind::Down(button(b)?),
        MouseEventKind::Up(b) => PointerKind::Up(button(b)?),
        MouseEventKind::Drag(b) => PointerKind::Drag(button(b)?),
        MouseEventKind::ScrollUp => PointerKind::Wheel(Wheel::Up),
        MouseEventKind::ScrollDown => PointerKind::Wheel(Wheel::Down),
        MouseEventKind::ScrollLeft => PointerKind::Wheel(Wheel::Left),
        MouseEventKind::ScrollRight => PointerKind::Wheel(Wheel::Right),
        _ => return None,
    };
    Some(Pointer {
        kind,
        col: event.column,
        row: event.row,
        mods: modifiers(event.modifiers),
        within: None,
    })
}

fn modifiers(mods: KeyModifiers) -> Modifiers {
    Modifiers {
        ctrl: mods.contains(KeyModifiers::CONTROL),
        alt: mods.contains(KeyModifiers::ALT),
        shift: mods.contains(KeyModifiers::SHIFT),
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
        KeyCode::Delete => Key::Delete,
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
    Some(KeyChord::new(code, modifiers(key.modifiers)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(code: KeyCode, modifiers: KeyModifiers) -> Event {
        Event::Key(KeyEvent::new(code, modifiers))
    }

    fn chord(code: KeyCode, modifiers: KeyModifiers) -> Option<String> {
        map_event(&key(code, modifiers)).map(|input| input.chord.to_string())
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
            (KeyCode::Delete, "delete"),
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

    fn mouse(kind: MouseEventKind, mods: KeyModifiers) -> MouseEvent {
        MouseEvent {
            kind,
            column: 7,
            row: 3,
            modifiers: mods,
        }
    }

    #[test]
    fn mouse_events_become_pointers() {
        use MouseEventKind as K;
        let plain = KeyModifiers::NONE;
        let kinds = [
            (K::Down(MouseButton::Left), PointerKind::Down(Button::Left)),
            (K::Up(MouseButton::Left), PointerKind::Up(Button::Left)),
            (K::Drag(MouseButton::Left), PointerKind::Drag(Button::Left)),
            (
                K::Down(MouseButton::Right),
                PointerKind::Down(Button::Right),
            ),
            (K::Up(MouseButton::Right), PointerKind::Up(Button::Right)),
            (
                K::Drag(MouseButton::Right),
                PointerKind::Drag(Button::Right),
            ),
            (K::ScrollUp, PointerKind::Wheel(Wheel::Up)),
            (K::ScrollDown, PointerKind::Wheel(Wheel::Down)),
            (K::ScrollLeft, PointerKind::Wheel(Wheel::Left)),
            (K::ScrollRight, PointerKind::Wheel(Wheel::Right)),
        ];
        for (native, kind) in kinds {
            let p = map_mouse(&mouse(native, plain)).unwrap();
            assert_eq!((p.kind, p.col, p.row), (kind, 7, 3), "{native:?}");
            assert_eq!(p.mods, Modifiers::default());
        }
        // Motion without a button and the middle button are dropped.
        assert_eq!(map_mouse(&mouse(K::Moved, plain)), None);
        for native in [
            K::Down(MouseButton::Middle),
            K::Up(MouseButton::Middle),
            K::Drag(MouseButton::Middle),
        ] {
            assert_eq!(map_mouse(&mouse(native, plain)), None, "{native:?}");
        }
        let all = KeyModifiers::CONTROL | KeyModifiers::ALT | KeyModifiers::SHIFT;
        let mods = map_mouse(&mouse(K::ScrollUp, all)).unwrap().mods;
        assert_eq!(
            mods,
            Modifiers {
                ctrl: true,
                alt: true,
                shift: true
            }
        );
        let ctrl = map_mouse(&mouse(K::ScrollUp, KeyModifiers::CONTROL)).unwrap();
        assert_eq!((ctrl.mods.ctrl, ctrl.mods.alt), (true, false));
    }

    #[test]
    fn the_phase_of_a_key_event_is_kept() {
        for (kind, phase) in [
            (KeyEventKind::Press, KeyPhase::Press),
            (KeyEventKind::Repeat, KeyPhase::Repeat),
            (KeyEventKind::Release, KeyPhase::Release),
        ] {
            let mut event = KeyEvent::new(KeyCode::Char('j'), KeyModifiers::NONE);
            event.kind = kind;
            let input = map_event(&Event::Key(event));
            let chord = KeyChord::char('j');
            assert_eq!(input, Some(KeyInput { chord, phase }), "{kind:?}");
        }
        assert_eq!(map_event(&Event::FocusLost), None);
    }
}
