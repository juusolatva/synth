//! The mouse on an open picker: it does what the picker's keys do, and a
//! double click does nothing to what the first press opened or uncovered.

use super::pointer_channel::{bare_snare, keys, part};
use crate::{
    App, Button, CellRect, ChannelRow, Modifiers, Pointer, PointerKind, RowPart, Viewport, Wheel,
};

const LEFT: PointerKind = PointerKind::Down(Button::Left);
const AREA: CellRect = CellRect::new(0, 0, 100, 30);
const NO_MODS: Modifiers = Modifiers {
    ctrl: false,
    alt: false,
    shift: false,
};

/// Reports the whole terminal, which the other pointer tests leave out.
fn with_area(mut app: App) -> App {
    app.set_viewport(Viewport {
        area: AREA,
        ..app.ui.viewport
    });
    app
}

/// The Channel page of the Snare pad with its effect list open.
pub(super) fn effect_list() -> App {
    let mut app = with_area(bare_snare());
    keys(&mut app, "i");
    assert!(app.ui.picker.is_some());
    app
}

/// An event in the middle of the list, `row` rows below its first item.
pub(super) fn at_row(app: &mut App, kind: PointerKind, row: i16) {
    let items = i16::try_from(app.ui.picker.as_ref().expect("open").items.len()).unwrap();
    let first = (30 - (items + 2)) / 2 + 1;
    send(app, kind, (50, u16::try_from(first + row).unwrap()));
}

fn send(app: &mut App, kind: PointerKind, (col, row): (u16, u16)) {
    app.dispatch_pointer(Pointer {
        kind,
        col,
        row,
        mods: NO_MODS,
        within: None,
    });
}

fn selected(app: &App) -> Option<usize> {
    app.ui.picker.as_ref().map(|p| p.selected)
}

#[test]
fn a_click_on_an_item_chooses_it_as_the_keys_do() {
    for (row, chords) in [(0, "enter"), (2, "j j enter"), (4, "j j j j enter")] {
        let (mut mouse, mut keyed) = (effect_list(), effect_list());
        at_row(&mut mouse, LEFT, row);
        keys(&mut keyed, chords);
        assert!(mouse.ui.picker.is_none());
        assert_eq!(mouse.project, keyed.project, "row {row}");
        assert_eq!(mouse.history.undo_label(), keyed.history.undo_label());
        assert_eq!(mouse.view().status, keyed.view().status);
    }
}

#[test]
fn a_click_outside_cancels_and_one_on_the_border_does_nothing() {
    let mut app = effect_list();
    let before = app.project.clone();
    at_row(&mut app, LEFT, -1);
    assert!(app.ui.picker.is_some(), "the title");
    send(&mut app, LEFT, (2, 2));
    assert!(app.ui.picker.is_none());
    assert_eq!(app.project, before);
}

#[test]
fn the_wheel_moves_the_selection_and_stops_at_the_ends() {
    let mut app = effect_list();
    let last = app.ui.picker.as_ref().unwrap().items.len() - 1;
    at_row(&mut app, PointerKind::Wheel(Wheel::Up), 0);
    assert_eq!(selected(&app), Some(0));
    at_row(&mut app, PointerKind::Wheel(Wheel::Down), 0);
    assert_eq!(selected(&app), Some(1));
    for _ in 0..last + 3 {
        at_row(&mut app, PointerKind::Wheel(Wheel::Down), 0);
    }
    assert_eq!(selected(&app), Some(last));
}

#[test]
fn other_pointer_input_leaves_the_list_as_it_is() {
    let mut app = effect_list();
    let before = app.view();
    for kind in [
        PointerKind::Down(Button::Right),
        PointerKind::Drag(Button::Left),
        PointerKind::Up(Button::Left),
        PointerKind::Wheel(Wheel::Right),
    ] {
        at_row(&mut app, kind, 2);
    }
    app.dispatch_pointer(Pointer {
        kind: PointerKind::Wheel(Wheel::Down),
        col: 50,
        row: 15,
        mods: Modifiers {
            ctrl: true,
            ..NO_MODS
        },
        within: None,
    });
    assert_eq!(app.view(), before);
    app.set_mouse(false);
    at_row(&mut app, LEFT, 2);
    assert!(app.ui.picker.is_some(), "the mouse is off");
}

/// Two left presses with their releases on the same cell, `gap_ms` apart.
fn press_twice(app: &mut App, at: (u16, u16), gap_ms: u64) {
    for ms in [1000, 1000 + gap_ms] {
        app.set_now_ms(ms);
        send(app, LEFT, at);
        send(app, PointerKind::Up(Button::Left), at);
    }
}

#[test]
fn a_double_click_on_an_add_row_only_opens_the_list() {
    let mut app = with_area(bare_snare());
    let add = super::pointer_channel::cell_at(&app, part(ChannelRow::AddInsert, RowPart::Body));
    let before = app.project.clone();
    press_twice(&mut app, add, 100);
    assert!(app.ui.picker.is_some());
    assert_eq!(app.project, before);
}

#[test]
fn a_double_click_on_an_item_does_not_reach_the_screen_behind() {
    let open = || {
        let mut app = with_area(super::pointer_roll::roll_app(Vec::new()));
        keys(&mut app, "p");
        app
    };
    let (mut once, mut twice, mut slow) = (open(), open(), open());
    send(&mut once, LEFT, (50, 15));
    assert!(once.ui.picker.is_none());
    press_twice(&mut twice, (50, 15), 100);
    assert_eq!(twice.project, once.project);
    assert_eq!(twice.ui.roll.cursor_tick, once.ui.roll.cursor_tick);
    // A later click there is one of its own.
    press_twice(&mut slow, (50, 15), 1000);
    assert_ne!(slow.ui.roll.cursor_tick, once.ui.roll.cursor_tick);
}
