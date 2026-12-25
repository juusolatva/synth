//! Lane edits for the mirror tests, described by plain numbers and resolved
//! against the project at the time they run.

use engine::Engine;
use project::automation::{AutoLane, AutoPoint, BYPASS_KEY, LaneTarget, TrackParam, param_info};
use project::compile::Score;
use project::dirty::StripParam;
use project::edit::Edit;
use project::ids::{StripId, synth};
use project::model::{InstrumentRef, Project, SendModel, Track};
use project::patch_param::PatchParamId;
use proptest::prelude::*;

use crate::App;

/// A lane of some parameter of the track `t` picks: made, muted, moved or
/// removed, or its knob turned, as `shape` says. All modulo what is there.
#[derive(Debug, Clone, Copy)]
pub(super) struct LaneAction {
    pub t: u8,
    pub which: u8,
    pub shape: u8,
}

pub(super) fn lane_action() -> impl Strategy<Value = LaneAction> {
    (0u8..4, 0u8..32, 0u8..16).prop_map(|(t, which, shape)| LaneAction { t, which, shape })
}

fn sound(project: &Project, track: &Track, which: u8) -> Option<TrackParam> {
    let pad = match track.instrument {
        InstrumentRef::Synth(_) => None,
        InstrumentRef::DrumKit(id) => {
            let pads = &project.kit(id)?.pads;
            Some(pads[usize::from(which) % pads.len()].note)
        }
    };
    let ids = [synth::FILTER_CUTOFF_HZ, synth::FILTER_RESONANCE];
    let param = PatchParamId(ids[usize::from(which) % ids.len()]);
    Some(TrackParam::Sound { pad, param })
}

/// The first kinds are the knobs the random edits turn most.
fn target(project: &Project, track: &Track, which: u8) -> Option<LaneTarget> {
    let (kind, n) = (which % 8, usize::from(which / 8));
    let strip = |p| Some(LaneTarget::Track(TrackParam::Strip(p)));
    match kind {
        0 => strip(StripParam::FaderDb),
        1 => strip(StripParam::TrimDb),
        2 => strip(StripParam::Pan),
        3 => {
            let returns = &project.mixer.returns;
            let ret = returns.get(n % returns.len().max(1))?;
            Some(LaneTarget::Track(TrackParam::Send(ret.id)))
        }
        4 => sound(project, track, which / 8).map(LaneTarget::Track),
        _ => {
            let inserts = &track.strip.inserts;
            let index = n % inserts.len().max(1);
            let descs = engine::effects::param_descs(inserts.get(index)?.kind);
            let key = match kind {
                5 => BYPASS_KEY,
                _ => descs[(n / 2 + usize::from(kind - 6)) % descs.len()].key,
            };
            let key = key.to_owned();
            Some(LaneTarget::Insert { index, key })
        }
    }
}

fn new_lane(track: &Track, target: &LaneTarget, shape: u8) -> Option<AutoLane> {
    let kind = match target {
        LaneTarget::Track(_) => None,
        LaneTarget::Insert { index, .. } => Some(track.strip.inserts.get(*index)?.kind),
    };
    let param = param_info(target, kind)?;
    let (low, high) = (param.to_pos(param.min), param.to_pos(param.max));
    let point = |tick, at: u8| AutoPoint {
        tick,
        value: param.from_pos(low + f32::from(at % 8) / 7.0 * (high - low)),
        hold: false,
    };
    let mut points = vec![point(0, shape)];
    if shape > 5 {
        points.push(point(960, shape + 3));
    }
    Some(AutoLane {
        muted: shape == 1,
        points,
    })
}

/// The shapes from here on turn the knob of a lane that is there.
const TURN: u8 = 8;

/// The knob of `target` set to `value`, as the screens set it.
fn knob_edit(p: &Project, track: &Track, target: &LaneTarget, value: f32) -> Option<Edit> {
    let on = StripId::Track(track.id);
    Some(match target {
        LaneTarget::Track(TrackParam::Strip(param)) => Edit::SetStripParam {
            target: on,
            param: *param,
            value,
        },
        LaneTarget::Track(TrackParam::Send(to)) => {
            let index = track.strip.sends.iter().position(|s| s.to == *to)?;
            let send = SendModel {
                level_db: value,
                ..track.strip.sends[index]
            };
            Edit::SetSend {
                target: on,
                index,
                send,
            }
        }
        LaneTarget::Track(TrackParam::Sound { pad, param }) => {
            let patch = match pad {
                None => p.played_patches(track.instrument).first()?.1,
                Some(note) => {
                    let InstrumentRef::DrumKit(kit) = track.instrument else {
                        return None;
                    };
                    p.kit(kit)?.pads.iter().find(|x| x.note == *note)?.patch()
                }
            };
            Edit::SetPatchParam {
                patch,
                id: *param,
                value,
            }
        }
        LaneTarget::Insert { index, key } if key == BYPASS_KEY => Edit::SetInsertBypass {
            target: on,
            index: *index,
            bypass: value > 0.5,
        },
        LaneTarget::Insert { index, key } => Edit::SetInsertParam {
            target: on,
            index: *index,
            key: key.clone(),
            value: Some(value),
        },
    })
}

/// Turns the knob of one of the lanes of the song.
fn turn(p: &Project, a: LaneAction) -> Option<Edit> {
    let lanes: Vec<(&Track, LaneTarget)> = p
        .tracks
        .iter()
        .flat_map(|t| t.lanes().map(move |(target, _)| (t, target)))
        .collect();
    let at = usize::from(a.which) + 32 * usize::from(a.t);
    let (track, target) = lanes.get(at % lanes.len().max(1))?;
    let lane = new_lane(track, target, a.shape)?;
    knob_edit(p, track, target, lane.points[0].value)
}

/// The edit `a` means in the project `p`, if it means anything there.
pub(super) fn lane_edit(p: &Project, a: LaneAction) -> Option<Edit> {
    if a.shape >= TURN {
        return turn(p, a);
    }
    let track = p.tracks.get(usize::from(a.t) % p.tracks.len().max(1))?;
    let mut target = target(p, track, a.which)?;
    let mut lane = None;
    if a.shape == 0 {
        // Removes a lane that is there, or makes one.
        let there: Vec<LaneTarget> = track.lanes().map(|(t, _)| t).collect();
        match there.get(usize::from(a.which) % there.len().max(1)) {
            Some(found) => target = found.clone(),
            None => lane = new_lane(track, &target, 2),
        }
    } else {
        lane = new_lane(track, &target, a.shape);
    }
    Some(Edit::SetLane {
        track: track.id,
        target,
        lane,
    })
}

/// Makes a lane of every kind the tracks have, for tests whose own steps only
/// move and remove what carries them.
pub(super) fn seed_lanes(app: &mut App) {
    for t in 0..2 {
        for which in [0, 2, 3, 4, 5, 6, 14] {
            let action = LaneAction { t, which, shape: 3 };
            if let Some(edit) = lane_edit(&app.project, action) {
                let _ = app.edit("Lane", edit, None);
            }
        }
    }
}

/// [`check_driven`] of the engine a mirrored app feeds.
pub(super) fn check_mirrored(app: &App) {
    let mirror = app.recorder.as_ref().and_then(|r| r.mirror.as_ref());
    let engine = &mirror.expect("a mirrored app").engine;
    check_driven(app, engine, engine.score().expect("a score was sent"));
}

/// Every lane of the engine's score drives, unless the app knows of a knob
/// that holds it, or that the lane waits for a held knob to be let go: a hold
/// the app missed would never end.
pub(super) fn check_driven(app: &App, engine: &Engine, score: &Score) {
    let lanes = score.tracks.iter().flatten().flat_map(|t| &t.lanes);
    for lane in lanes {
        let driven = engine.lane_value(lane.id).is_some();
        assert!(
            driven || app.lane_hold.holds(lane.id) || app.lane_hold.stray_waits(),
            "{:?} is not driven and no knob is known to hold it",
            lane.id
        );
    }
}
