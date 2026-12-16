//! Nothing inside `Engine::process` may allocate or free (PLAN.md 10, AGENTS.md).
//!
//! A counting global allocator checks `engine::rt::in_audio_scope()` and counts
//! allocations made inside it, per thread, so parallel tests do not interfere.

mod common;

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use engine::mixer::{StripInit, StripKind, StripRef};
use engine::rt::AudioScope;
use engine::synth::compile_patch;
use engine::{
    Command, Engine, EngineConfig, EngineHandle, Event, GARBAGE_PENDING, GARBAGE_QUEUE_CAPACITY,
    PatchSwap, TransportCmd, offline,
};
use project::ids::{ParamId, strip, synth};
use project::model::PanLaw;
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
        match i % 12 {
            0 | 5 | 8 => handle
                .send(Command::SetScore(scores[(i / 3) % scores.len()].clone()))
                .unwrap(),
            2 => handle.send(transport(TransportCmd::Seek(0))).unwrap(),
            3 => handle.send(transport(TransportCmd::Pause)).unwrap(),
            4 => handle.send(transport(TransportCmd::Play)).unwrap(),
            6 => handle.send(transport(TransportCmd::Stop)).unwrap(),
            7 => handle.send(transport(TransportCmd::Stop)).unwrap(),
            9 => {
                handle
                    .send(transport(TransportCmd::Seek(-960 + 7 * (i as i64))))
                    .unwrap();
                handle.send(transport(TransportCmd::Play)).unwrap();
            }
            _ => {}
        }
        engine.process(&mut buf[..2 * [64, 17, 1021, 333][i % 4]]);
        freed += handle.collect_garbage();
        while let Some(e) = handle.poll_event() {
            match e {
                Event::LoopWrapped => wraps += 1,
                Event::ScoreAck(_) => acks += 1,
                Event::TransportStopped => {}
            }
        }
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

/// Every strip, insert and master parameter with ordinary and hostile values.
fn mixer_param_storm(handle: &mut EngineHandle, round: usize) {
    use project::ids::insert;
    let values = [0.0, 1.0, -1.0, 1e30, -1e30, f32::NAN, f32::INFINITY, -6.0];
    let v = |k: usize| values[(round + k) % values.len()];
    let strip_ids = [
        strip::FADER_DB,
        strip::TRIM_DB,
        strip::PAN,
        0x10,
        0x11,
        0x20,
        0x21,
    ];
    let mut ids = Vec::new();
    for p in strip_ids {
        ids.push(ParamId::track_strip(0, p));
        ids.push(ParamId::track_strip(1, p));
        ids.push(ParamId::return_strip(0, p));
    }
    for p in [0, 1, 5, 9, 13, 14, insert::BYPASS] {
        ids.push(ParamId::track_insert(0, 0, p));
        ids.push(ParamId::track_insert(0, 1, p));
        ids.push(ParamId::return_insert(0, 0, p));
        ids.push(ParamId::master_insert(0, p));
    }
    for p in [
        strip::FADER_DB,
        strip::LIMITER_CEILING_DB,
        strip::LIMITER_RELEASE_MS,
    ] {
        ids.push(ParamId::master(p));
    }
    for (k, id) in ids.into_iter().enumerate() {
        handle.send(Command::SetParam { id, value: v(k) }).unwrap();
    }
}

fn eq_insert(strip: StripRef, slot: u8) -> Command {
    let model = project::model::InsertModel::default();
    Command::InsertEffect(engine::build::insert_swap(44_100, strip, slot, &model))
}

fn filter_insert(strip: StripRef, slot: u8) -> Command {
    let model = project::model::InsertModel {
        kind: project::model::EffectKind::Filter,
        ..Default::default()
    };
    Command::InsertEffect(engine::build::insert_swap(44_100, strip, slot, &model))
}

fn fresh_strip(kind: StripKind, init: &StripInit) -> Box<engine::mixer::Strip> {
    engine::mixer::Strip::with_init(kind, 44_100.0, init, dsp::pan::PanLaw::Zero)
}

fn add_strip(target: StripRef, kind: StripKind) -> Command {
    let init = StripInit {
        sends: vec![(0, -6.0, false)],
        ..StripInit::default()
    };
    Command::AddStrip(Box::new(engine::mixer::StripSwap {
        target,
        strip: Some(fresh_strip(kind, &init)),
    }))
}

fn synth_swap(track: u8) -> Command {
    let inst = engine::synth::SynthInstrument::new(44_100.0, engine::synth::SynthPatch::default());
    Command::SetInstrument(Box::new(engine::mixer::InstrumentSwap {
        track,
        patch: Some(engine::synth::SynthPatch::default()),
        instrument: Some(engine::mixer::InstrumentBox(Box::new(inst))),
    }))
}

/// Rounds 0 to 5 of the structural commands: strips, instruments, inserts.
fn structural_commands_a(i: usize) -> Vec<Command> {
    use engine::mixer::StripRef::{Master, Return, Track};
    match i % 12 {
        0 => vec![
            add_strip(Track(0), StripKind::Track),
            add_strip(Return(0), StripKind::Return),
        ],
        1 => vec![
            synth_swap(0),
            synth_swap(1),
            Command::SetPatch(Box::new(PatchSwap {
                track: 9,
                patch: engine::synth::SynthPatch::sine(),
            })),
        ],
        2 => vec![
            eq_insert(Track(0), 0),
            filter_insert(Track(0), 1),
            eq_insert(Return(0), 0),
            eq_insert(Master, 0),
        ],
        3 => (0..9).map(|k| eq_insert(Track(1), k)).collect(), // the ninth is rejected
        4 => vec![
            Command::MoveInsert {
                strip: Track(1),
                from: 0,
                to: 7,
            },
            Command::MoveInsert {
                strip: Track(1),
                from: 9,
                to: 0,
            },
        ],
        5 => vec![
            Command::RemoveInsert {
                strip: Track(1),
                slot: 2,
            },
            Command::RemoveInsert {
                strip: Track(1),
                slot: 20,
            },
        ],
        _ => unreachable!("rounds 6 to 11 are in structural_commands_b"),
    }
}

/// Rounds 6 to 11: mutes, pan law, removals and replacements.
fn structural_commands_b(i: usize) -> Vec<Command> {
    use engine::mixer::StripRef::{Master, Return, Track};
    let flip = i.is_multiple_of(2);
    match i % 12 {
        6 => vec![
            Command::SetSolo {
                strip: Track(0),
                on: flip,
            },
            Command::SetMute {
                strip: Track(1),
                on: flip,
            },
            Command::SetSoloSafe {
                strip: Return(0),
                on: flip,
            },
        ],
        7 => vec![Command::SetPanLaw(
            [
                PanLaw::Zero,
                PanLaw::Minus3dB,
                PanLaw::Minus4_5dB,
                PanLaw::Minus6dB,
            ][(i / 12) % 4],
        )],
        8 => vec![
            Command::RemoveStrip(Track(1)),
            Command::RemoveStrip(Master),
            Command::RemoveStrip(Return(7)),
        ],
        9 => vec![
            add_strip(Track(1), StripKind::Track),
            synth_swap(1),
            Command::SetRouting(Box::default()),
        ],
        10 => vec![
            Command::SetPatch(Box::new(PatchSwap {
                track: 1,
                patch: engine::synth::SynthPatch::sine(),
            })),
            add_strip(Track(64), StripKind::Track),
            synth_swap(70),
        ],
        _ => vec![
            Command::RemoveStrip(Return(0)),
            add_strip(Return(0), StripKind::Return),
        ],
    }
}

/// One round of structural commands, built outside the audio scope.
fn structural_round(handle: &mut EngineHandle, i: usize) {
    let cmds = if i % 12 < 6 {
        structural_commands_a(i)
    } else {
        structural_commands_b(i)
    };
    for c in cmds {
        handle.send(c).unwrap();
    }
}

#[test]
fn strip_commands_never_allocate_or_free() {
    let (mut engine, mut handle) = Engine::bare(EngineConfig {
        sample_rate: 44_100,
    });
    for c in [
        add_strip(StripRef::Track(0), StripKind::Track),
        add_strip(StripRef::Track(1), StripKind::Track),
        add_strip(StripRef::Return(0), StripKind::Return),
        synth_swap(0),
        synth_swap(1),
    ] {
        handle.send(c).unwrap();
    }
    let mut buf = vec![0.0f32; 2 * 1021];
    let before = violations();
    for i in 0..600usize {
        if i.is_multiple_of(9) {
            for t in 0..2 {
                handle
                    .send(Command::NoteOn {
                        track: t,
                        pitch: 50 + 5 * t + (i % 7) as u8,
                        vel: 100,
                    })
                    .unwrap();
            }
        }
        structural_round(&mut handle, i);
        mixer_param_storm(&mut handle, i);
        engine.process(&mut buf[..2 * [64, 17, 1021, 333][i % 4]]);
        handle.collect_garbage();
    }
    assert_eq!(
        violations() - before,
        0,
        "a mixer command allocated or freed"
    );
    assert_eq!(handle.shared.leaked_garbage(), 0);
}

/// Routing rounds: key tables (both taps, key-only sources, an order that
/// changes), the default table, and keyed inserts being added.
fn routing_round(handle: &mut EngineHandle, i: usize) {
    use common::rig::{key_table, keyed_insert};
    use project::model::{Output, Tap};
    let mut table = match i % 4 {
        0 => key_table(0, Tap::PreFader, 1, &[0, 1]),
        1 => key_table(0, Tap::PostFader, 1, &[0, 1]),
        2 => key_table(1, Tap::PostFader, 0, &[1, 0]),
        _ => Box::default(),
    };
    if i % 8 < 4 {
        table.outputs[0] = Output::None;
    }
    handle.send(keyed_insert(StripRef::Track(1), 0)).unwrap();
    handle.send(keyed_insert(StripRef::Return(0), 0)).unwrap();
    handle.send(Command::SetRouting(table)).unwrap();
}

#[test]
fn mixer_commands_never_allocate_or_free() {
    let (mut engine, mut handle) = Engine::bare(EngineConfig {
        sample_rate: 44_100,
    });
    for c in [
        add_strip(StripRef::Track(0), StripKind::Track),
        add_strip(StripRef::Track(1), StripKind::Track),
        add_strip(StripRef::Return(0), StripKind::Return),
        synth_swap(0),
        synth_swap(1),
        eq_insert(StripRef::Track(0), 0),
        filter_insert(StripRef::Track(1), 0),
    ] {
        handle.send(c).unwrap();
    }
    let mut buf = vec![0.0f32; 2 * 1021];
    let before = violations();
    for i in 0..600usize {
        if i.is_multiple_of(5) {
            for t in 0..2 {
                handle
                    .send(Command::NoteOn {
                        track: t,
                        pitch: 48 + 7 * t + (i % 5) as u8,
                        vel: 110,
                    })
                    .unwrap();
            }
        }
        structural_round(&mut handle, i);
        routing_round(&mut handle, i);
        mixer_param_storm(&mut handle, i);
        engine.process(&mut buf[..2 * [64, 17, 1021, 333, 1][i % 5]]);
        handle.collect_garbage();
    }
    assert_eq!(
        violations() - before,
        0,
        "a mixer command allocated or freed"
    );
    assert_eq!(handle.shared.leaked_garbage(), 0);
}

/// Replaces every track strip and instrument, which retires four values per
/// slot (old strip, strip shell, old instrument, instrument shell).
fn replace_all_tracks(handle: &mut EngineHandle) {
    for t in 0..64u8 {
        handle
            .send(add_strip(StripRef::Track(t), StripKind::Track))
            .unwrap();
        handle.send(synth_swap(t)).unwrap();
    }
}

fn drain_commands(engine: &mut Engine, handle: &EngineHandle, buf: &mut [f32]) {
    while handle.queued() > 0 {
        engine.process(buf);
    }
}

#[test]
fn a_full_garbage_queue_with_new_variants_parks_then_leaks() {
    let (mut engine, mut handle) = Engine::bare(EngineConfig {
        sample_rate: 44_100,
    });
    let mut buf = vec![0.0f32; 2 * 64];
    replace_all_tracks(&mut handle);
    drain_commands(&mut engine, &handle, &mut buf);
    handle.collect_garbage();
    let before = violations();
    for _ in 0..6 {
        replace_all_tracks(&mut handle);
        drain_commands(&mut engine, &handle, &mut buf); // never collected
    }
    assert_eq!(violations() - before, 0, "allocated or freed in process");
    let leaked = handle.shared.leaked_garbage();
    assert!(leaked > 0, "six rounds of 256 values overflow the queue");
    assert_eq!(handle.collect_garbage(), GARBAGE_QUEUE_CAPACITY);
    engine.process(&mut buf); // retries the parked values
    assert_eq!(violations() - before, 0);
    assert!(handle.collect_garbage() <= GARBAGE_PENDING);
    assert_eq!(handle.shared.leaked_garbage(), leaked);
}

#[test]
fn meters_publish_without_allocating() {
    let (mut engine, mut handle) = Engine::bare(EngineConfig {
        sample_rate: 44_100,
    });
    for c in [
        add_strip(StripRef::Track(0), StripKind::Track),
        add_strip(StripRef::Track(5), StripKind::Track),
        add_strip(StripRef::Return(0), StripKind::Return),
        synth_swap(0),
        synth_swap(5),
        Command::NoteOn {
            track: 0,
            pitch: 60,
            vel: 100,
        },
    ] {
        handle.send(c).unwrap();
    }
    let mut buf = vec![0.0f32; 2 * 1021];
    let before = violations();
    for i in 0..200usize {
        if i == 100 {
            handle
                .send(Command::RemoveStrip(StripRef::Track(5)))
                .unwrap();
        }
        engine.process(&mut buf[..2 * [1, 17, 64, 1021][i % 4]]);
        let r = handle.shared.meters.track(0).take();
        assert!(r.peak_l.is_finite() && r.rms_l.is_finite());
        handle.shared.meters.return_(0).take();
        handle.shared.meters.master().take();
        handle.collect_garbage();
    }
    assert_eq!(violations() - before, 0, "publishing allocated or freed");
}
