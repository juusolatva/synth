//! Transport keys, play-from-cursor, loop and playhead.

use engine::{Command, TransportCmd};

use super::{last_score, one_bar_song, press, render, running, sent};
use crate::{App, default_song};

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
fn the_playhead_and_position_are_published() {
    let (mut app, mut engine) = running(default_song());
    assert_eq!(app.roll_playhead_tick(), Some(0));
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
    assert_eq!(app.roll_playhead_tick(), Some(v.transport.playhead_tick));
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
    assert_eq!(app.roll_playhead_tick(), None);
}
