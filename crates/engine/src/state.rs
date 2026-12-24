//! Introspection of the engine's mixer (`Engine::mixer_state`), for tests and
//! diagnostics. Not real-time safe: it allocates.
//!
//! Every value is the target as last set (after the engine's clamp), never a
//! smoothed value, so two engines that received the same final state through
//! different command histories compare equal at once.

use project::ids::MAX_TRACKS;
use project::model::{EffectKind, PanLaw};
use project::routing::RoutingTable;

use crate::effects::param_descs;
use crate::engine::InstrumentSlot;
use crate::master::MasterChain;
use crate::mixer::level::send_is_off;
use crate::mixer::{InsertSlot, Mixer, Strip};
use crate::synth::SynthPatch;

#[derive(Debug, Clone, PartialEq)]
pub struct InsertState {
    pub kind: EffectKind,
    pub bypass: bool,
    /// Every described parameter, ascending by id.
    pub params: Vec<(u16, f32)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct StripState {
    pub trim_db: f32,
    pub fader_db: f32,
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub solo_safe: bool,
    /// `(return slot, level_db, pre_fader)`; only sends above -90 dB, sorted
    /// by return slot.
    pub sends: Vec<(u8, f32, bool)>,
    pub inserts: Vec<InsertState>,
}

/// A channel strip: the track slot and the sub it sits on.
#[derive(Debug, Clone, PartialEq)]
pub struct SubState {
    pub track: u8,
    pub sub: u8,
    pub strip: StripState,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MasterState {
    pub fader_db: f32,
    pub limiter_ceiling_db: f32,
    pub limiter_release_ms: f32,
    pub inserts: Vec<InsertState>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct InstrumentState {
    /// The patch last given to a synth.
    pub patch: Option<SynthPatch>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MixerState {
    pub pan_law: PanLaw,
    /// One entry per track slot (64).
    pub tracks: Vec<Option<StripState>>,
    /// One entry per return slot (8).
    pub returns: Vec<Option<StripState>>,
    /// The channel strips that are not neutral, by track slot and sub. A
    /// neutral one sounds like none, and may linger after its settings went
    /// back to the default.
    pub subs: Vec<SubState>,
    pub master: MasterState,
    /// One entry per track slot (64).
    pub instruments: Vec<Option<InstrumentState>>,
    pub routing: RoutingTable,
}

impl InsertState {
    fn of(slot: &InsertSlot) -> Self {
        let n = param_descs(slot.kind).len();
        Self {
            kind: slot.kind,
            bypass: slot.bypass,
            params: (0..n).map(|i| (i as u16, slot.params[i])).collect(),
        }
    }
}

impl StripState {
    const NEUTRAL: Self = Self {
        trim_db: 0.0,
        fader_db: 0.0,
        pan: 0.0,
        mute: false,
        solo: false,
        solo_safe: false,
        sends: Vec::new(),
        inserts: Vec::new(),
    };

    fn of(strip: &Strip) -> Self {
        let mut sends: Vec<_> = strip
            .sends
            .iter()
            .enumerate()
            .filter(|(_, s)| !send_is_off(s.level_db))
            .map(|(r, s)| (r as u8, s.level_db, s.pre_fader()))
            .collect();
        sends.sort_by_key(|s| s.0);
        Self {
            trim_db: strip.trim_db,
            fader_db: strip.fader_db,
            pan: strip.pan,
            mute: strip.mute,
            solo: strip.solo,
            solo_safe: strip.solo_safe,
            sends,
            inserts: strip.inserts().map(InsertState::of).collect(),
        }
    }
}

impl MixerState {
    pub(crate) fn of(
        mixer: &Mixer,
        instruments: &[Option<InstrumentSlot>; MAX_TRACKS],
        master: &MasterChain,
    ) -> Self {
        Self {
            pan_law: mixer.pan_law(),
            tracks: (0..MAX_TRACKS)
                .map(|i| mixer.track(i).map(StripState::of))
                .collect(),
            returns: (0..project::ids::MAX_RETURNS)
                .map(|i| mixer.return_strip(i).map(StripState::of))
                .collect(),
            subs: mixer
                .sub_strips()
                .map(|(track, sub, s)| SubState {
                    track,
                    sub,
                    strip: StripState::of(s),
                })
                .filter(|s| s.strip != StripState::NEUTRAL)
                .collect(),
            master: MasterState {
                fader_db: master.fader_db(),
                limiter_ceiling_db: master.ceiling_db(),
                limiter_release_ms: master.release_ms(),
                inserts: mixer.master().inserts().map(InsertState::of).collect(),
            },
            instruments: instruments
                .iter()
                .map(|s| s.as_ref().map(|s| InstrumentState { patch: s.patch }))
                .collect(),
            routing: mixer.routing().clone(),
        }
    }
}
