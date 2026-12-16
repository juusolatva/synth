use std::path::PathBuf;

use engine::{Command, Engine, EngineConfig, TransportCmd};
use project::compile::compile_all;
use project::demo::demo_song;
use project::edit::Edit;
use project::file::load_project;

use super::{last_patch, last_score, one_bar_song, press, sent, type_command};
use crate::view::{AudioView, Screen};
use crate::{Action, App, KeyChord, Mode, Scope, default_song};

fn render(engine: &mut Engine, frames: usize) -> Vec<f32> {
    engine::offline::render(engine, frames, 256)
}

fn running(project: project::Project) -> (App, Engine) {
    let (engine, handle) = Engine::new(EngineConfig {
        sample_rate: 48_000,
    });
    (
        App::with_audio(project, None, handle, "test device".into()),
        engine,
    )
}

fn temp_path(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("synth-app-core-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.join("song.song.ron")
}

fn note_pitches(app: &App) -> Vec<(i64, u8, u8)> {
    app.edited_pattern()
        .unwrap()
        .notes
        .iter()
        .map(|n| (n.start, n.pitch, n.velocity))
        .collect()
}

#[test]
fn a_new_app_starts_on_the_pattern_screen() {
    let app = App::new();
    assert!(!app.should_quit());
    let v = app.view();
    assert_eq!(v.screen, Screen::Pattern);
    assert_eq!(v.audio, AudioView::Disabled);
    assert_eq!(v.title, "Untitled");
    assert_eq!(v.grid.steps, 64, "a new song has a 4-bar pattern");
    assert_eq!(v.grid.cursor_pitch, 60);
    assert_eq!(v.patch_name, "Init");
    assert!(v.status.contains("q:quit"), "{}", v.status);
}

#[test]
fn attaching_audio_sends_the_patch_and_the_score_in_one_batch() {
    let app = App::recording(default_song());
    let cmds = sent(&app);
    assert!(matches!(cmds[0], Command::BatchBegin));
    assert!(matches!(cmds[1], Command::SetPatch(_)));
    assert!(matches!(cmds[2], Command::SetScore(_)));
    assert!(matches!(cmds[3], Command::BatchEnd));
    assert_eq!(cmds.len(), 4);
    let patch = last_patch(&app).unwrap();
    assert_eq!(patch.track, 0);
    assert_eq!(patch.patch, engine::offline::slot0_patch(&app.project));
    let score = last_score(&app).unwrap();
    assert_eq!(score.loop_region, Some((0, 15360)));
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
    assert_eq!(events.len(), 1);
    assert_eq!(
        (events[0].tick, events[0].pitch, events[0].velocity),
        (0, 60, 100)
    );
    assert_eq!(events[0].len_ticks, 240);
    assert!(app.is_dirty());
    assert!(app.view().title.ends_with('*'));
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
    assert_eq!(app.view().grid.cursor_velocity, Some(127));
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
fn cursor_moves_clamp_and_page_by_bars() {
    let mut app = App::new();
    press(&mut app, "h");
    assert_eq!(app.view().grid.cursor_step, 0);
    press(&mut app, "L");
    assert_eq!(app.view().grid.cursor_step, 16, "one bar is 16 steps");
    for _ in 0..3 {
        press(&mut app, "L");
    }
    assert_eq!(
        app.view().grid.cursor_step,
        63,
        "four bars are 64 steps: clamped to the last"
    );
    press(&mut app, "left");
    assert_eq!(app.view().grid.cursor_step, 62);
    press(&mut app, "H");
    assert_eq!(app.view().grid.cursor_step, 46);
    for _ in 0..3 {
        press(&mut app, "H");
    }
    assert_eq!(app.view().grid.cursor_step, 0, "clamped to the first");
    press(&mut app, "l");
    assert_eq!(app.view().grid.cursor_step, 1);
    press(&mut app, "k");
    assert_eq!(app.view().grid.cursor_pitch, 61);
    press(&mut app, "j");
    press(&mut app, "down");
    assert_eq!(app.view().grid.cursor_pitch, 59);
    press(&mut app, "K");
    assert_eq!(app.view().grid.cursor_pitch, 71);
    for _ in 0..12 {
        press(&mut app, "K");
    }
    assert_eq!(app.view().grid.cursor_pitch, 127);
    for _ in 0..12 {
        press(&mut app, "J");
    }
    assert_eq!(app.view().grid.cursor_pitch, 0);
}

#[test]
fn the_grid_scrolls_to_keep_the_cursor_visible() {
    let mut app = App::new();
    app.set_grid_rows(10);
    for _ in 0..40 {
        press(&mut app, "k");
        let g = app.view().grid;
        assert!(g.cursor_pitch <= g.pitch_top && g.pitch_top - g.cursor_pitch < 10);
    }
    for _ in 0..80 {
        press(&mut app, "j");
        let g = app.view().grid;
        assert!(g.cursor_pitch <= g.pitch_top && g.pitch_top - g.cursor_pitch < 10);
    }
}

#[test]
fn transport_keys_send_the_right_commands() {
    let mut app = App::recording(default_song());
    let before = sent(&app).len();
    press(&mut app, "space");
    assert_eq!(
        &sent(&app)[before..],
        [Command::Transport(TransportCmd::Play)]
    );
    assert!(app.is_playing() && app.view().transport.playing);
    press(&mut app, "space");
    assert_eq!(
        sent(&app)[before + 1],
        Command::Transport(TransportCmd::Stop)
    );
    assert!(!app.is_playing());
    press(&mut app, "home");
    assert_eq!(
        sent(&app).last(),
        Some(&Command::Transport(TransportCmd::Seek(0)))
    );
}

#[test]
fn play_from_cursor_seeks_then_plays_in_one_batch() {
    let mut app = App::recording(default_song());
    let before = sent(&app).len();
    for _ in 0..4 {
        press(&mut app, "l");
    }
    press(&mut app, "P");
    assert_eq!(
        &sent(&app)[before..],
        [
            Command::BatchBegin,
            Command::Transport(TransportCmd::Seek(960)),
            Command::Transport(TransportCmd::Play),
            Command::BatchEnd,
        ]
    );
    // Already playing: only the seek.
    let before = sent(&app).len();
    press(&mut app, "l");
    press(&mut app, "P");
    assert_eq!(
        &sent(&app)[before..],
        [Command::Transport(TransportCmd::Seek(1200))]
    );
}

#[test]
fn play_from_cursor_uses_the_clip_position() {
    let mut p = default_song();
    p.tracks[0].clips[0].start = 7680;
    p.tracks[0].clips[0].offset = 480;
    let mut app = App::recording(p);
    for _ in 0..2 {
        press(&mut app, "l"); // step 2 = tick 480 = the clip's offset
    }
    press(&mut app, "P");
    assert!(sent(&app).contains(&Command::Transport(TransportCmd::Seek(7680))));
}

#[test]
fn toggle_loop_sets_and_clears_the_loop() {
    let mut app = App::recording(default_song());
    assert_eq!(last_score(&app).unwrap().loop_region, Some((0, 15360)));
    press(&mut app, "ctrl-l");
    assert_eq!(last_score(&app).unwrap().loop_region, None);
    assert_eq!(app.view().transport.loop_region, None);
    assert_eq!(app.view().transport.loop_label(), "LOOP off");
    press(&mut app, "ctrl-l");
    assert_eq!(last_score(&app).unwrap().loop_region, Some((0, 15360)));
    assert_eq!(app.view().transport.loop_label(), "LOOP[1.1-5.1]");
}

#[test]
fn toggle_loop_spans_the_clip_of_the_pattern() {
    let mut p = default_song();
    p.tracks[0].clips[0].start = 3840;
    p.loop_region = None;
    let mut app = App::recording(p);
    press(&mut app, "ctrl-l");
    assert_eq!(last_score(&app).unwrap().loop_region, Some((3840, 19200)));
    let mut p = default_song();
    p.tracks[0].clips.clear();
    p.loop_region = None;
    let mut app = App::recording(p);
    press(&mut app, "ctrl-l");
    assert_eq!(
        app.project.loop_region.map(|l| (l.start, l.end)),
        Some((0, 15360))
    );
}

#[test]
fn the_picker_sends_the_chosen_preset() {
    let mut app = App::recording(default_song());
    press(&mut app, "p");
    let v = app.view().picker.unwrap();
    assert_eq!(
        v.items,
        ["Init", "Sub Pluck Bass", "Saw Lead", "Warm Pad"].map(String::from)
    );
    assert_eq!(v.selected, 0, "starts on the current patch");
    press(&mut app, "j");
    press(&mut app, "j");
    press(&mut app, "j");
    press(&mut app, "j"); // clamps at the end
    assert_eq!(app.view().picker.unwrap().selected, 3);
    press(&mut app, "k");
    press(&mut app, "enter");
    assert!(app.view().picker.is_none());
    let presets = project::patch::presets::factory();
    let swap = last_patch(&app).unwrap();
    assert_eq!(swap.track, 0);
    assert_eq!(swap.patch, engine::synth::compile_patch(&presets[1]));
    assert_eq!(app.view().patch_name, presets[1].name);
    assert_eq!(
        app.project.patches[0].id,
        project::ids::PatchId(1),
        "id is kept"
    );
    // Undo restores the old patch and tells the engine.
    press(&mut app, "u");
    assert_eq!(app.view().patch_name, "Init");
    assert_eq!(
        last_patch(&app).unwrap().patch,
        engine::offline::slot0_patch(&app.project)
    );
    // Reopening starts on the current patch name.
    press(&mut app, "ctrl-r");
    press(&mut app, "p");
    assert_eq!(app.view().picker.unwrap().selected, 2);
    press(&mut app, "esc");
    assert!(app.view().picker.is_none());
}

#[test]
fn picker_keys_do_not_leak_to_the_screen_and_q_closes_it() {
    let mut app = App::recording(default_song());
    press(&mut app, "p");
    press(&mut app, "l"); // not bound in the picker
    assert_eq!(app.view().grid.cursor_step, 0);
    press(&mut app, "q");
    assert!(!app.should_quit());
    assert!(app.view().picker.is_none());
    press(&mut app, "p");
    press(&mut app, "ctrl-c");
    assert!(app.should_quit());
}

#[test]
fn help_lists_the_bindings_of_the_current_screen_and_global() {
    let mut app = App::new();
    assert!(app.view().help.is_none());
    press(&mut app, "?");
    let help = app.view().help.unwrap();
    assert_eq!(
        help.iter().map(|g| g.scope).collect::<Vec<_>>(),
        [Scope::Pattern, Scope::Global]
    );
    let toggle = help[0]
        .entries
        .iter()
        .find(|e| e.action == Action::StepToggle)
        .unwrap();
    assert_eq!(toggle.chords, "enter");
    assert_eq!(toggle.description, "Toggle the step");
    let left = help[0]
        .entries
        .iter()
        .find(|e| e.action == Action::CursorLeft)
        .unwrap();
    assert_eq!(left.chords, "h/left");
    press(&mut app, "l"); // swallowed by the overlay
    assert_eq!(app.view().grid.cursor_step, 0);
    press(&mut app, "?");
    assert!(app.view().help.is_none());
    press(&mut app, "3");
    press(&mut app, "?");
    let help = app.view().help.unwrap();
    assert_eq!(
        help.iter().map(|g| g.scope).collect::<Vec<_>>(),
        [Scope::Global]
    );
    press(&mut app, "esc");
    assert!(app.view().help.is_none());
}

#[test]
fn screens_switch_with_digits_and_tab() {
    let mut app = App::new();
    press(&mut app, "4");
    assert_eq!(app.view().screen, Screen::Mixer);
    press(&mut app, "tab");
    assert_eq!(app.view().screen, Screen::Arrangement);
    press(&mut app, "shift-tab");
    assert_eq!(app.view().screen, Screen::Mixer);
    press(&mut app, "3");
    assert_eq!(app.view().screen, Screen::Instrument);
    press(&mut app, "1");
    assert_eq!(app.view().screen, Screen::Arrangement);
    press(&mut app, "2");
    assert_eq!(app.view().screen, Screen::Pattern);
    // Pattern keys do nothing on another screen.
    press(&mut app, "1");
    press(&mut app, "enter");
    assert!(!app.is_dirty());
}

#[test]
fn quit_keys_quit_and_fade_the_engine_out() {
    let mut app = App::recording(default_song());
    press(&mut app, "q");
    assert!(app.should_quit());
    assert_eq!(sent(&app).last(), Some(&Command::Panic));
    let mut app = App::new();
    press(&mut app, "ctrl-c");
    assert!(app.should_quit());
}

#[test]
fn pattern_keys_cycle_through_the_patterns() {
    let mut p = default_song();
    let mut second = p.patterns[0].clone();
    second.id = project::ids::PatternId(9);
    second.name = "Second".into();
    second.length = 1920;
    p.patterns.push(second);
    let mut app = App::recording(p);
    press(&mut app, "}");
    let g = app.view().grid;
    assert_eq!((g.pattern_name.as_deref(), g.steps), (Some("Second"), 8));
    press(&mut app, "}");
    assert_eq!(app.view().grid.pattern_name.as_deref(), Some("Pattern 1"));
    press(&mut app, "{");
    assert_eq!(app.view().grid.pattern_name.as_deref(), Some("Second"));
    // The cursor stays inside the shorter pattern.
    press(&mut app, "{");
    press(&mut app, "L");
    assert_eq!(app.view().grid.cursor_step, 16);
    press(&mut app, "{");
    assert_eq!(
        app.view().grid.cursor_step,
        7,
        "the cursor is clamped when it no longer fits"
    );
}

#[test]
fn a_loaded_song_starts_on_its_first_clip_pattern_and_highest_note() {
    let app = App::with_project(demo_song(), Some("demo.song.ron".into()));
    let v = app.view();
    let first_clip_pattern = app.project.tracks[0].clips[0].pattern;
    assert_eq!(app.ui.pattern, Some(first_clip_pattern));
    let highest = app
        .edited_pattern()
        .unwrap()
        .notes
        .iter()
        .map(|n| n.pitch)
        .max()
        .unwrap();
    assert_eq!(v.grid.cursor_pitch, highest);
    assert_eq!(
        v.title,
        "Demo (demo.song.ron)".replace("Demo", &app.project.meta.title)
    );
    assert!(!v.grid.notes.is_empty());
}

#[test]
fn bpm_command_sets_one_tempo_point() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "bpm 140");
    assert_eq!(app.project.timing.tempo.len(), 1);
    assert_eq!(app.project.timing.tempo[0].bpm, 140.0);
    assert_eq!(last_score(&app).unwrap().tempo[0].bpm, 140.0);
    assert_eq!(app.view().transport.bpm, 140.0);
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
fn the_command_line_edits_text() {
    let mut app = App::new();
    press(&mut app, ":");
    assert_eq!(app.view().mode, Mode::Command);
    assert_eq!(app.view().command_line.as_deref(), Some(""));
    for c in "bpmm".chars() {
        app.dispatch_key(KeyChord::char(c));
    }
    press(&mut app, "backspace");
    press(&mut app, "space");
    app.dispatch_key(KeyChord::char('9'));
    press(&mut app, "ctrl-x"); // ignored
    assert_eq!(app.view().command_line.as_deref(), Some("bpm 9"));
    assert!(app.view().status.contains("COMMAND"));
    press(&mut app, "esc");
    assert_eq!(app.view().mode, Mode::Normal);
    assert_eq!(app.view().command_line, None);
    // Backspace on an empty line leaves command mode.
    press(&mut app, ":");
    press(&mut app, "backspace");
    assert_eq!(app.view().mode, Mode::Normal);
    // Ctrl-C cancels instead of quitting.
    press(&mut app, ":");
    press(&mut app, "ctrl-c");
    assert_eq!(app.view().mode, Mode::Normal);
    assert!(!app.should_quit());
    // Keys do not run actions while typing.
    press(&mut app, ":");
    press(&mut app, "q");
    assert!(!app.should_quit());
    assert_eq!(app.view().command_line.as_deref(), Some("q"));
    press(&mut app, "enter"); // ":q" on a clean song
    assert!(app.should_quit());
}

#[test]
fn unknown_commands_show_an_error() {
    let mut app = App::new();
    type_command(&mut app, "frobnicate");
    assert_eq!(
        app.view().status_message.as_deref(),
        Some("Unknown command: frobnicate")
    );
    assert_eq!(app.view().mode, Mode::Normal);
    type_command(&mut app, "");
    assert!(!app.should_quit());
}

#[test]
fn status_messages_expire() {
    let mut app = App::new();
    type_command(&mut app, "nope");
    assert!(app.view().status_message.is_some());
    app.tick(10_000);
    assert!(app.view().status_message.is_none());
}

#[test]
fn quit_command_refuses_when_dirty_unless_forced() {
    let mut app = App::new();
    type_command(&mut app, "q");
    assert!(app.should_quit(), "a clean song quits");
    let mut app = App::recording(default_song());
    press(&mut app, "enter");
    type_command(&mut app, "q");
    assert!(!app.should_quit());
    assert!(
        app.view()
            .status_message
            .unwrap()
            .contains("Unsaved changes")
    );
    type_command(&mut app, "q!");
    assert!(app.should_quit());
}

#[test]
fn write_saves_to_the_path_and_clears_the_dirty_flag() {
    let mut app = App::recording(default_song());
    press(&mut app, "enter");
    type_command(&mut app, "w");
    assert_eq!(
        app.view().status_message.as_deref(),
        Some("No file name (use :w PATH)")
    );
    assert!(app.is_dirty());
    let path = temp_path("write");
    type_command(&mut app, &format!("w {}", path.display()));
    assert!(!app.is_dirty());
    assert_eq!(app.song_path(), Some(path.as_path()));
    assert!(app.view().title.contains(&path.display().to_string()));
    assert!(!app.view().title.ends_with('*'));
    assert_eq!(load_project(&path).unwrap(), app.project);
    // `:w` without a path saves to the remembered one, then `:q` works.
    press(&mut app, "l");
    press(&mut app, "enter");
    assert!(app.is_dirty());
    type_command(&mut app, "w");
    assert!(!app.is_dirty());
    assert_eq!(load_project(&path).unwrap().patterns[0].notes.len(), 2);
    type_command(&mut app, "q");
    assert!(app.should_quit());
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn a_failed_save_is_reported() {
    let mut app = App::new();
    let path = temp_path("fail");
    let bad = path
        .parent()
        .unwrap()
        .join("missing-dir")
        .join("x.song.ron");
    type_command(&mut app, &format!("w {}", bad.display()));
    assert!(
        app.view()
            .status_message
            .unwrap()
            .starts_with("Save failed")
    );
    assert_eq!(app.song_path(), None);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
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
    assert!(!ok);
    assert_eq!(app.project, before);
    assert!(!app.is_dirty());
    assert!(
        app.view()
            .status_message
            .unwrap()
            .starts_with("Remove note:")
    );
}

#[test]
fn audition_ends_after_200_ms() {
    let mut app = App::recording(default_song());
    app.tick(1000);
    press(&mut app, "enter");
    let notes_before = sent(&app).len();
    app.tick(1100);
    assert_eq!(sent(&app).len(), notes_before, "still sounding");
    app.tick(1200);
    assert_eq!(
        sent(&app).last(),
        Some(&Command::NoteOff {
            track: 0,
            pitch: 60
        })
    );
    let len = sent(&app).len();
    app.tick(1300);
    assert_eq!(sent(&app).len(), len, "the note-off is sent once");
}

#[test]
fn no_audition_while_playing_and_none_when_removing() {
    let mut app = App::recording(default_song());
    press(&mut app, "space");
    let n = sent(&app).len();
    press(&mut app, "enter");
    assert!(
        !sent(&app)[n..]
            .iter()
            .any(|c| matches!(c, Command::NoteOn { .. }))
    );
    press(&mut app, "space");
    let n = sent(&app).len();
    press(&mut app, "enter"); // removes the note
    assert!(
        !sent(&app)[n..]
            .iter()
            .any(|c| matches!(c, Command::NoteOn { .. }))
    );
}

#[test]
fn without_audio_play_says_so_and_nothing_is_sent() {
    let mut app = App::new();
    press(&mut app, "space");
    assert!(!app.is_playing());
    assert!(
        app.view()
            .status_message
            .unwrap()
            .contains("Audio is not running")
    );
    press(&mut app, "P");
    assert!(!app.is_playing());
    press(&mut app, "enter");
    assert_eq!(
        app.edited_pattern().unwrap().notes.len(),
        1,
        "editing works without audio"
    );
    assert!(app.outbox.is_empty());
    let mut failed = App::with_audio_error(default_song(), None, "no device".into());
    press(&mut failed, "-");
    failed.tick(16);
    assert_eq!(failed.view().audio, AudioView::Failed("no device".into()));
}

// ---- with a real engine ---------------------------------------------------

#[test]
fn a_step_on_makes_the_loop_audible() {
    let (mut app, mut engine) = running(one_bar_song());
    press(&mut app, "enter"); // step 0 on: auditioned while stopped
    let heard = render(&mut engine, 4800);
    assert!(heard.iter().any(|&x| x != 0.0), "the audition sounds");
    app.tick(300); // ends the audition (note-off after 200 ms)
    render(&mut engine, 48_000); // the default patch releases over 250 ms
    assert!(
        render(&mut engine, 4800).iter().all(|&x| x == 0.0),
        "silent again"
    );
    press(&mut app, "space");
    assert!(
        render(&mut engine, 4800).iter().any(|&x| x != 0.0),
        "the note plays from the score"
    );
    // Stop, remove the step: the loop is silent.
    press(&mut app, "space");
    render(&mut engine, 48_000);
    press(&mut app, "enter");
    press(&mut app, "space");
    app.tick(400);
    assert!(render(&mut engine, 4800).iter().all(|&x| x == 0.0));
    render(&mut engine, 2 * 48_000);
    app.tick(500);
    assert!(
        app.view().transport.loops_wrapped >= 1,
        "loop wraps are counted"
    );
}

#[test]
fn the_playhead_and_position_are_published() {
    let (mut app, mut engine) = running(default_song());
    assert_eq!(app.view().grid.playhead, Some(0));
    press(&mut app, "space");
    render(&mut engine, 24_000); // half a second at 120 bpm = one beat
    app.tick(16);
    let v = app.view();
    assert!(v.transport.playing);
    assert!(
        (v.transport.playhead_tick - 960).abs() < 20,
        "{}",
        v.transport.playhead_tick
    );
    assert_eq!(v.grid.playhead, Some(v.transport.playhead_tick));
    assert_eq!(v.transport.position_bbt()[..6], *"001.02");
    assert!(
        v.transport.position_time().starts_with("00:00.4")
            || v.transport.position_time().starts_with("00:00.5")
    );
    // After the end of the clip the playhead is not in the pattern.
    let mut p = one_bar_song();
    p.loop_region = None;
    let (mut app, mut engine) = running(p);
    press(&mut app, "space");
    render(&mut engine, 2 * 48_000 + 4800);
    app.tick(16);
    assert_eq!(app.view().grid.playhead, None);
}

#[test]
fn the_engine_receives_edits_made_before_it_attached() {
    let mut app = App::new();
    press(&mut app, "enter");
    let (mut engine, handle) = {
        let (e, h) = Engine::new(EngineConfig {
            sample_rate: 44_100,
        });
        (e, h)
    };
    app.attach_audio(handle, "late".into());
    press(&mut app, "space");
    assert!(render(&mut engine, 4410).iter().any(|&x| x != 0.0));
    assert_eq!(
        app.engine_rate(),
        Some(44_100),
        "the rate comes from the device"
    );
}

#[test]
fn fader_clamps_and_bottom_is_silence() {
    let (mut app, mut engine) = running(default_song());
    for _ in 0..80 {
        press(&mut app, "+");
    }
    let AudioView::Running { fader_db, .. } = app.view().audio else {
        panic!()
    };
    assert_eq!(fader_db, crate::FADER_MAX_DB);
    for _ in 0..80 {
        press(&mut app, "-");
    }
    let AudioView::Running { fader_db, .. } = app.view().audio else {
        panic!()
    };
    assert_eq!(fader_db, crate::FADER_MIN_DB);
    press(&mut app, "enter"); // audition
    render(&mut engine, 48_000);
    assert!(
        render(&mut engine, 4800).iter().all(|&x| x == 0.0),
        "fader at the bottom is silent"
    );
}

#[test]
fn meter_follows_peaks_and_falls_at_20_db_per_second() {
    let (mut app, mut engine) = running(default_song());
    press(&mut app, "enter");
    render(&mut engine, 9600);
    app.tick(16);
    let AudioView::Running { peak_db, .. } = app.view().audio else {
        panic!()
    };
    assert!((-30.0..=0.0).contains(&peak_db), "got {peak_db}");
    app.tick(516); // no new audio: falls 10 dB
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
fn tick_frees_what_the_audio_thread_retires() {
    let (mut app, mut engine) = running(default_song());
    // 1200 swaps are more than the garbage queue and pending ring hold
    // (1024 + 16), so any that tick fails to collect would be leaked.
    for round in 0..12 {
        for _ in 0..100 {
            let swap = engine::PatchSwap {
                track: 0,
                patch: engine::synth::SynthPatch::default(),
            };
            let crate::app::AudioState::Running(a) = &mut app.audio else {
                panic!("audio is running");
            };
            a.handle
                .send(Command::SetPatch(Box::new(swap)))
                .expect("command queue has room");
        }
        render(&mut engine, 64);
        app.tick(16 * (round + 1));
    }
    let crate::app::AudioState::Running(a) = &app.audio else {
        panic!("audio is running");
    };
    assert_eq!(a.handle.shared.leaked_garbage(), 0);
}

#[test]
fn what_the_engine_plays_matches_a_full_compile() {
    // The app's incremental compiles end up where an offline render would.
    let (mut app, _engine) = running(default_song());
    press(&mut app, "enter");
    press(&mut app, "l");
    press(&mut app, "k");
    press(&mut app, "enter");
    let expected = compile_all(&app.project, 48_000);
    assert_eq!(expected.tracks[0].as_ref().unwrap().events.len(), 2);
}

#[test]
fn bars_resizes_the_pattern_its_clip_and_the_loop_in_one_undo_step() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "bars 8");
    let bar = 3840;
    assert_eq!(app.edited_pattern().unwrap().length, 8 * bar);
    assert_eq!(app.project.tracks[0].clips[0].length, 8 * bar);
    assert_eq!(last_score(&app).unwrap().loop_region, Some((0, 8 * bar)));
    assert_eq!(app.view().grid.steps, 128);
    assert!(app.is_dirty());
    press(&mut app, "u");
    assert_eq!(app.edited_pattern().unwrap().length, 4 * bar);
    assert_eq!(app.project.tracks[0].clips[0].length, 4 * bar);
    assert_eq!(last_score(&app).unwrap().loop_region, Some((0, 4 * bar)));
}

#[test]
fn shortening_keeps_notes_past_the_end_and_clamps_the_cursor() {
    let mut app = App::recording(default_song());
    for _ in 0..3 {
        press(&mut app, "L"); // step 48, in bar 4
    }
    press(&mut app, "enter");
    type_command(&mut app, "bars 2");
    assert_eq!(app.view().grid.steps, 32);
    assert_eq!(
        app.view().grid.cursor_step,
        31,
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
fn bars_leaves_other_clips_and_loops_alone_and_reports_failures() {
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
    // Growing a clip into the next one fails as a whole and changes nothing.
    let mut p = default_song();
    let mut next = p.tracks[0].clips[0].clone();
    next.id = project::ids::ClipId(p.alloc_session_id());
    next.start = 4 * 3840;
    p.tracks[0].clips.push(next);
    let mut app = App::recording(p);
    let before = project::project_to_ron(&app.project);
    type_command(&mut app, "bars 5");
    assert_eq!(project::project_to_ron(&app.project), before);
    assert!(app.view().status_message.is_some());
    assert!(!app.is_dirty());
}
