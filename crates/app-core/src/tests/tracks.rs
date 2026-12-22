//! Track, pattern and placement commands (`:track`, `:newpat`, `:clone`,
//! `:deltrack`, `:name`, `:trackname`).

use engine::Command;
use project::edit::Edit;
use project::ids::{MAX_TRACKS, PatternId, Slot, TrackId};
use project::model::{Clip, Project};

use super::mirror::{mirror, settle};
use super::{press, sent, type_command};
use crate::command_line::{CommandLine, parse};
use crate::track_ops::Placement;
use crate::{App, default_song};

/// The names of the commands sent since the `from`th, without batch markers.
pub(super) fn names_since(app: &App, from: usize) -> Vec<String> {
    sent(app)[from..]
        .iter()
        .filter(|c| !matches!(c, Command::BatchBegin | Command::BatchEnd))
        .map(|c| {
            let text = format!("{c:?}");
            text.split(['(', ' ', '{']).next().unwrap_or("").to_owned()
        })
        .collect()
}

fn slots(project: &Project) -> Vec<u8> {
    project.tracks.iter().map(|t| t.slot.0).collect()
}

#[test]
fn new_track_adds_patch_track_and_strip_in_one_undo() {
    let mut app = App::recording(default_song());
    let before = app.project.clone();
    type_command(&mut app, "track");
    let counts = (app.project.tracks.len(), app.project.patches.len());
    assert_eq!(counts, (2, 2), "a track and its own copy of Init");
    let track = &app.project.tracks[1];
    assert_eq!(track.name, "Track 2");
    assert_eq!(app.ui.track, Some(track.id));
    let ui = (app.ui.arr.row, app.history.undo_len());
    assert_eq!(ui, (1, 1), "row on the new track, one undo step");
    press(&mut app, "u");
    assert_eq!(app.project, before);
    let ui = (app.ui.arr.row, app.history.undo_len());
    assert_eq!(ui, (0, 0), "the row is clamped after undo");
}

#[test]
fn new_track_picks_a_free_slot() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "track");
    type_command(&mut app, "track");
    assert_eq!(slots(&app.project), [0, 1, 2]);
    // Slots are not shifted by removing the middle track: the next track
    // takes the freed one.
    app.ui.track = Some(app.project.tracks[1].id);
    type_command(&mut app, "deltrack");
    assert_eq!(slots(&app.project), [0, 2]);
    type_command(&mut app, "track");
    assert_eq!(slots(&app.project), [0, 2, 1]);
    assert_eq!(app.project.tracks[2].slot, Slot(1));
}

#[test]
fn new_track_gets_a_different_colour() {
    let mut app = App::recording(default_song());
    for _ in 0..9 {
        type_command(&mut app, "track");
    }
    let colors: Vec<u8> = app.project.tracks.iter().map(|t| t.color).collect();
    assert_eq!(colors, [0, 1, 2, 3, 4, 5, 6, 7, 0, 1]);
}

#[test]
fn new_track_with_all_slots_used_reports_error() {
    let mut app = App::recording(default_song());
    for _ in 1..MAX_TRACKS {
        type_command(&mut app, "track");
    }
    assert_eq!(app.project.tracks.len(), MAX_TRACKS);
    let undo = app.history.undo_len();
    type_command(&mut app, "track");
    assert_eq!(app.project.tracks.len(), MAX_TRACKS);
    assert_eq!(app.history.undo_len(), undo);
    assert_eq!(
        app.view().status_message.as_deref(),
        Some("No free track slot (64 max)")
    );
}

#[test]
fn new_track_translates_to_add_strip_batch() {
    let mut app = App::recording(default_song());
    let from = sent(&app).len();
    type_command(&mut app, "track");
    assert_eq!(
        names_since(&app, from),
        [
            "AddStrip",
            "SetInstrument",
            "SetPatch",
            "SetRouting",
            "SetScore"
        ]
    );
}

#[test]
fn four_tracks_by_commands_undo_one_by_one_on_a_mirrored_engine() {
    let mut app = App::mirrored(default_song());
    for _ in 0..3 {
        type_command(&mut app, "track");
    }
    settle(&mut app);
    let strips = |app: &mut App| {
        mirror(app)
            .engine
            .mixer_state()
            .tracks
            .iter()
            .filter(|t| t.is_some())
            .count()
    };
    assert_eq!(strips(&mut app), 4);
    for left in (1..4).rev() {
        press(&mut app, "u");
        settle(&mut app);
        assert_eq!(strips(&mut app), left);
    }
    assert_eq!(app.history.undo_len(), 0);
    assert_eq!(app.project, default_song());
}

#[test]
fn newpat_names_are_unique() {
    let mut app = App::recording(default_song());
    for bar in [4, 8] {
        app.ui.arr.cursor_tick = bar * app.bar_ticks();
        type_command(&mut app, "newpat");
    }
    let names: Vec<&str> = app
        .project
        .patterns
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(names, ["Pattern 1", "Pattern 2", "Pattern 3"]);
    // A freed number is used first.
    app.ui.pattern = Some(app.project.patterns[0].id);
    type_command(&mut app, "name Other");
    app.ui.arr.cursor_tick = 12 * app.bar_ticks();
    type_command(&mut app, "newpat");
    assert_eq!(app.project.patterns[3].name, "Pattern 1");
}

#[test]
fn new_pattern_and_clip_is_one_undo_step() {
    let mut app = App::recording(default_song());
    let before = app.project.clone();
    app.ui.arr.cursor_tick = 4 * app.bar_ticks();
    type_command(&mut app, "newpat 2");
    let bar = app.bar_ticks();
    assert_eq!(app.history.undo_len(), 1);
    let track = &app.project.tracks[0];
    let clip = track.clips.last().unwrap();
    assert_eq!((clip.start, clip.length), (4 * bar, 2 * bar));
    assert_eq!(app.project.patterns[1].length, 2 * bar);
    assert_eq!(app.ui.pattern, Some(app.project.patterns[1].id));
    press(&mut app, "u");
    assert_eq!(app.project, before);
}

#[test]
fn newpat_defaults_to_the_current_pattern_bars() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "bars 2");
    app.ui.arr.cursor_tick = 4 * app.bar_ticks();
    type_command(&mut app, "newpat");
    assert_eq!(app.project.patterns[1].length, 2 * app.bar_ticks());
    let mut app = App::recording(default_song());
    app.ui.pattern = None;
    app.ui.arr.cursor_tick = 4 * app.bar_ticks();
    type_command(&mut app, "newpat");
    assert_eq!(app.project.patterns[1].length, 4 * app.bar_ticks());
}

#[test]
fn newpat_sends_only_a_score_to_the_engine() {
    let mut app = App::recording(default_song());
    app.ui.arr.cursor_tick = 4 * app.bar_ticks();
    let from = sent(&app).len();
    type_command(&mut app, "newpat");
    assert_eq!(names_since(&app, from), ["SetScore"]);
}

#[test]
fn place_clip_truncates_to_gap_and_reports_no_room() {
    let mut app = App::recording(default_song());
    let (bar, track) = (app.bar_ticks(), app.project.tracks[0].id);
    let pattern = app.project.patterns[0].id;
    // The default 4-bar clip, a quarter-bar clip at bar 4.5 and a bar at bar 6.
    for (start, length) in [(4 * bar + bar / 2, bar / 4), (6 * bar, bar)] {
        let id = project::ids::ClipId(app.project.alloc_session_id());
        let clip = Clip {
            id,
            pattern,
            start,
            length,
            ..Clip::default()
        };
        assert!(app.edit("Add clip", Edit::AddClip { track, clip }, None));
    }
    let cut = place(&mut app, track, pattern, 10 * bar).unwrap();
    assert_eq!((cut.start, cut.length), (10 * bar, 4 * bar), "free space");
    let refused: Vec<String> = [2, 6, 4]
        .iter()
        .map(|&b| place(&mut app, track, pattern, b * bar).unwrap_err())
        .collect();
    assert_eq!(refused, ["No room for a clip here"; 3]);
    assert_eq!(app.project.tracks[0].clips.len(), 3);
    let gap = place(&mut app, track, pattern, 5 * bar).unwrap();
    assert_eq!((gap.start, gap.length), (5 * bar, bar), "cut to the gap");
}

fn place(app: &mut App, track: TrackId, pattern: PatternId, start: i64) -> Result<Clip, String> {
    let pattern_length = app.project.patterns[0].length;
    app.place_clip(Placement {
        track,
        pattern,
        pattern_length,
        start,
    })
}

#[test]
fn rename_pattern_is_undoable() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "name Verse A");
    assert_eq!(app.project.patterns[0].name, "Verse A");
    assert_eq!(app.project.patterns[0].length, 4 * app.bar_ticks());
    press(&mut app, "u");
    assert_eq!(app.project.patterns[0].name, "Pattern 1");
}

#[test]
fn rename_track_is_undoable() {
    let mut app = App::recording(default_song());
    let before = app.project.clone();
    type_command(&mut app, "trackname Bass");
    assert_eq!(app.project.tracks[0].name, "Bass");
    press(&mut app, "u");
    assert_eq!(app.project, before);
}

#[test]
fn edited_track_prefers_ui_track() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "track");
    let (first, second) = (app.project.tracks[0].id, app.project.tracks[1].id);
    assert_eq!(app.edited_track().map(|t| t.id), Some(second));
    app.ui.track = Some(first);
    assert_eq!(app.edited_track().map(|t| t.id), Some(first));
    app.ui.track = None;
    assert_eq!(
        app.edited_track().map(|t| t.id),
        Some(first),
        "derived: the pattern's owner"
    );
}

#[test]
fn deltrack_refuses_last_track() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "deltrack");
    assert_eq!(app.project.tracks.len(), 1);
    assert_eq!(app.history.undo_len(), 0);
    assert_eq!(
        app.view().status_message.as_deref(),
        Some("Cannot delete the last track")
    );
}

#[test]
fn deltrack_undo_restores_clips() {
    let mut app = App::recording(default_song());
    let before = app.project.clone();
    type_command(&mut app, "track");
    let added = app.project.clone();
    app.ui.track = Some(app.project.tracks[0].id);
    type_command(&mut app, "deltrack");
    assert_eq!(app.project.tracks.len(), 1);
    assert_eq!(app.ui.track, None);
    press(&mut app, "u");
    assert_eq!(app.project, added);
    assert_eq!(app.project.tracks[0].clips.len(), 1, "the clip is back");
    assert_ne!(app.project, before);
}

#[test]
fn clone_pattern_copies_notes_with_fresh_ids() {
    let mut app = App::recording(default_song());
    press(&mut app, "enter");
    press(&mut app, "l");
    press(&mut app, "enter");
    let from = sent(&app).len();
    type_command(&mut app, "clone");
    assert_eq!(
        names_since(&app, from),
        Vec::<String>::new(),
        "nothing for the engine"
    );
    let (a, b) = (&app.project.patterns[0], &app.project.patterns[1]);
    assert_eq!((b.name.as_str(), a.notes.len()), ("Pattern 2", 2));
    assert_eq!(a.notes, b.notes, "content equality ignores ids");
    let fresh = a.notes.iter().all(|n| b.notes.iter().all(|m| m.id != n.id));
    assert!(fresh, "every cloned note has a new id");
    assert_eq!(app.ui.pattern, Some(b.id));
    press(&mut app, "u");
    assert_eq!(app.project.patterns.len(), 1);
}

#[test]
fn command_line_parses_new_commands() {
    let ok = |text: &str| parse(text).unwrap();
    assert_eq!(ok("track"), Some(CommandLine::Track));
    assert_eq!(ok("newpat"), Some(CommandLine::NewPattern(None)));
    assert_eq!(ok("newpat 8"), Some(CommandLine::NewPattern(Some(8))));
    let others = [
        ("clone", CommandLine::ClonePattern),
        ("deltrack", CommandLine::DeleteTrack),
        ("name Verse 2", CommandLine::Name("Verse 2".to_owned())),
        ("trackname Lead", CommandLine::TrackName("Lead".to_owned())),
    ];
    for (text, expected) in others {
        assert_eq!(ok(text), Some(expected), "{text}");
    }
    for bad in [
        "track now",
        "newpat 0",
        "newpat 65",
        "newpat x",
        "name",
        "trackname",
        "deltrack 1",
    ] {
        assert!(parse(bad).is_err(), "{bad}");
    }
}

#[test]
fn deltrack_on_the_arrangement_deletes_the_highlighted_row() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "track");
    let (first, second) = (app.project.tracks[0].id, app.project.tracks[1].id);
    // The edited pattern's only clip is on track 2; row 0 is highlighted.
    app.project.tracks[0].clips.clear();
    let clip = default_song().tracks.remove(0).clips.remove(0);
    app.project.tracks[1].clips.push(clip);
    app.ui.track = None;
    app.ui.arr.row = 0;
    press(&mut app, "1");
    assert_eq!(app.ui.track, Some(first), "entering syncs to the row");
    type_command(&mut app, "deltrack");
    let ids: Vec<_> = app.project.tracks.iter().map(|t| t.id).collect();
    assert_eq!(ids, [second], "the highlighted track went, not the clip's");
    assert_eq!(app.ui.track, Some(second), "the row and the track agree");
    press(&mut app, "u");
    assert_eq!((app.ui.arr.row, app.ui.track), (0, Some(first)));
}

/// A second track whose first `n` inserts are compressors keyed by track 0.
fn app_with_keyed_track(n: usize) -> App {
    use project::ids::StripId;
    use project::model::{EffectKind, InsertModel, SidechainModel};
    let mut app = App::recording(default_song());
    type_command(&mut app, "track");
    let source = app.project.tracks[0].id;
    let target = StripId::Track(app.project.tracks[1].id);
    for index in 0..n {
        let insert = InsertModel {
            kind: EffectKind::Compressor,
            sidechain: Some(SidechainModel {
                track: source,
                ..SidechainModel::default()
            }),
            ..InsertModel::default()
        };
        let edit = Edit::AddInsert {
            target,
            index,
            insert,
        };
        assert!(app.edit("Add compressor", edit, None));
    }
    app.ui.track = Some(source);
    app
}

#[test]
fn delete_source_track_clears_keys_and_undo_restores() {
    let mut app = app_with_keyed_track(2);
    let before = app.project.clone();
    let steps = app.history.undo_len();
    type_command(&mut app, "deltrack");
    assert_eq!(app.project.tracks.len(), 1);
    let inserts = &app.project.tracks[0].strip.inserts;
    assert!(
        inserts.iter().all(|i| i.sidechain.is_none()),
        "keys cleared"
    );
    assert_eq!(inserts.len(), 2, "the compressors stay");
    assert_eq!(app.history.undo_len(), steps + 1, "one undo step");
    press(&mut app, "u");
    assert_eq!(app.project, before);
    let source = app.project.tracks[0].id;
    assert_eq!(
        app.project.sidechain_users(source).len(),
        2,
        "keys are back"
    );
    press(&mut app, "ctrl-r");
    assert_eq!(app.project.tracks.len(), 1);
}

#[test]
fn delete_track_status_reports_cleared_keys() {
    for (keys, want) in [
        (1, Some("Track deleted, 1 sidechain key cleared")),
        (2, Some("Track deleted, 2 sidechain keys cleared")),
        (0, None),
    ] {
        let mut app = app_with_keyed_track(keys);
        type_command(&mut app, "deltrack");
        assert_eq!(app.project.tracks.len(), 1);
        assert_eq!(app.view().status_message.as_deref(), want, "{keys} keys");
    }
}
