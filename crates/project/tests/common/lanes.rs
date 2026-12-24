//! Fixtures of the automation tests.

use project::Edit;
use project::automation::{AutoLane, AutoPoint, BYPASS_KEY, LaneTarget, TrackParam};
use project::dirty::StripParam;
use project::ids::synth;
use project::model::{
    EffectKind, InsertModel, InstrumentRef, KitSpec, PadSource, PadSpec, Project,
};
use project::patch_param::PatchParamId;

use super::*;

pub fn point(tick: i64, value: f32) -> AutoPoint {
    AutoPoint {
        tick,
        value,
        hold: false,
    }
}

pub fn lane(points: &[(i64, f32)]) -> AutoLane {
    AutoLane {
        muted: false,
        points: points.iter().map(|&(t, v)| point(t, v)).collect(),
    }
}

pub fn fader() -> LaneTarget {
    LaneTarget::Track(TrackParam::Strip(StripParam::FaderDb))
}

pub fn send(to: ReturnId) -> LaneTarget {
    LaneTarget::Track(TrackParam::Send(to))
}

pub fn sound(pad: Option<u8>, param: u16) -> LaneTarget {
    let param = PatchParamId(param);
    LaneTarget::Track(TrackParam::Sound { pad, param })
}

pub fn cutoff() -> LaneTarget {
    sound(None, synth::FILTER_CUTOFF_HZ)
}

pub fn of_insert(index: usize, key: &str) -> LaneTarget {
    let key = key.to_string();
    LaneTarget::Insert { index, key }
}

pub fn set_lane(track: TrackId, target: LaneTarget, lane: AutoLane) -> Edit {
    Edit::SetLane {
        track,
        target,
        lane: Some(lane),
    }
}

/// A Filter insert with lanes on its cutoff and its bypass.
pub fn automated_filter() -> InsertModel {
    let mut filter = insert(EffectKind::Filter);
    filter
        .automation
        .insert("cutoff_hz".into(), lane(&[(0, 500.0), (960, 2000.0)]));
    filter
        .automation
        .insert(BYPASS_KEY.into(), lane(&[(0, 0.0), (1920, 1.0)]));
    filter
}

/// [`base`] with a kit (id 20, pads on notes 36 and 38 playing patches 2
/// and 1).
pub fn with_kit() -> Project {
    let mut p = base();
    let pad = |note, patch| PadSpec {
        note,
        source: PadSource::Patch(PatchId(patch)),
        ..PadSpec::default()
    };
    let kit = KitSpec {
        id: project::ids::KitId(20),
        name: "Kit".into(),
        pads: vec![pad(36, 2), pad(38, 1)],
    };
    p.apply(Edit::AddKit { kit }).expect("kit added");
    p
}

/// Gives the track at `index` the kit of [`with_kit`].
pub fn to_kit(p: &Project, index: usize) -> Edit {
    let t = &p.tracks[index];
    Edit::SetTrackProps {
        id: t.id,
        name: t.name.clone(),
        color: t.color,
        instrument: InstrumentRef::DrumKit(project::ids::KitId(20)),
        armed: t.armed,
    }
}
