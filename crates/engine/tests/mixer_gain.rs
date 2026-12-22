//! The gain chain, sends and the master chain (PLAN.md 5.1-5.3).

mod common;

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use common::mixer_util::*;
use common::rig::*;
use engine::Command;
use engine::mixer::{StripInit, StripRef};
use engine::synth::SynthPatch;
use project::ids::{ParamId, insert, strip};
use project::model::{InsertModel, PanLaw};

#[test]
fn strip_gain_chain() {
    // DC 0.1, trim +6.0206 dB (x2), fader -6.0206 dB (x0.5), pan +0.5.
    let cmds = |law| {
        vec![
            Command::SetPanLaw(law),
            track_param(ParamId::track_strip(0, strip::TRIM_DB), 6.0206),
            track_param(ParamId::track_strip(0, strip::FADER_DB), -6.0206),
            track_param(ParamId::track_strip(0, strip::PAN), 0.5),
        ]
    };
    let (mut e, h) = dc_master(0.1, &neutral(), cmds(PanLaw::Zero));
    close(settled_peaks(&mut e, &h), (0.05, 0.1));
    let (mut e, h) = dc_master(0.1, &neutral(), cmds(PanLaw::Minus3dB));
    close(settled_peaks(&mut e, &h), (0.038_268, 0.092_388));
}

#[test]
fn fader_above_6_db_is_clamped_and_minus_90_is_silence() {
    let (mut e, mut h) = dc_master(
        0.1,
        &neutral(),
        vec![track_param(ParamId::track_strip(0, strip::FADER_DB), 20.0)],
    );
    close(settled_peaks(&mut e, &h), (0.199_526, 0.199_526));
    assert_eq!(e.mixer_state().tracks[0].as_ref().unwrap().fader_db, 6.0);
    send(
        &mut h,
        vec![track_param(ParamId::track_strip(0, strip::FADER_DB), -90.0)],
    );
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
        vec![track_param(ParamId::track_strip(0, strip::FADER_DB), -12.0)],
    );
    render_blocks(&mut e, 1); // the ramp has only just started
    let s = e.mixer_state();
    assert_eq!(s.tracks[0].as_ref().unwrap().fader_db, -12.0);
    send(&mut h, vec![Command::SetPanLaw(PanLaw::Minus6dB)]);
    render_blocks(&mut e, 1);
    assert_eq!(e.mixer_state().pan_law, PanLaw::Minus6dB);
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
    send(&mut h, vec![mute(Slot(0))]);
    assert_eq!(
        settled_peaks(&mut e, &h),
        (0.0, 0.0),
        "mute stops pre and post sends"
    );
    send(
        &mut h,
        vec![
            unmute(Slot(0)),
            track_param(ParamId::track_strip(0, strip::SEND_LEVEL_DB_BASE), -90.0),
        ],
    );
    close(settled_peaks(&mut e, &h), (0.0, 0.1));
    send(
        &mut h,
        vec![
            track_param(ParamId::track_strip(0, strip::SEND_PRE_BASE), 1.0),
            track_param(ParamId::track_strip(0, strip::SEND_LEVEL_DB_BASE), 0.0),
        ],
    );
    close(settled_peaks(&mut e, &h), (0.1, 0.2));
}

#[test]
fn a_send_to_a_missing_return_is_silent() {
    let (mut e, h) = dc_master(
        0.1,
        &with_send(SendSpec {
            slot: 5,
            level_db: 0.0,
            pre: false,
        }),
        vec![],
    );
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
            strip_cmd(
                StripRef::Track(0),
                &with_send(SendSpec {
                    slot: 0,
                    level_db: 0.0,
                    pre: false,
                }),
            ),
            dc_cmd(0, 0.1),
            strip_cmd(
                StripRef::Track(1),
                &with_send(SendSpec {
                    slot: 0,
                    level_db: 0.0,
                    pre: false,
                }),
            ),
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

#[test]
fn flipping_a_send_between_pre_and_post_fader_crossfades() {
    // DC 0.1 at fader -6.0206 dB (x0.5). The pre send adds 0.1, the post send
    // 0.05, on top of the direct 0.05, so a flip steps the master by 0.05
    // unless it is crossfaded (audit M1).
    let pre_flag = ParamId::track_strip(0, strip::SEND_PRE_BASE);
    let init = StripInit {
        fader_db: -6.0206,
        sends: vec![(0, 0.0, true)],
        ..neutral()
    };
    let (mut e, mut h) = bare();
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Return(0), &neutral()),
            strip_cmd(StripRef::Track(0), &init),
            dc_cmd(0, 0.1),
        ],
    );
    close(settled_peaks(&mut e, &h), (0.15, 0.15));
    for (to_pre, level) in [(false, 0.1), (true, 0.15)] {
        send(
            &mut h,
            vec![track_param(pre_flag, f32::from(u8::from(to_pre)))],
        );
        let out = left(&render_blocks(&mut e, 60));
        let step = max_step(&out);
        assert!(step < 0.05 / 20.0, "to_pre {to_pre}: step {step}");
        assert!(
            (out[out.len() - 1] - level).abs() < 2e-4,
            "settles at {level}"
        );
    }
}
