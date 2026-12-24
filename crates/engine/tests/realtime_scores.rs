//! Scores, transport, loop wraps and project export never allocate or free on
//! the audio thread (PLAN.md 10, AGENTS.md).
//!
//! See `realtime.rs` for the engine-wide cases and `realtime_mixer.rs` for the mixer.

mod common;

use engine::live::{LiveNote, LiveProducer};
use engine::{Command, Engine, EngineConfig, Event, TransportCmd, offline};

#[path = "common/alloc_guard.rs"]
mod alloc_guard;

use alloc_guard::{AudioThreadGuard, violations};

#[global_allocator]
static GUARD: AudioThreadGuard = AudioThreadGuard;

fn transport(cmd: TransportCmd) -> Command {
    Command::Transport(cmd)
}

/// A 999 bpm score with a 3-frame loop: a 64-frame block wraps about 21 times,
/// which hits the 8-wraps-per-window limit.
fn tiny_loop_score() -> std::sync::Arc<project::compile::Score> {
    use common::{SR, ev, raw_score};
    let mut s = (*raw_score(
        vec![(0, vec![ev(0, 60, 100, 100_000), ev(0, 64, 100, 100_000)])],
        Some((0, 1)),
        50,
    ))
    .clone();
    s.tempo = project::timing::tempo_segments(
        &[project::model::TempoPoint {
            tick: 0,
            bpm: 999.0,
        }],
        SR,
    );
    std::sync::Arc::new(s)
}

/// 200 simultaneous notes (more than the 160 active slots) and 1500 note-ons
/// in one block (more than the 1024-event list), on slots 0 and 5.
fn overflow_score() -> std::sync::Arc<project::compile::Score> {
    use common::{ev, raw_score};
    let wide: Vec<_> = (0..200u8).map(|p| ev(0, p, 100, 100_000)).collect();
    let mut many = Vec::new();
    for vel in 1..=15u8 {
        for pitch in 0..100u8 {
            many.push(ev(0, pitch, vel, 20));
        }
    }
    many.sort_unstable_by_key(|e| (e.tick, e.pitch, e.velocity, e.len_ticks));
    raw_score(vec![(0, wide), (5, many)], Some((0, 960)), 60)
}

/// The commands sent before step `i` of the transport and score churn loop.
fn send_step(
    handle: &mut engine::EngineHandle,
    i: usize,
    scores: &[std::sync::Arc<project::compile::Score>],
) {
    match i % 12 {
        0 | 5 | 8 => handle
            .send(Command::SetScore(scores[(i / 3) % scores.len()].clone()))
            .unwrap(),
        2 => handle.send(transport(TransportCmd::Seek(0))).unwrap(),
        3 => handle.send(transport(TransportCmd::Pause)).unwrap(),
        4 => handle.send(transport(TransportCmd::Play)).unwrap(),
        6 | 7 => handle.send(transport(TransportCmd::Stop)).unwrap(),
        9 => {
            let to = -960 + 7 * (i as i64);
            handle.send(transport(TransportCmd::Seek(to))).unwrap();
            handle.send(transport(TransportCmd::Play)).unwrap();
        }
        _ => {}
    }
}

/// Counts loop wraps and score acknowledgements waiting in the event queue.
fn drain_events(handle: &mut engine::EngineHandle, wraps: &mut i32, acks: &mut i32) {
    while let Some(e) = handle.poll_event() {
        match e {
            Event::LoopWrapped { .. } => *wraps += 1,
            Event::ScoreAck(_) => *acks += 1,
            Event::TransportStopped | Event::LiveNote { .. } | Event::RecordingEnded { .. } => {}
        }
    }
}

#[test]
fn scores_transport_loop_wraps_and_overflow_never_allocate_or_free() {
    let (mut engine, mut handle) = Engine::new(EngineConfig {
        sample_rate: common::SR,
    });
    // Everything is built outside the audio scope.
    let a = common::song_a();
    let b = common::song_b();
    let over = overflow_score();
    let tiny = tiny_loop_score();
    let mut wrong_rate = (*b).clone();
    wrong_rate.tempo[0].sample_rate = 44_100;
    let wrong_rate = std::sync::Arc::new(wrong_rate);
    let scores = [a, b, over, tiny, wrong_rate];
    let mut buf = vec![0.0f32; 2 * 1021];
    let before = violations();
    let (mut freed, mut wraps, mut acks) = (0, 0, 0);
    handle.send(transport(TransportCmd::Play)).unwrap();
    for i in 0..600usize {
        send_step(&mut handle, i, &scores);
        engine.process(&mut buf[..2 * [64, 17, 1021, 333][i % 4]]);
        freed += handle.collect_garbage();
        drain_events(&mut handle, &mut wraps, &mut acks);
    }
    assert_eq!(violations() - before, 0, "allocated or freed in process");
    assert!(wraps > 0, "loops wrapped with notes active");
    assert!(acks > 100, "scores were installed");
    assert!(freed > 100, "replaced and rejected scores came back");
    assert!(handle.shared.rejected_scores() > 0);
    assert!(handle.shared.dropped_notes() > 0, "overflow paths ran");
    assert_eq!(handle.shared.leaked_garbage(), 0);
}

#[test]
fn offline_render_with_a_score_playing_allocates_only_outside_the_audio_scope() {
    let (mut engine, mut handle) = Engine::new(EngineConfig {
        sample_rate: common::SR,
    });
    handle.send(Command::SetScore(common::song_a())).unwrap();
    handle.send(transport(TransportCmd::Play)).unwrap();
    let before = violations();
    let out = offline::render(&mut engine, 4 * 48_000, 512);
    assert_eq!(violations() - before, 0);
    assert!(out.iter().any(|&x| x != 0.0));
    assert!(handle.shared.playhead_ticks() > 0);
}

#[test]
fn render_project_allocates_only_outside_the_audio_scope() {
    // The whole export runs under the guard: compiling, building the engine,
    // the sink and garbage collection may allocate, but every `process` call
    // inside must not. The loop region is part of the project and the render
    // removes it, so no wrap happens either.
    let song = project::demo::demo_song();
    let opts = offline::RenderOptions {
        sample_rate: 48_000,
        max_tail_s: 3.0,
        ..offline::RenderOptions::default()
    };
    for range in [offline::RenderRange::Song, offline::RenderRange::Loop] {
        let mut sink = offline::VecSink::default();
        let before = violations();
        let stats = offline::render_project(
            &song,
            &offline::RenderOptions { range, ..opts },
            &mut sink,
            None,
        )
        .unwrap();
        assert_eq!(violations() - before, 0, "{range:?}");
        assert!(stats.peak > 0.0);
        assert_eq!(sink.samples.len() as u64, stats.frames * 2);
    }
}

/// The halts, restarts and seeks between the key presses of step `i`.
fn send_interruption(handle: &mut engine::EngineHandle, i: usize) {
    let cmd = match i % 50 {
        10 => Command::Panic,
        20 => transport(TransportCmd::Pause),
        30 => transport(TransportCmd::Play),
        40 => transport(TransportCmd::Seek(0)),
        _ => return,
    };
    handle.send(cmd).unwrap();
}

/// Keys down and up in step `i`; every seventh step floods the queue.
fn press_keys(live: &mut LiveProducer, i: usize) {
    let keys = if i.is_multiple_of(7) { 600 } else { 3 };
    for k in 0..keys {
        // Full queue: the rest of a flood is refused, not stored.
        let _ = live.push(LiveNote {
            track: 0,
            pitch: 58 + ((i + k) % 8) as u8,
            vel: if (i + k).is_multiple_of(3) { 0 } else { 100 },
        });
    }
}

/// The live queue flooded past a block's share, with keys held across loop
/// wraps, a halt, a seek and a panic.
#[test]
fn live_notes_over_a_looping_song_never_allocate_or_free() {
    let (mut engine, mut handle) = Engine::new(EngineConfig {
        sample_rate: common::SR,
    });
    let mut live = handle.take_live().unwrap();
    handle.send(Command::SetScore(tiny_loop_score())).unwrap();
    handle.send(transport(TransportCmd::Play)).unwrap();
    let mut buf = vec![0.0f32; 2 * 1021];
    let before = violations();
    for i in 0..300usize {
        send_interruption(&mut handle, i);
        press_keys(&mut live, i);
        engine.process(&mut buf[..2 * [64, 17, 1021, 333][i % 4]]);
        handle.collect_garbage();
        while handle.poll_event().is_some() {}
    }
    assert_eq!(violations() - before, 0, "allocated or freed in process");
}

/// The transport and recording commands of step `i`.
fn send_take(handle: &mut engine::EngineHandle, i: usize) {
    let cmd = match i % 100 {
        0 => Command::SetMetronome {
            on: true,
            beat_ticks: 120,
            beats_per_bar: 4,
        },
        1 => Command::SetRecording(true),
        2 => transport(TransportCmd::PlayAfter(240)),
        40 => Command::SetRecording(false),
        45 => Command::SetRecording(true),
        60 => transport(TransportCmd::Seek(0)),
        70 => Command::SetRecording(true),
        90 => transport(TransportCmd::Stop),
        _ => return,
    };
    handle.send(cmd).unwrap();
}

/// What the recording reported: notes in a count-in, notes in a later loop
/// pass, and recordings ended.
#[derive(Default)]
struct Reported {
    early: u32,
    looped: u32,
    ended: u32,
}

impl Reported {
    fn drain(&mut self, handle: &mut engine::EngineHandle) {
        while let Some(event) = handle.poll_event() {
            match event {
                Event::LiveNote { tick, .. } if tick < 0 => self.early += 1,
                Event::LiveNote { pass, .. } if pass > 0 => self.looped += 1,
                Event::RecordingEnded { .. } => self.ended += 1,
                _ => {}
            }
        }
    }
}

#[test]
fn a_count_in_click_and_recording_never_allocate_or_free() {
    let (mut engine, mut handle) = Engine::new(EngineConfig {
        sample_rate: common::SR,
    });
    let mut live = handle.take_live().unwrap();
    handle.send(Command::SetScore(tiny_loop_score())).unwrap();
    let mut buf = vec![0.0f32; 2 * 1021];
    let before = violations();
    let mut reported = Reported::default();
    for i in 0..400usize {
        send_take(&mut handle, i);
        press_keys(&mut live, i);
        engine.process(&mut buf[..2 * [64, 17, 1021, 333][i % 4]]);
        handle.collect_garbage();
        reported.drain(&mut handle);
    }
    assert_eq!(violations() - before, 0, "allocated or freed in process");
    assert!(reported.early > 0, "keys during a count-in");
    assert!(reported.looped > 0, "keys after a loop wrap");
    assert!(reported.ended > 4, "recordings ended");
}
