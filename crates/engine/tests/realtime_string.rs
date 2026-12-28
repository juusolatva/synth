//! A live change between oscillators and string never allocates or frees on the
//! audio thread (PLAN.md 10), on a synth track and on a drum pad, with notes
//! held, voices stolen, knobs turned and a panic.

mod common;

use common::rig::{Pad, drum_project, kit_drums, pad_param_cmd, pad_patch_cmd, pad_preset};
use engine::synth::{SynthPatch, compile_patch};
use engine::{Command, Engine, EngineConfig, EngineHandle, PatchSwap};
use project::ids::{ParamId, StripId, TrackId, synth};
use project::patch::{PatchSpec, SoundModel, presets};

#[path = "common/alloc_guard.rs"]
mod alloc_guard;

use alloc_guard::{AudioThreadGuard, violations};

#[global_allocator]
static GUARD: AudioThreadGuard = AudioThreadGuard;

const SIZES: [usize; 4] = [64, 17, 1021, 333];
const RATES: [u32; 2] = [44_100, 192_000];
/// The track of `rig::drum_project`.
const KIT_TRACK: TrackId = TrackId(101);

/// Values for the string's knobs, turned in this order.
const KNOBS: [(u16, f32); 8] = [
    (synth::STRING_RING, 1.0),
    (synth::STRING_FEEDBACK, 1.0),
    (synth::STRING_DECAY_S, 0.3),
    (synth::STRING_PICKUP_POS, 0.4),
    (synth::STRING_MUTE, 0.7),
    (synth::STRING_UNEVENNESS, 1.0),
    (synth::STRING_RING, 0.0),
    (synth::STRING_BEAT_CENTS, 10.0),
];

fn string() -> SynthPatch {
    let mut patch = compile_patch(&PatchSpec {
        model: SoundModel::String,
        ..PatchSpec::default()
    });
    patch.string.ring = 0.5;
    patch.string.voice.feedback = 0.5;
    patch
}

/// Oscillators with unison, so that both of their paths change to and from the
/// string.
fn oscillators(round: usize) -> SynthPatch {
    let mut patch = compile_patch(&presets::factory()[0]);
    patch.oscs[0].unison_voices = if round.is_multiple_of(2) { 5 } else { 1 };
    patch
}

/// Renders a few callbacks of `size` frames and frees the garbage.
fn step((engine, handle): &mut Rig, commands: Vec<Command>, size: usize) -> f32 {
    for command in commands {
        handle.send(command).expect("room");
    }
    let mut buf = vec![0.0f32; 2 * size];
    let mut peak = 0.0f32;
    for _ in 0..(2048usize.div_ceil(size)) {
        engine.process(&mut buf);
        peak = buf.iter().fold(peak, |m, x| m.max(x.abs()));
    }
    handle.collect_garbage();
    peak
}

fn note(pitch: u8) -> Command {
    Command::NoteOn {
        track: 0,
        pitch,
        vel: 100,
    }
}

fn track_patch(patch: SynthPatch) -> Command {
    Command::SetPatch(Box::new(PatchSwap { track: 0, patch }))
}

fn track_round(rig: &mut Rig, round: usize) {
    let size = SIZES[round % 4];
    let (id, value) = KNOBS[round % KNOBS.len()];
    let knob = Command::SetParam {
        id: ParamId::synth(0, id),
        value,
    };
    // More notes than voices, so that the last ones steal.
    let chord = (0..19).map(|k| note(36 + 3 * k)).collect();
    step(rig, vec![track_patch(string())], size);
    assert!(step(rig, chord, size) > 0.01);
    step(rig, vec![knob, note(36), note(36)], size);
    step(rig, vec![track_patch(oscillators(round))], size);
    step(rig, vec![note(36), note(95), note(96)], size);
    step(rig, vec![track_patch(string()), note(95), note(97)], size);
    step(rig, vec![Command::Panic, note(40)], size);
}

/// The test kit built for `rate`.
fn kit_at(rate: u32) -> Command {
    let snapshot = drum_project(kit_drums())
        .strip_snapshot(StripId::Track(KIT_TRACK))
        .expect("the track is there");
    let swap = engine::build::instrument_swap(&snapshot, rate);
    Command::SetInstrument(swap.expect("a track has an instrument"))
}

fn pad_round(rig: &mut Rig, round: usize) {
    let size = SIZES[round % 4];
    let pad = Pad(0);
    let knob = pad_param_cmd(pad, KNOBS[round % KNOBS.len()]);
    step(rig, vec![pad_patch_cmd(pad, string())], size);
    assert!(step(rig, vec![note(60)], size) > 0.01);
    step(rig, vec![knob, note(60)], size);
    step(rig, vec![pad_patch_cmd(pad, pad_preset(pad))], size);
    step(rig, vec![note(60)], size);
    step(rig, vec![pad_patch_cmd(pad, string()), note(60)], size);
    step(rig, vec![Command::Panic, note(60)], size);
}

type Rig = (Engine, EngineHandle);

/// Sixteen rounds at each rate, after `setup`, under the guard.
fn assert_never_allocates(setup: impl Fn(u32) -> Vec<Command>, round: fn(&mut Rig, usize)) {
    for sample_rate in RATES {
        let mut rig = Engine::new(EngineConfig { sample_rate });
        step(&mut rig, setup(sample_rate), 64);
        let before = violations();
        for i in 0..16 {
            round(&mut rig, i);
        }
        assert_eq!(violations() - before, 0, "at {sample_rate}");
        assert_eq!(rig.1.shared.leaked_garbage(), 0);
    }
}

#[test]
fn switching_a_track_between_oscillators_and_string_never_allocates() {
    assert_never_allocates(|_| Vec::new(), track_round);
}

/// Strings held for a second, so that their feedback sounds (it starts 0.6 s
/// after a pick), while a knob is turned, the source changes and they are
/// released.
#[test]
fn a_string_feeding_back_never_allocates() {
    for sample_rate in RATES {
        let mut rig = Engine::new(EngineConfig { sample_rate });
        step(&mut rig, vec![track_patch(string())], 64);
        let before = violations();
        let turned = [
            Command::SetParam {
                id: ParamId::synth(0, synth::STRING_FEEDBACK),
                value: 1.0,
            },
            track_patch(oscillators(0)),
            Command::NoteOff {
                track: 0,
                pitch: 40,
            },
        ];
        for command in turned {
            step(&mut rig, vec![track_patch(string()), note(40)], 64);
            for _ in 0..sample_rate / 2048 {
                step(&mut rig, Vec::new(), 1021);
            }
            assert!(step(&mut rig, Vec::new(), 17) > 0.004, "still held");
            step(&mut rig, vec![command], 333);
        }
        assert_eq!(violations() - before, 0, "at {sample_rate}");
        assert_eq!(rig.1.shared.leaked_garbage(), 0);
    }
}

#[test]
fn switching_a_pad_between_oscillators_and_string_never_allocates() {
    assert_never_allocates(|rate| vec![kit_at(rate)], pad_round);
}
