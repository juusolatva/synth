//! Instrument pointer gestures (M12b S7): row clicks, the value bar, the
//! wheel. The bar gestures are compared with what the keys and typed entry
//! reach, and the hit-test with the list's layout.

use project::ids::synth;
use project::patch_param::PatchParamId;

use super::hit::{SIZES, body_of};
use super::pointer_arr::{down, drag, mouse, up};
use super::{press, status, type_command};
use crate::{
    App, BAR_CELLS, Button, CellRect, InstGeom, Modifiers, Pointer, PointerKind, Target, Viewport,
    Wheel, default_song, hit_inst, scroll_offset,
};

/// The column of the bar's first cell inside a list row.
pub(super) const BAR_X: u16 = 32;
const LAST_CELL: u16 = BAR_CELLS as u16 - 1;

pub(super) fn set_inst_body(app: &mut App, body: CellRect) {
    app.set_viewport(Viewport {
        inst_rows: InstGeom::new(body).rows(),
        body,
        ..Viewport::default()
    });
}

/// The Instrument screen of the default song on a `size` terminal.
fn inst_app_sized(size: (u16, u16)) -> App {
    let mut app = App::recording(default_song());
    set_inst_body(&mut app, body_of(size.0, size.1));
    press(&mut app, "3");
    app.history.clear();
    app
}

pub(super) fn inst_app() -> App {
    inst_app_sized(SIZES[0])
}

/// The absolute cell at column `dx` of window row `dy` of the list.
pub(super) fn list_cell(app: &App, dy: u16, dx: u16) -> (u16, u16) {
    let inner = InstGeom::new(app.ui.viewport.body).inner();
    (inner.x + dx, inner.y + dy)
}

/// The window row of the list row whose label starts with `label`. The
/// list is scrolled (as the wheel would) when the row is not in the window.
fn window_row(app: &mut App, label: &str) -> u16 {
    let view = app.view().instrument.unwrap();
    let at = view
        .rows
        .iter()
        .position(|r| r.label.starts_with(label))
        .unwrap_or_else(|| panic!("no row {label}"));
    let rows = usize::from(app.ui.viewport.inst_rows);
    if !(view.first..view.first + rows).contains(&at) {
        app.ui.instrument.first = at
            .saturating_sub(rows / 2)
            .min(view.rows.len().saturating_sub(rows));
    }
    u16::try_from(at - app.ui.instrument.first).expect("the row is in the window")
}

/// The cell at column `dx` of the row `label`.
pub(super) fn row_at(app: &mut App, label: &str, dx: u16) -> (u16, u16) {
    let dy = window_row(app, label);
    list_cell(app, dy, dx)
}

/// The cell of bar cell `cell` on the row `label`.
pub(super) fn bar_at(app: &mut App, label: &str, cell: u16) -> (u16, u16) {
    row_at(app, label, BAR_X + cell)
}

pub(super) fn down_bar(app: &mut App, label: &str, cell: u16) {
    let at = bar_at(app, label, cell);
    down(app, at);
}

pub(super) fn drag_bar(app: &mut App, label: &str, cell: u16) {
    let at = bar_at(app, label, cell);
    drag(app, at);
}

pub(super) fn up_bar(app: &mut App, label: &str, cell: u16) {
    let at = bar_at(app, label, cell);
    up(app, at);
}

fn click_bar(app: &mut App, label: &str, cell: u16) {
    let at = bar_at(app, label, cell);
    click(app, at);
}

fn selected_label(app: &App) -> String {
    let v = app.view().instrument.unwrap();
    v.rows[v.selected].label.clone()
}

fn param(app: &App, id: u16) -> f32 {
    app.project.patches[0].get_param(PatchParamId(id)).unwrap()
}

fn click(app: &mut App, at: (u16, u16)) {
    down(app, at);
    up(app, at);
}

fn wheel(app: &mut App, wheel: Wheel) {
    let at = list_cell(app, 2, 2);
    app.dispatch_pointer(Pointer {
        kind: PointerKind::Wheel(wheel),
        col: at.0,
        row: at.1,
        mods: Modifiers::default(),
        within: None,
    });
}

#[test]
fn inst_row_click_selects_and_headers_are_inert() {
    let mut app = inst_app();
    let at = row_at(&mut app, "Cutoff", 3);
    click(&mut app, at);
    assert_eq!(selected_label(&app), "Cutoff");
    assert_eq!(app.history.undo_len(), 0, "selecting is not an edit");
    let header = row_at(&mut app, "FILTER", 3);
    let header_bar = row_at(&mut app, "FILTER", BAR_X + 3);
    for cell in [header, header_bar] {
        click(&mut app, cell);
        assert_eq!(selected_label(&app), "Cutoff", "a header is not selectable");
    }
    let first_osc = bar_at(&mut app, "Osc 1 Wave", 0);
    click(&mut app, (first_osc.0 - 10, first_osc.1));
    assert_eq!(selected_label(&app), "Osc 1 Wave");
    assert!(app.ui.drag.is_none());
}

#[test]
fn inst_click_does_not_scroll_list_and_keys_still_centre() {
    let mut app = inst_app();
    wheel(&mut app, Wheel::Down);
    wheel(&mut app, Wheel::Down);
    let first = app.ui.instrument.first;
    assert_eq!(first, 6);
    let at = list_cell(&app, 4, 3);
    click(&mut app, at);
    assert_eq!(app.ui.instrument.first, first, "a click leaves the list");
    click_bar(&mut app, "Osc 3 Level", 3);
    assert_eq!(app.ui.instrument.first, first);
    press(&mut app, "j");
    let v = app.view().instrument.unwrap();
    let rows = usize::from(app.ui.viewport.inst_rows);
    assert_eq!(v.first, scroll_offset(v.rows.len(), v.selected, rows));
}

#[test]
fn inst_bar_ends_give_min_and_max() {
    let mut app = inst_app();
    let d = project::patch_param::desc(PatchParamId(synth::FILTER_CUTOFF_HZ)).unwrap();
    down_bar(&mut app, "Cutoff", 0);
    assert_eq!(param(&app, synth::FILTER_CUTOFF_HZ), d.min);
    drag_bar(&mut app, "Cutoff", LAST_CELL);
    assert_eq!(param(&app, synth::FILTER_CUTOFF_HZ), d.max);
    let mut beyond = bar_at(&mut app, "Cutoff", LAST_CELL);
    beyond.0 += 5;
    drag(&mut app, beyond);
    assert_eq!(param(&app, synth::FILTER_CUTOFF_HZ), d.max, "clamped");
    let mut before = bar_at(&mut app, "Cutoff", 0);
    before.0 -= 12;
    drag(&mut app, before);
    assert_eq!(param(&app, synth::FILTER_CUTOFF_HZ), d.min, "clamped");
    up(&mut app, before);
    assert_eq!(app.history.undo_len(), 1);
}

#[test]
fn inst_bar_press_on_current_cell_makes_no_step() {
    let mut app = inst_app();
    let stored = param(&app, synth::FILTER_CUTOFF_HZ);
    let view = app.view().instrument.unwrap();
    let fill = view.rows.iter().find(|r| r.label == "Cutoff").unwrap().fill;
    let grab = (fill * f32::from(LAST_CELL)).round() as u16;
    click_bar(&mut app, "Cutoff", grab);
    assert_eq!(param(&app, synth::FILTER_CUTOFF_HZ), stored);
    assert_eq!(app.history.undo_len(), 0);
    assert_eq!(selected_label(&app), "Cutoff", "the press still selects");
    // Away and back: the stored value returns exactly, with no step left.
    let other = if grab == 0 { 3 } else { 0 };
    down_bar(&mut app, "Cutoff", grab);
    drag_bar(&mut app, "Cutoff", other);
    assert_ne!(param(&app, synth::FILTER_CUTOFF_HZ), stored);
    drag_bar(&mut app, "Cutoff", grab);
    assert_eq!(param(&app, synth::FILTER_CUTOFF_HZ), stored);
    up_bar(&mut app, "Cutoff", grab);
    assert_eq!(app.history.undo_len(), 0, "a net no-op leaves no step");
    assert!(!app.dirty);
}

#[test]
fn inst_bar_drag_one_step_with_pause() {
    let mut app = inst_app();
    let stored = param(&app, synth::FILTER_CUTOFF_HZ);
    down_bar(&mut app, "Cutoff", 1);
    for (n, cell) in [2, 4, 6].into_iter().enumerate() {
        app.set_now_ms(1_000 * (n as u64 + 1) + 600);
        drag_bar(&mut app, "Cutoff", cell);
        app.tick(16);
    }
    up_bar(&mut app, "Cutoff", 6);
    assert_eq!(app.history.undo_len(), 1);
    assert_ne!(param(&app, synth::FILTER_CUTOFF_HZ), stored);
    press(&mut app, "u");
    assert_eq!(param(&app, synth::FILTER_CUTOFF_HZ), stored);
    press(&mut app, "u");
    assert_eq!(status(&app), "Nothing to undo");
}

#[test]
fn inst_bar_drag_cancel_with_esc_restores_the_value() {
    let mut app = inst_app();
    let stored = param(&app, synth::FILTER_CUTOFF_HZ);
    down_bar(&mut app, "Cutoff", 0);
    drag_bar(&mut app, "Cutoff", 7);
    press(&mut app, "esc");
    assert_eq!(param(&app, synth::FILTER_CUTOFF_HZ), stored);
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn inst_bar_choice_row_picks_index() {
    let mut app = inst_app();
    let wave_id = project::patch_param::rows_for(&app.project.patches[0])
        .find(|d| d.name == "Wave" && d.osc == Some(0))
        .unwrap()
        .id;
    // Four waves over eight cells: two cells per choice, ends exact.
    for (cell, index) in [(0, 0.0), (1, 0.0), (2, 1.0), (4, 2.0), (6, 3.0), (7, 3.0)] {
        click_bar(&mut app, "Osc 1 Wave", cell);
        let v = app.project.patches[0].get_param(wave_id).unwrap();
        assert_eq!(v, index, "cell {cell}");
    }
    assert_eq!(app.history.undo_len(), 4, "one step per press that changed");
}

#[test]
fn inst_bar_equals_typed_entry_for_reachable_value() {
    for (label, cell, typed) in [
        ("Voices", 3, "7"),
        ("Cutoff", 7, "20000"),
        ("Cutoff", 0, "20"),
    ] {
        let mut mouse_app = inst_app();
        click_bar(&mut mouse_app, label, cell);
        let mut keys_app = inst_app();
        let at = row_at(&mut keys_app, label, 2);
        click(&mut keys_app, at);
        press(&mut keys_app, "enter");
        for c in typed.chars() {
            press(&mut keys_app, &c.to_string());
        }
        press(&mut keys_app, "enter");
        assert_eq!(mouse_app.project, keys_app.project, "{label} cell {cell}");
        assert_eq!(
            mouse_app.history.undo_len(),
            keys_app.history.undo_len(),
            "{label} cell {cell}"
        );
        assert_eq!(
            mouse_app.history.undo_label(),
            keys_app.history.undo_label(),
            "{label} cell {cell}"
        );
    }
}

#[test]
fn inst_bar_value_is_a_fine_step_the_keys_reach() {
    let mut app = inst_app();
    let d = project::patch_param::desc(PatchParamId(synth::FILTER_RESONANCE)).unwrap();
    click_bar(&mut app, "Resonance", 3);
    let v = param(&app, synth::FILTER_RESONANCE);
    let steps = (v - d.min) / d.fine;
    assert!((steps - steps.round()).abs() < 1e-3, "{v}");
}

#[test]
fn inst_wheel_scrolls_list_not_selection() {
    let mut app = inst_app();
    let selected = selected_label(&app);
    let total = app.view().instrument.unwrap().rows.len();
    let rows = usize::from(app.ui.viewport.inst_rows);
    assert!(total > rows, "the list must scroll");
    wheel(&mut app, Wheel::Down);
    assert_eq!(app.ui.instrument.first, 3);
    wheel(&mut app, Wheel::Up);
    wheel(&mut app, Wheel::Up);
    assert_eq!(app.ui.instrument.first, 0, "clamped at the top");
    for _ in 0..40 {
        wheel(&mut app, Wheel::Down);
    }
    assert_eq!(app.ui.instrument.first, total - rows, "clamped at the end");
    assert_eq!(selected_label(&app), selected);
    assert_eq!(app.history.undo_len(), 0);
    press(&mut app, "ctrl-y");
    assert_eq!(
        app.ui.instrument.first,
        total - rows - 3,
        "shared with the key"
    );
}

#[test]
fn typing_a_command_and_resizing_keep_the_list_valid() {
    let mut app = inst_app();
    wheel(&mut app, Wheel::Down);
    type_command(&mut app, "bpm 100");
    assert_eq!(app.ui.instrument.first, 3, "edits leave the list alone");
    set_inst_body(&mut app, body_of(120, 36));
    let v = app.view().instrument.unwrap();
    let rows = usize::from(app.ui.viewport.inst_rows);
    assert_eq!(v.first, scroll_offset(v.rows.len(), v.selected, rows));
}

/// Checks one cell of the list's interior against the row drawn under it.
fn check_list_cell(app: &App, (dx, dy): (u16, u16)) {
    let view = app.view().instrument.unwrap();
    let geom = InstGeom::new(app.ui.viewport.body);
    let inner = geom.inner();
    let hit = hit_inst(&geom, &view, (inner.x + dx, inner.y + dy));
    let row = view.rows.get(view.first + usize::from(dy));
    let on_bar = (BAR_X..BAR_X + BAR_CELLS as u16).contains(&dx);
    match (row.filter(|r| !r.header), hit) {
        (None, None) => {}
        (Some(_), Some(Target::ParamBar { cell, .. })) if on_bar => {
            assert_eq!(u16::from(cell), dx - BAR_X, "{dx},{dy}");
        }
        (Some(_), Some(Target::ParamRow { .. })) if !on_bar => {}
        other => panic!("{dx},{dy}: {other:?}"),
    }
}

#[test]
fn inst_hit_matches_the_list_layout_at_both_sizes() {
    for size in SIZES {
        let app = inst_app_sized(size);
        let view = app.view().instrument.unwrap();
        let geom = InstGeom::new(app.ui.viewport.body);
        let inner = geom.inner();
        for dy in 0..inner.h {
            (0..inner.w).for_each(|dx| check_list_cell(&app, (dx, dy)));
        }
        // The border, the header line and the plots hit nothing.
        for cell in [
            (geom.list().x, inner.y),
            (inner.x, geom.list().y),
            (geom.header().x + 1, geom.header().y),
            (geom.plots().x + 3, inner.y + 2),
        ] {
            assert_eq!(hit_inst(&geom, &view, cell), None, "{cell:?}");
        }
    }
}

#[test]
fn the_other_buttons_and_the_mouse_off_do_nothing() {
    let mut app = inst_app();
    let at = bar_at(&mut app, "Cutoff", 0);
    mouse(&mut app, PointerKind::Down(Button::Right), at);
    mouse(&mut app, PointerKind::Up(Button::Right), at);
    assert_eq!(app.history.undo_len(), 0);
    app.set_mouse(false);
    click(&mut app, at);
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn value_at_fill_gives_the_ends_exactly_and_fine_steps_between() {
    use crate::param_list::{ParamRow, value_at_fill};
    let cutoff = ParamRow::from_patch(
        project::patch_param::desc(PatchParamId(synth::FILTER_CUTOFF_HZ)).unwrap(),
    );
    assert_eq!(value_at_fill(&cutoff, 0.0), cutoff.min);
    assert_eq!(value_at_fill(&cutoff, 1.0), cutoff.max);
    assert_eq!(value_at_fill(&cutoff, f32::NAN), cutoff.min);
    let mid = value_at_fill(&cutoff, 0.5);
    let octaves = (mid / cutoff.min).log2() / cutoff.fine;
    assert!((octaves - octaves.round()).abs() < 1e-3, "{mid}");
    let geometric = (cutoff.min * cutoff.max).sqrt();
    assert!((mid / geometric - 1.0).abs() < 0.05, "{mid} vs {geometric}");
}
