//! Nothing inside `Engine::process` may allocate or free (PLAN.md 10, AGENTS.md).
//!
//! A counting global allocator checks `engine::rt::in_audio_scope()` and counts
//! allocations made inside it, per thread, so parallel tests do not interfere.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use engine::rt::AudioScope;
use engine::synth::compile_patch;
use engine::{
    Command, Engine, EngineConfig, EngineHandle, GARBAGE_PENDING, GARBAGE_QUEUE_CAPACITY,
    PatchSwap, offline,
};
use project::ids::{ParamId, strip, synth};
use project::patch::presets;

thread_local! {
    static VIOLATIONS: Cell<usize> = const { Cell::new(0) };
}

struct AudioThreadGuard;

impl AudioThreadGuard {
    fn check() {
        if engine::rt::in_audio_scope() {
            let _ = VIOLATIONS.try_with(|v| v.set(v.get() + 1));
        }
    }
}

#[allow(unsafe_code)]
// SAFETY: every method forwards to `System` with the caller's arguments
// unchanged; the only addition is a thread-local counter, which never allocates.
unsafe impl GlobalAlloc for AudioThreadGuard {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        Self::check();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc(layout) }
    }
    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        Self::check();
        // SAFETY: same contract as the caller's.
        unsafe { System.alloc_zeroed(layout) }
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        Self::check();
        // SAFETY: same contract as the caller's.
        unsafe { System.dealloc(ptr, layout) }
    }
    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        Self::check();
        // SAFETY: same contract as the caller's.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static GUARD: AudioThreadGuard = AudioThreadGuard;

fn violations() -> usize {
    VIOLATIONS.with(Cell::get)
}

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
    // Compile everything off the guard, outside the audio scope.
    let swaps: Vec<Command> = (0..3).map(factory_swap).collect();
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
            handle.send(swaps[(i / 3) % 3].clone()).unwrap(); // mid-note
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
    let swap = factory_swap(2);
    let capacity = GARBAGE_QUEUE_CAPACITY + GARBAGE_PENDING;
    let sent = capacity + 60;
    for _ in 0..sent {
        handle.send(swap.clone()).unwrap();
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
