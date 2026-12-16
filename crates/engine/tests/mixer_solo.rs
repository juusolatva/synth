//! Solo, mute and the audibility matrix through the real engine (PLAN.md 5.1).

mod common;

use common::mixer_util::*;
use common::rig::*;
use engine::mixer::{StripInit, StripRef, audible};
use engine::{Command, EngineHandle};
use project::ids::{ParamId, strip};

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
        ("b: T1 muted", vec![mute(Slot(0))], 0.10),
        ("c: T1 soloed, R safe", vec![solo(Slot(0))], 0.20),
        (
            "d: T1 soloed, R not safe",
            vec![solo(Slot(0)), off(0)],
            0.10,
        ),
        (
            "e: T1 and T2 soloed",
            vec![solo(Slot(0)), solo(Slot(1))],
            0.30,
        ),
        (
            "g: T1 muted and soloed",
            vec![mute(Slot(0)), solo(Slot(0))],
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
    let (master, key_meter) = matrix_peak(vec![solo(Slot(2))]);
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
            ..with_send(SendSpec {
                slot: 0,
                level_db: 0.0,
                pre: false,
            })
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
    send(&mut h, vec![mute(Slot(0))]);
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

#[test]
fn a_strip_added_during_a_solo_stays_silent_while_its_mute_ramp_would_close() {
    let (mut e, mut h) = matrix();
    send(&mut h, vec![solo(Slot(0))]);
    render_blocks(&mut e, 40);
    // T2 (0.05) is not soloed. Replacing its strip must not leak it while a
    // fresh mute ramp closes.
    send(&mut h, vec![strip_cmd(StripRef::Track(1), &neutral())]);
    let out = render_blocks(&mut e, 6);
    let peak = out.iter().fold(0.0_f32, |m, v| m.max(v.abs()));
    assert!((peak - 0.20).abs() < 1e-4, "leaked: {peak}");
}

/// Track 0 (loud, unsoloed) is installed before track 1 (quiet, soloed), the
/// order of a project built at startup, export or resync.
fn solo_after_loud(settle: bool) -> Vec<Command> {
    let soloed = StripInit {
        solo: true,
        ..neutral()
    };
    let mut cmds = vec![
        strip_cmd(StripRef::Track(0), &neutral()),
        dc_cmd(0, 0.5),
        strip_cmd(StripRef::Track(1), &soloed),
        dc_cmd(1, 0.1),
        Command::SetRouting(Box::default()),
    ];
    if settle {
        cmds.push(Command::SettleMixer);
    }
    cmds
}

#[test]
fn settled_build_does_not_leak_the_opening_of_an_unsoloed_track() {
    let first_block = |cmds: Vec<Command>| {
        let (mut e, mut h) = bare();
        send_batch(&mut h, cmds);
        render_blocks(&mut e, 20)
    };
    let only_soloed = first_block(vec![
        strip_cmd(StripRef::Track(1), &neutral()),
        dc_cmd(1, 0.1),
    ]);
    let settled = first_block(solo_after_loud(true));
    assert!(
        settled == only_soloed,
        "the unsoloed track is silent from the first sample"
    );
    // Without the settle step the unsoloed track fades out over 5 ms.
    let unsettled = first_block(solo_after_loud(false));
    assert!(
        unsettled != only_soloed,
        "the control leaks, so the test bites"
    );
}

#[test]
fn a_live_solo_press_still_ramps() {
    let (mut e, mut h) = bare();
    send_batch(&mut h, solo_after_loud(true));
    render_blocks(&mut e, 40);
    send(&mut h, vec![solo(Slot(0)), unsolo(Slot(1)), solo(Slot(1))]);
    send(&mut h, vec![unsolo(Slot(1))]);
    let out = left(&render_blocks(&mut e, 8));
    assert!(max_step(&out) < 0.2, "no hard jump: {}", max_step(&out));
}

/// Distinct non-zero left samples: 1 when the output is a settled DC level.
fn distinct_levels(settle: bool) -> usize {
    let (mut e, mut h) = bare();
    let mut cmds = vec![strip_cmd(StripRef::Track(0), &neutral()), dc_cmd(0, 0.5)];
    cmds.push(Command::SetParam {
        id: ParamId::master(strip::FADER_DB),
        value: -6.0,
    });
    if settle {
        cmds.push(Command::SettleMixer);
    }
    send_batch(&mut h, cmds);
    let mut levels: Vec<f32> = left(&render_blocks(&mut e, 20))
        .into_iter()
        .filter(|x| *x != 0.0)
        .collect();
    levels.dedup();
    levels.len()
}

#[test]
fn settle_snaps_the_master_fader_set_before_it() {
    assert_eq!(distinct_levels(true), 1, "no fader ramp after a settle");
    assert!(
        distinct_levels(false) > 1,
        "the control ramps, so the test bites"
    );
}
