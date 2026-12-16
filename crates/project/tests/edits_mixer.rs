//! Mixer edits: strips, inserts and `set_mixer`.

mod common;

use common::*;

use project::dirty::{MixerOp, StripFlag, StripParam};
use project::ids::{ReturnId, StripId, TrackId};
use project::model::{EffectKind, InsertModel, Output, ReturnModel, SidechainModel, StripModel};
use project::{Edit, EditError};

fn keyed_strip(source: u32) -> StripModel {
    StripModel {
        inserts: vec![InsertModel {
            kind: EffectKind::Compressor,
            sidechain: Some(SidechainModel {
                track: TrackId(source),
                ..SidechainModel::default()
            }),
            ..InsertModel::default()
        }],
        ..StripModel::default()
    }
}

#[test]
fn a_cycle_through_set_strip_is_rejected_and_the_project_unchanged() {
    let mut p = base();
    p.apply(Edit::SetStrip {
        track: TrackId(5),
        strip: keyed_strip(6),
    })
    .unwrap();
    let before = p.clone();
    let err = p
        .apply(Edit::SetStrip {
            track: TrackId(6),
            strip: keyed_strip(5),
        })
        .unwrap_err();
    assert!(matches!(err, EditError::Invalid(m) if m.contains("sidechain cycle")));
    assert_eq!(p, before);
}

#[test]
fn an_unkeyable_insert_through_set_mixer_is_rejected_and_the_project_unchanged() {
    let mut p = base();
    let mut mixer = p.mixer.clone();
    mixer.master.inserts.push(InsertModel {
        kind: EffectKind::Eq,
        sidechain: Some(SidechainModel::default()),
        ..InsertModel::default()
    });
    let before = p.clone();
    assert!(matches!(
        p.apply(Edit::SetMixer { mixer }),
        Err(EditError::Invalid(_))
    ));
    assert_eq!(p, before);
}

#[test]
fn set_mixer_keeps_slots_of_returns_that_stay() {
    let mut p = base();
    let mut mixer = p.mixer.clone();
    mixer.returns.insert(
        0,
        ReturnModel {
            id: ReturnId(42),
            name: "New".into(),
            ..ReturnModel::default()
        },
    );
    p.apply(Edit::SetMixer { mixer }).unwrap();
    let slots: Vec<(u32, u8)> = p.mixer.returns.iter().map(|r| (r.id.0, r.slot.0)).collect();
    assert_eq!(slots, [(42, 1), (7, 0)]);
}

#[test]
fn set_strip_param_clamps_and_reports_the_stored_value() {
    let param = |target, param, value| Edit::SetStripParam {
        target,
        param,
        value,
    };
    let fader = ops_of(&[], param(T5, StripParam::FaderDb, 40.0));
    let trim = ops_of(&[], param(R7, StripParam::TrimDb, -100.0));
    let pan = ops_of(&[], param(T6, StripParam::Pan, 0.25));
    let master = ops_of(&[], param(StripId::Master, StripParam::FaderDb, -3.0));
    let op = |target, param, value| MixerOp::Param {
        target,
        param,
        value,
    };
    assert_eq!(
        [fader, trim, pan, master],
        [
            vec![op(T5, StripParam::FaderDb, 6.0)],
            vec![op(R7, StripParam::TrimDb, -60.0)],
            vec![op(T6, StripParam::Pan, 0.25)],
            vec![op(StripId::Master, StripParam::FaderDb, -3.0)],
        ]
    );
}

#[test]
fn nan_param_takes_the_default() {
    let mut p = base();
    p.apply(Edit::SetStripParam {
        target: T5,
        param: StripParam::Pan,
        value: 0.5,
    })
    .unwrap();
    p.apply(Edit::SetStripParam {
        target: T5,
        param: StripParam::Pan,
        value: f32::NAN,
    })
    .unwrap();
    assert!(p.tracks[0].strip.pan.abs() < f32::EPSILON);
}

#[test]
fn master_rejects_trim_and_pan() {
    for param in [StripParam::TrimDb, StripParam::Pan] {
        let e = fails(Edit::SetStripParam {
            target: StripId::Master,
            param,
            value: 1.0,
        });
        assert!(matches!(e, EditError::Invalid(_)));
    }
    for flag in [StripFlag::Mute, StripFlag::Solo] {
        fails(Edit::SetStripFlag {
            target: StripId::Master,
            flag,
            value: true,
        });
    }
}

#[test]
fn missing_targets_are_reported() {
    let e = fails(Edit::SetStripParam {
        target: StripId::Track(TrackId(99)),
        param: StripParam::Pan,
        value: 0.0,
    });
    assert!(matches!(e, EditError::Missing(_)));
    let e = fails(Edit::SetStripFlag {
        target: StripId::Return(ReturnId(99)),
        flag: StripFlag::Mute,
        value: true,
    });
    assert!(matches!(e, EditError::Missing(_)));
}

#[test]
fn flags_and_solo_safe_emit_ops() {
    let flag = |target, flag| Edit::SetStripFlag {
        target,
        flag,
        value: true,
    };
    let mute = ops_of(&[], flag(T5, StripFlag::Mute));
    let solo = ops_of(&[], flag(R7, StripFlag::Solo));
    assert_eq!(
        [mute, solo],
        [
            vec![MixerOp::Flag {
                target: T5,
                flag: StripFlag::Mute,
                value: true
            }],
            vec![MixerOp::Flag {
                target: R7,
                flag: StripFlag::Solo,
                value: true
            }],
        ]
    );
}

#[test]
fn solo_safe_defaults_by_kind() {
    let solo_safe = |target, value| Edit::SetSoloSafe { target, value };
    // Clearing an unset value is no change, so start from an explicit one.
    let track_on = ops_of(&[], solo_safe(T5, Some(true)));
    let track_unset = ops_of(&[solo_safe(T5, Some(true))], solo_safe(T5, None));
    let ret_off = ops_of(&[], solo_safe(R7, Some(false)));
    let ret_unset = ops_of(&[solo_safe(R7, Some(false))], solo_safe(R7, None));
    let op = |target, value| vec![MixerOp::SoloSafe { target, value }];
    assert_eq!(
        [track_on, track_unset, ret_off, ret_unset],
        [op(T5, true), op(T5, false), op(R7, false), op(R7, true)]
    );
    fails(solo_safe(StripId::Master, Some(true)));
}

#[test]
fn set_output_changes_routing_only() {
    let ops = ops_of(
        &[],
        Edit::SetOutput {
            track: TrackId(5),
            output: Output::None,
        },
    );
    assert_eq!(ops, [MixerOp::Output { track: TrackId(5) }]);
}

#[test]
fn insert_edits_emit_ops_and_invert() {
    let added = ops_of(&[], add_insert(T5, 0, insert(EffectKind::Eq)));
    assert!(matches!(added[..], [MixerOp::InsertAdded { index: 0, .. }]));
    let setup = [
        add_insert(R7, 0, insert(EffectKind::Eq)),
        add_insert(R7, 1, insert(EffectKind::Filter)),
    ];
    let removed = ops_of(
        &setup,
        Edit::RemoveInsert {
            target: R7,
            index: 0,
        },
    );
    let moved = ops_of(
        &setup,
        Edit::MoveInsert {
            target: R7,
            from: 0,
            to: 1,
        },
    );
    assert_eq!(
        [removed, moved],
        [
            vec![MixerOp::InsertRemoved {
                target: R7,
                index: 0
            }],
            vec![MixerOp::InsertMoved {
                target: R7,
                from: 0,
                to: 1
            }],
        ]
    );
}

#[test]
fn master_takes_inserts() {
    let ops = ops_of(&[], add_insert(StripId::Master, 0, insert(EffectKind::Eq)));
    assert_eq!(ops.len(), 1);
}

#[test]
fn insert_param_bypass_and_sidechain_ops() {
    let setup = [add_insert(T5, 0, insert(EffectKind::Compressor))];
    let param = ops_of(
        &setup,
        Edit::SetInsertParam {
            target: T5,
            index: 0,
            key: "gain_db".into(),
            value: Some(3.0),
        },
    );
    let bypass = ops_of(
        &setup,
        Edit::SetInsertBypass {
            target: T5,
            index: 0,
            bypass: true,
        },
    );
    let sidechain = ops_of(
        &setup,
        Edit::SetInsertSidechain {
            target: T5,
            index: 0,
            sidechain: Some(SidechainModel {
                track: TrackId(6),
                ..SidechainModel::default()
            }),
        },
    );
    assert_eq!(
        [param, bypass, sidechain],
        [
            vec![MixerOp::InsertParam {
                target: T5,
                index: 0,
                kind: EffectKind::Compressor,
                key: "gain_db".into(),
                value: Some(3.0)
            }],
            vec![MixerOp::InsertBypass {
                target: T5,
                index: 0,
                value: true
            }],
            vec![MixerOp::InsertSidechain {
                target: T5,
                index: 0
            }],
        ]
    );
}

#[test]
fn insert_param_removal_restores_the_old_value() {
    let mut p = base();
    p.apply(add_insert(T5, 0, insert(EffectKind::Eq))).unwrap();
    let set = |value| Edit::SetInsertParam {
        target: T5,
        index: 0,
        key: "k".into(),
        value,
    };
    p.apply(set(Some(2.0))).unwrap();
    let (inverse, _) = p.apply(set(None)).unwrap();
    assert!(p.tracks[0].strip.inserts[0].params.is_empty());
    p.apply(inverse).unwrap();
    assert_eq!(p.tracks[0].strip.inserts[0].params["k"], 2.0);
    fails_on(
        &mut p,
        Edit::SetInsertParam {
            target: T5,
            index: 0,
            key: "k".into(),
            value: Some(f32::NAN),
        },
    );
}
