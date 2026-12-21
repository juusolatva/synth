//! Property tests for `Edit::SetPatchParam` (PLAN.md 4.4, 10): apply and
//! inverse, undo and redo against snapshots, and that the generator reaches
//! both the accepting and the refusing paths. `properties.rs` is not extended
//! (it is past the file-size limit and its edit kinds are numbered).

use proptest::prelude::*;

use project::dirty::MixerOp;
use project::ids::{PatchId, Slot, TrackId};
use project::model::{InstrumentRef, Project, Track};
use project::patch::PatchSpec;
use project::patch_param::{PATCH_PARAMS, PatchParamId};
use project::{Edit, EditError, History};

#[derive(Debug, Clone)]
struct Op {
    kind: u8,
    a: u32,
    b: u32,
    fsel: u8,
    fv: f32,
}

/// `SetPatchParam` twice as often as the others: the plain knob, a knob or
/// a patch that may not exist, a whole-patch replacement, an instrument swap.
const KINDS: u8 = 5;

fn ops(max: usize) -> impl Strategy<Value = Vec<Op>> {
    let op = (
        0..KINDS,
        any::<u32>(),
        any::<u32>(),
        any::<u8>(),
        -150.0f32..150.0,
    )
        .prop_map(|(kind, a, b, fsel, fv)| Op {
            kind,
            a,
            b,
            fsel,
            fv,
        });
    prop::collection::vec(op, 0..max)
}

/// Patches 1 (three oscillators), 2 (one oscillator) and 3 (three), tracks
/// on patches 1 and 3.
fn scaffold() -> Project {
    let mut p = Project::default();
    for (id, oscs) in [(1, 3), (2, 1), (3, 3)] {
        let mut patch = PatchSpec {
            id: PatchId(id),
            name: format!("P{id}"),
            ..PatchSpec::default()
        };
        patch.oscs.truncate(oscs);
        p.apply(Edit::AddPatch { patch }).expect("patch added");
    }
    for (id, slot, patch) in [(10, 0, 1), (11, 1, 3)] {
        p.apply(Edit::AddTrack {
            index: p.tracks.len(),
            track: Track {
                id: TrackId(id),
                slot: Slot(slot),
                instrument: InstrumentRef::Synth(PatchId(patch)),
                ..Track::default()
            },
        })
        .expect("track added");
    }
    p.next_id = 100;
    p
}

/// A value that is sometimes NaN, infinite or far out of range.
fn value(op: &Op) -> f32 {
    match op.fsel % 8 {
        0 => f32::NAN,
        1 => f32::INFINITY,
        2 => f32::NEG_INFINITY,
        3 => op.fv * 1000.0,
        4 => op.fv / 100.0,
        _ => op.fv / 10.0,
    }
}

fn param_id(op: &Op) -> PatchParamId {
    if op.b.is_multiple_of(16) {
        PatchParamId(0x7F00 + (op.b >> 8) as u16 % 0x40)
    } else {
        PATCH_PARAMS[op.b as usize % PATCH_PARAMS.len()].id
    }
}

fn patch_id(p: &Project, op: &Op) -> PatchId {
    if op.a.is_multiple_of(20) {
        PatchId(9999)
    } else {
        p.patches[op.a as usize % p.patches.len()].id
    }
}

fn make_edit(p: &Project, op: &Op) -> Edit {
    match op.kind {
        0..=2 => Edit::SetPatchParam {
            patch: patch_id(p, op),
            id: param_id(op),
            value: value(op),
        },
        3 => {
            let mut patch = p.patches[op.a as usize % p.patches.len()].clone();
            patch.name = format!("Renamed {}", op.b % 10);
            if op.b.is_multiple_of(3) {
                patch.oscs.truncate(1 + op.b as usize % 3);
            }
            Edit::SetPatch { patch }
        }
        _ => {
            let t = &p.tracks[op.a as usize % p.tracks.len()];
            let other = &p.patches[op.b as usize % p.patches.len()];
            Edit::SetTrackProps {
                id: t.id,
                name: t.name.clone(),
                color: t.color,
                instrument: InstrumentRef::Synth(other.id),
                armed: t.armed,
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Applying then applying the inverse restores the project exactly; a
    /// refused edit changes nothing; a knob marks an op and never `patches`.
    #[test]
    fn set_patch_param_apply_inverse_round_trip(seeds in ops(40)) {
        let mut p = scaffold();
        for op in &seeds {
            let edit = make_edit(&p, op);
            let before = p.clone();
            match p.apply(edit.clone()) {
                Ok((inverse, dirty)) => {
                    if let Edit::SetPatchParam { patch, id, .. } = edit {
                        prop_assert!(dirty.patches.is_empty());
                        let [MixerOp::PatchParam { patch: dp, id: di, value }] = &dirty.mixer_ops[..] else {
                            return Err(TestCaseError::fail("one PatchParam op"));
                        };
                        prop_assert_eq!((*dp, *di), (patch, id));
                        prop_assert_eq!(Some(*value), p.patches.iter().find(|x| x.id == patch).and_then(|x| x.get_param(id)));
                    }
                    let after = p.clone();
                    p.apply(inverse).expect("the inverse applies");
                    prop_assert_eq!(&p, &before);
                    p.apply(edit).expect("the edit applies again");
                    prop_assert_eq!(&p, &after);
                }
                Err(_) => prop_assert_eq!(&p, &before),
            }
        }
    }

    /// Undo and redo through a `History` (with coalescing keys on the knobs,
    /// so runs become single steps) pass through exactly the recorded states.
    #[test]
    fn set_patch_param_history_matches_snapshots(seeds in ops(40)) {
        let mut p = scaffold();
        let mut h = History::new();
        let mut snaps = vec![p.clone()];
        for (i, op) in seeds.iter().enumerate() {
            let edit = make_edit(&p, op);
            let key = match &edit {
                Edit::SetPatchParam { patch, id, .. } => Some(id.coalesce_key(*patch)),
                _ => None,
            };
            let now = i as u64 * 100;
            if p.edit(&mut h, "knob", edit, key, now).is_ok() {
                // A coalesced push merges into the previous step, so the state
                // before it is no longer a stop of the undo walk.
                if h.undo_len() + 1 == snaps.len() {
                    snaps.pop();
                }
                snaps.push(p.clone());
            }
        }
        let end = p.clone();
        let mut at = snaps.len() - 1;
        while at > 0 {
            h.undo(&mut p).expect("a step").expect("undo works");
            at -= 1;
            prop_assert_eq!(&p, &snaps[at]);
        }
        prop_assert!(!h.can_undo());
        while h.redo(&mut p).is_some() {}
        prop_assert_eq!(&p, &end);
    }
}

/// The generator is not vacuous: knob edits are accepted, refused as
/// `Missing` (no such patch) and refused as `Invalid` (unknown id or
/// missing oscillator).
#[test]
fn set_patch_param_exercised_ok_and_err() {
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 16) as u32
    };
    let (mut ok, mut missing, mut invalid) = (0u32, 0u32, 0u32);
    let p0 = scaffold();
    for _ in 0..2000 {
        let op = Op {
            kind: 0,
            a: next(),
            b: next(),
            fsel: next() as u8,
            fv: (next() % 3000) as f32 / 10.0 - 150.0,
        };
        let mut p = p0.clone();
        match p.apply(make_edit(&p0, &op)) {
            Ok(_) => ok += 1,
            Err(EditError::Missing(_)) => missing += 1,
            Err(EditError::Invalid(_)) => invalid += 1,
            Err(e) => panic!("unexpected {e}"),
        }
    }
    assert!(
        ok > 0 && missing > 0 && invalid > 0,
        "{ok} {missing} {invalid}"
    );
}
