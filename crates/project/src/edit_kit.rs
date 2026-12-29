//! Drum kit edits and everything that resolves a track's instrument (PLAN.md
//! 4.4): `AddKit`, `RemoveKit`, `SetPadChoke` and `SetTrackProps`.

use std::collections::BTreeSet;

use crate::dirty::{Dirty, MixerOp};
use crate::edit::{Applied, Edit, EditError, problems_to_result, track_dirty};
use crate::ids::{KitId, PatchId, TrackId};
use crate::model::{InstrumentRef, KitSpec, MAX_CHOKE, Project};
use crate::validate::{check_kit, clamp_kit};

/// The fields of `Edit::SetTrackProps`.
pub(crate) struct TrackProps {
    pub id: TrackId,
    pub name: String,
    pub color: u8,
    pub instrument: InstrumentRef,
    pub armed: bool,
}

impl Project {
    fn kit_index(&self, id: KitId) -> Result<usize, EditError> {
        self.drum_kits
            .iter()
            .position(|k| k.id == id)
            .ok_or_else(|| EditError::Missing(format!("kit {}", id.0)))
    }

    /// The patch or kit `instrument` names must exist.
    pub(crate) fn check_instrument(&self, instrument: InstrumentRef) -> Result<(), EditError> {
        match instrument {
            InstrumentRef::Synth(id) => self.patch_index(id).map(drop),
            InstrumentRef::DrumKit(id) => self.kit_index(id).map(drop),
        }
    }

    /// No track and no pad (of any kit, used or not) may name the patch, and
    /// it may not have a channel.
    pub(crate) fn check_patch_unused(&self, id: PatchId) -> Result<(), EditError> {
        let synth = InstrumentRef::Synth(id);
        if let Some(t) = self.tracks.iter().find(|t| t.instrument == synth) {
            return Err(EditError::InUse(format!(
                "patch {} is the instrument of track \"{}\"",
                id.0, t.name
            )));
        }
        let plays = |k: &&KitSpec| k.pads.iter().any(|p| p.patch() == id);
        if let Some(k) = self.drum_kits.iter().find(plays) {
            return Err(EditError::InUse(format!(
                "patch {} is on a pad of kit \"{}\"",
                id.0, k.name
            )));
        }
        if self.channels.contains_key(&id) {
            return Err(EditError::InUse(format!("patch {} has a channel", id.0)));
        }
        Ok(())
    }

    /// Sets the choke group of one pad; the inverse sets the old one.
    pub(crate) fn set_pad_choke(&mut self, kit: KitId, note: u8, choke: u8) -> Applied {
        let ki = self.kit_index(kit)?;
        let pad = self.drum_kits[ki]
            .pads
            .iter_mut()
            .find(|p| p.note == note)
            .ok_or_else(|| EditError::Missing(format!("pad {note} of kit {}", kit.0)))?;
        let choke = choke.min(MAX_CHOKE);
        let old = std::mem::replace(&mut pad.choke, choke);
        let inverse = Edit::SetPadChoke {
            kit,
            note,
            choke: old,
        };
        Ok((inverse, Dirty::op(MixerOp::PadChoke { kit, note, choke })))
    }

    pub(crate) fn add_kit(&mut self, mut kit: KitSpec) -> Applied {
        if self.kit_index(kit.id).is_ok() {
            return Err(EditError::Duplicate(format!("kit {}", kit.id.0)));
        }
        clamp_kit(&mut kit);
        let patches: BTreeSet<PatchId> = self.patches.iter().map(|p| p.id).collect();
        let mut problems = Vec::new();
        check_kit(&kit, &patches, &mut problems);
        problems_to_result(problems)?;
        let id = kit.id;
        let at = self.drum_kits.partition_point(|k| k.id < id);
        self.drum_kits.insert(at, kit);
        self.bump_id(id.0);
        // Nothing plays a new kit until a track names it.
        Ok((Edit::RemoveKit { id }, Dirty::default()))
    }

    pub(crate) fn remove_kit(&mut self, id: KitId) -> Applied {
        let ki = self.kit_index(id)?;
        let kit = InstrumentRef::DrumKit(id);
        if let Some(t) = self.tracks.iter().find(|t| t.instrument == kit) {
            return Err(EditError::InUse(format!(
                "kit {} is the instrument of track \"{}\"",
                id.0, t.name
            )));
        }
        let kit = self.drum_kits.remove(ki);
        Ok((Edit::AddKit { kit }, Dirty::default()))
    }

    pub(crate) fn set_track_props(&mut self, props: TrackProps) -> Applied {
        let ti = self.track_index(props.id)?;
        self.check_instrument(props.instrument)?;
        let mut dirty = track_dirty(props.id);
        if self.tracks[ti].instrument != props.instrument {
            dirty.merge(self.instrument_change(ti, props.instrument));
        }
        let t = &mut self.tracks[ti];
        let inverse = Edit::SetTrackProps {
            id: props.id,
            name: std::mem::replace(&mut t.name, props.name),
            color: std::mem::replace(&mut t.color, props.color),
            instrument: std::mem::replace(&mut t.instrument, props.instrument),
            armed: std::mem::replace(&mut t.armed, props.armed),
        };
        Ok((inverse, dirty))
    }

    /// What giving the track at `ti` another instrument dirties.
    fn instrument_change(&self, ti: usize, new: InstrumentRef) -> Dirty {
        let track = &self.tracks[ti];
        let rebuild = track.instrument.is_kit() || new.is_kit();
        let mut dirty = Dirty::op(MixerOp::InstrumentChanged {
            track: track.id,
            slot: track.slot,
            instrument: self.instrument_snapshot(new),
            rebuild,
            channels: self.channel_subs(new).into(),
            return_slots: self.return_slots().into(),
        });
        // A new instrument object carries its patches; only a synth that stays
        // one is sent the patch.
        if let InstrumentRef::Synth(patch) = new
            && !rebuild
        {
            dirty.patches.insert(patch);
        }
        dirty
    }
}
