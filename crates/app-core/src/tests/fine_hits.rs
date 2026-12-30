//! Where a window's mouse takes things, and where it does not (PLAN.md 6.8):
//! narrow and close things, the edges of the window and the drum grid.

use project::dirty::StripParam;
use project::ids::StripId;
use project::model::LoopRegion;

use super::automation_panel::{add_lanes, app_of, lane, strip};
use super::drum_grid::{cell as step_cell, drum_app};
use super::fine_mouse::{
    DOWN, DRAG, UP, mixer, mouse, moved, on_cap, point_spot, shape, small_columns, spot,
};
use super::pointer_arr::{BAR, arr_app, cell as lane_cell, clip, loop_app, ruler_cell};
use super::pointer_auto::auto_app;
use super::pointer_roll::{cell as note_cell, notes_of, roll_app};
use super::{note, press};
use crate::spot::UNITS;
use crate::{
    App, ArrangementView, ClipPart, LoopEnd, PointerShape, RollGeom, Spot, Target, hit_arr,
    hit_auto, hit_roll, loop_marker_units,
};

fn arrangement(app: &App) -> ArrangementView {
    app.view().arrangement.unwrap()
}

fn arr_hit(app: &App, at: Spot) -> Option<Target> {
    hit_arr(&app.arr_geom(), &arrangement(app), at)
}

fn auto_hit(app: &App, at: Spot) -> Option<Target> {
    hit_auto(&app.arr_geom(), &arrangement(app), at)
}

fn drag(app: &mut App, from: Spot, by: (i64, i64)) {
    mouse(app, DOWN, from);
    mouse(app, DRAG, moved(from, by));
    mouse(app, UP, moved(from, by));
}

#[test]
fn a_very_short_note_is_moved_from_the_space_after_it() {
    // A quarter of a column long.
    for (x, wanted) in [(10, (2400, 240)), (150, (2400, 240)), (60, (480, 2160))] {
        let mut app = small_columns(roll_app(vec![note(1, 480, 240, 60)]));
        let at = spot(note_cell(&app, 0, 60), 128 + x, 90);
        drag(&mut app, at, (2 * UNITS, 0));
        assert_eq!(notes_of(&app), [(wanted.0, wanted.1, 60)], "from {x}");
    }
}

#[test]
fn a_clip_cut_at_the_edge_of_the_window_has_no_end_there() {
    let app = small_columns(arr_app(vec![clip(1, 0, 400 * BAR)], 0));
    let cols = i64::from(arrangement(&app).cols);
    let at = spot(lane_cell(&app, 0, 0), cols * UNITS - 10, 90);
    let Some(Target::ArrClip { part, .. }) = arr_hit(&app, at) else {
        panic!("no clip");
    };
    assert_eq!(part, ClipPart::Body);
}

fn looped(start: i64, end: i64) -> App {
    let mut app = loop_app(0, BAR);
    app.project.loop_region = Some(LoopRegion { start, end });
    small_columns(app)
}

fn loop_of(app: &App) -> (i64, i64) {
    let region = app.project.loop_region.unwrap();
    (region.start, region.end)
}

#[test]
fn a_loop_marker_at_the_edge_of_the_window_is_cut_and_not_left_out() {
    let app = looped(BAR, 2 * BAR);
    let mut view = arrangement(&app);
    let shown = i64::from(view.cols) * 960;
    let units = shown * UNITS / 960;
    view.loop_ticks = Some((shown - 480, shown + BAR));
    assert_eq!(loop_marker_units(&view), [Some((units - 128, units)), None]);
    let at = spot(ruler_cell(&app, 0), units - 60, 90);
    assert_eq!(
        hit_arr(&app.arr_geom(), &view, at),
        Some(Target::ArrLoopMarker(LoopEnd::Start))
    );
    view.loop_ticks = Some((shown, shown + BAR));
    assert_eq!(loop_marker_units(&view), [None, None]);
}

#[test]
fn of_two_close_loop_markers_the_nearer_one_is_taken() {
    // Half a column long: both reach over the whole of it.
    let app = looped(2 * BAR, 2 * BAR + 480);
    let corner = ruler_cell(&app, 2 * BAR);
    for (x, end) in [(50, LoopEnd::Start), (80, LoopEnd::End)] {
        let hit = arr_hit(&app, spot(corner, x, 90));
        assert_eq!(hit, Some(Target::ArrLoopMarker(end)), "{x}");
    }
}

#[test]
fn back_at_the_press_a_loop_off_the_grid_is_as_it_was() {
    // Shorter than the snap of a beat, and neither edge on it.
    let (start, end) = (2 * BAR + 100, 2 * BAR + 700);
    for x in [35, 175] {
        let mut app = looped(start, end);
        let at = spot(ruler_cell(&app, 2 * BAR), x, 90);
        mouse(&mut app, DOWN, at);
        mouse(&mut app, DRAG, moved(at, (3 * UNITS, 0)));
        mouse(&mut app, DRAG, moved(at, (-3 * UNITS, 0)));
        assert_ne!(loop_of(&app), (start, end), "from {x}");
        mouse(&mut app, DRAG, at);
        mouse(&mut app, UP, at);
        assert_eq!(loop_of(&app), (start, end), "from {x}");
        assert_eq!(app.history.undo_len(), 0);
    }
}

#[test]
fn a_loop_ends_with_the_last_bar() {
    let last = 999 * BAR;
    let mut app = looped(last - 4 * BAR, last - 2 * BAR);
    app.ui.arr.scroll_tick = last - 8 * BAR;
    let end = spot(ruler_cell(&app, last - 2 * BAR), -60, 90);
    drag(&mut app, end, (20 * UNITS, 0));
    assert_eq!(loop_of(&app), (last - 4 * BAR, last));
}

#[test]
fn a_point_at_the_edge_of_the_graph_is_taken_by_both_its_halves() {
    let mut app = auto_app((100, 30));
    let second = point_spot(&app);
    let points = arrangement(&app).automation.unwrap().points;
    let down = i64::from(points[0].down) - i64::from(points[1].down);
    let across = (points[0].tick - points[1].tick) * UNITS / 120;
    let first = moved(second, (across, down));
    for x in [-100, 0, 100] {
        let hit = auto_hit(&app, moved(first, (x, 0)));
        assert_eq!(hit, Some(Target::AutoPoint { tick: 0 }), "{x}");
    }
    let name = auto_hit(&app, moved(first, (-200, 0)));
    assert!(matches!(name, Some(Target::AutoLane { .. })), "{name:?}");
    let lane = app.ui.auto.selected.clone();
    mouse(&mut app, DOWN, moved(first, (-100, 0)));
    assert!(app.ui.drag.is_some());
    assert_eq!(app.ui.auto.selected, lane, "still the same lane");
}

#[test]
fn of_two_points_in_reach_the_nearer_one_is_taken() {
    let mut app = app_of((100, 30));
    let points = lane(&[(1920, 0.0), (2040, 0.0)]);
    add_lanes(&mut app, &[(strip(StripParam::FaderDb), points)]);
    press(&mut app, "A");
    press(&mut app, "esc");
    // A column apart.
    let second = point_spot(&app);
    for (x, tick) in [(-170, 1920), (-90, 2040), (60, 2040), (-300, 1920)] {
        let hit = auto_hit(&app, moved(second, (x, 0)));
        assert_eq!(hit, Some(Target::AutoPoint { tick }), "{x}");
    }
}

#[test]
fn a_cap_is_taken_within_half_a_row_of_it_and_no_further() {
    let mut app = mixer();
    let id = StripId::Track(app.project.tracks[0].id);
    let cap = on_cap(&app, Some(0), 0.0);
    // Beside the column nothing is there but the cap.
    let blank = moved(cap, (200, 2 * UNITS));
    mouse(&mut app, DOWN, blank);
    assert!(app.ui.drag.is_none());
    mouse(&mut app, UP, blank);
    for (y, holds) in [(120, true), (140, false)] {
        let mut app = mixer();
        mouse(&mut app, DOWN, moved(cap, (0, y)));
        let db = app.strip_model(id).unwrap().fader_db;
        assert_eq!(db == 0.0, holds, "{y}: {db}");
    }
}

#[test]
fn a_drum_step_is_a_whole_column_in_a_window_too() {
    let mut app = drum_app(vec![note(1, 480, 60, 38), note(2, 1920, 960, 38)]);
    let viewport = &app.ui.viewport;
    let geom = RollGeom::new(viewport.body, viewport.lane_rows);
    let view = app.view().roll;
    // Everywhere around the hit it is as in the terminal.
    let (col, row) = step_cell(&app, 480, 38);
    for x in (-UNITS..24 * UNITS).step_by(16) {
        let at = spot((col, row), x, 90);
        let cell = hit_roll(&geom, &view, at.cell());
        assert_eq!(hit_roll(&geom, &view, at), cell, "{x}");
        assert_eq!(shape(&app, at), PointerShape::Arrow, "{x}");
    }
    let at = spot((col, row), 240, 90);
    mouse(&mut app, DOWN, at);
    mouse(&mut app, UP, at);
    assert_eq!(notes_of(&app).len(), 1, "the click takes the hit away");
    app.now_ms += 1_000;
    mouse(&mut app, DOWN, at);
    mouse(&mut app, UP, at);
    assert_eq!(notes_of(&app).len(), 2);
}
