//! The mouse on the Mod page: a click selects, a second one on a name opens
//! its picker, a bar drags, and each does what the keys do.

use project::ids::synth::ModField;

use super::pointer_arr::{down, drag, mouse, up};
use super::pointer_instrument::inst_app;
use super::press;
use crate::{App, InstGeom, InstPage, ModCell, PointerKind, Wheel};

/// The Mod page of the default song.
pub(super) fn mod_app() -> App {
    let mut app = inst_app();
    press(&mut app, "m");
    app
}

fn page(app: &App) -> InstGeom {
    InstGeom::new(app.ui.viewport.body)
}

/// The first absolute cell of a table cell.
pub(super) fn name_cell(app: &App, slot: u8, field: ModField) -> (u16, u16) {
    let cell = page(app).matrix().cell(ModCell { slot, field });
    (cell.x, cell.y)
}

/// Cell `at` of the bar of `slot`'s amount.
pub(super) fn bar_cell(app: &App, slot: u8, at: u16) -> (u16, u16) {
    let bar = page(app).matrix().bar(slot);
    (bar.x + at, bar.y)
}

pub(super) fn click(app: &mut App, at: (u16, u16)) {
    down(app, at);
    up(app, at);
    // Far enough apart that the next click is no double click.
    app.now_ms += 1_000;
}

fn cursor(app: &App) -> (u8, ModField) {
    let cell = app.ui.instrument.cell;
    (cell.slot, cell.field)
}

fn amount(app: &App, slot: usize) -> f32 {
    app.project.patches[0].mods.0[slot].amount
}

#[test]
fn a_click_selects_a_cell_and_a_second_one_on_a_name_opens_its_picker() {
    for (field, title) in [
        (ModField::From, "From"),
        (ModField::To, "To"),
        (ModField::Via, "Scaled by"),
    ] {
        let mut app = mod_app();
        let at = name_cell(&app, 2, field);
        click(&mut app, at);
        assert_eq!(cursor(&app), (2, field));
        assert!(app.view().picker.is_none(), "one click only selects");
        click(&mut app, at);
        assert_eq!(app.view().picker.expect("the picker").title, title);
        assert_eq!(app.history.undo_len(), 0);
    }
    // The amount has no list, and between the cells there is nothing.
    let mut app = mod_app();
    let value = name_cell(&app, 1, ModField::Amount);
    click(&mut app, value);
    click(&mut app, value);
    assert_eq!(cursor(&app), (1, ModField::Amount));
    assert!(app.view().picker.is_none() && app.view().instrument.unwrap().entry.is_none());
    click(&mut app, (value.0 - 1, value.1));
    assert_eq!(cursor(&app), (1, ModField::Amount));
    assert_eq!(amount(&app, 1), 0.0, "a click on the value sets nothing");
}

#[test]
fn a_double_click_opens_the_picker_and_a_click_on_a_name_chooses_it() {
    let mut app = mod_app();
    app.set_viewport(crate::Viewport {
        area: crate::CellRect::new(0, 0, 100, 30),
        ..app.ui.viewport
    });
    let at = name_cell(&app, 0, ModField::From);
    down(&mut app, at);
    up(&mut app, at);
    down(&mut app, at);
    up(&mut app, at);
    let picker = app.view().picker.expect("the picker");
    assert_eq!(picker.items[2], "LFO 2");
    assert_eq!(picker.selected, 0);
    let geom = crate::PickerGeom::new(app.ui.viewport.area, picker.items.len(), 0);
    let row = geom.rect.inner().y + 2;
    app.now_ms += 1_000;
    let at = (geom.rect.inner().x + 1, row);
    click(&mut app, at);
    assert!(app.view().picker.is_none());
    assert_eq!(app.history.undo_label(), Some("Mod 1 from LFO 2"));
}

#[test]
fn a_drag_on_the_bar_sets_the_amount_in_one_undo_step() {
    let mut app = mod_app();
    let before = app.project.clone();
    let from = bar_cell(&app, 3, 6);
    down(&mut app, from);
    assert_eq!(cursor(&app), (3, ModField::Amount));
    for at in [7, 2, 7] {
        let to = bar_cell(&app, 3, at);
        drag(&mut app, to);
        app.tick(0);
    }
    up(&mut app, from);
    assert_eq!(amount(&app, 3), 1.0, "the last cell is the maximum");
    assert_eq!(app.history.undo_len(), 1);
    press(&mut app, "u");
    assert_eq!(app.project, before);
    // Back on the cell of the stored value: nothing happened.
    let grab = bar_cell(&app, 3, 4);
    down(&mut app, grab);
    let to = bar_cell(&app, 3, 0);
    drag(&mut app, to);
    app.tick(0);
    assert_eq!(amount(&app, 3), -1.0);
    drag(&mut app, grab);
    up(&mut app, grab);
    assert_eq!(app.project, before);
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn the_wheel_moves_neither_the_table_nor_the_hidden_list() {
    let mut app = inst_app();
    press(&mut app, "j");
    let list = (app.ui.instrument.row, app.ui.instrument.first);
    press(&mut app, "m");
    let cell = app.ui.instrument.cell;
    let at = bar_cell(&app, 2, 1);
    for wheel in [Wheel::Down, Wheel::Down, Wheel::Up, Wheel::Right] {
        mouse(&mut app, PointerKind::Wheel(wheel), at);
    }
    assert_eq!((app.ui.instrument.row, app.ui.instrument.first), list);
    assert_eq!(app.ui.instrument.cell, cell);
    assert_eq!(app.ui.instrument.page, InstPage::Mod);
    assert_eq!(app.history.undo_len(), 0);
}
