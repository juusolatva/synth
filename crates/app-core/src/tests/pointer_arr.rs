//! Arrangement pointer gestures (M12b S4): clicks, clip move and resize, the
//! loop markers, the cancel rules and the parity with the keys.

use engine::{Command, TransportCmd};
use project::ids::{ClipId, PatternId};
use project::model::{Clip, LoopRegion, Project};

use super::hit::{SIZES, body_of, set_body};
use super::{press, sent, status};
use crate::{
    App, ArrGeom, Button, ClipPart, LoopEnd, Modifiers, Pointer, PointerKind, Target, default_song,
    hit_arr, loop_marker_cols,
};

pub(super) const BAR: i64 = 3840;
/// Ticks per column at the default zoom.
pub(super) const COL: i64 = 120;
/// Columns of one bar.
const BAR_COLS: u16 = 32;

pub(super) fn clip(id: u64, start: i64, length: i64) -> Clip {
    Clip {
        id: ClipId(id),
        pattern: PatternId(1),
        start,
        length,
        ..Clip::default()
    }
}

/// The default song with `clips` on track 0.
pub(super) fn song(clips: Vec<Clip>) -> Project {
    let mut p = default_song();
    p.patterns[0].length = BAR;
    p.tracks[0].clips = clips;
    p.next_session_id = 1000;
    p
}

/// A song on the Arrangement screen of a 100x30 terminal, with
/// `extra_tracks` empty tracks under the first.
pub(super) fn arr_app(clips: Vec<Clip>, extra_tracks: usize) -> App {
    let mut app = App::recording(song(clips));
    set_body(&mut app, body_of(100, 30));
    press(&mut app, "1");
    for _ in 0..extra_tracks {
        press(&mut app, "T");
    }
    press(&mut app, "1");
    app.ui.arr.row = 0;
    app.history.clear();
    app
}

/// The absolute cell of `tick` on track `row` (the clip row of the track).
pub(super) fn cell(app: &App, row: usize, tick: i64) -> (u16, u16) {
    let lanes = ArrGeom::new(app.ui.viewport.body).lanes();
    let col = (tick - app.ui.arr.scroll_tick) / app.ui.arr.ticks_per_col();
    let track = row - app.ui.arr.row_top;
    (
        lanes.x + u16::try_from(col).unwrap(),
        lanes.y + u16::try_from(track).unwrap() * 2,
    )
}

pub(super) fn ruler_cell(app: &App, tick: i64) -> (u16, u16) {
    let lanes = ArrGeom::new(app.ui.viewport.body);
    let col = (tick - app.ui.arr.scroll_tick) / app.ui.arr.ticks_per_col();
    (
        lanes.lanes().x + u16::try_from(col).unwrap(),
        lanes.ruler_row().y,
    )
}

pub(super) fn mouse(app: &mut App, kind: PointerKind, (col, row): (u16, u16)) {
    let mods = Modifiers::default();
    app.dispatch_pointer(Pointer {
        kind,
        col,
        row,
        mods,
        within: None,
    });
}

pub(super) fn down(app: &mut App, at: (u16, u16)) {
    mouse(app, PointerKind::Down(Button::Left), at);
}

pub(super) fn drag(app: &mut App, at: (u16, u16)) {
    mouse(app, PointerKind::Drag(Button::Left), at);
    app.tick(0);
}

pub(super) fn up(app: &mut App, at: (u16, u16)) {
    mouse(app, PointerKind::Up(Button::Left), at);
}

/// Presses at `from`, drags through `via` (each applied) and releases at the
/// last one.
pub(super) fn gesture(app: &mut App, from: (u16, u16), via: &[(u16, u16)]) {
    down(app, from);
    for at in via {
        drag(app, *at);
    }
    up(app, via.last().copied().unwrap_or(from));
}

/// `(start, length)` of the clips of track `row`.
pub(super) fn spans(app: &App, row: usize) -> Vec<(i64, i64)> {
    let clips = &app.project.tracks[row].clips;
    clips.iter().map(|c| (c.start, c.length)).collect()
}

/// The same outcome: the project, and the mouse path no deeper than the keys.
fn assert_same_outcome(mouse: &App, keys: &App) {
    assert_eq!(mouse.project, keys.project);
    assert!(mouse.history.undo_len() <= keys.history.undo_len());
}

#[test]
fn arr_click_places_cursor_and_selects_clip() {
    let mut app = arr_app(vec![clip(1, 0, BAR), clip(2, 2 * BAR, BAR)], 1);
    let on_clip = cell(&app, 0, 2 * BAR + 1_500);
    down(&mut app, on_clip);
    up(&mut app, on_clip);
    assert_eq!((app.ui.arr.row, app.ui.arr.cursor_tick), (0, 2 * BAR));
    let view = app.view().arrangement.unwrap();
    assert!(
        view.tracks[0].clips[1].selected,
        "the clip under the cursor"
    );
    assert!(!view.tracks[0].clips[0].selected);
    // An empty cell: the cursor to the snap floor, no clip there.
    let at = cell(&app, 0, BAR + 1_000);
    down(&mut app, at);
    up(&mut app, at);
    assert_eq!(app.ui.arr.cursor_tick, BAR);
    assert_eq!(app.view().arrangement.unwrap().clip_status, "no clip");
    // A header selects the track; a click edits nothing.
    let lanes = ArrGeom::new(app.ui.viewport.body).header(1);
    down(&mut app, (lanes.x + 2, lanes.y));
    up(&mut app, (lanes.x + 2, lanes.y));
    assert_eq!(app.ui.arr.row, 1);
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn arr_clip_move_snaps_absolute_incl_off_grid_clip() {
    for start in [0, 1_000] {
        let mut app = arr_app(vec![clip(1, start, 2_000)], 0);
        let from = cell(&app, 0, start + 240);
        down(&mut app, from);
        let steps = [5, 20, 33, 45, 60, 40, 70].map(|dx| (from.0 + dx, from.1));
        for at in steps {
            drag(&mut app, at);
            let moved = app.project.tracks[0].clips[0].start;
            assert_eq!(moved % BAR, 0, "start {start}: {moved} is on the grid");
        }
        up(&mut app, steps[steps.len() - 1]);
        assert_eq!(spans(&app, 0), [(2 * BAR, 2_000)], "start {start}");
        assert_eq!(app.history.undo_len(), 1);
    }
}

#[test]
fn arr_clip_move_across_tracks_is_one_step() {
    let mut app = arr_app(vec![clip(1, 0, BAR)], 1);
    let before = app.project.clone();
    let from = cell(&app, 0, 100);
    let via = [
        (from.0 + 4, from.1),
        (from.0 + 4, from.1 + 2),
        (from.0 + BAR_COLS + 1, from.1 + 2),
    ];
    gesture(&mut app, from, &via);
    assert_eq!(spans(&app, 0), []);
    assert_eq!(spans(&app, 1), [(BAR, BAR)]);
    assert_eq!(app.ui.arr.row, 1, "the cursor follows the clip");
    assert_eq!(app.history.undo_len(), 1);
    press(&mut app, "u");
    assert_eq!(app.project, before);
    press(&mut app, "u");
    assert_eq!(status(&app), "Nothing to undo");
}

#[test]
fn arr_clip_move_equals_keys() {
    let mut mouse_app = arr_app(vec![clip(1, 0, BAR)], 1);
    let mut key_app = arr_app(vec![clip(1, 0, BAR)], 1);
    let from = cell(&mouse_app, 0, 0);
    gesture(&mut mouse_app, from, &[(from.0 + 2 * BAR_COLS, from.1 + 2)]);
    for key in [">", ">", "J"] {
        press(&mut key_app, key);
    }
    assert_same_outcome(&mouse_app, &key_app);
    assert_eq!(spans(&mouse_app, 1), [(2 * BAR, BAR)]);
    assert_eq!(mouse_app.history.undo_len(), 1);
    assert_eq!(mouse_app.ui.arr.row, key_app.ui.arr.row);
    assert_eq!(mouse_app.ui.arr.cursor_tick, key_app.ui.arr.cursor_tick);
}

#[test]
fn arr_clip_resize_equals_plus_keys() {
    let mut mouse_app = arr_app(vec![clip(1, 0, BAR)], 0);
    let mut key_app = arr_app(vec![clip(1, 0, BAR)], 0);
    let last = cell(&mouse_app, 0, BAR - COL);
    let view = mouse_app.view().arrangement.unwrap();
    let hit = hit_arr(&ArrGeom::new(mouse_app.ui.viewport.body), &view, last);
    assert!(matches!(
        hit,
        Some(Target::ArrClip {
            part: ClipPart::End,
            ..
        })
    ));
    gesture(&mut mouse_app, last, &[(last.0 + 40, last.1)]);
    press(&mut key_app, "+");
    assert_same_outcome(&mouse_app, &key_app);
    assert_eq!(spans(&mouse_app, 0), [(0, 2 * BAR)]);
    assert_eq!(mouse_app.history.undo_len(), 1);
}

#[test]
fn arr_clip_fast_drag_over_neighbour_stops_flush() {
    let mut app = arr_app(vec![clip(1, 0, BAR), clip(2, 2 * BAR, BAR)], 0);
    let from = cell(&app, 0, 100);
    gesture(&mut app, from, &[(from.0 + 75, from.1)]);
    assert_eq!(spans(&app, 0), [(BAR, BAR), (2 * BAR, BAR)]);
    let mut copy = app.project.clone();
    assert!(project::validate::validate_and_normalize(&mut copy).is_ok());
}

#[test]
fn arr_clip_resize_past_gap_clamps_flush() {
    let mut app = arr_app(vec![clip(1, 0, BAR), clip(2, 3 * BAR, BAR)], 0);
    let last = cell(&app, 0, BAR - COL);
    gesture(&mut app, last, &[(last.0 + 80, last.1)]);
    assert_eq!(spans(&app, 0), [(0, 3 * BAR), (3 * BAR, BAR)]);
}

#[test]
fn arr_clip_cross_track_blocked_keeps_last_valid() {
    let mut app = arr_app(vec![clip(1, 0, BAR)], 1);
    app.project.tracks[1].clips = vec![clip(2, 0, BAR)];
    let from = cell(&app, 0, 100);
    down(&mut app, from);
    drag(&mut app, (from.0, from.1 + 2));
    assert_eq!(spans(&app, 0), [(0, BAR)], "blocked: stays on track 0");
    drag(&mut app, (from.0 + BAR_COLS + 1, from.1 + 2));
    assert_eq!(spans(&app, 1), [(0, BAR), (BAR, BAR)], "the free cell");
    drag(&mut app, (from.0, from.1 + 2));
    assert_eq!(spans(&app, 1), [(0, BAR), (BAR, BAR)], "blocked again");
    up(&mut app, from);
    assert_eq!(app.history.undo_len(), 1);
}

#[test]
fn arr_clip_drag_cancel_restores_and_keeps_redo() {
    let mut app = arr_app(vec![clip(1, 0, BAR)], 0);
    press(&mut app, ">");
    press(&mut app, "u");
    assert!(app.history.can_redo());
    let before = app.project.clone();
    let from = cell(&app, 0, 100);
    down(&mut app, from);
    drag(&mut app, (from.0 + 40, from.1));
    assert_ne!(app.project, before);
    press(&mut app, "esc");
    assert_eq!(app.project, before);
    assert!(app.history.can_redo(), "the redo stack is kept");
    assert!(app.ui.drag.is_none());
    up(&mut app, from);
    assert_eq!(app.project, before);
}

fn cursor_of(app: &App) -> (usize, i64, Option<project::ids::TrackId>) {
    (app.ui.arr.row, app.ui.arr.cursor_tick, app.ui.track)
}

/// Presses a clip on track 0 and drags it to track 2, three bars right.
fn cross_track_drag(app: &mut App) -> ((u16, u16), (usize, i64, Option<project::ids::TrackId>)) {
    let from = cell(app, 0, 100);
    down(app, from);
    let at_press = cursor_of(app);
    let to = cell(app, 2, 100 + 3 * BAR);
    drag(app, to);
    assert_ne!(cursor_of(app), at_press, "the drag moved the cursor");
    assert_eq!(app.ui.arr.row, 2);
    (from, at_press)
}

#[test]
fn arr_drag_cancel_restores_cursor_row_and_track() {
    for cancel in ["esc", "mouse-off", "new-press"] {
        let mut app = arr_app(vec![clip(1, 0, BAR)], 2);
        let (from, at_press) = cross_track_drag(&mut app);
        match cancel {
            "esc" => press(&mut app, "esc"),
            "mouse-off" => app.set_mouse(false),
            // The lost release: pressing the same cell again.
            _ => down(&mut app, from),
        }
        assert_eq!(cursor_of(&app), at_press, "{cancel}");
        let kept = (app.ui.arr.scroll_tick, spans(&app, 0));
        assert_eq!(kept, (0, vec![(0, BAR)]), "{cancel}: view and clip");
    }
}

#[test]
fn arr_resize_cancel_restores_cursor() {
    let mut app = arr_app(vec![clip(1, 0, 2 * BAR)], 0);
    app.ui.arr.cursor_tick = 0;
    let end = cell(&app, 0, 2 * BAR - COL);
    down(&mut app, end);
    let at_press = cursor_of(&app);
    let to = cell(&app, 0, BAR);
    drag(&mut app, to);
    assert_ne!(cursor_of(&app), at_press, "the resize moved the cursor");
    press(&mut app, "esc");
    assert_eq!(cursor_of(&app), at_press);
    assert_eq!(spans(&app, 0), [(0, 2 * BAR)]);
}

#[test]
fn arr_ruler_click_seeks_like_g() {
    let mut mouse_app = arr_app(vec![clip(1, 0, BAR)], 0);
    let mut key_app = arr_app(vec![clip(1, 0, BAR)], 0);
    let at = ruler_cell(&mouse_app, BAR + 700);
    down(&mut mouse_app, at);
    up(&mut mouse_app, at);
    press(&mut key_app, "l");
    press(&mut key_app, "g");
    let seek = Command::Transport(TransportCmd::Seek(BAR));
    assert_eq!(sent(&mouse_app).last(), Some(&seek));
    assert_eq!(sent(&mouse_app).last(), sent(&key_app).last());
    assert_eq!(mouse_app.ui.arr.cursor_tick, BAR);
    assert_eq!(mouse_app.history.undo_len(), 0);
}

/// Columns of a bar at the loop tests' zoom (240 ticks per column).
pub(super) const LOOP_BAR_COLS: u16 = 16;

pub(super) fn loop_app(start: i64, end: i64) -> App {
    let mut app = arr_app(vec![clip(1, 0, BAR)], 0);
    app.project.loop_region = Some(LoopRegion { start, end });
    press(&mut app, "Z"); // 240 ticks per column: a bar is 16 columns
    app
}

fn loop_of(app: &App) -> Option<(i64, i64)> {
    app.project.loop_region.map(|l| (l.start, l.end))
}

pub(super) fn marker_cell(app: &App, end: LoopEnd) -> (u16, u16) {
    let view = app.view().arrangement.unwrap();
    let markers = loop_marker_cols(&view);
    let col = match end {
        LoopEnd::Start => markers.start,
        LoopEnd::End => markers.end,
    };
    let (x, y) = ruler_cell(app, 0);
    (x + col.expect("the marker is on screen"), y)
}

#[test]
fn arr_loop_marker_drag_equals_brackets_and_one_step() {
    let mut mouse_app = loop_app(BAR, 3 * BAR);
    let mut key_app = loop_app(BAR, 3 * BAR);
    let start = marker_cell(&mouse_app, LoopEnd::Start);
    gesture(
        &mut mouse_app,
        start,
        &[(start.0 + 8, start.1), (start.0 + LOOP_BAR_COLS, start.1)],
    );
    press(&mut key_app, "l");
    press(&mut key_app, "l");
    press(&mut key_app, "[");
    assert_eq!(loop_of(&mouse_app), Some((2 * BAR, 3 * BAR)));
    assert_same_outcome(&mouse_app, &key_app);
    assert_eq!(mouse_app.history.undo_len(), 1);
    // The end marker sits in the last cell of the loop: drag it one bar
    // right, as `]` with the cursor on the bar after the new end.
    let end = marker_cell(&mouse_app, LoopEnd::End);
    gesture(&mut mouse_app, end, &[(end.0 + LOOP_BAR_COLS, end.1)]);
    for key in ["l", "]"] {
        press(&mut key_app, key);
    }
    assert_eq!(loop_of(&mouse_app), Some((2 * BAR, 4 * BAR)));
    assert_eq!(loop_of(&key_app), Some((2 * BAR, 3 * BAR)));
    press(&mut key_app, "]");
    assert_eq!(mouse_app.history.undo_len(), 2);
    press(&mut mouse_app, "u");
    assert_eq!(loop_of(&mouse_app), Some((2 * BAR, 3 * BAR)));
}

#[test]
fn arr_loop_marker_cannot_cross_and_min_one_snap() {
    let mut app = loop_app(BAR, 3 * BAR);
    let start = marker_cell(&app, LoopEnd::Start);
    gesture(&mut app, start, &[(start.0 + 3 * LOOP_BAR_COLS, start.1)]);
    assert_eq!(loop_of(&app), Some((2 * BAR, 3 * BAR)), "one snap short");
    let end = marker_cell(&app, LoopEnd::End);
    gesture(&mut app, end, &[(end.0 - 3 * LOOP_BAR_COLS, end.1)]);
    assert_eq!(loop_of(&app), Some((2 * BAR, 3 * BAR)), "one snap long");
    // A loop one cell wide: the start marker wins the shared cell.
    let mut app = loop_app(BAR, 2 * BAR);
    let view = app.view().arrangement.unwrap();
    let markers = loop_marker_cols(&view);
    assert!(markers.start.is_some());
    let at = marker_cell(&app, LoopEnd::Start);
    let hit = hit_arr(&ArrGeom::new(app.ui.viewport.body), &view, at);
    assert_eq!(hit, Some(Target::ArrLoopMarker(LoopEnd::Start)));
    gesture(&mut app, at, &[(at.0 + 40, at.1)]);
    assert_eq!(loop_of(&app), Some((BAR, 2 * BAR)), "clamped to one snap");
}

#[test]
fn arr_no_loop_no_markers() {
    let mut app = loop_app(BAR, 2 * BAR);
    app.project.loop_region = None;
    let view = app.view().arrangement.unwrap();
    assert_eq!(loop_marker_cols(&view).start, None);
    let at = ruler_cell(&app, BAR + 300);
    down(&mut app, at);
    up(&mut app, at);
    assert_eq!(app.ui.arr.cursor_tick, BAR, "an ordinary ruler click");
    assert!(app.ui.drag.is_none());
    assert_eq!(app.project.loop_region, None);
}

#[test]
fn arr_marker_click_without_move_seeks() {
    let mut app = loop_app(BAR, 3 * BAR);
    let start = marker_cell(&app, LoopEnd::Start);
    gesture(&mut app, start, &[]);
    assert_eq!(loop_of(&app), Some((BAR, 3 * BAR)));
    assert_eq!(app.history.undo_len(), 0);
    let seek = Command::Transport(TransportCmd::Seek(BAR));
    assert_eq!(sent(&app).last(), Some(&seek));
}

#[test]
fn arr_hit_inverts_the_geometry_100x30_120x36() {
    for (w, h) in SIZES {
        let mut app = App::recording(song(vec![clip(1, BAR, BAR)]));
        set_body(&mut app, body_of(w, h));
        press(&mut app, "1");
        let view = app.view().arrangement.unwrap();
        let geom = ArrGeom::new(app.ui.viewport.body);
        let at = cell(&app, 0, BAR + 3 * COL);
        let got = hit_arr(&geom, &view, at);
        assert!(
            matches!(
                got,
                Some(Target::ArrClip {
                    row: 0,
                    part: ClipPart::Body,
                    ..
                })
            ),
            "{w}x{h} {got:?}"
        );
        // Press there: the cursor is on the clip.
        down(&mut app, at);
        up(&mut app, at);
        assert_eq!(app.ui.arr.cursor_tick, BAR, "{w}x{h}");
    }
}

#[test]
fn arr_click_on_adjacent_half_bar_clip_selects_that_clip() {
    let half = BAR / 2;
    let mut app = arr_app(vec![clip(1, 0, half), clip(2, half, half)], 0);
    let at = cell(&app, 0, half + COL);
    down(&mut app, at);
    up(&mut app, at);
    assert_eq!(app.ui.arr.cursor_tick, half, "not floored into clip 1");
    let view = app.view().arrangement.unwrap();
    assert!(view.tracks[0].clips[1].selected);
    assert!(!view.tracks[0].clips[0].selected);
    press(&mut app, "x");
    assert_eq!(spans(&app, 0), [(0, half)], "x deleted the clicked clip");
}

/// One clip made at a beat, under the default bar snap, with a redo step.
fn fine_clip_app() -> (App, Project) {
    let mut app = arr_app(vec![clip(1, 960, 960)], 0);
    let at = cell(&app, 0, 960 + COL);
    down(&mut app, at);
    up(&mut app, at);
    press(&mut app, ">");
    press(&mut app, "u");
    assert!(app.history.can_redo());
    let before = app.project.clone();
    (app, before)
}

fn assert_net_noop(app: &App, before: &Project) {
    assert_eq!(app.project, *before);
    assert_eq!(app.history.undo_len(), 0, "no step for a net no-op");
    assert!(app.history.can_redo(), "the redo stack survives");
}

#[test]
fn arr_fine_clip_drag_away_and_back_is_a_noop() {
    let (mut app, before) = fine_clip_app();
    let from = cell(&app, 0, 960 + COL);
    down(&mut app, from);
    drag(&mut app, (from.0 + 40, from.1));
    assert_ne!(app.project, before, "it moved");
    drag(&mut app, from);
    up(&mut app, from);
    assert_net_noop(&app, &before);
}

#[test]
fn arr_fine_clip_resize_away_and_back_is_a_noop() {
    let (mut app, before) = fine_clip_app();
    let last = cell(&app, 0, 960 + 960 - COL);
    down(&mut app, last);
    drag(&mut app, (last.0 + 40, last.1));
    assert_ne!(app.project, before, "it grew");
    drag(&mut app, last);
    up(&mut app, last);
    assert_net_noop(&app, &before);
}

/// Two adjacent half-bar clips under the bar snap; a press on the last cell
/// of clip 2 and a drag of `cols` columns, then `x`.
fn adjacent_drag_then_x(cols: u16, resize: bool) -> App {
    let half = BAR / 2;
    let mut app = arr_app(vec![clip(1, 0, half), clip(2, half, half)], 0);
    let from = cell(&app, 0, if resize { BAR - COL } else { half + COL });
    down(&mut app, from);
    drag(&mut app, (from.0 + cols, from.1));
    up(&mut app, (from.0 + cols, from.1));
    assert!(app.ui.arr.cursor_tick >= half, "cursor left clip 2's start");
    press(&mut app, "x");
    app
}

#[test]
fn arr_resize_of_adjacent_half_bar_clip_keeps_cursor_on_it() {
    let app = adjacent_drag_then_x(40, true);
    assert_eq!(spans(&app, 0), [(0, BAR / 2)], "x deleted the resized clip");
}

#[test]
fn arr_move_of_adjacent_half_bar_clip_keeps_cursor_on_it() {
    let app = adjacent_drag_then_x(40, false);
    assert_eq!(spans(&app, 0), [(0, BAR / 2)], "x deleted the moved clip");
}
