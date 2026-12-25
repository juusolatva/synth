//! Builds engine commands from project model snapshots (PLAN.md 7.3). Runs on
//! the UI thread: everything here allocates, prepares and configures effects
//! and instruments so the audio thread only moves boxes.
//!
//! These constructors take snapshots, never a `&Project`, except
//! [`routing_command`], which needs the whole project.

use project::dirty::{InstrumentSnapshot, MixerSnapshot, StripSnapshot};
use project::ids::{MAX_RETURNS, MAX_TRACKS, ParamId, ReturnId, Slot, StripId, strip};
use project::model::{InsertModel, PadSpec, Project, StripModel};
use project::patch::PatchSpec;
use project::routing::{RoutingError, build_routing};

use crate::effects::create_configured;
use crate::mixer::{
    EffectBox, InsertConfig, InsertSlot, InsertSwap, InstrumentBox, InstrumentSwap, Strip,
    StripInit, StripKind, StripRef, StripSwap,
};
use crate::synth::{DrumKit, PadConfig, SynthInstrument, SynthPatch, compile_patch};
use crate::{Command, INSTRUMENT_TRACK};

/// The sample rate the builders configure strips, effects and instruments
/// for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleRate(pub u32);

impl SampleRate {
    fn hz(self) -> f32 {
        self.0 as f32
    }
}

impl From<u32> for SampleRate {
    fn from(hz: u32) -> Self {
        Self(hz)
    }
}

/// The engine address and kind of a strip. `None` for a channel, which has a
/// [`StripRef::Sub`] per track and sub that plays its patch (see
/// [`channel_commands`]).
fn address(id: StripId, slot: Slot) -> Option<(StripRef, StripKind)> {
    match id {
        StripId::Track(_) => Some((StripRef::Track(slot.0), StripKind::Track)),
        StripId::Return(_) => Some((StripRef::Return(slot.0), StripKind::Return)),
        StripId::Master => Some((StripRef::Master, StripKind::Master)),
        StripId::Channel(_) => None,
    }
}

/// The engine address of a track, return or the master; `None` for a channel
/// (see [`channel_commands`]).
#[must_use]
pub fn strip_ref(id: StripId, slot: Slot) -> Option<StripRef> {
    address(id, slot).map(|(target, _)| target)
}

fn insert_slot(
    insert: &InsertModel,
    sample_rate: SampleRate,
) -> (InsertSlot, project::model::EffectKind) {
    let sr = sample_rate.hz();
    let cfg = create_configured(insert.kind, sr, &insert.params);
    let slot = InsertSlot::new(
        EffectBox(cfg.effect),
        InsertConfig {
            kind: insert.kind,
            bypass: insert.bypass,
            params: cfg.values,
        },
        sr,
    );
    (slot, insert.kind)
}

fn init_of(strip: &StripModel, return_slots: &[(ReturnId, Slot)], kind: StripKind) -> StripInit {
    let slot_of = |to| {
        return_slots
            .iter()
            .find(|(id, _)| *id == to)
            .map(|(_, slot)| slot.0)
    };
    StripInit {
        trim_db: strip.trim_db,
        fader_db: strip.fader_db,
        pan: strip.pan,
        mute: strip.mute,
        solo: strip.solo,
        solo_safe: strip.effective_solo_safe(kind == StripKind::Return),
        sends: strip
            .sends
            .iter()
            .filter_map(|s| Some((slot_of(s.to)?, s.level_db, s.pre_fader)))
            .collect(),
    }
}

/// The `AddStrip` of a strip with its inserts and sends. The pan ramps are
/// built for law `Zero`; the engine snaps them to its own law on install.
fn add_strip(
    (target, kind): (StripRef, StripKind),
    model: &StripModel,
    return_slots: &[(ReturnId, Slot)],
    sample_rate: SampleRate,
) -> Command {
    let init = init_of(model, return_slots, kind);
    let law = dsp::pan::PanLaw::Zero;
    let mut strip = Strip::with_init(kind, sample_rate.hz(), &init, law);
    for insert in &model.inserts {
        let (slot, _) = insert_slot(insert, sample_rate);
        if !strip.push_insert(slot) {
            break;
        }
    }
    Command::AddStrip(Box::new(StripSwap {
        target,
        strip: Some(strip),
    }))
}

/// `AddStrip` for each `(sub, channel)` of the track in `slot`. Sends to a
/// return that `return_slots` lacks are dropped.
#[must_use]
pub fn channel_commands(
    slot: Slot,
    channels: &[(u8, StripModel)],
    return_slots: &[(ReturnId, Slot)],
    sample_rate: impl Into<SampleRate>,
) -> Vec<Command> {
    let sample_rate: SampleRate = sample_rate.into();
    channels
        .iter()
        .map(|(sub, model)| {
            let target = StripRef::Sub {
                track: slot.0,
                sub: *sub,
            };
            add_strip(
                (target, StripKind::Channel),
                model,
                return_slots,
                sample_rate,
            )
        })
        .collect()
}

/// One insert effect for position `index` of `strip`.
#[must_use]
pub fn insert_swap(
    sample_rate: impl Into<SampleRate>,
    strip: StripRef,
    index: u8,
    insert: &InsertModel,
) -> Box<InsertSwap> {
    let sample_rate: SampleRate = sample_rate.into();
    let sr = sample_rate.hz();
    let cfg = create_configured(insert.kind, sr, &insert.params);
    Box::new(InsertSwap {
        strip,
        slot: index,
        kind: insert.kind,
        bypass: insert.bypass,
        params: cfg.values,
        effect: Some(EffectBox(cfg.effect)),
    })
}

/// The instrument of a track strip (see [`instrument_box`]). `None` for
/// returns and master.
#[must_use]
pub fn instrument_swap(
    snap: &StripSnapshot,
    sample_rate: impl Into<SampleRate>,
) -> Option<Box<InstrumentSwap>> {
    let StripId::Track(_) = snap.id else {
        return None;
    };
    let instrument = snap.instrument.as_ref()?;
    Some(instrument_box(snap.slot, instrument, sample_rate))
}

fn pad_config((pad, patch): &(PadSpec, PatchSpec)) -> PadConfig {
    PadConfig {
        note: pad.note,
        tune: pad.tune,
        choke: pad.choke,
        patch: compile_patch(patch),
    }
}

/// The instrument for the track in `slot`: a synth with its resolved patch (the
/// default patch when the project has none), or a drum kit with its pads.
#[must_use]
pub fn instrument_box(
    slot: Slot,
    instrument: &InstrumentSnapshot,
    sample_rate: impl Into<SampleRate>,
) -> Box<InstrumentSwap> {
    let sample_rate: SampleRate = sample_rate.into();
    let (patch, instrument) = match instrument {
        InstrumentSnapshot::Synth { patch, .. } => {
            let patch = patch
                .as_ref()
                .map_or_else(SynthPatch::default, |spec| compile_patch(spec));
            let synth = SynthInstrument::new(sample_rate.hz(), patch);
            (Some(patch), InstrumentBox(Box::new(synth)))
        }
        // A kit has no patch of its own.
        InstrumentSnapshot::Kit { pads, .. } => {
            let configs: Vec<PadConfig> = pads.iter().map(pad_config).collect();
            let kit = DrumKit::new(sample_rate.hz(), &configs);
            (None, InstrumentBox(Box::new(kit)))
        }
    };
    Box::new(InstrumentSwap {
        track: slot.0,
        patch,
        instrument: Some(instrument),
    })
}

/// `AddStrip` and, for a track with an instrument, `SetInstrument`, then
/// `AddStrip` for the instrument's channels (the order matters:
/// `SetInstrument` drops the track's channel strips).
#[must_use]
pub fn track_commands(snap: &StripSnapshot, sample_rate: impl Into<SampleRate>) -> Vec<Command> {
    let sample_rate: SampleRate = sample_rate.into();
    let mut cmds: Vec<Command> = address(snap.id, snap.slot)
        .map(|at| add_strip(at, &snap.strip, &snap.return_slots, sample_rate))
        .into_iter()
        .collect();
    cmds.extend(instrument_swap(snap, sample_rate).map(Command::SetInstrument));
    cmds.extend(channel_commands(
        snap.slot,
        &snap.channels,
        &snap.return_slots,
        sample_rate,
    ));
    cmds
}

/// `SetRouting` for the whole project (the end state is right here: one table
/// per batch).
///
/// # Errors
/// The routing error (cycle, missing source, ...) the project has.
pub fn routing_command(project: &Project) -> Result<Command, RoutingError> {
    build_routing(project).map(Command::SetRouting)
}

fn master_commands(snap: &MixerSnapshot, sample_rate: SampleRate) -> [Command; 4] {
    let set = |param, value| Command::SetParam {
        id: ParamId::master(param),
        value,
    };
    let inserts = StripModel {
        inserts: snap.master.inserts.clone(),
        ..StripModel::default()
    };
    let at = (StripRef::Master, StripKind::Master);
    [
        add_strip(at, &inserts, &[], sample_rate),
        set(strip::FADER_DB, snap.master.fader_db),
        set(strip::LIMITER_CEILING_DB, snap.master.limiter.ceiling_db),
        set(strip::LIMITER_RELEASE_MS, snap.master.limiter.release_ms),
    ]
}

/// `RemoveStrip` for the slots the snapshot does not use. `all` covers every
/// return and track slot (a live engine), otherwise only the convenience slot
/// of `Engine::new`, so a fresh engine ends up identical to a bare one.
fn removals(snap: &MixerSnapshot, all: bool) -> Vec<Command> {
    let unused = |list: &[StripSnapshot], slot: u8| !list.iter().any(|s| s.slot.0 == slot);
    let mut cmds = Vec::new();
    if unused(&snap.tracks, INSTRUMENT_TRACK) {
        cmds.push(Command::RemoveStrip(StripRef::Track(INSTRUMENT_TRACK)));
    }
    if !all {
        return cmds;
    }
    let tracks = (0..MAX_TRACKS as u8).filter(|&s| s != INSTRUMENT_TRACK);
    cmds.extend(
        tracks
            .filter(|&s| unused(&snap.tracks, s))
            .map(|s| Command::RemoveStrip(StripRef::Track(s))),
    );
    cmds.extend(
        (0..MAX_RETURNS as u8)
            .filter(|&s| unused(&snap.returns, s))
            .map(|s| Command::RemoveStrip(StripRef::Return(s))),
    );
    cmds
}

fn strips_from(snap: &MixerSnapshot, sample_rate: SampleRate, remove_all: bool) -> Vec<Command> {
    let mut cmds = removals(snap, remove_all);
    cmds.push(Command::SetPanLaw(snap.pan_law));
    for ret in &snap.returns {
        cmds.extend(track_commands(ret, sample_rate));
    }
    cmds.extend(master_commands(snap, sample_rate));
    for track in &snap.tracks {
        cmds.extend(track_commands(track, sample_rate));
    }
    cmds
}

/// Every strip, instrument, master setting and the pan law of `snap`, in the
/// order of PLAN.md 7.3 (no routing, score or transport). The caller wraps
/// the list in a batch.
#[must_use]
pub fn mixer_commands_from(
    snap: &MixerSnapshot,
    sample_rate: impl Into<SampleRate>,
) -> Vec<Command> {
    let sample_rate: SampleRate = sample_rate.into();
    strips_from(snap, sample_rate, false)
}

/// For a live engine: [`mixer_commands_from`] plus `RemoveStrip` for every
/// return and track slot the snapshot does not use, so no ghost strip
/// survives (`RemoveStrip` on a missing strip is a no-op).
#[must_use]
pub fn resync_commands(snap: &MixerSnapshot, sample_rate: impl Into<SampleRate>) -> Vec<Command> {
    let sample_rate: SampleRate = sample_rate.into();
    strips_from(snap, sample_rate, true)
}

/// The whole mixer of `project` (see [`mixer_commands_from`]) followed by
/// `SetRouting` and `SettleMixer`. A project whose routing fails (impossible once validated)
/// yields no routing command.
#[must_use]
pub fn mixer_commands(project: &Project, sample_rate: impl Into<SampleRate>) -> Vec<Command> {
    let sample_rate: SampleRate = sample_rate.into();
    let mut cmds = mixer_commands_from(&project.mixer_snapshot(), sample_rate);
    cmds.extend(routing_command(project).ok());
    cmds.push(Command::SettleMixer);
    cmds
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use project::ids::{PatchId, TrackId};
    use project::model::{EffectKind, SendModel, StripModel};

    use super::*;
    use crate::{Engine, EngineConfig};

    fn snapshot() -> StripSnapshot {
        let eq = InsertModel {
            kind: EffectKind::Eq,
            bypass: true,
            params: BTreeMap::from([("b3_gain_db".to_string(), 3.0)]),
            sidechain: None,
            ..InsertModel::default()
        };
        StripSnapshot {
            id: StripId::Track(TrackId(1)),
            slot: Slot(2),
            strip: StripModel {
                fader_db: -3.0,
                solo_safe: Some(true),
                sends: vec![
                    SendModel {
                        to: ReturnId(5),
                        level_db: -6.0,
                        pre_fader: true,
                    },
                    SendModel {
                        to: ReturnId(9),
                        level_db: 0.0,
                        pre_fader: false,
                    },
                ],
                inserts: vec![eq],
                ..StripModel::default()
            },
            instrument: Some(InstrumentSnapshot::Synth {
                id: PatchId(0),
                patch: None,
            }),
            channels: Vec::new(),
            return_slots: vec![(ReturnId(5), Slot(3))],
        }
    }

    fn engine_with(cmds: Vec<Command>) -> Engine {
        let (mut e, mut h) = Engine::bare(EngineConfig {
            sample_rate: 48_000,
        });
        let mut batch = vec![Command::BatchBegin];
        batch.extend(cmds);
        batch.push(Command::BatchEnd);
        h.send_batch(batch).unwrap();
        crate::offline::render(&mut e, 64, 64);
        e
    }

    #[test]
    fn a_snapshot_becomes_a_strip_with_sends_inserts_and_instrument() {
        let e = engine_with(track_commands(&snapshot(), 48_000));
        let s = e.mixer_state();
        let strip = s.tracks[2].as_ref().expect("strip in slot 2");
        assert_eq!(
            (strip.fader_db, strip.solo_safe, strip.sends.clone()),
            (-3.0, true, vec![(3, -6.0, true)]),
            "a send to an unknown return is dropped"
        );
        let eq = &strip.inserts[0];
        assert!(eq.bypass);
        assert_eq!(eq.params[9], (9, 3.0), "b3_gain_db");
        assert_eq!(
            s.instruments[2].as_ref().unwrap().patch,
            Some(SynthPatch::default())
        );
    }

    #[test]
    fn builder_is_deterministic() {
        let a = engine_with(track_commands(&snapshot(), 48_000)).mixer_state();
        let b = engine_with(track_commands(&snapshot(), 48_000)).mixer_state();
        assert_eq!(a, b);
    }

    #[test]
    fn returns_get_a_strip_and_no_instrument() {
        let mut snap = snapshot();
        snap.id = StripId::Return(ReturnId(5));
        snap.slot = Slot(3);
        snap.instrument = None;
        snap.strip.sends.clear();
        let cmds = track_commands(&snap, 48_000);
        assert_eq!(cmds.len(), 1);
        let s = engine_with(cmds).mixer_state();
        let ret = s.returns[3].as_ref().expect("return strip");
        assert!(ret.solo_safe, "explicit");
        assert_eq!(strip_ref(snap.id, snap.slot), Some(StripRef::Return(3)));
    }

    #[test]
    fn the_demo_project_builds_commands_and_a_routing_table() {
        let p = project::demo::demo_song();
        let mut cmds = Vec::new();
        for t in &p.tracks {
            cmds.extend(track_commands(
                &p.strip_snapshot(StripId::Track(t.id)).unwrap(),
                48_000,
            ));
        }
        cmds.push(routing_command(&p).expect("the demo routes"));
        let e = engine_with(cmds);
        let live = e
            .mixer_state()
            .tracks
            .iter()
            .filter(|t| t.is_some())
            .count();
        assert_eq!(live, p.tracks.len());
    }

    fn project_with(tracks: usize, returns: usize, inserts: usize) -> Project {
        use project::ids::TrackId;
        use project::model::{ReturnModel, Track};
        let eq = InsertModel {
            kind: EffectKind::Eq,
            ..InsertModel::default()
        };
        let mut p = Project::default();
        for r in 0..returns {
            p.mixer.returns.push(ReturnModel {
                id: ReturnId(r as u32 + 1),
                slot: Slot(r as u8),
                ..ReturnModel::default()
            });
        }
        for t in 0..tracks {
            let sends = (0..returns)
                .map(|r| SendModel {
                    to: ReturnId(r as u32 + 1),
                    level_db: -12.0,
                    pre_fader: r % 2 == 0,
                })
                .collect();
            p.tracks.push(Track {
                id: TrackId(t as u32 + 1),
                slot: Slot(t as u8),
                strip: StripModel {
                    inserts: vec![eq.clone(); inserts],
                    sends,
                    ..StripModel::default()
                },
                ..Track::default()
            });
        }
        p.mixer.master.inserts = vec![eq; inserts];
        p
    }

    fn run(cmds: Vec<Command>, e: &mut Engine, h: &mut crate::EngineHandle) {
        let mut batch = vec![Command::BatchBegin];
        batch.extend(cmds);
        batch.push(Command::BatchEnd);
        h.send_batch(batch).unwrap();
        crate::offline::render(e, 64, 64);
    }

    #[test]
    fn mixer_commands_for_a_maximal_project_fit_the_queue() {
        let p = project_with(64, 8, 8);
        let cmds = mixer_commands(&p, 48_000);
        assert!(cmds.len() <= crate::COMMAND_QUEUE_CAPACITY);
        assert_eq!(
            cmds.len(),
            1 + 8 + 4 + 2 * 64 + 2,
            "pan law, returns, master, tracks, routing, settle"
        );
        let snap = p.mixer_snapshot();
        assert!(resync_commands(&snap, 48_000).len() <= crate::COMMAND_QUEUE_CAPACITY);
    }

    #[test]
    fn the_whole_mixer_builds_deterministically() {
        let p = project_with(3, 2, 2);
        let state = |p: &Project| {
            let (mut e, mut h) = Engine::bare(EngineConfig {
                sample_rate: 48_000,
            });
            run(mixer_commands(p, 48_000), &mut e, &mut h);
            e.mixer_state()
        };
        let (a, b) = (state(&p), state(&p));
        assert_eq!(a, b);
        assert_eq!(
            (
                a.tracks.iter().flatten().count(),
                a.returns.iter().flatten().count()
            ),
            (3, 2)
        );
        assert_eq!(a.master.inserts.len(), 2);
    }

    #[test]
    fn rebuilding_over_new_matches_bare() {
        let p = project_with(2, 1, 1);
        let (mut bare, mut bh) = Engine::bare(EngineConfig {
            sample_rate: 48_000,
        });
        run(mixer_commands(&p, 48_000), &mut bare, &mut bh);
        let (mut new, mut nh) = Engine::new(EngineConfig {
            sample_rate: 48_000,
        });
        run(mixer_commands(&p, 48_000), &mut new, &mut nh);
        assert_eq!(bare.mixer_state(), new.mixer_state());
        // A project without slot 0 loses the convenience strip too.
        let mut q = project_with(2, 1, 1);
        q.tracks.remove(0);
        let (mut new, mut nh) = Engine::new(EngineConfig {
            sample_rate: 48_000,
        });
        run(mixer_commands(&q, 48_000), &mut new, &mut nh);
        assert!(new.mixer_state().tracks[0].is_none());
    }

    #[test]
    fn resync_removes_every_unused_slot() {
        let big = project_with(5, 3, 0);
        let small = project_with(2, 1, 0);
        let (mut e, mut h) = Engine::bare(EngineConfig {
            sample_rate: 48_000,
        });
        run(mixer_commands(&big, 48_000), &mut e, &mut h);
        run(
            resync_commands(&small.mixer_snapshot(), 48_000),
            &mut e,
            &mut h,
        );
        let (mut fresh, mut fh) = Engine::bare(EngineConfig {
            sample_rate: 48_000,
        });
        run(mixer_commands(&small, 48_000), &mut fresh, &mut fh);
        let (mut got, want) = (e.mixer_state(), fresh.mixer_state());
        got.routing = want.routing.clone(); // resync carries no routing
        assert_eq!(got, want);
    }

    #[test]
    fn routing_error_becomes_none() {
        use project::model::{SidechainModel, Tap};
        let mut p = project_with(2, 0, 0);
        let comp = |source: u32| InsertModel {
            kind: EffectKind::Compressor,
            sidechain: Some(SidechainModel {
                track: project::ids::TrackId(source),
                tap: Tap::PostFader,
            }),
            ..InsertModel::default()
        };
        p.tracks[0].strip.inserts = vec![comp(2)];
        p.tracks[1].strip.inserts = vec![comp(1)];
        assert!(routing_command(&p).is_err());
        let cmds = mixer_commands(&p, 48_000);
        assert!(!cmds.iter().any(|c| matches!(c, Command::SetRouting(_))));
    }
}
