//! The mixer edits (PLAN.md 4.4, 5.7): strip parameters and flags, inserts,
//! sends, returns, pan law and master limiter. Each returns its inverse and a
//! [`Dirty`] carrying the [`MixerOp`]s that describe what changed.
//!
//! Edits that can change keys, outputs, slots or insert positions finish with
//! the routing check through `Project::routed`, which rolls back on an error.
//! Edits of a `StripId::Channel` go through `edit_channel` first.

use std::collections::BTreeSet;

use crate::automation::SYNC_KEY;
use crate::dirty::{
    Dirty, InstrumentSnapshot, MixerOp, MixerSnapshot, StripFlag, StripParam, StripSnapshot,
};
use crate::edit::{Applied, Edit, EditError, problems_to_result};
use crate::ids::{MAX_CHANNEL_INSERTS, MAX_INSERTS, MAX_RETURNS, ReturnId, Slot, StripId, TrackId};
use crate::model::{
    InsertModel, InstrumentRef, LimiterModel, Output, PadSpec, PanLaw, Project, ReturnModel,
    SendModel, SidechainModel, StripModel,
};
use crate::validate::{
    check_return_rules, check_strip_limits, check_strip_refs, clamp_fader_db, clamp_insert,
    clamp_limiter, clamp_pan, clamp_return_strip, clamp_send_db, clamp_trim_db,
};

/// A new value (or removal) for one named insert parameter.
struct ParamChange {
    key: String,
    value: Option<f32>,
}

fn u8_index(i: usize) -> u8 {
    u8::try_from(i).unwrap_or(u8::MAX)
}

fn clamp_param(param: StripParam, value: f32) -> f32 {
    match param {
        StripParam::TrimDb => clamp_trim_db(value),
        StripParam::FaderDb => clamp_fader_db(value),
        StripParam::Pan => clamp_pan(value),
    }
}

fn out_of_range(what: &str, index: usize, len: usize) -> EditError {
    EditError::Invalid(format!("{what} index {index} is out of range ({len})"))
}

impl Project {
    /// Applies one of the mixer edits (called by `apply`).
    pub(crate) fn apply_mixer(&mut self, edit: Edit) -> Applied {
        match edit.channel() {
            Some(patch) => self.apply_channel(patch, edit),
            None => self.apply_strip_edit(edit),
        }
    }

    pub(crate) fn apply_strip_edit(&mut self, edit: Edit) -> Applied {
        match edit {
            Edit::SetStripParam {
                target,
                param,
                value,
            } => self.set_strip_param(target, param, value),
            Edit::SetStripFlag {
                target,
                flag,
                value,
            } => self.set_strip_flag(target, flag, value),
            Edit::SetSoloSafe { target, value } => self.set_solo_safe(target, value),
            Edit::SetOutput { track, output } => self.routed(|p| p.set_output(track, output)),
            Edit::SetPanLaw { law } => Ok(self.set_pan_law(law)),
            Edit::SetMasterLimiter { limiter } => Ok(self.set_master_limiter(limiter)),
            Edit::SetReturnName { id, name } => self.set_return_name(id, name),
            e => self.apply_insert_send_return(e),
        }
    }

    fn apply_insert_send_return(&mut self, edit: Edit) -> Applied {
        match edit {
            Edit::AddInsert {
                target,
                index,
                insert,
            } => self.routed(|p| p.add_insert(target, index, insert)),
            Edit::RemoveInsert { target, index } => self.routed(|p| p.remove_insert(target, index)),
            Edit::MoveInsert { target, from, to } => {
                self.routed(|p| p.move_insert(target, from, to))
            }
            Edit::SetInsertParam {
                target,
                index,
                key,
                value,
            } => self.set_insert_param(target, index, ParamChange { key, value }),
            Edit::SetInsertBypass {
                target,
                index,
                bypass,
            } => self.set_insert_bypass(target, index, bypass),
            Edit::SetInsertSidechain {
                target,
                index,
                sidechain,
            } => self.routed(|p| p.set_insert_sidechain(target, index, sidechain)),
            Edit::AddReturn { index, ret } => self.routed(|p| p.add_return(index, ret)),
            Edit::RemoveReturn { id } => self.routed(|p| p.remove_return(id)),
            e => self.apply_send(e),
        }
    }

    fn apply_send(&mut self, edit: Edit) -> Applied {
        match edit {
            Edit::AddSend {
                target,
                index,
                send,
            } => self.add_send(target, index, send),
            Edit::RemoveSend { target, index } => self.remove_send(target, index),
            Edit::SetSend {
                target,
                index,
                send,
            } => self.set_send(target, index, send),
            other => unreachable!("not a mixer edit: {other:?}"),
        }
    }

    // ---- lookups ----

    fn return_index(&self, id: ReturnId) -> Result<usize, EditError> {
        self.mixer
            .returns
            .iter()
            .position(|r| r.id == id)
            .ok_or_else(|| EditError::Missing(format!("return {}", id.0)))
    }

    fn return_slot(&self, id: ReturnId) -> Result<Slot, EditError> {
        Ok(self.mixer.returns[self.return_index(id)?].slot)
    }

    /// The strip of a track, return or existing channel. The master has no
    /// `StripModel`.
    fn strip_mut(&mut self, id: StripId) -> Result<&mut StripModel, EditError> {
        match id {
            StripId::Track(t) => {
                let ti = self.track_index(t)?;
                Ok(&mut self.tracks[ti].strip)
            }
            StripId::Return(r) => {
                let ri = self.return_index(r)?;
                Ok(&mut self.mixer.returns[ri].strip)
            }
            StripId::Master => Err(EditError::Invalid(
                "the master has only a fader and inserts".to_string(),
            )),
            StripId::Channel(p) => self
                .channels
                .get_mut(&p)
                .ok_or_else(|| EditError::Missing(format!("channel of patch {}", p.0))),
        }
    }

    /// The sends of a track or channel.
    fn sends_mut(&mut self, id: StripId) -> Result<&mut Vec<SendModel>, EditError> {
        match id {
            StripId::Track(_) | StripId::Channel(_) => Ok(&mut self.strip_mut(id)?.sends),
            StripId::Return(_) | StripId::Master => Err(EditError::Invalid(
                "only a track or a channel has sends".to_string(),
            )),
        }
    }

    fn inserts_mut(&mut self, id: StripId) -> Result<&mut Vec<InsertModel>, EditError> {
        if id == StripId::Master {
            return Ok(&mut self.mixer.master.inserts);
        }
        Ok(&mut self.strip_mut(id)?.inserts)
    }

    fn insert_mut(&mut self, id: StripId, index: usize) -> Result<&mut InsertModel, EditError> {
        let list = self.inserts_mut(id)?;
        let len = list.len();
        list.get_mut(index)
            .ok_or_else(|| out_of_range("insert", index, len))
    }

    fn param_mut(&mut self, id: StripId, param: StripParam) -> Result<&mut f32, EditError> {
        if id == StripId::Master {
            return match param {
                StripParam::FaderDb => Ok(&mut self.mixer.master.fader_db),
                _ => Err(EditError::Invalid(
                    "the master has no trim or pan".to_string(),
                )),
            };
        }
        let strip = self.strip_mut(id)?;
        Ok(match param {
            StripParam::TrimDb => &mut strip.trim_db,
            StripParam::FaderDb => &mut strip.fader_db,
            StripParam::Pan => &mut strip.pan,
        })
    }

    // ---- snapshots ----

    pub(crate) fn return_slots(&self) -> Vec<(ReturnId, Slot)> {
        self.mixer.returns.iter().map(|r| (r.id, r.slot)).collect()
    }

    /// `instrument` as it is now.
    pub(crate) fn instrument_snapshot(&self, instrument: InstrumentRef) -> InstrumentSnapshot {
        match instrument {
            InstrumentRef::Synth(id) => InstrumentSnapshot::Synth {
                id,
                patch: self.patch(id).cloned().map(Box::new),
            },
            InstrumentRef::DrumKit(id) => InstrumentSnapshot::Kit {
                id,
                pads: self.kit(id).map_or_else(Vec::new, |kit| {
                    // A missing patch (refused by every check) keeps its place,
                    // so that pad positions stay those of the kit.
                    let spec = |p: &PadSpec| self.patch(p.patch()).cloned().unwrap_or_default();
                    kit.pads.iter().map(|p| (*p, spec(p))).collect()
                }),
            },
        }
    }

    /// The strip of a track or return as it is now (`None` for the master, a
    /// channel, which travels with its track, or a missing id).
    #[must_use]
    pub fn strip_snapshot(&self, id: StripId) -> Option<StripSnapshot> {
        match id {
            StripId::Track(t) => {
                let track = self.tracks.iter().find(|x| x.id == t)?;
                Some(StripSnapshot {
                    id,
                    slot: track.slot,
                    strip: track.strip.clone(),
                    instrument: Some(self.instrument_snapshot(track.instrument)),
                    channels: self.channel_subs(track.instrument),
                    return_slots: self.return_slots(),
                })
            }
            StripId::Return(r) => {
                let ret = self.mixer.returns.iter().find(|x| x.id == r)?;
                Some(StripSnapshot {
                    id,
                    slot: ret.slot,
                    strip: ret.strip.clone(),
                    instrument: None,
                    channels: Vec::new(),
                    return_slots: Vec::new(),
                })
            }
            StripId::Master | StripId::Channel(_) => None,
        }
    }

    /// The whole mixer as it is now.
    #[must_use]
    pub fn mixer_snapshot(&self) -> MixerSnapshot {
        MixerSnapshot {
            pan_law: self.mixer.pan_law,
            master: self.mixer.master.clone(),
            returns: self
                .mixer
                .returns
                .iter()
                .filter_map(|r| self.strip_snapshot(StripId::Return(r.id)))
                .collect(),
            tracks: self
                .tracks
                .iter()
                .filter_map(|t| self.strip_snapshot(StripId::Track(t.id)))
                .collect(),
        }
    }

    // ---- strip parameters and flags ----

    fn set_strip_param(&mut self, target: StripId, param: StripParam, value: f32) -> Applied {
        let value = clamp_param(param, value);
        let old = std::mem::replace(self.param_mut(target, param)?, value);
        let inverse = Edit::SetStripParam {
            target,
            param,
            value: old,
        };
        Ok((
            inverse,
            Dirty::op(MixerOp::Param {
                target,
                param,
                value,
            }),
        ))
    }

    fn set_strip_flag(&mut self, target: StripId, flag: StripFlag, value: bool) -> Applied {
        let strip = self.strip_mut(target)?;
        let slot = match flag {
            StripFlag::Mute => &mut strip.mute,
            StripFlag::Solo => &mut strip.solo,
        };
        let old = std::mem::replace(slot, value);
        let inverse = Edit::SetStripFlag {
            target,
            flag,
            value: old,
        };
        Ok((
            inverse,
            Dirty::op(MixerOp::Flag {
                target,
                flag,
                value,
            }),
        ))
    }

    fn set_solo_safe(&mut self, target: StripId, value: Option<bool>) -> Applied {
        let is_return = matches!(target, StripId::Return(_));
        let strip = self.strip_mut(target)?;
        let old = std::mem::replace(&mut strip.solo_safe, value);
        let effective = strip.effective_solo_safe(is_return);
        let inverse = Edit::SetSoloSafe { target, value: old };
        let op = MixerOp::SoloSafe {
            target,
            value: effective,
        };
        Ok((inverse, Dirty::op(op)))
    }

    fn set_output(&mut self, track: TrackId, output: Output) -> Applied {
        let ti = self.track_index(track)?;
        let old = std::mem::replace(&mut self.tracks[ti].strip.output, output);
        let inverse = Edit::SetOutput { track, output: old };
        Ok((inverse, Dirty::op(MixerOp::Output { track })))
    }

    fn set_pan_law(&mut self, law: PanLaw) -> (Edit, Dirty) {
        let old = std::mem::replace(&mut self.mixer.pan_law, law);
        (
            Edit::SetPanLaw { law: old },
            Dirty::op(MixerOp::PanLaw(law)),
        )
    }

    fn set_master_limiter(&mut self, mut limiter: LimiterModel) -> (Edit, Dirty) {
        clamp_limiter(&mut limiter);
        let old = std::mem::replace(&mut self.mixer.master.limiter, limiter);
        let inverse = Edit::SetMasterLimiter { limiter: old };
        (inverse, Dirty::op(MixerOp::Limiter(limiter)))
    }

    fn set_return_name(&mut self, id: ReturnId, name: String) -> Applied {
        let ri = self.return_index(id)?;
        let old = std::mem::replace(&mut self.mixer.returns[ri].name, name);
        let dirty = Dirty {
            mixer: true,
            ..Dirty::default()
        };
        Ok((Edit::SetReturnName { id, name: old }, dirty))
    }

    // ---- inserts ----

    fn add_insert(&mut self, target: StripId, index: usize, mut insert: InsertModel) -> Applied {
        clamp_insert(&mut insert);
        let max = match target {
            StripId::Channel(_) => MAX_CHANNEL_INSERTS,
            StripId::Track(_) | StripId::Return(_) | StripId::Master => MAX_INSERTS,
        };
        let list = self.inserts_mut(target)?;
        if list.len() >= max {
            return Err(EditError::Invalid(format!(
                "at most {max} inserts are supported"
            )));
        }
        if index > list.len() {
            return Err(out_of_range("insert", index, list.len()));
        }
        self.check_new_insert_lanes(target, &insert)?;
        self.inserts_mut(target)?.insert(index, insert.clone());
        let op = MixerOp::InsertAdded {
            target,
            index: u8_index(index),
            insert,
        };
        Ok((Edit::RemoveInsert { target, index }, Dirty::op(op)))
    }

    fn remove_insert(&mut self, target: StripId, index: usize) -> Applied {
        let list = self.inserts_mut(target)?;
        if index >= list.len() {
            return Err(out_of_range("insert", index, list.len()));
        }
        let insert = list.remove(index);
        let op = MixerOp::InsertRemoved {
            target,
            index: u8_index(index),
        };
        let inverse = Edit::AddInsert {
            target,
            index,
            insert,
        };
        Ok((inverse, Dirty::op(op)))
    }

    fn move_insert(&mut self, target: StripId, from: usize, to: usize) -> Applied {
        let list = self.inserts_mut(target)?;
        let len = list.len();
        if from >= len || to >= len {
            return Err(out_of_range("insert", from.max(to), len));
        }
        let insert = list.remove(from);
        list.insert(to, insert);
        let op = MixerOp::InsertMoved {
            target,
            from: u8_index(from),
            to: u8_index(to),
        };
        let inverse = Edit::MoveInsert {
            target,
            from: to,
            to: from,
        };
        Ok((inverse, Dirty::op(op)))
    }

    fn set_insert_param(&mut self, target: StripId, index: usize, change: ParamChange) -> Applied {
        let ParamChange { key, value } = change;
        if value.is_some_and(|v| !v.is_finite()) {
            return Err(EditError::Invalid(format!(
                "insert parameter \"{key}\" must be finite"
            )));
        }
        let insert = self.insert_mut(target, index)?;
        let kind = insert.kind;
        let old = match value {
            Some(v) => insert.params.insert(key.clone(), v),
            None => insert.params.remove(&key),
        };
        let inverse = Edit::SetInsertParam {
            target,
            index,
            key: key.clone(),
            value: old,
        };
        // A lane of the sweep's rate starts or stops driving with the sync.
        let synced = key == SYNC_KEY;
        let op = MixerOp::InsertParam {
            target,
            index: u8_index(index),
            kind,
            key,
            value,
        };
        let mut dirty = Dirty::op(op);
        if synced {
            dirty.tracks.extend(self.tracks_with_lanes());
        }
        Ok((inverse, dirty))
    }

    fn set_insert_bypass(&mut self, target: StripId, index: usize, bypass: bool) -> Applied {
        let insert = self.insert_mut(target, index)?;
        let old = std::mem::replace(&mut insert.bypass, bypass);
        let inverse = Edit::SetInsertBypass {
            target,
            index,
            bypass: old,
        };
        let op = MixerOp::InsertBypass {
            target,
            index: u8_index(index),
            value: bypass,
        };
        Ok((inverse, Dirty::op(op)))
    }

    fn set_insert_sidechain(
        &mut self,
        target: StripId,
        index: usize,
        sidechain: Option<SidechainModel>,
    ) -> Applied {
        let insert = self.insert_mut(target, index)?;
        let old = std::mem::replace(&mut insert.sidechain, sidechain);
        let inverse = Edit::SetInsertSidechain {
            target,
            index,
            sidechain: old,
        };
        let op = MixerOp::InsertSidechain {
            target,
            index: u8_index(index),
        };
        Ok((inverse, Dirty::op(op)))
    }

    // ---- sends ----

    fn add_send(&mut self, target: StripId, index: usize, mut send: SendModel) -> Applied {
        send.level_db = clamp_send_db(send.level_db);
        let slot = self.return_slot(send.to)?;
        let sends = self.sends_mut(target)?;
        if sends.iter().any(|s| s.to == send.to) {
            return Err(EditError::Duplicate(format!(
                "send to return {}",
                send.to.0
            )));
        }
        if index > sends.len() {
            return Err(out_of_range("send", index, sends.len()));
        }
        sends.insert(index, send);
        let op = MixerOp::SendSet {
            target,
            to: send.to,
            slot,
            send: Some(send),
            level_only: false,
        };
        Ok((Edit::RemoveSend { target, index }, Dirty::op(op)))
    }

    fn remove_send(&mut self, target: StripId, index: usize) -> Applied {
        let sends = self.sends_mut(target)?;
        let send = *sends
            .get(index)
            .ok_or_else(|| out_of_range("send", index, sends.len()))?;
        let slot = self.return_slot(send.to)?;
        self.sends_mut(target)?.remove(index);
        let op = MixerOp::SendSet {
            target,
            to: send.to,
            slot,
            send: None,
            level_only: false,
        };
        let inverse = Edit::AddSend {
            target,
            index,
            send,
        };
        Ok((inverse, Dirty::op(op)))
    }

    fn set_send(&mut self, target: StripId, index: usize, mut send: SendModel) -> Applied {
        send.level_db = clamp_send_db(send.level_db);
        let slot = self.return_slot(send.to)?;
        let sends = self.sends_mut(target)?;
        let len = sends.len();
        let cur = sends
            .get_mut(index)
            .ok_or_else(|| out_of_range("send", index, len))?;
        if cur.to != send.to {
            return Err(EditError::Invalid(
                "a send cannot change its return".to_string(),
            ));
        }
        let old = std::mem::replace(cur, send);
        let op = MixerOp::SendSet {
            target,
            to: send.to,
            slot,
            send: Some(send),
            level_only: old.pre_fader == send.pre_fader,
        };
        let inverse = Edit::SetSend {
            target,
            index,
            send: old,
        };
        Ok((inverse, Dirty::op(op)))
    }

    // ---- returns ----

    fn check_new_return(&self, index: usize, ret: &ReturnModel) -> Result<(), EditError> {
        let returns = &self.mixer.returns;
        if index > returns.len() {
            return Err(out_of_range("return", index, returns.len()));
        }
        if returns.len() >= MAX_RETURNS {
            return Err(EditError::Invalid(format!(
                "at most {MAX_RETURNS} returns are supported"
            )));
        }
        if returns.iter().any(|r| r.id == ret.id) {
            return Err(EditError::Duplicate(format!("return {}", ret.id.0)));
        }
        if usize::from(ret.slot.0) >= MAX_RETURNS {
            return Err(EditError::Invalid(format!(
                "return slot {} is out of range",
                ret.slot.0
            )));
        }
        if returns.iter().any(|r| r.slot == ret.slot) {
            return Err(EditError::Duplicate(format!("return slot {}", ret.slot.0)));
        }
        Ok(())
    }

    fn check_new_return_strip(&self, ret: &ReturnModel) -> Result<(), EditError> {
        let owner = format!("return \"{}\"", ret.name);
        let mut problems = Vec::new();
        check_return_rules(std::slice::from_ref(ret), &mut problems);
        check_strip_limits(&owner, &ret.strip, &mut problems);
        let (returns, tracks) = self.mixer_sets();
        let returns: BTreeSet<ReturnId> = returns.into_iter().chain([ret.id]).collect();
        check_strip_refs(&owner, &ret.strip, &returns, &tracks, &mut problems);
        problems_to_result(problems)
    }

    fn add_return(&mut self, index: usize, mut ret: ReturnModel) -> Applied {
        self.check_new_return(index, &ret)?;
        clamp_return_strip(&mut ret.strip);
        self.check_new_return_strip(&ret)?;
        let id = ret.id;
        self.bump_id(id.0);
        self.mixer.returns.insert(index, ret);
        let snapshot = self.strip_snapshot(StripId::Return(id));
        let op = MixerOp::ReturnAdded(Box::new(snapshot.expect("the return was just added")));
        Ok((Edit::RemoveReturn { id }, Dirty::op(op)))
    }

    fn remove_return(&mut self, id: ReturnId) -> Applied {
        let ri = self.return_index(id)?;
        if let Some(t) = self
            .tracks
            .iter()
            .find(|t| t.strip.sends.iter().any(|s| s.to == id))
        {
            return Err(EditError::InUse(format!(
                "return {} is the target of a send on track \"{}\"",
                id.0, t.name
            )));
        }
        if let Some((patch, _)) = self
            .channels
            .iter()
            .find(|(_, strip)| strip.sends.iter().any(|s| s.to == id))
        {
            return Err(EditError::InUse(format!(
                "return {} is the target of a send on the channel of patch {}",
                id.0, patch.0
            )));
        }
        let ret = self.mixer.returns.remove(ri);
        let op = MixerOp::ReturnRemoved { slot: ret.slot };
        let inverse = Edit::AddReturn { index: ri, ret };
        Ok((inverse, Dirty::op(op)))
    }
}
