//! Builds engine commands from project model snapshots (PLAN.md 7.3). Runs on
//! the UI thread: everything here allocates, prepares and configures effects
//! and instruments so the audio thread only moves boxes.
//!
//! These constructors take snapshots, never a `&Project`, except
//! [`routing_command`], which needs the whole project.

use project::dirty::StripSnapshot;
use project::ids::{Slot, StripId};
use project::model::{InsertModel, InstrumentRef, Project};
use project::routing::{RoutingError, build_routing};

use crate::Command;
use crate::effects::create_configured;
use crate::mixer::{
    EffectBox, InsertSlot, InsertSwap, InstrumentBox, InstrumentSwap, Strip, StripInit, StripKind,
    StripRef, StripSwap,
};
use crate::synth::{SynthInstrument, SynthPatch, compile_patch};

/// The engine address of a strip.
#[must_use]
pub fn strip_ref(id: StripId, slot: Slot) -> StripRef {
    match id {
        StripId::Track(_) => StripRef::Track(slot.0),
        StripId::Return(_) => StripRef::Return(slot.0),
        StripId::Master => StripRef::Master,
    }
}

fn strip_kind(id: StripId) -> StripKind {
    match id {
        StripId::Track(_) => StripKind::Track,
        StripId::Return(_) => StripKind::Return,
        StripId::Master => StripKind::Master,
    }
}

fn insert_slot(insert: &InsertModel, sample_rate: u32) -> (InsertSlot, project::model::EffectKind) {
    let sr = sample_rate as f32;
    let cfg = create_configured(insert.kind, sr, &insert.params);
    let slot = InsertSlot::new(
        EffectBox(cfg.effect),
        insert.kind,
        insert.bypass,
        cfg.values,
        sr,
    );
    (slot, insert.kind)
}

fn init_of(snap: &StripSnapshot) -> StripInit {
    let is_return = matches!(snap.id, StripId::Return(_));
    let slot_of = |to| {
        snap.return_slots
            .iter()
            .find(|(id, _)| *id == to)
            .map(|(_, slot)| slot.0)
    };
    StripInit {
        trim_db: snap.strip.trim_db,
        fader_db: snap.strip.fader_db,
        pan: snap.strip.pan,
        mute: snap.strip.mute,
        solo: snap.strip.solo,
        solo_safe: snap.strip.effective_solo_safe(is_return),
        sends: snap
            .strip
            .sends
            .iter()
            .filter_map(|s| Some((slot_of(s.to)?, s.level_db, s.pre_fader)))
            .collect(),
    }
}

/// A strip with its inserts and sends, ready to install. The pan ramps are
/// built for law `Zero`; the engine snaps them to its own law on install.
#[must_use]
pub fn strip_swap(snap: &StripSnapshot, sample_rate: u32) -> Box<StripSwap> {
    let law = dsp::pan::PanLaw::Zero;
    let mut strip = Strip::with_init(strip_kind(snap.id), sample_rate as f32, &init_of(snap), law);
    for insert in &snap.strip.inserts {
        let (slot, _) = insert_slot(insert, sample_rate);
        if !strip.push_insert(slot) {
            break;
        }
    }
    Box::new(StripSwap {
        target: strip_ref(snap.id, snap.slot),
        strip: Some(strip),
    })
}

/// One insert effect for position `index` of `strip`.
#[must_use]
pub fn insert_swap(
    sample_rate: u32,
    strip: StripRef,
    index: u8,
    insert: &InsertModel,
) -> Box<InsertSwap> {
    let sr = sample_rate as f32;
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

/// The instrument of a track strip (a synth with its resolved patch, or the
/// default patch when the project has none). `None` for returns and master.
#[must_use]
pub fn instrument_swap(snap: &StripSnapshot, sample_rate: u32) -> Option<Box<InstrumentSwap>> {
    let StripId::Track(_) = snap.id else {
        return None;
    };
    let (InstrumentRef::Synth(_), spec) = snap.instrument.as_ref()?;
    let patch = spec
        .as_ref()
        .map_or_else(SynthPatch::default, compile_patch);
    let instrument = SynthInstrument::new(sample_rate as f32, patch);
    Some(Box::new(InstrumentSwap {
        track: snap.slot.0,
        patch: Some(patch),
        instrument: Some(InstrumentBox(Box::new(instrument))),
    }))
}

/// `AddStrip` and, for a track with an instrument, `SetInstrument`.
#[must_use]
pub fn track_commands(snap: &StripSnapshot, sample_rate: u32) -> Vec<Command> {
    let mut cmds = vec![Command::AddStrip(strip_swap(snap, sample_rate))];
    cmds.extend(instrument_swap(snap, sample_rate).map(Command::SetInstrument));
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use project::ids::{PatchId, ReturnId, TrackId};
    use project::model::{EffectKind, SendModel, StripModel};

    use super::*;
    use crate::{Engine, EngineConfig};

    fn snapshot() -> StripSnapshot {
        let eq = InsertModel {
            kind: EffectKind::Eq,
            bypass: true,
            params: BTreeMap::from([("b3_gain_db".to_string(), 3.0)]),
            sidechain: None,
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
            instrument: Some((InstrumentRef::Synth(PatchId(0)), None)),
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
        assert_eq!(strip_ref(snap.id, snap.slot), StripRef::Return(3));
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
}
