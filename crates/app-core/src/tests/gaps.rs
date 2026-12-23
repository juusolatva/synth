//! Tests for the corners of the M7 behaviour: overlays, limits, boundaries.

use engine::{Command, Engine};
use project::dirty::Dirty;
use project::ids::PatternId;
use project::model::{Clip, TempoPoint};

use super::{cleanup, note_pitches, one_bar_song, press, running, sent, temp_path, type_command};
use crate::RulerKind;
use crate::view::AudioView;
use crate::{Action, App, Mode, Screen, default_song};

// ---- quit ---------------------------------------------------------------

#[test]
fn q_refuses_to_quit_with_unsaved_changes_but_ctrl_c_does_not() {
    let mut app = App::recording(default_song());
    press(&mut app, "enter");
    assert!(app.is_dirty());
    press(&mut app, "q");
    assert!(!app.should_quit());
    assert_eq!(
        app.view().status_message.as_deref(),
        Some("Unsaved changes: :w to save, :q! to quit without saving")
    );
    assert!(
        !sent(&app).contains(&Command::Panic),
        "nothing is faded out when quitting is refused"
    );
    press(&mut app, "ctrl-c");
    assert!(app.should_quit(), "ctrl-c quits at once");
    assert_eq!(sent(&app).last(), Some(&Command::Panic));
}

#[test]
fn q_quits_once_the_song_is_saved() {
    let mut app = App::recording(default_song());
    press(&mut app, "enter");
    let path = temp_path("quit-saved");
    type_command(&mut app, &format!("w {}", path.display()));
    press(&mut app, "q");
    assert!(app.should_quit());
    cleanup(&path);
}

#[test]
fn the_two_quit_actions_differ_only_when_dirty() {
    let mut app = App::new();
    app.dispatch(Action::Quit);
    assert!(app.should_quit(), "a clean song quits");
    let mut app = App::new();
    press(&mut app, "enter");
    app.dispatch(Action::Quit);
    assert!(!app.should_quit());
    app.dispatch(Action::QuitForce);
    assert!(app.should_quit());
}

#[test]
fn terminate_quits_a_dirty_song_and_silences_the_engine() {
    let mut app = App::recording(default_song());
    press(&mut app, "enter");
    assert!(app.is_dirty());
    app.terminate();
    assert!(app.should_quit());
    assert!(sent(&app).contains(&Command::Panic));
}

// ---- overlays and scopes ------------------------------------------------

#[test]
fn an_open_overlay_swallows_global_and_screen_keys() {
    for overlay in ["p", "?"] {
        let mut app = App::recording(default_song());
        press(&mut app, "enter"); // something to undo
        let notes = note_pitches(&app);
        press(&mut app, overlay);
        let before = sent(&app).len();
        for key in [
            "space", "1", "3", ":", "u", "ctrl-r", "ctrl-l", "home", "tab", "-", "=", "enter", "x",
            "]",
        ] {
            // "enter" confirms the picker (a picker binding): skip it there.
            if overlay == "p" && key == "enter" {
                continue;
            }
            press(&mut app, key);
        }
        assert!(!app.is_playing(), "{overlay}");
        assert_eq!(app.view().screen, Screen::Pattern, "{overlay}");
        assert_eq!(app.view().mode, Mode::Normal, "{overlay}");
        assert_eq!(note_pitches(&app), notes, "{overlay}: undo did not run");
        assert_eq!(sent(&app).len(), before, "{overlay}: nothing was sent");
        assert!(app.project.loop_region.is_some(), "{overlay}");
        let open = if overlay == "p" {
            app.view().picker.is_some()
        } else {
            app.view().help.is_some()
        };
        assert!(open, "{overlay} stays open");
    }
}

#[test]
fn help_wins_over_nothing_and_the_picker_over_help() {
    // Both flags set: the picker is the one that takes the keys.
    let mut app = App::recording(default_song());
    press(&mut app, "?");
    app.ui.picker = Some(crate::ui_model::Picker {
        purpose: crate::ui_model::PickerPurpose::Patch(vec![crate::ui_model::PickChoice::Patch(
            Default::default(),
        )]),
        items: vec![crate::ui_model::PickerItem {
            label: "Init".to_owned(),
            detail: String::new(),
        }],
        selected: 0,
    });
    press(&mut app, "esc"); // picker.cancel, not help.toggle
    assert!(app.view().picker.is_none());
    assert!(app.view().help.is_some());
}

#[test]
fn a_screen_binding_wins_over_a_global_one() {
    let mut app = App::recording(default_song());
    app.keymap = crate::Keymap::from_toml(
        "[normal.global]\n\"x\" = \"quit.force\"\n[normal.pattern]\n\"x\" = \"note.toggle\"",
    )
    .unwrap();
    press(&mut app, "x");
    assert!(!app.should_quit());
    assert_eq!(note_pitches(&app).len(), 1);
}

// ---- velocity -----------------------------------------------------------

#[test]
fn velocity_stops_at_127_and_at_1_without_new_undo_steps() {
    let mut app = App::recording(default_song());
    press(&mut app, "enter");
    let path = temp_path("velocity-limits");
    type_command(&mut app, &format!("w {}", path.display()));
    let mut t = 10_000;
    for _ in 0..3 {
        t += 100;
        app.tick(t);
        press(&mut app, "]");
    }
    assert_eq!(note_pitches(&app), [(0, 60, 124)]);
    t += 100;
    app.tick(t);
    press(&mut app, "]");
    assert_eq!(note_pitches(&app), [(0, 60, 127)]);
    // Save, wait out the coalescing window, press at the ceiling: no new step.
    type_command(&mut app, &format!("w {}", path.display()));
    let steps = app.history.undo_len();
    t += 1000;
    app.tick(t);
    press(&mut app, "]");
    assert_eq!(app.history.undo_len(), steps, "no new step at the ceiling");
    assert!(!app.is_dirty(), "a press at the ceiling changes nothing");
    assert_eq!(note_pitches(&app), [(0, 60, 127)]);

    // Down to the floor: 127 - 8 * 15 = 7, then 1.
    t += 1000;
    for _ in 0..15 {
        t += 100;
        app.tick(t);
        press(&mut app, "[");
    }
    assert_eq!(note_pitches(&app), [(0, 60, 7)]);
    t += 100;
    app.tick(t);
    press(&mut app, "[");
    assert_eq!(
        note_pitches(&app),
        [(0, 60, 1)],
        "velocity 0 would be a note-off"
    );
    // Save, then press at the floor: the song stays clean.
    type_command(&mut app, &format!("w {}", path.display()));
    let steps = app.history.undo_len();
    t += 1000;
    app.tick(t);
    press(&mut app, "[");
    assert_eq!(note_pitches(&app), [(0, 60, 1)]);
    assert_eq!(app.history.undo_len(), steps);
    assert!(!app.is_dirty(), "a press at the limit changes nothing");
    cleanup(&path);
}

#[test]
fn velocity_edits_of_different_notes_are_separate_undo_steps() {
    let mut app = App::recording(default_song());
    press(&mut app, "enter"); // A: pitch 60
    press(&mut app, "k");
    press(&mut app, "k");
    press(&mut app, "enter"); // B: pitch 62
    press(&mut app, "j");
    press(&mut app, "j");
    app.tick(1000);
    press(&mut app, "]"); // A
    press(&mut app, "k");
    press(&mut app, "k");
    app.tick(1100);
    press(&mut app, "]"); // B, within 500 ms of A
    assert_eq!(note_pitches(&app), [(0, 60, 108), (0, 62, 108)]);
    press(&mut app, "u");
    assert_eq!(note_pitches(&app), [(0, 60, 108), (0, 62, 100)]);
    press(&mut app, "u");
    assert_eq!(note_pitches(&app), [(0, 60, 100), (0, 62, 100)]);
}

// ---- grid ---------------------------------------------------------------

#[test]
fn toggling_next_to_a_neighbour_adds_a_note_instead_of_removing_it() {
    let mut app = App::recording(default_song());
    press(&mut app, "l");
    press(&mut app, "enter");
    press(&mut app, "h");
    press(&mut app, "enter");
    assert_eq!(note_pitches(&app), [(0, 60, 100), (240, 60, 100)]);
    press(&mut app, "x");
    assert_eq!(
        note_pitches(&app),
        [(240, 60, 100)],
        "delete takes the note of this step only"
    );
}

#[test]
fn pattern_cycling_goes_both_ways_through_three_patterns() {
    let mut p = default_song();
    for id in [8, 9] {
        let mut extra = p.patterns[0].clone();
        extra.id = PatternId(id);
        extra.name = format!("P{id}");
        p.patterns.push(extra);
    }
    let mut app = App::recording(p);
    let name = |app: &App| app.view().roll.pattern_name.unwrap();
    assert_eq!(name(&app), "Pattern 1");
    press(&mut app, "{");
    assert_eq!(name(&app), "P9");
    press(&mut app, "{");
    assert_eq!(name(&app), "P8");
    press(&mut app, "}");
    press(&mut app, "}");
    assert_eq!(name(&app), "Pattern 1");
    press(&mut app, "}");
    assert_eq!(name(&app), "P8");
}

// ---- picker, command line ----------------------------------------------

#[test]
fn the_picker_labels_the_undo_step_and_falls_back_to_the_first_item() {
    let mut app = App::recording(default_song());
    press(&mut app, "p");
    press(&mut app, "j");
    press(&mut app, "enter");
    assert_eq!(app.history.undo_label(), Some("Patch: Sub Pluck Bass"));

    let mut p = default_song();
    p.patches[0].name = "My own patch".into();
    let mut app = App::recording(p);
    press(&mut app, "p");
    assert_eq!(app.view().picker.unwrap().selected, 0);
}

#[test]
fn bpm_labels_the_undo_step_with_the_clamped_value() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "bpm 5000");
    assert_eq!(app.history.undo_label(), Some("Tempo 999 bpm"));
}

// ---- audition -----------------------------------------------------------

#[test]
fn starting_playback_ends_auditions_at_once() {
    // A note-off left for later would cut a sequencer note of the same pitch.
    let mut app = App::recording(default_song());
    let note_offs = |app: &App| {
        sent(app)
            .iter()
            .filter(|c| matches!(c, Command::NoteOff { pitch: 60, .. }))
            .count()
    };
    app.tick(0);
    press(&mut app, "enter"); // auditioned, off due at 200
    press(&mut app, "space"); // play
    app.flush();
    assert_eq!(note_offs(&app), 1, "ended when playback started");
    app.tick(300);
    assert_eq!(
        note_offs(&app),
        1,
        "and not again when it would have expired"
    );
}

#[test]
fn key_presses_do_not_slow_the_meter_fall() {
    let (mut app, mut engine) = running(default_song());
    press(&mut app, "enter");
    engine::offline::render(&mut engine, 9600, 256);
    app.tick(16);
    let AudioView::Running { peak_db, .. } = app.view().audio else {
        panic!()
    };
    app.set_now_ms(400); // a key press between two ticks
    app.tick(516); // 500 ms since the last tick: falls 10 dB
    let AudioView::Running {
        peak_db: fallen, ..
    } = app.view().audio
    else {
        panic!()
    };
    assert!(
        (fallen - (peak_db - 10.0)).abs() < 1e-3,
        "{peak_db} -> {fallen}"
    );
}

#[test]
fn retriggering_an_audition_moves_its_note_off_later() {
    let mut app = App::recording(default_song());
    let note_offs = |app: &App| {
        sent(app)
            .iter()
            .filter(|c| matches!(c, Command::NoteOff { pitch: 60, .. }))
            .count()
    };
    app.tick(0);
    press(&mut app, "enter"); // on at 0, off due at 200
    app.tick(50);
    press(&mut app, "enter"); // removed
    app.tick(100);
    press(&mut app, "enter"); // on again, off now due at 300
    app.tick(250);
    assert_eq!(note_offs(&app), 0, "the first audition's note-off moved");
    app.tick(300);
    assert_eq!(note_offs(&app), 1);
    app.tick(400);
    assert_eq!(note_offs(&app), 1);
}

// ---- translation --------------------------------------------------------

#[test]
fn a_structural_track_change_alone_sends_a_score() {
    let mut app = App::recording(default_song());
    let scores = |app: &App| {
        sent(app)
            .iter()
            .filter(|c| matches!(c, Command::SetScore(_)))
            .count()
    };
    let before = scores(&app);
    app.translate(&Dirty {
        track_list: true,
        ..Dirty::default()
    });
    app.flush();
    assert_eq!(scores(&app), before + 1);
}

// ---- snapshot -----------------------------------------------------------

#[test]
fn steps_per_bar_follows_the_time_signature() {
    for ((num, den), beat, bar) in [((4, 4), 4, 16), ((3, 4), 4, 12), ((6, 8), 2, 12)] {
        let mut p = default_song();
        p.timing.time_signature = (num, den);
        let g = App::with_project(p, None).view().roll;
        let first = |kind| g.ruler.iter().find(|m| m.kind == kind && m.col > 0);
        let steps =
            |m: Option<&crate::RulerMark>| m.map(|m| i64::from(m.col) * g.ticks_per_col / 240);
        assert_eq!(
            (steps(first(RulerKind::Beat)), steps(first(RulerKind::Bar))),
            (Some(beat), Some(bar)),
            "{num}/{den}"
        );
    }
}

/// 93.75 bpm is exactly two ticks per 64-frame block at 48 kHz.
fn two_ticks_per_block(mut p: project::Project) -> project::Project {
    p.timing.tempo = vec![TempoPoint {
        tick: 0,
        bpm: 93.75,
    }];
    p.loop_region = None;
    p
}

fn render_block(engine: &mut Engine, app: &mut App) {
    engine::offline::render(engine, 64, 64);
    app.tick(0);
}

#[test]
fn the_playhead_maps_through_the_clip_start_and_offset() {
    let mut p = two_ticks_per_block(default_song());
    p.tracks[0].clips = vec![Clip {
        pattern: PatternId(1),
        start: 4800,
        length: 1920,
        offset: 480,
        ..Clip::default()
    }];
    let (mut app, mut engine) = running(p);
    // The cursor is on step 2 (tick 480 of the pattern) = the clip's first tick.
    press(&mut app, "l");
    press(&mut app, "l");
    press(&mut app, "P");
    let end = 4800 + 1920;
    let mut seen_end = false;
    let mut seen_inside = 0;
    for _ in 0..1000 {
        render_block(&mut engine, &mut app);
        let v = app.view();
        let tick = v.transport.playhead_tick;
        if (4800..end).contains(&tick) {
            assert_eq!(
                app.roll_playhead_tick(),
                Some(tick - 4800 + 480),
                "tick {tick}"
            );
            seen_inside += 1;
        } else {
            assert_eq!(
                app.roll_playhead_tick(),
                None,
                "tick {tick} is outside the clip"
            );
            seen_end |= tick == end;
        }
        if tick > end {
            break;
        }
    }
    assert!(seen_inside > 900, "{seen_inside}");
    assert!(seen_end, "the playhead was exactly on the clip's end");
    // Before the clip.
    press(&mut app, "home");
    render_block(&mut engine, &mut app);
    assert_eq!(app.roll_playhead_tick(), None);
}

#[test]
fn the_tempo_change_applies_from_its_own_tick() {
    let mut p = two_ticks_per_block(default_song());
    p.timing.tempo.push(TempoPoint {
        tick: 3842,
        bpm: 90.0,
    });
    p.tracks[0].clips[0].start = 3840;
    let (mut app, mut engine) = running(p);
    press(&mut app, "P"); // seek to 3840 and play
    render_block(&mut engine, &mut app);
    let v = app.view();
    assert_eq!(v.transport.playhead_tick, 3842);
    assert_eq!(v.transport.bpm, 90.0, "the point at tick 3842 is in effect");
}

#[test]
fn the_loop_counter_restarts_with_each_play() {
    let (mut app, mut engine) = running(one_bar_song());
    assert!(matches!(app.view().audio, AudioView::Running { .. }));
    press(&mut app, "space");
    engine::offline::render(&mut engine, 3 * 96_000, 256);
    app.tick(16);
    assert!(app.view().transport.loops_wrapped >= 2);
    press(&mut app, "space");
    press(&mut app, "space");
    assert_eq!(app.view().transport.loops_wrapped, 0);
}
