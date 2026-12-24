//! `TransportCmd::PlayAfter`: the count-in before the song.

mod common;

use common::clock::{PLAIN, Rig, Timebase};
use common::*;
use engine::{Command, TransportCmd};
use project::timing::{Tick, tick_of};

const BLOCK: i64 = 64;
const PITCH: u8 = 60;

fn count_in(ticks: Tick) -> TransportCmd {
    TransportCmd::PlayAfter(ticks)
}

/// A rig with a note at the start and one at bar 2, counting one bar in from
/// the start, one block into it.
fn counting() -> Rig {
    let notes = vec![note(0, BEAT, PITCH, 100), note(2 * BAR, BEAT, 72, 100)];
    let mut rig = Rig::with_score(PLAIN.song(notes, None));
    rig.transport(count_in(BAR));
    rig.run(BLOCK);
    rig
}

#[test]
fn the_song_starts_on_the_frame_the_count_in_ends() {
    // Odd tempos, so that a bar is not a whole number of blocks.
    let cases = [(44_100, 120.0), (48_000, 97.0), (44_100, 133.0)];
    for (sample_rate, bpm) in cases {
        let base = Timebase { sample_rate, bpm };
        for start in [0, BAR + BEAT] {
            let notes = vec![
                note(start, BEAT, PITCH, 100),
                note(start + 7, BEAT, 62, 100),
            ];
            let mut rig = Rig::new(sample_rate);
            rig.send(Command::SetScore(base.song(notes, None)));
            rig.transport(TransportCmd::Seek(start));
            rig.transport(count_in(BAR));
            let lead = base.count_in_frames(BAR);
            assert!(lead > base.frame(BAR), "the case rounds up");
            rig.run(lead + BLOCK * 20);
            let first = base.frame(start);
            let want = [(lead, PITCH), (lead + base.frame(start + 7) - first, 62)];
            assert_eq!(rig.ons(), want, "{sample_rate} {bpm} from {start}");
        }
    }
}

#[test]
fn the_playhead_waits_while_the_ticks_left_count_down() {
    // A bar of whole blocks, then one that has to be rounded up.
    for bpm in [120.0, 97.0] {
        count_down(Timebase { bpm, ..PLAIN });
    }
}

fn count_down(base: Timebase) {
    let start = BAR + BEAT;
    let mut rig = Rig::with_score(base.song(vec![], None));
    rig.transport(TransportCmd::Seek(start));
    rig.run(BLOCK);
    let shared = std::sync::Arc::clone(&rig.handle.shared);
    assert_eq!(shared.count_in_ticks(), 0);
    rig.transport(count_in(BAR));
    let mut left = BAR;
    let lead = base.count_in_frames(BAR);
    for block in 1..lead / BLOCK {
        rig.run(BLOCK);
        let now = shared.count_in_ticks();
        assert!(now > 0 && now <= left, "block {block}: {now} after {left}");
        assert!(shared.is_playing());
        assert_eq!(shared.playhead_ticks(), start);
        left = now;
    }
    assert!(left < 3, "{left}");
    rig.run(BLOCK);
    assert_eq!(shared.count_in_ticks(), 0);
    assert_eq!(shared.playhead_ticks(), start);
    rig.run(BLOCK * 25);
    let played = base.frame(start) + BLOCK * 25;
    assert_eq!(shared.playhead_ticks(), tick_of(played, &base.tempo()));
}

#[test]
fn a_count_in_after_a_pause_on_a_note_is_silent() {
    let mut rig = Rig::with_score(PLAIN.song(vec![note(0, BEAT, PITCH, 100)], None));
    rig.transport(TransportCmd::Play);
    rig.run(BLOCK);
    assert_eq!(rig.ons(), [(0, PITCH)], "paused right after the note-on");
    rig.transport(TransportCmd::Pause);
    rig.transport(count_in(BAR));
    rig.run(PLAIN.count_in_frames(BAR));
    assert_eq!(rig.ons(), [(0, PITCH)]);
}

#[test]
fn keys_sound_during_the_count_in() {
    let mut rig = counting();
    rig.key(64, 100);
    rig.run(BLOCK);
    assert_eq!(rig.ons(), [(BLOCK, 64)]);
}

#[test]
fn stop_and_pause_end_the_count_in_at_the_start_position() {
    for halt in [TransportCmd::Stop, TransportCmd::Pause] {
        let mut rig = counting();
        rig.transport(halt);
        rig.run(BLOCK);
        let shared = &rig.handle.shared;
        assert_eq!(shared.count_in_ticks(), 0, "{halt:?}");
        assert!(!shared.is_playing(), "{halt:?}");
        assert_eq!(shared.playhead_ticks(), 0, "{halt:?}");
        assert_eq!(rig.ons(), [], "{halt:?}");
        // Playing now starts the song at once.
        rig.transport(TransportCmd::Play);
        rig.run(BLOCK);
        assert_eq!(rig.ons(), [(2 * BLOCK, PITCH)], "{halt:?}");
    }
}

#[test]
fn a_seek_ends_the_count_in_and_plays_on() {
    let mut rig = counting();
    rig.transport(TransportCmd::Seek(2 * BAR));
    rig.run(BLOCK);
    assert_eq!(rig.handle.shared.count_in_ticks(), 0);
    assert_eq!(rig.ons(), [(BLOCK, 72)]);
}

#[test]
fn stop_returns_to_where_the_count_in_started() {
    let mut rig = Rig::with_score(PLAIN.song(vec![], None));
    rig.transport(TransportCmd::Seek(BEAT));
    rig.transport(count_in(BAR));
    rig.run(PLAIN.count_in_frames(BAR) + 10 * BLOCK);
    assert!(rig.handle.shared.playhead_ticks() > BEAT);
    rig.transport(TransportCmd::Stop);
    rig.run(BLOCK);
    assert_eq!(rig.handle.shared.playhead_ticks(), BEAT);
}

#[test]
fn a_new_score_keeps_the_frames_left() {
    let mut rig = counting();
    let faster = Timebase {
        bpm: 240.0,
        ..PLAIN
    };
    let notes = vec![note(0, BEAT, 67, 100)];
    rig.send(Command::SetScore(faster.song(notes, None)));
    let lead = PLAIN.count_in_frames(BAR);
    rig.run(lead);
    assert_eq!(rig.ons(), [(lead, 67)]);
}

#[test]
fn play_after_while_playing_does_nothing() {
    let mut rig = Rig::with_score(PLAIN.song(vec![note(BEAT, BEAT, PITCH, 100)], None));
    rig.transport(TransportCmd::Play);
    rig.run(BLOCK);
    rig.transport(count_in(BAR));
    rig.run(PLAIN.frame(2 * BEAT));
    assert_eq!(rig.handle.shared.count_in_ticks(), 0);
    assert_eq!(rig.ons(), [(PLAIN.frame(BEAT), PITCH)]);
}

#[test]
fn no_count_in_for_zero_or_negative_ticks() {
    for ticks in [0, -BAR, Tick::MIN] {
        let mut rig = Rig::with_score(PLAIN.song(vec![note(0, BEAT, PITCH, 100)], None));
        rig.transport(count_in(ticks));
        rig.run(BLOCK);
        assert_eq!(rig.ons(), [(0, PITCH)], "{ticks}");
    }
}

/// A device rebuild makes a new engine and resumes at the published playhead,
/// which the count-in did not move.
#[test]
fn a_rebuild_during_a_count_in_resumes_at_the_start() {
    let start = 2 * BAR;
    let mut old = counting();
    old.transport(TransportCmd::Stop);
    old.transport(TransportCmd::Seek(start));
    old.transport(count_in(BAR));
    old.run(10 * BLOCK);
    let resume = old.handle.shared.playhead_ticks();
    assert_eq!(resume, start);

    let mut new = Rig::with_score(PLAIN.song(vec![note(start, BEAT, 72, 100)], None));
    new.transport(TransportCmd::Seek(resume));
    new.transport(TransportCmd::Play);
    new.run(BLOCK);
    assert_eq!(new.ons(), [(0, 72)]);
}
