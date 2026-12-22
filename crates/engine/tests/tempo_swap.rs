//! A score swap with another tempo map keeps the song position and the Stop
//! target in ticks (audit B1).

mod common;

use common::*;
use engine::synth::SynthPatch;
use engine::{Command, Engine, EngineConfig, EngineHandle, TransportCmd};

fn engine() -> (Engine, EngineHandle) {
    Engine::with_patch(EngineConfig { sample_rate: SR }, SynthPatch::sine())
}

fn run(e: &mut Engine, frames: usize) {
    e.process(&mut vec![0.0; 2 * frames]);
}

fn send(h: &mut EngineHandle, cmd: Command) {
    h.send(cmd).unwrap();
}

fn transport(h: &mut EngineHandle, cmd: TransportCmd) {
    send(h, Command::Transport(cmd));
}

fn song(bpm: f32, version: u64) -> std::sync::Arc<project::compile::Score> {
    let mut s = (*with_bpm(
        &raw_score(vec![(0, vec![ev(0, 69, 100, 240)])], None, 1),
        bpm,
    ))
    .clone();
    s.version = version;
    std::sync::Arc::new(s)
}

/// Plays `frames`, swaps in a song at `bpm`, and returns the playhead ticks
/// before and after the swap is applied.
fn swap_playhead(frames: usize, bpm: f32) -> (i64, i64) {
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(song(120.0, 1)));
    transport(&mut h, TransportCmd::Play);
    run(&mut e, frames);
    let before = h.shared.playhead_ticks();
    send(&mut h, Command::SetScore(song(bpm, 2)));
    run(&mut e, 0);
    (before, h.shared.playhead_ticks())
}

#[test]
fn a_tempo_swap_while_paused_keeps_the_playhead_tick() {
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(song(120.0, 1)));
    transport(&mut h, TransportCmd::Seek(BAR));
    run(&mut e, 64);
    assert_eq!(h.shared.playhead_ticks(), BAR);
    send(&mut h, Command::SetScore(song(60.0, 2)));
    run(&mut e, 64);
    assert_eq!(h.shared.playhead_ticks(), BAR, "was 1920 before the fix");
}

#[test]
fn a_tempo_swap_while_playing_keeps_the_tick_and_the_stop_target() {
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(song(120.0, 1)));
    transport(&mut h, TransportCmd::Seek(BAR));
    transport(&mut h, TransportCmd::Play);
    run(&mut e, 24_000);
    let before = h.shared.playhead_ticks();
    assert!(before > BAR);
    send(&mut h, Command::SetScore(song(240.0, 2)));
    run(&mut e, 64);
    let after = h.shared.playhead_ticks();
    // 64 frames at 240 bpm is under 10 ticks; a jump would be thousands.
    assert!(
        (before..before + 20).contains(&after),
        "{before} -> {after}"
    );
    transport(&mut h, TransportCmd::Stop);
    run(&mut e, 64);
    assert_eq!(
        h.shared.playhead_ticks(),
        BAR,
        "Stop returns to the Seek tick"
    );
}

/// Plays `swaps` blocks of 64 frames, re-sending the same tempo map before
/// each when `resend` is set, and returns the playhead.
fn playhead_after(swaps: u64, resend: bool) -> i64 {
    let (mut e, mut h) = engine();
    send(&mut h, Command::SetScore(song(120.0, 1)));
    transport(&mut h, TransportCmd::Play);
    run(&mut e, 64);
    for v in 0..swaps {
        if resend {
            send(&mut h, Command::SetScore(song(120.0, 2 + v)));
        }
        run(&mut e, 64);
    }
    h.shared.playhead_ticks()
}

#[test]
fn repeated_same_tempo_swaps_do_not_move_the_playhead() {
    // 64 frames is 2.56 ticks at 120 bpm, so every block ends mid-tick; the
    // old round-up added up to a tick per swap.
    assert_eq!(playhead_after(60, true), playhead_after(60, false));
}

#[test]
fn a_same_tempo_swap_at_a_mid_tick_position_leaves_it_alone() {
    // 77 frames is 3.08 ticks: the swap lands mid-tick.
    let (before, after) = swap_playhead(77, 120.0);
    assert_eq!(after, before);
}
