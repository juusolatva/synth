//! Insert effects: bypass, rejection and the command table (PLAN.md 5.2).

mod common;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use common::mixer_util::*;
use common::rig::*;
use engine::mixer::{StripInit, StripRef};
use engine::synth::SynthPatch;
use engine::{Command, EngineHandle};
use project::ids::{ParamId, insert, strip};
use project::model::{EffectKind, InsertModel};

#[test]
fn flat_eq_insert_nulls_through_the_whole_mixer() {
    let run = |with_eq: bool| {
        let (mut e, mut h) = bare();
        send_batch(&mut h, synth_track(SynthPatch::default(), &neutral()));
        if with_eq {
            let eq = InsertModel::default();
            h.send(Command::InsertEffect(engine::build::insert_swap(
                SR,
                StripRef::Track(0),
                0,
                &eq,
            )))
            .unwrap();
        }
        send(&mut h, vec![note_on(57), note_on(64)]);
        render_blocks(&mut e, 300)
    };
    let (plain, with_eq) = (run(false), run(true));
    assert!(plain.iter().any(|&x| x.abs() > 0.05), "the synth sounds");
    assert_eq!(plain, with_eq, "a flat EQ is bit-identical");
}

fn sine_with_dc_insert(bypass: bool, calls: &Arc<AtomicUsize>) -> (engine::Engine, EngineHandle) {
    let (e, mut h) = bare();
    let init = StripInit {
        trim_db: -12.0,
        ..neutral()
    };
    send_batch(&mut h, synth_track(SynthPatch::sine(), &init));
    let mut cmd = dc_insert(StripRef::Track(0), 0, 0.1, calls);
    if let Command::InsertEffect(swap) = &mut cmd {
        swap.bypass = bypass;
    }
    send(&mut h, vec![cmd, note_on(81)]);
    (e, h)
}

fn bypass_toggle(on: bool) -> Command {
    Command::SetParam {
        id: ParamId::track_insert(0, 0, insert::BYPASS),
        value: f32::from(u8::from(on)),
    }
}

#[test]
fn bypass_crossfade_is_click_free() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut e, mut h) = sine_with_dc_insert(false, &calls);
    let mut all = left(&render_blocks(&mut e, 200));
    let skip = all.len();
    for i in 0..12 {
        send(&mut h, vec![bypass_toggle(i % 2 == 0)]);
        all.extend(left(&render_blocks(&mut e, 28))); // about 37 ms
    }
    let slope = std::f32::consts::TAU * 880.0 / SRF * 0.0625;
    // The DC offset of the effect fades in over 5 ms (0.1 / 240 per sample).
    let bound = slope * 1.05 + 0.1 / (0.005 * SRF) * 1.05;
    let step = max_step(&all[skip..]);
    assert!(step < bound, "max step {step} vs {bound}");
}

#[test]
fn a_bypassed_insert_is_skipped_and_the_output_is_dry() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut e_fx, mut h_fx) = sine_with_dc_insert(false, &calls);
    let (mut e_dry, _h_dry) = {
        let (e, mut h) = bare();
        let init = StripInit {
            trim_db: -12.0,
            ..neutral()
        };
        send_batch(&mut h, synth_track(SynthPatch::sine(), &init));
        send(&mut h, vec![note_on(81)]);
        (e, h)
    };
    render_blocks(&mut e_fx, 100);
    render_blocks(&mut e_dry, 100);
    send(&mut h_fx, vec![bypass_toggle(true)]);
    render_blocks(&mut e_fx, 10);
    render_blocks(&mut e_dry, 10);
    let before = calls.load(Ordering::Relaxed);
    let (a, b) = (render_blocks(&mut e_fx, 50), render_blocks(&mut e_dry, 50));
    assert_eq!(calls.load(Ordering::Relaxed), before, "no process calls");
    assert_eq!(a, b, "bit-exact dry signal");
    send(&mut h_fx, vec![bypass_toggle(false)]);
    render_blocks(&mut e_fx, 10);
    assert!(calls.load(Ordering::Relaxed) > before, "active again");
}

fn send_and_collect(e: &mut engine::Engine, h: &mut EngineHandle, cmds: Vec<Command>) -> usize {
    send(h, cmds);
    render_blocks(e, 1);
    h.collect_garbage()
}

fn effect_cmd(strip: StripRef, slot: u8, calls: &Arc<AtomicUsize>) -> Command {
    dc_insert(strip, slot, 0.0, calls)
}

/// A command batch, the number of shells it must retire.
type Row = (&'static str, Vec<Command>, usize);

fn patch_cmd(track: u8) -> Command {
    Command::SetPatch(Box::new(engine::PatchSwap {
        track,
        patch: SynthPatch::sine(),
    }))
}

/// Rows for strips, instruments and patches.
fn strip_and_instrument_rows(calls: &Arc<AtomicUsize>) -> Vec<Row> {
    vec![
        (
            "AddStrip out of range",
            vec![strip_cmd(StripRef::Track(64), &neutral())],
            1,
        ),
        (
            "AddStrip out of range (return)",
            vec![strip_cmd(StripRef::Return(8), &neutral())],
            1,
        ),
        (
            "AddStrip replacing",
            vec![strip_cmd(StripRef::Track(1), &neutral())],
            2,
        ),
        (
            "RemoveStrip master",
            vec![Command::RemoveStrip(StripRef::Master)],
            0,
        ),
        (
            "RemoveStrip missing",
            vec![Command::RemoveStrip(StripRef::Track(9))],
            0,
        ),
        ("SetInstrument out of range", vec![dc_cmd(64, 0.1)], 1),
        ("SetInstrument replacing", vec![dc_cmd(0, 0.2)], 2),
        ("SetPatch without instrument", vec![patch_cmd(7)], 1),
        ("SetPatch out of range", vec![patch_cmd(200)], 1),
        (
            "InsertEffect on a missing strip",
            vec![effect_cmd(StripRef::Track(9), 0, calls)],
            1,
        ),
    ]
}

/// Rows for parameters, solo and insert moves that must change nothing.
fn param_and_insert_rows() -> Vec<Row> {
    let unknown_kind = Command::SetParam {
        id: ParamId(7 << 28),
        value: 1.0,
    };
    vec![
        ("SetParam unknown kind", vec![unknown_kind], 0),
        (
            "SetParam missing strip",
            vec![track_param(ParamId::track_strip(9, strip::FADER_DB), -3.0)],
            0,
        ),
        (
            "SetParam out-of-range param",
            vec![
                track_param(ParamId::track_strip(0, 0x18), 1.0),
                track_param(ParamId::track_strip(0, 0x3FFF), 1.0),
            ],
            0,
        ),
        (
            "SetSolo on the master",
            vec![Command::SetSolo {
                strip: StripRef::Master,
                on: true,
            }],
            0,
        ),
        (
            "RemoveInsert missing",
            vec![Command::RemoveInsert {
                strip: StripRef::Track(1),
                slot: 0,
            }],
            0,
        ),
        (
            "MoveInsert missing",
            vec![Command::MoveInsert {
                strip: StripRef::Track(1),
                from: 0,
                to: 1,
            }],
            0,
        ),
    ]
}

#[test]
fn command_handling_table() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut e, mut h) = bare();
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(0), &neutral()),
            dc_cmd(0, 0.1),
            strip_cmd(StripRef::Track(1), &neutral()),
            strip_cmd(StripRef::Return(0), &neutral()),
        ],
    );
    render_blocks(&mut e, 1);
    h.collect_garbage(); // the emptied shells of the setup
    let mut rows = strip_and_instrument_rows(&calls);
    rows.extend(param_and_insert_rows());
    let before = e.mixer_state();
    for (name, cmds, garbage) in rows {
        let freed = send_and_collect(&mut e, &mut h, cmds);
        assert_eq!(freed, garbage, "{name}");
        assert_eq!(e.mixer_state(), before, "{name}");
    }
    assert_eq!(h.shared.leaked_garbage(), 0);
}

#[test]
fn the_ninth_insert_is_rejected_and_retired_and_ranges_are_checked() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut e, mut h) = bare();
    send_batch(&mut h, vec![strip_cmd(StripRef::Track(1), &neutral())]);
    render_blocks(&mut e, 1);
    h.collect_garbage();
    for i in 0..8 {
        let freed = send_and_collect(
            &mut e,
            &mut h,
            vec![effect_cmd(StripRef::Track(1), i, &calls)],
        );
        assert_eq!(freed, 1, "insert {i} is accepted; its shell is retired");
    }
    let freed = send_and_collect(
        &mut e,
        &mut h,
        vec![effect_cmd(StripRef::Track(1), 0, &calls)],
    );
    assert_eq!(
        freed, 1,
        "the ninth is rejected whole and its shell retired"
    );
    let inserts = |e: &engine::Engine| e.mixer_state().tracks[1].as_ref().unwrap().inserts.len();
    assert_eq!(inserts(&e), 8);
    let moved = Command::MoveInsert {
        strip: StripRef::Track(1),
        from: 0,
        to: 8,
    };
    assert_eq!(send_and_collect(&mut e, &mut h, vec![moved]), 0);
    let gone = Command::RemoveInsert {
        strip: StripRef::Track(1),
        slot: 8,
    };
    assert_eq!(send_and_collect(&mut e, &mut h, vec![gone]), 0);
    let removed = Command::RemoveInsert {
        strip: StripRef::Track(1),
        slot: 3,
    };
    assert_eq!(send_and_collect(&mut e, &mut h, vec![removed]), 1);
    assert_eq!(inserts(&e), 7);
}

/// A hard clip on track 0 that raises its input by `drive_db` and its output
/// by `output_db`.
fn clip_at(slot: u8, drive_db: f32, output_db: f32) -> Command {
    let params = [
        ("mode", 1.0),
        ("drive_db", drive_db),
        ("output_db", output_db),
    ];
    let model = InsertModel {
        kind: EffectKind::Drive,
        params: params.map(|(k, v)| (k.to_owned(), v)).into(),
        ..InsertModel::default()
    };
    Command::InsertEffect(engine::build::insert_swap(
        SR,
        StripRef::Track(0),
        slot,
        &model,
    ))
}

/// The two clips do not commute, so moving one changes the level, and so does
/// removing one.
#[test]
fn moving_and_removing_an_insert_under_a_signal_do_not_step() {
    let strip = StripRef::Track(0);
    let (mut e, mut h) = bare();
    send_batch(&mut h, vec![strip_cmd(strip, &neutral()), dc_cmd(0, 0.3)]);
    send(&mut h, vec![clip_at(0, 0.0, -12.0), clip_at(1, 20.0, 0.0)]);
    let mut level = *render_blocks(&mut e, 40).last().unwrap();
    let changes = [
        Command::MoveInsert {
            strip,
            from: 0,
            to: 1,
        },
        Command::RemoveInsert { strip, slot: 0 },
    ];
    for (change, what) in changes.into_iter().zip(["move", "remove"]) {
        send(&mut h, vec![change]);
        let mut largest = 0.0f32;
        let start = level;
        // The right channel of every frame.
        for &x in render_blocks(&mut e, 40).iter().skip(1).step_by(2) {
            largest = largest.max((x - level).abs());
            level = x;
        }
        assert!((level - start).abs() > 0.1, "{what}: {start} to {level}");
        assert!(largest < 0.01, "{what}: a step of {largest}");
    }
}

#[test]
fn removing_a_track_strip_takes_its_instrument_and_silences_its_meter() {
    let (mut e, mut h) = bare();
    send_batch(
        &mut h,
        vec![strip_cmd(StripRef::Track(3), &neutral()), dc_cmd(3, 0.3)],
    );
    render_blocks(&mut e, 4);
    h.collect_garbage();
    assert!(h.shared.meters.track(3).take().rms_l > 0.29);
    let freed = send_and_collect(
        &mut e,
        &mut h,
        vec![Command::RemoveStrip(StripRef::Track(3))],
    );
    assert_eq!(freed, 2, "the strip and its instrument");
    let (tracks, instruments) = (e.mixer_state().tracks, e.mixer_state().instruments);
    assert_eq!(
        (tracks[3].is_none(), instruments[3].is_none()),
        (true, true)
    );
    assert_eq!(h.shared.meters.track(3).take().rms_l, 0.0);
}

#[test]
fn batch_applies_in_one_block() {
    let (mut e, mut h) = bare();
    let mut cmds: Vec<Command> = (0..600)
        .map(|_| Command::SetParam {
            id: ParamId(7 << 28),
            value: 1.0,
        })
        .collect();
    cmds.extend([
        strip_cmd(StripRef::Track(0), &neutral()),
        dc_cmd(0, 0.5),
        routing_with_key_only(&[]),
    ]);
    send_batch(&mut h, cmds);
    // The limiter's lookahead delays the DC; the meter of the strip shows
    // the very first block already.
    render_blocks(&mut e, 1);
    assert!((h.shared.meters.track(0).take().peak_l - 0.5).abs() < 1e-6);
}
