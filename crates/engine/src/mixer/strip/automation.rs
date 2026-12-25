//! The lane values over the knobs of a strip and of its inserts: what drives
//! them, and what sounds.

use dsp::pan::PanLaw;
use project::ids::{MAX_RETURNS, strip};

use super::super::lane_slots::bits;
use super::super::level::{fader_gain, send_gain, trim_gain};
use super::{InsertSlot, Strip, send_index};
use crate::effects::{MAX_EFFECT_PARAMS, param_descs};

/// The lane slots of a strip: trim, fader, pan, then the send levels.
const TRIM_SLOT: usize = 0;
const FADER_SLOT: usize = 1;
pub(super) const PAN_SLOT: usize = 2;
pub(super) const SEND_SLOT: usize = 3;
pub(super) const STRIP_SLOTS: usize = SEND_SLOT + MAX_RETURNS;

/// The lane slot of an insert's bypass switch, after its parameters'.
const BYPASS_SLOT: usize = MAX_EFFECT_PARAMS;

/// The lane slot of a strip parameter a lane can drive.
pub(super) fn lane_slot(param: u16) -> Option<usize> {
    match param {
        strip::TRIM_DB => Some(TRIM_SLOT),
        strip::FADER_DB => Some(FADER_SLOT),
        strip::PAN => Some(PAN_SLOT),
        p => send_index(p, strip::SEND_LEVEL_DB_BASE).map(|r| SEND_SLOT + r),
    }
}

impl InsertSlot {
    /// Ramps towards the bypass that sounds.
    pub(super) fn aim_wet(&mut self) {
        let lane = self.lanes.get(BYPASS_SLOT);
        let bypass = lane.map_or(self.bypass, |v| v != 0.0);
        self.wet.set_target(if bypass { 0.0 } else { 1.0 });
    }

    /// Puts a lane value over parameter `id` or over the bypass switch.
    pub(crate) fn drive(&mut self, id: u16, value: f32) {
        if id == project::ids::insert::BYPASS {
            if self.lanes.drive(BYPASS_SLOT, value) {
                self.aim_wet();
            }
            return;
        }
        let Some(desc) = param_descs(self.kind).get(usize::from(id)) else {
            return;
        };
        let v = desc.clamp(value);
        if self.lanes.drive(usize::from(id), v) {
            self.effect.0.set_param(id, v);
        }
    }

    /// Goes back to the knob wherever no lane drove since the last sweep.
    fn sweep_lanes(&mut self) {
        for i in bits(self.lanes.sweep()) {
            if i == BYPASS_SLOT {
                self.aim_wet();
            } else {
                self.effect.0.set_param(i as u16, self.params[i]);
            }
        }
    }

    /// Ends the crossfade of a driven bypass at once.
    fn settle_lanes(&mut self) {
        if self.lanes.get(BYPASS_SLOT).is_some() {
            self.wet.snap(self.wet.target());
        }
    }

    /// The lane value over parameter `id` or the bypass switch.
    pub(crate) fn lane_value(&self, id: u16) -> Option<f32> {
        let slot = if id == project::ids::insert::BYPASS {
            BYPASS_SLOT
        } else {
            usize::from(id)
        };
        self.lanes.get(slot)
    }
}

impl Strip {
    /// The value that sounds in lane slot `slot`, over the knob's `base`.
    pub(super) fn sounding(&self, slot: usize, base: f32) -> f32 {
        self.lanes.get(slot).unwrap_or(base)
    }

    /// Points the ramp of lane slot `slot` at what now sounds there. The pan
    /// targets are set in [`begin_block`](Self::begin_block).
    pub(super) fn retarget(&mut self, slot: usize) {
        match slot {
            TRIM_SLOT => {
                let db = self.sounding(slot, self.trim_db);
                self.trim.set_target(trim_gain(db));
            }
            FADER_SLOT => {
                let db = self.sounding(slot, self.fader_db);
                self.fader.set_target(fader_gain(db));
            }
            PAN_SLOT => {}
            _ => {
                let r = slot - SEND_SLOT;
                let db = self.sounding(slot, self.sends[r].level_db);
                self.sends[r].level.set_target(send_gain(db));
            }
        }
    }

    /// Puts a lane value over a strip parameter.
    pub(crate) fn drive(&mut self, param: u16, value: f32) {
        let Some(slot) = lane_slot(param) else {
            return;
        };
        if self.lanes.drive(slot, value) {
            self.retarget(slot);
        }
    }

    /// Goes back to the knob wherever no lane drove since the last sweep, in
    /// the strip and its inserts.
    pub(crate) fn sweep_lanes(&mut self) {
        for slot in bits(self.lanes.sweep()) {
            self.retarget(slot);
        }
        for insert in self.inserts.iter_mut().flatten() {
            insert.sweep_lanes();
        }
    }

    /// Puts the ramps of a strip and inserts that lanes drive straight onto
    /// their targets, so a render starts at the lane and not at the knob.
    pub(crate) fn settle_lanes(&mut self, law: PanLaw) {
        for insert in self.inserts.iter_mut().flatten() {
            insert.settle_lanes();
        }
        if !self.lanes.any() {
            return;
        }
        let trim = trim_gain(self.sounding(TRIM_SLOT, self.trim_db));
        self.trim.snap(trim);
        let fader = fader_gain(self.sounding(FADER_SLOT, self.fader_db));
        self.fader.snap(fader);
        for r in 0..MAX_RETURNS {
            let db = self.sounding(SEND_SLOT + r, self.sends[r].level_db);
            self.sends[r].level.snap(send_gain(db));
        }
        self.snap_pan(law);
    }

    /// The lane value over a strip parameter.
    pub(crate) fn lane_value(&self, param: u16) -> Option<f32> {
        self.lanes.get(lane_slot(param)?)
    }
}
