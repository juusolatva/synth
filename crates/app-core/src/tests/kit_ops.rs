//! Drum tracks from the keys (PLAN.md 6.4): the picker's instrument entries,
//! the current pad and the Instrument screen on a pad.

use engine::Command;
use project::edit::Edit;
use project::model::{InstrumentRef, LoopRegion};
use project::patch::{OscSpec, PatchSpec, Wave, presets};
use project::timing::bar_ticks;

use super::hit::{SIZES, body_of};
use super::pointer_arr::{down, up};
use super::pointer_instrument::{bar_at, row_at, set_inst_body};
use super::{press, sent, status, type_command};
use crate::{Action, App, Scope, Viewport, default_song};

pub(super) fn choose(app: &mut App, label: &str) {
    press(app, "p");
    let picker = app.view().picker.expect("picker");
    let at = picker.items.iter().position(|i| i == label).expect(label);
    for _ in 0..picker.items.len() {
        press(app, "k");
    }
    for _ in 0..at {
        press(app, "j");
    }
    press(app, "enter");
}

/// The default song with its one track (which has a clip) made a drum track.
fn kit_app() -> App {
    let mut app = App::recording(default_song());
    choose(&mut app, "Drum Kit");
    app
}

/// A kit app on the Instrument screen.
fn on_pads() -> App {
    let mut app = kit_app();
    press(&mut app, "3");
    app
}

fn pad_name(app: &App) -> String {
    app.view().patch_name
}

fn row_labels(app: &App) -> Vec<String> {
    let inst = app.view().instrument.expect("instrument screen");
    inst.rows.into_iter().map(|r| r.label).collect()
}

#[test]
fn drum_kit_on_a_track_with_clips_is_one_undo_step_and_adds_no_pattern() {
    let mut app = App::recording(default_song());
    let before = app.project.clone();
    choose(&mut app, "Drum Kit");
    assert!(app.project.tracks[0].instrument.is_kit());
    assert_eq!(app.project.patterns, before.patterns);
    assert_eq!(app.project.tracks[0].clips, before.tracks[0].clips);
    assert_eq!(app.view().kit_name.as_deref(), Some("Basic Kit"));
    assert_eq!(pad_name(&app), "Kick");
    assert_eq!(app.ui.roll.cursor_pitch, 36);
    assert!(
        sent(&app)
            .iter()
            .any(|c| matches!(c, Command::SetInstrument { .. }))
    );
    press(&mut app, "u");
    assert_eq!(app.project.tracks, before.tracks);
    assert_eq!(app.project.patches, before.patches);
    assert!(app.project.drum_kits.is_empty());
    assert_eq!(app.view().kit_name, None);
}

#[test]
fn drum_kit_on_a_track_without_clips_adds_a_drum_pattern_over_the_loop() {
    let mut song = default_song();
    // Not the four bars from the start that a song without a loop gets.
    let loop_region = LoopRegion {
        start: bar_ticks(4, 4),
        end: 3 * bar_ticks(4, 4),
    };
    song.loop_region = Some(loop_region);
    let mut app = App::recording(song);
    type_command(&mut app, "track");
    let before = app.project.clone();
    choose(&mut app, "Drum Kit");
    let track = &app.project.tracks[1];
    assert!(track.instrument.is_kit());
    let pattern = app.edited_pattern().expect("a pattern").clone();
    assert_eq!(
        (pattern.name.as_str(), pattern.length),
        ("Drums 1", bar_ticks(4, 4))
    );
    let [clip] = track.clips.as_slice() else {
        panic!("{:?}", track.clips);
    };
    assert_eq!(
        (clip.pattern, clip.start, clip.length),
        (
            pattern.id,
            loop_region.start,
            loop_region.end - loop_region.start
        )
    );
    let id = track.id;
    assert_eq!(app.edited_track().map(|t| t.id), Some(id));
    press(&mut app, "u");
    assert_eq!(app.project.tracks, before.tracks);
    assert_eq!(app.project.patterns, before.patterns);
    assert!(app.project.drum_kits.is_empty());
    // Redo goes back to the drum pattern, not the synth track's.
    press(&mut app, "ctrl-r");
    assert_eq!(app.edited_pattern().map(|p| p.id), Some(pattern.id));
    assert_eq!(app.edited_track().map(|t| t.id), Some(id));
}

#[test]
fn redo_from_a_screen_on_another_track_moves_to_the_drum_track() {
    // The Arrangement's highlighted row and the Mixer's cursor strip both
    // decide the edited track.
    for (screen, away) in [("1", "k"), ("4", "h")] {
        let mut app = App::recording(default_song());
        type_command(&mut app, "track");
        choose(&mut app, "Drum Kit");
        let (track, pattern) = (app.project.tracks[1].id, app.ui.pattern);
        press(&mut app, screen);
        press(&mut app, away);
        assert_ne!(app.edited_track().map(|t| t.id), Some(track), "{screen}");
        press(&mut app, "u");
        press(&mut app, "ctrl-r");
        assert_eq!(app.ui.pattern, pattern, "{screen}");
        assert_eq!(app.edited_track().map(|t| t.id), Some(track), "{screen}");
    }
}

#[test]
fn a_second_drum_track_gets_the_next_drum_pattern_name() {
    let mut app = App::recording(default_song());
    for _ in 0..2 {
        type_command(&mut app, "track");
        choose(&mut app, "Drum Kit");
    }
    let name = app.edited_pattern().map(|p| p.name.as_str());
    assert_eq!(name, Some("Drums 2"));
}

#[test]
fn the_picker_status_leaves_with_the_picker() {
    let mut app = kit_app();
    press(&mut app, "p");
    press(&mut app, "esc");
    assert_eq!(status(&app), "");
    choose(&mut app, "Snare");
    assert_eq!(status(&app), "");
    choose(&mut app, "Synth track");
    assert_eq!(status(&app), "");
}

#[test]
fn a_kit_song_starts_with_the_cursor_on_a_pad() {
    let mut song = kit_app().project.clone();
    for pattern in &mut song.patterns {
        pattern.notes.clear();
    }
    let app = App::recording(song);
    assert_eq!(app.ui.roll.cursor_pitch, 36);
}

#[test]
fn choosing_drum_kit_from_the_last_synth_row_selects_the_last_pad_row() {
    let mut app = App::recording(default_song());
    press(&mut app, "3");
    bottom_row(&mut app);
    choose(&mut app, "Drum Kit");
    assert_eq!(app.ui.instrument.row, app.edited_rows().count() - 1);
}

/// Gives the current pad's patch oscillators of these waves.
fn set_pad_waves(app: &mut App, waves: &[Wave]) {
    let mut patch = app.edited_patch_spec().expect("patch").clone();
    let osc = patch.oscs[0].clone();
    patch.oscs = waves
        .iter()
        .map(|&wave| OscSpec {
            wave,
            ..osc.clone()
        })
        .collect();
    assert!(app.edit("waves", Edit::SetPatch { patch }, None));
}

fn bottom_row(app: &mut App) {
    for _ in 0..200 {
        press(app, "j");
    }
}

#[test]
fn a_shorter_pad_list_keeps_a_row_selected_and_the_list_full() {
    let mut app = on_pads();
    app.set_viewport(Viewport {
        inst_rows: 10,
        ..Viewport::default()
    });
    set_pad_waves(&mut app, &[Wave::Sine]);
    press(&mut app, "K");
    set_pad_waves(&mut app, &[Wave::Sine, Wave::Square]);
    bottom_row(&mut app);
    for _ in 0..200 {
        app.dispatch(Action::ViewScrollDown);
    }
    let inst = app.view().instrument.expect("instrument");
    assert_eq!(inst.first, inst.rows.len() - 10);
    press(&mut app, "J");
    let inst = app.view().instrument.expect("instrument");
    assert_eq!(app.ui.instrument.row, app.edited_rows().count() - 1);
    assert_eq!(inst.first, inst.rows.len() - 10);
}

#[test]
fn the_wave_plot_of_a_pad_follows_the_selected_row() {
    let mut app = on_pads();
    set_pad_waves(&mut app, &[Wave::Sine, Wave::Square]);
    let first = app.view().instrument.expect("instrument").wave;
    for _ in 0..200 {
        let inst = app.view().instrument.expect("instrument");
        if inst.rows[inst.selected].label.starts_with("Osc 2") {
            assert_ne!(inst.wave.points, first.points);
            return;
        }
        press(&mut app, "j");
    }
    panic!("no Osc 2 row");
}

#[test]
fn without_a_loop_the_drum_clip_is_four_bars_from_the_start() {
    let mut song = default_song();
    song.loop_region = None;
    song.tracks[0].clips.clear();
    let mut app = App::recording(song);
    choose(&mut app, "Drum Kit");
    let clip = &app.project.tracks[0].clips[0];
    assert_eq!((clip.start, clip.length), (0, 4 * bar_ticks(4, 4)));
}

#[test]
fn the_kit_picker_offers_sounds_and_the_way_back() {
    let mut app = kit_app();
    press(&mut app, "p");
    let picker = app.view().picker.expect("picker");
    assert_eq!(picker.title, "Sound");
    assert_eq!(picker.items.len(), presets::factory().len() + 2);
    assert_eq!(picker.items.last().map(String::as_str), Some("Synth track"));
    assert_eq!(picker.items[picker.selected], "Kick");
    assert_eq!(status(&app), "Sound for Kick");
}

#[test]
fn a_preset_on_a_pad_keeps_the_pads_name_and_id() {
    let mut app = kit_app();
    let kick = app.edited_patch_spec().expect("the pad's patch").clone();
    choose(&mut app, "Snare");
    let now = app.edited_patch_spec().expect("the pad's patch").clone();
    assert_eq!((now.id, now.name.as_str()), (kick.id, "Kick"));
    let snare = presets::factory()
        .into_iter()
        .find(|p| p.name == "Snare")
        .expect("Snare");
    assert_eq!(
        now,
        PatchSpec {
            id: kick.id,
            name: "Kick".to_owned(),
            ..snare
        }
    );
    // The picker finds the preset by its sound, not by the pad's name.
    press(&mut app, "p");
    let picker = app.view().picker.expect("picker");
    assert_eq!(picker.items[picker.selected], "Snare");
    press(&mut app, "esc");
    press(&mut app, "u");
    assert_eq!(app.edited_patch_spec(), Some(&kick));
}

#[test]
fn synth_track_is_one_undo_step_back_to_an_init_patch() {
    let mut app = kit_app();
    let as_kit = app.project.clone();
    choose(&mut app, "Synth track");
    assert!(matches!(
        app.project.tracks[0].instrument,
        InstrumentRef::Synth(_)
    ));
    assert_eq!(pad_name(&app), "Init");
    assert_eq!(app.view().kit_name, None);
    press(&mut app, "u");
    assert_eq!(app.project.tracks, as_kit.tracks);
    assert_eq!(app.project.patches, as_kit.patches);
}

#[test]
fn k_and_j_step_through_every_pad_and_stop_at_the_ends() {
    let mut app = on_pads();
    let mut up = vec![pad_name(&app)];
    for _ in 0..6 {
        press(&mut app, "K");
        up.push(pad_name(&app));
    }
    assert_eq!(
        up,
        [
            "Kick",
            "Snare",
            "Closed Hi-hat",
            "Open Hi-hat",
            "Crash",
            "Ride",
            "Ride"
        ]
    );
    let header = app.view().instrument.and_then(|i| i.pad).expect("a pad");
    assert_eq!(
        (header.note, header.number, header.pads, header.kit_name),
        (51, 6, 6, "Basic Kit".to_owned())
    );
    for _ in 0..6 {
        press(&mut app, "J");
    }
    assert_eq!(pad_name(&app), "Kick");
    assert_eq!(app.ui.roll.cursor_pitch, 36);
}

#[test]
fn pad_rows_have_no_voice_settings_and_selection_stays_inside_them() {
    let mut app = on_pads();
    let labels = row_labels(&app);
    for hidden in ["Voices", "Legato", "Glide"] {
        assert!(!labels.iter().any(|l| l == hidden), "{labels:?}");
    }
    let params = app
        .view()
        .instrument
        .map(|i| i.rows.iter().filter(|r| !r.header).count())
        .expect("rows");
    assert_eq!(app.edited_rows().count(), params);
    bottom_row(&mut app);
    assert_eq!(app.ui.instrument.row, params - 1);
    // The same list on a synth has all three.
    choose(&mut app, "Synth track");
    let labels = row_labels(&app);
    for shown in ["Voices", "Legato", "Glide"] {
        assert!(labels.iter().any(|l| l == shown), "{labels:?}");
    }
}

#[test]
fn the_first_pad_row_is_edited_where_it_is_shown() {
    let mut app = on_pads();
    let before = app.edited_patch_spec().expect("patch").clone();
    press(&mut app, "l");
    let inst = app.view().instrument.expect("instrument");
    let after = app.edited_patch_spec().expect("patch");
    assert_eq!(inst.rows[inst.selected].label, "Velocity sens");
    assert!(after.vel_sens > before.vel_sens);
    assert_eq!(after.voices, before.voices);
}

#[test]
fn audition_plays_the_current_pads_note() {
    let mut app = on_pads();
    press(&mut app, "K");
    let before = sent(&app).len();
    press(&mut app, "a");
    app.flush();
    assert!(
        sent(&app)[before..]
            .iter()
            .any(|c| matches!(c, Command::NoteOn { pitch: 38, .. }))
    );
}

#[test]
fn k_still_moves_an_octave_on_a_synth_track() {
    let mut app = App::recording(default_song());
    press(&mut app, "3");
    let pitch = app.ui.roll.cursor_pitch;
    press(&mut app, "K");
    assert_eq!(app.ui.roll.cursor_pitch, pitch + 12);
}

#[test]
fn hints_and_help_name_the_pads_on_a_drum_track() {
    let mut app = on_pads();
    app.set_viewport(Viewport {
        body: crate::CellRect::new(0, 0, 100, 25),
        ..Viewport::default()
    });
    let line = app.view().status;
    assert!(line.contains("K/J:pad"), "{line}");
    app.dispatch(Action::HelpToggle);
    let groups = app.view().help.expect("help").groups;
    let instrument = groups
        .iter()
        .find(|g| g.scope == Scope::Instrument)
        .expect("instrument bindings");
    for (action, text) in [
        (Action::CursorOctaveUp, "Next pad"),
        (Action::CursorOctaveDown, "Previous pad"),
        (Action::PickerOpen, "Choose the pad's sound"),
    ] {
        let entry = instrument.entries.iter().find(|e| e.action == action);
        assert_eq!(entry.map(|e| e.description), Some(text));
    }
}

/// Presses and releases the left button on `cell`.
fn click(app: &mut App, cell: (u16, u16)) {
    down(app, cell);
    up(app, cell);
}

#[test]
fn the_mouse_picks_and_drags_the_row_it_points_at_on_a_pad() {
    let mut app = on_pads();
    set_inst_body(&mut app, body_of(SIZES[0].0, SIZES[0].1));
    // The first rows below the hidden three, then one further down.
    for label in ["Velocity sens", "Pan", "Osc 1 Level"] {
        let cell = row_at(&mut app, label, 2);
        click(&mut app, cell);
        let inst = app.view().instrument.expect("instrument");
        assert_eq!(inst.rows[inst.selected].label, label);
    }
    let before = app.edited_patch_spec().expect("patch").clone();
    let first_cell = bar_at(&mut app, "Velocity sens", 0);
    click(&mut app, first_cell);
    let after = app.edited_patch_spec().expect("patch");
    assert!(before.vel_sens > 0.0);
    assert_eq!(after.vel_sens, 0.0);
    assert_eq!(after.pan, before.pan);
}
