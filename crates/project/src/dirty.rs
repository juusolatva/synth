//! What an edit changed, so the compiler and the engine bridge redo only that.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::ids::{KitId, PatchId, ReturnId, Slot, StripId, TrackId};
use crate::model::{
    EffectKind, InsertModel, InstrumentRef, LimiterModel, MasterModel, PadSpec, PanLaw, SendModel,
    StripModel,
};
use crate::patch::PatchSpec;
use crate::patch_param::PatchParamId;

/// A numeric strip parameter that edits address directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum StripParam {
    TrimDb,
    FaderDb,
    Pan,
}

/// A boolean strip flag that edits address directly.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StripFlag {
    Mute,
    Solo,
}

/// An instrument as it was when an op ran, with the patches it plays.
#[derive(Debug, Clone, PartialEq)]
pub enum InstrumentSnapshot {
    Synth {
        id: PatchId,
        /// Boxed to keep the ops small.
        patch: Option<Box<PatchSpec>>,
    },
    /// Each pad with its patch, in the kit's pad order.
    Kit {
        id: KitId,
        pads: Vec<(PadSpec, PatchSpec)>,
    },
}

impl InstrumentSnapshot {
    /// The reference the snapshot was taken of.
    #[must_use]
    pub fn instrument(&self) -> InstrumentRef {
        match self {
            Self::Synth { id, .. } => InstrumentRef::Synth(*id),
            Self::Kit { id, .. } => InstrumentRef::DrumKit(*id),
        }
    }
}

/// A strip as it was when an op ran: model (inserts, sends, flags), id, slot,
/// instrument with its resolved patches (`None` for returns), the channels of
/// those patches, and the `(ReturnId, Slot)` map needed to turn
/// `SendModel.to` (the strip's and its channels') into return slots.
#[derive(Debug, Clone, PartialEq)]
pub struct StripSnapshot {
    pub id: StripId,
    pub slot: Slot,
    pub strip: StripModel,
    pub instrument: Option<InstrumentSnapshot>,
    /// `(sub, channel)`: see `ids::SYNTH_SUB`.
    pub channels: Vec<(u8, StripModel)>,
    pub return_slots: Vec<(ReturnId, Slot)>,
}

/// The whole mixer as it was when an op ran: pan law, master, every return
/// and every track as a [`StripSnapshot`].
#[derive(Debug, Clone, PartialEq)]
pub struct MixerSnapshot {
    pub pan_law: PanLaw,
    pub master: MasterModel,
    pub returns: Vec<StripSnapshot>,
    pub tracks: Vec<StripSnapshot>,
}

/// What a mixer edit did, in order. Self-contained: every op carries the
/// values or the model snapshot it needs, so translation never reads the
/// end-state project for anything an op can invalidate (except
/// [`MixerOp::PatchParam`] and [`MixerOp::PadChoke`], which find their tracks
/// there) (a `Group`, or an undo of one, applies several ops and the end state is not the state at the time
/// of one op).
#[derive(Debug, Clone, PartialEq)]
pub enum MixerOp {
    Param {
        target: StripId,
        param: StripParam,
        value: f32,
    },
    Flag {
        target: StripId,
        flag: StripFlag,
        value: bool,
    },
    /// The effective value.
    SoloSafe {
        target: StripId,
        value: bool,
    },
    /// Routing only.
    Output {
        track: TrackId,
    },
    InsertAdded {
        target: StripId,
        index: u8,
        insert: InsertModel,
    },
    InsertRemoved {
        target: StripId,
        index: u8,
    },
    InsertMoved {
        target: StripId,
        from: u8,
        to: u8,
    },
    /// `kind` is the insert's kind at the time of the op (positions move
    /// later in a group). `None` = key removed (default).
    InsertParam {
        target: StripId,
        index: u8,
        kind: EffectKind,
        key: String,
        value: Option<f32>,
    },
    /// The wire id is `insert::BYPASS`, so no kind is needed.
    InsertBypass {
        target: StripId,
        index: u8,
        value: bool,
    },
    /// Routing only.
    InsertSidechain {
        target: StripId,
        index: u8,
    },
    /// A send of a track or a channel. `slot` = the return's slot at the time
    /// of the op; `None` = send removed.
    SendSet {
        target: StripId,
        to: ReturnId,
        slot: Slot,
        send: Option<SendModel>,
        /// A `SetSend` that changed nothing but the level (the knob, not the
        /// pre/post switch).
        level_only: bool,
    },
    ReturnAdded(Box<StripSnapshot>),
    ReturnRemoved {
        slot: Slot,
    },
    TrackAdded(Box<StripSnapshot>),
    TrackRemoved {
        slot: Slot,
    },
    /// `instrument` is resolved at the time of the op. `rebuild` is true when
    /// the old or the new instrument is a drum kit, so the engine needs another
    /// instrument object; a synth that stays a synth only needs the patch.
    /// `channels` and `return_slots` are as in [`StripSnapshot`]: the new
    /// instrument's channels, in full.
    InstrumentChanged {
        track: TrackId,
        slot: Slot,
        instrument: InstrumentSnapshot,
        rebuild: bool,
        /// Boxed slices keep the ops small.
        channels: Box<[(u8, StripModel)]>,
        return_slots: Box<[(ReturnId, Slot)]>,
    },
    /// An edit (an undo or redo too) created the channel of `patch`. Comes
    /// before the value op. Like [`MixerOp::PatchParam`], it and the value ops
    /// on `StripId::Channel` carry no tracks: translation finds them in the
    /// end-state project.
    ChannelCreated {
        patch: PatchId,
    },
    PanLaw(PanLaw),
    Limiter(LimiterModel),
    /// A patch knob (from `SetPatchParam`): `value` is the stored, clamped
    /// value in `ids::synth` units. Carries no tracks: translation finds the
    /// tracks using `patch` in the end-state project, and skips the op when the
    /// same batch holds `dirty.patches` for that patch (the whole-patch
    /// `SetPatch` already carries the value).
    PatchParam {
        patch: PatchId,
        id: PatchParamId,
        value: f32,
    },
    /// A pad's choke group (from `SetPadChoke`). Like
    /// [`MixerOp::PatchParam`] it carries no tracks: translation finds the
    /// tracks of `kit` and the pad's position in the end-state project.
    PadChoke {
        kit: KitId,
        note: u8,
        choke: u8,
    },
    /// From `SetStrip`.
    ResyncStrip(Box<StripSnapshot>),
    /// From `SetMixer`.
    ResyncMixer(Box<MixerSnapshot>),
}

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
    /// What the mixer edits did, in order (`merge` appends).
    pub mixer_ops: Vec<MixerOp>,
    /// The loop region.
    pub loop_region: bool,
    /// An automation lane was made, changed or removed (its track is in
    /// `tracks`).
    pub lanes: bool,
}

impl Dirty {
    /// Adds everything `other` marks.
    pub fn merge(&mut self, other: Dirty) {
        self.tracks.extend(other.tracks);
        self.patches.extend(other.patches);
        self.all_tracks |= other.all_tracks;
        self.track_list |= other.track_list;
        self.mixer |= other.mixer;
        self.mixer_ops.extend(other.mixer_ops);
        self.loop_region |= other.loop_region;
        self.lanes |= other.lanes;
    }

    /// A `Dirty` for one mixer op.
    #[must_use]
    pub fn op(op: MixerOp) -> Self {
        Self {
            mixer: true,
            mixer_ops: vec![op],
            ..Self::default()
        }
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
        let setters: [Set; 5] = [
            |d| d.all_tracks = true,
            |d| d.track_list = true,
            |d| d.mixer = true,
            |d| d.loop_region = true,
            |d| d.lanes = true,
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
