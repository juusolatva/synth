//! Edit to command translation (PLAN.md 4.4), driven by what the edit
//! dirtied, so undo and redo use the same path. The commands of one edit go
//! out as one batch. Mixer edits arrive as ordered [`MixerOp`]s that carry
//! what they need, so a group translates the same as its parts.

use std::sync::Arc;

use engine::build::{self, strip_ref};
use engine::effects::{param_descs, param_index};
use engine::mixer::StripRef;
use engine::synth::compile_patch;
use engine::{Command, PatchSwap};
use project::dirty::{Dirty, MixerOp, StripFlag, StripParam, StripSnapshot};
use project::ids::{MAX_INSERTS, ParamId, StripId, TrackId, insert, strip};
use project::model::{EffectKind, InstrumentRef, LimiterModel, Project, SendModel};
use project::patch::PatchSpec;

use crate::app::App;

/// Commands of one batch, and whether the routing table must be resent.
#[derive(Debug, Default)]
pub(crate) struct Translation {
    pub cmds: Vec<Command>,
    pub routing: bool,
}

/// The engine address of a strip, from the end-state project. `None` when
/// the strip no longer exists (a later op of the same group removed it).
fn strip_target(project: &Project, id: StripId) -> Option<StripRef> {
    match id {
        StripId::Master => Some(StripRef::Master),
        StripId::Track(t) => {
            let track = project.tracks.iter().find(|x| x.id == t)?;
            Some(strip_ref(id, track.slot))
        }
        StripId::Return(r) => {
            let ret = project.mixer.returns.iter().find(|x| x.id == r)?;
            Some(strip_ref(id, ret.slot))
        }
    }
}

fn track_slot(project: &Project, id: TrackId) -> Option<u8> {
    project.tracks.iter().find(|t| t.id == id).map(|t| t.slot.0)
}

fn strip_param_id(target: StripRef, param: u16) -> ParamId {
    match target {
        StripRef::Track(s) => ParamId::track_strip(s, param),
        StripRef::Return(s) => ParamId::return_strip(s, param),
        StripRef::Master => ParamId::master(param),
    }
}

fn insert_param_id(target: StripRef, index: u8, param: u16) -> Option<ParamId> {
    if usize::from(index) >= MAX_INSERTS {
        return None;
    }
    Some(match target {
        StripRef::Track(s) => ParamId::track_insert(s, index, param),
        StripRef::Return(s) => ParamId::return_insert(s, index, param),
        StripRef::Master => ParamId::master_insert(index, param),
    })
}

fn set(id: ParamId, value: f32) -> Command {
    Command::SetParam { id, value }
}

fn bit(on: bool) -> f32 {
    if on { 1.0 } else { 0.0 }
}

fn param_index_of(param: StripParam) -> u16 {
    match param {
        StripParam::TrimDb => strip::TRIM_DB,
        StripParam::FaderDb => strip::FADER_DB,
        StripParam::Pan => strip::PAN,
    }
}

fn limiter_commands(l: &LimiterModel) -> [Command; 2] {
    [
        set(ParamId::master(strip::LIMITER_CEILING_DB), l.ceiling_db),
        set(ParamId::master(strip::LIMITER_RELEASE_MS), l.release_ms),
    ]
}

fn send_commands(slot: u8, to_slot: u8, send: Option<&SendModel>) -> [Command; 2] {
    let level = ParamId::track_strip(slot, strip::SEND_LEVEL_DB_BASE + u16::from(to_slot));
    let pre = ParamId::track_strip(slot, strip::SEND_PRE_BASE + u16::from(to_slot));
    match send {
        Some(s) => [set(level, s.level_db), set(pre, bit(s.pre_fader))],
        None => [set(level, -120.0), set(pre, 0.0)],
    }
}

/// The value an insert parameter takes when its key is removed.
fn insert_param_value(kind: EffectKind, index: u16, value: Option<f32>) -> Option<f32> {
    value.or_else(|| param_descs(kind).get(usize::from(index)).map(|d| d.default))
}

/// `SetPatch` for the compiled patch of `spec` on `slot`.
fn patch_command(slot: u8, spec: &PatchSpec) -> Command {
    Command::SetPatch(Box::new(PatchSwap {
        track: slot,
        patch: compile_patch(spec),
    }))
}

impl Translation {
    fn push(&mut self, cmd: Command) {
        self.cmds.push(cmd);
    }

    fn param(&mut self, project: &Project, target: StripId, param: StripParam, value: f32) {
        if let Some(t) = strip_target(project, target) {
            self.push(set(strip_param_id(t, param_index_of(param)), value));
        }
    }

    fn flag(&mut self, project: &Project, target: StripId, flag: StripFlag, on: bool) {
        let Some(strip) = strip_target(project, target) else {
            return;
        };
        self.push(match flag {
            StripFlag::Mute => Command::SetMute { strip, on },
            StripFlag::Solo => Command::SetSolo { strip, on },
        });
    }

    fn solo_safe(&mut self, project: &Project, target: StripId, on: bool) {
        if let Some(strip) = strip_target(project, target) {
            self.push(Command::SetSoloSafe { strip, on });
        }
    }

    fn snapshot(&mut self, snap: &StripSnapshot, sr: u32) {
        self.cmds.extend(build::track_commands(snap, sr));
        self.routing = true;
    }

    /// Ops that touch an insert, addressed by position (ops run in order).
    fn insert_op(&mut self, project: &Project, sr: u32, op: &MixerOp) {
        match op {
            MixerOp::InsertAdded {
                target,
                index,
                insert,
            } => {
                if let Some(t) = strip_target(project, *target) {
                    self.push(Command::InsertEffect(build::insert_swap(
                        sr, t, *index, insert,
                    )));
                }
                self.routing = true;
            }
            MixerOp::InsertRemoved { target, index } => {
                if let Some(strip) = strip_target(project, *target) {
                    self.push(Command::RemoveInsert {
                        strip,
                        slot: *index,
                    });
                }
                self.routing = true;
            }
            MixerOp::InsertMoved { target, from, to } => {
                if let Some(strip) = strip_target(project, *target) {
                    self.push(Command::MoveInsert {
                        strip,
                        from: *from,
                        to: *to,
                    });
                }
                self.routing = true;
            }
            _ => self.insert_value_op(project, op),
        }
    }

    fn insert_value_op(&mut self, project: &Project, op: &MixerOp) {
        match op {
            MixerOp::InsertParam {
                target,
                index,
                kind,
                key,
                value,
            } => self.insert_param(project, *target, *index, (*kind, key), *value),
            MixerOp::InsertBypass {
                target,
                index,
                value,
            } => {
                let id = strip_target(project, *target)
                    .and_then(|t| insert_param_id(t, *index, insert::BYPASS));
                self.cmds.extend(id.map(|id| set(id, bit(*value))));
            }
            MixerOp::InsertSidechain { .. } => self.routing = true,
            _ => {}
        }
    }

    fn insert_param(
        &mut self,
        project: &Project,
        target: StripId,
        index: u8,
        (kind, key): (EffectKind, &str),
        value: Option<f32>,
    ) {
        let Some(param) = param_index(kind, key) else {
            return;
        };
        let id = strip_target(project, target).and_then(|t| insert_param_id(t, index, param));
        let value = insert_param_value(kind, param, value);
        if let (Some(id), Some(value)) = (id, value) {
            self.push(set(id, value));
        }
    }

    fn send_op(
        &mut self,
        project: &Project,
        track: TrackId,
        to_slot: u8,
        send: Option<&SendModel>,
    ) {
        if let Some(slot) = track_slot(project, track) {
            self.cmds.extend(send_commands(slot, to_slot, send));
        }
    }

    /// Strips added, removed or rebuilt, and instruments.
    fn structure_op(&mut self, project: &Project, sr: u32, op: &MixerOp) {
        match op {
            MixerOp::TrackAdded(snap) | MixerOp::ResyncStrip(snap) => self.snapshot(snap, sr),
            MixerOp::ReturnAdded(snap) => {
                self.cmds.extend(build::track_commands(snap, sr));
                self.routing = true;
            }
            MixerOp::TrackRemoved { slot } => {
                self.routing = true;
                self.push(Command::RemoveStrip(StripRef::Track(slot.0)));
            }
            MixerOp::ReturnRemoved { slot } => {
                self.routing = true;
                self.push(Command::RemoveStrip(StripRef::Return(slot.0)));
            }
            MixerOp::InstrumentChanged { slot, patch, .. } => {
                self.cmds
                    .extend(patch.as_ref().map(|s| patch_command(slot.0, s)));
            }
            MixerOp::ResyncMixer(snap) => {
                self.cmds.extend(build::resync_commands(snap, sr));
                self.routing = true;
            }
            _ => self.insert_op(project, sr, op),
        }
    }

    fn op(&mut self, project: &Project, sr: u32, op: &MixerOp) {
        match op {
            MixerOp::Param {
                target,
                param,
                value,
            } => self.param(project, *target, *param, *value),
            MixerOp::Flag {
                target,
                flag,
                value,
            } => self.flag(project, *target, *flag, *value),
            MixerOp::SoloSafe { target, value } => self.solo_safe(project, *target, *value),
            MixerOp::Output { .. } => self.routing = true,
            MixerOp::SendSet {
                track, slot, send, ..
            } => self.send_op(project, *track, slot.0, send.as_ref()),
            MixerOp::PanLaw(law) => self.push(Command::SetPanLaw(*law)),
            MixerOp::Limiter(l) => self.cmds.extend(limiter_commands(l)),
            _ => self.structure_op(project, sr, op),
        }
    }
}

/// The commands of `ops`, in order, and whether routing must be resent.
pub(crate) fn ops_to_commands(project: &Project, sr: u32, ops: &[MixerOp]) -> Translation {
    let mut out = Translation::default();
    for op in ops {
        out.op(project, sr, op);
    }
    out
}

impl App {
    /// Translates `dirty` into one batch for the engine. Without an engine
    /// nothing is compiled.
    pub(crate) fn translate(&mut self, dirty: &Dirty) {
        let Some(sample_rate) = self.engine_rate() else {
            return;
        };
        let mut t = ops_to_commands(&self.project, sample_rate, &dirty.mixer_ops);
        for cmd in self.patch_commands(dirty) {
            if !t.cmds.contains(&cmd) {
                t.cmds.push(cmd);
            }
        }
        if t.routing {
            self.push_routing(&mut t.cmds);
        }
        if dirty.affects_score() {
            let score = self.compiler.compile(&self.project, dirty, sample_rate);
            t.cmds.push(Command::SetScore(Arc::new(score)));
        }
        self.outbox.push_batch(t.cmds);
    }

    /// One `SetRouting` for the end state (an error is impossible after the
    /// edit-time check; it is reported and nothing is sent).
    fn push_routing(&mut self, cmds: &mut Vec<Command>) {
        match build::routing_command(&self.project) {
            Ok(cmd) => cmds.push(cmd),
            Err(e) => self.set_status(format!("Routing: {e}")),
        }
    }

    /// `SetPatch` for every track whose instrument is a patch the edit
    /// changed. A track an op already built is sent again unless the patch is
    /// the same: the end state is the right one when a group edits it after
    /// the op.
    fn patch_commands(&self, dirty: &Dirty) -> Vec<Command> {
        let mut cmds = Vec::new();
        for track in &self.project.tracks {
            let InstrumentRef::Synth(id) = track.instrument;
            if dirty.patches.contains(&id)
                && let Some(spec) = self.project.patches.iter().find(|p| p.id == id)
            {
                cmds.push(patch_command(track.slot.0, spec));
            }
        }
        cmds
    }
}
