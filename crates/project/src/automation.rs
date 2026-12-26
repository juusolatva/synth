//! Automation lanes: points in time for one parameter of a track, which the
//! engine follows over the knob value. A lane of the sound, the strip or a
//! send is in [`Track::automation`]; one of an insert effect is in the insert
//! ([`InsertModel::automation`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::compile::{ScoreLane, ScorePoint};
use crate::dirty::StripParam;
use crate::effect_param::{self, param_descs, param_index};
use crate::ids::{MAX_INSERTS, ParamId, ReturnId, insert as insert_ids, strip as strip_ids, synth};
use crate::model::{EffectKind, InsertModel, InstrumentRef, Project, Track};
use crate::patch_param::{self, ParamScale, PatchParamId, log_or_off};
use crate::timing::Tick;
use crate::validate::{FADER_MAX_DB, FADER_MIN_DB, MAX_TICK};

/// The most lanes of one track, those of its inserts included.
pub const MAX_LANES_PER_TRACK: usize = 32;
/// The most points of one lane.
pub const MAX_LANE_POINTS: usize = 4096;
/// The lane key of an insert's bypass switch.
pub const BYPASS_KEY: &str = "bypass";
/// The id of a compiled lane that drives nothing.
pub const NO_ADDRESS: ParamId = ParamId(u32::MAX);

/// Below this level the axis of a fader or send is squeezed to one unit.
const LEVEL_KNEE_DB: f32 = -60.0;

fn is_false(flag: &bool) -> bool {
    !*flag
}

/// One point. `hold`: the value stays until the next point instead of moving
/// in a line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoPoint {
    pub tick: Tick,
    /// In the unit the project stores: Hz, dB, seconds, `glide_ms`.
    pub value: f32,
    #[serde(skip_serializing_if = "is_false")]
    pub hold: bool,
}

/// The points of one parameter.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AutoLane {
    #[serde(skip_serializing_if = "is_false")]
    pub muted: bool,
    /// At least one, strictly increasing in tick.
    pub points: Vec<AutoPoint>,
}

/// A parameter of a track that is not in an insert. It is saved, so it names
/// no slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum TrackParam {
    Strip(StripParam),
    /// The level of the send to a return.
    Send(ReturnId),
    /// A parameter of the synth, or of the drum pad on the note `pad`.
    Sound {
        pad: Option<u8>,
        param: PatchParamId,
    },
}

impl TrackParam {
    /// The return of a send.
    #[must_use]
    pub fn send(self) -> Option<ReturnId> {
        match self {
            Self::Send(to) => Some(to),
            Self::Strip(_) | Self::Sound { .. } => None,
        }
    }
}

/// The address of a lane on a track, as edits use it.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LaneTarget {
    Track(TrackParam),
    Insert {
        index: usize,
        /// An effect parameter's key, or [`BYPASS_KEY`].
        key: String,
    },
}

impl Track {
    /// Every lane: the track's own in key order, then the inserts' by
    /// position and key.
    pub fn lanes(&self) -> impl Iterator<Item = (LaneTarget, &AutoLane)> {
        let own = self
            .automation
            .iter()
            .map(|(param, lane)| (LaneTarget::Track(*param), lane));
        let inserts = self.strip.inserts.iter().enumerate();
        own.chain(inserts.flat_map(|(index, insert)| {
            insert.automation.iter().map(move |(key, lane)| {
                let key = key.clone();
                (LaneTarget::Insert { index, key }, lane)
            })
        }))
    }

    /// The lane of `target`.
    #[must_use]
    pub fn lane(&self, target: &LaneTarget) -> Option<&AutoLane> {
        match target {
            LaneTarget::Track(param) => self.automation.get(param),
            LaneTarget::Insert { index, key } => {
                self.strip.inserts.get(*index)?.automation.get(key)
            }
        }
    }

    #[must_use]
    pub fn lane_count(&self) -> usize {
        let inserts = self.strip.inserts.iter().map(|i| i.automation.len());
        self.automation.len() + inserts.sum::<usize>()
    }

    #[must_use]
    pub fn has_lanes(&self) -> bool {
        self.lane_count() > 0
    }

    /// The returns that send lanes name, whether or not they are there.
    pub(crate) fn lane_returns(&self) -> impl Iterator<Item = ReturnId> {
        self.automation.keys().filter_map(|p| p.send())
    }
}

/// The axis on which a segment is a straight line, which a graph draws too.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Curve {
    Linear,
    Log,
    /// Log, with off (0) below the floor.
    LogOrOff {
        floor: f32,
    },
    /// A fader or send in dB: linear down to -60 dB, and all below that is
    /// one more unit, so a fade to -inf is spread over its whole length.
    Level,
}

/// The range and curve of an automated parameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoParam {
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub curve: Curve,
    /// Whole numbers only, with no line between points.
    pub stepped: bool,
}

impl AutoParam {
    const fn continuous((min, max, default): (f32, f32, f32), curve: Curve) -> Self {
        Self {
            min,
            max,
            default,
            curve,
            stepped: false,
        }
    }

    const fn stepped((min, max, default): (f32, f32, f32)) -> Self {
        Self {
            stepped: true,
            ..Self::continuous((min, max, default), Curve::Linear)
        }
    }

    /// `v` in the range, as the knob of the parameter clamps it.
    #[must_use]
    pub fn clamp(&self, v: f32) -> f32 {
        if let Curve::LogOrOff { floor } = self.curve {
            return log_or_off(v, floor..=self.max);
        }
        if v.is_nan() {
            return self.default;
        }
        let v = v.clamp(self.min, self.max);
        if self.stepped { v.round() } else { v }
    }

    /// The place of a value on the curve's axis.
    #[must_use]
    pub fn to_pos(&self, v: f32) -> f32 {
        let v = self.clamp(v);
        match self.curve {
            Curve::Linear => v,
            Curve::Log => v.log2(),
            // Off is one octave below the floor.
            Curve::LogOrOff { floor } if v <= 0.0 => floor.log2() - 1.0,
            Curve::LogOrOff { .. } => v.log2(),
            Curve::Level if v >= LEVEL_KNEE_DB => v,
            Curve::Level => LEVEL_KNEE_DB + (v - LEVEL_KNEE_DB) / -LEVEL_KNEE_DB,
        }
    }

    /// The value at a place on the axis.
    #[must_use]
    pub fn from_pos(&self, p: f32) -> f32 {
        let v = match self.curve {
            Curve::Linear => p,
            Curve::Log => p.exp2(),
            Curve::LogOrOff { floor } if p < floor.log2() - 0.5 => 0.0,
            Curve::LogOrOff { floor } => p.exp2().max(floor),
            Curve::Level if p >= LEVEL_KNEE_DB => p,
            Curve::Level => LEVEL_KNEE_DB + (p - LEVEL_KNEE_DB) * -LEVEL_KNEE_DB,
        };
        self.clamp(v)
    }
}

fn strip_info(param: StripParam) -> AutoParam {
    match param {
        StripParam::TrimDb => AutoParam::continuous((-60.0, 24.0, 0.0), Curve::Linear),
        StripParam::FaderDb => {
            AutoParam::continuous((FADER_MIN_DB, FADER_MAX_DB, 0.0), Curve::Level)
        }
        StripParam::Pan => AutoParam::continuous((-1.0, 1.0, 0.0), Curve::Linear),
    }
}

/// `None` for the voice count (changing it releases the held notes), for
/// what a mod slot connects (only its amount moves) and for an unknown id.
fn sound_info(param: PatchParamId) -> Option<AutoParam> {
    let wiring = param
        .mod_slot()
        .is_some_and(|(_, f)| f != synth::ModField::Amount);
    if param.0 == synth::VOICES || wiring {
        return None;
    }
    let desc = patch_param::desc(param)?;
    let range = (desc.min, desc.max, desc.default);
    Some(match desc.scale {
        ParamScale::Linear => AutoParam::continuous(range, Curve::Linear),
        ParamScale::Log => AutoParam::continuous(range, Curve::Log),
        ParamScale::Stepped => AutoParam::stepped(range),
        ParamScale::LogOrOff { floor, .. } => {
            AutoParam::continuous((0.0, desc.max, 0.0), Curve::LogOrOff { floor })
        }
    })
}

/// The keys of a modulation effect's sweep.
const RATE_KEY: &str = "rate_hz";
const SYNC_KEY: &str = "sync";

fn effect_info(kind: EffectKind, key: &str) -> Option<AutoParam> {
    if key == BYPASS_KEY {
        return Some(AutoParam::stepped((0.0, 1.0, 0.0)));
    }
    let desc = param_descs(kind).get(usize::from(param_index(kind, key)?))?;
    let range = (desc.min, desc.max, desc.default);
    Some(match desc.scale {
        effect_param::ParamScale::Linear => AutoParam::continuous(range, Curve::Linear),
        effect_param::ParamScale::Log => AutoParam::continuous(range, Curve::Log),
        effect_param::ParamScale::Stepped => AutoParam::stepped(range),
    })
}

/// Range and curve of a target, `None` if it cannot be automated. For an
/// insert, `kind` is the effect's.
#[must_use]
pub fn param_info(target: &LaneTarget, kind: Option<EffectKind>) -> Option<AutoParam> {
    match target {
        LaneTarget::Track(TrackParam::Strip(param)) => Some(strip_info(*param)),
        LaneTarget::Track(TrackParam::Send(_)) => Some(AutoParam::continuous(
            (FADER_MIN_DB, FADER_MAX_DB, FADER_MIN_DB),
            Curve::Level,
        )),
        LaneTarget::Track(TrackParam::Sound { param, .. }) => sound_info(*param),
        LaneTarget::Insert { key, .. } => effect_info(kind?, key),
    }
}

/// Where a lane's value goes, and the factor to the engine's unit.
#[derive(Debug, Clone, Copy)]
struct Address {
    id: ParamId,
    scale: f32,
}

fn address(id: ParamId) -> Address {
    Address { id, scale: 1.0 }
}

fn send_address(project: &Project, track: &Track, to: ReturnId) -> Option<Address> {
    track.strip.sends.iter().find(|s| s.to == to)?;
    let slot = project.mixer.returns.iter().find(|r| r.id == to)?.slot;
    let param = strip_ids::SEND_LEVEL_DB_BASE + u16::from(slot.0);
    Some(address(ParamId::track_strip(track.slot, param)))
}

/// `None` if the track's instrument has no such parameter now, or its sound
/// does nothing with it.
fn sound_address(
    project: &Project,
    track: &Track,
    (pad, param): (Option<u8>, PatchParamId),
) -> Option<Address> {
    let (patch, index) = match (track.instrument, pad) {
        (InstrumentRef::Synth(id), None) => (id, param.0),
        (InstrumentRef::DrumKit(id), Some(note)) => {
            let pads = &project.kit(id)?.pads;
            let at = pads.iter().position(|p| p.note == note)?;
            let index = synth::pad_param(u8::try_from(at).ok()?, param.0);
            (pads[at].patch(), index)
        }
        _ => return None,
    };
    let patch = project.patch(patch)?;
    patch.get_param(param)?;
    if !patch_param::acts_on(patch.model, param) {
        return None;
    }
    Some(Address {
        id: ParamId::synth(track.slot, index),
        scale: patch_param::desc(param)?.engine_value(1.0),
    })
}

/// Whether the sweep of `insert` follows the tempo all the time, so that its
/// free rate does nothing: its `sync` lane says so, or without one its knob.
#[must_use]
pub fn rate_is_synced(insert: &InsertModel) -> bool {
    let Some(desc) =
        param_index(insert.kind, SYNC_KEY).map(|i| param_descs(insert.kind)[usize::from(i)])
    else {
        return false;
    };
    let on = |value: f32| desc.clamp(value) >= 1.0;
    match insert.automation.get(SYNC_KEY) {
        Some(lane) if !lane.muted && !lane.points.is_empty() => {
            lane.points.iter().all(|p| on(p.value))
        }
        _ => on(insert.params.get(SYNC_KEY).copied().unwrap_or(desc.default)),
    }
}

/// `None` if the insert has no such parameter.
fn insert_address(track: &Track, index: usize, key: &str) -> Option<Address> {
    let kind = track.strip.inserts.get(index)?.kind;
    let param = if key == BYPASS_KEY {
        insert_ids::BYPASS
    } else {
        param_index(kind, key)?
    };
    let at = u8::try_from(index).ok().filter(|_| index < MAX_INSERTS)?;
    Some(address(ParamId::track_insert(track.slot, at, param)))
}

fn lane_address(project: &Project, track: &Track, target: &LaneTarget) -> Option<Address> {
    let strip = |param| Some(address(ParamId::track_strip(track.slot, param)));
    match target {
        LaneTarget::Track(TrackParam::Strip(param)) => strip(match param {
            StripParam::TrimDb => strip_ids::TRIM_DB,
            StripParam::FaderDb => strip_ids::FADER_DB,
            StripParam::Pan => strip_ids::PAN,
        }),
        LaneTarget::Track(TrackParam::Send(to)) => send_address(project, track, *to),
        LaneTarget::Track(TrackParam::Sound { pad, param }) => {
            sound_address(project, track, (*pad, *param))
        }
        LaneTarget::Insert { index, key } => insert_address(track, *index, key),
    }
}

/// Whether a lane of `target` would be heard on `track` as it is now. One that
/// would not is inert. The lane of a synced sweep's rate is, but the engine
/// gets it all the same: a knob can hold the `sync` lane off as the song plays.
#[must_use]
pub fn drives_a_parameter(project: &Project, track: &Track, target: &LaneTarget) -> bool {
    lane_address(project, track, target).is_some() && !is_unused_rate(track, target)
}

fn is_unused_rate(track: &Track, target: &LaneTarget) -> bool {
    let LaneTarget::Insert { index, key } = target else {
        return false;
    };
    key == RATE_KEY && track.strip.inserts.get(*index).is_some_and(rate_is_synced)
}

/// The compiled curve of the lane of `target`, also of a muted one or
/// one that is not heard (which gets [`NO_ADDRESS`] if it has nothing to drive). `None` if the track
/// has no such lane or its parameter is unknown.
#[must_use]
pub fn compile_lane(project: &Project, track: &Track, target: &LaneTarget) -> Option<ScoreLane> {
    let lane = track.lane(target)?;
    let kind = match target {
        LaneTarget::Track(_) => None,
        LaneTarget::Insert { index, .. } => track.strip.inserts.get(*index).map(|i| i.kind),
    };
    let param = param_info(target, kind)?;
    let points = lane.points.iter().map(|p| ScorePoint {
        tick: p.tick,
        pos: param.to_pos(p.value),
        value: param.clamp(p.value),
        hold: p.hold,
    });
    let found = lane_address(project, track, target);
    Some(ScoreLane {
        id: found.map_or(NO_ADDRESS, |a| a.id),
        param,
        scale: found.map_or(1.0, |a| a.scale),
        points: points.collect(),
    })
}

/// The lanes of `track` the engine follows: not muted and driving something.
pub(crate) fn compile_lanes(project: &Project, track: &Track) -> Box<[ScoreLane]> {
    track
        .lanes()
        .filter(|(_, lane)| !lane.muted && !lane.points.is_empty())
        .filter_map(|(target, _)| compile_lane(project, track, &target))
        .filter(|lane| lane.id != NO_ADDRESS)
        .collect()
}

/// Clamps the values; those of an unknown parameter only have to be finite.
pub(crate) fn settle_values(lane: &mut AutoLane, param: Option<AutoParam>) {
    for point in &mut lane.points {
        point.value = match param {
            Some(param) => param.clamp(point.value),
            None if point.value.is_finite() => point.value,
            None => 0.0,
        };
    }
}

/// What a load repairs: ticks in range, points in order, values clamped.
fn normalize_lane(lane: &mut AutoLane, param: Option<AutoParam>) {
    for point in &mut lane.points {
        point.tick = point.tick.clamp(0, MAX_TICK);
    }
    lane.points.sort_by_key(|p| p.tick);
    settle_values(lane, param);
}

/// Normalises the track's own lanes and drops the empty ones.
pub(crate) fn normalize_track_lanes(lanes: &mut BTreeMap<TrackParam, AutoLane>) {
    lanes.retain(|_, lane| !lane.points.is_empty());
    for (param, lane) in lanes {
        normalize_lane(lane, param_info(&LaneTarget::Track(*param), None));
    }
}

/// [`normalize_track_lanes`] for the lanes of an insert.
pub(crate) fn normalize_insert_lanes(insert: &mut InsertModel) {
    insert.automation.retain(|_, lane| !lane.points.is_empty());
    for (key, lane) in &mut insert.automation {
        normalize_lane(lane, effect_info(insert.kind, key));
    }
}

/// The rule the points of a lane break, if any.
pub(crate) fn lane_problem(lane: &AutoLane) -> Option<&'static str> {
    let points = &lane.points;
    if points.is_empty() {
        Some("a lane needs a point")
    } else if points.len() > MAX_LANE_POINTS {
        Some("a lane has too many points")
    } else if points.iter().any(|p| !(0..=MAX_TICK).contains(&p.tick)) {
        Some("a point is outside the song")
    } else if points.windows(2).any(|w| w[1].tick <= w[0].tick) {
        Some("points must be strictly increasing in tick")
    } else {
        None
    }
}

/// Reports the problems of a track's lanes: its own and its inserts'.
pub(crate) fn check_track_lanes(
    owner: &str,
    (own, inserts): (&BTreeMap<TrackParam, AutoLane>, &[InsertModel]),
    problems: &mut Vec<String>,
) {
    let lanes = || {
        let of_inserts = inserts.iter().flat_map(|i| i.automation.values());
        own.values().chain(of_inserts)
    };
    let count = lanes().count();
    if count > MAX_LANES_PER_TRACK {
        problems.push(format!(
            "{owner}: {count} automation lanes, but at most {MAX_LANES_PER_TRACK} are supported"
        ));
    }
    let broken = lanes().filter_map(lane_problem);
    problems.extend(broken.map(|problem| format!("{owner}: {problem}")));
    let unknown = own
        .keys()
        .filter(|&&param| param_info(&LaneTarget::Track(param), None).is_none());
    problems.extend(unknown.map(|param| format!("{owner}: {param:?} cannot be automated")));
}

/// Reports lanes on an insert that is not on a track.
pub(crate) fn check_no_lanes(owner: &str, inserts: &[InsertModel], problems: &mut Vec<String>) {
    if inserts.iter().any(|i| !i.automation.is_empty()) {
        problems.push(format!("{owner}: only a track's inserts take automation"));
    }
}
