//! The M9 reference load (PLAN.md section 10): a project with sustained notes
//! and active Eq and Filter inserts on every track, and a rig that plays it.
//!
//! Shared by `tests/cpu_budget.rs` (which includes it with `#[path]`) and the
//! criterion bench.
#![allow(dead_code)]

use std::sync::Arc;

use engine::{Command, Engine, EngineConfig, EngineHandle, TransportCmd};
use project::compile::compile_all;
use project::ids::{PatchId, PatternId, Slot, TrackId};
use project::model::{
    Clip, EffectKind, InsertModel, InstrumentRef, Note, Pattern, Project, StripModel, Track,
};
use project::patch::PatchSpec;
use project::timing::bar_ticks;

/// Bars in the one long pattern; at 120 bpm this is 128 s, far longer than a run.
const PATTERN_BARS: i64 = 64;

/// Sizes of a load: tracks, simultaneous notes per track and inserts per track.
#[derive(Debug, Clone, Copy)]
pub struct Load {
    pub tracks: usize,
    pub voices: usize,
    pub inserts: usize,
}

/// 16 tracks, 4 sustained notes each, 4 inserts each.
pub const REFERENCE: Load = Load {
    tracks: 16,
    voices: 4,
    inserts: 4,
};

fn insert(kind: EffectKind, params: &[(&str, f32)]) -> InsertModel {
    InsertModel {
        kind,
        params: params.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
        ..InsertModel::default()
    }
}

/// An Eq with non-identity settings (a default Eq is an exact identity).
fn reference_eq() -> InsertModel {
    insert(
        EffectKind::Eq,
        &[
            ("hp_hz", 120.0),
            ("lp_hz", 12_000.0),
            ("b1_gain_db", 3.0),
            ("b2_gain_db", -3.0),
            ("b3_gain_db", 2.0),
            ("b4_gain_db", -2.0),
        ],
    )
}

fn reference_filter() -> InsertModel {
    insert(
        EffectKind::Filter,
        &[("cutoff_hz", 2000.0), ("resonance", 0.3)],
    )
}

/// `n` inserts, alternating Eq and Filter, starting with Eq.
fn reference_inserts(n: usize) -> Vec<InsertModel> {
    (0..n)
        .map(|i| {
            if i % 2 == 0 {
                reference_eq()
            } else {
                reference_filter()
            }
        })
        .collect()
}

fn default_inserts(n: usize) -> Vec<InsertModel> {
    (0..n)
        .map(|i| InsertModel {
            kind: if i % 2 == 0 {
                EffectKind::Eq
            } else {
                EffectKind::Filter
            },
            ..InsertModel::default()
        })
        .collect()
}

fn long_pattern(voices: usize) -> Pattern {
    let length = bar_ticks(4, 4) * PATTERN_BARS;
    let notes = (0..voices)
        .map(|v| Note {
            start: 0,
            length,
            pitch: u8::try_from(36 + 4 * v).unwrap_or(120).min(120),
            velocity: 100,
            ..Note::default()
        })
        .collect();
    Pattern {
        id: PatternId(1),
        name: "Sustain".to_owned(),
        length,
        notes,
        ..Pattern::default()
    }
}

fn build_project(load: Load, inserts: &[InsertModel]) -> Project {
    let pattern = long_pattern(load.voices);
    let clip = Clip {
        pattern: pattern.id,
        length: pattern.length,
        ..Clip::default()
    };
    let mut project = Project::default();
    project.patches.push(PatchSpec {
        id: PatchId(1),
        name: "Init".to_owned(),
        ..PatchSpec::default()
    });
    project.patterns.push(pattern);
    for t in 0..load.tracks {
        project.tracks.push(Track {
            id: TrackId(u32::try_from(t).unwrap_or(0) + 1),
            name: format!("Track {t}"),
            instrument: InstrumentRef::Synth(PatchId(1)),
            clips: vec![clip.clone()],
            strip: StripModel {
                inserts: inserts.to_vec(),
                ..StripModel::default()
            },
            slot: Slot(u8::try_from(t).unwrap_or(0)),
            ..Track::default()
        });
    }
    project.recompute_next_id();
    project
}

/// The project of `load`: one long pattern of `voices` notes held for the
/// whole run, one clip per track, no loop, `inserts` non-identity inserts.
#[must_use]
pub fn reference_project(load: Load) -> Project {
    build_project(load, &reference_inserts(load.inserts))
}

/// The same project with every insert at its default parameters.
#[must_use]
pub fn default_insert_project(load: Load) -> Project {
    build_project(load, &default_inserts(load.inserts))
}

/// A bare engine with `project` installed and playing from tick 0.
///
/// # Panics
/// If the setup batch does not fit the command queue.
#[must_use]
pub fn rig(project: &Project, sample_rate: u32) -> (Engine, EngineHandle) {
    let (engine, mut handle) = Engine::bare(EngineConfig { sample_rate });
    let mut batch = vec![Command::BatchBegin];
    batch.extend(engine::build::mixer_commands_from(
        &project.mixer_snapshot(),
        sample_rate,
    ));
    batch.push(engine::build::routing_command(project).expect("valid routing"));
    batch.push(Command::SettleMixer);
    batch.push(Command::SetScore(Arc::new(compile_all(
        project,
        sample_rate,
    ))));
    batch.push(Command::Transport(TransportCmd::Play));
    batch.push(Command::BatchEnd);
    assert!(handle.send_batch(batch).is_ok(), "the queue has room");
    (engine, handle)
}
