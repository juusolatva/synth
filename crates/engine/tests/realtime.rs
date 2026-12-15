//! Nothing inside `Engine::process` may allocate or free (PLAN.md 10, AGENTS.md).
//!
//! A counting global allocator checks `engine::rt::in_audio_scope()` and counts
//! allocations made inside it, per thread, so parallel tests do not interfere.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use engine::rt::AudioScope;
use engine::{Command, Engine, EngineConfig, EngineHandle, offline};
use project::ids::{ParamId, strip, synth};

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
