//! Property tests for instrument channels (M13b): random channel edits mixed
//! with kit and synth switches and return removal. Inverses, undo and redo,
//! the file, and a shadow of the channel strips replayed from the mixer ops.

mod common;

use std::collections::BTreeMap;

use proptest::prelude::*;

use common::{insert, send_to, slots};
use project::dirty::{MixerOp, StripFlag, StripParam};
use project::ids::{KitId, PatchId, ReturnId, SYNTH_SUB, StripId, TrackId};
use project::model::{
    EffectKind, InstrumentRef, KitSpec, PadSource, PadSpec, Project, ReturnModel, StripModel,
};
use project::{Edit, History, project_from_ron, project_to_ron};

/// The channel strips of the engine: `(track slot, sub)`.
type Subs = BTreeMap<(u8, u8), StripModel>;

/// `common::base` plus a kit whose pads play patches 1 and 2 (so a patch is
/// shared by a synth track and a pad), and a second return.
fn scaffold() -> Project {
    let mut p = common::base();
    let pads = [(36, 1), (38, 2), (40, 2)].map(|(note, patch)| PadSpec {
        note,
        source: PadSource::Patch(PatchId(patch)),
        ..PadSpec::default()
    });
    let kit = KitSpec {
        id: KitId(p.alloc_id()),
        name: "Kit".into(),
        pads: pads.to_vec(),
    };
    p.apply(Edit::AddKit { kit }).unwrap();
    let ret = ReturnModel {
        id: ReturnId(p.alloc_id()),
        name: "Echo".into(),
        slot: p.free_return_slot().unwrap(),
        ..ReturnModel::default()
    };
    p.apply(Edit::AddReturn { index: 1, ret }).unwrap();
    p
}

#[derive(Debug, Clone, Copy)]
struct Seed {
    kind: u8,
    a: u8,
    b: u8,
}

fn seeds() -> impl Strategy<Value = Vec<Seed>> {
    let seed = (any::<u8>(), any::<u8>(), any::<u8>()).prop_map(|(kind, a, b)| Seed { kind, a, b });
    prop::collection::vec(seed, 1..50)
}

fn pick<T>(items: &[T], at: u8) -> Option<&T> {
    items.get(usize::from(at) % items.len().max(1))
}

/// An edit on the channel of patch 1 or 2.
fn channel_edit(p: &Project, s: Seed) -> Edit {
    let patch = PatchId(1 + u32::from(s.a % 2));
    let target = StripId::Channel(patch);
    let strip = p.channels.get(&patch);
    let inserts = strip.map_or(0, |x| x.inserts.len());
    let sends = strip.map_or(0, |x| x.sends.len());
    let index = usize::from(s.b) % (inserts + 1);
    let at = usize::from(s.b) % (sends + 1);
    let returns: Vec<ReturnId> = p.mixer.returns.iter().map(|r| r.id).collect();
    let known = strip.and_then(|x| pick(&x.sends, s.b)).map(|x| x.to);
    let to = pick(&returns, s.b).copied().unwrap_or(ReturnId(999));
    // Small ranges, so that values often return to the default.
    let db = -f32::from(s.b % 3);
    match s.kind % 10 {
        0 => Edit::SetStripParam {
            target,
            param: if s.b & 1 == 0 {
                StripParam::FaderDb
            } else {
                StripParam::Pan
            },
            value: if s.b & 2 == 0 { 0.0 } else { 0.5 },
        },
        1 => Edit::SetStripFlag {
            target,
            flag: StripFlag::Mute,
            value: s.b & 1 == 0,
        },
        2 => Edit::AddInsert {
            target,
            index,
            insert: insert(EffectKind::Delay),
        },
        3 => Edit::RemoveInsert { target, index },
        4 => Edit::MoveInsert {
            target,
            from: index,
            to: usize::from(s.a / 2) % 4,
        },
        5 => Edit::SetInsertParam {
            target,
            index,
            key: "k".into(),
            value: (s.b & 4 == 0).then_some(db),
        },
        6 => Edit::SetInsertBypass {
            target,
            index,
            bypass: s.b & 4 == 0,
        },
        7 => Edit::AddSend {
            target,
            index: at,
            send: send_to(to, db),
        },
        8 => Edit::RemoveSend { target, index: at },
        _ => Edit::SetSend {
            target,
            index: at,
            send: send_to(known.unwrap_or(to), db),
        },
    }
}

/// Gives a track the kit or one of the two synths.
fn switch_edit(p: &Project, s: Seed) -> Edit {
    let track = pick(&p.tracks, s.a).expect("base has tracks");
    let instrument = match s.b % 3 {
        0 => InstrumentRef::DrumKit(p.drum_kits[0].id),
        n => InstrumentRef::Synth(PatchId(u32::from(n))),
    };
    Edit::SetTrackProps {
        id: track.id,
        name: track.name.clone(),
        color: track.color,
        instrument,
        armed: track.armed,
    }
}

/// The delete-return group of the UI, track sends aside (there are none).
fn delete_return(p: &Project, s: Seed) -> Edit {
    let Some(id) = pick(&p.mixer.returns, s.a).map(|r| r.id) else {
        return Edit::RemoveReturn { id: ReturnId(999) };
    };
    let mut edits = p.channel_send_removals(id);
    edits.push(Edit::RemoveReturn { id });
    Edit::Group(edits)
}

fn track_edit(p: &mut Project, s: Seed) -> Edit {
    let remove = s.b & 1 == 0 && p.tracks.len() > 1;
    if let Some(track) = pick(&p.tracks, s.a).filter(|_| remove) {
        return Edit::RemoveTrack { id: track.id };
    }
    let mut track = common::track(
        TrackId(p.alloc_id()),
        p.free_slot().expect("a free slot"),
        PatchId(1),
    );
    if s.b & 2 == 0 {
        track.instrument = InstrumentRef::DrumKit(p.drum_kits[0].id);
    }
    Edit::AddTrack { index: 0, track }
}

fn make_edit(p: &mut Project, s: Seed) -> Edit {
    match s.kind % 17 {
        0..=9 => channel_edit(p, s),
        10 | 11 => switch_edit(p, s),
        12 => delete_return(p, s),
        13 => track_edit(p, s),
        // The channel strips must not see a choke group.
        14 => common::choke_edit(p, (0, u32::from(s.a), 1), s.b % 10),
        _ => {
            let first = channel_edit(p, Seed { kind: s.a, ..s });
            let change = switch_edit(p, s);
            let last = channel_edit(p, Seed { kind: s.b, ..s });
            Edit::Group(vec![first, change, last])
        }
    }
}

/// The subs that play `patch` in `p`.
fn targets(p: &Project, patch: PatchId) -> Vec<(u8, u8)> {
    let mut out = Vec::new();
    for t in &p.tracks {
        for (pad, used) in p.played_patches(t.instrument) {
            if used == patch {
                out.push((t.slot.0, pad.unwrap_or(SYNTH_SUB)));
            }
        }
    }
    out
}

/// What the engine should hold for `p`, neutral strips left out.
fn expected(p: &Project) -> Subs {
    p.channels
        .iter()
        .flat_map(|(patch, strip)| {
            targets(p, *patch)
                .into_iter()
                .map(move |at| (at, strip.clone()))
        })
        .collect()
}

fn set_track(subs: &mut Subs, slot: u8, channels: &[(u8, StripModel)]) {
    subs.retain(|(s, _), _| *s != slot);
    subs.extend(channels.iter().map(|(sub, x)| ((slot, *sub), x.clone())));
}

/// A value op on one channel strip. As in the engine, a position the strip
/// does not have is ignored (a later op replaces that strip).
fn apply_value(strip: &mut StripModel, op: &MixerOp) {
    match op {
        MixerOp::Param { param, value, .. } => match param {
            StripParam::FaderDb => strip.fader_db = *value,
            StripParam::Pan => strip.pan = *value,
            StripParam::TrimDb => panic!("a channel has no trim"),
        },
        MixerOp::Flag { value, .. } => strip.mute = *value,
        MixerOp::SendSet { to, send, .. } => {
            strip.sends.retain(|s| s.to != *to);
            strip.sends.extend(*send);
        }
        _ => apply_insert(strip, op),
    }
}

fn apply_insert(strip: &mut StripModel, op: &MixerOp) {
    let list = &mut strip.inserts;
    let len = list.len();
    match op {
        MixerOp::InsertAdded { index, insert, .. } => {
            list.insert(usize::from(*index).min(len), insert.clone());
        }
        MixerOp::InsertRemoved { index, .. } if usize::from(*index) < len => {
            list.remove(usize::from(*index));
        }
        MixerOp::InsertMoved { from, to, .. } if usize::from(*from.max(to)) < len => {
            let ins = list.remove(usize::from(*from));
            list.insert(usize::from(*to), ins);
        }
        MixerOp::InsertParam {
            index, key, value, ..
        } => {
            if let Some(ins) = list.get_mut(usize::from(*index)) {
                match value {
                    Some(v) => ins.params.insert(key.clone(), *v),
                    None => ins.params.remove(key),
                };
            }
        }
        MixerOp::InsertBypass { index, value, .. } => {
            if let Some(ins) = list.get_mut(usize::from(*index)) {
                ins.bypass = *value;
            }
        }
        _ => {}
    }
}

/// The channel a value op writes to.
fn channel_target(op: &MixerOp) -> Option<PatchId> {
    let (MixerOp::Param { target, .. }
    | MixerOp::Flag { target, .. }
    | MixerOp::SendSet { target, .. }
    | MixerOp::InsertAdded { target, .. }
    | MixerOp::InsertRemoved { target, .. }
    | MixerOp::InsertMoved { target, .. }
    | MixerOp::InsertParam { target, .. }
    | MixerOp::InsertBypass { target, .. }) = op
    else {
        return None;
    };
    match target {
        StripId::Channel(patch) => Some(*patch),
        _ => None,
    }
}

/// Replays `ops` the way translation will: value and creation ops find their
/// subs in the end-state project, structure ops carry theirs.
fn replay(subs: &mut Subs, after: &Project, ops: &[MixerOp]) {
    for op in ops {
        match op {
            MixerOp::ChannelCreated { patch } => {
                for at in targets(after, *patch) {
                    subs.insert(at, StripModel::default());
                }
            }
            MixerOp::InstrumentChanged { slot, channels, .. } => {
                set_track(subs, slot.0, channels);
            }
            MixerOp::TrackAdded(s) | MixerOp::ResyncStrip(s) => {
                set_track(subs, s.slot.0, &s.channels);
            }
            MixerOp::TrackRemoved { slot } => set_track(subs, slot.0, &[]),
            _ => replay_value(subs, after, op),
        }
    }
}

/// A value op, on every sub that plays its channel's patch.
fn replay_value(subs: &mut Subs, after: &Project, op: &MixerOp) {
    let Some(patch) = channel_target(op) else {
        return;
    };
    for at in targets(after, patch) {
        if let Some(strip) = subs.get_mut(&at) {
            apply_value(strip, op);
        }
    }
}

/// Without neutral strips, and with sends in one order.
fn normalized(subs: &Subs) -> Subs {
    let mut out = subs.clone();
    out.values_mut().for_each(|s| s.sends.sort_by_key(|x| x.to));
    out.retain(|_, s| *s != StripModel::default());
    out
}

fn check(p: &Project) -> Result<(), TestCaseError> {
    let neutral = StripModel::default();
    prop_assert!(p.channels.values().all(|s| *s != neutral));
    let loaded = project_from_ron(&project_to_ron(p));
    prop_assert!(loaded.is_ok(), "{loaded:?}");
    prop_assert_eq!(&loaded.unwrap(), p);
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 256,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Apply then inverse restores the project, a failed edit changes nothing,
    /// and the ops of both replay to the channel strips of the result.
    #[test]
    fn channel_edits_invert_and_their_ops_are_complete(seeds in seeds()) {
        let mut p = scaffold();
        let mut subs = Subs::new();
        for s in seeds {
            let edit = make_edit(&mut p, s);
            let before = p.clone();
            let before_slots = slots(&p);
            let Ok((inverse, dirty)) = p.apply(edit.clone()) else {
                prop_assert_eq!(&p, &before);
                continue;
            };
            check(&p)?;
            replay(&mut subs, &p, &dirty.mixer_ops);
            prop_assert_eq!(normalized(&subs), normalized(&expected(&p)), "{:?}", edit);
            let after = p.clone();

            let (redo, undone) = p.apply(inverse).expect("an inverse always applies");
            prop_assert_eq!(&p, &before);
            prop_assert_eq!(slots(&p), before_slots);
            replay(&mut subs, &p, &undone.mixer_ops);
            prop_assert_eq!(normalized(&subs), normalized(&expected(&p)), "undo {:?}", edit);

            let (_, redone) = p.apply(redo).expect("a redo always applies");
            prop_assert_eq!(&p, &after);
            replay(&mut subs, &p, &redone.mixer_ops);
            prop_assert_eq!(normalized(&subs), normalized(&expected(&p)), "redo {:?}", edit);
        }
    }

    /// Undoing everything returns to the start, redoing everything to the end.
    #[test]
    fn channel_history_round_trips(seeds in seeds()) {
        let mut p = scaffold();
        let original = p.clone();
        let mut h = History::new();
        for (i, s) in seeds.into_iter().enumerate() {
            let edit = make_edit(&mut p, s);
            let _ = p.edit(&mut h, "op", edit, None, i as u64 * 1000);
        }
        let end = p.clone();
        while let Some(r) = h.undo(&mut p) {
            r.expect("undo works");
        }
        prop_assert_eq!(&p, &original);
        while let Some(r) = h.redo(&mut p) {
            r.expect("redo works");
        }
        prop_assert_eq!(&p, &end);
    }
}
