//! Property tests for the edits the piano roll and the arrangement are built
//! from (M11): note resize and velocity, clip offset, clip move between tracks,
//! pattern clone and grouped note moves. Every property is "apply, then the
//! inverse restores the project and its compiled score". `properties.rs` is not
//! extended (it is past the file-size limit and its edit kinds are numbered).

mod common;

use proptest::prelude::*;

use common::{same_score, scaffold, slots};
use project::compile::compile_all;
use project::ids::{ClipId, NoteId, PatternId, TrackId};
use project::model::{Clip, InstrumentRef, Note, Pattern, Project, Track};
use project::{Edit, project_from_ron, project_to_ron};

const SR: u32 = 48_000;
const PATTERN_LEN: i64 = 3840;

/// A random note: start, length, pitch and velocity (clamped by the edits).
type NoteSeed = (i64, i64, u8, u8);

fn note_seeds() -> impl Strategy<Value = Vec<NoteSeed>> {
    prop::collection::vec((0..PATTERN_LEN, 1..2000i64, 0u8..128, 1u8..128), 1..10)
}

/// The scaffold plus `notes` in its pattern, a second track, and a clip of the
/// pattern on each track (the first tiles the pattern twice, the second is offset).
fn fixture(notes: &[NoteSeed]) -> Project {
    let mut p = scaffold();
    let pattern = p.patterns[0].id;
    for &(start, length, pitch, velocity) in notes {
        let id = NoteId(p.alloc_session_id());
        let note = Note {
            id,
            start,
            length,
            pitch,
            velocity,
        };
        p.apply(Edit::AddNote { pattern, note }).unwrap();
    }
    let lead = p.tracks[0].id;
    let InstrumentRef::Synth(patch) = p.tracks[0].instrument else {
        panic!("a synth track");
    };
    let bass = TrackId(p.alloc_id());
    let slot = p.free_slot().unwrap();
    let track = Track {
        id: bass,
        name: "Bass".into(),
        instrument: InstrumentRef::Synth(patch),
        slot,
        ..Track::default()
    };
    p.apply(Edit::AddTrack { index: 1, track }).unwrap();
    for (track, start, length, offset) in
        [(lead, 0, 2 * PATTERN_LEN, 0), (bass, 960, PATTERN_LEN, 480)]
    {
        let id = ClipId(p.alloc_session_id());
        let clip = Clip {
            id,
            pattern,
            start,
            length,
            offset,
            muted: false,
        };
        p.apply(Edit::AddClip { track, clip }).unwrap();
    }
    p
}

/// Applies `edit`, checks `check` on the result, applies the inverse and
/// requires the original project, slots and compiled score again.
fn round_trip(p: &mut Project, edit: Edit, check: impl FnOnce(&Project)) {
    let before = p.clone();
    let before_slots = slots(p);
    let before_score = compile_all(p, SR);
    let (inverse, _dirty) = p.apply(edit).expect("the edit is valid by construction");
    check(p);
    assert!(project_from_ron(&project_to_ron(p)).is_ok(), "still saves");
    p.apply(inverse).expect("an inverse always applies");
    assert_eq!(*p, before);
    assert_eq!(slots(p), before_slots);
    assert!(same_score(&compile_all(p, SR), &before_score));
}

fn note_at(p: &Project, index: usize) -> (PatternId, Note) {
    let pattern = &p.patterns[0];
    (
        pattern.id,
        pattern.notes[index % pattern.notes.len()].clone(),
    )
}

fn note_of(p: &Project, id: NoteId) -> Note {
    p.patterns[0]
        .notes
        .iter()
        .find(|n| n.id == id)
        .unwrap()
        .clone()
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 96,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// A length-only `SetNote` changes the length and nothing else.
    #[test]
    fn prop_note_resize_inverse(notes in note_seeds(), pick in any::<usize>(), length in 1i64..8000) {
        let mut p = fixture(&notes);
        let (pattern, old) = note_at(&p, pick);
        let edit = Edit::SetNote { pattern, note: Note { length, ..old.clone() } };
        round_trip(&mut p, edit, |p| {
            let now = note_of(p, old.id);
            assert_eq!(now.length, length);
            assert_eq!((now.start, now.pitch, now.velocity), (old.start, old.pitch, old.velocity));
        });
    }

    /// A velocity-only `SetNote` changes the velocity and nothing else.
    #[test]
    fn prop_note_velocity_inverse(notes in note_seeds(), pick in any::<usize>(), velocity in 1u8..128) {
        let mut p = fixture(&notes);
        let (pattern, old) = note_at(&p, pick);
        let edit = Edit::SetNote { pattern, note: Note { velocity, ..old.clone() } };
        round_trip(&mut p, edit, |p| {
            let now = note_of(p, old.id);
            assert_eq!(now.velocity, velocity);
            assert_eq!((now.start, now.length, now.pitch), (old.start, old.length, old.pitch));
        });
    }

    /// A `SetClip` that changes only `offset` keeps the clip in place.
    #[test]
    fn prop_clip_offset_change_inverse(notes in note_seeds(), second in any::<bool>(), offset in 0i64..8000) {
        let mut p = fixture(&notes);
        let track = p.tracks[usize::from(second)].id;
        let old = p.tracks[usize::from(second)].clips[0].clone();
        let edit = Edit::SetClip { track, clip: Clip { offset, ..old.clone() } };
        round_trip(&mut p, edit, |p| {
            let now = &p.tracks[usize::from(second)].clips[0];
            assert_eq!(now.offset, offset);
            assert_eq!((now.start, now.length, now.pattern), (old.start, old.length, old.pattern));
        });
    }

    /// Moving a clip to the other track is `Group[RemoveClip, AddClip]` with the
    /// same `ClipId`. A destination overlap fails and changes nothing.
    #[test]
    fn prop_clip_cross_track_move_inverse(notes in note_seeds(), from_second in any::<bool>(), start in 0i64..20_000) {
        let mut p = fixture(&notes);
        let (from, to) = if from_second { (1, 0) } else { (0, 1) };
        let (from_id, to_id) = (p.tracks[from].id, p.tracks[to].id);
        let clip = p.tracks[from].clips[0].clone();
        let id = clip.id;
        let edit = Edit::Group(vec![
            Edit::RemoveClip { track: from_id, id },
            Edit::AddClip { track: to_id, clip: Clip { start, ..clip } },
        ]);
        let before = p.clone();
        let fits = p.tracks[to].clips.iter().all(|c| start + p.tracks[from].clips[0].length <= c.start || c.start + c.length <= start);
        if fits {
            round_trip(&mut p, edit, |p| {
                assert!(p.tracks[from].clips.is_empty());
                assert!(p.tracks[to].clips.iter().any(|c| c.id == id && c.start == start));
            });
        } else {
            assert!(p.apply(edit).is_err());
            assert_eq!(p, before, "a failed move changes nothing");
        }
    }

    /// Cloning a pattern (`AddPattern` with copied notes and fresh ids, then
    /// pointing a clip at it) is undone by one inverse, uses unique ids and
    /// compiles to the same score.
    #[test]
    fn prop_pattern_clone_inverse(notes in note_seeds()) {
        let mut p = fixture(&notes);
        let original = p.patterns[0].clone();
        let mut copy = Pattern { id: PatternId(p.alloc_id()), name: "Hook copy".into(), ..original.clone() };
        for n in &mut copy.notes {
            n.id = NoteId(p.alloc_session_id());
        }
        let (lead, mut clip) = (p.tracks[0].id, p.tracks[0].clips[0].clone());
        let plain = compile_all(&p, SR);
        clip.pattern = copy.id;
        let edit = Edit::Group(vec![
            Edit::AddPattern { pattern: copy.clone() },
            Edit::SetClip { track: lead, clip },
        ]);
        round_trip(&mut p, edit, |p| {
            let mut ids: Vec<NoteId> = p.patterns.iter().flat_map(|x| x.notes.iter().map(|n| n.id)).collect();
            let total = ids.len();
            ids.sort_unstable();
            ids.dedup();
            assert_eq!(ids.len(), total, "note ids stay unique");
            assert_eq!(p.patterns.len(), 2);
            assert!(same_score(&compile_all(p, SR), &plain), "the copy compiles identically");
        });
    }

    /// A subset of notes moved by a shared delta is one group with one inverse.
    #[test]
    fn prop_note_group_inverse(
        notes in note_seeds(),
        subset in prop::collection::vec(any::<bool>(), 10),
        dt in -2000i64..2000,
        dp in -24i16..24,
    ) {
        let mut p = fixture(&notes);
        let pattern = p.patterns[0].id;
        let moved: Vec<Edit> = p.patterns[0]
            .notes
            .iter()
            .zip(subset.iter().cycle())
            .filter(|(_, on)| **on)
            .map(|(n, _)| {
                let pitch = u8::try_from((i16::from(n.pitch) + dp).clamp(0, 127)).unwrap();
                Edit::SetNote { pattern, note: Note { start: (n.start + dt).max(0), pitch, ..n.clone() } }
            })
            .collect();
        let count = p.patterns[0].notes.len();
        round_trip(&mut p, Edit::Group(moved), |p| {
            assert_eq!(p.patterns[0].notes.len(), count, "no note is lost or added");
        });
    }
}
