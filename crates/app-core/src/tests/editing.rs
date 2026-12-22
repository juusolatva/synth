//! Note and song edits: steps, velocity, tempo, pattern length.

use engine::Command;
use project::edit::Edit;

use super::{last_score, note_pitches, press, sent, steps, type_command};
use crate::{App, default_song};

/// Lengths of the edited pattern, its first clip and the score's loop.
fn length_summary(app: &App) -> (i64, i64, Option<(i64, i64)>) {
    (
        app.edited_pattern().unwrap().length,
        app.project.tracks[0].clips[0].length,
        last_score(app).unwrap().loop_region,
    )
}

#[test]
fn toggling_a_step_sends_one_batch_with_the_note_in_the_score() {
    let mut app = App::recording(default_song());
    let before = sent(&app).len();
    press(&mut app, "enter");
    let new = &sent(&app)[before..];
    // The edit has one command, so it is not wrapped in a batch.
    assert!(matches!(new[0], Command::SetScore(_)));
    // Stopped, so the step is auditioned.
    assert_eq!(
        new[1],
        Command::NoteOn {
            track: 0,
            pitch: 60,
            vel: 100
        }
    );
    let events = &last_score(&app).unwrap().tracks[0].as_ref().unwrap().events;
    assert_eq!(
        events
            .iter()
            .map(|e| (e.tick, e.pitch, e.velocity, e.len_ticks))
            .collect::<Vec<_>>(),
        [(0, 60, 100, 240)]
    );
    assert_eq!(
        (app.is_dirty(), app.view().title.ends_with('*')),
        (true, true),
        "(dirty, title starred)"
    );
}

#[test]
fn toggling_again_removes_the_note_and_undo_redo_follow() {
    let mut app = App::recording(default_song());
    press(&mut app, "l");
    press(&mut app, "enter");
    assert_eq!(note_pitches(&app), [(240, 60, 100)]);
    press(&mut app, "enter");
    assert!(note_pitches(&app).is_empty());
    press(&mut app, "u");
    assert_eq!(note_pitches(&app), [(240, 60, 100)]);
    press(&mut app, "u");
    assert!(note_pitches(&app).is_empty());
    assert!(
        last_score(&app).unwrap().tracks[0]
            .as_ref()
            .unwrap()
            .events
            .is_empty()
    );
    press(&mut app, "u");
    assert_eq!(
        app.view().status_message.as_deref(),
        Some("Nothing to undo")
    );
    press(&mut app, "ctrl-r");
    assert_eq!(note_pitches(&app), [(240, 60, 100)]);
    assert_eq!(
        last_score(&app).unwrap().tracks[0]
            .as_ref()
            .unwrap()
            .events
            .len(),
        1
    );
    press(&mut app, "ctrl-r");
    press(&mut app, "ctrl-r");
    assert_eq!(
        app.view().status_message.as_deref(),
        Some("Nothing to redo")
    );
}

#[test]
fn delete_removes_the_note_at_the_cursor() {
    let mut app = App::recording(default_song());
    press(&mut app, "x");
    assert_eq!(app.view().status_message.as_deref(), Some("No note here"));
    press(&mut app, "enter");
    press(&mut app, "x");
    assert!(note_pitches(&app).is_empty());
    press(&mut app, "enter");
    press(&mut app, "backspace");
    assert!(note_pitches(&app).is_empty());
    press(&mut app, "enter");
    press(&mut app, "delete");
    assert!(
        note_pitches(&app).is_empty(),
        "Delete deletes like Backspace"
    );
}

#[test]
fn velocity_keys_clamp_and_coalesce_into_one_undo_step() {
    let mut app = App::recording(default_song());
    press(&mut app, "enter");
    app.tick(10_000);
    for i in 1..=5 {
        app.tick(10_000 + i * 100); // a held key repeats within 500 ms
        press(&mut app, "]");
    }
    assert_eq!(
        note_pitches(&app),
        [(0, 60, 127)],
        "100 + 5*8 clamps at 127"
    );
    assert_eq!(app.view().roll.cursor.note_velocity, Some(127));
    press(&mut app, "u");
    assert_eq!(
        note_pitches(&app),
        [(0, 60, 100)],
        "one step undoes the whole run"
    );
    press(&mut app, "ctrl-r");
    assert_eq!(note_pitches(&app), [(0, 60, 127)]);
    // A pause longer than 500 ms starts a new step.
    app.tick(20_000);
    press(&mut app, "[");
    app.tick(20_800);
    press(&mut app, "[");
    press(&mut app, "u");
    assert_eq!(note_pitches(&app), [(0, 60, 119)]);
    press(&mut app, "u");
    assert_eq!(note_pitches(&app), [(0, 60, 127)]);
}

#[test]
fn velocity_on_an_empty_step_does_nothing() {
    let mut app = App::recording(default_song());
    press(&mut app, "]");
    assert_eq!(app.view().status_message.as_deref(), Some("No note here"));
    assert!(!app.is_dirty());
}

#[test]
fn a_failed_edit_is_reported_and_changes_nothing() {
    let mut app = App::new();
    let before = app.project.clone();
    let ok = app.edit(
        "Remove note",
        Edit::RemoveNote {
            pattern: project::ids::PatternId(1),
            id: project::ids::NoteId(999),
        },
        None,
    );
    let message = app.view().status_message.unwrap();
    assert_eq!(
        (ok, app.project == before, app.is_dirty()),
        (false, true, false),
        "(edit accepted, project unchanged, dirty): {message}"
    );
    assert!(message.starts_with("Remove note:"), "{message}");
}

#[test]
fn bpm_command_sets_one_tempo_point() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "bpm 140");
    assert_eq!(
        (
            app.project.timing.tempo.len(),
            app.project.timing.tempo[0].bpm,
            last_score(&app).unwrap().tempo[0].bpm,
            app.view().transport.bpm
        ),
        (1, 140.0, 140.0, 140.0),
        "(points, project bpm, score bpm, view bpm)"
    );
    type_command(&mut app, "bpm 5000");
    assert_eq!(app.project.timing.tempo[0].bpm, 999.0);
    type_command(&mut app, "bpm 1");
    assert_eq!(app.project.timing.tempo[0].bpm, 20.0);
    type_command(&mut app, "bpm abc");
    assert_eq!(
        app.view().status_message.as_deref(),
        Some("usage: bpm NUMBER")
    );
    press(&mut app, "u");
    assert_eq!(app.project.timing.tempo[0].bpm, 999.0);
}

#[test]
fn bpm_command_keeps_the_later_tempo_points() {
    let mut project = default_song();
    let later = project::model::TempoPoint {
        tick: 3840,
        bpm: 150.0,
    };
    project.timing.tempo.push(later);
    let mut app = App::recording(project);
    let before = app.project.timing.tempo.clone();
    type_command(&mut app, "bpm 90");
    assert_eq!(
        app.project.timing.tempo,
        [project::model::TempoPoint { tick: 0, bpm: 90.0 }, later]
    );
    press(&mut app, "u");
    assert_eq!(app.project.timing.tempo, before);
}

#[test]
fn bars_resizes_the_pattern_its_clip_and_the_loop_in_one_undo_step() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "bars 8");
    let bar = 3840;
    assert_eq!(
        length_summary(&app),
        (8 * bar, 8 * bar, Some((0, 8 * bar))),
        "(pattern, clip, score loop)"
    );
    assert_eq!((steps(&app), app.is_dirty()), (128, true));
    press(&mut app, "u");
    assert_eq!(
        length_summary(&app),
        (4 * bar, 4 * bar, Some((0, 4 * bar))),
        "(pattern, clip, score loop)"
    );
}

#[test]
fn shortening_keeps_notes_past_the_end_and_clamps_the_cursor() {
    let mut app = App::recording(default_song());
    for _ in 0..3 {
        press(&mut app, "L"); // step 48, in bar 4
    }
    press(&mut app, "enter");
    type_command(&mut app, "bars 2");
    assert_eq!(steps(&app), 32);
    assert_eq!(
        app.ui.roll.cursor_tick, 7440,
        "clamped into the shorter pattern"
    );
    assert_eq!(
        app.edited_pattern().unwrap().notes.len(),
        1,
        "the note is kept"
    );
    let score = last_score(&app).unwrap();
    let events = &score.tracks[0].as_ref().unwrap().events;
    assert!(events.is_empty(), "but it no longer plays: {events:?}");
    type_command(&mut app, "bars 4");
    let events = &last_score(&app).unwrap().tracks[0].as_ref().unwrap().events;
    assert_eq!(events.len(), 1, "lengthening again brings it back");
}

#[test]
fn bars_leaves_other_clips_and_loops_alone_and_skips_overlapping_ones() {
    // A clip that does not span the whole pattern keeps its length, and a loop
    // that is not the clip's span stays.
    let mut p = default_song();
    p.tracks[0].clips[0].length = 3840;
    p.loop_region = Some(project::model::LoopRegion { start: 0, end: 960 });
    let mut app = App::recording(p);
    type_command(&mut app, "bars 2");
    assert_eq!(app.edited_pattern().unwrap().length, 7680);
    assert_eq!(app.project.tracks[0].clips[0].length, 3840);
    assert_eq!(
        app.project.loop_region.map(|l| (l.start, l.end)),
        Some((0, 960))
    );
    // Same length: nothing to do.
    type_command(&mut app, "bars 2");
    assert_eq!(
        app.view().status_message.as_deref(),
        Some("The pattern is already 2 bars")
    );
    // A clip that cannot grow into the next one stays; the rest follows.
    let mut p = default_song();
    let mut next = p.tracks[0].clips[0].clone();
    next.id = project::ids::ClipId(p.alloc_session_id());
    next.start = 4 * 3840;
    p.tracks[0].clips.push(next);
    let mut app = App::recording(p);
    type_command(&mut app, "bars 5");
    let lengths: Vec<_> = app.project.tracks[0]
        .clips
        .iter()
        .map(|c| c.length)
        .collect();
    assert_eq!(app.edited_pattern().unwrap().length, 5 * 3840);
    assert_eq!(lengths, [4 * 3840, 5 * 3840]);
    let status = app.view().status_message.unwrap_or_default();
    assert!(status.contains("1 clips not extended"), "{status}");
    assert!(app.is_dirty());
}
