//! `History` gestures: one undo step per pointer drag (PLAN.md 4.4).

mod common;

use common::*;

use project::ids::{PatchId, TrackId};
use project::model::{InstrumentRef, Project};
use project::{Edit, History};

/// Renames track 5 through the history.
fn rename(p: &mut Project, h: &mut History, name: &str, (key, t): (Option<u64>, u64)) {
    p.edit(
        h,
        &format!("rename {name}"),
        Edit::SetTrackProps {
            id: TrackId(5),
            name: name.into(),
            color: 0,
            instrument: InstrumentRef::Synth(PatchId(1)),
            armed: false,
        },
        key,
        t,
    )
    .unwrap();
}

#[test]
fn gesture_merges_regardless_of_time_and_key() {
    let mut p = base();
    let mut h = History::new();
    h.begin_gesture(1);
    rename(&mut p, &mut h, "a", (Some(7), 0));
    rename(&mut p, &mut h, "b", (None, 10_000));
    rename(&mut p, &mut h, "c", (Some(9), 20_000));
    h.end_gesture();
    assert_eq!(h.undo_len(), 1);
    assert_eq!(h.undo_label(), Some("rename a"), "the first push labels it");
    h.undo(&mut p).unwrap().unwrap();
    assert_eq!(p.tracks[0].name, base().tracks[0].name);
    h.redo(&mut p).unwrap().unwrap();
    assert_eq!(p.tracks[0].name, "c");
}

#[test]
fn gesture_seals_lazily_nudge_click_nudge_is_one_step() {
    let mut p = base();
    let mut h = History::new();
    rename(&mut p, &mut h, "n1", (Some(5), 0));
    // A press without movement: a gesture opens and closes with no push.
    h.begin_gesture(1);
    h.end_gesture();
    rename(&mut p, &mut h, "n2", (Some(5), 100));
    assert_eq!(h.undo_len(), 1, "the bare click split nothing");
    // A gesture that pushes seals what came before and what it made.
    h.begin_gesture(2);
    rename(&mut p, &mut h, "g", (Some(5), 200));
    h.end_gesture();
    rename(&mut p, &mut h, "n3", (Some(5), 250));
    assert_eq!(h.undo_len(), 3);
}

#[test]
fn gesture_without_push_keeps_redo() {
    let mut p = base();
    let mut h = History::new();
    rename(&mut p, &mut h, "a", (None, 0));
    h.undo(&mut p).unwrap().unwrap();
    h.begin_gesture(1);
    assert!(h.can_redo(), "opening the gesture keeps redo");
    assert_eq!(h.rollback_gesture(&mut p), Ok(None));
    assert!(h.can_redo() && !h.gesture_open());
    h.begin_gesture(2);
    h.end_gesture();
    assert!(h.can_redo());
}

#[test]
fn rollback_restores_redo_and_project() {
    let mut p = base();
    let mut h = History::new();
    rename(&mut p, &mut h, "a", (None, 0));
    rename(&mut p, &mut h, "b", (None, 10_000));
    h.undo(&mut p).unwrap().unwrap();
    let before = p.clone();
    h.begin_gesture(1);
    rename(&mut p, &mut h, "x", (None, 20_000));
    rename(&mut p, &mut h, "y", (None, 20_010));
    assert!(!h.can_redo(), "the first push set redo aside");
    let dirty = h.rollback_gesture(&mut p).unwrap();
    assert!(dirty.is_some_and(|d| d.tracks.contains(&TrackId(5))));
    assert_eq!(p, before);
    assert_eq!((h.undo_len(), h.redo_label()), (1, Some("rename b")));
    h.redo(&mut p).unwrap().unwrap();
    assert_eq!(p.tracks[0].name, "b");
}

#[test]
fn gesture_cleared_by_clear() {
    let mut h = History::new();
    h.begin_gesture(1);
    h.clear();
    assert!(!h.gesture_open());
    h.begin_gesture(2);
}

#[test]
fn gesture_first_push_survives_limit_eviction() {
    let mut p = base();
    let mut h = History::new();
    for i in 0..project::history::HISTORY_LIMIT {
        rename(&mut p, &mut h, &format!("n{i}"), (None, i as u64));
    }
    h.begin_gesture(1);
    rename(&mut p, &mut h, "g1", (None, 0));
    rename(&mut p, &mut h, "g2", (None, 0));
    h.end_gesture();
    assert_eq!(h.undo_len(), project::history::HISTORY_LIMIT);
    assert_eq!(h.undo_label(), Some("rename g1"));
    h.undo(&mut p).unwrap().unwrap();
    assert_eq!(p.tracks[0].name, "n499");
}

/// A history filled to the limit, named `n0..`.
fn full_history() -> (Project, History) {
    let mut p = base();
    let mut h = History::new();
    for i in 0..project::history::HISTORY_LIMIT {
        rename(&mut p, &mut h, &format!("n{i}"), (None, i as u64));
    }
    (p, h)
}

#[test]
fn rollback_on_full_history_keeps_the_oldest_step() {
    let (mut p, mut h) = full_history();
    let before = p.clone();
    h.begin_gesture(1);
    rename(&mut p, &mut h, "g1", (None, 0));
    rename(&mut p, &mut h, "g2", (None, 0));
    h.rollback_gesture(&mut p).unwrap();
    assert_eq!(p, before);
    assert_eq!(h.undo_len(), project::history::HISTORY_LIMIT);
    for _ in 0..project::history::HISTORY_LIMIT {
        h.undo(&mut p).unwrap().unwrap();
    }
    assert_eq!(p.tracks[0].name, base().tracks[0].name, "n0 was kept");
    assert_eq!(h.undo_len(), 0);
}

#[test]
fn commit_on_full_history_evicts_exactly_one() {
    let (mut p, mut h) = full_history();
    h.begin_gesture(1);
    rename(&mut p, &mut h, "g1", (None, 0));
    rename(&mut p, &mut h, "g2", (None, 0));
    h.end_gesture();
    assert_eq!(h.undo_len(), project::history::HISTORY_LIMIT);
    for _ in 0..project::history::HISTORY_LIMIT {
        h.undo(&mut p).unwrap().unwrap();
    }
    assert_eq!(p.tracks[0].name, "n0", "only n0's step was evicted");
}

mod props {
    use proptest::prelude::*;

    use super::*;

    /// A rename in a gesture: name, coalesce key and time.
    fn pushes() -> impl Strategy<Value = Vec<(u8, Option<u64>, u64)>> {
        prop::collection::vec((0..8u8, prop::option::of(0..3u64), 0..5_000u64), 1..12)
    }

    proptest! {
        #[test]
        fn prop_gesture_undo_restores_project(
            before in pushes(),
            gesture in pushes(),
            undone in 0..3usize,
            commit in any::<bool>(),
        ) {
            let mut p = base();
            let mut h = History::new();
            for (n, key, t) in &before {
                rename(&mut p, &mut h, &format!("b{n}"), (*key, *t));
            }
            for _ in 0..undone {
                let _ = h.undo(&mut p);
            }
            let (start, depth, redo) = (p.clone(), h.undo_len(), h.redo_label().map(str::to_owned));
            h.begin_gesture(1);
            for (n, key, t) in &gesture {
                rename(&mut p, &mut h, &format!("g{n}"), (*key, *t));
            }
            if commit {
                h.end_gesture();
                prop_assert_eq!(h.undo_len(), depth + 1, "every push merged into one step");
                h.undo(&mut p).unwrap().unwrap();
                prop_assert_eq!(&p, &start, "one undo undoes the whole gesture");
            } else {
                h.rollback_gesture(&mut p).unwrap();
                prop_assert_eq!(&p, &start);
                prop_assert_eq!(h.undo_len(), depth);
                prop_assert_eq!(h.redo_label().map(str::to_owned), redo);
            }
        }
    }
}
