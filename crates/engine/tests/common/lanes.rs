//! A song with automation lanes and an engine that plays it, for the
//! automation tests.
#![allow(dead_code)] // each test binary uses a different subset

use engine::{Command, Engine, EngineHandle, TransportCmd};
use project::automation::{AutoLane, AutoPoint, LaneTarget, TrackParam, compile_lane};
use project::compile::ScoreLane;
use project::dirty::StripParam;
use project::ids::{PatchId, ReturnId, Slot, StripId, synth};
use project::model::{
    EffectKind, InsertModel, InstrumentRef, LoopRegion, Project, ReturnModel, SendModel, TempoPoint,
};
use project::patch_param::PatchParamId;
use project::timing::{Tick, tempo_segments, tick_at};

use super::rig::{SR, bare, drum_project, render_blocks, send, send_batch};
use super::{BAR, BEAT, clip, compile, note, pattern};

/// A tempo at which ticks do not fall on whole frames.
pub const BPM: f32 = 130.0;

/// The track of [`song`] plays two bars of held chords on a factory synth
/// preset, in slot 0.
pub fn song() -> Project {
    playing(InstrumentRef::Synth(PatchId(1)))
}

/// [`song`] on another instrument of [`drum_project`].
pub fn playing(instrument: InstrumentRef) -> Project {
    let mut p = drum_project(instrument);
    p.timing.tempo = vec![TempoPoint { tick: 0, bpm: BPM }];
    let hits =
        (0..4).flat_map(|i| [48, 60, 62].map(|pitch| note(i * BEAT, BEAT - 100, pitch, 100)));
    p.patterns = vec![pattern(1, BAR, 0.0, hits.collect())];
    p.tracks[0].clips = vec![clip(1, 0, 2 * BAR, 0)];
    p
}

pub fn looped(mut p: Project, (start, end): (Tick, Tick)) -> Project {
    p.loop_region = Some(LoopRegion { start, end });
    p
}

pub fn lane(points: &[(Tick, f32)]) -> AutoLane {
    let points = points.iter().map(|&(tick, value)| AutoPoint {
        tick,
        value,
        hold: false,
    });
    AutoLane {
        muted: false,
        points: points.collect(),
    }
}

/// A lane of one value everywhere.
pub fn constant(value: f32) -> AutoLane {
    lane(&[(0, value)])
}

/// [`lane`] with the point at `tick` held until the next one.
pub fn held_at(mut lane: AutoLane, tick: Tick) -> AutoLane {
    for point in &mut lane.points {
        point.hold |= point.tick == tick;
    }
    lane
}

pub fn fader() -> LaneTarget {
    LaneTarget::Track(TrackParam::Strip(StripParam::FaderDb))
}

pub fn trim() -> LaneTarget {
    LaneTarget::Track(TrackParam::Strip(StripParam::TrimDb))
}

pub fn pan() -> LaneTarget {
    LaneTarget::Track(TrackParam::Strip(StripParam::Pan))
}

pub fn send_level(to: ReturnId) -> LaneTarget {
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
    let key = key.to_owned();
    LaneTarget::Insert { index, key }
}

pub fn set_lane(p: &mut Project, target: &LaneTarget, lane: AutoLane) {
    let track = &mut p.tracks[0];
    match target {
        LaneTarget::Track(param) => {
            track.automation.insert(*param, lane);
        }
        LaneTarget::Insert { index, key } => {
            track.strip.inserts[*index]
                .automation
                .insert(key.clone(), lane);
        }
    }
}

pub fn with_lane(mut p: Project, target: &LaneTarget, lane: AutoLane) -> Project {
    set_lane(&mut p, target, lane);
    p
}

pub fn with_insert(mut p: Project, kind: EffectKind) -> Project {
    p.tracks[0].strip.inserts.push(InsertModel {
        kind,
        ..InsertModel::default()
    });
    p
}

/// A return in slot 0 and a send of the track to it at `level_db`.
pub const RETURN: ReturnId = ReturnId(300);

pub fn with_return(mut p: Project, level_db: f32) -> Project {
    p.mixer.returns.push(ReturnModel {
        id: RETURN,
        slot: Slot(0),
        ..ReturnModel::default()
    });
    p.tracks[0].strip.sends.push(SendModel {
        to: RETURN,
        level_db,
        pre_fader: false,
    });
    p
}

/// The lane of `target` as the engine plays it.
pub fn compiled(p: &Project, target: &LaneTarget) -> ScoreLane {
    compile_lane(p, &p.tracks[0], target).expect("the track has the lane")
}

/// The value of the lane of `target` when the song is at `frame`.
pub fn value_at_frame(p: &Project, target: &LaneTarget, frame: i64) -> f32 {
    let tempo = tempo_segments(&p.timing.tempo, SR);
    compiled(p, target).value_at(tick_at(frame, &tempo))
}

/// The batch that sets a bare engine up with `p`.
pub fn setup(p: &Project) -> Vec<Command> {
    let mut cmds = engine::build::mixer_commands(p, SR);
    cmds.push(Command::SetScore(compile(p)));
    cmds
}

/// An engine playing a project that the test goes on changing.
pub struct Song {
    pub engine: Engine,
    pub handle: EngineHandle,
    pub project: Project,
}

impl Song {
    /// Set up and stopped at tick 0, with no block rendered yet.
    pub fn new(project: Project) -> Self {
        let (engine, mut handle) = bare();
        send_batch(&mut handle, setup(&project));
        Self {
            engine,
            handle,
            project,
        }
    }

    pub fn send(&mut self, cmd: Command) {
        send(&mut self.handle, vec![cmd]);
    }

    pub fn transport(&mut self, cmd: TransportCmd) {
        self.send(Command::Transport(cmd));
    }

    pub fn param(&mut self, target: &LaneTarget, value: f32) {
        let id = self.id(target);
        self.send(Command::SetParam { id, value });
    }

    /// Changes the project and installs its new score.
    pub fn edit(&mut self, change: impl FnOnce(&mut Project)) {
        change(&mut self.project);
        self.send(Command::SetScore(compile(&self.project)));
    }

    pub fn blocks(&mut self, n: usize) -> Vec<f32> {
        let out = render_blocks(&mut self.engine, n);
        self.handle.collect_garbage();
        out
    }

    /// The largest sample of the last of `n` further blocks, when every ramp
    /// has ended.
    pub fn level(&mut self) -> f32 {
        let out = self.blocks(200);
        let last = &out[out.len() - 128..];
        last.iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    /// The address of the lane of `target`, or where it would be.
    pub fn id(&self, target: &LaneTarget) -> project::ids::ParamId {
        let mut p = self.project.clone();
        if p.tracks[0].lane(target).is_none() {
            set_lane(&mut p, target, constant(0.0));
        }
        compiled(&p, target).id
    }

    /// What a lane holds over the parameter of `target` now.
    pub fn value(&self, target: &LaneTarget) -> Option<f32> {
        self.engine.lane_value(self.id(target))
    }

    /// The instrument of the track, as the UI installs it.
    pub fn instrument_cmd(&self) -> Command {
        let snapshot = self
            .project
            .strip_snapshot(StripId::Track(self.project.tracks[0].id))
            .expect("the track is there");
        let swap = engine::build::instrument_swap(&snapshot, SR);
        Command::SetInstrument(swap.expect("a track has an instrument"))
    }
}
