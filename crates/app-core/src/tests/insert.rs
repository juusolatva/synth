//! Insert mode and `Q`: step entry with the letter keys, and quantizing.

use engine::Command;
use project::edit::Edit;
use project::model::{Clip, Note};
use project::timing::Tick;

use super::drum_grid::drum_app;
use super::hit::SIZES;
use super::piano::piano_app;
use super::pointer_roll::{click, roll_app, roll_app_sized};
use super::{note, press, sent, status};
use crate::{App, KeyChord, KeyInput, KeyPhase, Mode, Scope};

/// A recording app in Insert mode, on an empty 4-bar pattern.
fn insert_app(notes: Vec<Note>) -> App {
    let mut app = roll_app(notes);
    app.ui.roll.cursor_pitch = 60;
    press(&mut app, "i");
    app
}

/// `(start, length, pitch)` of the pattern's notes, by start and pitch.
fn pattern_notes(app: &App) -> Vec<(Tick, Tick, u8)> {
    let mut all: Vec<_> = app
        .edited_pattern()
        .unwrap()
        .notes
        .iter()
        .map(|n| (n.start, n.length, n.pitch))
        .collect();
    all.sort_unstable();
    all
}

fn cursor(app: &App) -> (Tick, u8) {
    (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch)
}

fn type_keys(app: &mut App, keys: &str) {
    for c in keys.chars() {
        app.dispatch_key(KeyChord::char(c));
    }
}

/// Undoes everything and returns how many steps that took.
fn undo_all(app: &mut App) -> usize {
    let mut steps = 0;
    while app.history.undo_label().is_some() {
        app.undo();
        steps += 1;
    }
    steps
}

fn note_ons(app: &App) -> usize {
    sent(app)
        .iter()
        .filter(|c| matches!(c, Command::NoteOn { .. }))
        .count()
}

#[test]
fn a_layout_key_writes_a_step_sounds_it_and_moves_on() {
    let mut app = insert_app(vec![]);
    assert!(app.view().status.starts_with("INSERT C4  "));
    type_keys(&mut app, "a");
    let velocity = app.edited_pattern().unwrap().notes[0].velocity;
    assert_eq!((pattern_notes(&app), velocity), (vec![(0, 240, 60)], 100));
    assert_eq!(cursor(&app), (240, 60));
    type_keys(&mut app, "wk;ö");
    let pitches: Vec<u8> = pattern_notes(&app).iter().map(|n| n.2).collect();
    assert_eq!(pitches, [60, 61, 72, 76, 76]);
    assert_eq!(cursor(&app), (1200, 76), "the row follows");
    assert_eq!(note_ons(&app), 5);
    assert!(!app.wants_key_releases(), "no key releases needed");
    assert_eq!(undo_all(&mut app), 5, "one step per key");
    assert!(pattern_notes(&app).is_empty());
}

#[test]
fn the_octave_keys_and_snap_apply() {
    let mut app = insert_app(vec![]);
    type_keys(&mut app, "xa");
    press(&mut app, ".");
    type_keys(&mut app, "zza");
    assert_eq!(pattern_notes(&app), [(0, 240, 72), (0, 320, 48)]);
    assert!(app.view().status.starts_with("INSERT C3"));
}

#[test]
fn shift_writes_a_chord_without_moving_on() {
    let mut app = insert_app(vec![]);
    type_keys(&mut app, "AD");
    assert_eq!(cursor(&app), (0, 64));
    type_keys(&mut app, "g");
    assert_eq!(
        pattern_notes(&app),
        [(0, 240, 60), (0, 240, 64), (0, 240, 67)]
    );
    assert_eq!(cursor(&app).0, 240);
    type_keys(&mut app, "Ö");
    assert_eq!(cursor(&app), (240, 76));
    // Keys with a Shift binding elsewhere write here: H, L, K, J, P, F.
    let follow = app.ui.follow;
    type_keys(&mut app, "HLKJPF");
    assert_eq!((app.ui.follow, app.playing), (follow, false));
    assert_eq!((cursor(&app).0, pattern_notes(&app).len()), (240, 10));
    // Shifted `;` is not a note: it keeps its meaning, the command line.
    type_keys(&mut app, ":");
    assert_eq!(app.ui.mode, Mode::Command);
}

#[test]
fn the_cursor_wraps_from_the_last_step_to_the_first_and_back() {
    let mut app = insert_app(vec![]);
    app.ui.roll.cursor_tick = 15_360 - 240;
    type_keys(&mut app, "a");
    assert_eq!(cursor(&app).0, 0);
    press(&mut app, "backspace");
    assert_eq!(cursor(&app).0, 15_360 - 240);
    assert!(pattern_notes(&app).is_empty());
}

#[test]
fn backspace_steps_back_and_deletes_what_starts_there() {
    let mut app = insert_app(vec![
        note(1, 0, 960, 72),
        note(2, 250, 60, 60),
        note(3, 240, 240, 64),
        note(4, 480, 240, 60),
    ]);
    app.ui.roll.cursor_tick = 480;
    press(&mut app, "backspace");
    assert_eq!(pattern_notes(&app), [(0, 960, 72), (480, 240, 60)]);
    assert_eq!(cursor(&app).0, 240);
    press(&mut app, "backspace");
    press(&mut app, "backspace");
    assert_eq!(cursor(&app).0, 15_360 - 240, "an empty step only moves");
    assert_eq!(undo_all(&mut app), 2);
    assert_eq!(pattern_notes(&app).len(), 4);
}

#[test]
fn a_new_note_replaces_its_pitch_in_the_step_and_cuts_an_earlier_one() {
    let start = vec![
        note(1, 0, 960, 60),
        note(2, 240, 60, 60),
        note(3, 330, 60, 60),
        note(4, 240, 720, 62),
        note(5, 480, 240, 60),
    ];
    let mut app = insert_app(start);
    let before = pattern_notes(&app);
    app.ui.roll.cursor_tick = 240;
    type_keys(&mut app, "a");
    assert_eq!(
        pattern_notes(&app),
        [(0, 240, 60), (240, 240, 60), (240, 720, 62), (480, 240, 60)]
    );
    assert_eq!(undo_all(&mut app), 1, "one step for the lot");
    assert_eq!(pattern_notes(&app), before);
}

#[test]
fn writing_the_note_that_is_there_already_is_no_undo_step() {
    let mut app = insert_app(vec![]);
    type_keys(&mut app, "A");
    type_keys(&mut app, "a");
    assert_eq!(cursor(&app).0, 240);
    assert_eq!(undo_all(&mut app), 1);
}

#[test]
fn triplet_snaps_write_and_wrap_on_their_grid() {
    let mut app = insert_app(vec![]);
    press(&mut app, ",");
    assert_eq!(app.ui.roll.snap_ticks(), 160, "1/16T");
    type_keys(&mut app, "aaa");
    let starts: Vec<Tick> = pattern_notes(&app).iter().map(|n| n.0).collect();
    assert_eq!(starts, [0, 160, 320]);
    // Off the grid of a coarser snap, the step that holds the cursor counts.
    press(&mut app, ".");
    press(&mut app, ".");
    assert_eq!(app.ui.roll.snap_ticks(), 320);
    app.ui.roll.cursor_tick = 480;
    type_keys(&mut app, "s");
    assert!(pattern_notes(&app).contains(&(320, 320, 62)));
    assert_eq!(cursor(&app).0, 640);
}

#[test]
fn notes_past_the_pattern_end_are_left_alone() {
    let past = note(1, 15_360, 240, 60);
    let mut app = insert_app(vec![past, note(2, 0, 16_000, 62)]);
    app.ui.roll.cursor_tick = 15_360 - 240;
    type_keys(&mut app, "a");
    press(&mut app, "backspace");
    assert!(pattern_notes(&app).contains(&(15_360, 240, 60)));
    press(&mut app, ".");
    press(&mut app, "Q");
    assert_eq!(status(&app), "Already on the grid");
}

#[test]
fn an_end_off_the_snap_cuts_the_written_note_and_hides_what_is_past_it() {
    let mut app = roll_app(vec![note(1, 3470, 60, 60), note(2, 3465, 60, 62)]);
    let pattern = app.edited_pattern().unwrap();
    let edit = Edit::SetPatternProps {
        id: pattern.id,
        name: pattern.name.clone(),
        length: 3460,
        swing: pattern.swing,
    };
    assert!(app.edit("Length", edit, None));
    assert_eq!(app.ui.roll.snap_ticks(), 240);
    app.ui.roll.cursor_pitch = 60;
    press(&mut app, "i");
    app.ui.roll.cursor_tick = 3360;
    type_keys(&mut app, "a");
    // The last step is 100 ticks short, and the notes past the end stay.
    assert_eq!(
        pattern_notes(&app),
        [(3360, 100, 60), (3465, 60, 62), (3470, 60, 60)]
    );
    assert_eq!(cursor(&app).0, 0);
    press(&mut app, "backspace");
    assert_eq!(pattern_notes(&app), [(3465, 60, 62), (3470, 60, 60)]);
}

#[test]
fn every_clip_of_the_pattern_gets_the_note() {
    let mut p = crate::default_song();
    let clip = p.tracks[0].clips[0].clone();
    p.tracks[0].clips.push(Clip {
        id: project::ids::ClipId(999),
        start: clip.length,
        ..clip
    });
    let mut app = App::recording(p);
    press(&mut app, "i");
    type_keys(&mut app, "a");
    let score = super::last_score(&app).unwrap();
    let events = &score.tracks[0].as_ref().unwrap().events;
    let ticks: Vec<Tick> = events.iter().map(|e| e.tick).collect();
    assert_eq!(ticks, [0, 15_360]);
}

#[test]
fn a_drum_track_writes_pads_and_replaces_without_blocking() {
    let mut app = drum_app(vec![note(1, 0, 960, 36), note(2, 250, 60, 36)]);
    press(&mut app, "i");
    app.ui.roll.cursor_tick = 240;
    type_keys(&mut app, "A");
    assert_eq!(pattern_notes(&app), [(0, 240, 36), (240, 240, 36)]);
    assert_eq!(status(&app), "");
    // `s` is the second pad; the upper row and the keys past the pads write
    // nothing, and do not fall through to the keymap.
    type_keys(&mut app, "s");
    assert!(pattern_notes(&app).contains(&(240, 240, 38)));
    let count = pattern_notes(&app).len();
    type_keys(&mut app, "wtyupP'");
    assert_eq!(pattern_notes(&app).len(), count);
    assert!(app.ui.picker.is_none() && !app.ui.roll.lane_focus);
    // Backspace deletes every pad's hit of the step.
    app.ui.roll.cursor_tick = 480;
    press(&mut app, "backspace");
    assert_eq!(pattern_notes(&app), [(0, 240, 36)]);
    assert_eq!(undo_all(&mut app), 3);
}

#[test]
fn backspace_keeps_the_notes_outside_the_drum_kit() {
    let mut app = drum_app(vec![note(1, 0, 240, 90), note(2, 0, 240, 36)]);
    press(&mut app, "i");
    app.ui.roll.cursor_tick = 240;
    press(&mut app, "backspace");
    assert_eq!(pattern_notes(&app), [(0, 240, 90)]);
}

#[test]
fn writing_ends_a_mouse_selection_and_no_hint_offers_to_copy_it() {
    let mut app = insert_app(vec![]);
    app.set_viewport(crate::Viewport {
        body: super::hit::body_of(160, 40),
        ..crate::Viewport::default()
    });
    // A selection, as a drag makes it.
    app.ui.mode = Mode::Visual;
    app.ui.roll.anchor = Some((0, 60));
    let line = app.view().status;
    assert!(line.contains(":delete") && !line.contains("copy"), "{line}");
    type_keys(&mut app, "a");
    assert_eq!((app.ui.mode, app.ui.roll.anchor), (Mode::Normal, None));
}

#[test]
fn entering_insert_ends_a_selection() {
    let mut app = roll_app(vec![]);
    press(&mut app, "v");
    press(&mut app, "i");
    assert_eq!((app.ui.mode, app.ui.roll.anchor), (Mode::Normal, None));
}

#[test]
fn writing_while_playing_makes_no_sound_of_its_own() {
    let mut app = insert_app(vec![]);
    press(&mut app, "space");
    type_keys(&mut app, "a");
    assert_eq!(pattern_notes(&app).len(), 1);
    assert_eq!(note_ons(&app), 0);
}

#[test]
fn escape_and_a_screen_change_leave_and_ctrl_k_switches_to_the_piano() {
    let mut app = insert_app(vec![]);
    press(&mut app, "esc");
    assert!(app.view().status.starts_with("NORMAL"));
    press(&mut app, "l");
    assert_eq!(cursor(&app).0, 240, "h j k l move again");
    press(&mut app, "i");
    press(&mut app, "2");
    assert!(app.view().status.starts_with("INSERT"), "the same screen");
    press(&mut app, "3");
    press(&mut app, "2");
    assert!(app.view().status.starts_with("NORMAL"));
    press(&mut app, "i");
    press(&mut app, "ctrl-k");
    assert!(app.view().status.starts_with("PIANO"));
    assert!(app.wants_key_releases());
}

#[test]
fn entering_from_the_piano_releases_the_held_note() {
    let mut app = piano_app();
    app.dispatch_input(KeyInput {
        chord: KeyChord::char('a'),
        phase: KeyPhase::Press,
    });
    press(&mut app, "i");
    assert!(app.view().status.starts_with("INSERT"));
    assert!(
        sent(&app)
            .iter()
            .any(|c| matches!(c, Command::NoteOff { pitch: 60, .. }))
    );
    assert!(app.edited_pattern().unwrap().notes.is_empty());
}

#[test]
fn arrows_move_v_does_nothing_and_overlays_keep_their_keys() {
    let mut app = insert_app(vec![]);
    press(&mut app, "right");
    press(&mut app, "up");
    assert_eq!(cursor(&app), (240, 61));
    press(&mut app, "v");
    assert_eq!(app.ui.mode, Mode::Normal);
    press(&mut app, "?");
    press(&mut app, "a");
    press(&mut app, "?");
    press(&mut app, ":");
    press(&mut app, "a");
    press(&mut app, "esc");
    assert!(pattern_notes(&app).is_empty());
    assert!(app.view().status.starts_with("INSERT"));
}

#[test]
fn the_mouse_still_works_and_its_selection_keeps_delete_and_quantize() {
    let mut app = roll_app_sized(vec![], SIZES[0]);
    press(&mut app, "i");
    let cell = super::pointer_roll::cell(&app, 0, 60);
    click(&mut app, crate::Button::Left, cell);
    click(&mut app, crate::Button::Left, cell);
    assert_eq!(app.edited_pattern().unwrap().notes.len(), 1);
    // A selection, as a drag makes it.
    app.ui.mode = Mode::Visual;
    app.ui.roll.anchor = Some((0, 60));
    press(&mut app, "backspace");
    assert!(pattern_notes(&app).is_empty());
}

#[test]
fn the_help_and_hints_name_insert_mode() {
    let mut app = insert_app(vec![]);
    app.set_viewport(crate::Viewport {
        body: super::hit::body_of(100, 30),
        ..crate::Viewport::default()
    });
    let line = app.view().status;
    for hint in ["a-':write", "shift:chord", "z/x:octave", "esc:leave"] {
        assert!(line.contains(hint), "{hint}: {line}");
    }
    assert!(line.chars().count() <= 100, "{line}");
    press(&mut app, "?");
    let help = app.view().help.unwrap().groups;
    assert_eq!(
        (help[0].scope, help[0].mode),
        (Scope::Pattern, Mode::Insert)
    );
    assert_eq!(help[0].title(), "pattern (insert)");
}

#[test]
fn q_moves_starts_to_the_snap_keeps_lengths_and_cuts_overlaps() {
    let start = vec![
        note(1, 10, 500, 60),
        note(2, 470, 100, 60),
        note(3, 965, 100, 62),
        note(4, 1190, 30, 64),
        note(5, 15_300, 100, 65),
    ];
    let mut app = roll_app(start);
    let before = pattern_notes(&app);
    press(&mut app, "Q");
    assert_eq!(
        pattern_notes(&app),
        [
            (0, 100, 65),
            (0, 480, 60),
            (480, 100, 60),
            (960, 100, 62),
            (1200, 30, 64)
        ]
    );
    assert_eq!(status(&app), "Quantized 5 notes");
    let steps = undo_all(&mut app);
    assert_eq!((steps, pattern_notes(&app)), (1, before));
    press(&mut app, "ctrl-r");
    press(&mut app, "Q");
    assert_eq!(status(&app), "Already on the grid");
}

#[test]
fn q_leaves_the_overlaps_of_pitches_that_did_not_move() {
    let still = [(0, 960, 62), (240, 240, 62)];
    let mut app = roll_app(vec![
        note(1, 0, 960, 62),
        note(2, 240, 240, 62),
        note(3, 10, 100, 60),
    ]);
    press(&mut app, "Q");
    assert_eq!(pattern_notes(&app), [(0, 100, 60), still[0], still[1]]);
}

#[test]
fn q_keeps_the_louder_of_two_notes_that_land_together() {
    let loud = Note {
        velocity: 120,
        ..note(2, 250, 100, 60)
    };
    let mut app = roll_app(vec![note(1, 230, 100, 60), loud]);
    press(&mut app, "Q");
    let notes = &app.edited_pattern().unwrap().notes;
    let kept: Vec<_> = notes.iter().map(|n| (n.start, n.velocity)).collect();
    assert_eq!(kept, [(240, 120)]);
    assert_eq!(status(&app), "Quantized 2 notes, 1 merged");
    let steps = undo_all(&mut app);
    assert_eq!((steps, pattern_notes(&app).len()), (1, 2));
}

#[test]
fn q_on_a_selection_moves_only_it_but_respects_the_rest() {
    let mut app = roll_app(vec![
        note(1, 10, 100, 60),
        note(2, 1000, 100, 60),
        note(3, 0, 600, 62),
        note(4, 250, 100, 62),
    ]);
    app.ui.roll.cursor_tick = 240;
    app.ui.roll.cursor_pitch = 62;
    press(&mut app, "v");
    press(&mut app, "Q");
    assert_eq!(
        pattern_notes(&app),
        [(0, 240, 62), (10, 100, 60), (240, 100, 62), (1000, 100, 60)]
    );
    assert_eq!(app.ui.mode, Mode::Visual, "the selection stays");
    assert_eq!(app.selected_notes().len(), 1);
}

#[test]
fn q_uses_a_triplet_snap_and_leaves_hidden_drum_notes() {
    let mut app = drum_app(vec![note(1, 150, 80, 36), note(2, 150, 80, 90)]);
    press(&mut app, ",");
    assert_eq!(app.ui.roll.snap_ticks(), 160);
    press(&mut app, "Q");
    assert_eq!(pattern_notes(&app), [(150, 80, 90), (160, 80, 36)]);
}
