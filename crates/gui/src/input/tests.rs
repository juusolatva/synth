//! Every event is fed as eframe sends it: the key, then its text.

use eframe::egui::{MouseWheelSource, TouchPhase, pos2, vec2};

use super::*;

const NONE: egui::Modifiers = egui::Modifiers::NONE;
const CTRL: egui::Modifiers = egui::Modifiers::CTRL;
const ALT: egui::Modifiers = egui::Modifiers::ALT;
const SHIFT: egui::Modifiers = egui::Modifiers::SHIFT;

fn grid() -> Grid {
    Grid::new(vec2(800.0, 540.0), vec2(8.0, 18.0))
}

fn key(key: egui::Key, pressed: bool, modifiers: egui::Modifiers) -> Event {
    Event::Key {
        key,
        physical_key: Some(key),
        pressed,
        repeat: false,
        modifiers,
    }
}

fn text(text: &str) -> Event {
    Event::Text(text.to_owned())
}

/// `chord` or `chord:phase` of every key the events give.
fn keys(translator: &mut Translator, events: &[Event]) -> Vec<String> {
    let inputs = events.iter().flat_map(|e| translator.translate(e, &grid()));
    inputs
        .map(|input| match input {
            Input::Key(k) => match k.phase {
                KeyPhase::Press => k.chord.to_string(),
                phase => format!("{}:{phase:?}", k.chord),
            },
            other => format!("{other:?}"),
        })
        .collect()
}

fn fresh(events: &[Event]) -> Vec<String> {
    keys(&mut Translator::default(), events)
}

#[test]
fn a_printable_key_is_its_character_until_it_is_released() {
    let events = [
        key(egui::Key::Semicolon, true, SHIFT),
        text(":"),
        key(egui::Key::Semicolon, true, NONE),
        text(";"),
        key(egui::Key::Semicolon, false, NONE),
    ];
    assert_eq!(fresh(&events), [":", ";:Repeat", "::Release"]);
}

#[test]
fn the_character_comes_from_the_layout_not_from_the_key() {
    let events = [key(egui::Key::OpenBracket, true, NONE), text("å")];
    assert_eq!(fresh(&events), ["å"]);
}

#[test]
fn named_keys_need_no_text() {
    use egui::Key as K;
    for (native, name) in [
        (K::Enter, "enter"),
        (K::Escape, "esc"),
        (K::Tab, "tab"),
        (K::Backspace, "backspace"),
        (K::Delete, "delete"),
        (K::ArrowLeft, "left"),
        (K::ArrowRight, "right"),
        (K::ArrowUp, "up"),
        (K::ArrowDown, "down"),
        (K::Home, "home"),
        (K::End, "end"),
        (K::PageUp, "pageup"),
        (K::PageDown, "pagedown"),
        (K::F1, "f1"),
        (K::F12, "f12"),
    ] {
        assert_eq!(fresh(&[key(native, true, NONE)]), [name]);
    }
    assert_eq!(fresh(&[key(K::F13, true, NONE)]), [""; 0]);
    assert_eq!(fresh(&[key(K::Tab, true, SHIFT)]), ["shift-tab"]);
    assert_eq!(fresh(&[key(K::ArrowUp, true, SHIFT)]), ["shift-up"]);
}

#[test]
fn a_space_counts_once() {
    let events = [
        key(egui::Key::Space, true, NONE),
        text(" "),
        key(egui::Key::Space, false, NONE),
    ];
    assert_eq!(fresh(&events), ["space", "space:Release"]);
}

#[test]
fn ctrl_and_alt_chords_come_with_and_without_text() {
    assert_eq!(fresh(&[key(egui::Key::C, true, CTRL)]), ["ctrl-c"]);
    assert_eq!(fresh(&[key(egui::Key::H, true, ALT)]), ["alt-h"]);
    let with_text = [key(egui::Key::H, true, ALT), text("h")];
    assert_eq!(fresh(&with_text), ["alt-h"]);
    let next = [
        key(egui::Key::H, true, ALT),
        key(egui::Key::J, true, NONE),
        text("j"),
    ];
    assert_eq!(fresh(&next), ["alt-h", "j"]);
}

#[test]
fn composed_text_is_pressed_and_released() {
    assert_eq!(fresh(&[text("ñ")]), ["ñ", "ñ:Release"]);
    assert_eq!(fresh(&[text("ab")]).len(), 4);
}

#[test]
fn punctuation_keeps_its_ctrl_and_alt() {
    let alt = [key(egui::Key::Period, true, ALT), text(".")];
    assert_eq!(fresh(&alt), ["alt-."]);
    assert_eq!(fresh(&[key(egui::Key::Minus, true, CTRL)]), ["ctrl--"]);
    let shifted = [key(egui::Key::Period, true, ALT | SHIFT), text(">")];
    assert_eq!(fresh(&shifted).len(), 1, "no plain > beside the chord");
}

#[test]
fn a_lost_focus_forgets_the_keys() {
    let mut translator = Translator::default();
    let down = [key(egui::Key::J, true, NONE), text("j")];
    assert_eq!(keys(&mut translator, &down), ["j"]);
    let lost = keys(&mut translator, &[Event::WindowFocused(false)]);
    assert_eq!(lost, ["FocusLost"]);
    let up = [key(egui::Key::J, false, NONE)];
    assert_eq!(keys(&mut translator, &up), [""; 0], "already released");
    assert_eq!(keys(&mut translator, &down), ["j"], "a press, not a repeat");
}

#[test]
fn a_lost_focus_ends_a_drag_where_it_was() {
    let mut translator = Translator::default();
    let mut give = |event| translator.translate(&event, &grid());
    give(button(mid(5, 5), PointerButton::Primary, true));
    give(Event::PointerMoved(mid(9, 5)));
    let up = Pointer {
        kind: PointerKind::Up(Button::Left),
        col: 9,
        row: 5,
        mods: Modifiers::default(),
        within: Some(app_core::Within { x: 128, y: 128 }),
    };
    let lost = give(Event::WindowFocused(false));
    assert_eq!(lost, [Input::Pointer(up), Input::FocusLost]);
    assert_eq!(give(Event::PointerMoved(mid(20, 5))), []);
}

/// The middle of a cell.
fn mid(col: u16, row: u16) -> Pos2 {
    grid().at(f32::from(col) + 0.5, f32::from(row) + 0.5)
}

fn button(at: Pos2, button: PointerButton, pressed: bool) -> Event {
    Event::PointerButton {
        pos: at,
        button,
        pressed,
        modifiers: NONE,
    }
}

fn wheel(unit: MouseWheelUnit, delta: Vec2, modifiers: egui::Modifiers) -> Event {
    Event::MouseWheel {
        unit,
        delta,
        phase: TouchPhase::Move,
        source: MouseWheelSource::Unknown,
        modifiers,
    }
}

/// The kind and the cell of every pointer the events give.
fn pointers(events: &[Event]) -> Vec<(PointerKind, u16, u16)> {
    let mut translator = Translator::default();
    let inputs = events.iter().flat_map(|e| translator.translate(e, &grid()));
    inputs
        .filter_map(|input| match input {
            Input::Pointer(p) => Some((p.kind, p.col, p.row)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_drag_steps_by_places() {
    let left = PointerButton::Primary;
    let events = [
        Event::PointerMoved(mid(1, 1)),
        button(mid(20, 6), left, true),
        Event::PointerMoved(mid(20, 6) + vec2(2.0, 0.0)),
        Event::PointerMoved(mid(22, 6)),
        Event::PointerMoved(pos2(-50.0, 100.0)),
        button(pos2(-50.0, 100.0), left, false),
        Event::PointerMoved(mid(30, 6)),
    ];
    assert_eq!(
        pointers(&events),
        [
            (PointerKind::Down(Button::Left), 20, 6),
            // Two points on, in the same cell.
            (PointerKind::Drag(Button::Left), 20, 6),
            (PointerKind::Drag(Button::Left), 22, 6),
            (PointerKind::Drag(Button::Left), 0, 5),
            (PointerKind::Up(Button::Left), 0, 5),
        ]
    );
}

#[test]
fn the_right_button_clicks_and_the_middle_one_does_not() {
    let right = button(mid(3, 4), PointerButton::Secondary, true);
    assert_eq!(
        pointers(&[right]),
        [(PointerKind::Down(Button::Right), 3, 4)]
    );
    let middle = button(mid(3, 4), PointerButton::Middle, true);
    assert_eq!(pointers(&[middle]), []);
}

#[test]
fn a_wheel_turns_by_notches_and_smooth_scrolling_adds_up() {
    let here = Event::PointerMoved(mid(9, 9));
    let kinds = |event: Event| -> Vec<PointerKind> {
        let all = pointers(&[here.clone(), event.clone(), event]);
        assert!(all.iter().all(|(_, col, row)| (*col, *row) == (9, 9)));
        all.into_iter().map(|(kind, ..)| kind).collect()
    };
    let line = MouseWheelUnit::Line;
    let up = PointerKind::Wheel(Wheel::Up);
    assert_eq!(kinds(wheel(line, vec2(0.0, 1.0), NONE)), [up, up]);
    let down = PointerKind::Wheel(Wheel::Down);
    assert_eq!(kinds(wheel(line, vec2(0.0, -1.0), NONE)), [down, down]);
    let left = PointerKind::Wheel(Wheel::Left);
    assert_eq!(kinds(wheel(line, vec2(1.0, 0.0), NONE)), [left, left]);
    let half = vec2(0.0, NOTCH_POINTS / 2.0);
    assert_eq!(kinds(wheel(MouseWheelUnit::Point, half, NONE)), [up]);
}

#[test]
fn the_wheel_keeps_its_modifiers() {
    let mut translator = Translator::default();
    let event = wheel(MouseWheelUnit::Line, vec2(0.0, 1.0), CTRL);
    let inputs = translator.translate(&event, &grid());
    let [Input::Pointer(pointer)] = inputs[..] else {
        panic!("{inputs:?}");
    };
    assert!(pointer.mods.ctrl && !pointer.mods.alt);
}
