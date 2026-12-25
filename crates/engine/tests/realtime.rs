//! Nothing inside `Engine::process` may allocate or free (PLAN.md 10, AGENTS.md).
//!
//! A counting global allocator checks `engine::rt::in_audio_scope()` and counts
//! allocations made inside it, per thread, so parallel tests do not interfere.

mod common;

use engine::rt::AudioScope;
use engine::synth::compile_patch;
use engine::{
    Command, Engine, EngineConfig, EngineHandle, GARBAGE_PENDING, GARBAGE_QUEUE_CAPACITY,
    PatchSwap, offline,
};
use project::ids::{ParamId, strip, synth};
use project::patch::presets;

#[path = "common/alloc_guard.rs"]
mod alloc_guard;

use alloc_guard::{AudioThreadGuard, violations};

#[global_allocator]
static GUARD: AudioThreadGuard = AudioThreadGuard;

#[test]
fn guard_detects_allocations_in_the_audio_scope() {
    let before = violations();
    {
        let _scope = AudioScope::enter();
        let v = std::hint::black_box(vec![1u8; 32]);
        drop(v);
    }
    assert_eq!(violations() - before, 2, "one alloc and one free");
    let _outside = std::hint::black_box(vec![0u8; 32]);
    assert_eq!(
        violations() - before,
        2,
        "allocations outside the scope are fine"
    );
}

/// Puts the filter envelope, an LFO on every destination, strong resonance
/// and drive to work; `wave` is the LFO shape index.
fn modulation_setup(handle: &mut EngineHandle, wave: f32) {
    for (id, value) in [
        (synth::LFO_WAVE, wave),
        (synth::LFO_RATE_HZ, 12.0),
        (synth::LFO_RETRIGGER, 1.0),
        (synth::LFO_FADE_S, 0.1),
        (synth::LFO_TO_PITCH_SEMIS, 1.0),
        (synth::LFO_TO_CUTOFF_OCT, 3.0),
        (synth::LFO_TO_AMP, 0.5),
        (synth::LFO_TO_PW, 0.3),
        (synth::FILTER_RESONANCE, 0.95),
        (synth::FILTER_DRIVE, 0.6),
        (synth::FILTER_ENV_OCT, 4.0),
        (synth::osc(1, synth::OSC_WAVE), 3.0),
    ] {
        handle
            .send(Command::SetParam {
                id: ParamId::synth(0, id),
                value,
            })
            .unwrap();
    }
}

/// Every synth parameter, with ordinary and hostile values.
fn synth_param_storm(handle: &mut EngineHandle, round: usize) {
    let ids = [
        synth::VOICES,
        synth::LEGATO,
        synth::GLIDE_S,
        synth::VEL_SENS,
        synth::PAN,
        synth::TRIM_DB,
        synth::NOISE_LEVEL,
        synth::AMP_ATTACK_S,
        synth::AMP_DECAY_S,
        synth::AMP_SUSTAIN,
        synth::AMP_RELEASE_S,
        synth::FILTER_MODE,
        synth::FILTER_CUTOFF_HZ,
        synth::FILTER_RESONANCE,
        synth::FILTER_KEYTRACK,
        synth::FILTER_DRIVE,
        synth::FILTER_ATTACK_S,
        synth::FILTER_DECAY_S,
        synth::FILTER_SUSTAIN,
        synth::FILTER_RELEASE_S,
        synth::LFO_WAVE,
        synth::LFO_RATE_HZ,
        synth::LFO_RETRIGGER,
        synth::LFO_FADE_S,
        synth::FILTER_ENV_OCT,
        synth::LFO_TO_PITCH_SEMIS,
        synth::LFO_TO_CUTOFF_OCT,
        synth::LFO_TO_AMP,
        synth::LFO_TO_PW,
        synth::VEL_TO_CUTOFF_OCT,
    ]
    .into_iter()
    .chain((0..synth::OSCS).flat_map(|i| (0..5).map(move |f| synth::osc(i, f))));
    for (k, id) in ids.enumerate() {
        let value = [0.5, 1.0, 0.0, 3.0, f32::NAN, 0.02][(k + round) % 6];
        handle
            .send(Command::SetParam {
                id: ParamId::synth(0, id),
                value,
            })
            .unwrap();
    }
}

#[test]
fn process_never_allocates() {
    let (mut engine, mut handle) = Engine::new(EngineConfig {
        sample_rate: 44_100,
    });
    let mut buf = vec![0.0f32; 2 * 4096];
    let before = violations();
    for (i, size) in [1usize, 17, 64, 1021, 4096, 3, 256]
        .iter()
        .cycle()
        .take(600)
        .enumerate()
    {
        let note = |k: usize| 30 + (k % 60) as u8;
        match i % 60 {
            // A 20-note chord: more than 16 voices, so stealing runs.
            0 => (0..20).for_each(|k| {
                handle
                    .send(Command::NoteOn {
                        track: 0,
                        pitch: note(i + 3 * k),
                        vel: 100,
                    })
                    .unwrap();
            }),
            2 => modulation_setup(&mut handle, 4.0),
            5 => modulation_setup(&mut handle, 0.0),
            10 => handle
                .send(Command::SetParam {
                    id: ParamId::master(strip::FADER_DB),
                    value: 6.0,
                })
                .unwrap(),
            15 => synth_param_storm(&mut handle, i),
            20 => handle
                .send(Command::SetParam {
                    id: ParamId::master(strip::FADER_DB),
                    value: -12.0,
                })
                .unwrap(),
            25 => {
                // Mono with legato and glide, overlapping notes.
                for (id, v) in [
                    (synth::VOICES, 1.0),
                    (synth::LEGATO, 1.0),
                    (synth::GLIDE_S, 0.05),
                ] {
                    handle
                        .send(Command::SetParam {
                            id: ParamId::synth(0, id),
                            value: v,
                        })
                        .unwrap();
                }
                for k in 0..4 {
                    handle
                        .send(Command::NoteOn {
                            track: 0,
                            pitch: note(i + k),
                            vel: 90,
                        })
                        .unwrap();
                }
            }
            30 => (0..20).for_each(|k| {
                handle
                    .send(Command::NoteOff {
                        track: 0,
                        pitch: note(i - 30 + 3 * k),
                    })
                    .unwrap();
            }),
            35 => handle
                .send(Command::SetParam {
                    id: ParamId::synth(0, synth::VOICES),
                    value: 16.0,
                })
                .unwrap(),
            40 => handle.send(Command::Panic).unwrap(),
            _ => {}
        }
        engine.process(&mut buf[..size * 2]);
    }
    // A command flood larger than one block's drain limit.
    for _ in 0..2000 {
        handle
            .send(Command::NoteOn {
                track: 0,
                pitch: 60,
                vel: 1,
            })
            .unwrap();
    }
    engine.process(&mut buf);
    assert_eq!(
        violations() - before,
        0,
        "Engine::process allocated or freed memory"
    );
}

#[test]
fn offline_render_allocates_only_outside_the_audio_scope() {
    let (mut engine, mut handle) = Engine::new(EngineConfig {
        sample_rate: 48_000,
    });
    handle
        .send(Command::NoteOn {
            track: 0,
            pitch: 69,
            vel: 127,
        })
        .unwrap();
    let before = violations();
    let out = offline::render(&mut engine, 48_000, 333);
    assert_eq!(violations() - before, 0);
    assert_eq!(out.len(), 96_000);
}

fn factory_swap(index: usize) -> Command {
    let specs = presets::factory();
    Command::SetPatch(Box::new(PatchSwap {
        track: 0,
        patch: compile_patch(&specs[index % specs.len()]),
    }))
}

#[test]
fn live_patch_swaps_never_allocate_or_free() {
    let (mut engine, mut handle) = Engine::new(EngineConfig {
        sample_rate: 44_100,
    });
    let mut buf = vec![0.0f32; 2 * 1021];
    let before = violations();
    let mut freed = 0;
    for i in 0..300 {
        if i % 10 == 0 {
            for k in 0..4 {
                handle
                    .send(Command::NoteOn {
                        track: 0,
                        pitch: 48 + 4 * k,
                        vel: 100,
                    })
                    .unwrap();
            }
        }
        if i % 3 == 1 {
            // A fresh command each time (`Command` is not `Clone`); built outside
            // the audio scope, so the guard only sees the engine.
            handle.send(factory_swap((i / 3) % 3)).unwrap(); // mid-note
        }
        if i % 10 == 7 {
            handle.send(Command::Panic).unwrap();
        }
        engine.process(&mut buf[..2 * [64, 17, 1021, 333][i % 4]]);
        freed += handle.collect_garbage();
    }
    assert_eq!(violations() - before, 0, "a patch swap allocated or freed");
    assert_eq!(freed, 100, "every replaced patch came back");
    assert_eq!(handle.shared.leaked_garbage(), 0);
}

#[test]
fn a_full_garbage_queue_parks_then_leaks_and_never_frees_on_the_audio_thread() {
    let (mut engine, mut handle) = Engine::new(EngineConfig {
        sample_rate: 48_000,
    });
    let capacity = GARBAGE_QUEUE_CAPACITY + GARBAGE_PENDING;
    let sent = capacity + 60;
    for _ in 0..sent {
        handle.send(factory_swap(2)).unwrap();
    }
    let mut buf = vec![0.0f32; 2 * 64];
    let before = violations();
    for _ in 0..sent.div_ceil(engine::MAX_COMMANDS_PER_BLOCK) {
        engine.process(&mut buf); // never collected: the queue fills
    }
    assert_eq!(handle.queued(), 0, "every swap was applied");
    assert_eq!(violations() - before, 0, "allocated or freed in process");
    assert_eq!(handle.shared.leaked_garbage() as usize, sent - capacity);
    assert_eq!(handle.collect_garbage(), GARBAGE_QUEUE_CAPACITY);
    engine.process(&mut buf); // retries the parked values
    assert_eq!(violations() - before, 0);
    assert_eq!(handle.collect_garbage(), GARBAGE_PENDING);
    assert_eq!(handle.shared.leaked_garbage() as usize, sent - capacity);
    assert_eq!(handle.collect_garbage(), 0);
}

/// Mod slots wired, rewired and cleared under sounding notes, on every
/// destination, with LFO 2, the mod envelope, pink noise and unison of every
/// count.
#[test]
fn mod_slots_never_allocate_in_process() {
    use project::ids::synth::{ModField, mod_slot};
    let (mut engine, mut handle) = Engine::new(EngineConfig {
        sample_rate: common::SR,
    });
    let mut buf = vec![0.0f32; 2 * 1021];
    let before = violations();
    let send = |handle: &mut EngineHandle, id, value| {
        let id = ParamId::synth(0, id);
        handle.send(Command::SetParam { id, value }).unwrap();
    };
    send(&mut handle, synth::NOISE_KIND, 1.0);
    send(&mut handle, synth::NOISE_LEVEL, 0.3);
    send(&mut handle, synth::LFO2_RETRIGGER, 1.0);
    // A looped song, counted in, for the synced LFOs.
    for cmd in [
        Command::SetScore(common::song_a()),
        Command::Transport(engine::TransportCmd::Seek(8 * common::BEAT - 100)),
        Command::Transport(engine::TransportCmd::PlayAfter(common::BEAT / 8)),
    ] {
        handle.send(cmd).unwrap();
    }
    for pitch in [40, 52, 64, 67] {
        let note = Command::NoteOn {
            track: 0,
            pitch,
            vel: 100,
        };
        handle.send(note).unwrap();
    }
    for round in 0..200u32 {
        let slot = (round % 8) as u8;
        let fields = [
            (ModField::From, (1 + round % 7) as f32),
            (ModField::To, (round % 16) as f32),
            (ModField::Amount, (round % 5) as f32 * 0.5 - 1.0),
            (ModField::Via, (round % 3) as f32),
        ];
        for (field, value) in fields {
            send(&mut handle, mod_slot(slot, field), value);
        }
        for (field, value) in [
            (synth::OSC_UNISON, (1 + round / 3 % 8) as f32),
            (synth::OSC_UNI_DETUNE, (round % 60) as f32),
        ] {
            send(&mut handle, synth::osc((round % 3) as u8, field), value);
        }
        send(&mut handle, synth::UNISON_SPREAD, (round / 13 % 2) as f32);
        // Synced and free, locked and retriggered.
        send(&mut handle, synth::LFO_SYNC, (round / 7 % 16) as f32);
        send(&mut handle, synth::LFO2_SYNC, (round / 5 % 16) as f32);
        send(&mut handle, synth::LFO2_RETRIGGER, (round / 11 % 2) as f32);
        engine.process(&mut buf[..2 * [1, 17, 64, 1021][round as usize % 4]]);
        handle.collect_garbage();
    }
    assert_eq!(violations() - before, 0, "allocated or freed in process");
}
