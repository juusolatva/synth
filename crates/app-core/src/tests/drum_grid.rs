//! The drum step grid (PLAN.md 6.4): its rows, the keys on a hit's step, the
//! selection, the clipboard, the velocity lane, the mouse, the hints and help.

use project::model::Note;
use project::timing::Tick;

use super::kit_ops::choose;
use super::pointer_arr::{down, drag, up};
use super::pointer_roll::{click, notes_of, roll_app_sized};
use super::{note, press, sent, status};
use crate::{App, Button, Mode, RollGeom, Scope, Wheel};

/// The pads of the factory kit, lowest first.
const KICK: u8 = 36;
const SNARE: u8 = 38;
const CLOSED: u8 = 42;
const OPEN: u8 = 46;
const CRASH: u8 = 49;
const RIDE: u8 = 51;

/// A drum track over a 4-bar pattern holding `notes`, on a `size` terminal.
fn drum_app_sized(notes: Vec<Note>, size: (u16, u16)) -> App {
    let mut app = roll_app_sized(notes, size);
    choose(&mut app, "Drum Kit");
    app.history.clear();
    app.ui.status = None;
    app
}

pub(super) fn drum_app(notes: Vec<Note>) -> App {
    drum_app_sized(notes, super::hit::SIZES[0])
}

/// The absolute cell of `(tick, pitch)` in the grid.
pub(super) fn cell(app: &App, tick: Tick, pitch: u8) -> (u16, u16) {
    let vp = &app.ui.viewport;
    let grid = RollGeom::new(vp.body, vp.lane_rows).grid();
    let roll = app.view().roll;
    let col = (tick - roll.scroll_tick) / roll.ticks_per_col;
    let row = roll.row_list.iter().position(|r| r.pitch == pitch);
    (
        grid.x + u16::try_from(col).unwrap(),
        grid.y + u16::try_from(row.expect("a pad")).unwrap(),
    )
}

fn cursor(app: &App) -> (Tick, u8) {
    (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch)
}

fn put_cursor(app: &mut App, tick: Tick, pitch: u8) {
    app.ui.roll.cursor_tick = tick;
    app.ui.roll.cursor_pitch = pitch;
}

/// The hits `(start, pitch)`, in order of start and pitch.
fn hits(app: &App) -> Vec<(Tick, u8)> {
    let mut all: Vec<(Tick, u8)> = notes_of(app).iter().map(|n| (n.0, n.2)).collect();
    all.sort_unstable();
    all
}

fn velocities(app: &App) -> Vec<u8> {
    let pattern = app.edited_pattern().unwrap();
    pattern.notes.iter().map(|n| n.velocity).collect()
}

#[test]
fn the_rows_are_the_pads_highest_first_and_a_synth_track_keeps_the_piano_roll() {
    let app = drum_app(vec![note(1, 0, 960, KICK), note(2, 0, 240, 60)]);
    let roll = app.view().roll;
    let rows: Vec<(u8, &str)> = roll
        .row_list
        .iter()
        .map(|r| (r.pitch, r.label.as_str()))
        .collect();
    assert_eq!(
        rows,
        [
            (RIDE, "Ride"),
            (CRASH, "Crash"),
            (OPEN, "O Hat"),
            (CLOSED, "C Hat"),
            (SNARE, "Snare"),
            (KICK, "Kick")
        ]
    );
    assert_eq!(roll.pitch_top, RIDE);
    let drum = roll.drum.expect("the grid");
    assert_eq!((drum.no_clip, drum.outside), (false, 1));
    // A hit is one column at its start, however long the note is.
    let [hit] = roll.notes.as_slice() else {
        panic!("{:?}", roll.notes);
    };
    assert_eq!((hit.col, hit.width_cols, hit.row), (0, 1, 5));

    let mut app = App::recording(crate::default_song());
    let synth = app.view().roll;
    assert_eq!(synth.drum, None);
    assert_eq!(synth.row_list.len(), usize::from(synth.rows));
    // Back from a drum track the piano roll is scrolled as it was.
    let top = app.ui.roll.pitch_top;
    choose(&mut app, "Drum Kit");
    press(&mut app, "J");
    assert_eq!(app.ui.roll.pitch_top, top);
    choose(&mut app, "Synth track");
    assert_eq!(app.view().roll.drum, None);
}

#[test]
fn a_hit_that_starts_in_no_column_of_the_window_is_not_drawn() {
    let mut app = drum_app(vec![note(1, 0, 3840, KICK)]);
    app.ui.roll.scroll_tick = 480;
    assert!(app.view().roll.notes.is_empty());
}

#[test]
fn the_title_warns_when_the_track_has_no_clip_of_the_pattern() {
    let mut app = drum_app(vec![]);
    super::type_command(&mut app, "newpat");
    assert_eq!(app.view().roll.drum.map(|d| d.no_clip), Some(false));
    app.project.tracks[0].clips.clear();
    assert_eq!(app.view().roll.drum.map(|d| d.no_clip), Some(true));
}

#[test]
fn h_l_j_k_walk_steps_and_pads_and_shift_jumps_to_the_ends() {
    let mut app = drum_app(vec![]);
    assert_eq!(cursor(&app), (0, KICK));
    for (key, at) in [
        ("l", (240, KICK)),
        ("k", (240, SNARE)),
        ("k", (240, CLOSED)),
        ("j", (240, SNARE)),
        ("K", (240, RIDE)),
        ("k", (240, RIDE)),
        ("J", (240, KICK)),
        ("j", (240, KICK)),
        ("L", (4080, KICK)),
        ("h", (3840, KICK)),
    ] {
        press(&mut app, key);
        assert_eq!(cursor(&app), at, "after {key}");
    }
}

#[test]
fn enter_toggles_a_hit_of_one_step_and_auditions_it() {
    let mut app = drum_app(vec![]);
    press(&mut app, "l");
    press(&mut app, "k");
    press(&mut app, "enter");
    assert_eq!(notes_of(&app), [(240, 240, SNARE)]);
    assert_eq!(velocities(&app), [100]);
    assert!(
        sent(&app)
            .iter()
            .any(|c| matches!(c, engine::Command::NoteOn { pitch: SNARE, .. }))
    );
    press(&mut app, "enter");
    assert!(notes_of(&app).is_empty());
    assert_eq!(app.history.undo_len(), 2);
}

#[test]
fn keys_act_on_the_hit_of_the_step_also_off_the_cursor_tick() {
    let mut app = drum_app(vec![note(1, 300, 60, KICK)]);
    put_cursor(&mut app, 240, KICK);
    assert_eq!(app.view().roll.cursor.note_velocity, Some(90));
    press(&mut app, "]");
    assert_eq!(velocities(&app), [98]);
    press(&mut app, "[");
    assert_eq!(velocities(&app), [90]);
    press(&mut app, "shift-right");
    assert_eq!((hits(&app), cursor(&app)), (vec![(540, KICK)], (480, KICK)));
    press(&mut app, "shift-up");
    assert_eq!(
        (hits(&app), cursor(&app)),
        (vec![(540, SNARE)], (480, SNARE))
    );
    press(&mut app, "x");
    assert!(hits(&app).is_empty());
}

#[test]
fn a_move_past_the_first_or_last_pad_or_step_is_blocked() {
    let mut app = drum_app(vec![note(1, 0, 240, KICK), note(2, 0, 240, RIDE)]);
    for (pitch, key) in [
        (KICK, "shift-down"),
        (KICK, "shift-left"),
        (RIDE, "shift-up"),
    ] {
        put_cursor(&mut app, 0, pitch);
        press(&mut app, key);
        assert_eq!(status(&app), "Note blocked", "{key}");
    }
    assert_eq!(hits(&app), [(0, KICK), (0, RIDE)]);
}

#[test]
fn a_hit_has_no_length_to_change() {
    let mut app = drum_app(vec![note(1, 0, 240, KICK)]);
    for key in ["<", ">"] {
        app.ui.status = None;
        press(&mut app, key);
        assert_eq!(status(&app), "Drum hits have no length", "{key}");
    }
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn enter_under_a_long_note_cuts_it_back_and_adds_the_hit_in_one_step() {
    let mut app = drum_app(vec![note(1, 0, 960, KICK)]);
    put_cursor(&mut app, 480, KICK);
    press(&mut app, "enter");
    assert_eq!(notes_of(&app), [(0, 480, KICK), (480, 240, KICK)]);
    assert_eq!(app.history.undo_len(), 1);
    press(&mut app, "u");
    assert_eq!(notes_of(&app), [(0, 960, KICK)]);
}

#[test]
fn a_hit_at_the_end_of_a_pattern_is_cut_to_it() {
    let mut app = drum_app(vec![]);
    // Triplet sixteenths: the last step of 4 bars starts at 15200.
    press(&mut app, ".");
    press(&mut app, ",");
    press(&mut app, ",");
    assert_eq!(app.ui.roll.snap_ticks(), 160);
    app.project.patterns[0].length = 15_300;
    put_cursor(&mut app, 15_200, KICK);
    press(&mut app, "enter");
    assert_eq!(notes_of(&app), [(15_200, 100, KICK)]);
}

#[test]
fn select_all_delete_leaves_the_notes_outside_the_kit() {
    let mut app = drum_app(vec![
        note(1, 0, 240, KICK),
        note(2, 0, 240, 40),
        note(3, 240, 240, SNARE),
    ]);
    press(&mut app, "v");
    press(&mut app, "l");
    press(&mut app, "K");
    assert!(
        app.view().status.contains("2 notes"),
        "{}",
        app.view().status
    );
    press(&mut app, "x");
    assert_eq!(notes_of(&app), [(0, 240, 40)]);
}

#[test]
fn paste_keeps_each_hit_on_its_pad_and_drops_pitches_without_one() {
    let mut app = drum_app(vec![note(1, 0, 240, KICK), note(2, 240, 240, CLOSED)]);
    put_cursor(&mut app, 0, KICK);
    press(&mut app, "v");
    press(&mut app, "l");
    press(&mut app, "K");
    press(&mut app, "y");
    // Another row and step: only the step counts.
    put_cursor(&mut app, 960, OPEN);
    press(&mut app, "ctrl-p");
    assert_eq!(
        hits(&app),
        [(0, KICK), (240, CLOSED), (960, KICK), (1200, CLOSED)]
    );
    // A clipboard from a piano roll.
    app.ui.roll.clipboard[1].pitch = 60;
    put_cursor(&mut app, 1920, KICK);
    press(&mut app, "ctrl-p");
    assert_eq!(status(&app), "Pasted 1, dropped 1");
}

#[test]
fn the_lane_and_its_keys_skip_notes_outside_the_kit() {
    let mut app = drum_app(vec![
        note(1, 300, 60, KICK),
        note(2, 480, 240, 60),
        note(3, 960, 240, SNARE),
    ]);
    let bars = app.view().roll.lane.bars;
    assert_eq!(bars.iter().filter(|b| **b > 0).count(), 2);
    // The lane takes the hit of the cursor's step.
    put_cursor(&mut app, 240, KICK);
    press(&mut app, "t");
    assert_eq!(cursor(&app), (300, KICK));
    press(&mut app, "l");
    assert_eq!(cursor(&app), (960, SNARE));
    press(&mut app, "h");
    press(&mut app, "k");
    assert_eq!(velocities(&app), [98, 90, 90]);
    press(&mut app, "t");
    assert_eq!(cursor(&app), (240, KICK));
}

#[test]
fn the_status_line_names_the_pad() {
    let mut app = drum_app(vec![]);
    press(&mut app, "k");
    press(&mut app, "k");
    let line = app.view().status;
    assert!(line.contains("Closed Hi-hat step 1/64 vel -"), "{line}");
}

// ---- the mouse -----------------------------------------------------------

/// A left click long enough after the last one not to be a double click.
fn click_at(app: &mut App, ms: u64, tick: Tick, pitch: u8) {
    app.set_now_ms(ms);
    let at = cell(app, tick, pitch);
    click(app, Button::Left, at);
}

#[test]
fn a_click_toggles_the_hit_and_each_is_one_undo_step() {
    let mut app = drum_app(vec![]);
    click_at(&mut app, 1_000, 480, SNARE);
    assert_eq!(
        (hits(&app), cursor(&app)),
        (vec![(480, SNARE)], (480, SNARE))
    );
    // The other column of the step.
    click_at(&mut app, 2_000, 600, SNARE);
    assert!(hits(&app).is_empty());
    assert_eq!(app.history.undo_len(), 2);
}

#[test]
fn a_double_click_counts_once() {
    let mut app = drum_app(vec![note(1, 960, 240, KICK)]);
    for (tick, expected) in [(480, 2), (960, 1)] {
        let at = cell(&app, tick, KICK);
        let steps = app.history.undo_len();
        app.set_now_ms(10_000 + tick as u64);
        click(&mut app, Button::Left, at);
        app.set_now_ms(10_100 + tick as u64);
        click(&mut app, Button::Left, at);
        assert_eq!(hits(&app).len(), expected, "at {tick}");
        assert_eq!(app.history.undo_len(), steps + 1, "at {tick}");
    }
}

#[test]
fn a_click_on_a_triplet_step_acts_on_what_is_drawn_there() {
    let mut app = drum_app(vec![]);
    press(&mut app, ".");
    press(&mut app, ",");
    press(&mut app, ",");
    // Column 2 (ticks 240..360) is where the step at 320 starts.
    click_at(&mut app, 1_000, 240, KICK);
    assert_eq!(hits(&app), [(320, KICK)]);
    let roll = app.view().roll;
    assert_eq!(roll.notes[0].col, 2);
    assert_eq!(roll.cursor.col, Some(2));
    click_at(&mut app, 2_000, 240, KICK);
    assert!(hits(&app).is_empty());
}

#[test]
fn zoomed_out_a_click_adds_at_the_first_step_of_the_column() {
    let mut app = drum_app(vec![]);
    press(&mut app, "Z");
    press(&mut app, "Z");
    assert_eq!(app.ui.roll.ticks_per_col(), 480);
    click_at(&mut app, 1_000, 960, KICK);
    assert_eq!(hits(&app), [(960, KICK)]);
    click_at(&mut app, 2_000, 960, KICK);
    assert!(hits(&app).is_empty());
}

#[test]
fn a_right_click_deletes_the_hit_of_the_step_and_else_does_nothing() {
    let mut app = drum_app(vec![note(1, 300, 60, KICK)]);
    put_cursor(&mut app, 0, SNARE);
    let empty = cell(&app, 960, KICK);
    click(&mut app, Button::Right, empty);
    assert_eq!((cursor(&app), app.history.undo_len()), ((0, SNARE), 0));
    let other_column = cell(&app, 240, KICK);
    click(&mut app, Button::Right, other_column);
    assert!(hits(&app).is_empty());
    assert_eq!(app.history.undo_len(), 1);
}

#[test]
fn a_press_leaves_visual_and_the_lane_and_a_drag_does_nothing() {
    let mut app = drum_app(vec![note(1, 0, 240, KICK)]);
    press(&mut app, "v");
    let from = cell(&app, 0, KICK);
    let to = cell(&app, 1_920, CRASH);
    down(&mut app, from);
    assert_eq!(app.ui.mode, Mode::Normal);
    assert!(app.ui.drag.is_none(), "no drag in the grid");
    drag(&mut app, to);
    up(&mut app, to);
    assert!(hits(&app).is_empty(), "only the press acted");
    assert_eq!((app.ui.mode, cursor(&app)), (Mode::Normal, (0, KICK)));
    press(&mut app, "t");
    assert!(app.ui.roll.lane_focus);
    app.set_now_ms(5_000);
    click(&mut app, Button::Left, from);
    assert!(!app.ui.roll.lane_focus);
}

#[test]
fn a_click_below_the_last_pad_or_on_the_names_does_nothing() {
    for size in super::hit::SIZES {
        let mut app = drum_app_sized(vec![], size);
        let grid = RollGeom::new(app.ui.viewport.body, app.ui.viewport.lane_rows).grid();
        let before = cursor(&app);
        for at in [
            (grid.x, grid.y + 6),
            (grid.x + 9, grid.y + grid.h - 1),
            (grid.x - 1, grid.y),
        ] {
            click(&mut app, Button::Left, at);
            click(&mut app, Button::Right, at);
        }
        assert!(hits(&app).is_empty(), "{size:?}");
        assert_eq!(cursor(&app), before);
        // The last pad's row does take a click.
        click(&mut app, Button::Left, (grid.x, grid.y + 5));
        assert_eq!(hits(&app), [(0, KICK)]);
    }
}

#[test]
fn the_wheel_has_no_pads_to_scroll_to() {
    let mut app = drum_app(vec![]);
    let rows = app.view().roll.row_list;
    for wheel in [Wheel::Down, Wheel::Up] {
        app.dispatch_pointer(crate::Pointer {
            kind: crate::PointerKind::Wheel(wheel),
            col: 20,
            row: 10,
            mods: super::pointer_roll::PLAIN,
            within: None,
        });
        assert_eq!(app.view().roll.row_list, rows);
    }
}

// ---- playback ------------------------------------------------------------

#[test]
fn the_grid_follows_the_playhead() {
    let kit = drum_app(vec![note(1, 0, 240, KICK), note(2, 11_520, 240, KICK)]);
    let (mut app, mut engine) = super::running(kit.project.clone());
    super::pointer_roll::set_roll_body(&mut app, super::hit::body_of(100, 30));
    press(&mut app, "space");
    // Three bars at 120 BPM and a bit: past the window of two bars and a bit.
    let mut columns = Vec::new();
    for ms in 1..=65 {
        super::render(&mut engine, 4_800);
        app.tick(ms * 100);
        let roll = app.view().roll;
        columns.push((roll.scroll_tick, roll.playhead_col.expect("in view")));
    }
    let (scroll, col) = *columns.last().unwrap();
    assert!(
        scroll > 0 && col < app.ui.viewport.roll_cols,
        "{scroll} {col}"
    );
    let roll = app.view().roll;
    assert!(roll.drum.is_some());
    assert_eq!(roll.row_list.len(), 6);
    assert_eq!(roll.notes.iter().map(|n| n.row).collect::<Vec<_>>(), [5]);
}

// ---- hints and help ------------------------------------------------------

#[test]
fn hints_and_help_say_what_the_keys_do_in_the_grid() {
    let mut app = drum_app_sized(vec![], (200, 50));
    let line = app.view().status;
    for hint in [
        "enter:hit",
        "[/]:velocity",
        ",/.:step",
        "v:select",
        "p:sound",
    ] {
        assert!(line.contains(hint), "{hint} in {line}");
    }
    assert!(!line.contains("length"), "{line}");
    press(&mut app, "v");
    let line = app.view().status;
    assert!(line.contains("S-arrows:move"), "{line}");
    assert!(
        !line.contains("drag/") && !line.contains("length"),
        "{line}"
    );
    press(&mut app, "v");

    press(&mut app, "?");
    let help = app.view().help.expect("help").groups;
    let group = help
        .iter()
        .find(|g| g.scope == Scope::Pattern && g.mode == Mode::Normal)
        .expect("pattern group");
    let text = |chords: &str| {
        let entry = group.entries.iter().find(|e| e.chords == chords);
        entry.map(|e| e.description)
    };
    assert_eq!(text("K"), Some("Top pad"));
    assert_eq!(text("J"), Some("Bottom pad"));
    assert_eq!(text("enter"), Some("Toggle the hit"));
    assert_eq!(text("<"), Some("No length for drum hits"));
    assert_eq!(text(">"), Some("No length for drum hits"));
}
