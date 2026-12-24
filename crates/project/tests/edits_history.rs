//! `History`: undo, redo, coalescing and labels.

mod common;

use common::*;

use project::history::UNTIMED_KEYS;
use project::ids::{PatchId, TrackId};
use project::model::{InstrumentRef, Project};
use project::{Edit, History};

/// One rename pushed through the history.
struct Step<'a> {
    label: &'a str,
    name: &'a str,
    key: Option<u64>,
    t: u64,
}

impl<'a> Step<'a> {
    fn new(label: &'a str, name: &'a str, key: Option<u64>, t: u64) -> Self {
        Self {
            label,
            name,
            key,
            t,
        }
    }
}

fn hist_edit(p: &mut Project, h: &mut History, step: Step) {
    p.edit(
        h,
        step.label,
        Edit::SetTrackProps {
            id: TrackId(5),
            name: step.name.into(),
            color: 0,
            instrument: InstrumentRef::Synth(PatchId(1)),
            armed: false,
        },
        step.key,
        step.t,
    )
    .unwrap();
}

#[test]
fn history_undo_redo_and_labels() {
    let mut p = base();
    let mut h = History::new();
    assert!(!h.can_undo() && !h.can_redo());
    assert!(h.undo(&mut p).is_none() && h.redo(&mut p).is_none());
    hist_edit(&mut p, &mut h, Step::new("rename 1", "one", None, 0));
    hist_edit(&mut p, &mut h, Step::new("rename 2", "two", None, 10_000));
    assert_eq!(h.undo_label(), Some("rename 2"));
    let d = h.undo(&mut p).unwrap().unwrap();
    assert_eq!(d.tracks, set(&[TrackId(5)]));
    assert_eq!(p.tracks[0].name, "one");
    assert_eq!(
        (h.undo_label(), h.redo_label()),
        (Some("rename 1"), Some("rename 2"))
    );
    h.redo(&mut p).unwrap().unwrap();
    assert_eq!(p.tracks[0].name, "two");
    h.undo(&mut p).unwrap().unwrap();
    // A new edit clears redo.
    hist_edit(&mut p, &mut h, Step::new("rename 3", "three", None, 20_000));
    assert!(!h.can_redo());
    h.clear();
    assert!(!h.can_undo());
}

#[test]
fn failed_edit_is_not_recorded() {
    let mut p = base();
    let mut h = History::new();
    let r = p.edit(
        &mut h,
        "bad",
        Edit::RemoveTrack { id: TrackId(99) },
        None,
        0,
    );
    assert!(r.is_err());
    assert!(!h.can_undo());
}

#[test]
fn coalescing_merges_within_the_window_only() {
    let mut p = base();
    let before = p.clone();
    let mut h = History::new();
    // A drag: same key, each push 400 ms after the previous.
    for (i, n) in ["a", "b", "c", "d"].iter().enumerate() {
        hist_edit(
            &mut p,
            &mut h,
            Step::new("drag", n, Some(1), i as u64 * 400),
        );
    }
    assert_eq!(h.undo_len(), 1);
    // Another key, and the same key after a pause, start new steps.
    hist_edit(&mut p, &mut h, Step::new("other", "e", Some(2), 1300));
    hist_edit(&mut p, &mut h, Step::new("drag", "f", Some(2), 1300 + 501));
    assert_eq!(h.undo_len(), 3);
    hist_edit(&mut p, &mut h, Step::new("no key", "g", None, 1900));
    hist_edit(&mut p, &mut h, Step::new("no key", "h", None, 1900));
    assert_eq!(h.undo_len(), 5);
    while h.undo(&mut p).is_some() {}
    assert_eq!(p, before);
    while h.redo(&mut p).is_some() {}
    assert_eq!(p.tracks[0].name, "h");
}

#[test]
fn coalescing_exactly_at_the_window_edge_merges() {
    let mut p = base();
    let mut h = History::new();
    hist_edit(&mut p, &mut h, Step::new("drag", "a", Some(1), 1000));
    hist_edit(&mut p, &mut h, Step::new("drag", "b", Some(1), 1500));
    assert_eq!(h.undo_len(), 1);
    hist_edit(&mut p, &mut h, Step::new("drag", "c", Some(1), 2001));
    assert_eq!(h.undo_len(), 2);
}

#[test]
fn history_is_limited_to_500_steps() {
    let mut p = base();
    let mut h = History::new();
    for i in 0..520u64 {
        hist_edit(&mut p, &mut h, Step::new("step", &format!("n{i}"), None, i));
    }
    assert_eq!(h.undo_len(), 500);
    let mut steps = 0;
    while h.undo(&mut p).is_some() {
        steps += 1;
    }
    assert_eq!(steps, 500);
    // The oldest 20 steps are gone: the name is the one before step 20.
    assert_eq!(p.tracks[0].name, "n19");
}

/// A history holding one rename (undone first when `undone`) whose track is
/// then removed behind the history's back.
fn history_with_broken_entry(undone: bool) -> (Project, History) {
    let mut p = base();
    let mut h = History::new();
    hist_edit(&mut p, &mut h, Step::new("rename", "x", None, 0));
    if undone {
        h.undo(&mut p).unwrap().unwrap();
    }
    p.tracks.retain(|t| t.id != TrackId(5));
    (p, h)
}

#[test]
fn undo_that_cannot_apply_keeps_the_history() {
    let (mut p, mut h) = history_with_broken_entry(false);
    let r = h.undo(&mut p).expect("an entry exists");
    assert!(r.is_err());
    assert!(h.can_undo() && !h.can_redo());
}

#[test]
fn history_redo_of_a_coalesced_drag_lands_on_the_last_value() {
    let mut p = base();
    let mut h = History::new();
    hist_edit(&mut p, &mut h, Step::new("drag", "a", Some(1), 0));
    hist_edit(&mut p, &mut h, Step::new("drag", "b", Some(1), 100));
    hist_edit(&mut p, &mut h, Step::new("drag", "c", Some(1), 200));
    assert_eq!(h.undo_len(), 1);
    h.undo(&mut p).unwrap().unwrap();
    assert_eq!(p.tracks[0].name, "T5");
    h.redo(&mut p).unwrap().unwrap();
    assert_eq!(p.tracks[0].name, "c");
}

#[test]
fn history_clear_forgets_redo_too() {
    let mut p = base();
    let mut h = History::new();
    hist_edit(&mut p, &mut h, Step::new("one", "one", None, 0));
    hist_edit(&mut p, &mut h, Step::new("two", "two", None, 10_000));
    h.undo(&mut p).unwrap().unwrap();
    h.undo(&mut p).unwrap().unwrap();
    assert!(h.can_redo());
    h.clear();
    assert!(!h.can_redo() && !h.can_undo());
    assert_eq!(h.redo_label(), None);
}

#[test]
fn redo_label_is_the_most_recently_undone_step() {
    let mut p = base();
    let mut h = History::new();
    for (i, l) in ["s1", "s2", "s3"].iter().enumerate() {
        hist_edit(&mut p, &mut h, Step::new(l, l, None, i as u64 * 10_000));
    }
    for _ in 0..3 {
        h.undo(&mut p).unwrap().unwrap();
    }
    // The oldest step was undone last, so it is redone first.
    assert_eq!(h.redo_label(), Some("s1"));
    h.redo(&mut p).unwrap().unwrap();
    assert_eq!(h.redo_label(), Some("s2"));
    h.redo(&mut p).unwrap().unwrap();
    assert_eq!(h.redo_label(), Some("s3"));
}

#[test]
fn redo_that_cannot_apply_keeps_the_entry() {
    let (mut p, mut h) = history_with_broken_entry(true);
    let r = h.redo(&mut p).expect("an entry exists");
    assert!(r.is_err());
    assert!(h.can_redo());
    assert_eq!(h.redo_label(), Some("rename"));
}

#[test]
fn undo_and_redo_stop_the_step_below_from_absorbing_new_edits() {
    let mut p = base();
    let mut h = History::new();
    hist_edit(&mut p, &mut h, Step::new("vel", "a", Some(1), 0));
    hist_edit(&mut p, &mut h, Step::new("move", "b", Some(2), 100));
    h.undo(&mut p).unwrap().unwrap();
    hist_edit(&mut p, &mut h, Step::new("vel", "c", Some(1), 200));
    assert_eq!(h.undo_len(), 2, "a new step, not merged into the older one");
    h.undo(&mut p).unwrap().unwrap();
    assert_eq!(p.tracks[0].name, "a");
    h.redo(&mut p).unwrap().unwrap();
    hist_edit(&mut p, &mut h, Step::new("vel", "d", Some(1), 300));
    assert_eq!(h.undo_len(), 3, "redo does not reopen the step either");
}

#[test]
fn untimed_keys_merge_however_far_apart() {
    let mut p = base();
    let mut h = History::new();
    let key = Some(UNTIMED_KEYS | 1);
    hist_edit(&mut p, &mut h, Step::new("take", "one", key, 0));
    hist_edit(&mut p, &mut h, Step::new("take", "two", key, 60_000));
    assert_eq!(h.undo_len(), 1);
    // Another key of the family, and the highest timed one, keep to their own.
    let next = Some(UNTIMED_KEYS | 2);
    hist_edit(&mut p, &mut h, Step::new("take", "three", next, 60_000));
    let timed = Some(UNTIMED_KEYS - 1);
    hist_edit(&mut p, &mut h, Step::new("a", "four", timed, 60_000));
    hist_edit(&mut p, &mut h, Step::new("a", "five", timed, 120_000));
    assert_eq!(h.undo_len(), 4);
    // An undo seals the step it uncovers.
    h.undo(&mut p).unwrap().unwrap();
    h.undo(&mut p).unwrap().unwrap();
    h.undo(&mut p).unwrap().unwrap();
    hist_edit(&mut p, &mut h, Step::new("take", "six", key, 130_000));
    assert_eq!(h.undo_len(), 2);
}
