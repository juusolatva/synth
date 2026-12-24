//! Instrument channels (M13b, PLAN.md 4.1 and 4.4): the effects, level, pan,
//! mute and sends kept with a patch. The insert, strip and send edits address
//! one as `StripId::Channel`; this module creates its entry on the first write,
//! prunes it when it is back to the default, and refuses what a channel lacks.

use crate::dirty::{MixerOp, StripFlag, StripParam};
use crate::edit::{Applied, Edit, EditError};
use crate::ids::{PatchId, ReturnId, SYNTH_SUB, StripId};
use crate::model::{InstrumentRef, Project, StripModel};

impl Edit {
    /// The channel `edit` writes to, if it addresses one.
    #[must_use]
    pub fn channel(&self) -> Option<PatchId> {
        let (Edit::SetStripParam { target, .. }
        | Edit::SetStripFlag { target, .. }
        | Edit::SetSoloSafe { target, .. }
        | Edit::AddInsert { target, .. }
        | Edit::RemoveInsert { target, .. }
        | Edit::MoveInsert { target, .. }
        | Edit::SetInsertParam { target, .. }
        | Edit::SetInsertBypass { target, .. }
        | Edit::SetInsertSidechain { target, .. }
        | Edit::AddSend { target, .. }
        | Edit::RemoveSend { target, .. }
        | Edit::SetSend { target, .. }) = self
        else {
            return None;
        };
        match *target {
            StripId::Channel(patch) => Some(patch),
            StripId::Track(_) | StripId::Return(_) | StripId::Master => None,
        }
    }
}

/// Refuses the fields a channel does not have, which stay at their defaults.
fn check_channel_edit(edit: &Edit) -> Result<(), EditError> {
    let refusal = match edit {
        Edit::SetStripParam {
            param: StripParam::TrimDb,
            ..
        } => "a channel has no trim",
        Edit::SetStripFlag {
            flag: StripFlag::Solo,
            ..
        } => "a channel has no solo",
        Edit::SetSoloSafe { .. } => "a channel has no solo-safe",
        Edit::AddInsert { insert, .. } if insert.sidechain.is_some() => {
            "a channel insert takes no sidechain"
        }
        Edit::AddInsert { insert, .. } if !insert.automation.is_empty() => {
            "a channel insert takes no automation"
        }
        Edit::SetInsertSidechain {
            sidechain: Some(_), ..
        } => "a channel insert takes no sidechain",
        _ => return Ok(()),
    };
    Err(EditError::Invalid(refusal.to_string()))
}

impl Project {
    /// Applies a mixer edit that addresses the channel of `patch`. The entry
    /// exists while the edit runs and stays only if it differs from the
    /// default, so a failed edit and an inverse leave the map as it was.
    pub(crate) fn apply_channel(&mut self, patch: PatchId, edit: Edit) -> Applied {
        self.patch_index(patch)?;
        check_channel_edit(&edit)?;
        let created = !self.channels.contains_key(&patch);
        if created {
            self.channels.insert(patch, StripModel::default());
        }
        let applied = self.apply_strip_edit(edit);
        let kept = !self.prune_channel(patch);
        let (inverse, mut dirty) = applied?;
        if created && kept {
            dirty.mixer_ops.insert(0, MixerOp::ChannelCreated { patch });
        }
        Ok((inverse, dirty))
    }

    /// Removes the entry of `patch` if it is the default; true if it did.
    fn prune_channel(&mut self, patch: PatchId) -> bool {
        let default = self.channels.get(&patch) == Some(&StripModel::default());
        if default {
            self.channels.remove(&patch);
        }
        default
    }

    /// The channels of the patches `instrument` plays, each with its sub: the
    /// pad's position in the kit, or [`SYNTH_SUB`].
    pub(crate) fn channel_subs(&self, instrument: InstrumentRef) -> Vec<(u8, StripModel)> {
        self.played_patches(instrument)
            .into_iter()
            .filter_map(|(pad, patch)| {
                let strip = self.channels.get(&patch)?;
                Some((pad.unwrap_or(SYNTH_SUB), strip.clone()))
            })
            .collect()
    }

    /// The edits that remove every channel's send to `to`, for deleting that
    /// return in one group.
    #[must_use]
    pub fn channel_send_removals(&self, to: ReturnId) -> Vec<Edit> {
        self.channels
            .iter()
            .filter_map(|(patch, strip)| {
                let index = strip.sends.iter().position(|s| s.to == to)?;
                let target = StripId::Channel(*patch);
                Some(Edit::RemoveSend { target, index })
            })
            .collect()
    }
}
