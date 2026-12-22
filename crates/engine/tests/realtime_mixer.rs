//! Mixer and strip commands, garbage-queue overflow with the new variants and
//! meter publishing never allocate or free on the audio thread (PLAN.md 10,
//! AGENTS.md).
//!
//! See `realtime.rs` for the engine-wide cases and `realtime_scores.rs` for scores.

mod common;

use engine::mixer::{StripInit, StripKind, StripRef};
use engine::{
    Command, Engine, EngineConfig, EngineHandle, GARBAGE_PENDING, GARBAGE_QUEUE_CAPACITY, PatchSwap,
};
use project::ids::{ParamId, strip};
use project::model::PanLaw;

#[path = "common/alloc_guard.rs"]
mod alloc_guard;

use alloc_guard::{AudioThreadGuard, violations};

#[global_allocator]
static GUARD: AudioThreadGuard = AudioThreadGuard;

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

/// What differs between the two storm tests.
struct Storm {
    inserts: bool,
    routing: bool,
    note_every: usize,
    pitch_base: u8,
    pitch_step: u8,
    pitch_mod: usize,
    vel: u8,
    sizes: &'static [usize],
}

const PLAIN: Storm = Storm {
    inserts: false,
    routing: false,
    note_every: 9,
    pitch_base: 50,
    pitch_step: 5,
    pitch_mod: 7,
    vel: 100,
    sizes: &[64, 17, 1021, 333],
};

fn run_storm(storm: &Storm) {
    let (mut engine, mut handle) = Engine::bare(EngineConfig {
        sample_rate: 44_100,
    });
    let mut setup = vec![
        add_strip(StripRef::Track(0), StripKind::Track),
        add_strip(StripRef::Track(1), StripKind::Track),
        add_strip(StripRef::Return(0), StripKind::Return),
        synth_swap(0),
        synth_swap(1),
    ];
    if storm.inserts {
        setup.push(eq_insert(StripRef::Track(0), 0));
        setup.push(filter_insert(StripRef::Track(1), 0));
    }
    for c in setup {
        handle.send(c).unwrap();
    }
    let mut buf = vec![0.0f32; 2 * 1021];
    let before = violations();
    for i in 0..600usize {
        if i.is_multiple_of(storm.note_every) {
            for t in 0..2 {
                handle
                    .send(Command::NoteOn {
                        track: t,
                        pitch: storm.pitch_base
                            + storm.pitch_step * t
                            + (i % storm.pitch_mod) as u8,
                        vel: storm.vel,
                    })
                    .unwrap();
            }
        }
        structural_round(&mut handle, i);
        if storm.routing {
            routing_round(&mut handle, i);
        }
        mixer_param_storm(&mut handle, i);
        engine.process(&mut buf[..2 * storm.sizes[i % storm.sizes.len()]]);
        handle.collect_garbage();
    }
    assert_eq!(
        violations() - before,
        0,
        "a mixer command allocated or freed"
    );
    assert_eq!(handle.shared.leaked_garbage(), 0);
}

#[test]
fn strip_commands_never_allocate_or_free() {
    run_storm(&PLAIN);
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
    run_storm(&Storm {
        inserts: true,
        routing: true,
        note_every: 5,
        pitch_base: 48,
        pitch_step: 7,
        pitch_mod: 5,
        vel: 110,
        sizes: &[64, 17, 1021, 333, 1],
    });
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
