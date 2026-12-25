//! The modulation effects in the engine (PLAN.md 5.3): the same output for any
//! callback size, synced and free, through a loop that wraps inside a block,
//! and an export that is what was heard.

mod common;

use common::callbacks::{assert_size_invariant, render_on};
use common::{BAR, BEAT, SR, clip, compile, note, pattern, project, track};
use engine::offline::{RenderOptions, VecSink, render_project};
use engine::{Command, Engine, EngineConfig, TransportCmd, build};
use project::automation::{AutoLane, AutoPoint};
use project::model::{EffectKind, InsertModel, Project};
use project::timing::Tick;

type Params = &'static [(&'static str, f32)];

/// `insert` with a lane of `key` from `from` to `to` over the bar.
fn moving(mut insert: InsertModel, key: &str, (from, to): (f32, f32)) -> InsertModel {
    let points = [(0, from), (BAR, to)]
        .map(|(tick, value)| AutoPoint {
            tick,
            value,
            hold: false,
        })
        .to_vec();
    let lane = AutoLane {
        muted: false,
        points,
    };
    insert.automation.insert(key.to_owned(), lane);
    insert
}

/// Each kind with settings of a synced and of a free sweep.
const CASES: [(EffectKind, Params, Params); 3] = [
    (
        EffectKind::Chorus,
        &[("sync", 9.0), ("voices", 4.0), ("depth_ms", 8.0)],
        &[("rate_hz", 3.7), ("voices", 3.0), ("depth_ms", 6.0)],
    ),
    (
        EffectKind::Phaser,
        &[("sync", 6.0), ("feedback", 0.7), ("stages", 2.0)],
        &[("rate_hz", 1.9), ("feedback", -0.8), ("depth_oct", 3.0)],
    ),
    (
        EffectKind::Tremolo,
        &[("sync", 12.0), ("depth", 0.9), ("shape", 2.0)],
        &[
            ("rate_hz", 6.3),
            ("depth", 1.0),
            ("mode", 1.0),
            ("shape", 3.0),
        ],
    ),
];

fn insert(kind: EffectKind, params: Params) -> InsertModel {
    InsertModel {
        kind,
        params: params.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
        ..InsertModel::default()
    }
}

/// One bar of held notes through `inserts`, at a tempo whose beats are no
/// whole number of blocks.
fn song(inserts: Vec<InsertModel>, loop_region: Option<(Tick, Tick)>) -> Project {
    let notes = vec![note(0, BEAT, 45, 100), note(BEAT, 3 * BEAT, 57, 100)];
    let mut p = project(
        &[(0, 97.0)],
        vec![pattern(1, BAR, 0.0, notes)],
        vec![track(1, 0, vec![clip(1, 0, BAR, 0)])],
        loop_region,
    );
    p.tracks[0].strip.inserts = inserts;
    p
}

/// What an engine needs to play `p` from the start, as an export sets it up.
fn setup(p: &Project) -> Vec<Command> {
    let mut commands = vec![Command::BatchBegin];
    commands.extend(build::mixer_commands(p, SR));
    commands.push(build::routing_command(p).expect("routes"));
    commands.push(Command::SettleMixer);
    commands.push(Command::SetScore(compile(p)));
    commands.push(Command::Transport(TransportCmd::Play));
    commands.push(Command::BatchEnd);
    commands
}

#[test]
fn the_callback_sizes_change_nothing() {
    for (kind, synced, free) in CASES {
        let p = song(
            vec![insert(kind, synced), insert(kind, free)],
            Some((0, 3 * BEAT)),
        );
        let dry = song(Vec::new(), Some((0, 3 * BEAT)));
        let render = |p: &Project, sizes: &[usize]| {
            let pair = Engine::new(EngineConfig { sample_rate: SR });
            render_on::<Command>(pair, sizes, setup(p), Vec::new())
        };
        assert!(render(&p, &[64]) != render(&dry, &[64]), "{kind:?}");
        assert_size_invariant(0.05, |sizes| render(&p, sizes));
    }
}

#[test]
fn lanes_move_a_sweep_the_same_for_any_callback_size() {
    for (kind, synced, free) in CASES {
        let plain = vec![insert(kind, synced), insert(kind, free)];
        let lanes = vec![
            moving(insert(kind, synced), "sync", (4.0, 12.0)),
            moving(insert(kind, free), "rate_hz", (0.5, 5.0)),
        ];
        let render = |inserts: &[InsertModel], sizes: &[usize]| {
            let p = song(inserts.to_vec(), None);
            let pair = Engine::new(EngineConfig { sample_rate: SR });
            render_on::<Command>(pair, sizes, setup(&p), Vec::new())
        };
        assert!(
            render(&lanes, &[64]) != render(&plain, &[64]),
            "{kind:?}: the lanes are not heard"
        );
        assert_size_invariant(0.05, |sizes| render(&lanes, sizes));
    }
}

fn export(p: &Project) -> Vec<f32> {
    let options = RenderOptions {
        sample_rate: SR,
        ..RenderOptions::default()
    };
    let mut sink = VecSink::default();
    render_project(p, &options, &mut sink, None).expect("render");
    sink.samples
}

#[test]
fn an_export_is_what_was_heard() {
    for (kind, synced, free) in CASES {
        let p = song(vec![insert(kind, synced), insert(kind, free)], None);
        let exported = export(&p);
        assert_eq!(exported, export(&p), "{kind:?}: twice");
        let (mut engine, mut handle) = Engine::new(EngineConfig { sample_rate: SR });
        for command in setup(&p) {
            handle.send(command).expect("the queue has room");
        }
        let latency = engine.latency_frames() * 2;
        let mut live = vec![0.0f32; latency + 2 * SR as usize];
        engine.process(&mut live);
        let heard = &live[latency..];
        assert!(heard == &exported[..heard.len()], "{kind:?}");
    }
}
