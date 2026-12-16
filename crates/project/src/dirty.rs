//! What an edit changed, so the compiler and the engine bridge redo only that.

use std::collections::BTreeSet;

use crate::ids::{PatchId, TrackId};

/// The parts of a project an edit (or a batch of edits) touched.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dirty {
    /// Tracks whose compiled score must be rebuilt.
    pub tracks: BTreeSet<TrackId>,
    /// Timing or anything else that affects every track.
    pub all_tracks: bool,
    /// Patches with a structural change (a knob change is a `SetParam`, not dirty).
    pub patches: BTreeSet<PatchId>,
    /// Tracks added, removed, reordered or given another slot.
    pub track_list: bool,
    /// Any mixer data.
    pub mixer: bool,
    /// The loop region.
    pub loop_region: bool,
}

impl Dirty {
    /// Adds everything `other` marks.
    pub fn merge(&mut self, other: Dirty) {
        self.tracks.extend(other.tracks);
        self.patches.extend(other.patches);
        self.all_tracks |= other.all_tracks;
        self.track_list |= other.track_list;
        self.mixer |= other.mixer;
        self.loop_region |= other.loop_region;
    }

    /// True if the compiled score must be rebuilt (some track, all tracks,
    /// the track list or the loop region changed).
    #[must_use]
    pub fn affects_score(&self) -> bool {
        self.all_tracks || self.track_list || self.loop_region || !self.tracks.is_empty()
    }

    /// True if nothing is marked.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn affects_score_for_track_timing_list_and_loop_changes_only() {
        assert!(!Dirty::default().affects_score());
        let only = |f: fn(&mut Dirty)| {
            let mut d = Dirty::default();
            f(&mut d);
            d.affects_score()
        };
        assert!(only(|d| {
            d.tracks.insert(TrackId(1));
        }));
        assert!(only(|d| d.all_tracks = true));
        assert!(only(|d| d.track_list = true));
        assert!(only(|d| d.loop_region = true));
        assert!(!only(|d| d.mixer = true));
        assert!(!only(|d| {
            d.patches.insert(PatchId(1));
        }));
    }

    #[test]
    fn merge_unions_everything() {
        let mut a = Dirty::default();
        assert!(a.is_empty());
        a.tracks.insert(TrackId(1));
        let b = Dirty {
            tracks: BTreeSet::from([TrackId(2)]),
            patches: BTreeSet::from([PatchId(7)]),
            mixer: true,
            loop_region: true,
            ..Dirty::default()
        };
        a.merge(b);
        assert_eq!(a.tracks, BTreeSet::from([TrackId(1), TrackId(2)]));
        assert_eq!(a.patches, BTreeSet::from([PatchId(7)]));
        assert!(a.mixer && a.loop_region && !a.all_tracks && !a.track_list);
        assert!(!a.is_empty());
        a.merge(Dirty {
            all_tracks: true,
            track_list: true,
            ..Dirty::default()
        });
        assert!(a.all_tracks && a.track_list);
    }

    #[test]
    fn merge_keeps_flags_already_set() {
        type Set = fn(&mut Dirty);
        let setters: [Set; 4] = [
            |d| d.all_tracks = true,
            |d| d.track_list = true,
            |d| d.mixer = true,
            |d| d.loop_region = true,
        ];
        for set in setters {
            let mut a = Dirty::default();
            set(&mut a);
            let before = a.clone();
            a.merge(Dirty::default());
            assert_eq!(a, before);
            assert!(!a.is_empty());
        }
    }
}
