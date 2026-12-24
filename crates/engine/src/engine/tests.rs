//! Unit tests of the engine core (moved from `engine.rs` unchanged).

use super::*;
use crate::mixer::{InstrumentBox, InstrumentSwap};
use crate::synth::{DrumKit, PadConfig};
use crate::{PadPatchSwap, PatchSwap};
use project::ids::{ParamId, strip};

const SR: u32 = 48_000;

/// A pure sine patch (10 ms attack, 50 ms release), so pitch, level and
/// click checks are exact.
fn engine() -> (Engine, EngineHandle) {
    Engine::with_patch(EngineConfig { sample_rate: SR }, SynthPatch::sine())
}

fn left(out: &[f32]) -> Vec<f32> {
    out.iter().step_by(2).copied().collect()
}

#[test]
fn silent_until_a_note() {
    let (mut e, _h) = engine();
    let mut out = vec![1.0; 2 * 1000];
    e.process(&mut out);
    assert!(out.iter().all(|&x| x == 0.0));
}

#[test]
fn plays_the_commanded_pitch() {
    let (mut e, mut h) = engine();
    h.send(Command::NoteOn {
        track: 0,
        pitch: 69,
        vel: 127,
    })
    .unwrap();
    // Skip 0.1 s (limiter latency and fade-in), then count 2 s of cycles.
    let skip = SR as usize / 10;
    let mut out = vec![0.0; 2 * (skip + 2 * SR as usize)];
    e.process(&mut out);
    let l = left(&out)[skip..].to_vec();
    let rising = l.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
    assert!(
        (879..=881).contains(&rising),
        "{rising} cycles in 2 s, expected 880"
    );
    assert_eq!(out[0], out[1], "centred voice on both channels");
    let peak = l.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!((peak - 0.25).abs() < 0.01, "about -12 dBFS, got {peak}");
}

/// Largest sample-to-sample step a sine of this pitch and peak can make.
fn sine_slope(pitch: u8, peak: f32) -> f32 {
    std::f32::consts::TAU * dsp::pitch::midi_to_hz(f32::from(pitch)) / SR as f32 * peak
}

fn max_step(x: &[f32]) -> f32 {
    x.windows(2)
        .map(|w| (w[1] - w[0]).abs())
        .fold(0.0, f32::max)
}

#[test]
fn gain_changes_do_not_click() {
    let (mut e, mut h) = engine();
    let pitch = 81; // 880 Hz
    let mut all = Vec::new();
    h.send(Command::NoteOn {
        track: 0,
        pitch,
        vel: 127,
    })
    .unwrap();
    for (frames, db) in [
        (4_800, 6.0),
        (3_331, -40.0),
        (2_917, 0.0),
        (5_003, 6.0),
        (1_234, -60.0),
    ] {
        let mut out = vec![0.0; 2 * frames];
        e.process(&mut out);
        all.extend(left(&out));
        h.send(Command::SetParam {
            id: ParamId::master(strip::FADER_DB),
            value: db,
        })
        .unwrap();
    }
    let bound = sine_slope(pitch, 0.25 * dsp::db::db_to_gain(6.0));
    assert!(
        max_step(&all) < bound * 1.05,
        "max step {} vs sine slope {bound}",
        max_step(&all)
    );
}

#[test]
fn note_edges_do_not_click_at_any_phase() {
    // Note-off and note-on land on many different sine phases.
    for pitch in [57u8, 69, 81, 93] {
        for k in 0..12 {
            let (mut e, mut h) = engine();
            let mut all = Vec::new();
            let mut run = |e: &mut Engine, frames: usize| {
                let mut out = vec![0.0; 2 * frames];
                e.process(&mut out);
                all.extend(left(&out));
            };
            h.send(Command::NoteOn {
                track: 0,
                pitch,
                vel: 127,
            })
            .unwrap();
            run(&mut e, 2_000 + 37 * k);
            h.send(Command::NoteOff { track: 0, pitch }).unwrap();
            run(&mut e, 1_000 + 53 * k);
            h.send(Command::NoteOn {
                track: 0,
                pitch,
                vel: 127,
            })
            .unwrap();
            run(&mut e, 777 + 11 * k);
            h.send(Command::Panic).unwrap();
            run(&mut e, 4_000); // ~12 fade time constants plus the limiter delay
            let bound = sine_slope(pitch, 0.25);
            assert!(
                max_step(&all) < bound * 1.05,
                "pitch {pitch}, offset {k}: step {} vs {bound}",
                max_step(&all)
            );
            assert!(
                all[all.len() - 500..].iter().all(|&x| x == 0.0),
                "silent after panic"
            );
        }
    }
}

#[test]
fn a_command_sent_mid_block_takes_effect_at_the_next_block() {
    // Sent after 32 frames: block 0 is already rendered, so the note starts
    // at frame 64, exactly as if it had been sent at the boundary.
    let render = |split: usize| {
        let (mut e, mut h) = engine();
        let mut out = vec![0.0; 2 * 1024];
        e.process(&mut out[..2 * split]);
        h.send(Command::NoteOn {
            track: 0,
            pitch: 69,
            vel: 127,
        })
        .unwrap();
        e.process(&mut out[2 * split..]);
        out
    };
    let at_boundary = render(64);
    for split in [1, 32, 63] {
        assert!(render(split) == at_boundary, "sent after {split} frames");
    }
    let latency = 143;
    let first = left(&at_boundary).iter().position(|&x| x != 0.0).unwrap();
    assert_eq!(
        first,
        64 + latency + 1,
        "block 1, delayed by the limiter (its first sample is sin(0) = 0)"
    );
}

#[test]
fn drains_at_most_max_commands_per_block() {
    let (mut e, mut h) = engine();
    for _ in 0..600 {
        h.send(Command::NoteOn {
            track: 0,
            pitch: 60,
            vel: 1,
        })
        .unwrap();
    }
    assert_eq!(h.queued(), 600);
    let mut out = vec![0.0; 2 * BLOCK];
    e.process(&mut out);
    assert_eq!(h.queued(), 600 - crate::MAX_COMMANDS_PER_BLOCK);
    e.process(&mut out);
    assert_eq!(h.queued(), 0);
}

fn batch_note() -> Command {
    Command::NoteOn {
        track: 0,
        pitch: 60,
        vel: 1,
    }
}

#[test]
fn a_batch_straddling_the_block_limit_lands_in_one_block() {
    let (mut e, mut h) = engine();
    let max = crate::MAX_COMMANDS_PER_BLOCK;
    for _ in 0..max - 3 {
        h.send(batch_note()).unwrap();
    }
    h.send(Command::BatchBegin).unwrap();
    for _ in 0..10 {
        h.send(batch_note()).unwrap();
    }
    h.send(Command::BatchEnd).unwrap();
    for _ in 0..20 {
        h.send(batch_note()).unwrap();
    }
    let mut out = vec![0.0; 2 * BLOCK];
    e.process(&mut out);
    assert_eq!(h.queued(), 20, "the batch finished, then draining stopped");
    e.process(&mut out);
    assert_eq!(h.queued(), 0);
}

#[test]
fn free_slots_counts_the_room_exactly() {
    let (mut e, mut h) = engine();
    let cap = crate::COMMAND_QUEUE_CAPACITY;
    assert_eq!(h.free_slots(), cap);
    for n in 1..=5 {
        h.send(batch_note()).unwrap();
        assert_eq!(h.free_slots(), cap - n);
        assert_eq!(h.free_slots() + h.queued(), cap);
    }
    while h.send(batch_note()).is_ok() {}
    assert_eq!(h.free_slots(), 0);
    let mut out = vec![0.0; 2 * BLOCK];
    e.process(&mut out);
    assert_eq!(h.free_slots(), cap - h.queued());
    assert!(h.free_slots() >= crate::MAX_COMMANDS_PER_BLOCK);
    for _ in 0..8 {
        e.process(&mut out);
    }
    assert_eq!(h.free_slots(), cap);
}

#[test]
fn send_batch_queues_all_or_nothing() {
    let (mut e, mut h) = engine();
    let cap = crate::COMMAND_QUEUE_CAPACITY;
    let batch = |n: usize| -> Vec<Command> {
        let mut v = vec![Command::BatchBegin];
        v.extend((0..n).map(|_| batch_note()));
        v.push(Command::BatchEnd);
        v
    };
    for _ in 0..cap - 4 {
        h.send(batch_note()).unwrap();
    }
    // Four places left: a batch of 5 does not fit, and none of it is queued.
    let back = h.send_batch(batch(3)).unwrap_err();
    assert_eq!(back.len(), 5);
    assert_eq!(h.free_slots(), 4);
    // A batch of exactly the free room goes in whole.
    h.send_batch(batch(2)).unwrap();
    assert_eq!(h.free_slots(), 0);
    assert_eq!(h.queued(), cap);
    let mut out = vec![0.0; 2 * BLOCK];
    for _ in 0..9 {
        e.process(&mut out);
    }
    assert_eq!(h.queued(), 0);
    assert!(h.send_batch(Vec::new()).is_ok());
}

#[test]
fn a_batch_that_starts_after_the_limit_waits_whole() {
    let (mut e, mut h) = engine();
    let max = crate::MAX_COMMANDS_PER_BLOCK;
    for _ in 0..max {
        h.send(batch_note()).unwrap();
    }
    h.send(Command::BatchBegin).unwrap();
    h.send(batch_note()).unwrap();
    h.send(Command::BatchEnd).unwrap();
    let mut out = vec![0.0; 2 * BLOCK];
    e.process(&mut out);
    assert_eq!(h.queued(), 3);
}

#[test]
fn a_batch_without_an_end_drains_to_the_empty_queue() {
    let (mut e, mut h) = engine();
    h.send(Command::BatchBegin).unwrap();
    for _ in 0..1000 {
        h.send(batch_note()).unwrap();
    }
    h.send(Command::BatchBegin).unwrap(); // nested: no-op
    let mut out = vec![0.0; 2 * BLOCK];
    e.process(&mut out);
    assert_eq!(h.queued(), 0);
    // A stray end changes nothing and the normal limit applies again.
    h.send(Command::BatchEnd).unwrap();
    for _ in 0..600 {
        h.send(batch_note()).unwrap();
    }
    e.process(&mut out);
    assert_eq!(
        h.queued(),
        601 - crate::MAX_COMMANDS_PER_BLOCK,
        "the stray end counts as one"
    );
}

#[test]
fn latency_is_the_limiter_lookahead() {
    let (e, _) = engine();
    assert_eq!(e.latency_frames(), 143);
}

#[test]
fn zero_velocity_is_a_note_off_for_that_pitch_only() {
    let (mut e, mut h) = engine();
    let mut out = vec![0.0; 2 * 4800];
    h.send(Command::NoteOn {
        track: 0,
        pitch: 60,
        vel: 100,
    })
    .unwrap();
    e.process(&mut out);
    h.send(Command::NoteOn {
        track: 0,
        pitch: 62,
        vel: 0,
    })
    .unwrap(); // a different pitch
    e.process(&mut out);
    e.process(&mut out);
    assert!(out.iter().any(|&x| x != 0.0), "note 60 keeps sounding");
}

#[test]
fn panic_and_zero_velocity_release() {
    let (mut e, mut h) = engine();
    let mut out = vec![0.0; 2 * 4800];
    h.send(Command::NoteOn {
        track: 0,
        pitch: 60,
        vel: 100,
    })
    .unwrap();
    h.send(Command::NoteOn {
        track: 0,
        pitch: 60,
        vel: 0,
    })
    .unwrap();
    e.process(&mut out);
    e.process(&mut out);
    assert!(out.iter().all(|&x| x == 0.0), "vel 0 is a note-off");

    h.send(Command::NoteOn {
        track: 0,
        pitch: 60,
        vel: 100,
    })
    .unwrap();
    e.process(&mut out);
    h.send(Command::Panic).unwrap();
    e.process(&mut out);
    e.process(&mut out);
    assert!(out.iter().all(|&x| x == 0.0));
}

#[test]
fn a_panic_after_more_than_a_block_limit_of_batched_events_still_lands() {
    let (mut e, mut h) = engine();
    h.send(Command::BatchBegin).unwrap();
    for _ in 0..600 {
        h.send(note_on(60)).unwrap();
    }
    h.send(Command::Panic).unwrap();
    h.send(Command::BatchEnd).unwrap();
    let mut out = vec![0.0; 2 * 4800];
    e.process(&mut out);
    e.process(&mut out);
    e.process(&mut out);
    assert!(out.iter().all(|&x| x == 0.0), "the Panic was not dropped");
}

#[test]
fn notes_for_other_tracks_are_ignored_until_the_mixer() {
    let (mut e, mut h) = engine();
    for track in [1u8, 7, 255] {
        h.send(Command::NoteOn {
            track,
            pitch: 60,
            vel: 127,
        })
        .unwrap();
    }
    let mut out = vec![0.0; 2 * 4800];
    e.process(&mut out);
    assert!(out.iter().all(|&x| x == 0.0));
    h.send(Command::NoteOn {
        track: INSTRUMENT_TRACK,
        pitch: 60,
        vel: 127,
    })
    .unwrap();
    e.process(&mut out);
    assert!(out.iter().any(|&x| x != 0.0));
}

#[test]
fn full_queue_returns_the_command_and_counts_it() {
    let (_e, mut h) = engine();
    for _ in 0..crate::COMMAND_QUEUE_CAPACITY {
        h.send(Command::Panic).unwrap();
    }
    assert_eq!(h.send(Command::Panic), Err(Command::Panic));
    assert_eq!(h.shared.dropped_commands(), 1);
}

#[test]
fn publishes_peak_and_frames() {
    let (mut e, mut h) = engine();
    h.send(Command::NoteOn {
        track: 0,
        pitch: 60,
        vel: 127,
    })
    .unwrap();
    let mut out = vec![0.0; 2 * 4800];
    e.process(&mut out);
    assert_eq!(h.shared.frames_rendered(), 4800);
    let p = h.shared.take_master_peak();
    assert!(p > 0.2 && p <= 0.26, "{p}");
}

fn swap(track: u8, patch: SynthPatch) -> Command {
    Command::SetPatch(Box::new(PatchSwap { track, patch }))
}

#[test]
fn notes_queued_before_a_patch_swap_apply_before_it() {
    // Note 60 sounds on 16 voices, then the patch goes to 1 voice, which
    // releases held keys, then note 64 starts. If the swap were applied
    // first, 60 and 64 would form a mono note stack and 60 would sound on
    // after 64 is released.
    let mono = SynthPatch {
        voices: 1,
        ..SynthPatch::sine()
    };
    let (mut e, mut h) = engine();
    h.send(Command::NoteOn {
        track: 0,
        pitch: 60,
        vel: 127,
    })
    .unwrap();
    h.send(swap(0, mono)).unwrap();
    h.send(Command::NoteOn {
        track: 0,
        pitch: 64,
        vel: 127,
    })
    .unwrap();
    let mut out = vec![0.0; 2 * 4800];
    e.process(&mut out);
    assert!(out.iter().any(|&x| x != 0.0));
    h.send(Command::NoteOff {
        track: 0,
        pitch: 64,
    })
    .unwrap();
    e.process(&mut out);
    e.process(&mut out);
    assert!(
        out.iter().all(|&x| x == 0.0),
        "note 60 was released by the swap, so nothing sounds after 64 ends"
    );
}

/// Peak of a velocity 40 hit on a one-pad kit, with `then` sent right after
/// the note, before any audio.
fn pad_hit_peak(then: Option<Command>) -> f32 {
    let (mut e, mut h) = engine();
    let pad = PadConfig {
        note: 60,
        tune: 60,
        choke: 0,
        patch: SynthPatch {
            vel_sens: 0.0,
            ..SynthPatch::sine()
        },
    };
    h.send(Command::SetInstrument(Box::new(InstrumentSwap {
        track: 0,
        patch: None,
        instrument: Some(InstrumentBox(Box::new(DrumKit::new(SR as f32, &[pad])))),
    })))
    .unwrap();
    let mut out = vec![0.0; 2 * 4800];
    e.process(&mut out);
    h.send(Command::NoteOn {
        track: 0,
        pitch: 60,
        vel: 40,
    })
    .unwrap();
    if let Some(command) = then {
        h.send(command).unwrap();
    }
    e.process(&mut out);
    out.iter().fold(0.0f32, |m, x| m.max(x.abs()))
}

#[test]
fn notes_queued_before_a_pad_patch_apply_before_it() {
    // The hit takes its gain from the patch of the time: applied first, the
    // new velocity sensitivity would make it far quieter.
    let patch = SynthPatch {
        vel_sens: 1.0,
        ..SynthPatch::sine()
    };
    let swap = Command::SetPadPatch(Box::new(PadPatchSwap {
        track: 0,
        pad: 0,
        patch,
    }));
    let alone = pad_hit_peak(None);
    assert!(alone > 0.1, "{alone}");
    assert_eq!(pad_hit_peak(Some(swap)), alone);
}

#[test]
fn a_level_only_patch_swap_keeps_the_note_playing_without_a_click() {
    let pitch = 81;
    let (mut e, mut h) = engine();
    h.send(Command::NoteOn {
        track: 0,
        pitch,
        vel: 127,
    })
    .unwrap();
    let mut out = vec![0.0; 2 * 4800];
    e.process(&mut out);
    let mut all = left(&out);
    let mut quieter = SynthPatch::sine();
    quieter.oscs[0].level = 0.5;
    h.send(swap(0, quieter)).unwrap();
    for _ in 0..3 {
        e.process(&mut out);
        all.extend(left(&out));
    }
    let bound = sine_slope(pitch, 0.25);
    assert!(
        max_step(&all) < bound * 1.05,
        "max step {} vs {bound}",
        max_step(&all)
    );
    let tail = &all[all.len() - 2000..];
    let peak = tail.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!((peak - 0.125).abs() < 0.01, "half the level, got {peak}");
}

/// Renders `blocks` blocks of 4800 frames and returns the peak of the
/// last 2000 left-channel frames.
fn tail_peak(e: &mut Engine, blocks: usize) -> f32 {
    let mut out = vec![0.0; 2 * 4800];
    for _ in 0..blocks {
        e.process(&mut out);
    }
    let l = left(&out);
    l[l.len() - 2000..]
        .iter()
        .fold(0.0f32, |m, x| m.max(x.abs()))
}

fn note_on(pitch: u8) -> Command {
    Command::NoteOn {
        track: 0,
        pitch,
        vel: 127,
    }
}

#[test]
fn a_patch_swap_for_another_track_is_ignored_but_still_retired() {
    let (mut e, mut h) = engine();
    let mut quiet = SynthPatch::sine();
    quiet.oscs[0].level = 0.5;
    h.send(swap(3, quiet)).unwrap();
    h.send(note_on(69)).unwrap();
    // The sine at full level peaks at 0.25 after the master chain (half
    // the level gives 0.125, see the level-only swap test).
    let peak = tail_peak(&mut e, 3);
    assert!((peak - 0.25).abs() < 0.01, "patch was applied: {peak}");
    assert_eq!(h.collect_garbage(), 1);
    assert_eq!(h.collect_garbage(), 0);
}

#[test]
fn a_note_queued_before_a_patch_swap_is_not_dropped() {
    let (mut e, mut h) = engine();
    h.send(note_on(69)).unwrap();
    h.send(swap(0, SynthPatch::sine())).unwrap();
    let peak = tail_peak(&mut e, 2);
    assert!((peak - 0.25).abs() < 0.01, "note 69 sounds: {peak}");
}

#[test]
fn a_swap_keeps_earlier_notes_sounding_on_a_polyphonic_patch() {
    let (mut e, mut h) = engine();
    h.send(note_on(60)).unwrap();
    h.send(swap(0, SynthPatch::sine())).unwrap();
    h.send(note_on(64)).unwrap();
    tail_peak(&mut e, 1);
    h.send(Command::NoteOff {
        track: 0,
        pitch: 64,
    })
    .unwrap();
    let peak = tail_peak(&mut e, 3);
    assert!((peak - 0.25).abs() < 0.01, "note 60 still sounds: {peak}");
}

#[test]
fn a_hand_built_unsanitized_patch_cannot_reach_the_voices() {
    let mut bad = SynthPatch::sine();
    bad.voices = 0;
    bad.filter.cutoff_hz = f32::NAN;
    bad.filter.resonance = 50.0;
    bad.noise_level = f32::NAN;
    bad.routing.filter_env_oct = f32::NAN;
    bad.amp_env.attack_s = f32::NAN;
    bad.oscs[0].level = 4.0;
    let (mut e, mut h) = engine();
    h.send(swap(0, bad)).unwrap();
    for pitch in [48u8, 52, 55, 59] {
        h.send(note_on(pitch)).unwrap();
    }
    let mut out = vec![0.0; 2 * 48_000];
    e.process(&mut out);
    assert!(out.iter().all(|x| x.is_finite()));
    assert_eq!(h.shared.non_finite_samples(), 0);
    // Clamped to one voice, the chord leaves only its last note, and the
    // oscillator level is clamped to 1 (a sine peaks at 0.25 after the
    // master chain). Unclamped, it would be about four times louder.
    let l = left(&out);
    let peak = l[l.len() - 2000..]
        .iter()
        .fold(0.0f32, |m, x| m.max(x.abs()));
    assert!((peak - 0.25).abs() < 0.02, "sanitized level: {peak}");
}

#[test]
fn retired_patches_come_back_once_each() {
    let (mut e, mut h) = engine();
    for _ in 0..5 {
        h.send(swap(0, SynthPatch::sine())).unwrap();
    }
    let mut out = vec![0.0; 2 * 64];
    e.process(&mut out);
    assert_eq!(h.collect_garbage(), 5);
    assert_eq!(h.shared.leaked_garbage(), 0);
}

/// The most a command drain can leave in the list still has room for a full
/// block of live notes. One thread cannot queue that many commands, so the
/// count is set by hand.
#[test]
fn live_notes_fit_after_the_largest_command_drain() {
    let (mut e, mut h) = engine();
    let mut live = h.take_live().unwrap();
    let most = MAX_COMMANDS_PER_BLOCK + COMMAND_QUEUE_CAPACITY;
    e.live_count = most;
    for _ in 0..MAX_LIVE_PER_BLOCK {
        let note = LiveNote {
            track: 0,
            pitch: 60,
            vel: 100,
        };
        live.push(note).unwrap();
    }
    e.drain_live();
    assert_eq!(e.live_count, most + MAX_LIVE_PER_BLOCK);
}
