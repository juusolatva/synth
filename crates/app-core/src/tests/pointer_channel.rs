//! Pointer gestures of the Channel page, its effect editor, the page names
//! and the pad arrows (M13b). Every click is compared with what the keys do.

use project::ids::{MAX_CHANNEL_INSERTS, PatchId};
use project::model::{EffectKind, StripModel};

use super::hit::{SIZES, body_of};
use super::pointer_arr::{down, drag, up};
use super::pointer_instrument::set_inst_body;
use super::{press, status};
use crate::{
    App, ChannelRow, InstGeom, InstPage, LAST_BAR_CELL, Pointer, PointerKind, RowPart, Target,
    Wheel, default_song, hit_inst,
};

/// The bar's last cell.
const LAST: u8 = LAST_BAR_CELL;

pub(super) fn keys(app: &mut App, chords: &str) {
    for chord in chords.split_whitespace() {
        press(app, chord);
    }
}

/// A recording app at 100x30 on the Channel page of the Snare, still bare.
pub(super) fn bare_snare() -> App {
    let mut app = App::recording(default_song());
    set_inst_body(&mut app, body_of(SIZES[0].0, SIZES[0].1));
    keys(&mut app, "3 p");
    keys(&mut app, &"j ".repeat(40));
    keys(&mut app, "enter J J J J K f");
    app.history.clear();
    app
}

/// The Snare with a compressor and a send to a reverb return, on its level.
pub(super) fn snare() -> App {
    let mut app = bare_snare();
    keys(&mut app, "i j j enter R S enter");
    keys(&mut app, "k k k k k k k k");
    app.history.clear();
    app
}

/// The same with the compressor's editor open.
pub(super) fn editing() -> App {
    let mut app = snare();
    keys(&mut app, "j j j j e");
    app
}

fn patch(app: &App) -> PatchId {
    app.edited_patch_spec().expect("a patch").id
}

fn channel(app: &App) -> StripModel {
    let entry = app.project.channels.get(&patch(app));
    entry.cloned().unwrap_or_default()
}

fn selected(app: &App) -> ChannelRow {
    app.channel_row(patch(app))
}

fn editor_row(app: &App) -> Option<usize> {
    app.ui.instrument.channel.editor.map(|e| e.row)
}

/// The first cell, in reading order, that is over `target`.
pub(super) fn cell_at(app: &App, target: Target) -> (u16, u16) {
    let body = app.ui.viewport.body;
    let geom = InstGeom::new(body);
    let view = app.view().instrument.unwrap();
    (body.y..body.y + body.h)
        .flat_map(|row| (body.x..body.x + body.w).map(move |col| (col, row)))
        .find(|&cell| hit_inst(&geom, &view, cell) == Some(target))
        .unwrap_or_else(|| panic!("no cell is over {target:?}"))
}

pub(super) fn part(row: ChannelRow, part: RowPart) -> Target {
    Target::ChannelRow { row, part }
}

fn click_cell(app: &mut App, at: (u16, u16)) {
    down(app, at);
    up(app, at);
}

pub(super) fn click(app: &mut App, target: Target) {
    let at = cell_at(app, target);
    click_cell(app, at);
}

/// Clicks `target` on one `setup` app and presses `chords` on another: both
/// end with the same song, undo steps and labels, selection and editor.
fn assert_click_is(setup: fn() -> App, target: Target, chords: &str) {
    let (mut mouse, mut keyed) = (setup(), setup());
    click(&mut mouse, target);
    keys(&mut keyed, chords);
    assert_eq!(mouse.project, keyed.project, "{target:?}");
    assert_eq!(mouse.history.undo_len(), keyed.history.undo_len());
    assert_eq!(mouse.history.undo_label(), keyed.history.undo_label());
    assert_eq!(selected(&mouse), selected(&keyed), "{target:?}");
    assert_eq!(editor_row(&mouse), editor_row(&keyed), "{target:?}");
    assert_eq!(status(&mouse), status(&keyed), "{target:?}");
}

#[test]
fn a_click_on_a_row_selects_it() {
    for (row, chords) in [
        (ChannelRow::Pan, "j"),
        (ChannelRow::Mute, "j j"),
        (ChannelRow::Choke, "j j j"),
        (ChannelRow::Insert(0), "j j j j"),
        (ChannelRow::Send(0), "j j j j j j"),
    ] {
        assert_click_is(snare, part(row, RowPart::Body), chords);
    }
}

#[test]
fn the_marks_of_a_row_do_what_their_keys_do() {
    let insert = |p| part(ChannelRow::Insert(0), p);
    let send = |p| part(ChannelRow::Send(0), p);
    assert_click_is(snare, insert(RowPart::Bypass), "j j j j b");
    assert_click_is(snare, insert(RowPart::Remove), "j j j j x");
    assert_click_is(snare, send(RowPart::Tap), "j j j j j j p");
    assert_click_is(snare, send(RowPart::Remove), "j j j j j j x");
}

#[test]
fn a_second_click_on_an_effect_or_mute_opens_or_toggles() {
    let mut app = snare();
    let mute = part(ChannelRow::Mute, RowPart::Body);
    click(&mut app, mute);
    assert!(!channel(&app).mute, "the first click only selects");
    click(&mut app, mute);
    assert!(channel(&app).mute);
    let effect = part(ChannelRow::Insert(0), RowPart::Body);
    click(&mut app, effect);
    assert_eq!(editor_row(&app), None);
    click(&mut app, effect);
    assert_eq!(editor_row(&app), Some(0));
    // A selected level row does nothing more on a second click.
    let mut app = snare();
    click(&mut app, part(ChannelRow::Level, RowPart::Body));
    assert!(app.ui.entry.is_none());
}

#[test]
fn an_add_row_opens_its_picker_or_makes_the_first_return() {
    for (row, chords) in [(ChannelRow::AddInsert, "i"), (ChannelRow::AddSend, "S")] {
        let mut app = bare_snare();
        keys(&mut app, "R");
        click(&mut app, part(row, RowPart::Body));
        let mut keyed = bare_snare();
        keys(&mut keyed, "R");
        keys(&mut keyed, chords);
        assert!(app.ui.picker.is_some(), "{row:?}");
        assert_eq!(
            app.view().picker,
            keyed.view().picker,
            "{row:?}: the same picker"
        );
    }
    assert_click_is(
        bare_snare,
        part(ChannelRow::AddSend, RowPart::Body),
        "j j j j j R",
    );
}

#[test]
fn the_page_names_switch_pages() {
    use InstPage::{Channel, Mod, Sound};
    let mut app = snare();
    // The shown page stays; each other name goes to its page.
    for page in [
        Channel, Channel, Sound, Sound, Mod, Mod, Channel, Mod, Sound, Channel,
    ] {
        click(&mut app, Target::PageName { page });
        assert_eq!(app.ui.instrument.page, page);
    }
}

#[test]
fn the_header_arrows_step_the_pad_on_both_pages() {
    let arrow = |next| Target::PadArrow { next };
    assert_click_is(snare, arrow(false), "J");
    assert_click_is(snare, arrow(true), "K");
    let mut app = snare();
    keys(&mut app, "f");
    let pad = app.ui.roll.cursor_pitch;
    click(&mut app, arrow(true));
    assert!(app.ui.roll.cursor_pitch > pad);
    click(&mut app, arrow(false));
    assert_eq!(app.ui.roll.cursor_pitch, pad);
}

#[test]
fn a_synth_has_no_arrows_but_has_page_names() {
    let mut app = App::recording(default_song());
    set_inst_body(&mut app, body_of(SIZES[0].0, SIZES[0].1));
    keys(&mut app, "3");
    let geom = InstGeom::new(app.ui.viewport.body);
    let arrow = geom.pad_arrow(false);
    let view = app.view().instrument.unwrap();
    assert_eq!(hit_inst(&geom, &view, (arrow.x, arrow.y)), None);
    click(
        &mut app,
        Target::PageName {
            page: InstPage::Channel,
        },
    );
    click(&mut app, part(ChannelRow::AddInsert, RowPart::Body));
    assert!(app.ui.picker.is_some());
}

#[test]
fn the_editor_takes_clicks_and_the_list_under_it_does_not() {
    let row = Target::EditorRow { index: 2 };
    assert_click_is(editing, row, "j j");
    assert_click_is(editing, Target::EditorState, "b");
    let mut app = editing();
    let before = app.project.clone();
    for target in [
        part(ChannelRow::Insert(0), RowPart::Remove),
        part(ChannelRow::Mute, RowPart::Body),
        part(ChannelRow::Level, RowPart::Bar(0)),
    ] {
        click(&mut app, target);
    }
    assert_eq!(app.project, before);
    assert_eq!(editor_row(&app), Some(0));
    click(&mut app, Target::EditorClose);
    assert_eq!(editor_row(&app), None);
    assert_eq!(app.ui.instrument.page, InstPage::Channel);
}

#[test]
fn leaving_by_mouse_closes_the_editor() {
    for target in [
        Target::PageName {
            page: InstPage::Sound,
        },
        Target::PageName {
            page: InstPage::Mod,
        },
        Target::PadArrow { next: true },
    ] {
        let mut app = editing();
        click(&mut app, target);
        assert!(app.ui.instrument.channel.editor.is_none(), "{target:?}");
    }
}

/// Presses the first cell of `from`, drags to bar cell `to` and releases.
fn drag_along(app: &mut App, from: Target, to: u8) {
    let start = cell_at(app, from);
    let bar = start.0 - u16::from(cell_of(from));
    let end = (bar + u16::from(to), start.1);
    down(app, start);
    drag(app, end);
    up(app, end);
}

fn cell_of(target: Target) -> u8 {
    match target {
        Target::ChannelRow {
            part: RowPart::Bar(cell),
            ..
        }
        | Target::EditorBar { cell, .. } => cell,
        other => panic!("not a bar: {other:?}"),
    }
}

#[test]
fn a_level_pan_or_send_drag_is_one_undo_step() {
    let bar = |row, cell| part(row, RowPart::Bar(cell));
    let mut app = snare();
    drag_along(&mut app, bar(ChannelRow::Level, 3), 0);
    assert_eq!(channel(&app).fader_db, -60.0);
    assert_eq!(app.history.undo_len(), 1);
    assert_eq!(app.history.undo_label(), Some("Snare: Level"));
    drag_along(&mut app, bar(ChannelRow::Pan, 3), LAST);
    assert_eq!(channel(&app).pan, 1.0);
    assert_eq!(app.history.undo_len(), 2);
    drag_along(&mut app, bar(ChannelRow::Send(0), 3), LAST);
    assert_eq!(channel(&app).sends[0].level_db, 6.0);
    assert_eq!(app.history.undo_len(), 3);
    keys(&mut app, "u u u");
    assert_eq!(app.project, snare().project);
}

#[test]
fn a_press_on_the_stored_cell_and_a_drag_back_change_nothing() {
    let start = snare().project;
    // The cell each stored value lies in: 0 dB, centre and -12 dB.
    for (row, grab) in [
        (ChannelRow::Level, 6),
        (ChannelRow::Pan, 4),
        (ChannelRow::Send(0), 5),
    ] {
        let mut app = snare();
        let bar = part(row, RowPart::Bar(grab));
        click(&mut app, bar);
        assert_eq!(app.project, start, "{row:?}");
        let at = cell_at(&app, bar);
        let away = (at.0 - u16::from(grab), at.1);
        down(&mut app, at);
        drag(&mut app, away);
        assert_ne!(app.project, start, "{row:?}");
        drag(&mut app, at);
        up(&mut app, at);
        assert_eq!(app.project, start, "{row:?}");
        assert_eq!(app.history.undo_len(), 0, "{row:?}");
    }
}

#[test]
fn esc_during_a_drag_restores_the_value() {
    for (setup, target) in [
        (
            snare as fn() -> App,
            part(ChannelRow::Level, RowPart::Bar(0)),
        ),
        (snare, part(ChannelRow::Send(0), RowPart::Bar(0))),
        (editing, Target::EditorBar { index: 0, cell: 0 }),
    ] {
        let mut app = setup();
        let before = app.project.clone();
        let at = cell_at(&app, target);
        down(&mut app, at);
        drag(&mut app, (at.0 + 7, at.1));
        press(&mut app, "esc");
        assert_eq!(app.project, before, "{target:?}");
        assert_eq!(app.history.undo_len(), 0, "{target:?}");
    }
}

#[test]
fn an_editor_bar_sets_the_parameter_as_one_step() {
    let mut app = editing();
    let bar = |cell| Target::EditorBar { index: 0, cell };
    drag_along(&mut app, bar(0), LAST);
    assert_eq!(app.history.undo_len(), 1);
    let params = channel(&app).inserts[0].params.clone();
    assert_eq!(params.len(), 1, "{params:?}");
    drag_along(&mut app, bar(LAST), 0);
    assert_eq!(app.history.undo_len(), 2);
    assert_ne!(channel(&app).inserts[0].params, params);
    assert_eq!(channel(&app).inserts[0].kind, EffectKind::Compressor);
}

#[test]
fn an_editor_drag_back_to_an_unsaved_default_saves_nothing() {
    let mut app = editing();
    let view = app.view().instrument.unwrap().editor.unwrap();
    let grab = (view.rows[0].fill * f32::from(LAST)).round() as u8;
    let at = cell_at(
        &app,
        Target::EditorBar {
            index: 0,
            cell: grab,
        },
    );
    let other = if grab == 0 { LAST } else { 0 };
    let away = (at.0 - u16::from(grab) + u16::from(other), at.1);
    down(&mut app, at);
    drag(&mut app, away);
    assert!(!channel(&app).inserts[0].params.is_empty());
    drag(&mut app, at);
    up(&mut app, at);
    assert!(channel(&app).inserts[0].params.is_empty());
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn clicks_on_plots_blank_rows_and_headers_do_nothing() {
    let mut app = snare();
    let geom = InstGeom::new(app.ui.viewport.body);
    let (inner, plots) = (geom.inner(), geom.plots());
    let before = app.project.clone();
    for at in [
        // The LEVEL header, a row below the list and the plots.
        (inner.x + 3, inner.y),
        (inner.x + 3, inner.y + inner.h - 1),
        (plots.x + 5, plots.y + 5),
        (geom.list().x, inner.y + 2),
        (geom.header().x + 20, geom.header().y),
    ] {
        click_cell(&mut app, at);
        assert_eq!(selected(&app), ChannelRow::Level, "{at:?}");
        assert!(app.ui.picker.is_none() && app.ui.drag.is_none(), "{at:?}");
    }
    assert_eq!(app.project, before);
}

#[test]
fn the_wheel_moves_nothing_on_the_channel_page_or_editor() {
    for setup in [snare as fn() -> App, editing] {
        let mut app = setup();
        let before = app.view().instrument.unwrap();
        let geom = InstGeom::new(app.ui.viewport.body);
        for at in [geom.inner(), geom.plots().inner()] {
            app.dispatch_pointer(Pointer {
                kind: PointerKind::Wheel(Wheel::Down),
                col: at.x + 2,
                row: at.y + 4,
                mods: Default::default(),
                within: None,
            });
        }
        assert_eq!(app.view().instrument.unwrap(), before);
    }
}

/// The wheel has nothing to scroll: the longest Channel list and the longest
/// editor fit the smallest terminal the pointer works on.
#[test]
fn the_longest_list_and_editor_fit_the_smallest_terminal() {
    let mut app = bare_snare();
    keys(&mut app, &"i enter ".repeat(MAX_CHANNEL_INSERTS));
    keys(&mut app, &"R ".repeat(8));
    keys(&mut app, &"S enter ".repeat(8));
    let view = app.view().instrument.unwrap();
    let list = view.channel.expect("the Channel page");
    assert_eq!(channel(&app).sends.len(), 8);
    assert!(list.rows.len() <= usize::from(app.ui.viewport.inst_rows));
    let geom = InstGeom::new(app.ui.viewport.body);
    let most = crate::mixer_inserts::INSERT_KINDS
        .iter()
        .map(|&k| engine::effects::param_descs(k).len())
        .max();
    let room = usize::from(geom.plots().inner().h) - 3;
    assert!(most.is_some_and(|n| n <= room), "{most:?} in {room}");
}
