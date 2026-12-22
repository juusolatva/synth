//! A lost stream is rebuilt: the headline proof (an unplugged device recovers
//! through a rebuild), backoff, fallbacks, restart and what is carried over.

use engine::build::mixer_commands;
use engine::state::MixerState;
use engine::{Command, Engine, EngineConfig, StreamErrorCode, TransportCmd};
use project::compile::compile_all;
use project::edit::Edit;
use project::model::{EffectKind, InsertModel, Project};

use super::fake_backend::{Ev, FakeBackend, Rig, fails};
use super::{note_pitches, type_command};
use crate::view::AudioView;
use crate::{App, Fallback, RecoveryPolicy, default_song};

/// Three tracks (slots 0 to 2), each with an Eq and a Filter insert.
pub(super) fn three_tracks() -> Project {
    let mut p = default_song();
    let first = p.tracks[0].clone();
    p.tracks.clear();
    for i in 0..3u8 {
        let mut t = first.clone();
        t.id = project::ids::TrackId(u32::from(i) + 1);
        t.slot = project::ids::Slot(i);
        t.strip.inserts = [EffectKind::Eq, EffectKind::Filter]
            .map(|kind| InsertModel {
                kind,
                ..InsertModel::default()
            })
            .to_vec();
        p.tracks.push(t);
    }
    p
}

/// The mixer of a fresh bare engine fed `mixer_commands(project)`.
pub(super) fn fresh_mixer(project: &Project, rate: u32) -> MixerState {
    let (mut engine, mut handle) = Engine::bare(EngineConfig { sample_rate: rate });
    handle.send_batch(mixer_commands(project, rate)).unwrap();
    engine.process(&mut [0.0; 128]);
    engine.mixer_state()
}

/// Everything about the mixer except the master fader, which the tests move.
fn mixer_without_master_fader(mut state: MixerState) -> MixerState {
    state.master.fader_db = 0.0;
    state
}

fn assert_engine_mirrors_project(rig: &Rig) {
    let rate = rig.fake.rate;
    let want = fresh_mixer(&rig.app.project, rate);
    let got = rig.engine().mixer_state();
    assert_eq!(
        mixer_without_master_fader(got),
        mixer_without_master_fader(want)
    );
    let score = rig.engine().score().expect("a score was sent");
    let expected = compile_all(&rig.app.project, rate);
    assert_eq!(
        (
            &score.tracks,
            &score.tempo,
            score.loop_region,
            score.song_end
        ),
        (
            &expected.tracks,
            &expected.tempo,
            expected.loop_region,
            expected.song_end
        )
    );
}

/// Plays for 500 ms with the master fader at -6 dB, then returns the playhead.
fn play_with_quiet_master(rig: &mut Rig) -> i64 {
    super::master_fader_keys(&mut rig.app, "j", 6);
    rig.press("space");
    rig.run(500);
    rig.playhead()
}

#[test]
fn unplugged_device_recovers_through_a_rebuild() {
    let mut rig = Rig::start(three_tracks(), []);
    let tick = play_with_quiet_master(&mut rig);
    assert!(tick > 800, "the transport ran: {tick}");
    let old = std::sync::Arc::downgrade(&rig.shared());
    rig.unplug();
    rig.run_until_rebuilt(2);
    assert_eq!(
        rig.fake.events(),
        [
            Ev::Open(Fallback::Requested),
            Ev::Close,
            Ev::Open(Fallback::Requested)
        ]
    );
    assert!(old.upgrade().is_none(), "the old shared state was freed");
    assert!(
        (rig.playhead() - tick).abs() <= 3,
        "{} vs {tick}",
        rig.playhead()
    );
    assert!(rig.shared().is_playing() && rig.app.playing);
    assert_eq!(rig.shared().stream_error(), StreamErrorCode::None);
    assert_engine_mirrors_project(&rig);
    assert_eq!(rig.engine().mixer_state().master.fader_db, -6.0);
    assert!(matches!(
        rig.audio_view(),
        AudioView::Running { fader_db, .. } if fader_db == -6.0
    ));
}

#[test]
fn rebuild_restores_paused_transport_without_play() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.press("space");
    rig.run(300);
    rig.send(Command::Transport(TransportCmd::Pause));
    let tick = rig.playhead();
    assert!(tick > 300 && !rig.shared().is_playing());
    rig.unplug();
    rig.run_until_rebuilt(2);
    assert!((rig.playhead() - tick).abs() <= 3);
    assert!(!rig.shared().is_playing() && !rig.app.playing);
}

#[test]
fn rebuild_while_device_still_gone_backs_off() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.fake.script.extend(fails(3));
    rig.run(10);
    rig.unplug();
    rig.run_until(100, |r| r.fake.closes() == 1);
    let lost_at = rig.fake.log.last().unwrap().0;
    // Nothing happens before `next_try_ms`; the view counts down.
    rig.run(249);
    assert_eq!(
        rig.fake.opens(),
        2,
        "one failed attempt, none before 250 ms"
    );
    assert!(matches!(
        rig.audio_view(),
        AudioView::Recovering {
            failures: 1,
            retry_in_ms: 1,
            ..
        }
    ));
    rig.run_until_rebuilt(5);
    let times: Vec<u64> = rig
        .fake
        .open_times()
        .iter()
        .skip(1)
        .map(|t| t - lost_at)
        .collect();
    assert_eq!(times, [0, 250, 750, 1750]);
}

#[test]
fn fallback_ladder() {
    use Fallback::{DefaultDevice as D, Requested as R, SystemDefault as S};
    let table = [R, R, R, R, D, D, S, S, R, S, S, S, R];
    let policy = RecoveryPolicy::default();
    let got: Vec<_> = (0..=12).map(|n| policy.fallback_for(n)).collect();
    assert_eq!(got, table);
    let mut rig = Rig::start(three_tracks(), []);
    rig.fake.script.extend(fails(12));
    rig.unplug();
    rig.run_until_rebuilt(14);
    assert_eq!(rig.fake.fallbacks()[1..], table);
}

#[test]
fn a_pinned_output_never_falls_back() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.app.pin_output();
    rig.fake.script.extend(fails(12));
    rig.unplug();
    rig.run_until_rebuilt(14);
    assert!(
        rig.fake
            .fallbacks()
            .iter()
            .all(|f| *f == Fallback::Requested)
    );
}

#[test]
fn backoff_table() {
    let waits: Vec<u64> = (0..=8).map(RecoveryPolicy::backoff_ms).collect();
    assert_eq!(waits, [0, 250, 500, 1000, 2000, 4000, 5000, 5000, 5000]);
}

#[test]
fn backoff_stays_pinned_in_a_long_outage() {
    let long = "x".repeat(1000);
    let mut rig = Rig::start(three_tracks(), []);
    rig.fake.script.extend(std::iter::repeat_n(Err(long), 25));
    rig.unplug();
    rig.run_until(100, |r| r.fake.closes() == 1);
    rig.run_until(200_000, |r| r.fake.opens() >= 26);
    let times = rig.fake.open_times();
    let gaps: Vec<u64> = times.windows(2).skip(6).map(|w| w[1] - w[0]).collect();
    assert!(gaps.iter().all(|g| *g == 5000), "{gaps:?}");
    let AudioView::Recovering {
        last_error,
        failures,
        ..
    } = rig.audio_view()
    else {
        panic!("still recovering");
    };
    assert_eq!(failures, 25);
    assert!(last_error.unwrap().len() <= 160);
    assert_eq!(rig.fake.closes(), 1);
}

#[test]
fn fallback_success_does_not_autoplay() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.press("space");
    rig.run(500);
    let tick = rig.playhead();
    rig.fake.script.extend(fails(4));
    rig.unplug();
    rig.run_until_rebuilt(6);
    assert_eq!(rig.fake.fallbacks().last(), Some(&Fallback::DefaultDevice));
    assert!((rig.playhead() - tick).abs() <= 3);
    assert!(!rig.shared().is_playing() && !rig.app.playing);
    rig.run(20_000);
    let status = rig.status().unwrap();
    assert!(status.contains("Audio restored on") && status.contains("fallback"));
    assert_eq!(
        rig.fake.opens(),
        6,
        "no return to the requested device by itself"
    );
}

#[test]
fn audio_restart_after_fallback_returns_to_requested() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.fake.script.extend(fails(4));
    rig.unplug();
    rig.run_until_rebuilt(6);
    type_command(&mut rig.app, "audio-restart");
    rig.run(5);
    let events = rig.fake.events();
    assert_eq!(
        events[events.len() - 2..],
        [Ev::Close, Ev::Open(Fallback::Requested)]
    );
    assert!(rig.is_running());
}

#[test]
fn audio_restart_in_disabled_is_a_status_only() {
    let mut rig = Rig::without_stream(App::new(), []);
    type_command(&mut rig.app, "ar");
    rig.run(3);
    assert!(rig.fake.log.is_empty());
    assert_eq!(rig.status().as_deref(), Some("audio disabled (--no-audio)"));
}

#[test]
fn audio_restart_failing_again_stays_failed() {
    let app = App::with_audio_error(three_tracks(), None, "no device".into());
    let mut rig = Rig::without_stream(app, [Err("still no device".to_owned())]);
    type_command(&mut rig.app, "ar");
    rig.run(3);
    assert_eq!(rig.fake.events(), [Ev::Open(Fallback::Requested)]);
    assert_eq!(
        rig.audio_view(),
        AudioView::Failed("still no device".into())
    );
}

#[test]
fn restart_command_from_failed_startup() {
    let app = App::with_audio_error(three_tracks(), None, "no device".into());
    let mut rig = Rig::without_stream(app, []);
    type_command(&mut rig.app, "ar");
    rig.run(5);
    assert!(rig.is_running());
    assert_eq!(rig.fake.events(), [Ev::Open(Fallback::Requested)]);
    assert_engine_mirrors_project(&rig);
    let status = rig.status().unwrap();
    assert!(status.starts_with("Audio started on"), "{status}");
}

#[test]
fn restart_command_from_failed_startup_reports_a_failed_open_as_an_error() {
    let app = App::with_audio_error(three_tracks(), None, "no device".into());
    let mut rig = Rig::without_stream(app, [Err("still nothing".to_owned())]);
    type_command(&mut rig.app, "ar");
    rig.run(5);
    assert!(rig.app.status_is_error());
    assert!(rig.status().unwrap().contains("Audio restart failed"));
}

#[test]
fn startup_engine_matches_project() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.run(5);
    assert_engine_mirrors_project(&rig);
    let before = note_pitches(&rig.app).len();
    rig.press("enter");
    if note_pitches(&rig.app).len() < before {
        rig.press("enter");
    }
    let mut loudest = f32::MIN;
    for _ in 0..60 {
        rig.step();
        if let AudioView::Running { peak_db, .. } = rig.audio_view() {
            loudest = loudest.max(peak_db);
        }
    }
    assert!(loudest > -60.0, "the audition sounded: {loudest} dB");
}

#[test]
fn late_error_on_old_shared_is_ignored() {
    let mut rig = Rig::start(three_tracks(), []);
    let old = rig.shared();
    rig.unplug();
    rig.run_until_rebuilt(2);
    old.set_stream_error(StreamErrorCode::DeviceNotAvailable);
    rig.run(50);
    assert_eq!((rig.fake.opens(), rig.fake.closes()), (2, 1));
    assert!(rig.is_running());
}

#[test]
fn old_handle_dropped_after_close() {
    let mut rig = Rig::start(three_tracks(), []);
    let old = std::sync::Arc::downgrade(&rig.shared());
    rig.unplug();
    rig.run_until_rebuilt(2);
    assert_eq!(rig.fake.handle_alive_at_close, [true], "close came first");
    assert!(old.upgrade().is_none());
}

#[test]
fn loss_during_recovering_does_not_close_twice() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.fake.script.extend(fails(3));
    rig.unplug();
    rig.run_until(100, |r| r.is_recovering());
    rig.run(300);
    type_command(&mut rig.app, "ar");
    rig.run_until_rebuilt(5);
    assert_eq!(rig.fake.closes(), 1);
}

#[test]
fn play_key_in_the_attach_tick_is_not_double_sent() {
    for playing in [false, true] {
        let mut rig = Rig::start(three_tracks(), []);
        if playing {
            rig.press("space");
            rig.run(100);
        }
        rig.unplug();
        rig.run_until(100, |r| r.fake.closes() == 1);
        rig.run_until(100, |r| r.fake.opens() == 2);
        // The key arrives after supervision in the tick that attached.
        rig.press("space");
        rig.run(5);
        assert_eq!(
            rig.shared().is_playing(),
            !playing,
            "playing before: {playing}"
        );
        assert_eq!(rig.app.playing, !playing);
    }
}

#[test]
fn sample_rate_change_recompiles_the_score() {
    let mut project = three_tracks();
    project.timing.tempo = vec![
        project::model::TempoPoint {
            tick: 0,
            bpm: 120.0,
        },
        project::model::TempoPoint {
            tick: 1920,
            bpm: 90.0,
        },
    ];
    let mut rig = Rig::start(project, [Ok(44_100), Ok(48_000)]);
    rig.run(5);
    let before = rig.engine().score().unwrap().tempo.clone();
    rig.unplug();
    rig.run_until_rebuilt(2);
    rig.run(5);
    let after = rig.engine().score().unwrap().tempo.clone();
    let ratio = after[1].start_frame as f64 / before[1].start_frame as f64;
    assert!((ratio - 48_000.0 / 44_100.0).abs() < 1e-3, "ratio {ratio}");
    assert_engine_mirrors_project(&rig);
}

#[test]
fn informational_codes_do_not_rebuild() {
    let mut rig = Rig::start(three_tracks(), []);
    for code in [
        StreamErrorCode::DeviceChanged,
        StreamErrorCode::RealtimeDenied,
    ] {
        rig.raise(code);
        rig.run(2);
        assert_eq!(rig.status(), Some(format!("Audio: {code:?}")));
        assert_eq!(rig.shared().stream_error(), StreamErrorCode::None);
    }
    assert_eq!((rig.is_running(), rig.fake.closes()), (true, 0));
}

#[test]
fn informational_overwrite_is_documented() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.raise(StreamErrorCode::DeviceChanged);
    rig.raise(StreamErrorCode::RealtimeDenied);
    rig.run(2);
    assert_eq!(rig.status().as_deref(), Some("Audio: RealtimeDenied"));
    assert_eq!((rig.is_running(), rig.fake.closes()), (true, 0));
}

#[test]
fn xruns_accumulate_across_rebuilds() {
    let mut rig = Rig::start(three_tracks(), []);
    (0..3).for_each(|_| rig.shared().note_xrun());
    rig.unplug();
    rig.run_until_rebuilt(2);
    (0..2).for_each(|_| rig.shared().note_xrun());
    assert!(matches!(
        rig.audio_view(),
        AudioView::Running { xruns: 5, .. }
    ));
}

#[test]
fn edits_while_recovering_are_applied_on_attach() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.fake.script.push_back(Err("gone".to_owned()));
    rig.unplug();
    rig.run_until(100, |r| r.is_recovering());
    let mut strip = rig.app.project.tracks[1].strip.clone();
    strip.fader_db = -9.0;
    let track = rig.app.project.tracks[1].id;
    assert!(rig.app.edit("Fader", Edit::SetStrip { track, strip }, None));
    rig.press("enter");
    rig.run_until_rebuilt(3);
    rig.run(5);
    assert_engine_mirrors_project(&rig);
    assert_eq!(
        rig.engine().mixer_state().tracks[1]
            .as_ref()
            .unwrap()
            .fader_db,
        -9.0
    );
}

#[test]
fn keys_say_audio_not_running_while_recovering() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.fake.script.push_back(Err("gone".to_owned()));
    rig.unplug();
    rig.run_until(100, |r| r.is_recovering());
    for key in ["space", "P"] {
        rig.press(key);
        assert_eq!(
            rig.status().as_deref(),
            Some("Audio is not running: nothing to play")
        );
        assert!(!rig.app.playing);
    }
}

#[test]
fn recovering_shows_the_resume_tick_and_the_reason() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.fake.script.push_back(Err("gone".to_owned()));
    rig.press("space");
    rig.run(400);
    let tick = rig.playhead();
    rig.unplug();
    rig.run_until(100, |r| r.is_recovering());
    let view = rig.app.view();
    assert_eq!(view.transport.playhead_tick, tick);
    assert!(matches!(
        view.audio,
        AudioView::Recovering { ref reason, failures: 1, .. } if reason == "DeviceNotAvailable"
    ));
    assert!(!view.transport.playing);
}

#[test]
fn a_fake_that_never_closed_is_caught() {
    let mut fake = FakeBackend::new([]);
    let _kept = crate::AudioBackend::open(&mut fake, Fallback::Requested).unwrap();
    let again = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _ = crate::AudioBackend::open(&mut fake, Fallback::Requested);
    }));
    assert!(again.is_err(), "open before close panics");
}
