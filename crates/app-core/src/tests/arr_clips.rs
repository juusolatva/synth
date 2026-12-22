//! Clip operations on the Arrangement screen: new, open, delete, duplicate,
//! split, move, resize, mute, loop edges and seek.

use engine::{Command, TransportCmd};
use project::compile::compile_all;
use project::ids::ClipId;
use project::model::{Clip, LoopRegion, Project};

use super::tracks::names_since;
use super::{note, press, sent, status, type_command};
use crate::{App, Viewport, default_song};

const BAR: i64 = 3840;
/// The default song's clip: four bars.
const CLIP: i64 = 4 * BAR;

/// An app on the Arrangement screen.
fn arr_app(project: Project) -> App {
    let mut app = App::recording(project);
    app.set_viewport(Viewport {
        arr_cols: 80,
        arr_tracks: 8,
        ..Viewport::default()
    });
    press(&mut app, "1");
    app
}

fn presses(app: &mut App, keys: &[&str]) {
    for key in keys {
        press(app, key);
    }
}

/// `(start, length)` of the clips of track `row`.
fn spans(app: &App, row: usize) -> Vec<(i64, i64)> {
    let clips = &app.project.tracks[row].clips;
    clips.iter().map(|c| (c.start, c.length)).collect()
}

fn clip(id: u64, start: i64, length: i64, offset: i64) -> Clip {
    Clip {
        id: ClipId(id),
        pattern: project::ids::PatternId(1),
        start,
        length,
        offset,
        ..Clip::default()
    }
}

/// The default song with a one-bar pattern holding `notes`, and `clips` on track 0.
fn song(notes: &[(i64, i64, u8)], clips: Vec<Clip>) -> Project {
    let mut p = default_song();
    let pattern = &mut p.patterns[0];
    pattern.length = BAR;
    pattern.notes = (0u64..)
        .zip(notes)
        .map(|(id, &(start, len, pitch))| note(id + 1, start, len, pitch))
        .collect();
    p.tracks[0].clips = clips;
    p.next_session_id = 1000;
    p
}

fn events(project: &Project, pitch: u8) -> Vec<(i64, u32)> {
    let score = compile_all(project, 48_000);
    let track = score.tracks[0].as_ref().unwrap();
    let events = track.events.iter().filter(|e| e.pitch == pitch);
    events.map(|e| (e.tick, e.len_ticks)).collect()
}

#[test]
fn new_clip_uses_current_pattern_and_full_length() {
    let mut app = arr_app(default_song());
    press(&mut app, "x");
    assert!(spans(&app, 0).is_empty());
    press(&mut app, "n");
    assert_eq!(spans(&app, 0), [(0, CLIP)], "as long as the pattern");
    assert_eq!(Some(app.project.tracks[0].clips[0].pattern), app.ui.pattern);
    press(&mut app, "u");
    assert!(spans(&app, 0).is_empty(), "one undo step");
    press(&mut app, "n");
    press(&mut app, "n");
    assert!(status(&app).contains("No room"), "{}", status(&app));
}

#[test]
fn new_clip_is_cut_to_the_gap_and_moves_the_cursor_to_its_start() {
    let mut app = arr_app(default_song());
    app.project.tracks[0].clips = vec![clip(500, 2 * BAR, BAR, 0)];
    press(&mut app, "l");
    press(&mut app, "n");
    assert_eq!(
        spans(&app, 0),
        [(BAR, BAR), (2 * BAR, BAR)],
        "cut to the gap"
    );
    assert_eq!(app.ui.arr.cursor_tick, BAR);
}

#[test]
fn brace_then_n_places_the_other_pattern() {
    let mut app = arr_app(default_song());
    presses(&mut app, &["L", "L", "L", "L"]);
    type_command(&mut app, "newpat 2");
    let second = app.ui.pattern.unwrap();
    press(&mut app, "{");
    let first = app.ui.pattern.unwrap();
    assert_ne!(first, second);
    let (row, track) = (app.ui.arr.row, app.ui.track);
    presses(&mut app, &["L", "L", "n"]);
    let placed = app.project.tracks[0].clips.last().unwrap();
    assert_eq!((placed.pattern, placed.start), (first, 6 * BAR));
    assert_eq!(
        (app.ui.arr.row, app.ui.track),
        (row, track),
        "braces keep the track"
    );
}

#[test]
fn set_clip_pattern_uses_current_pattern() {
    let mut app = arr_app(default_song());
    presses(&mut app, &["L", "L", "L", "L", "N", "{"]);
    let first = app.ui.pattern.unwrap();
    let before = app.project.clone();
    press(&mut app, "c");
    assert_eq!(app.project.tracks[0].clips[1].pattern, first);
    press(&mut app, "c");
    assert!(status(&app).contains("already"), "{}", status(&app));
    press(&mut app, "u");
    assert_eq!(app.project, before);
}

#[test]
fn delete_clip_undo() {
    let mut app = arr_app(default_song());
    let before = app.project.clone();
    press(&mut app, "x");
    assert!(spans(&app, 0).is_empty());
    press(&mut app, "x");
    assert!(status(&app).contains("No clip"), "{}", status(&app));
    press(&mut app, "u");
    assert_eq!(app.project, before);
}

#[test]
fn duplicate_places_after_clip_and_moves_cursor() {
    let mut app = arr_app(default_song());
    press(&mut app, "d");
    assert_eq!(spans(&app, 0), [(0, CLIP), (CLIP, CLIP)]);
    assert_eq!(app.ui.arr.cursor_tick, CLIP);
    presses(&mut app, &["d", "d"]);
    assert_eq!(
        spans(&app, 0).last(),
        Some(&(3 * CLIP, CLIP)),
        "d x3 reaches bar 16"
    );
    assert_eq!(app.history.undo_len(), 3);
}

#[test]
fn split_without_crossing_note_keeps_compiled_score() {
    let notes = [(0, 240, 60), (960, 240, 62), (2400, 240, 64)];
    for (snap_steps, cursor) in [(0, BAR), (0, 2 * BAR), (1, 3 * BAR / 2 + BAR)] {
        let mut app = arr_app(song(&notes, vec![clip(500, 0, 3 * BAR, 960)]));
        let before = compile_all(&app.project, 48_000);
        presses(&mut app, &vec![","; snap_steps]);
        while app.ui.arr.cursor_tick < cursor {
            press(&mut app, "l");
        }
        assert_eq!(app.ui.arr.cursor_tick, cursor);
        press(&mut app, "S");
        assert_eq!(app.project.tracks[0].clips.len(), 2, "split at {cursor}");
        assert_eq!(app.ui.arr.cursor_tick, cursor, "the cursor stays");
        let right = &app.project.tracks[0].clips[1];
        assert_eq!(right.offset, (960 + cursor).rem_euclid(BAR));
        let after = compile_all(&app.project, 48_000);
        assert_eq!(before.tracks, after.tracks, "split at {cursor}");
        assert!(!status(&app).contains("cut"), "{}", status(&app));
    }
}

#[test]
fn split_cuts_crossing_notes_and_reports() {
    let notes = [(0, 960, 60), (1000, 2000, 62)];
    let mut app = arr_app(song(&notes, vec![clip(500, 0, 2 * BAR, 0)]));
    assert_eq!(events(&app.project, 62), [(1000, 2000), (BAR + 1000, 2000)]);
    presses(&mut app, &[",", "l", "S"]);
    assert!(
        status(&app).contains("Split cut 1 notes"),
        "{}",
        status(&app)
    );
    let cut = [(1000, 920), (BAR + 1000, 2000)];
    assert_eq!(
        events(&app.project, 62),
        cut,
        "left truncated, tail dropped"
    );
    assert_eq!(
        events(&app.project, 60).len(),
        2,
        "other notes keep playing"
    );
    press(&mut app, "u");
    assert_eq!(spans(&app, 0), [(0, 2 * BAR)], "one undo step");
}

#[test]
fn split_clip_with_offset_playback_link() {
    let two = vec![clip(500, 0, 1920, 960), clip(501, BAR, 1920, 2880)];
    let mut app = arr_app(song(&[(0, 240, 60)], two));
    presses(&mut app, &["2"]);
    for (cursor, want) in [
        (1200, Some((500, 240))),
        (480, Some((501, BAR + 1440))),
        (2880, Some((501, BAR))),
    ] {
        app.ui.roll.cursor_tick = cursor;
        let hit = app.clip_for_cursor().map(|(id, tick)| (id.0, tick));
        assert_eq!(hit, want, "cursor {cursor}");
    }
    app.project.tracks[0].clips.truncate(1);
    app.ui.roll.cursor_tick = 3120;
    let before = sent(&app).len();
    press(&mut app, "P");
    assert!(status(&app).contains("Cursor is not inside a clip"));
    assert_eq!(sent(&app).len(), before, "no seek");
}

#[test]
fn clip_one_bar_of_a_four_bar_pattern_has_no_cursor_in_bar_three() {
    let mut app = arr_app(default_song());
    app.project.tracks[0].clips[0].length = BAR;
    press(&mut app, "2");
    app.ui.roll.cursor_tick = 2 * BAR;
    assert_eq!(app.clip_for_cursor(), None);
    app.ui.roll.cursor_tick = BAR / 2;
    assert_eq!(app.clip_for_cursor().map(|c| c.1), Some(BAR / 2));
}

#[test]
fn split_outside_clip_is_error() {
    let mut app = arr_app(default_song());
    let before = app.project.clone();
    press(&mut app, "S");
    assert!(status(&app).contains("clip's start"), "{}", status(&app));
    presses(&mut app, &["L", "L", "L", "L", "S"]);
    assert!(status(&app).contains("No clip"), "{}", status(&app));
    assert_eq!((app.project == before, app.history.undo_len()), (true, 0));
}

#[test]
fn move_clip_overlap_is_error_and_project_unchanged() {
    let mut app = arr_app(default_song());
    press(&mut app, "d");
    let before = app.project.clone();
    press(&mut app, "<");
    assert!(status(&app).contains("overlaps"), "{}", status(&app));
    assert_eq!(
        (app.project == before, app.ui.arr.cursor_tick),
        (true, CLIP)
    );
    assert_eq!(app.history.undo_len(), 1);
    presses(&mut app, &["h", "<"]);
    assert!(status(&app).contains("song start"), "{}", status(&app));
}

#[test]
fn five_greater_than_presses_move_one_clip_five_snaps_as_one_undo_step() {
    let mut app = arr_app(default_song());
    for _ in 0..5 {
        press(&mut app, ">");
    }
    assert_eq!(spans(&app, 0), [(5 * BAR, CLIP)]);
    assert_eq!(app.ui.arr.cursor_tick, 5 * BAR, "the cursor follows");
    assert_eq!(app.history.undo_len(), 1);
    press(&mut app, "u");
    assert_eq!(spans(&app, 0), [(0, CLIP)]);
}

#[test]
fn move_clip_to_other_track_is_atomic() {
    let mut app = arr_app(default_song());
    presses(&mut app, &["T", "k", "J"]);
    assert_eq!((spans(&app, 0).len(), spans(&app, 1)), (0, vec![(0, CLIP)]));
    let second = app.project.tracks[1].id;
    assert_eq!((app.ui.arr.row, app.ui.track), (1, Some(second)));
    assert_eq!(app.project.tracks[1].clips[0].id.0, 1, "the same clip id");
    press(&mut app, "K");
    assert_eq!((spans(&app, 0), app.ui.arr.row), (vec![(0, CLIP)], 0));
    // Overlap on the other track: nothing changes.
    presses(&mut app, &["j", "n", "k"]);
    let before = app.project.clone();
    let undo = app.history.undo_len();
    press(&mut app, "J");
    assert!(status(&app).contains("overlaps"), "{}", status(&app));
    assert_eq!(
        (app.project == before, app.history.undo_len()),
        (true, undo)
    );
    assert_eq!(app.ui.arr.row, 0);
    press(&mut app, "K");
    assert!(status(&app).contains("No track"), "{}", status(&app));
}

#[test]
fn resize_clip_hold_is_one_undo_step() {
    let mut app = arr_app(default_song());
    presses(&mut app, &["+", "+", "+"]);
    assert_eq!(spans(&app, 0), [(0, CLIP + 3 * BAR)]);
    assert_eq!(app.history.undo_len(), 1);
    presses(
        &mut app,
        &["-", "-", "-", "-", "-", "-", "-", "-", "-", "-", "-", "-"],
    );
    assert_eq!(spans(&app, 0), [(0, BAR)], "down to one snap");
    press(&mut app, "-");
    assert!(status(&app).contains("as short"), "{}", status(&app));
    press(&mut app, "u");
    assert_eq!(spans(&app, 0), [(0, CLIP)]);
}

#[test]
fn shortening_a_clip_keeps_the_cursor_on_it_for_the_next_press() {
    let mut app = arr_app(default_song());
    presses(&mut app, &["l", "l", "l"]);
    assert_eq!(app.ui.arr.cursor_tick, 3 * BAR);
    press(&mut app, "-");
    press(&mut app, "-");
    assert_eq!(spans(&app, 0), [(0, 2 * BAR)], "both presses shortened it");
    assert_eq!(
        app.ui.arr.cursor_tick, BAR,
        "the cursor is on the last snap"
    );
}

#[test]
fn a_clip_moved_past_the_cursor_limit_keeps_the_cursor_on_a_horizontal_move() {
    let mut app = arr_app(default_song());
    app.project.tracks[0].clips = vec![clip(1, 998 * BAR, BAR, 0)];
    app.ui.arr.cursor_tick = 998 * BAR;
    presses(&mut app, &[">", ">", ">"]);
    assert_eq!(spans(&app, 0), [(1001 * BAR, BAR)]);
    assert_eq!(app.ui.arr.cursor_tick, 1001 * BAR);
    press(&mut app, "l");
    assert_eq!(
        app.ui.arr.cursor_tick,
        1001 * BAR,
        "no jump back to bar 999"
    );
    press(&mut app, "h");
    assert_eq!(app.ui.arr.cursor_tick, 1000 * BAR);
}

#[test]
fn bars_skips_a_clip_that_would_overlap_its_neighbour_and_says_so() {
    let mut app = arr_app(song(&[], vec![clip(1, 0, CLIP, 0), clip(2, CLIP, CLIP, 0)]));
    app.project.patterns[0].length = CLIP;
    type_command(&mut app, "bars 8");
    assert_eq!(
        app.project.patterns[0].length,
        8 * BAR,
        "the length changed"
    );
    assert_eq!(spans(&app, 0), [(0, CLIP), (CLIP, 8 * BAR)]);
    assert!(
        status(&app).contains("1 clips not extended"),
        "{}",
        status(&app)
    );
    press(&mut app, "u");
    assert_eq!(app.project.patterns[0].length, CLIP);
    assert_eq!(spans(&app, 0), [(0, CLIP), (CLIP, CLIP)]);
}

#[test]
fn mute_clip_removes_events_from_score() {
    let mut app = arr_app(song(&[(0, 240, 60)], vec![clip(500, 0, BAR, 0)]));
    let count = |app: &App| {
        let score = compile_all(&app.project, 48_000);
        score.tracks[0].as_ref().map_or(0, |t| t.events.len())
    };
    assert!(count(&app) > 0);
    press(&mut app, "m");
    assert_eq!(count(&app), 0);
    assert!(app.project.tracks[0].clips[0].muted);
    press(&mut app, "m");
    assert!(count(&app) > 0, "unmuted");
}

#[test]
fn open_clip_sets_pattern_track_and_cursor() {
    let mut app = arr_app(default_song());
    presses(&mut app, &["T", "N"]);
    let (track, pattern) = (app.project.tracks[1].id, app.ui.pattern);
    presses(&mut app, &["k", "l", "l", "i"]);
    assert_eq!(app.ui.screen, crate::Screen::Pattern);
    assert_eq!(
        app.ui.roll.cursor_tick,
        2 * BAR,
        "the pattern tick of the cursor"
    );
    assert_eq!(app.ui.track, Some(app.project.tracks[0].id));
    press(&mut app, "1");
    presses(&mut app, &["j", "enter"]);
    assert_eq!(app.ui.screen, crate::Screen::Pattern);
    assert_eq!((app.ui.track, app.ui.pattern), (Some(track), pattern));
    assert_eq!(app.ui.roll.cursor_tick, 2 * BAR);
    press(&mut app, "1");
    presses(&mut app, &["L", "L", "L", "L", "L", "i"]);
    assert_eq!(
        app.ui.screen,
        crate::Screen::Arrangement,
        "no clip, no open"
    );
}

fn loop_of(app: &App) -> Option<(i64, i64)> {
    app.project.loop_region.map(|l| (l.start, l.end))
}

#[test]
fn loop_start_end_here_create_and_adjust_region() {
    let mut app = arr_app(default_song());
    app.project.loop_region = None;
    presses(&mut app, &["l", "["]);
    assert_eq!(loop_of(&app), Some((BAR, 2 * BAR)), "no loop: one bar long");
    presses(&mut app, &["l", "l", "]"]);
    assert_eq!(loop_of(&app), Some((BAR, 3 * BAR)));
    presses(&mut app, &["l", "l", "["]);
    assert_eq!(
        loop_of(&app),
        Some((5 * BAR, 6 * BAR)),
        "start past the end"
    );
    presses(&mut app, &["H", "H", "H", "H", "H", "H", "H", "H", "]"]);
    assert!(status(&app).contains("must end after"), "{}", status(&app));
    app.project.loop_region = None;
    presses(&mut app, &["l", "]"]);
    assert_eq!(loop_of(&app), Some((0, BAR)), "no loop: one bar before");
    press(&mut app, "u");
    assert_eq!(app.project.loop_region, None);
}

#[test]
fn loop_edge_hold_coalesces() {
    let mut app = arr_app(default_song());
    app.project.loop_region = None;
    presses(&mut app, &["[", "l", "[", "l", "["]);
    assert_eq!(loop_of(&app), Some((2 * BAR, 3 * BAR)));
    assert_eq!(app.history.undo_len(), 1, "one step per edge");
    presses(&mut app, &["l", "l", "]"]);
    assert_eq!(app.history.undo_len(), 2);
    press(&mut app, "u");
    assert_eq!(app.project.loop_region.map(|l| l.end), Some(3 * BAR));
}

#[test]
fn seek_to_cursor_sends_seek() {
    let mut app = arr_app(default_song());
    presses(&mut app, &["l", "l", "g"]);
    assert_eq!(
        sent(&app).last(),
        Some(&Command::Transport(TransportCmd::Seek(2 * BAR)))
    );
}

#[test]
fn play_from_arrangement_cursor_sends_seek_then_play_in_one_batch() {
    let mut app = arr_app(default_song());
    let before = sent(&app).len();
    presses(&mut app, &["l", "P"]);
    assert_eq!(
        &sent(&app)[before..],
        [
            Command::BatchBegin,
            Command::Transport(TransportCmd::Seek(BAR)),
            Command::Transport(TransportCmd::Play),
            Command::BatchEnd,
        ]
    );
}

#[test]
fn ctrl_l_loops_clip_under_cursor() {
    let mut app = arr_app(default_song());
    app.project.loop_region = None;
    press(&mut app, "d");
    press(&mut app, "ctrl-l");
    assert_eq!(
        app.project.loop_region,
        Some(LoopRegion {
            start: CLIP,
            end: 2 * CLIP
        })
    );
    press(&mut app, "ctrl-l");
    assert_eq!(app.project.loop_region, None);
}

/// Setup keys, then the keys of one operation.
type Case = (&'static [&'static str], &'static [&'static str]);

const CASES: [Case; 14] = [
    (&["x"], &["n"]),
    (&["x"], &["N"]),
    (&[], &["x"]),
    (&[], &["d"]),
    (&["L", "L", "L", "L", "N", "{"], &["c"]),
    (&["l"], &["S"]),
    (&[], &[">"]),
    (&["T", "k"], &["J"]),
    (&[], &["+"]),
    (&[], &["m"]),
    (&["l"], &["["]),
    (&["l"], &["]"]),
    (&[], &["ctrl-l"]),
    (&[], &["T"]),
];

#[test]
fn every_clip_operation_undoes_and_redoes() {
    for (setup, op) in CASES {
        let mut app = arr_app(default_song());
        presses(&mut app, setup);
        app.set_now_ms(app.now_ms + 700);
        let before = app.project.clone();
        presses(&mut app, op);
        let after = app.project.clone();
        assert_ne!(before, after, "{op:?} changes the project");
        press(&mut app, "u");
        assert_eq!(app.project, before, "undo {op:?}");
        press(&mut app, "ctrl-r");
        assert_eq!(app.project, after, "redo {op:?}");
    }
}

#[test]
fn clip_operations_send_only_a_score() {
    for (setup, op) in CASES.iter().filter(|(_, op)| *op != ["T"]) {
        let mut app = arr_app(default_song());
        presses(&mut app, setup);
        let from = sent(&app).len();
        presses(&mut app, op);
        let names = names_since(&app, from);
        assert!(!names.is_empty(), "{op:?}");
        assert!(names.iter().all(|n| n == "SetScore"), "{op:?}: {names:?}");
    }
}
