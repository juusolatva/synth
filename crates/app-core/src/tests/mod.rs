//! App-level tests, by topic, plus the shared helpers they use. `gaps` holds
//! the corner cases and `mirror` the engine-mirror property test.

mod arr_clips;
mod arrangement;
mod audio;
mod audition;
mod automation_edit;
mod automation_make;
mod automation_panel;
mod autosave;
mod autosave_sessions;
mod chain;
mod channel_audio;
mod channel_page;
mod channel_sessions;
mod channel_song;
mod choke;
mod command_line;
mod compose_song;
mod crash;
mod depth_params;
mod drum_grid;
mod drum_grid_edges;
mod drum_song;
mod editing;
mod export;
mod fake_backend;
mod file_ops;
mod fine_hits;
mod fine_mouse;
mod gaps;
mod gestures;
mod help;
mod hit;
mod insert;
mod instrument;
mod instrument_scroll;
mod instrument_view;
mod kit_ops;
mod lane_actions;
mod lane_hold;
mod live_edit;
mod live_sessions;
mod midi;
mod mirror;
mod mirror_arr;
mod mirror_auto;
mod mirror_channels;
mod mirror_kit;
mod mirror_mixer_fx;
mod mirror_mixer_screen;
mod mirror_patch_param;
mod mirror_roll;
mod mixer_actions;
mod mixer_inserts;
mod mixer_meters;
mod mixer_repairs;
mod mixer_screen;
mod mixer_sends;
mod mixer_song;
mod mixer_view;
mod mod_page;
mod navigation;
mod overlays;
mod own_chains;
mod own_sounds;
mod param_list;
mod percussion_params;
mod piano;
mod piano_roll;
mod piano_sessions;
mod pointer;
mod pointer_arr;
mod pointer_auto;
mod pointer_channel;
mod pointer_instrument;
mod pointer_matrix;
mod pointer_mixer;
mod pointer_picker;
mod pointer_roll;
mod pointer_roll_drag;
mod preset_click;
mod preset_effects;
mod record;
mod record_sessions;
mod record_song;
mod recover;
mod recovery;
mod recovery_resume;
mod recovery_watchdog;
mod ride;
mod roll_edges;
mod roll_past_end;
mod roll_review;
mod roll_state;
mod status_errors;
mod string;
mod take;
mod take_place;
mod take_sessions;
mod tracks;
mod translate;
mod translate_channels;
mod translate_kit;
mod translate_patch_param;
mod transport;
mod velocity_lane;
mod wheel;

use std::path::PathBuf;

use engine::{Command, Engine, EngineConfig};
use project::compile::Score;

use crate::{App, KeyChord};

/// Renders `frames` frames of the engine offline.
pub(super) fn render(engine: &mut Engine, frames: usize) -> Vec<f32> {
    engine::offline::render(engine, frames, 256)
}

/// An app attached to a real in-process engine at 48 kHz.
pub(super) fn running(project: project::Project) -> (App, Engine) {
    let (engine, handle) = Engine::new(EngineConfig {
        sample_rate: 48_000,
    });
    (
        App::with_audio(project, None, handle, "test device".into()),
        engine,
    )
}

/// A fresh per-test directory's song path. The caller removes its parent.
pub(super) fn temp_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("synth-app-core-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("song.song.ron")
}

/// Removes the directory `temp_path` made for `path`.
pub(super) fn cleanup(path: &std::path::Path) {
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

/// The status line text, empty when there is none.
pub(super) fn status(app: &App) -> String {
    app.view().status_message.unwrap_or_default()
}

/// `(start, pitch, velocity)` of every note in the edited pattern.
pub(super) fn note_pitches(app: &App) -> Vec<(i64, u8, u8)> {
    app.edited_pattern()
        .unwrap()
        .notes
        .iter()
        .map(|n| (n.start, n.pitch, n.velocity))
        .collect()
}

/// A note of `length` ticks at `start` on `pitch`, velocity 90, id `id`.
pub(super) fn note(id: u64, start: i64, length: i64, pitch: u8) -> project::model::Note {
    project::model::Note {
        id: project::ids::NoteId(id),
        start,
        length,
        pitch,
        velocity: 90,
    }
}

/// The default song with a 4-bar pattern holding `notes` and a roll `roll_cols`
/// columns wide.
pub(super) fn app_with_notes(notes: Vec<project::model::Note>, roll_cols: u16) -> App {
    let mut p = crate::default_song();
    p.patterns[0].notes = notes;
    p.next_session_id = 1000; // above the ids the tests give their notes
    let mut app = App::with_project(p, None);
    app.set_viewport(crate::Viewport {
        roll_cols,
        ..crate::Viewport::default()
    });
    app
}

/// Snap cells (1/16 steps) in the edited pattern.
pub(super) fn steps(app: &App) -> i64 {
    let roll = app.view().roll;
    (roll.length_ticks + roll.snap_ticks - 1) / roll.snap_ticks
}

/// Presses a key given as a chord string.
pub(super) fn press(app: &mut App, chord: &str) {
    let chord: KeyChord = chord.parse().unwrap_or_else(|e| panic!("{chord}: {e}"));
    app.dispatch_key(chord);
}

/// Presses `chord` `times` times with the Mixer open on the master strip,
/// then returns to the screen the app was on. The master fader is edited
/// through the Mixer: `j` is -1 dB and `k` +1 dB.
pub(super) fn master_fader_keys(app: &mut App, chord: &str, times: usize) {
    let screen = app.ui.screen;
    press(app, "4");
    for _ in 0..80 {
        if app.ui.mixer.cursor == project::ids::StripId::Master {
            break;
        }
        press(app, "l");
    }
    for _ in 0..times {
        press(app, chord);
    }
    app.go_to(screen);
}

/// Types a command line: `:` then the text then Enter.
pub(super) fn type_command(app: &mut App, text: &str) {
    press(app, ":");
    for c in text.chars() {
        app.dispatch_key(KeyChord::char(c));
    }
    press(app, "enter");
}

/// The default song shrunk to a one-bar pattern, clip and loop, for tests that
/// count loop wraps in a short render.
pub(super) fn one_bar_song() -> project::Project {
    let mut p = crate::default_song();
    let bar = project::timing::bar_ticks(4, 4);
    p.patterns[0].length = bar;
    p.tracks[0].clips[0].length = bar;
    p.loop_region = Some(project::model::LoopRegion { start: 0, end: bar });
    p
}

pub(super) fn sent(app: &App) -> &[Command] {
    &app.recorder.as_ref().expect("a recording app").sent
}

/// The newest `SetScore` the engine was sent.
pub(super) fn last_score(app: &App) -> Option<&Score> {
    sent(app).iter().rev().find_map(|c| match c {
        Command::SetScore(s) => Some(&**s),
        _ => None,
    })
}

/// The newest patch the engine was sent, as `(track, patch)`: from a
/// `SetPatch` or from the instrument of a `SetInstrument`.
pub(super) fn last_patch(app: &App) -> Option<(u8, engine::synth::SynthPatch)> {
    sent(app).iter().rev().find_map(|c| match c {
        Command::SetPatch(p) => Some((p.track, p.patch)),
        Command::SetInstrument(i) => i.patch.map(|patch| (i.track, patch)),
        _ => None,
    })
}

/// The newest patch the engine was sent for `track` (`SetPatch` or
/// `SetInstrument`).
pub(super) fn last_instrument_patch(app: &App, track: u8) -> Option<engine::synth::SynthPatch> {
    sent(app).iter().rev().find_map(|c| match c {
        Command::SetPatch(p) if p.track == track => Some(p.patch),
        Command::SetInstrument(i) if i.track == track => i.patch,
        _ => None,
    })
}
