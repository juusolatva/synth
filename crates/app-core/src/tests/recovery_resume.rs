//! Where the transport resumes after a rebuild, and flapping streams.

use engine::{Command, TransportCmd};

use super::fake_backend::Rig;
use super::recovery::three_tracks;
use super::{one_bar_song, press};
use crate::view::AudioView;

#[test]
fn loss_during_a_count_in_resumes_at_zero() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.send(Command::Transport(TransportCmd::Seek(-960)));
    assert_eq!(rig.playhead(), -960);
    rig.unplug();
    rig.run_until_rebuilt(2);
    assert!(rig.playhead().abs() <= 3);
}

#[test]
fn loss_with_the_loop_on_resumes_inside_the_loop() {
    let mut rig = Rig::start(one_bar_song(), []);
    press(&mut rig.app, "space");
    rig.run(2600);
    rig.unplug();
    rig.run_until_rebuilt(2);
    let tick = rig.playhead();
    assert!((0..3840).contains(&tick), "{tick}");
    assert!(rig.shared().is_playing());
}

#[test]
fn loss_while_stopped_keeps_the_cursor_and_shows_it_while_recovering() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.send(Command::Transport(TransportCmd::Seek(1000)));
    rig.fake.script.push_back(Err("gone".to_owned()));
    rig.unplug();
    rig.run_until(100, |r| r.is_recovering());
    assert_eq!(rig.app.view().transport.playhead_tick, 1000);
    rig.run_until_rebuilt(3);
    assert!((rig.playhead() - 1000).abs() <= 3);
    assert!(!rig.shared().is_playing());
}

fn delays_close_to_open(rig: &Rig) -> Vec<u64> {
    let log = &rig.fake.log;
    let closes = log
        .iter()
        .enumerate()
        .filter(|(_, (_, e))| *e == super::fake_backend::Ev::Close);
    closes
        .filter_map(|(i, (t, _))| {
            let open = log[i..]
                .iter()
                .find(|(_, e)| matches!(e, super::fake_backend::Ev::Open(_)))?;
            Some(open.0 - t)
        })
        .collect()
}

#[test]
fn flapping_stream_keeps_backoff() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.unplug();
    rig.run_until_rebuilt(2);
    rig.run(1000);
    rig.unplug();
    rig.run_until_rebuilt(3);
    rig.run(11_000);
    rig.unplug();
    rig.run_until_rebuilt(4);
    assert_eq!(delays_close_to_open(&rig), [0, 250, 0]);
}

#[test]
fn rebuilt_stream_that_never_renders_backs_off() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.unplug();
    rig.run_until_rebuilt(2);
    rig.fake.render = false;
    rig.run_until(40_000, |r| r.fake.opens() >= 5);
    assert_eq!(delays_close_to_open(&rig)[..4], [0, 250, 500, 1000]);
    assert!(matches!(
        rig.audio_view(),
        AudioView::Running { .. } | AudioView::Recovering { .. }
    ));
}

#[test]
fn a_stop_pressed_after_the_callback_died_is_kept() {
    let mut rig = Rig::start(one_bar_song(), []);
    press(&mut rig.app, "space");
    rig.run(500);
    // The callback has died: the Stop is queued but never reaches the engine.
    press(&mut rig.app, "space");
    rig.unplug();
    rig.run_until_rebuilt(2);
    assert!(
        !rig.shared().is_playing(),
        "recovery must not restart playback"
    );
}

#[test]
fn loading_a_song_while_recovering_does_not_resume_the_old_one() {
    let mut rig = Rig::start(three_tracks(), []);
    press(&mut rig.app, "space");
    rig.run(1500);
    assert!(rig.playhead() > 0);
    rig.fake.script.push_back(Err("gone".to_owned()));
    rig.unplug();
    rig.run_until(100, |r| r.is_recovering());
    rig.app.load_project(one_bar_song(), None);
    rig.run_until_rebuilt(3);
    assert!(!rig.app.playing && !rig.shared().is_playing());
    assert!(rig.playhead().abs() <= 3, "{}", rig.playhead());
}

#[test]
fn home_while_recovering_resumes_at_zero() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.send(Command::Transport(TransportCmd::Seek(1000)));
    rig.fake.script.push_back(Err("gone".to_owned()));
    rig.unplug();
    rig.run_until(100, |r| r.is_recovering());
    assert_eq!(rig.app.view().transport.playhead_tick, 1000);
    rig.press("home");
    assert!(rig.status().unwrap().contains("reconnecting"));
    assert_eq!(rig.app.view().transport.playhead_tick, 0);
    rig.run_until_rebuilt(3);
    assert!(rig.playhead().abs() <= 3, "{}", rig.playhead());
}

#[test]
fn home_without_audio_says_so() {
    let mut app = crate::App::with_audio_error(three_tracks(), None, "no device".into());
    press(&mut app, "home");
    assert!(app.status_is_error());
    assert!(super::status(&app).contains("not running"));
}

/// The engine has one play start, set by every `Seek`, so a rebuild's resume
/// `Seek` replaces the original one (PLAN.md 2.6): Stop returns to where the
/// stream was lost.
#[test]
fn stop_after_a_rebuild_returns_to_the_loss_position() {
    const ORIGINAL_START: i64 = 4800;
    let mut rig = Rig::start(three_tracks(), []);
    rig.send(Command::Transport(TransportCmd::Seek(ORIGINAL_START)));
    rig.press("space");
    rig.run(1500);
    let lost = rig.playhead();
    assert!(lost > ORIGINAL_START + 1200, "{lost}");
    rig.unplug();
    rig.run_until_rebuilt(2);
    assert!(rig.playhead() > ORIGINAL_START);
    rig.press("space");
    rig.run(20);
    assert!(!rig.shared().is_playing());
    let stopped = rig.playhead();
    assert!((stopped - lost).abs() <= 10, "{stopped} vs lost {lost}");
    assert!(stopped - ORIGINAL_START > 1000, "{stopped}");
}

#[test]
fn home_pressed_after_the_callback_died_resumes_at_zero() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.press("space");
    rig.run(2000);
    assert!(rig.playhead() > 1500, "{}", rig.playhead());
    // The callback has died: the Seek(0) is queued but never reaches the engine,
    // and the supervisor has not noticed yet.
    rig.press("home");
    rig.unplug();
    rig.run_until_rebuilt(2);
    assert!(rig.playhead() < 200, "{}", rig.playhead());
    assert!(rig.shared().is_playing());
}
