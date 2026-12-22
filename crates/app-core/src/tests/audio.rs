//! Audio attach, audition and the real engine.

use engine::{Command, Engine, EngineConfig};
use project::compile::compile_all;

use super::fake_backend::Rig;
use super::{
    last_instrument_patch, last_patch, last_score, one_bar_song, press, render, running, sent,
    type_command,
};
use crate::view::AudioView;
use crate::{Action, App, default_song};

fn count(cmds: &[Command], is: fn(&Command) -> bool) -> usize {
    cmds.iter().filter(|c| is(c)).count()
}

/// The default song with tracks in the given slots (all on the one pattern).
fn song_with_slots(slots: &[u8]) -> project::Project {
    let mut p = default_song();
    let first = p.tracks[0].clone();
    p.tracks.clear();
    for (i, &slot) in slots.iter().enumerate() {
        let mut t = first.clone();
        t.id = project::ids::TrackId(u32::try_from(i).unwrap() + 1);
        t.slot = project::ids::Slot(slot);
        p.tracks.push(t);
    }
    p
}

#[test]
fn attaching_audio_sends_the_mixer_and_the_score_in_one_batch() {
    let app = App::recording(default_song());
    let cmds = sent(&app);
    assert!(matches!(cmds[0], Command::BatchBegin));
    assert!(matches!(cmds[cmds.len() - 1], Command::BatchEnd));
    assert_eq!(
        (
            count(cmds, |c| matches!(c, Command::AddStrip(_))),
            count(cmds, |c| matches!(c, Command::SetInstrument(_))),
            count(cmds, |c| matches!(c, Command::SetRouting(_))),
            count(cmds, |c| matches!(c, Command::SetScore(_))),
        ),
        (2, 1, 1, 1),
        "the track strip and the master strip"
    );
    let (track, patch) = last_patch(&app).unwrap();
    assert_eq!(track, 0);
    assert_eq!(patch, engine::offline::slot0_patch(&app.project));
    let score = last_score(&app).unwrap();
    assert_eq!(score.loop_region, Some((0, 15360)));
}

#[test]
fn startup_sends_one_batch_with_every_track() {
    let app = App::recording(song_with_slots(&[0, 1, 2]));
    let cmds = sent(&app);
    assert_eq!(
        (
            count(cmds, |c| matches!(c, Command::BatchBegin)),
            count(cmds, |c| matches!(c, Command::BatchEnd)),
            count(cmds, |c| matches!(c, Command::AddStrip(_))),
            count(cmds, |c| matches!(c, Command::SetInstrument(_))),
            count(cmds, |c| matches!(c, Command::SetRouting(_))),
            count(cmds, |c| matches!(c, Command::SetScore(_))),
        ),
        (1, 1, 4, 3, 1, 1)
    );
    for slot in 0..3 {
        assert!(last_instrument_patch(&app, slot).is_some(), "slot {slot}");
    }
}

#[test]
fn a_song_without_a_slot_0_track_removes_the_default_strip() {
    let app = App::recording(song_with_slots(&[2]));
    assert!(sent(&app).contains(&Command::RemoveStrip(engine::mixer::StripRef::Track(0))));
}

#[test]
fn audition_goes_to_the_track_that_owns_the_pattern() {
    let mut app = App::recording(song_with_slots(&[2]));
    app.tick(1000);
    press(&mut app, "enter");
    assert!(matches!(
        sent(&app).last(),
        Some(Command::NoteOn { track: 2, .. })
    ));
    app.tick(1200);
    assert_eq!(
        sent(&app).last(),
        Some(&Command::NoteOff {
            track: 2,
            pitch: 60
        })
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
    // Intentional change (M12 S7): the range is the project's -120..6 and
    // the display shows "-inf" at or below -90 dB.
    let (mut app, mut engine) = running(default_song());
    for _ in 0..80 {
        press(&mut app, "+");
    }
    assert_eq!(displayed_fader_db(&app), crate::FADER_MAX_DB);
    for _ in 0..80 {
        press(&mut app, "-");
    }
    let bottom = displayed_fader_db(&app);
    assert_eq!(bottom, project::validate::FADER_MIN_DB);
    assert!(bottom <= crate::FADER_MIN_DB, "shown as -inf");
    assert_eq!(crate::FADER_MIN_DB, -90.0);
    press(&mut app, "enter"); // audition
    render(&mut engine, 48_000);
    assert!(
        render(&mut engine, 4800).iter().all(|&x| x == 0.0),
        "fader at the bottom is silent"
    );
}

fn displayed_fader_db(app: &App) -> f32 {
    let AudioView::Running { fader_db, .. } = app.view().audio else {
        panic!("not running")
    };
    fader_db
}

#[test]
fn master_fader_edit_is_undoable_dirty_and_saved() {
    let (mut app, mut engine) = running(default_song());
    assert!(!app.is_dirty());
    for _ in 0..3 {
        press(&mut app, "-");
    }
    assert!(app.is_dirty());
    assert_eq!(app.project.mixer.master.fader_db, -3.0);
    assert_eq!(displayed_fader_db(&app), -3.0);
    engine.process(&mut [0.0; 128]);
    assert_eq!(engine.mixer_state().master.fader_db, -3.0);
    press(&mut app, "u");
    assert_eq!(
        app.project.mixer.master.fader_db, 0.0,
        "a held key is one undo step"
    );
    assert_eq!(displayed_fader_db(&app), 0.0);
    press(&mut app, "ctrl-r");
    assert_eq!(app.project.mixer.master.fader_db, -3.0);
    let path = super::temp_path("master-fader");
    type_command(&mut app, &format!("w {}", path.display()));
    assert!(!app.is_dirty(), "saved");
    let loaded = project::file::load_project(&path).expect("loads");
    super::cleanup(&path);
    assert_eq!(loaded.mixer.master.fader_db, -3.0);
}

#[test]
fn master_fader_works_without_an_engine() {
    let mut app = App::new();
    press(&mut app, "-");
    assert_eq!(app.project.mixer.master.fader_db, -1.0);
    assert!(app.is_dirty());
}

#[test]
fn master_fader_survives_recovery_rebuild() {
    let mut rig = Rig::start(default_song(), []);
    for _ in 0..6 {
        rig.app.dispatch(Action::MasterFaderDown);
    }
    rig.run(50);
    rig.unplug();
    rig.run_until_rebuilt(2);
    rig.run(50);
    assert_eq!(rig.engine().mixer_state().master.fader_db, -6.0);
    assert_eq!(displayed_fader_db(&rig.app), -6.0);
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

/// The displayed `(peak_db, peak_hold_db)`.
fn meter_of(app: &App) -> (f32, f32) {
    let AudioView::Running {
        peak_db,
        peak_hold_db,
        ..
    } = app.view().audio
    else {
        panic!("not running")
    };
    (peak_db, peak_hold_db)
}

#[test]
fn meter_animates_over_ticks() {
    let (mut app, mut engine) = running(default_song());
    press(&mut app, "enter"); // a note that sounds for 200 ms
    let mut seen: Vec<f32> = Vec::new();
    let mut now = 0;
    for _ in 0..12 {
        render(&mut engine, 768); // 16 ms of audio
        now += 16;
        app.tick(now);
        let (peak, hold) = meter_of(&app);
        assert!(hold >= peak, "the hold is never below the bar");
        if !seen.contains(&peak) {
            seen.push(peak);
        }
    }
    assert!(seen.len() >= 2, "peak_db moved: {seen:?}");
    let (loud, _) = meter_of(&app);
    app.dispatch(Action::Quit); // sends Panic
    for _ in 0..40 {
        render(&mut engine, 768);
        now += 16;
        app.tick(now);
    }
    let (after, hold) = meter_of(&app);
    assert!(after < loud, "{loud} -> {after}");
    assert!(hold >= after);
}

#[test]
fn the_hold_stays_while_the_bar_falls() {
    let (mut app, mut engine) = running(default_song());
    press(&mut app, "enter");
    render(&mut engine, 9600);
    app.tick(16);
    let (peak, hold) = meter_of(&app);
    assert_eq!(peak, hold, "a new peak sets both");
    app.tick(516); // 500 ms: the bar falls 10 dB, the hold stays
    let (peak2, hold2) = meter_of(&app);
    assert!((peak2 - (peak - 10.0)).abs() < 1e-3);
    assert_eq!(hold2, hold);
    app.tick(2016); // 1500 ms later: the hold has been 2 s without a new peak
    let (_, hold3) = meter_of(&app);
    assert!(hold3 < hold, "{hold} -> {hold3}");
}

#[test]
fn cpu_rises_instantly_decays_slowly() {
    let mut rig = Rig::start(default_song(), []);
    let cpu_of = |rig: &Rig| match rig.audio_view() {
        AudioView::Running { cpu, .. } => cpu,
        other => panic!("{other:?}"),
    };
    rig.shared().publish_cpu_load(0.8);
    rig.app.tick(16);
    assert!((cpu_of(&rig) - 0.8).abs() < 1e-3, "rises at once");
    rig.app.tick(116); // nothing new: 100 ms decay toward 0
    let after = cpu_of(&rig);
    assert!(after < 0.8 && after > 0.4, "decays slowly: {after}");
    rig.shared().publish_cpu_load(0.9);
    rig.app.tick(132);
    assert!((cpu_of(&rig) - 0.9).abs() < 1e-3, "rises at once again");
}
