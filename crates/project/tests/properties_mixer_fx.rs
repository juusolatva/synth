//! Property tests for the compound mixer edits the UI builds (M12): delete a
//! key source with its keys cleared, delete a return with its sends, and the
//! save/load round trip with every effect kind. Each property is "apply, then
//! the inverse restores the project". `properties.rs` is not extended.

mod common;

use proptest::prelude::*;

use common::fx::{KEYS, insert_from};
use common::{same_score, scaffold, slots};
use project::compile::compile_all;
use project::ids::{ReturnId, Slot, StripId, TrackId};
use project::model::{
    EffectKind, InsertModel, InstrumentRef, Project, ReturnModel, SendModel, SidechainModel, Tap,
    Track,
};
use project::{Edit, project_from_ron, project_to_ron};

const SR: u32 = 48_000;

/// The scaffold plus `n - 1` more tracks (ids and slots from the allocators).
fn with_tracks(n: usize) -> Project {
    let mut p = scaffold();
    let InstrumentRef::Synth(patch) = p.tracks[0].instrument;
    for i in 1..n {
        let id = TrackId(p.alloc_id());
        let slot = p.free_slot().unwrap();
        let track = Track {
            id,
            name: format!("T{i}"),
            instrument: InstrumentRef::Synth(patch),
            slot,
            ..Track::default()
        };
        p.apply(Edit::AddTrack { index: i, track }).unwrap();
    }
    p
}

fn keyed(source: TrackId, tap: Tap) -> InsertModel {
    InsertModel {
        kind: EffectKind::Compressor,
        sidechain: Some(SidechainModel { track: source, tap }),
        ..InsertModel::default()
    }
}

/// One keyed compressor on a strip other than the source: `which` picks the
/// strip (a track other than the source, a return, or the master).
type KeySeed = (usize, bool);

fn add_return(p: &mut Project, name: &str) -> ReturnId {
    let id = ReturnId(p.alloc_id());
    let slot = p.free_return_slot().expect("a free return slot");
    let ret = ReturnModel {
        id,
        name: name.into(),
        slot,
        ..ReturnModel::default()
    };
    p.apply(Edit::AddReturn {
        index: p.mixer.returns.len(),
        ret,
    })
    .unwrap();
    id
}

/// Puts a compressor keyed by `source` on the strip chosen by each seed.
fn key_strips(p: &mut Project, source: TrackId, seeds: &[KeySeed]) {
    let others: Vec<StripId> = p
        .tracks
        .iter()
        .map(|t| StripId::Track(t.id))
        .filter(|s| *s != StripId::Track(source))
        .chain(p.mixer.returns.iter().map(|r| StripId::Return(r.id)))
        .chain(std::iter::once(StripId::Master))
        .collect();
    for &(which, pre) in seeds {
        let target = others[which % others.len()];
        let tap = if pre { Tap::PreFader } else { Tap::PostFader };
        let index = match target {
            StripId::Track(t) => p
                .tracks
                .iter()
                .find(|x| x.id == t)
                .unwrap()
                .strip
                .inserts
                .len(),
            StripId::Return(r) => p
                .mixer
                .returns
                .iter()
                .find(|x| x.id == r)
                .unwrap()
                .strip
                .inserts
                .len(),
            StripId::Master => p.mixer.master.inserts.len(),
        };
        if index >= 8 {
            continue;
        }
        let edit = Edit::AddInsert {
            target,
            index,
            insert: keyed(source, tap),
        };
        p.apply(edit).unwrap();
    }
}

/// The edit the UI builds to delete a key source: clear every key, then remove.
fn delete_with_keys(p: &Project, id: TrackId) -> Edit {
    let mut edits: Vec<Edit> = p
        .sidechain_users(id)
        .into_iter()
        .map(|(target, index)| Edit::SetInsertSidechain {
            target,
            index,
            sidechain: None,
        })
        .collect();
    edits.push(Edit::RemoveTrack { id });
    Edit::Group(edits)
}

fn return_slots(p: &Project) -> Vec<(ReturnId, Slot)> {
    p.mixer.returns.iter().map(|r| (r.id, r.slot)).collect()
}

/// The edit the UI builds to delete a return: remove every send to it, then it.
fn delete_return_with_sends(p: &Project, id: ReturnId) -> Edit {
    let mut edits: Vec<Edit> = p
        .tracks
        .iter()
        .filter_map(|t| {
            let index = t.strip.sends.iter().position(|s| s.to == id)?;
            Some(Edit::RemoveSend { track: t.id, index })
        })
        .collect();
    edits.push(Edit::RemoveReturn { id });
    Edit::Group(edits)
}

/// A project with 2-5 tracks, 0-3 returns, and a source (the first track)
/// keyed by `seeds`; the source itself has no key, so there is no cycle.
fn keyed_project(tracks: usize, returns: usize, seeds: &[KeySeed]) -> (Project, TrackId) {
    let mut p = with_tracks(tracks);
    for i in 0..returns {
        add_return(&mut p, &format!("R{i}"));
    }
    let source = p.tracks[0].id;
    key_strips(&mut p, source, seeds);
    (p, source)
}

/// A project with `returns` returns and, per track, a mask saying which
/// returns it sends to (levels from the mask too).
fn send_project(returns: usize, masks: &[u8]) -> Project {
    let mut p = with_tracks(masks.len());
    let ids: Vec<ReturnId> = (0..returns)
        .map(|i| add_return(&mut p, &format!("R{i}")))
        .collect();
    for (ti, mask) in masks.iter().enumerate() {
        let track = p.tracks[ti].id;
        for (ri, to) in ids.iter().enumerate() {
            if mask >> ri & 1 == 0 {
                continue;
            }
            let index = p.tracks[ti].strip.sends.len();
            let level_db = -3.0 * (ri as f32 + 1.0);
            let send = SendModel {
                to: *to,
                level_db,
                pre_fader: ri % 2 == 1,
            };
            p.apply(Edit::AddSend { track, index, send }).unwrap();
        }
    }
    p
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 96,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Deleting a key source with its keys cleared is one edit, and its inverse
    /// restores the project, the slots and the compiled score; without the
    /// clearing the plain removal is refused whenever the source is keyed.
    #[test]
    fn prop_delete_source_with_keys_group_inverse(
        tracks in 2usize..6,
        returns in 0usize..4,
        seeds in prop::collection::vec((any::<usize>(), any::<bool>()), 0..8),
    ) {
        let (mut p, source) = keyed_project(tracks, returns, &seeds);
        let before = p.clone();
        let want_users = p.sidechain_users(source).len();
        prop_assert!(want_users <= seeds.len());
        if want_users > 0 {
            let refused = p.apply(Edit::RemoveTrack { id: source });
            prop_assert!(refused.is_err());
            prop_assert_eq!(&p, &before);
        }
        let edit = delete_with_keys(&p, source);
        let (inverse, dirty) = p.apply(edit).unwrap();
        prop_assert!(dirty.mixer);
        prop_assert!(p.tracks.iter().all(|t| t.id != source));
        prop_assert!(p.sidechain_users(source).is_empty());
        prop_assert!(compile_all(&p, SR).tracks.len() == compile_all(&before, SR).tracks.len());
        p.apply(inverse).unwrap();
        prop_assert_eq!(&p, &before);
        prop_assert_eq!(slots(&p), slots(&before));
        prop_assert_eq!(p.sidechain_users(source).len(), want_users);
        prop_assert!(same_score(&compile_all(&p, SR), &compile_all(&before, SR)));
    }

    /// Deleting a return removes its sends in the same edit; the inverse
    /// re-adds the return first (so the sends find it) and restores every
    /// return's slot, which project equality ignores.
    #[test]
    fn prop_delete_return_with_sends_group_inverse(
        returns in 1usize..=8,
        masks in prop::collection::vec(any::<u8>(), 1..5),
        pick in any::<usize>(),
    ) {
        let mut p = send_project(returns, &masks);
        let before = p.clone();
        let slots_before = return_slots(&p);
        let id = p.mixer.returns[pick % returns].id;
        let used = p.tracks.iter().any(|t| t.strip.sends.iter().any(|s| s.to == id));
        if used {
            let refused = p.apply(Edit::RemoveReturn { id });
            prop_assert!(refused.is_err());
            prop_assert_eq!(&p, &before);
        }
        let edit = delete_return_with_sends(&p, id);
        let (inverse, _) = p.apply(edit).unwrap();
        prop_assert!(p.mixer.returns.iter().all(|r| r.id != id));
        prop_assert!(p.tracks.iter().all(|t| t.strip.sends.iter().all(|s| s.to != id)));
        prop_assert!(p.free_return_slot().is_some());
        p.apply(inverse).unwrap();
        prop_assert_eq!(&p, &before);
        prop_assert_eq!(return_slots(&p), slots_before);
        prop_assert_eq!(slots(&p), slots(&before));
    }

    /// Every effect kind, with real keys, on a track, a return and the master
    /// (and keyed compressors), saves and loads back equal, byte-identically.
    #[test]
    fn prop_all_kinds_save_load_roundtrip(seeds in prop::collection::vec(any::<u32>(), 6..18)) {
        let (mut p, source) = keyed_project(3, 1, &[(0, false)]);
        let kinds: Vec<EffectKind> = KEYS.iter().map(|(k, _)| *k).collect();
        let strips = [
            StripId::Track(p.tracks[1].id),
            StripId::Return(p.mixer.returns[0].id),
            StripId::Master,
        ];
        for (i, seed) in seeds.iter().enumerate() {
            let target = strips[i % strips.len()];
            let kind = kinds[(*seed as usize + i) % kinds.len()];
            let mut insert = insert_from(kind, *seed);
            if kind == EffectKind::Compressor && i % 2 == 0 {
                insert.sidechain = Some(SidechainModel { track: source, tap: Tap::PreFader });
            }
            let index = match target {
                StripId::Track(_) => p.tracks[1].strip.inserts.len(),
                StripId::Return(_) => p.mixer.returns[0].strip.inserts.len(),
                StripId::Master => p.mixer.master.inserts.len(),
            };
            if index < 8 {
                p.apply(Edit::AddInsert { target, index, insert }).unwrap();
            }
        }
        let text = project_to_ron(&p);
        let q = project_from_ron(&text).expect("a project with real effects loads");
        prop_assert_eq!(&q, &p);
        prop_assert_eq!(project_to_ron(&q), text);
        prop_assert!(same_score(&compile_all(&q, SR), &compile_all(&p, SR)));
    }
}
