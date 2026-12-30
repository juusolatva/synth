//! The piano roll's windowed view model and the explicit edited track.

use project::ids::{PatternId, Slot, TrackId};
use project::model::Pattern;

use super::{app_with_notes, note, press};
use crate::{App, default_song};

#[test]
fn roll_view_windows_notes_to_visible_range() {
    // 20 columns of 120 ticks show ticks 0..2400.
    let app = app_with_notes(
        vec![
            note(1, 0, 240, 60),
            note(2, 2160, 240, 60),
            note(3, 2400, 240, 60),
            note(4, 3600, 240, 60),
        ],
        20,
    );
    let view = app.view().roll;
    assert_eq!(
        (view.scroll_tick, view.cols, view.ticks_per_col),
        (0, 20, 120)
    );
    let cols: Vec<u16> = view.notes.iter().map(|n| n.col).collect();
    assert_eq!(cols, [0, 18], "the notes at 2400 and 3600 are outside");
    assert_eq!(
        view.notes[0].width_cols, 2,
        "a 1/16 note is two columns wide"
    );
}

/// For a frontend that draws finer than a column.
#[test]
fn roll_view_has_exact_note_ends_and_playhead() {
    let notes = vec![note(1, 30, 100, 60), note(2, 2160, 1000, 60)];
    let kept = app_with_notes(notes, 20);
    let ends: Vec<_> = kept.view().roll.notes.iter().map(|n| n.end_ticks).collect();
    assert_eq!(ends, [130, 3160], "also past the window's edge");

    let (mut app, mut engine) = super::running(kept.project.clone());
    app.ui.viewport.roll_cols = 20;
    press(&mut app, "space");
    let mut between = 0;
    for ms in 1..=20 {
        super::render(&mut engine, 1_111);
        app.tick(ms * 20);
        let roll = app.view().roll;
        let col = roll.playhead_tick.map(|tick| {
            let ticks = tick - roll.scroll_tick;
            between += u32::from(ticks % roll.ticks_per_col != 0);
            u16::try_from(ticks / roll.ticks_per_col).unwrap()
        });
        assert_eq!(col, roll.playhead_col);
        assert!(col.is_some());
    }
    assert!(between > 0, "never between two columns");
}

#[test]
fn roll_view_ignores_notes_past_the_pattern_end() {
    let app = app_with_notes(vec![note(1, 15_360, 240, 60), note(2, 0, 240, 60)], 255);
    let view = app.view().roll;
    assert_eq!(view.length_ticks, 15_360);
    assert_eq!(view.notes.len(), 1, "a note at the pattern end never plays");
}

#[test]
fn roll_view_marks_cut_notes() {
    let mut app = app_with_notes(
        vec![
            note(1, 0, 4800, 60),
            note(2, 1200, 600, 61),
            note(3, 2000, 960, 62),
        ],
        20,
    );
    let flags = |app: &App| -> Vec<(u16, bool, bool)> {
        let view = app.view().roll;
        view.notes
            .iter()
            .map(|n| (n.col, n.cut_left, n.cut_right))
            .collect()
    };
    assert_eq!(
        flags(&app),
        [(0, false, true), (10, false, false), (16, false, true)]
    );
    // Moving the cursor far right scrolls the window: the long note now
    // starts before its left edge.
    for _ in 0..4 {
        press(&mut app, "L");
    }
    let view = app.view().roll;
    assert!(view.scroll_tick > 0, "the view followed the cursor");
    assert!(
        view.notes.iter().all(|n| n.col + n.width_cols > 0),
        "every note shown touches the window"
    );
    // Scrolled into the middle of the long note, it starts before the edge.
    app.ui.roll.scroll_tick = 1200;
    let view = app.view().roll;
    let long = view
        .notes
        .iter()
        .find(|n| n.pitch == 60)
        .expect("the long note");
    assert!(long.cut_left && long.cut_right, "{long:?}");
}

/// Two tracks: slot 0 plays pattern 1, slot 1 plays pattern 9. Returns the
/// app and the two track ids.
fn two_track_app(second_also_plays_first: bool) -> (App, TrackId, TrackId) {
    let mut p = default_song();
    let mut second = Pattern {
        id: PatternId(9),
        name: "Second".into(),
        ..p.patterns[0].clone()
    };
    second.length = 1920;
    p.patterns.push(second);
    let mut track = p.tracks[0].clone();
    track.id = TrackId(77);
    track.slot = Slot(1);
    for clip in &mut track.clips {
        clip.pattern = PatternId(9);
    }
    if second_also_plays_first {
        let mut extra = p.tracks[0].clips[0].clone();
        extra.start += 3840 * 4;
        track.clips.push(extra);
    }
    let first = p.tracks[0].id;
    p.tracks.push(track);
    (App::recording(p), first, TrackId(77))
}

#[test]
fn cycle_pattern_rederives_track() {
    let (mut app, first, second) = two_track_app(false);
    assert_eq!(
        app.ui.track, None,
        "nothing explicit before a pattern change"
    );
    assert_eq!(app.edited_track().map(|t| t.id), Some(first));
    press(&mut app, "}");
    assert_eq!(app.ui.track, Some(second), "the owner of pattern 9");
    assert_eq!(app.edited_track().map(|t| t.id), Some(second));
    press(&mut app, "}");
    assert_eq!(app.ui.track, Some(first), "the owner of pattern 1");
    assert_eq!(app.edited_track().map(|t| t.id), Some(first));
}

#[test]
fn cycle_pattern_keeps_the_current_track_when_it_plays_the_new_pattern() {
    let (mut app, first, second) = two_track_app(true);
    press(&mut app, "}");
    assert_eq!(app.ui.track, Some(second));
    press(&mut app, "}");
    assert_eq!(
        app.ui.track,
        Some(second),
        "slot 1 also plays pattern 1, so the edited track stays"
    );
    assert_ne!(app.ui.track, Some(first));
}

#[test]
fn a_removed_track_is_dropped_from_the_ui() {
    let (mut app, _, second) = two_track_app(false);
    press(&mut app, "}");
    assert_eq!(app.ui.track, Some(second));
    app.project.tracks.retain(|t| t.id != second);
    app.revalidate_ui();
    assert_eq!(app.ui.track, None);
}

#[test]
fn a_scrolled_away_cursor_and_selection_have_no_columns() {
    let mut app = app_with_notes(vec![note(1, 0, 240, 60)], 40);
    app.ui.roll.cursor_pitch = 60;
    press(&mut app, "v");
    let view = app.view().roll;
    assert_eq!(view.cursor.col, Some(0));
    assert!(view.selection.is_some());
    // The window moves on, the cursor and the anchor stay.
    app.ui.roll.scroll_tick = 1200;
    let view = app.view().roll;
    assert_eq!(view.cursor.col, None, "no cursor at column 0");
    assert_eq!(view.selection, None, "no stripe at column 0");
}
