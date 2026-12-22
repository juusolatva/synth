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

// Sequencer-level swaps (the engine calls `retime` then `rederive`).

fn seq_score(
    bpm: f32,
    events: Vec<project::compile::ScoreEvent>,
) -> std::sync::Arc<project::compile::Score> {
    with_bpm(&raw_score(vec![(0, events)], None, 1), bpm)
}

/// Swaps `old` for `new` the way the engine does.
fn swap(
    seq: &mut engine::sequencer::Sequencer,
    old: &project::compile::Score,
    new: &project::compile::Score,
) {
    seq.retime(&old.tempo, &new.tempo);
    seq.rederive(new);
}

fn offs_and_ons(seq: &engine::sequencer::Sequencer) -> (usize, usize) {
    let ev = seq.events(0);
    let ons = ev
        .iter()
        .filter(|e| matches!(e.event, engine::NoteEvent::On { .. }))
        .count();
    (ons, ev.len() - ons)
}

#[test]
fn a_held_note_keeps_its_musical_end_when_the_tempo_slows() {
    let old = seq_score(120.0, vec![ev(3840, 69, 100, 960)]);
    let new = seq_score(60.0, vec![ev(3840, 69, 100, 960)]);
    let mut seq = engine::sequencer::Sequencer::new();
    // Tick 3840 is frame 96000 at 120 bpm; the note ends at tick 4800 = 120000.
    seq.seek(&old, 0);
    seq.advance(&old, 100_000);
    assert_eq!(seq.active_notes(0), 1);
    // Tick 4000 is frame 100000. At 60 bpm the note ends at frame 240000.
    swap(&mut seq, &old, &new);
    assert_eq!(seq.position(), 200_000);
    seq.advance(&new, 39_999);
    assert_eq!(offs_and_ons(&seq), (0, 0), "released early");
    seq.advance(&new, 2);
    assert_eq!(offs_and_ons(&seq), (0, 1));
}

#[test]
fn a_held_note_keeps_its_musical_end_when_the_tempo_speeds_up() {
    let old = seq_score(120.0, vec![ev(3840, 69, 100, 960)]);
    let new = seq_score(240.0, vec![ev(3840, 69, 100, 960)]);
    let mut seq = engine::sequencer::Sequencer::new();
    seq.seek(&old, 0);
    seq.advance(&old, 100_000);
    swap(&mut seq, &old, &new);
    // Tick 4000 is frame 50000 at 240 bpm; the note ends at tick 4800 = 60000.
    assert_eq!(seq.position(), 50_000);
    seq.advance(&new, 9_999);
    assert_eq!(
        offs_and_ons(&seq),
        (0, 0),
        "held too long is fine, early is not"
    );
    seq.advance(&new, 2);
    assert_eq!(offs_and_ons(&seq), (0, 1), "held past its end");
}

/// Plays nine 64-frame blocks (the position is then frame 576, inside tick 23
/// whose note sounded at frame 575), swaps, and counts the notes started
/// afterwards in the next `frames`.
fn ons_after_swap(from_bpm: f32, to_bpm: f32, frames: usize) -> usize {
    let events = vec![ev(23, 60, 100, 10)];
    let old = seq_score(from_bpm, events.clone());
    let new = seq_score(to_bpm, events);
    let mut seq = engine::sequencer::Sequencer::new();
    seq.seek(&old, 0);
    for _ in 0..9 {
        seq.advance(&old, 64);
    }
    swap(&mut seq, &old, &new);
    seq.advance(&new, frames);
    offs_and_ons(&seq).0
}

#[test]
fn a_swap_to_a_faster_tempo_does_not_replay_a_note_that_already_played() {
    assert_eq!(ons_after_swap(120.0, 240.0, 4096), 0);
}

#[test]
fn a_swap_to_a_slower_tempo_skips_nothing() {
    // Swapping from 240 bpm (12.5 frames per tick) to 120 bpm while inside
    // tick 23 must not replay it, and the next note (tick 24) still plays once.
    let events = vec![ev(23, 60, 100, 10), ev(24, 62, 100, 10)];
    let old = seq_score(240.0, events.clone());
    let new = seq_score(120.0, events);
    let mut seq = engine::sequencer::Sequencer::new();
    seq.seek(&old, 0);
    // Tick 23 is frame 287.5 -> 288; play until just inside it.
    seq.advance(&old, 290);
    assert_eq!(offs_and_ons(&seq).0, 1);
    swap(&mut seq, &old, &new);
    seq.advance(&new, 4096);
    assert_eq!(offs_and_ons(&seq).0, 1, "only tick 24 plays after the swap");
}
