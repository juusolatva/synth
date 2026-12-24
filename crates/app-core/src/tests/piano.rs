//! Piano mode: the letter keys play the edited track, with key releases and
//! without, and every note ends when its key can no longer (PLAN.md 6.6).

use engine::{Command, TransportCmd};
use project::Edit;
use project::ids::synth as ids;
use project::model::InstrumentRef;
use project::patch_param::PatchParamId;

use super::drum_grid::drum_app;
use super::fake_backend::Rig;
use super::pointer_arr::{arr_app, clip, down as press_at, ruler_cell, up as release_at};
use super::pointer_channel::{bare_snare, click as click_target, part};
use super::pointer_roll::{click, roll_app_sized};
use super::{press, sent, status, type_command};
use crate::{
    Action, App, ChannelRow, KeyChord, KeyInput, KeyPhase, Mode, RowPart, Scope, default_song,
};

/// A recording app in piano mode on a terminal that reports releases.
pub(super) fn piano_app() -> App {
    let mut app = App::recording(default_song());
    app.set_key_releases(true);
    press(&mut app, "ctrl-k");
    app
}

pub(super) fn key(app: &mut App, c: char, phase: KeyPhase) {
    app.dispatch_input(KeyInput {
        chord: KeyChord::char(c),
        phase,
    });
}

fn click_cell(app: &mut App, at: (u16, u16)) {
    press_at(app, at);
    release_at(app, at);
}

fn down(app: &mut App, c: char) {
    key(app, c, KeyPhase::Press);
}

fn up(app: &mut App, c: char) {
    key(app, c, KeyPhase::Release);
}

/// The note commands sent so far: `(on, pitch)`.
fn notes(app: &App) -> Vec<(bool, u8)> {
    sent(app)
        .iter()
        .filter_map(|c| match c {
            Command::NoteOn { pitch, .. } => Some((true, *pitch)),
            Command::NoteOff { pitch, .. } => Some((false, *pitch)),
            _ => None,
        })
        .collect()
}

fn forget_sent(app: &mut App) {
    app.recorder.as_mut().unwrap().sent.clear();
}

#[test]
fn a_press_starts_the_note_and_its_release_ends_it() {
    let mut app = piano_app();
    down(&mut app, 'a');
    assert!(sent(&app).contains(&Command::NoteOn {
        track: 0,
        pitch: 60,
        vel: 100
    }));
    app.tick(60_000);
    assert_eq!(notes(&app), [(true, 60)], "held as long as the key is");
    up(&mut app, 'a');
    assert_eq!(notes(&app), [(true, 60), (false, 60)]);
    up(&mut app, 'a');
    up(&mut app, 'q');
    assert_eq!(notes(&app).len(), 2, "a release without a held key");
}

#[test]
fn chords_sustain_and_repeats_are_ignored() {
    let mut app = piano_app();
    down(&mut app, 'a');
    down(&mut app, 'd');
    key(&mut app, 'a', KeyPhase::Repeat);
    down(&mut app, 'g');
    up(&mut app, 'd');
    assert_eq!(
        notes(&app),
        [(true, 60), (true, 64), (true, 67), (false, 64)]
    );
}

#[test]
fn a_second_press_without_a_release_ends_the_first_note() {
    let mut app = piano_app();
    down(&mut app, 'a');
    down(&mut app, 'a');
    up(&mut app, 'a');
    assert_eq!(
        notes(&app),
        [(true, 60), (false, 60), (true, 60), (false, 60)]
    );
}

#[test]
fn two_keys_on_one_pitch_end_it_with_the_last() {
    let mut app = piano_app();
    down(&mut app, ';');
    down(&mut app, 'ö');
    up(&mut app, ';');
    assert_eq!(notes(&app), [(true, 76), (true, 76)]);
    up(&mut app, 'ö');
    assert_eq!(notes(&app).last(), Some(&(false, 76)));
}

#[test]
fn a_release_matches_its_key_whatever_the_modifiers_made_of_it() {
    let mut app = piano_app();
    for (pressed, released) in [
        ('a', 'A'),
        (';', ':'),
        ('\'', '"'),
        ('\'', '*'),
        ('ö', 'Ö'),
        ('ä', 'Ä'),
    ] {
        forget_sent(&mut app);
        down(&mut app, pressed);
        up(&mut app, released);
        let sent = notes(&app);
        assert_eq!(sent.len(), 2, "{pressed} {released}");
        assert!(!sent[1].0);
    }
    forget_sent(&mut app);
    down(&mut app, 'a');
    app.dispatch_input(KeyInput {
        chord: KeyChord::ctrl('a'),
        phase: KeyPhase::Release,
    });
    assert_eq!(notes(&app), [(true, 60), (false, 60)]);
}

#[test]
fn z_and_x_move_the_octave_and_held_keys_keep_their_pitch() {
    let mut app = piano_app();
    down(&mut app, 'a');
    down(&mut app, 'x');
    assert!(app.view().status.starts_with("PIANO C5"));
    up(&mut app, 'a');
    assert_eq!(notes(&app), [(true, 60), (false, 60)]);
    for _ in 0..10 {
        down(&mut app, 'x');
    }
    down(&mut app, '\'');
    for _ in 0..20 {
        key(&mut app, 'z', KeyPhase::Repeat);
    }
    down(&mut app, 'a');
    assert_eq!(notes(&app)[2..], [(true, 125), (true, 12)]);
}

#[test]
fn octave_command_sets_and_shows_the_octave() {
    let mut app = piano_app();
    type_command(&mut app, "octave 2");
    assert_eq!(status(&app), "Octave 2");
    down(&mut app, 'a');
    assert_eq!(notes(&app), [(true, 36)]);
    type_command(&mut app, "octave 9");
    assert!(app.status_is_error());
    type_command(&mut app, "octave");
    assert_eq!(status(&app), "Octave 2");
}

#[test]
fn a_track_change_while_held_releases_on_the_old_track() {
    let mut app = piano_app();
    type_command(&mut app, "track");
    let tracks: Vec<_> = app
        .project
        .tracks
        .iter()
        .map(|t| (t.id, t.slot.0))
        .collect();
    app.ui.track = Some(tracks[0].0);
    down(&mut app, 'a');
    app.ui.track = Some(tracks[1].0);
    forget_sent(&mut app);
    up(&mut app, 'a');
    assert_eq!(
        sent(&app),
        [Command::NoteOff {
            track: tracks[0].1,
            pitch: 60
        }]
    );
}

#[test]
fn on_a_drum_track_the_white_keys_play_the_pads() {
    let mut app = drum_app(vec![]);
    app.recorder = Some(crate::outbox::Recorder::unlimited());
    app.set_key_releases(true);
    press(&mut app, "ctrl-k");
    let pads: Vec<u8> = app
        .edited_kit()
        .unwrap()
        .pads
        .iter()
        .map(|p| p.note)
        .collect();
    for c in "asdfghjkl;'wetyuop".chars() {
        down(&mut app, c);
        up(&mut app, c);
    }
    let ons: Vec<u8> = notes(&app).iter().filter(|n| n.0).map(|n| n.1).collect();
    assert_eq!(ons, pads[..pads.len().min(11)]);
}

#[test]
fn the_other_keys_keep_their_meaning() {
    let mut app = piano_app();
    press(&mut app, "right");
    assert!(app.ui.roll.cursor_tick > 0);
    for chord in ["h", "j", "k", "l", "u", "p"] {
        press(&mut app, chord);
    }
    assert!(app.ui.picker.is_none(), "p is a note");
    assert_eq!(notes(&app).iter().filter(|n| n.0).count(), 6);
    let tick = app.ui.roll.cursor_tick;
    press(&mut app, "H");
    assert!(app.ui.roll.cursor_tick < tick, "shifted keys are not notes");
    press(&mut app, "space");
    assert!(app.is_playing());
    press(&mut app, "4");
    down(&mut app, 's');
    assert_eq!(
        notes(&app).last(),
        Some(&(true, 62)),
        "sticky across screens"
    );
    // A repeat of another key acts as a press.
    press(&mut app, "2");
    let tick = app.ui.roll.cursor_tick;
    app.dispatch_input(KeyInput {
        chord: "right".parse().unwrap(),
        phase: KeyPhase::Repeat,
    });
    assert!(app.ui.roll.cursor_tick > tick);
}

#[test]
fn ctrl_k_toggles_and_esc_leaves_after_a_selection() {
    let mut app = piano_app();
    down(&mut app, 'a');
    press(&mut app, "ctrl-k");
    assert!(!app.wants_key_releases());
    assert_eq!(notes(&app), [(true, 60), (false, 60)]);
    press(&mut app, "h");
    assert_eq!(notes(&app).len(), 2, "h moves the cursor again");

    press(&mut app, "ctrl-k");
    press(&mut app, "v");
    assert_eq!(app.ui.mode, Mode::Visual);
    assert!(app.view().status.starts_with("VISUAL PIANO C4"));
    down(&mut app, 'a');
    press(&mut app, "esc");
    assert_eq!(app.ui.mode, Mode::Normal);
    assert!(app.wants_key_releases(), "the first Esc ends the selection");
    assert_eq!(notes(&app).len(), 3, "and the key is still held");
    press(&mut app, "esc");
    assert!(!app.wants_key_releases());
    assert_eq!(notes(&app).last(), Some(&(false, 60)));
}

#[test]
fn an_overlay_or_entry_releases_the_notes_and_takes_the_keys() {
    let opens: [fn(&mut App); 4] = [
        |app| press(app, "?"),
        |app| press(app, ":"),
        |app| app.dispatch(Action::PickerOpen),
        |app| {
            press(app, "3");
            press(app, "enter"); // typed entry of a parameter
        },
    ];
    for (i, open) in opens.iter().enumerate() {
        let mut app = piano_app();
        down(&mut app, 'a');
        open(&mut app);
        assert!(!app.wants_key_releases(), "{i}");
        assert_eq!(notes(&app), [(true, 60), (false, 60)], "{i}");
        down(&mut app, 's');
        assert_eq!(notes(&app).len(), 2, "{i}: not a note now");
        press(&mut app, "esc");
        assert!(app.wants_key_releases(), "{i}: back to the piano");
    }
}

#[test]
fn focus_loss_and_quit_release_the_notes() {
    let mut app = piano_app();
    down(&mut app, 'a');
    down(&mut app, 'd');
    app.release_keys();
    assert_eq!(notes(&app)[2..], [(false, 60), (false, 64)]);
    up(&mut app, 'a');
    assert_eq!(notes(&app).len(), 4);

    down(&mut app, 'a');
    forget_sent(&mut app);
    press(&mut app, "ctrl-c");
    assert_eq!(
        sent(&app),
        [
            Command::NoteOff {
                track: 0,
                pitch: 60
            },
            Command::Panic
        ]
    );
}

#[test]
fn a_new_song_forgets_the_held_keys() {
    let mut app = piano_app();
    down(&mut app, 'a');
    // Not through `:new`, whose command line releases the key first.
    app.load_project(default_song(), None);
    assert!(sent(&app).contains(&Command::Panic));
    forget_sent(&mut app);
    up(&mut app, 'a');
    assert!(sent(&app).is_empty());
}

#[test]
fn a_change_that_resets_the_voices_ends_the_held_notes_after_it() {
    let mut app = piano_app();
    down(&mut app, 'a');
    forget_sent(&mut app);
    let InstrumentRef::Synth(patch) = app.project.tracks[0].instrument else {
        panic!("a synth track");
    };
    let edit = Edit::SetPatchParam {
        patch,
        id: PatchParamId(ids::VOICES),
        value: 3.0,
    };
    assert!(app.edit("Voices", edit, None));
    app.flush();
    let off = Command::NoteOff {
        track: 0,
        pitch: 60,
    };
    assert_eq!(sent(&app).last(), Some(&off));
    forget_sent(&mut app);
    up(&mut app, 'a');
    assert!(sent(&app).is_empty(), "forgotten");
}

#[test]
fn a_device_rebuild_forgets_the_held_keys_without_a_note_off() {
    let mut rig = Rig::start(default_song(), []);
    rig.app.set_key_releases(true);
    rig.press("ctrl-k");
    down(&mut rig.app, 'a');
    // No command line or overlay: those would release the key first.
    rig.run(10);
    rig.unplug();
    rig.run_until(5_000, |r| r.fake.opens() == 2 && r.is_running());
    // The rebuild's engine never heard the key, so its release says nothing.
    rig.app.recorder = Some(crate::outbox::Recorder::unlimited());
    up(&mut rig.app, 'a');
    assert!(sent(&rig.app).is_empty());
}

#[test]
fn the_mouse_still_works_in_piano_mode() {
    let mut app = roll_app_sized(vec![], super::hit::SIZES[0]);
    app.set_key_releases(true);
    press(&mut app, "ctrl-k");
    let cell = super::pointer_roll::cell(&app, 0, 60);
    click(&mut app, crate::Button::Left, cell);
    click(&mut app, crate::Button::Left, cell); // a double click adds
    assert_eq!(app.edited_pattern().unwrap().notes.len(), 1);
    assert!(app.wants_key_releases());
}

#[test]
fn a_click_that_opens_a_picker_releases_the_notes() {
    let mut app = bare_snare();
    app.set_key_releases(true);
    press(&mut app, "ctrl-k");
    forget_sent(&mut app);
    down(&mut app, 'a');
    click_target(&mut app, part(ChannelRow::AddInsert, RowPart::Body));
    assert!(app.ui.picker.is_some());
    assert_eq!(notes(&app), [(true, 36), (false, 36)]);
}

#[test]
fn without_releases_a_tap_sounds_after_a_stop_or_seek_cut_the_note() {
    // Each of these makes the engine release every voice during playback.
    // `g` is a note here, so a click on the ruler is the way to seek to the
    // arrangement cursor.
    let cuts: [fn(&mut App); 4] = [
        |app| press(app, "space"),
        |app| press(app, "P"),
        |app| press(app, "home"),
        |app| {
            let at = ruler_cell(app, 0);
            click_cell(app, at);
        },
    ];
    for (i, cut) in cuts.iter().enumerate() {
        let mut app = arr_app(vec![clip(1, 0, 3840)], 0);
        app.set_key_releases(false);
        press(&mut app, "ctrl-k");
        type_command(&mut app, "gate 5000");
        press(&mut app, "space");
        down(&mut app, 'a');
        cut(&mut app);
        app.tick(1_000);
        forget_sent(&mut app);
        down(&mut app, 'a');
        assert_eq!(notes(&app), [(true, 60)], "{i}");
    }
}

#[test]
fn without_releases_a_seek_while_stopped_keeps_the_gated_note() {
    let mut app = App::recording(default_song());
    app.set_key_releases(false);
    press(&mut app, "ctrl-k");
    down(&mut app, 'a');
    press(&mut app, "home");
    assert_eq!(notes(&app), [(true, 60)]);
}

#[test]
fn without_releases_a_press_is_a_gate_that_repeats_extend() {
    let mut app = App::recording(default_song());
    press(&mut app, "ctrl-k");
    assert_eq!(app.key_releases(), None);
    app.set_key_releases(false);
    assert!(status(&app).contains("kitty-capable"));
    press(&mut app, "space"); // playing: piano notes still sound
    app.tick(10_000);
    down(&mut app, 'a');
    up(&mut app, 'a');
    app.tick(10_600);
    down(&mut app, 'a');
    app.tick(10_899);
    assert_eq!(notes(&app), [(true, 60)], "a repeat extends the note");
    app.tick(10_900);
    assert_eq!(notes(&app), [(true, 60), (false, 60)]);
    // Entering again says why notes do not sustain.
    press(&mut app, "ctrl-k");
    app.tick(20_000);
    press(&mut app, "ctrl-k");
    assert!(status(&app).contains("kitty-capable"));
}

#[test]
fn starting_playback_keeps_a_gated_piano_note() {
    let mut app = App::recording(default_song());
    app.set_key_releases(false);
    press(&mut app, "ctrl-k");
    down(&mut app, 'a');
    press(&mut app, "space");
    assert!(sent(&app).contains(&Command::Transport(TransportCmd::Play)));
    assert_eq!(notes(&app), [(true, 60)]);
    app.release_keys();
    assert_eq!(notes(&app), [(true, 60), (false, 60)]);
}

#[test]
fn without_releases_a_drum_key_retriggers_with_a_short_gate() {
    let mut app = drum_app(vec![]);
    app.recorder = Some(crate::outbox::Recorder::unlimited());
    app.set_key_releases(false);
    press(&mut app, "ctrl-k");
    app.tick(1_000);
    down(&mut app, 'a');
    down(&mut app, 'a');
    assert_eq!(notes(&app), [(true, 36), (true, 36)]);
    app.tick(1_200);
    assert_eq!(notes(&app).last(), Some(&(false, 36)));
}

#[test]
fn no_audio_says_so_and_holds_nothing() {
    let mut app = App::new();
    app.set_key_releases(true);
    press(&mut app, "ctrl-k");
    down(&mut app, 'a');
    assert_eq!(status(&app), "No audio");
}

#[test]
fn the_status_line_and_hints_name_the_piano() {
    let mut app = piano_app();
    app.set_viewport(crate::Viewport {
        body: crate::CellRect {
            x: 0,
            y: 3,
            w: 100,
            h: 25,
        },
        ..crate::Viewport::default()
    });
    for screen in ["1", "3", "4", "2"] {
        press(&mut app, screen);
        app.ui.status = None;
        let line = app.view().status;
        assert!(line.starts_with("PIANO C4  "), "{line}");
        assert!(line.contains("a-':notes"), "{screen}: {line}");
        assert!(line.chars().count() <= 100, "{line}");
    }
    // The Pattern screen's status line has room for all of them.
    let line = app.view().status;
    for hint in ["z/x:octave", "esc:leave", "space:play"] {
        assert!(line.contains(hint), "{hint}: {line}");
    }
    // A selection's hints do not name keys that are notes now.
    press(&mut app, "2");
    app.set_viewport(crate::Viewport {
        body: crate::CellRect {
            x: 0,
            y: 3,
            w: 160,
            h: 25,
        },
        ..crate::Viewport::default()
    });
    press(&mut app, "v");
    let line = app.view().status;
    assert!(
        line.contains("delete") && !line.contains("y:copy"),
        "{line}"
    );
}

#[test]
fn help_lists_the_piano_keys_first_while_they_play() {
    let mut app = App::new();
    press(&mut app, "?");
    let help = app.view().help.unwrap().groups;
    assert!(
        help.iter().all(|g| g.scope != Scope::Piano),
        "off: not listed"
    );
    press(&mut app, "?");
    press(&mut app, "ctrl-k");
    press(&mut app, "?");
    let help = app.view().help.unwrap().groups;
    assert_eq!(help[0].title(), "piano");
    assert!(help[0].entries.iter().any(|e| e.chords == "AltGr"));
}
