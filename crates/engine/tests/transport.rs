//! Engine-level transport, score and event tests (PLAN.md 2.5, 4.3).

mod common;

use std::sync::Arc;

use common::*;
use engine::synth::SynthPatch;
use engine::{Command, Engine, EngineConfig, EngineHandle, Event, TransportCmd};
use project::timing::{frame_of, tick_of};

fn engine() -> (Engine, EngineHandle) {
    Engine::with_patch(EngineConfig { sample_rate: SR }, SynthPatch::sine())
}

fn run(e: &mut Engine, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; 2 * frames];
    e.process(&mut out);
    out
}

fn peak(out: &[f32]) -> f32 {
    out.iter().fold(0.0, |m, x| m.max(x.abs()))
}

fn events(h: &mut EngineHandle) -> Vec<Event> {
    std::iter::from_fn(|| h.poll_event()).collect()
}

fn send(h: &mut EngineHandle, cmd: Command) {
    h.send(cmd).unwrap();
}

fn transport(h: &mut EngineHandle, cmd: TransportCmd) {
    send(h, Command::Transport(cmd));
}

/// One 8-beat note on slot 0 starting at beat 1, plus a short one at beat 12.
fn long_note() -> Arc<project::compile::Score> {
    raw_score(
        vec![(
            0,
            vec![
                ev(BEAT, 69, 127, 8 * BEAT as u32),
                ev(12 * BEAT, 72, 100, 240),
            ],
        )],
        None,
        7,
    )
}

/// Frames of one beat at 120 bpm (a multiple of 64, so block-aligned).
const BEAT_FRAMES: usize = 24_000;

fn ticks_of(frames: i64) -> i64 {
    tick_of(frames, &long_note().tempo)
}

#[test]
fn play_pause_stop_and_seek_positions() {
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(long_note()));
    run(&mut e, 64);
    assert!(!h.shared.is_playing());
    assert_eq!(h.shared.playhead_ticks(), 0, "stopped at bar 1");
    assert_eq!(events(&mut h), vec![Event::ScoreAck(7)]);

    // Play from 0 for one beat, then Pause: the position stays.
    transport(&mut h, TransportCmd::Play);
    run(&mut e, BEAT_FRAMES);
    assert!(h.shared.is_playing());
    assert_eq!(h.shared.playhead_ticks(), BEAT);
    transport(&mut h, TransportCmd::Pause);
    run(&mut e, 64);
    assert!(!h.shared.is_playing());
    assert_eq!(h.shared.playhead_ticks(), BEAT, "pause keeps the position");
    assert_eq!(events(&mut h), vec![Event::TransportStopped]);
    transport(&mut h, TransportCmd::Pause);
    run(&mut e, 64);
    assert_eq!(events(&mut h), vec![], "pausing while paused is silent");

    // Resume, play one more beat, Stop: back to where this Play started.
    transport(&mut h, TransportCmd::Play);
    transport(&mut h, TransportCmd::Play); // a second Play is a no-op
    run(&mut e, BEAT_FRAMES);
    assert_eq!(h.shared.playhead_ticks(), 2 * BEAT);
    transport(&mut h, TransportCmd::Stop);
    run(&mut e, 64);
    assert!(!h.shared.is_playing());
    assert_eq!(
        h.shared.playhead_ticks(),
        BEAT,
        "stop returns to the play start"
    );
    assert_eq!(events(&mut h), vec![Event::TransportStopped]);

    // A second Stop returns to bar 1 and is not announced.
    transport(&mut h, TransportCmd::Stop);
    run(&mut e, 64);
    assert_eq!(h.shared.playhead_ticks(), 0);
    assert_eq!(events(&mut h), vec![]);

    // Seek while stopped, then play from there, including a count-in.
    transport(&mut h, TransportCmd::Seek(3 * BEAT));
    run(&mut e, 64);
    assert_eq!(h.shared.playhead_ticks(), 3 * BEAT);
    transport(&mut h, TransportCmd::Seek(-2 * BEAT));
    transport(&mut h, TransportCmd::Play);
    run(&mut e, BEAT_FRAMES);
    assert_eq!(h.shared.playhead_ticks(), -BEAT, "count-in is negative");
    run(&mut e, 2 * BEAT_FRAMES);
    assert_eq!(h.shared.playhead_ticks(), BEAT);
    transport(&mut h, TransportCmd::Stop);
    run(&mut e, 64);
    assert_eq!(
        h.shared.playhead_ticks(),
        -2 * BEAT,
        "stop returns to the seek"
    );
}

#[test]
fn seek_without_a_score_uses_120_bpm() {
    let (mut e, mut h) = engine();
    transport(&mut h, TransportCmd::Seek(4 * BEAT));
    run(&mut e, 64);
    assert_eq!(h.shared.playhead_ticks(), 4 * BEAT);
    transport(&mut h, TransportCmd::Play);
    run(&mut e, BEAT_FRAMES);
    assert_eq!(h.shared.playhead_ticks(), 5 * BEAT);
    assert_eq!(h.shared.dropped_notes(), 0);
}

#[test]
fn the_score_plays_and_a_note_has_its_length() {
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(long_note()));
    transport(&mut h, TransportCmd::Play);
    // Nothing before beat 1.
    let before = run(&mut e, BEAT_FRAMES - 64);
    assert_eq!(peak(&before), 0.0);
    let during = run(&mut e, 4 * BEAT_FRAMES);
    assert!(peak(&during) > 0.2, "the note sounds");
    // Beat 9 is the note end: afterwards the 50 ms release dies away.
    run(&mut e, 4 * BEAT_FRAMES + 256);
    let after = run(&mut e, 3 * SR as usize / 10);
    let late = &after[after.len() / 2..];
    assert!(peak(late) < 1e-4, "silent after the note, {}", peak(late));
    assert!(peak(&after) > 1e-3, "the release rings first");
}

#[test]
fn stop_pause_seek_and_a_loop_wrap_all_release_the_notes() {
    let release = SR as usize / 2; // far more than the release time
    for name in ["stop", "pause", "seek", "wrap", "swap"] {
        let (mut e, mut h) = engine();
        let mut score = (*long_note()).clone();
        if name == "wrap" {
            // The loop starts after the note start, so nothing restarts it.
            score.loop_region = Some((3 * BEAT / 2, 3 * BEAT));
        }
        send(&mut h, Command::SetScore(Arc::new(score)));
        transport(&mut h, TransportCmd::Play);
        run(&mut e, 2 * BEAT_FRAMES);
        assert!(h.shared.take_master_peak() > 0.2, "{name}: sounding");
        match name {
            "stop" => transport(&mut h, TransportCmd::Stop),
            "pause" => transport(&mut h, TransportCmd::Pause),
            "seek" => transport(&mut h, TransportCmd::Seek(20 * BEAT)),
            "swap" => {
                send(&mut h, Command::SetScore(raw_score(vec![], None, 9)));
                // The note keeps its original end (beat 9), so it still
                // sounds for a while and then ends by itself.
                run(&mut e, 64);
                assert!(peak(&run(&mut e, 64)) > 0.1, "swap: still sounding");
                run(&mut e, 8 * BEAT_FRAMES);
            }
            _ => {
                run(&mut e, 2 * BEAT_FRAMES);
                assert!(events(&mut h).contains(&Event::LoopWrapped { pass: 0 }));
            }
        }
        run(&mut e, 64);
        let tail = run(&mut e, release);
        assert!(peak(&tail[tail.len() - 4000..]) < 1e-4, "{name}: decayed");
    }
}

#[test]
fn a_wrap_releases_the_note_before_restarting_it() {
    // Loop 0..2 beats over a 1-beat-long note starting at beat 1 with a long
    // length: it is released at the wrap and re-struck right after.
    let (mut e, mut h) = engine();
    let s = raw_score(
        vec![(0, vec![ev(BEAT, 69, 127, 8 * BEAT as u32)])],
        Some((0, 2 * BEAT)),
        1,
    );
    send(&mut h, Command::SetScore(s));
    transport(&mut h, TransportCmd::Play);
    run(&mut e, 2 * BEAT_FRAMES);
    let t = h.shared.playhead_ticks();
    assert_eq!(t, 2 * BEAT, "position at the loop end, wrap is pending");
    run(&mut e, 64);
    assert_eq!(
        events(&mut h),
        vec![Event::ScoreAck(1), Event::LoopWrapped { pass: 0 }]
    );
    assert_eq!(h.shared.playhead_ticks(), ticks_of(64));
}

#[test]
fn loop_wraps_keep_the_playhead_inside_the_loop() {
    let (mut e, mut h) = engine();
    let s = raw_score(vec![], Some((BEAT, 2 * BEAT)), 1);
    send(&mut h, Command::SetScore(s));
    transport(&mut h, TransportCmd::Seek(BEAT));
    transport(&mut h, TransportCmd::Play);
    let mut wraps = 0;
    for _ in 0..40 {
        run(&mut e, 17 * 64);
        wraps += events(&mut h)
            .iter()
            .filter(|e| **e == Event::LoopWrapped { pass: 0 })
            .count();
        let t = h.shared.playhead_ticks();
        assert!((BEAT..=2 * BEAT).contains(&t), "playhead {t}");
    }
    // 40 * 1088 frames = 43520 frames in a 24000-frame loop.
    assert_eq!(wraps, 1);
}

#[test]
fn a_score_with_the_wrong_rate_or_no_tempo_is_rejected_and_the_old_one_plays_on() {
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(long_note()));
    transport(&mut h, TransportCmd::Play);
    run(&mut e, 64);
    let mut wrong = (*long_note()).clone();
    for t in &mut wrong.tempo {
        t.sample_rate = 44_100;
    }
    wrong.version = 99;
    let mut empty = (*long_note()).clone();
    empty.tempo.clear();
    send(&mut h, Command::SetScore(Arc::new(wrong)));
    send(&mut h, Command::SetScore(Arc::new(empty)));
    run(&mut e, 64);
    assert_eq!(h.shared.rejected_scores(), 2);
    assert_eq!(
        events(&mut h),
        vec![Event::ScoreAck(7)],
        "no ack for rejects"
    );
    // Both rejected scores and nothing else came back; the old score plays.
    assert_eq!(h.collect_garbage(), 2);
    run(&mut e, 2 * BEAT_FRAMES);
    assert!(h.shared.take_master_peak() > 0.2);
    assert_eq!(h.shared.leaked_garbage(), 0);
}

#[test]
fn replacing_a_score_retires_the_old_one_and_acks() {
    let (mut e, mut h) = engine();
    let first = long_note();
    send(&mut h, Command::SetScore(first.clone()));
    run(&mut e, 64);
    assert_eq!(Arc::strong_count(&first), 2);
    send(&mut h, Command::SetScore(raw_score(vec![], None, 8)));
    run(&mut e, 64);
    assert_eq!(Arc::strong_count(&first), 2, "retired, not yet freed");
    assert_eq!(h.collect_garbage(), 1);
    assert_eq!(Arc::strong_count(&first), 1);
    assert_eq!(events(&mut h), vec![Event::ScoreAck(7), Event::ScoreAck(8)]);
}

#[test]
fn a_full_event_queue_drops_and_counts() {
    let (mut e, mut h) = engine();
    for _ in 0..(engine::EVENT_QUEUE_CAPACITY + 10) {
        send(&mut h, Command::SetScore(raw_score(vec![], None, 1)));
        run(&mut e, 64);
        h.collect_garbage();
    }
    assert_eq!(h.shared.dropped_events(), 10);
    assert_eq!(events(&mut h).len(), engine::EVENT_QUEUE_CAPACITY);
}

#[test]
fn the_fallback_seek_matches_the_score_tempo_at_120_bpm() {
    let s = long_note();
    assert_eq!(frame_of(BEAT, &s.tempo), BEAT_FRAMES as i64);
}

#[test]
fn a_huge_seek_is_clamped_and_does_not_overflow() {
    for tick in [i64::MAX, 1 << 62, i64::MIN, i64::MIN + 1] {
        for with_score in [false, true] {
            let (mut e, mut h) = engine();
            if with_score {
                send(&mut h, Command::SetScore(long_note()));
            }
            transport(&mut h, TransportCmd::Seek(tick));
            transport(&mut h, TransportCmd::Play);
            run(&mut e, 640);
            let t = h.shared.playhead_ticks();
            let max = project::validate::MAX_TICK;
            // 640 frames of playing move it a few ticks past the clamp.
            assert!((t.abs() - max).abs() <= 100, "tick {tick}: playhead {t}");
        }
    }
}

#[test]
fn a_zero_length_loop_plays_on_without_wrapping() {
    let (mut e, mut h) = engine();
    // Different ticks, same frame at a huge tempo, and an empty loop.
    let fast = with_bpm(&raw_score(vec![], Some((100, 101)), 1), 30_000.0);
    for score in [fast, raw_score(vec![], Some((BEAT, BEAT)), 2)] {
        send(&mut h, Command::SetScore(score));
        transport(&mut h, TransportCmd::Seek(0));
        transport(&mut h, TransportCmd::Play);
        run(&mut e, 64 * 100);
        assert!(!events(&mut h).contains(&Event::LoopWrapped { pass: 0 }));
        transport(&mut h, TransportCmd::Stop);
        run(&mut e, 64);
        events(&mut h);
    }
}

#[test]
fn a_loop_shorter_than_a_block_reports_every_wrap() {
    // 300 bpm: one tick is 10 frames, so the loop (0, 1 tick) is 10 frames.
    let s = with_bpm(&raw_score(vec![], Some((0, 1)), 3), 300.0);
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(s));
    transport(&mut h, TransportCmd::Play);
    run(&mut e, 64);
    let wraps = events(&mut h)
        .iter()
        .filter(|e| **e == Event::LoopWrapped { pass: 0 })
        .count();
    assert_eq!(wraps, 6, "wraps at frames 10, 20, 30, 40, 50 and 60");
}

#[test]
fn a_full_block_of_live_commands_still_gets_all_score_events() {
    // 1023 retriggers of one pitch at frame 0 and its off at frame 25: 1024
    // events, the biggest list a track can make. 512 live commands in the same
    // block fill the live part of the list. The off is the last event; if the
    // merge cut it, the note would never end.
    let mut events: Vec<_> = (0..1023u32)
        .map(|i| ev(0, 69, 1 + u8::try_from(i % 127).unwrap(), 1))
        .collect();
    events.sort_unstable();
    let score = raw_score(vec![(0, events)], None, 1);
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(score));
    transport(&mut h, TransportCmd::Seek(-3)); // 75 frames before the notes
    transport(&mut h, TransportCmd::Play);
    run(&mut e, 64);
    for _ in 0..512 {
        send(&mut h, Command::Panic);
    }
    run(&mut e, 64);
    assert_eq!(h.shared.dropped_notes(), 0);
    let tail = run(&mut e, SR as usize / 2);
    assert!(
        peak(&tail[tail.len() - 4000..]) < 1e-4,
        "the note ended: {}",
        peak(&tail[tail.len() - 4000..])
    );
}

#[test]
fn a_rejected_score_is_never_installed() {
    let (mut e, mut h) = engine();
    // Start inside the first note's end so only the note at beat 12 is left.
    send(&mut h, Command::SetScore(long_note()));
    transport(&mut h, TransportCmd::Seek(10 * BEAT));
    transport(&mut h, TransportCmd::Play);
    run(&mut e, 64);
    let mut wrong_rate = (*raw_score(vec![], None, 50)).clone();
    for t in &mut wrong_rate.tempo {
        t.sample_rate = 44_100;
    }
    let mut no_tempo = (*raw_score(vec![], None, 51)).clone();
    no_tempo.tempo.clear();
    send(&mut h, Command::SetScore(Arc::new(wrong_rate)));
    send(&mut h, Command::SetScore(Arc::new(no_tempo)));
    // The empty rejected scores would silence beat 12 if they were installed.
    run(&mut e, 2 * BEAT_FRAMES - 64 - 2000);
    h.shared.take_master_peak();
    run(&mut e, 2000 + BEAT_FRAMES / 2);
    assert!(h.shared.take_master_peak() > 0.1, "the old score plays on");
    assert_eq!(h.shared.rejected_scores(), 2);
    assert_eq!(events(&mut h), vec![Event::ScoreAck(7)]);
}

#[test]
fn a_score_swapped_in_mid_play_does_not_retrigger_notes() {
    // B = A plus early notes that have passed by the swap, so the cursor of
    // B at the swap position differs from A's and must be re-derived.
    let a = long_note();
    let mut b = (*raw_score(
        vec![(
            0,
            vec![
                ev(0, 50, 100, 10),
                ev(BEAT / 2, 55, 100, 10),
                ev(BEAT, 69, 127, 8 * BEAT as u32),
                ev(12 * BEAT, 72, 100, 240),
            ],
        )],
        None,
        8,
    ))
    .clone();
    b.version = 8;
    let play = |swap: bool| {
        let (mut e, mut h) = engine();
        send(&mut h, Command::SetScore(a.clone()));
        transport(&mut h, TransportCmd::Play);
        let mut out = run(&mut e, 3 * BEAT_FRAMES);
        if swap {
            send(&mut h, Command::SetScore(Arc::new(b.clone())));
        }
        out.extend(run(&mut e, 10 * BEAT_FRAMES));
        out
    };
    let swapped = play(true);
    let plain = play(false);
    assert!(swapped == plain, "the swap changed the audio");
}

#[test]
fn pause_forgets_the_notes_so_a_live_note_is_not_cut_later() {
    // The score note (pitch 69) would end at beat 3. Pause during it, then
    // hold a live note of the same pitch and resume: the old off must not
    // release it.
    let s = raw_score(vec![(0, vec![ev(BEAT, 69, 127, 2 * BEAT as u32)])], None, 1);
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(s));
    transport(&mut h, TransportCmd::Play);
    run(&mut e, BEAT_FRAMES + BEAT_FRAMES / 2);
    transport(&mut h, TransportCmd::Pause);
    run(&mut e, 64);
    send(
        &mut h,
        Command::NoteOn {
            track: 0,
            pitch: 69,
            vel: 127,
        },
    );
    transport(&mut h, TransportCmd::Play);
    run(&mut e, 3 * BEAT_FRAMES);
    let late = run(&mut e, 4000);
    assert!(
        peak(&late) > 0.2,
        "the live note still sounds: {}",
        peak(&late)
    );
}

#[test]
fn stop_returns_to_where_the_play_started() {
    // A second Play while playing changes nothing.
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(long_note()));
    transport(&mut h, TransportCmd::Play);
    run(&mut e, BEAT_FRAMES);
    transport(&mut h, TransportCmd::Play);
    run(&mut e, BEAT_FRAMES);
    transport(&mut h, TransportCmd::Stop);
    run(&mut e, 64);
    assert_eq!(h.shared.playhead_ticks(), 0, "back to the first Play");

    // A seek while playing moves the place Stop returns to.
    transport(&mut h, TransportCmd::Play);
    run(&mut e, BEAT_FRAMES);
    transport(&mut h, TransportCmd::Seek(5 * BEAT));
    run(&mut e, BEAT_FRAMES);
    assert_eq!(h.shared.playhead_ticks(), 6 * BEAT);
    transport(&mut h, TransportCmd::Stop);
    run(&mut e, 64);
    assert_eq!(h.shared.playhead_ticks(), 5 * BEAT);
}

#[test]
fn a_seek_while_stopped_leaves_a_live_note_alone() {
    let (mut e, mut h) = engine();
    send(
        &mut h,
        Command::NoteOn {
            track: 0,
            pitch: 69,
            vel: 127,
        },
    );
    run(&mut e, 640);
    transport(&mut h, TransportCmd::Seek(BEAT));
    run(&mut e, 640);
    transport(&mut h, TransportCmd::Stop);
    run(&mut e, 4000);
    assert!(peak(&run(&mut e, 4000)) > 0.2, "the live note still sounds");
}

#[test]
fn seek_and_the_playhead_use_the_tempo_of_the_installed_score() {
    // 90 bpm is 100 frames per 3 ticks, so tick 3000 is frame 100000.
    let s = with_bpm(&long_note(), 90.0);
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(s.clone()));
    transport(&mut h, TransportCmd::Seek(3000));
    run(&mut e, 64);
    assert_eq!(frame_of(3000, &s.tempo), 100_000);
    assert_eq!(h.shared.playhead_ticks(), 3000);
    transport(&mut h, TransportCmd::Play);
    run(&mut e, 32_000); // one beat at 90 bpm
    assert_eq!(h.shared.playhead_ticks(), 3000 + BEAT);
}

fn wraps(h: &mut EngineHandle) -> usize {
    events(h)
        .iter()
        .filter(|e| **e == Event::LoopWrapped { pass: 0 })
        .count()
}

#[test]
fn seek_inside_loop_then_wraps_at_loop_end() {
    let (mut e, mut h) = engine();
    send(
        &mut h,
        Command::SetScore(raw_score(vec![], Some((BEAT, 3 * BEAT)), 1)),
    );
    transport(&mut h, TransportCmd::Seek(2 * BEAT));
    transport(&mut h, TransportCmd::Play);
    run(&mut e, 64);
    events(&mut h);
    run(&mut e, BEAT_FRAMES - 64);
    assert_eq!(h.shared.playhead_ticks(), 3 * BEAT, "at the loop end");
    assert_eq!(wraps(&mut h), 0, "the wrap is still pending");
    run(&mut e, 64);
    assert_eq!(wraps(&mut h), 1);
    let t = h.shared.playhead_ticks();
    assert!(
        (BEAT..BEAT + 100).contains(&t),
        "back at the loop start: {t}"
    );
}

#[test]
fn loop_shortened_below_playhead_does_not_wrap_until_seek() {
    let (mut e, mut h) = engine();
    send(
        &mut h,
        Command::SetScore(raw_score(vec![], Some((0, 4 * BEAT)), 1)),
    );
    transport(&mut h, TransportCmd::Play);
    run(&mut e, 2 * BEAT_FRAMES);
    assert_eq!(h.shared.playhead_ticks(), 2 * BEAT);
    // The new loop ends before the playhead: documented behaviour is to play on.
    send(
        &mut h,
        Command::SetScore(raw_score(vec![], Some((0, BEAT)), 2)),
    );
    events(&mut h);
    run(&mut e, 3 * BEAT_FRAMES);
    assert_eq!(wraps(&mut h), 0, "no wrap past the new end");
    assert!(h.shared.playhead_ticks() > 4 * BEAT);
    transport(&mut h, TransportCmd::Seek(0));
    run(&mut e, 64);
    events(&mut h);
    run(&mut e, BEAT_FRAMES);
    assert_eq!(wraps(&mut h), 1, "after a seek the loop wraps again");
}

#[test]
fn seek_into_long_clip_multi_track_is_silent_until_next_note_on() {
    // Two tracks hold a note from beat 0 to beat 16; slot 0 has another at beat 12.
    // There is no note chasing: seeking into the middle sounds nothing.
    let long = |slot, extra: Vec<_>| {
        let mut evs = vec![ev(0, 69, 127, 16 * BEAT as u32)];
        evs.extend(extra);
        (slot, evs)
    };
    let s = raw_score(
        vec![long(0, vec![ev(12 * BEAT, 72, 100, 960)]), long(1, vec![])],
        None,
        1,
    );
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(s));
    transport(&mut h, TransportCmd::Seek(4 * BEAT));
    transport(&mut h, TransportCmd::Play);
    run(&mut e, 64);
    h.shared.take_master_peak();
    run(&mut e, 7 * BEAT_FRAMES);
    assert!(h.shared.take_master_peak() < 1e-4, "silent in the middle");
    assert_eq!(h.shared.playhead_ticks(), 11 * BEAT + ticks_of(64));
    run(&mut e, 2 * BEAT_FRAMES);
    assert!(
        h.shared.take_master_peak() > 0.05,
        "the next note-on sounds"
    );
}
