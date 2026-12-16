//! The mixer through the real engine: solo and mute, gain chain, sends,
//! master chain, bypass and the command table (PLAN.md 5.1-5.3).

mod common;

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use common::rig::*;
use engine::mixer::{StripInit, StripRef, audible};
use engine::synth::{SynthInstrument, SynthPatch};
use engine::{Command, EngineHandle, NoteEvent, TransportCmd};
use project::ids::{ParamId, insert, strip};
use project::model::{InsertModel, PanLaw};

fn track_param(slot: u8, param: u16, value: f32) -> Command {
    Command::SetParam {
        id: ParamId::track_strip(slot, param),
        value,
    }
}

fn mute(slot: u8, on: bool) -> Command {
    Command::SetMute {
        strip: StripRef::Track(slot),
        on,
    }
}

fn solo(slot: u8, on: bool) -> Command {
    Command::SetSolo {
        strip: StripRef::Track(slot),
        on,
    }
}

fn with_send(slot: u8, level_db: f32, pre: bool) -> StripInit {
    StripInit {
        sends: vec![(slot, level_db, pre)],
        ..neutral()
    }
}

/// T1 = 0.1 and T2 = 0.05 (both with a post-fader send to return 0), and a
/// key-only K = 0.2. The return is solo-safe by default.
fn matrix() -> (engine::Engine, EngineHandle) {
    let (e, mut h) = bare();
    let safe = StripInit {
        solo_safe: true,
        ..neutral()
    };
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Return(0), &safe),
            strip_cmd(StripRef::Track(0), &with_send(0, 0.0, false)),
            dc_cmd(0, 0.1),
            strip_cmd(StripRef::Track(1), &with_send(0, 0.0, false)),
            dc_cmd(1, 0.05),
            strip_cmd(StripRef::Track(2), &neutral()),
            dc_cmd(2, 0.2),
            routing_with_key_only(&[2]),
        ],
    );
    (e, h)
}

fn matrix_peak(cmds: Vec<Command>) -> (f32, f32) {
    let (mut e, mut h) = matrix();
    send(&mut h, cmds);
    let master = measure(&mut e, &h).peak_l;
    (master, h.shared.meters.track(2).take().peak_l)
}

#[test]
fn solo_mute_matrix() {
    let off = |slot| Command::SetSoloSafe {
        strip: StripRef::Return(slot),
        on: false,
    };
    let cases: Vec<(&str, Vec<Command>, f32)> = vec![
        ("a: nothing", vec![], 0.30),
        ("b: T1 muted", vec![mute(0, true)], 0.10),
        ("c: T1 soloed, R safe", vec![solo(0, true)], 0.20),
        (
            "d: T1 soloed, R not safe",
            vec![solo(0, true), off(0)],
            0.10,
        ),
        (
            "e: T1 and T2 soloed",
            vec![solo(0, true), solo(1, true)],
            0.30,
        ),
        (
            "g: T1 muted and soloed",
            vec![mute(0, true), solo(0, true)],
            0.0,
        ),
        (
            "h: solo flag on R only",
            vec![Command::SetSolo {
                strip: StripRef::Return(0),
                on: true,
            }],
            0.30,
        ),
    ];
    for (name, cmds, expected) in cases {
        let (peak, _) = matrix_peak(cmds);
        assert!((peak - expected).abs() < 1e-4, "{name}: {peak}");
        if expected == 0.0 {
            assert!(peak <= 1e-9, "{name}: silent, got {peak}");
        }
    }
}

#[test]
fn soloing_a_key_only_track_changes_nothing_audible() {
    let (master, key_meter) = matrix_peak(vec![solo(2, true)]);
    assert!((master - 0.30).abs() < 1e-4, "master {master}");
    assert!((key_meter - 0.2).abs() < 1e-4, "key-only meter {key_meter}");
}

/// Hand-written expectation, structured differently from `audible`.
fn expected_audible(any_solo: bool, mute: bool, solo: bool, safe: bool) -> bool {
    if mute {
        false
    } else if !any_solo {
        true
    } else {
        solo || safe
    }
}

#[test]
fn audible_matches_rendered_output_for_a_track() {
    for bits in 0..16u8 {
        let (any, m, s, safe) = (bits & 8 != 0, bits & 4 != 0, bits & 2 != 0, bits & 1 != 0);
        if s && !any {
            continue; // a soloed probe makes `any_solo` true by itself
        }
        let (mut e, mut h) = bare();
        let probe = StripInit {
            mute: m,
            solo: s,
            solo_safe: safe,
            ..neutral()
        };
        let helper = StripInit {
            solo: any,
            ..neutral()
        };
        send_batch(
            &mut h,
            vec![
                strip_cmd(StripRef::Track(0), &probe),
                dc_cmd(0, 0.1),
                strip_cmd(StripRef::Track(1), &helper),
                dc_cmd(1, 0.0),
            ],
        );
        let peak = measure(&mut e, &h).peak_l;
        let want = if expected_audible(any, m, s, safe) {
            0.1
        } else {
            0.0
        };
        assert!((peak - want).abs() < 1e-4, "{bits:04b}: {peak} vs {want}");
        assert_eq!(audible(any, m, s, safe), expected_audible(any, m, s, safe));
    }
}

#[test]
fn audible_matches_rendered_output_for_a_return() {
    for bits in 0..16u8 {
        let (any, m, s, safe) = (bits & 8 != 0, bits & 4 != 0, bits & 2 != 0, bits & 1 != 0);
        let (mut e, mut h) = bare();
        let ret = StripInit {
            mute: m,
            solo: s,
            solo_safe: safe,
            ..neutral()
        };
        let source = StripInit {
            solo_safe: true,
            ..with_send(0, 0.0, false)
        };
        let helper = StripInit {
            solo: any,
            ..neutral()
        };
        send_batch(
            &mut h,
            vec![
                strip_cmd(StripRef::Return(0), &ret),
                strip_cmd(StripRef::Track(0), &source),
                dc_cmd(0, 0.1),
                strip_cmd(StripRef::Track(1), &helper),
                dc_cmd(1, 0.0),
            ],
        );
        let peak = measure(&mut e, &h).peak_l;
        let via_return = if expected_audible(any, m, s, safe) {
            0.1
        } else {
            0.0
        };
        assert!(
            (peak - (0.1 + via_return)).abs() < 1e-4,
            "{bits:04b}: {peak}"
        );
    }
}

#[test]
fn mute_ramp_is_5ms_and_click_free() {
    let (mut e, mut h) = bare();
    send_batch(
        &mut h,
        vec![strip_cmd(StripRef::Track(0), &neutral()), dc_cmd(0, 0.5)],
    );
    render_blocks(&mut e, 40); // the start of the DC is not under test
    send(&mut h, vec![mute(0, true)]);
    let out = left(&render_blocks(&mut e, 40));
    let step = 0.5 / (0.005 * SRF);
    assert!(max_step(&out) <= step * 1.05, "max step {}", max_step(&out));
    let fading = out.iter().filter(|&&x| x > 1e-6 && x < 0.5 - 1e-6).count();
    assert!(
        (238..=243).contains(&fading),
        "{fading} samples in the fade"
    );
    assert_eq!(*out.last().unwrap(), 0.0, "settled mute is bit-silent");
}

fn synth_track(patch: SynthPatch, init: &StripInit) -> Vec<Command> {
    vec![
        strip_cmd(StripRef::Track(0), init),
        instrument_cmd(0, SynthInstrument::new(SRF, patch)),
    ]
}

fn note_on(pitch: u8) -> Command {
    Command::NoteOn {
        track: 0,
        pitch,
        vel: 127,
    }
}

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

fn dc_master(level: f32, init: &StripInit, cmds: Vec<Command>) -> (engine::Engine, EngineHandle) {
    let (e, mut h) = bare();
    send_batch(
        &mut h,
        vec![strip_cmd(StripRef::Track(0), init), dc_cmd(0, level)],
    );
    send(&mut h, cmds);
    (e, h)
}

fn settled_peaks(e: &mut engine::Engine, h: &EngineHandle) -> (f32, f32) {
    render_blocks(e, 300);
    h.shared.meters.master().take();
    render_blocks(e, 4);
    let r = h.shared.meters.master().take();
    (r.peak_l, r.peak_r)
}

fn close(got: (f32, f32), want: (f32, f32)) {
    assert!(
        (got.0 - want.0).abs() < 2e-4 && (got.1 - want.1).abs() < 2e-4,
        "got {got:?}, want {want:?}"
    );
}

#[test]
fn strip_gain_chain() {
    // DC 0.1, trim +6.0206 dB (x2), fader -6.0206 dB (x0.5), pan +0.5.
    let cmds = |law| {
        vec![
            Command::SetPanLaw(law),
            track_param(0, strip::TRIM_DB, 6.0206),
            track_param(0, strip::FADER_DB, -6.0206),
            track_param(0, strip::PAN, 0.5),
        ]
    };
    let (mut e, h) = dc_master(0.1, &neutral(), cmds(PanLaw::Zero));
    close(settled_peaks(&mut e, &h), (0.05, 0.1));
    let (mut e, h) = dc_master(0.1, &neutral(), cmds(PanLaw::Minus3dB));
    close(settled_peaks(&mut e, &h), (0.038_268, 0.092_388));
}

#[test]
fn fader_above_6_db_is_clamped_and_minus_90_is_silence() {
    let (mut e, mut h) = dc_master(0.1, &neutral(), vec![track_param(0, strip::FADER_DB, 20.0)]);
    close(settled_peaks(&mut e, &h), (0.199_526, 0.199_526));
    assert_eq!(e.mixer_state().tracks[0].as_ref().unwrap().fader_db, 6.0);
    send(&mut h, vec![track_param(0, strip::FADER_DB, -90.0)]);
    let (l, r) = settled_peaks(&mut e, &h);
    assert_eq!((l, r), (0.0, 0.0));
}

#[test]
fn nan_set_param_is_ignored_for_strip_insert_and_master() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut e, mut h) = dc_master(0.1, &neutral(), vec![]);
    send(&mut h, vec![dc_insert(StripRef::Track(0), 0, 0.0, &calls)]);
    render_blocks(&mut e, 2);
    let before = e.mixer_state();
    let ids = [
        ParamId::track_strip(0, strip::FADER_DB),
        ParamId::track_strip(0, strip::TRIM_DB),
        ParamId::track_strip(0, strip::PAN),
        ParamId::track_strip(0, strip::SEND_LEVEL_DB_BASE),
        ParamId::track_strip(0, strip::SEND_PRE_BASE),
        ParamId::track_insert(0, 0, insert::BYPASS),
        ParamId::track_insert(0, 0, 0),
        ParamId::master(strip::FADER_DB),
        ParamId::master(strip::LIMITER_CEILING_DB),
        ParamId::master(strip::LIMITER_RELEASE_MS),
        ParamId::master_insert(0, 0),
    ];
    for id in ids {
        send(
            &mut h,
            vec![Command::SetParam {
                id,
                value: f32::NAN,
            }],
        );
    }
    render_blocks(&mut e, 2);
    assert_eq!(e.mixer_state(), before);
}

#[test]
fn state_reports_targets_not_smoothed_values() {
    let (mut e, mut h) = dc_master(
        0.1,
        &neutral(),
        vec![track_param(0, strip::FADER_DB, -12.0)],
    );
    render_blocks(&mut e, 1); // the ramp has only just started
    let s = e.mixer_state();
    assert_eq!(s.tracks[0].as_ref().unwrap().fader_db, -12.0);
    send(&mut h, vec![Command::SetPanLaw(PanLaw::Minus6dB)]);
    render_blocks(&mut e, 1);
    assert_eq!(e.mixer_state().pan_law, PanLaw::Minus6dB);
}

fn recording(track: u8) -> (Command, Arc<Mutex<Vec<NoteEvent>>>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let cmd = instrument_cmd(
        track,
        RecordingInstrument {
            log: Arc::clone(&log),
        },
    );
    (cmd, log)
}

fn count_all_off(log: &Arc<Mutex<Vec<NoteEvent>>>) -> usize {
    log.lock()
        .unwrap()
        .iter()
        .filter(|e| **e == NoteEvent::AllOff)
        .count()
}

fn transport(cmd: TransportCmd) -> Command {
    Command::Transport(cmd)
}

#[test]
fn halt_and_seek_release_every_track() {
    let (mut e, mut h) = bare();
    let (r0, log0) = recording(0);
    let (r1, log1) = recording(1);
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(0), &neutral()),
            r0,
            strip_cmd(StripRef::Track(1), &neutral()),
            r1,
        ],
    );
    let notes = |h: &mut EngineHandle| {
        for t in 0..2 {
            h.send(Command::NoteOn {
                track: t,
                pitch: 60,
                vel: 100,
            })
            .unwrap();
        }
    };
    let steps = [
        vec![transport(TransportCmd::Stop)],
        vec![transport(TransportCmd::Pause)],
        vec![transport(TransportCmd::Seek(960))],
    ];
    for (i, step) in steps.into_iter().enumerate() {
        send(&mut h, vec![transport(TransportCmd::Play)]);
        notes(&mut h);
        render_blocks(&mut e, 2);
        send(&mut h, step);
        render_blocks(&mut e, 2);
        let want = i + 1;
        assert_eq!(
            (count_all_off(&log0), count_all_off(&log1)),
            (want, want),
            "step {i}"
        );
    }
}

#[test]
fn set_instrument_keeps_all_events_for_other_tracks() {
    let (mut e, mut h) = bare();
    let (r1, log1) = recording(1);
    let (r0, log0) = recording(0);
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(0), &neutral()),
            dc_cmd(0, 0.0),
            strip_cmd(StripRef::Track(1), &neutral()),
            r1,
        ],
    );
    render_blocks(&mut e, 1);
    send(
        &mut h,
        vec![
            Command::Panic,
            Command::NoteOn {
                track: 0,
                pitch: 60,
                vel: 100,
            },
            Command::NoteOn {
                track: 1,
                pitch: 62,
                vel: 100,
            },
            r0,
        ],
    );
    render_blocks(&mut e, 1);
    let seen1 = log1.lock().unwrap().clone();
    assert_eq!(
        seen1,
        [
            NoteEvent::AllOff,
            NoteEvent::On {
                pitch: 62,
                vel: 100
            }
        ]
    );
    assert!(
        log0.lock().unwrap().is_empty(),
        "the new instrument starts clean"
    );
}

#[test]
fn strip_without_instrument_does_not_replay_stale_input() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut e, mut h) = bare();
    send_batch(&mut h, vec![strip_cmd(StripRef::Track(0), &neutral())]);
    send(&mut h, vec![dc_insert(StripRef::Track(0), 0, 0.1, &calls)]);
    let peak = measure(&mut e, &h).peak_l;
    assert!(
        (peak - 0.1).abs() < 1e-5,
        "the insert does not accumulate: {peak}"
    );
}

fn send_and_collect(e: &mut engine::Engine, h: &mut EngineHandle, cmds: Vec<Command>) -> usize {
    send(h, cmds);
    render_blocks(e, 1);
    h.collect_garbage()
}

fn effect_cmd(strip: StripRef, slot: u8, calls: &Arc<AtomicUsize>) -> Command {
    dc_insert(strip, slot, 0.0, calls)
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
    let patch = |track| {
        Command::SetPatch(Box::new(engine::PatchSwap {
            track,
            patch: SynthPatch::sine(),
        }))
    };
    let unknown_kind = Command::SetParam {
        id: ParamId(7 << 28),
        value: 1.0,
    };
    let rows: Vec<(&str, Vec<Command>, usize)> = vec![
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
        ("SetPatch without instrument", vec![patch(7)], 1),
        ("SetPatch out of range", vec![patch(200)], 1),
        (
            "InsertEffect on a missing strip",
            vec![effect_cmd(StripRef::Track(9), 0, &calls)],
            1,
        ),
        ("SetParam unknown kind", vec![unknown_kind], 0),
        (
            "SetParam missing strip",
            vec![track_param(9, strip::FADER_DB, -3.0)],
            0,
        ),
        (
            "SetParam out-of-range param",
            vec![track_param(0, 0x18, 1.0), track_param(0, 0x3FFF, 1.0)],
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
    ];
    let before = e.mixer_state();
    for (name, cmds, garbage) in rows {
        let freed = send_and_collect(&mut e, &mut h, cmds);
        assert_eq!(freed, garbage, "{name}");
        assert_eq!(e.mixer_state().tracks[1], before.tracks[1], "{name}");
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

#[test]
fn repeated_renders_are_bit_identical() {
    let run = || {
        let (mut e, mut h) = bare();
        send_batch(
            &mut h,
            synth_track(SynthPatch::default(), &with_send(0, -6.0, true)),
        );
        send_batch(&mut h, vec![strip_cmd(StripRef::Return(0), &neutral())]);
        send(
            &mut h,
            vec![
                note_on(60),
                note_on(67),
                Command::SetPanLaw(PanLaw::Minus3dB),
            ],
        );
        let mut out = render_blocks(&mut e, 100);
        send(
            &mut h,
            vec![track_param(0, strip::PAN, -0.7), mute(0, true)],
        );
        out.extend(render_blocks(&mut e, 100));
        out
    };
    assert_eq!(run(), run());
}

#[test]
fn engine_new_equals_a_bare_engine_with_the_same_strip_and_synth() {
    let play = |e: &mut engine::Engine, h: &mut EngineHandle| {
        send(h, vec![note_on(57), note_on(64)]);
        let mut out = render_blocks(e, 200);
        send(
            h,
            vec![Command::NoteOff {
                track: 0,
                pitch: 57,
            }],
        );
        out.extend(render_blocks(e, 200));
        out
    };
    let (mut a, mut ha) = engine::Engine::with_patch(
        engine::EngineConfig { sample_rate: SR },
        SynthPatch::default(),
    );
    let (mut b, mut hb) = bare();
    send_batch(&mut hb, synth_track(SynthPatch::default(), &neutral()));
    assert_eq!(play(&mut a, &mut ha), play(&mut b, &mut hb));
}

#[test]
fn engine_new_has_one_track_and_bare_has_none() {
    let (e, _h) = engine::Engine::new(engine::EngineConfig { sample_rate: SR });
    let s = e.mixer_state();
    assert_eq!(
        (
            s.tracks.iter().filter(|t| t.is_some()).count(),
            s.instruments.iter().filter(|t| t.is_some()).count()
        ),
        (1, 1)
    );
    let (e, _h) = bare();
    let s = e.mixer_state();
    assert!(s.tracks.iter().chain(&s.returns).all(Option::is_none));
    assert!(s.instruments.iter().all(Option::is_none));
}

#[test]
fn sends_pre_and_post_fader() {
    // T0: 0.1, fader -6.0206 dB, pan hard right. R0 receives a pre send, R1 a
    // post send, both at 0 dB; the returns are neutral.
    let (mut e, mut h) = bare();
    let init = StripInit {
        fader_db: -6.0206,
        pan: 1.0,
        sends: vec![(0, 0.0, true), (1, 0.0, false)],
        ..neutral()
    };
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Return(0), &neutral()),
            strip_cmd(StripRef::Return(1), &neutral()),
            strip_cmd(StripRef::Track(0), &init),
            dc_cmd(0, 0.1),
        ],
    );
    // Direct: L 0, R 0.05. Pre send: 0.1 both (before fader and pan). Post
    // send: L 0, R 0.05.
    close(settled_peaks(&mut e, &h), (0.1, 0.2));
    send(&mut h, vec![mute(0, true)]);
    assert_eq!(
        settled_peaks(&mut e, &h),
        (0.0, 0.0),
        "mute stops pre and post sends"
    );
    send(
        &mut h,
        vec![
            mute(0, false),
            track_param(0, strip::SEND_LEVEL_DB_BASE, -90.0),
        ],
    );
    close(settled_peaks(&mut e, &h), (0.0, 0.1));
    send(
        &mut h,
        vec![
            track_param(0, strip::SEND_PRE_BASE, 1.0),
            track_param(0, strip::SEND_LEVEL_DB_BASE, 0.0),
        ],
    );
    close(settled_peaks(&mut e, &h), (0.1, 0.2));
}

#[test]
fn a_send_to_a_missing_return_is_silent() {
    let (mut e, h) = dc_master(0.1, &with_send(5, 0.0, false), vec![]);
    close(settled_peaks(&mut e, &h), (0.1, 0.1));
}

#[test]
fn returns_sum_tracks_and_apply_their_inserts_and_fader() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut e, mut h) = bare();
    let ret = StripInit {
        fader_db: -6.0206,
        ..neutral()
    };
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Return(0), &ret),
            strip_cmd(StripRef::Track(0), &with_send(0, 0.0, false)),
            dc_cmd(0, 0.1),
            strip_cmd(StripRef::Track(1), &with_send(0, 0.0, false)),
            dc_cmd(1, 0.05),
            dc_insert(StripRef::Return(0), 0, 0.1, &calls),
        ],
    );
    // Direct 0.15, plus the return: (0.15 + 0.1 from its insert) * 0.5.
    close(settled_peaks(&mut e, &h), (0.275, 0.275));
}

#[test]
fn master_chain_order_is_inserts_then_fader_then_limiter() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut e, mut h) = dc_master(
        0.1,
        &neutral(),
        vec![
            dc_insert(StripRef::Master, 0, 0.5, &calls),
            Command::SetParam {
                id: ParamId::master(strip::FADER_DB),
                value: -6.0206,
            },
        ],
    );
    // (0.1 + 0.5) * 0.5; a fader before the insert would give 0.55.
    close(settled_peaks(&mut e, &h), (0.3, 0.3));
    send(
        &mut h,
        vec![Command::SetParam {
            id: ParamId::master(strip::LIMITER_CEILING_DB),
            value: -12.0,
        }],
    );
    let (l, _) = settled_peaks(&mut e, &h);
    assert!(l <= 0.2513, "the new ceiling holds: {l}");
}

#[test]
fn a_master_high_pass_removes_a_low_tone() {
    let level = |with_hp: bool| {
        let (mut e, mut h) = bare();
        send_batch(&mut h, synth_track(SynthPatch::sine(), &neutral()));
        if with_hp {
            let mut eq = InsertModel::default();
            eq.params.insert("hp_hz".into(), 1000.0);
            let swap = engine::build::insert_swap(SR, StripRef::Master, 0, &eq);
            h.send(Command::InsertEffect(swap)).unwrap();
        }
        send(&mut h, vec![note_on(43)]); // about 98 Hz
        settled_peaks(&mut e, &h).0
    };
    let (plain, filtered) = (level(false), level(true));
    assert!(plain > 0.2, "the tone is there: {plain}");
    assert!(filtered < plain * 0.05, "removed: {filtered} vs {plain}");
}

/// Key source: track 0, DC 0.2, key-only, fader -6 dB. Destination: track 1
/// (silent instrument) with a `KeyedAdd` insert, output master. Returns the
/// master peak and the source's meter peak after settling.
fn keyed_peaks(tap: project::model::Tap, extra: Vec<Command>) -> (f32, f32) {
    let (mut e, mut h) = bare();
    let source = StripInit {
        fader_db: -6.0,
        ..neutral()
    };
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(0), &source),
            dc_cmd(0, 0.2),
            strip_cmd(StripRef::Track(1), &neutral()),
            dc_cmd(1, 0.0),
            keyed_insert(StripRef::Track(1), 0),
        ],
    );
    let mut table = key_table(0, tap, 1, &[0, 1]);
    table.outputs[0] = project::model::Output::None;
    send_batch(&mut h, vec![Command::SetRouting(table)]);
    send(&mut h, extra);
    let master = measure(&mut e, &h).peak_l;
    h.shared.meters.track(0).take();
    render_blocks(&mut e, 4);
    (master, h.shared.meters.track(0).take().peak_l)
}

#[test]
fn key_only_track_is_processed_tapped_and_not_heard() {
    use project::model::Tap::{PostFader, PreFader};
    let post = dsp::db::db_to_gain(-6.0) * 0.2;
    let close = |a: f32, b: f32| assert!((a - b).abs() < 1e-4, "{a} vs {b}");
    // Pre tap ignores the fader; the key-only strip's own meter is post fader.
    let (master, meter) = keyed_peaks(PreFader, vec![]);
    close(master, 0.2);
    close(meter, post);
    // The post tap follows the fader.
    close(keyed_peaks(PostFader, vec![]).0, post);
    // Mute never touches the taps; the key-only strip itself is silent then.
    let muted = keyed_peaks(PreFader, vec![mute(0, true)]);
    close(muted.0, 0.2);
    close(muted.1, 0.0);
    close(keyed_peaks(PostFader, vec![mute(0, true)]).0, post);
    // A source that solo hides is still a key (the destination is soloed).
    close(keyed_peaks(PreFader, vec![solo(1, true)]).0, 0.2);
}

#[test]
fn a_missing_or_removed_source_gives_a_silent_key() {
    use project::model::Tap::PreFader;
    let (mut e, mut h) = bare();
    let mut table = key_table(5, PreFader, 1, &[5, 1]);
    table.outputs[5] = project::model::Output::None;
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(1), &neutral()),
            dc_cmd(1, 0.0),
            keyed_insert(StripRef::Track(1), 0),
            Command::SetRouting(table),
        ],
    );
    assert_eq!(measure(&mut e, &h).peak_l, 0.0, "slot 5 has no strip");
    send_batch(
        &mut h,
        vec![strip_cmd(StripRef::Track(5), &neutral()), dc_cmd(5, 0.3)],
    );
    assert!((measure(&mut e, &h).peak_l - 0.3).abs() < 1e-4);
    send(&mut h, vec![Command::RemoveStrip(StripRef::Track(5))]);
    assert_eq!(
        measure(&mut e, &h).peak_l,
        0.0,
        "the removed source is silent"
    );
}

/// Source in slot 40 (DC 0.3), destination in slot 3 keyed from its pre tap.
fn order_rig(order: &[u8]) -> (engine::Engine, EngineHandle) {
    let (e, mut h) = bare();
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(40), &neutral()),
            dc_cmd(40, 0.3),
            strip_cmd(StripRef::Track(3), &neutral()),
            dc_cmd(3, 0.0),
            keyed_insert(StripRef::Track(3), 0),
            Command::SetRouting(key_table(40, project::model::Tap::PreFader, 3, order)),
        ],
    );
    (e, h)
}

#[test]
fn processing_order_follows_the_table() {
    let (mut e, h) = order_rig(&[40, 3]);
    render_blocks(&mut e, 1);
    let peak = h.shared.meters.track(3).take().peak_l;
    assert!((peak - 0.3).abs() < 1e-6, "the key is this block's: {peak}");
}

#[cfg(debug_assertions)]
#[test]
#[should_panic(expected = "read before it was written")]
fn a_destination_before_its_source_trips_the_debug_stamp() {
    let (mut e, _h) = order_rig(&[]); // ascending slots: 3 runs before 40
    render_blocks(&mut e, 1);
}

#[test]
fn two_valid_orders_match_within_1e_6() {
    let run = |order: &[u8]| {
        let (mut e, mut h) = bare();
        let init = with_send(0, -6.0, false);
        let mut cmds = vec![strip_cmd(StripRef::Return(0), &neutral())];
        for t in 0..3u8 {
            cmds.push(strip_cmd(StripRef::Track(t), &init));
            cmds.push(instrument_cmd(
                t,
                SynthInstrument::new(SRF, SynthPatch::default()),
            ));
        }
        let mut table = Box::<project::routing::RoutingTable>::default();
        table.order[..order.len()].copy_from_slice(order);
        table.order_len = order.len() as u8;
        cmds.push(Command::SetRouting(table));
        for (t, pitch) in [(0u8, 52u8), (1, 59), (2, 66)] {
            cmds.push(Command::NoteOn {
                track: t,
                pitch,
                vel: 100,
            });
        }
        send_batch(&mut h, cmds);
        render_blocks(&mut e, 300)
    };
    let (a, b) = (run(&[0, 1, 2]), run(&[2, 0, 1]));
    assert!(a.iter().any(|&x| x.abs() > 0.01));
    let worst = a
        .iter()
        .zip(&b)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f32::max);
    assert!(worst < 1e-6, "worst difference {worst}");
}

#[test]
fn a_strip_added_during_a_solo_stays_silent_while_its_mute_ramp_would_close() {
    let (mut e, mut h) = matrix();
    send(&mut h, vec![solo(0, true)]);
    render_blocks(&mut e, 40);
    // T2 (0.05) is not soloed. Replacing its strip must not leak it while a
    // fresh mute ramp closes.
    send(&mut h, vec![strip_cmd(StripRef::Track(1), &neutral())]);
    let out = render_blocks(&mut e, 6);
    let peak = out.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!((peak - 0.20).abs() < 1e-4, "leaked: {peak}");
}
