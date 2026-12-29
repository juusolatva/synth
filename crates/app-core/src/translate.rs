//! Edit to command translation (PLAN.md 4.4), driven by what the edit
//! dirtied, so undo and redo use the same path. The commands of one edit go
//! out as one batch. Mixer edits arrive as ordered [`MixerOp`]s that carry
//! what they need, so a group translates the same as its parts. An instrument
//! channel is several engine strips (see `translate_channel`).

use std::collections::BTreeSet;

use engine::build::{self, strip_ref};
use engine::effects::{param_descs, param_index};
use engine::mixer::StripRef;
use engine::synth::compile_patch;
use engine::{Command, PadPatchSwap, PatchSwap};
use project::dirty::{Dirty, InstrumentSnapshot, MixerOp, StripFlag, StripParam, StripSnapshot};
use project::ids::{
    KitId, MAX_INSERTS, ParamId, ParamKind, PatchId, Slot, StripId, insert, strip, synth,
};
use project::model::{EffectKind, InstrumentRef, LimiterModel, Project, SendModel};
use project::patch::PatchSpec;
use project::patch_param::{PatchParamId, desc};

use crate::app::App;
use crate::translate_channel::{channel_targets, instrument_channels, neutral_strips};

/// Commands of one batch, and whether the routing table must be resent.
#[derive(Debug, Default)]
pub(crate) struct Translation {
    pub cmds: Vec<Command>,
    pub routing: bool,
    /// A whole mixer was rebuilt: end the batch with `SettleMixer`.
    pub settle: bool,
    /// The holds of the lanes end within the batch, and only the knobs of the
    /// ops from this one on are still held after it.
    pub renumbered: Option<usize>,
}

/// The engine address of a strip, from the end-state project. `None` when
/// the strip no longer exists (a later op of the same group removed it), and
/// for a channel, which can have several (see [`strip_targets`]).
fn strip_target(project: &Project, id: StripId) -> Option<StripRef> {
    match id {
        StripId::Master => Some(StripRef::Master),
        StripId::Track(t) => {
            let track = project.tracks.iter().find(|x| x.id == t)?;
            strip_ref(id, track.slot)
        }
        StripId::Return(r) => {
            let ret = project.mixer.returns.iter().find(|x| x.id == r)?;
            strip_ref(id, ret.slot)
        }
        StripId::Channel(_) => None,
    }
}

/// Every engine strip an edit of `id` reaches.
fn strip_targets(project: &Project, id: StripId) -> Vec<StripRef> {
    match id {
        StripId::Channel(patch) => channel_targets(project, patch),
        StripId::Track(_) | StripId::Return(_) | StripId::Master => {
            strip_target(project, id).into_iter().collect()
        }
    }
}

fn strip_param_id(target: StripRef, param: u16) -> ParamId {
    match target {
        StripRef::Track(s) => ParamId::track_strip(s, param),
        StripRef::Return(s) => ParamId::return_strip(s, param),
        StripRef::Master => ParamId::master(param),
        StripRef::Sub { track, sub } => ParamId::track_strip(track, param).for_sub(sub),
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
        StripRef::Sub { track, sub } => ParamId::track_insert(track, index, param).for_sub(sub),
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

fn send_commands(from: StripRef, to_slot: u8, send: Option<&SendModel>) -> [Command; 2] {
    let level = strip_param_id(from, strip::SEND_LEVEL_DB_BASE + u16::from(to_slot));
    let pre = strip_param_id(from, strip::SEND_PRE_BASE + u16::from(to_slot));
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

/// `SetPadPatch` for the compiled patch of `spec` on `pad` of the kit on `slot`.
fn pad_patch_command(slot: u8, pad: u8, spec: &PatchSpec) -> Command {
    Command::SetPadPatch(Box::new(PadPatchSwap {
        track: slot,
        pad,
        patch: compile_patch(spec),
    }))
}

/// The track a command replaces the instrument or a patch of, with the pad for
/// one drum pad's patch. No pad means the whole instrument, every pad of it.
pub(crate) fn instrument_track(cmd: &Command) -> Option<(u8, Option<u8>)> {
    match cmd {
        Command::SetPatch(swap) => Some((swap.track, None)),
        Command::SetInstrument(swap) => Some((swap.track, None)),
        Command::SetPadPatch(swap) => Some((swap.track, Some(swap.pad))),
        _ => None,
    }
}

/// The slot whose voice count `cmd` changes. Not a kit's: it ignores Voices,
/// although its first pad's Voices has the same id as a synth's.
fn voice_count_slot(project: &Project, cmd: &Command) -> Option<u8> {
    let Command::SetParam { id, .. } = cmd else {
        return None;
    };
    if id.kind() != Some(ParamKind::Synth) || id.param() != synth::VOICES {
        return None;
    }
    let kit = project
        .tracks
        .iter()
        .any(|t| t.slot.0 == id.slot() && t.instrument.is_kit());
    (!kit).then(|| id.slot())
}

/// The tracks whose held notes the engine drops or releases when it applies
/// `cmds`: a new instrument or patch, or a changed voice count (which
/// releases every held key). A pad's patch keeps its notes.
fn reset_tracks(project: &Project, cmds: &[Command]) -> BTreeSet<u8> {
    cmds.iter()
        .filter_map(|cmd| match instrument_track(cmd) {
            Some((track, None)) => Some(track),
            Some(_) => None,
            None => voice_count_slot(project, cmd),
        })
        .collect()
}

/// Whether `cmd` (a `SetPatch` or `SetPadPatch`) equals the last command in
/// `cmds` that sets what it sets. An identical one earlier in the list does not
/// count when a later command replaced it (a group that switches a track to
/// another instrument and back).
fn is_last_instrument_command(cmds: &[Command], cmd: &Command) -> bool {
    let Some((track, pad)) = instrument_track(cmd) else {
        return false;
    };
    let overlaps = |c: &&Command| {
        instrument_track(c)
            .is_some_and(|(t, p)| t == track && (p == pad || p.is_none() || pad.is_none()))
    };
    cmds.iter()
        .rev()
        .find(overlaps)
        .is_some_and(|last| last == cmd)
}

/// One translation in progress: the end-state project, the engine sample
/// rate, and the commands so far.
struct Translator<'a> {
    project: &'a Project,
    sr: u32,
    /// Patches the batch sends whole (`dirty.patches`): their knob ops are stale.
    whole_patches: &'a BTreeSet<PatchId>,
    out: Translation,
}

impl Translator<'_> {
    fn push(&mut self, cmd: Command) {
        self.out.cmds.push(cmd);
    }

    fn targets(&self, id: StripId) -> Vec<StripRef> {
        strip_targets(self.project, id)
    }

    /// An insert was added, removed, moved or keyed. Channels have no keys
    /// and are not in the routing table.
    fn rewired(&mut self, target: StripId) {
        self.out.routing |= !matches!(target, StripId::Channel(_));
    }

    fn param(&mut self, target: StripId, param: StripParam, value: f32) {
        for t in self.targets(target) {
            self.push(set(strip_param_id(t, param_index_of(param)), value));
        }
    }

    fn flag(&mut self, target: StripId, flag: StripFlag, on: bool) {
        for strip in self.targets(target) {
            self.push(match flag {
                StripFlag::Mute => Command::SetMute { strip, on },
                StripFlag::Solo => Command::SetSolo { strip, on },
            });
        }
    }

    fn solo_safe(&mut self, target: StripId, on: bool) {
        for strip in self.targets(target) {
            self.push(Command::SetSoloSafe { strip, on });
        }
    }

    fn snapshot(&mut self, snap: &StripSnapshot) {
        self.out.cmds.extend(build::track_commands(snap, self.sr));
        self.out.routing = true;
    }

    /// Ops that touch an insert, addressed by position (ops run in order).
    fn insert_op(&mut self, op: &MixerOp) {
        match op {
            MixerOp::InsertAdded {
                target,
                index,
                insert,
            } => {
                for t in self.targets(*target) {
                    self.push(Command::InsertEffect(build::insert_swap(
                        self.sr, t, *index, insert,
                    )));
                }
                self.rewired(*target);
            }
            MixerOp::InsertRemoved { target, index } => {
                for strip in self.targets(*target) {
                    self.push(Command::RemoveInsert {
                        strip,
                        slot: *index,
                    });
                }
                self.rewired(*target);
            }
            MixerOp::InsertMoved { target, from, to } => {
                for strip in self.targets(*target) {
                    self.push(Command::MoveInsert {
                        strip,
                        from: *from,
                        to: *to,
                    });
                }
                self.rewired(*target);
            }
            _ => self.insert_value_op(op),
        }
    }

    fn insert_value_op(&mut self, op: &MixerOp) {
        match op {
            MixerOp::InsertParam {
                target,
                index,
                kind,
                key,
                value,
            } => self.insert_param((*target, *index), (*kind, key), *value),
            MixerOp::InsertBypass {
                target,
                index,
                value,
            } => {
                for t in self.targets(*target) {
                    let id = insert_param_id(t, *index, insert::BYPASS);
                    self.out.cmds.extend(id.map(|id| set(id, bit(*value))));
                }
            }
            MixerOp::InsertSidechain { target, .. } => self.rewired(*target),
            _ => {}
        }
    }

    fn insert_param(
        &mut self,
        (target, index): (StripId, u8),
        (kind, key): (EffectKind, &str),
        value: Option<f32>,
    ) {
        let Some(param) = param_index(kind, key) else {
            return;
        };
        let Some(value) = insert_param_value(kind, param, value) else {
            return;
        };
        for t in self.targets(target) {
            let id = insert_param_id(t, index, param);
            self.out.cmds.extend(id.map(|id| set(id, value)));
        }
    }

    /// One `SetParam` per synth track and drum pad that plays `patch` in the
    /// end state. Skipped when the batch sends the whole patch, which carries
    /// the end state (and a group may have switched a track's patch around the
    /// knob).
    fn patch_param(&mut self, patch: PatchId, id: PatchParamId, value: f32) {
        if self.whole_patches.contains(&patch) {
            return;
        }
        let value = desc(id).map_or(value, |row| row.engine_value(value));
        for track in &self.project.tracks {
            for (pad, used) in self.project.played_patches(track.instrument) {
                if used == patch {
                    let index = pad.map_or(id.0, |pad| synth::pad_param(pad, id.0));
                    self.out
                        .cmds
                        .push(set(ParamId::synth(track.slot, index), value));
                }
            }
        }
    }

    /// One `SetPadChoke` per track that plays `kit` in the end state, for the
    /// pad's position there. A later op that gives a track the kit builds it
    /// from its own snapshot.
    fn pad_choke(&mut self, kit: KitId, note: u8, group: u8) {
        let pads = self.project.kit(kit).map(|k| k.pads.as_slice());
        let at = pads.and_then(|pads| pads.iter().position(|p| p.note == note));
        let Some(pad) = at.and_then(|at| u8::try_from(at).ok()) else {
            return;
        };
        let playing = InstrumentRef::DrumKit(kit);
        for t in self
            .project
            .tracks
            .iter()
            .filter(|t| t.instrument == playing)
        {
            let track = t.slot.0;
            self.out
                .cmds
                .push(Command::SetPadChoke { track, pad, group });
        }
    }

    /// A track's new instrument: another object when a kit is involved, else
    /// the patch of the synth it keeps.
    fn instrument(&mut self, slot: Slot, instrument: &InstrumentSnapshot, rebuild: bool) {
        if rebuild {
            let swap = build::instrument_box(slot, instrument, self.sr);
            self.push(Command::SetInstrument(swap));
        } else if let InstrumentSnapshot::Synth {
            patch: Some(spec), ..
        } = instrument
        {
            self.push(patch_command(slot.0, spec));
        }
    }

    fn send_op(&mut self, target: StripId, to_slot: u8, send: Option<&SendModel>) {
        for from in self.targets(target) {
            self.out.cmds.extend(send_commands(from, to_slot, send));
        }
    }

    /// Strips added, removed or rebuilt, and instruments.
    fn structure_op(&mut self, op: &MixerOp) {
        match op {
            MixerOp::TrackAdded(snap) | MixerOp::ResyncStrip(snap) | MixerOp::ReturnAdded(snap) => {
                self.snapshot(snap)
            }
            MixerOp::TrackRemoved { slot } => {
                self.out.routing = true;
                self.push(Command::RemoveStrip(StripRef::Track(slot.0)));
            }
            MixerOp::ReturnRemoved { slot } => {
                self.out.routing = true;
                self.push(Command::RemoveStrip(StripRef::Return(slot.0)));
            }
            MixerOp::InstrumentChanged {
                slot,
                instrument,
                rebuild,
                track: _,
                channels,
                return_slots,
            } => {
                self.instrument(*slot, instrument, *rebuild);
                let at = (*slot, *rebuild);
                let cmds = instrument_channels(at, channels, return_slots, self.sr);
                self.out.cmds.extend(cmds);
            }
            MixerOp::ResyncMixer(snap) => {
                self.out.cmds.extend(build::resync_commands(snap, self.sr));
                self.out.routing = true;
                self.out.settle = true;
            }
            _ => self.insert_op(op),
        }
    }

    fn op(&mut self, op: &MixerOp) {
        match op {
            MixerOp::Param {
                target,
                param,
                value,
            } => self.param(*target, *param, *value),
            MixerOp::Flag {
                target,
                flag,
                value,
            } => self.flag(*target, *flag, *value),
            MixerOp::SoloSafe { target, value } => self.solo_safe(*target, *value),
            MixerOp::Output { .. } => self.out.routing = true,
            MixerOp::SendSet {
                target, slot, send, ..
            } => self.send_op(*target, slot.0, send.as_ref()),
            MixerOp::ChannelCreated { patch } => {
                let cmds = neutral_strips(self.project, self.sr, *patch);
                self.out.cmds.extend(cmds);
            }
            MixerOp::PanLaw(law) => self.push(Command::SetPanLaw(*law)),
            MixerOp::Limiter(l) => self.out.cmds.extend(limiter_commands(l)),
            MixerOp::PatchParam { patch, id, value } => self.patch_param(*patch, *id, *value),
            MixerOp::PadChoke { kit, note, choke } => self.pad_choke(*kit, *note, *choke),
            _ => self.structure_op(op),
        }
    }
}

/// The commands of the mixer ops of `dirty`, in order, and whether routing
/// must be resent.
pub(crate) fn ops_to_commands(project: &Project, sr: u32, dirty: &Dirty) -> Translation {
    let mut t = Translator {
        project,
        sr,
        whole_patches: &dirty.patches,
        out: Translation::default(),
    };
    for (i, op) in dirty.mixer_ops.iter().enumerate() {
        let sent = t.out.cmds.len();
        t.op(op);
        if t.out.cmds[sent..].iter().any(Command::renumbers) {
            t.out.renumbered = Some(i + 1);
        }
    }
    t.out
}

impl App {
    /// Translates `dirty` into one batch for the engine. Without an engine
    /// nothing is compiled.
    pub(crate) fn translate(&mut self, dirty: &Dirty) {
        let Some(sample_rate) = self.engine_rate() else {
            return;
        };
        self.prepare_crash();
        let mut t = ops_to_commands(&self.project, sample_rate, dirty);
        let before = self.lane_hold.score();
        for cmd in self.patch_commands(dirty) {
            if !is_last_instrument_command(&t.cmds, &cmd) {
                t.cmds.push(cmd);
            }
        }
        if t.routing {
            self.push_routing(&mut t.cmds);
        }
        if t.settle {
            t.cmds.push(Command::SettleMixer);
        }
        if dirty.affects_score() {
            let score = self.compiler.compile(&self.project, dirty, sample_rate);
            t.cmds.push(self.lane_hold.score_command(score));
        }
        t.cmds
            .extend(self.hold_or_follow(before.as_deref(), dirty, t.renumbered));
        self.lane_hold.note_strays(&t.cmds);
        let reset = reset_tracks(&self.project, &t.cmds);
        self.outbox.push_batch(t.cmds);
        // After the batch, so the note-off follows the command that reset the
        // voices; the next audition then starts a fresh note.
        self.end_auditions_where(|a| reset.contains(&a.track));
        self.end_keys_on(|track| reset.contains(&track));
    }

    /// One `SetRouting` for the end state (an error is impossible after the
    /// edit-time check; it is reported and nothing is sent).
    fn push_routing(&mut self, cmds: &mut Vec<Command>) {
        match build::routing_command(&self.project) {
            Ok(cmd) => cmds.push(cmd),
            Err(e) => self.set_status(format!("Routing: {e}")),
        }
    }

    /// `SetPatch` for every synth track, and `SetPadPatch` for every drum pad,
    /// whose patch the edit changed. A track an op already built is sent again
    /// unless the patch is the same: the end state is the right one when a
    /// group edits it after the op.
    fn patch_commands(&self, dirty: &Dirty) -> Vec<Command> {
        let mut cmds = Vec::new();
        for track in &self.project.tracks {
            for (pad, id) in self.project.played_patches(track.instrument) {
                if dirty.patches.contains(&id)
                    && let Some(spec) = self.project.patch(id)
                {
                    let slot = track.slot.0;
                    cmds.push(pad.map_or_else(
                        || patch_command(slot, spec),
                        |pad| pad_patch_command(slot, pad, spec),
                    ));
                }
            }
        }
        cmds
    }
}
