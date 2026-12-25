//! The real effects on the audio thread never allocate or free (PLAN.md
//! 10, AGENTS.md): processing, parameter storms, key route changes, insert
//! swaps and the retirement of big delay and reverb buffers.
//!
//! `realtime.rs` holds the engine-wide cases; this file adds the effects.

mod common;

#[path = "common/alloc_guard.rs"]
mod alloc_guard;

use std::time::{Duration, Instant};

use alloc_guard::{AudioThreadGuard, violations};
use common::mixer_util::*;
use common::rig::*;
use engine::mixer::StripRef;
use engine::synth::{SynthInstrument, SynthPatch};
use engine::{Command, Engine, EngineConfig, EngineHandle};
use project::ids::{MAX_INSERTS, ParamId, insert};
use project::model::{EffectKind, Output, Tap};
use project::routing::{KeyRoute, MASTER_INDEX, RETURN_BASE, RoutingTable, TRACK_BASE};

#[global_allocator]
static GUARD: AudioThreadGuard = AudioThreadGuard;

const SIZES: [usize; 7] = [1, 17, 64, 1021, 4096, 3, 256];
const HOSTILE: [f32; 9] = [
    0.0,
    1.0,
    -1.0,
    1e30,
    -1e30,
    f32::NAN,
    f32::INFINITY,
    -6.0,
    0.5,
];

/// Every strip with its inserts, compressors first (the key table names
/// position 0). Every kind appears on a track, a return and the master.
fn layout() -> [(StripRef, &'static [EffectKind]); 4] {
    use EffectKind::{
        Cabinet, Chorus, Compressor, Delay, Drive, Eq, Filter, Phaser, Reverb, Tremolo,
    };
    [
        (
            StripRef::Track(0),
            &[Compressor, Eq, Filter, Delay, Reverb, Drive, Cabinet],
        ),
        (
            StripRef::Track(1),
            &[Compressor, Drive, Delay, Chorus, Phaser, Tremolo],
        ),
        (
            StripRef::Return(0),
            &[Compressor, Reverb, Delay, Cabinet, Chorus, Phaser, Tremolo],
        ),
        (
            StripRef::Master,
            &[
                Compressor, Drive, Eq, Reverb, Cabinet, Chorus, Phaser, Tremolo,
            ],
        ),
    ]
}

fn param_id(strip: StripRef, insert_pos: u8, param: u16) -> ParamId {
    match strip {
        StripRef::Track(s) => ParamId::track_insert(s, insert_pos, param),
        StripRef::Return(s) => ParamId::return_insert(s, insert_pos, param),
        StripRef::Master => ParamId::master_insert(insert_pos, param),
        StripRef::Sub { track, sub } => {
            ParamId::track_insert(track, insert_pos, param).for_sub(sub)
        }
    }
}

/// Compressors on track 0, the return and the master keyed by track 1.
fn key_table() -> Box<RoutingTable> {
    let mut t = Box::<RoutingTable>::default();
    for (index, tap) in [
        (TRACK_BASE, Tap::PreFader),
        (RETURN_BASE, Tap::PostFader),
        (MASTER_INDEX, Tap::PreFader),
    ] {
        t.keys[index * MAX_INSERTS] = Some(KeyRoute { src: 1, tap });
    }
    t.tapped_pre |= 1 << 1;
    t.tapped_post |= 1 << 1;
    t.order[..2].copy_from_slice(&[1, 0]);
    t.order_len = 2;
    t
}

/// Two synth tracks sending to a return, with every kind inserted.
fn all_effects_rig() -> (Engine, EngineHandle) {
    let (e, mut h) = bare();
    let send = with_send(SendSpec {
        slot: 0,
        level_db: -6.0,
        pre: false,
    });
    let mut cmds = vec![strip_cmd(StripRef::Return(0), &neutral())];
    for t in 0..2u8 {
        cmds.push(strip_cmd(StripRef::Track(t), &send));
        let synth = SynthInstrument::new(SRF, SynthPatch::default());
        cmds.push(instrument_cmd(t, synth));
        cmds.push(Command::NoteOn {
            track: t,
            pitch: 45 + 7 * t,
            vel: 110,
        });
    }
    for (strip, kinds) in layout() {
        for (pos, &kind) in (0u8..).zip(kinds) {
            cmds.push(real_insert(strip, pos, kind, &[]));
        }
    }
    cmds.push(Command::SetRouting(key_table()));
    send_batch(&mut h, cmds);
    (e, h)
}

fn param_storm(h: &mut EngineHandle, round: usize) {
    let mut k = round;
    for (strip, kinds) in layout() {
        for (pos, _) in (0u8..).zip(kinds) {
            for p in (0..16u16).chain([insert::BYPASS]) {
                k += 1;
                let value = HOSTILE[k % HOSTILE.len()];
                let id = param_id(strip, pos, p);
                h.send(Command::SetParam { id, value }).unwrap();
            }
        }
    }
}

fn run_rounds(rounds: usize, storm: bool) {
    let (mut e, mut h) = all_effects_rig();
    let mut buf = vec![0.0f32; 2 * 4096];
    let before = violations();
    for i in 0..rounds {
        if storm {
            param_storm(&mut h, i);
        }
        e.process(&mut buf[..2 * SIZES[i % SIZES.len()]]);
        h.collect_garbage();
    }
    assert_eq!(violations() - before, 0, "an effect allocated or freed");
    assert_eq!(h.shared.leaked_garbage(), 0);
    assert_eq!(h.shared.dropped_commands(), 0);
}

#[test]
fn process_never_allocates_with_all_effects() {
    run_rounds(400, false);
}

#[test]
fn param_storm_all_effects() {
    run_rounds(400, true);
}

fn send_and_process(e: &mut Engine, h: &mut EngineHandle, cmds: Vec<Command>) -> usize {
    send(h, cmds);
    let mut buf = vec![0.0f32; 2 * 64];
    e.process(&mut buf);
    h.collect_garbage()
}

#[test]
fn ninth_insert_rejected_and_retired_for_new_kinds() {
    let (mut e, mut h) = bare();
    send_batch(&mut h, vec![strip_cmd(StripRef::Track(1), &neutral())]);
    send_and_process(&mut e, &mut h, vec![]);
    let kinds = [
        EffectKind::Delay,
        EffectKind::Reverb,
        EffectKind::Compressor,
    ];
    for i in 0..8u8 {
        let kind = kinds[usize::from(i) % kinds.len()];
        send(&mut h, vec![real_insert(StripRef::Track(1), i, kind, &[])]);
    }
    send_and_process(&mut e, &mut h, vec![]);
    let before = violations();
    let rejected = [
        EffectKind::Delay,
        EffectKind::Reverb,
        EffectKind::Drive,
        EffectKind::Cabinet,
        EffectKind::Chorus,
        EffectKind::Phaser,
        EffectKind::Tremolo,
    ];
    for kind in rejected {
        let freed = send_and_process(
            &mut e,
            &mut h,
            vec![real_insert(StripRef::Track(1), 0, kind, &[])],
        );
        assert_eq!(freed, 1, "{kind:?}: rejected whole, its shell retired");
    }
    assert_eq!(violations() - before, 0);
    let strip = e.mixer_state().tracks[1].clone().unwrap();
    assert_eq!(strip.inserts.len(), 8);
}

/// Alternating key tables (route changes reset the keyed compressors),
/// including tables that name a missing source.
#[test]
fn setrouting_swap_and_retire_allocate_nothing_with_keyed_real_compressor() {
    let (mut e, mut h) = all_effects_rig();
    let mut buf = vec![0.0f32; 2 * 4096];
    let before = violations();
    for i in 0..300usize {
        let mut table = match i % 3 {
            0 => key_table(),
            1 => Box::<RoutingTable>::default(),
            _ => common::rig::key_table(5, Tap::PostFader, 0, &[5, 0, 1]),
        };
        table.outputs[1] = if i % 2 == 0 {
            Output::None
        } else {
            Output::Master
        };
        h.send(Command::SetRouting(table)).unwrap();
        e.process(&mut buf[..2 * SIZES[i % SIZES.len()]]);
        h.collect_garbage();
    }
    assert_eq!(
        violations() - before,
        0,
        "a route change allocated or freed"
    );
    assert_eq!(h.shared.leaked_garbage(), 0);
}

/// Removing and re-inserting the keyed compressor shifts a reverb and a
/// delay through the keyed position while the key entry changes under them.
#[test]
fn keyed_compressor_swap_with_route_change_allocates_nothing() {
    let (mut e, mut h) = all_effects_rig();
    let mut buf = vec![0.0f32; 2 * 4096];
    let before = violations();
    for i in 0..100usize {
        let remove = Command::RemoveInsert {
            strip: StripRef::Track(0),
            slot: 0,
        };
        let restore = real_insert(StripRef::Track(0), 0, EffectKind::Compressor, &[]);
        for (insert, table) in [(remove, Box::default()), (restore, key_table())] {
            h.send(insert).unwrap();
            h.send(Command::SetRouting(table)).unwrap();
            e.process(&mut buf[..2 * SIZES[i % SIZES.len()]]);
            h.collect_garbage();
        }
    }
    assert_eq!(violations() - before, 0, "the swap allocated or freed");
    assert_eq!(h.shared.leaked_garbage(), 0);
    assert_eq!(h.shared.dropped_commands(), 0);
}

#[test]
fn effect_swap_retires_reverb_and_delay_buffers_through_garbage() {
    let (mut e, mut h) = bare();
    send_batch(
        &mut h,
        vec![strip_cmd(StripRef::Track(0), &neutral()), dc_cmd(0, 0.2)],
    );
    send_and_process(&mut e, &mut h, vec![]);
    let before = violations();
    let mut freed = 0;
    for round in 0..40 {
        let kind = [EffectKind::Reverb, EffectKind::Delay][round % 2];
        freed += send_and_process(
            &mut e,
            &mut h,
            vec![real_insert(StripRef::Track(0), 0, kind, &[])],
        );
        freed += send_and_process(
            &mut e,
            &mut h,
            vec![Command::RemoveInsert {
                strip: StripRef::Track(0),
                slot: 0,
            }],
        );
    }
    assert_eq!(violations() - before, 0, "a swap allocated or freed");
    assert_eq!(freed, 80, "every shell and every effect is collected");
    assert_eq!(h.shared.leaked_garbage(), 0);
}

/// Bypasses a 4 s delay at 192 kHz until it parks (its reset runs) and
/// returns the slowest block of the cycle.
fn park_cycle(e: &mut Engine, h: &mut EngineHandle, param: ParamId) -> Duration {
    let mut buf = vec![0.0f32; 2 * 64];
    let mut slowest = Duration::ZERO;
    for bypass in [1.0, 0.0] {
        h.send(Command::SetParam {
            id: param,
            value: bypass,
        })
        .unwrap();
        for _ in 0..40 {
            let t0 = Instant::now();
            e.process(&mut buf);
            slowest = slowest.max(t0.elapsed());
        }
    }
    slowest
}

#[test]
fn park_and_guard_reset_is_cheap_for_delay() {
    let (mut e, mut h) = Engine::bare(EngineConfig {
        sample_rate: 192_000,
    });
    let delay = engine::build::insert_swap(
        192_000,
        StripRef::Track(0),
        0,
        &project::model::InsertModel {
            kind: EffectKind::Delay,
            params: [("time_ms".to_owned(), 4000.0), ("feedback".to_owned(), 0.9)].into(),
            ..Default::default()
        },
    );
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(0), &neutral()),
            dc_cmd(0, 0.3),
            Command::InsertEffect(delay),
        ],
    );
    let bypass = ParamId::track_insert(0, 0, insert::BYPASS);
    park_cycle(&mut e, &mut h, bypass); // warm up
    let cheapest = (0..30)
        .map(|_| park_cycle(&mut e, &mut h, bypass))
        .min()
        .unwrap();
    // Clearing the 4 s stereo line (6 MB) would cost this much.
    let line = vec![1.0f32; 2 * 4 * 192_000];
    let t0 = Instant::now();
    let cleared = std::hint::black_box(line.iter().map(|x| x * 0.0).collect::<Vec<f32>>());
    let scan = t0.elapsed();
    assert_eq!(cleared.len(), line.len());
    assert!(
        cheapest * 4 < scan,
        "slowest block {cheapest:?} vs scanning the line {scan:?}"
    );
}

/// A parameter of a kind of insert and the value to send it.
struct Turn {
    kind: EffectKind,
    param: u16,
    value: f32,
}

/// Sends the value to the parameter of every insert of its kind in [`layout`].
fn turn(h: &mut EngineHandle, turn: Turn) {
    let Turn { kind, param, value } = turn;
    for (strip, kinds) in layout() {
        let found = (0u8..).zip(kinds).filter(|(_, k)| **k == kind);
        for (pos, _) in found {
            let id = param_id(strip, pos, param);
            h.send(Command::SetParam { id, value }).unwrap();
        }
    }
}

/// Every Drive goes through all six modes and every Cabinet through all four
/// types and amps, a block or a few apart, so changes meet running
/// crossfades: nothing a change needs is allocated or freed.
#[test]
fn drive_mode_and_cabinet_changes_never_allocate() {
    let (mut e, mut h) = all_effects_rig();
    let mut buf = vec![0.0f32; 2 * 4096];
    let before = violations();
    for i in 0..400 {
        let turns = [
            (EffectKind::Drive, 0, (i * 5) % 6),
            (EffectKind::Cabinet, 0, (i * 3) % 4),
            (EffectKind::Cabinet, 5, (i / 3) % 4),
        ];
        for (kind, param, value) in turns {
            let value = value as f32;
            turn(&mut h, Turn { kind, param, value });
        }
        e.process(&mut buf[..2 * SIZES[i % SIZES.len()]]);
        h.collect_garbage();
    }
    assert_eq!(violations() - before, 0, "a change allocated or freed");
    assert_eq!(h.shared.dropped_commands(), 0);
}
