//! Mixer edits: sends, returns, ops and snapshots.

mod common;

use common::*;

use project::dirty::{InstrumentSnapshot, MixerOp, StripFlag, StripParam};
use project::ids::{MAX_INSERTS, MAX_RETURNS, PatchId, ReturnId, Slot, StripId, TrackId};
use project::model::{
    EffectKind, InstrumentRef, LimiterModel, Output, PanLaw, ReturnModel, SidechainModel,
    StripModel,
};
use project::{Edit, EditError};

#[test]
fn insert_index_errors() {
    let mut p = base();
    p.apply(add_insert(T5, 0, insert(EffectKind::Eq))).unwrap();
    let bad = [
        add_insert(T5, 2, insert(EffectKind::Eq)),
        Edit::RemoveInsert {
            target: T5,
            index: 1,
        },
        Edit::MoveInsert {
            target: T5,
            from: 0,
            to: 1,
        },
        Edit::SetInsertBypass {
            target: T5,
            index: 1,
            bypass: true,
        },
    ];
    for edit in bad {
        assert!(matches!(fails_on(&mut p, edit), EditError::Invalid(_)));
    }
}

#[test]
fn ninth_insert_and_ninth_return_rejected() {
    let mut p = base();
    for i in 0..MAX_INSERTS {
        p.apply(add_insert(T5, i, insert(EffectKind::Eq))).unwrap();
    }
    let e = fails_on(&mut p, add_insert(T5, MAX_INSERTS, insert(EffectKind::Eq)));
    assert!(matches!(e, EditError::Invalid(_)));
    for id in 8..8 + (MAX_RETURNS as u32 - 1) {
        let slot = p.free_return_slot().unwrap();
        p.apply(Edit::AddReturn {
            index: 0,
            ret: ReturnModel {
                id: ReturnId(id),
                slot,
                ..ReturnModel::default()
            },
        })
        .unwrap();
    }
    assert!(p.free_return_slot().is_none());
    let e = fails_on(
        &mut p,
        Edit::AddReturn {
            index: 0,
            ret: ReturnModel {
                id: ReturnId(99),
                slot: Slot(0),
                ..ReturnModel::default()
            },
        },
    );
    assert!(matches!(e, EditError::Invalid(_)));
}

#[test]
fn send_edits_emit_ops_with_the_return_slot() {
    let added = ops_of(
        &[],
        Edit::AddSend {
            track: TrackId(5),
            index: 0,
            send: send_to(ReturnId(7), -6.0),
        },
    );
    let setup = [Edit::AddSend {
        track: TrackId(5),
        index: 0,
        send: send_to(ReturnId(7), -6.0),
    }];
    let removed = ops_of(
        &setup,
        Edit::RemoveSend {
            track: TrackId(5),
            index: 0,
        },
    );
    let changed = ops_of(
        &setup,
        Edit::SetSend {
            track: TrackId(5),
            index: 0,
            send: send_to(ReturnId(7), 100.0),
        },
    );
    let op = |send| MixerOp::SendSet {
        track: TrackId(5),
        to: ReturnId(7),
        slot: Slot(0),
        send,
    };
    assert_eq!(
        [added, removed, changed],
        [
            vec![op(Some(send_to(ReturnId(7), -6.0)))],
            vec![op(None)],
            vec![op(Some(send_to(ReturnId(7), 6.0)))],
        ]
    );
}

#[test]
fn duplicate_send_to_same_return_rejected() {
    let mut p = base();
    let add = Edit::AddSend {
        track: TrackId(5),
        index: 0,
        send: send_to(ReturnId(7), 0.0),
    };
    p.apply(add.clone()).unwrap();
    assert!(matches!(fails_on(&mut p, add), EditError::Duplicate(_)));
}

#[test]
fn send_errors() {
    let mut p = base();
    p.apply(Edit::AddSend {
        track: TrackId(5),
        index: 0,
        send: send_to(ReturnId(7), 0.0),
    })
    .unwrap();
    let bad = [
        Edit::AddSend {
            track: TrackId(5),
            index: 0,
            send: send_to(ReturnId(99), 0.0),
        },
        Edit::AddSend {
            track: TrackId(6),
            index: 3,
            send: send_to(ReturnId(7), 0.0),
        },
        Edit::RemoveSend {
            track: TrackId(5),
            index: 1,
        },
        Edit::SetSend {
            track: TrackId(5),
            index: 0,
            send: send_to(ReturnId(99), 0.0),
        },
    ];
    for edit in bad {
        fails_on(&mut p, edit);
    }
}

#[test]
fn remove_send_with_a_dangling_return_fails_and_changes_nothing() {
    let mut p = base();
    // Hand-built: load validation and the RemoveReturn guard keep this out of
    // normal use.
    p.tracks[0].strip.sends.push(send_to(ReturnId(99), 0.0));
    let e = fails_on(
        &mut p,
        Edit::RemoveSend {
            track: TrackId(5),
            index: 0,
        },
    );
    assert!(matches!(e, EditError::Missing(_)), "{e:?}");
    assert_eq!(p.tracks[0].strip.sends, [send_to(ReturnId(99), 0.0)]);
}

#[test]
fn return_edits_emit_snapshots_and_slots() {
    let ret = ReturnModel {
        id: ReturnId(20),
        name: "Delay".into(),
        slot: Slot(3),
        ..ReturnModel::default()
    };
    let added = ops_of(
        &[],
        Edit::AddReturn {
            index: 0,
            ret: ret.clone(),
        },
    );
    let [MixerOp::ReturnAdded(snap)] = &added[..] else {
        panic!("expected ReturnAdded, got {added:?}");
    };
    assert_eq!(
        (snap.id, snap.slot, snap.instrument.is_none()),
        (StripId::Return(ReturnId(20)), Slot(3), true)
    );
    let removed = ops_of(&[], Edit::RemoveReturn { id: ReturnId(7) });
    assert_eq!(removed, [MixerOp::ReturnRemoved { slot: Slot(0) }]);
}

#[test]
fn return_inverse_restores_position_and_slot() {
    let mut p = base();
    let slot = p.free_return_slot().unwrap();
    p.apply(Edit::AddReturn {
        index: 0,
        ret: ReturnModel {
            id: ReturnId(30),
            slot,
            ..ReturnModel::default()
        },
    })
    .unwrap();
    let (inverse, _) = p.apply(Edit::RemoveReturn { id: ReturnId(7) }).unwrap();
    p.apply(inverse).unwrap();
    let got: Vec<(u32, u8)> = p.mixer.returns.iter().map(|r| (r.id.0, r.slot.0)).collect();
    assert_eq!(got, [(30, 1), (7, 0)]);
}

#[test]
fn remove_return_in_use_is_refused() {
    let mut p = base();
    p.apply(Edit::AddSend {
        track: TrackId(6),
        index: 0,
        send: send_to(ReturnId(7), 0.0),
    })
    .unwrap();
    let e = fails_on(&mut p, Edit::RemoveReturn { id: ReturnId(7) });
    assert!(matches!(e, EditError::InUse(_)));
}

#[test]
fn returns_reject_sends_and_key_only_output() {
    let mut p = base();
    let mut strip = StripModel {
        output: Output::None,
        ..StripModel::default()
    };
    let with_return = |strip: StripModel| Edit::AddReturn {
        index: 0,
        ret: ReturnModel {
            id: ReturnId(40),
            slot: Slot(1),
            strip,
            ..ReturnModel::default()
        },
    };
    p.apply(with_return(strip.clone())).unwrap();
    assert_eq!(p.mixer.returns[0].strip.output, Output::Master);
    p.apply(Edit::RemoveReturn { id: ReturnId(40) }).unwrap();
    strip.sends.push(send_to(ReturnId(7), 0.0));
    assert!(matches!(
        fails_on(&mut p, with_return(strip)),
        EditError::Invalid(_)
    ));
}

#[test]
fn return_slot_and_id_conflicts() {
    let mut p = base();
    let add = |id, slot| Edit::AddReturn {
        index: 0,
        ret: ReturnModel {
            id: ReturnId(id),
            slot: Slot(slot),
            ..ReturnModel::default()
        },
    };
    assert!(matches!(
        fails_on(&mut p, add(7, 1)),
        EditError::Duplicate(_)
    ));
    assert!(matches!(
        fails_on(&mut p, add(50, 0)),
        EditError::Duplicate(_)
    ));
    assert!(matches!(
        fails_on(&mut p, add(50, 8)),
        EditError::Invalid(_)
    ));
}

#[test]
fn return_name_has_no_op() {
    let mut p = base();
    let (inverse, dirty) = p
        .apply(Edit::SetReturnName {
            id: ReturnId(7),
            name: "Hall".into(),
        })
        .unwrap();
    assert!(dirty.mixer && dirty.mixer_ops.is_empty());
    assert_eq!(p.mixer.returns[0].name, "Hall");
    p.apply(inverse).unwrap();
    assert_eq!(p.mixer.returns[0].name, "Verb");
    assert!(matches!(
        fails_on(
            &mut p,
            Edit::SetReturnName {
                id: ReturnId(1),
                name: String::new()
            }
        ),
        EditError::Missing(_)
    ));
}

#[test]
fn pan_law_and_limiter() {
    let law = ops_of(
        &[],
        Edit::SetPanLaw {
            law: PanLaw::Minus6dB,
        },
    );
    let limiter = ops_of(
        &[],
        Edit::SetMasterLimiter {
            limiter: LimiterModel {
                ceiling_db: -50.0,
                release_ms: 10.0,
            },
        },
    );
    assert_eq!(
        [law, limiter],
        [
            vec![MixerOp::PanLaw(PanLaw::Minus6dB)],
            vec![MixerOp::Limiter(LimiterModel {
                ceiling_db: -24.0,
                release_ms: 10.0
            })],
        ]
    );
}

#[test]
fn set_insert_sidechain_cycle_is_rejected_and_project_unchanged() {
    let mut p = base();
    p.apply(add_insert(T5, 0, insert(EffectKind::Compressor)))
        .unwrap();
    p.apply(add_insert(T6, 0, keyed(TrackId(5)))).unwrap();
    let cycle = Edit::SetInsertSidechain {
        target: T5,
        index: 0,
        sidechain: Some(SidechainModel {
            track: TrackId(6),
            ..SidechainModel::default()
        }),
    };
    let e = fails_on(&mut p, cycle);
    assert!(e.to_string().contains("cycle"), "{e}");
    let own = Edit::SetInsertSidechain {
        target: T5,
        index: 0,
        sidechain: Some(SidechainModel {
            track: TrackId(5),
            ..SidechainModel::default()
        }),
    };
    assert!(matches!(fails_on(&mut p, own), EditError::Invalid(_)));
}

#[test]
fn keyed_insert_edits_need_an_accepting_kind_and_a_source() {
    let mut p = base();
    let mut eq = insert(EffectKind::Eq);
    eq.sidechain = keyed(TrackId(6)).sidechain;
    for bad in [eq, keyed(TrackId(99))] {
        let e = fails_on(&mut p, add_insert(T5, 0, bad));
        assert!(matches!(e, EditError::Invalid(_)));
    }
    p.apply(add_insert(T5, 0, keyed(TrackId(6)))).unwrap();
}

#[test]
fn add_track_with_sidechain_to_missing_track_rejected() {
    let mut p = base();
    let mut t = track(TrackId(9), Slot(2), PatchId(1));
    t.strip.inserts.push(keyed(TrackId(99)));
    let e = fails_on(&mut p, Edit::AddTrack { index: 0, track: t });
    assert!(matches!(e, EditError::Invalid(_)));
}

#[test]
fn group_rolls_back_a_cycle() {
    let mut p = base();
    p.apply(add_insert(T5, 0, insert(EffectKind::Compressor)))
        .unwrap();
    p.apply(add_insert(T6, 0, keyed(TrackId(5)))).unwrap();
    let group = Edit::Group(vec![
        Edit::SetStripParam {
            target: T5,
            param: StripParam::Pan,
            value: 0.5,
        },
        Edit::SetInsertSidechain {
            target: T5,
            index: 0,
            sidechain: Some(SidechainModel {
                track: TrackId(6),
                ..SidechainModel::default()
            }),
        },
    ]);
    let e = fails_on(&mut p, group);
    assert!(e.to_string().contains("cycle"), "{e}");
}

#[test]
fn undo_of_remove_insert_restores_position_and_params() {
    let mut p = base();
    let mut eq = insert(EffectKind::Eq);
    eq.params.insert("hp_hz".into(), 150.0);
    eq.bypass = true;
    p.apply(add_insert(R7, 0, insert(EffectKind::Filter)))
        .unwrap();
    p.apply(add_insert(R7, 1, eq)).unwrap();
    p.apply(add_insert(R7, 2, insert(EffectKind::Drive)))
        .unwrap();
    let before = p.clone();
    let (inverse, _) = p
        .apply(Edit::RemoveInsert {
            target: R7,
            index: 1,
        })
        .unwrap();
    assert_eq!(p.mixer.returns[0].strip.inserts.len(), 2);
    let (_, dirty) = p.apply(inverse).unwrap();
    assert_eq!(p, before);
    assert!(matches!(
        dirty.mixer_ops[..],
        [MixerOp::InsertAdded { index: 1, .. }]
    ));
}

#[test]
fn existing_edits_emit_mixer_ops() {
    let mut p = base();
    let (inv, dirty) = p
        .apply(Edit::AddTrack {
            index: 2,
            track: track(TrackId(9), Slot(2), PatchId(1)),
        })
        .unwrap();
    let [MixerOp::TrackAdded(snap)] = &dirty.mixer_ops[..] else {
        panic!("expected TrackAdded, got {:?}", dirty.mixer_ops);
    };
    assert_eq!(
        (snap.id, snap.slot, snap.return_slots.clone()),
        (T9, Slot(2), vec![(ReturnId(7), Slot(0))])
    );
    let (_, dirty) = p.apply(inv).unwrap();
    assert_eq!(dirty.mixer_ops, [MixerOp::TrackRemoved { slot: Slot(2) }]);
    let (_, dirty) = p
        .apply(Edit::SetTrackProps {
            id: TrackId(5),
            name: "A".into(),
            color: 0,
            instrument: InstrumentRef::Synth(PatchId(2)),
            armed: false,
        })
        .unwrap();
    let instrument = InstrumentSnapshot::Synth {
        id: PatchId(2),
        patch: p.patch(PatchId(2)).cloned(),
    };
    let changed = MixerOp::InstrumentChanged {
        track: TrackId(5),
        slot: Slot(0),
        instrument,
        rebuild: false,
    };
    assert_eq!(dirty.mixer_ops, [changed]);
}

const T9: StripId = StripId::Track(TrackId(9));

#[test]
fn set_strip_and_set_mixer_emit_snapshots() {
    let mut p = base();
    let strip = StripModel {
        fader_db: -4.0,
        ..StripModel::default()
    };
    let (_, dirty) = p
        .apply(Edit::SetStrip {
            track: TrackId(6),
            strip,
        })
        .unwrap();
    let [MixerOp::ResyncStrip(snap)] = &dirty.mixer_ops[..] else {
        panic!("expected ResyncStrip");
    };
    assert_eq!((snap.id, snap.strip.fader_db), (T6, -4.0));
    let mut mixer = p.mixer.clone();
    mixer.pan_law = PanLaw::Zero;
    let (_, dirty) = p.apply(Edit::SetMixer { mixer }).unwrap();
    let [MixerOp::ResyncMixer(snap)] = &dirty.mixer_ops[..] else {
        panic!("expected ResyncMixer");
    };
    assert_eq!(
        (snap.pan_law, snap.tracks.len(), snap.returns.len()),
        (PanLaw::Zero, 2, 1)
    );
    assert_eq!(snap, &Box::new(p.mixer_snapshot()));
}

#[test]
fn group_ops_are_in_order() {
    let mut p = base();
    let (inverse, dirty) = p
        .apply(Edit::Group(vec![
            Edit::SetStripFlag {
                target: T5,
                flag: StripFlag::Mute,
                value: true,
            },
            Edit::SetPanLaw { law: PanLaw::Zero },
        ]))
        .unwrap();
    assert!(matches!(
        dirty.mixer_ops[..],
        [MixerOp::Flag { .. }, MixerOp::PanLaw(PanLaw::Zero)]
    ));
    let (_, undo) = p.apply(inverse).unwrap();
    assert!(matches!(
        undo.mixer_ops[..],
        [MixerOp::PanLaw(_), MixerOp::Flag { value: false, .. }]
    ));
}

#[test]
fn strips_and_mixer_respect_the_insert_limit() {
    let mut p = base();
    let strip = StripModel {
        inserts: vec![insert(EffectKind::Eq); MAX_INSERTS + 1],
        ..StripModel::default()
    };
    let e = fails_on(
        &mut p,
        Edit::SetStrip {
            track: TrackId(5),
            strip,
        },
    );
    assert!(matches!(e, EditError::Invalid(_)));
}
