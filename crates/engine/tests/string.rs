//! The plucked string through the whole engine: what the transport stops and
//! what an export leaves.

mod common;

use common::{BAR, SR, clip, compile, note, pattern, project, track};
use engine::offline::{self, RenderOptions, VecSink, render_project};
use engine::{Command, Engine, EngineConfig, TransportCmd};
use project::ids::{PatchId, StripId, TrackId};
use project::model::{InstrumentRef, Project};
use project::patch::{PatchSpec, SoundModel, StringSpec};

/// A low E held to the end of the bar on a string, the others ringing along.
fn held_low_e() -> Project {
    let mut p = project(
        &[(0, 120.0)],
        vec![pattern(1, BAR, 0.0, vec![note(0, BAR, 40, 110)])],
        vec![track(1, 0, vec![clip(1, 0, BAR, 0)])],
        None,
    );
    let id = PatchId(1);
    p.patches.push(PatchSpec {
        id,
        model: SoundModel::String,
        string: StringSpec {
            ring: 1.0,
            feedback: 1.0,
            unevenness: 1.0,
            ..StringSpec::default()
        },
        ..PatchSpec::default()
    });
    p.tracks[0].instrument = InstrumentRef::Synth(id);
    p
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

/// The commands that load `p` and play it from the start.
fn play(p: &Project) -> Vec<Command> {
    let snapshot = p
        .strip_snapshot(StripId::Track(TrackId(1)))
        .expect("the track");
    let synth = engine::build::instrument_swap(&snapshot, SR).expect("a synth");
    vec![
        Command::SetInstrument(synth),
        Command::SetScore(compile(p)),
        Command::Transport(TransportCmd::Play),
    ]
}

fn playing(p: &Project) -> (Engine, engine::EngineHandle) {
    let (engine, mut handle) = Engine::new(EngineConfig { sample_rate: SR });
    for command in play(p) {
        handle.send(command).expect("room");
    }
    (engine, handle)
}

#[test]
fn an_export_of_a_held_string_ends_and_repeats() {
    let p = held_low_e();
    let export = || {
        let mut sink = VecSink::default();
        let stats =
            render_project(&p, &RenderOptions::default(), &mut sink, None).expect("renders");
        assert!(!stats.tail_capped);
        sink.samples
    };
    let out = export();
    assert!(out == export(), "repeated exports are bit-identical");
    assert!(peak(&out) > 0.05);
    // Played on past the end of the file, what rings stays under -80 dBFS.
    let (mut engine, _handle) = playing(&p);
    let played = offline::render(&mut engine, 16 * SR as usize, 512);
    let rest = &played[out.len()..];
    assert!(peak(rest) < 1e-4, "{}", peak(rest));
}

#[test]
fn stop_pause_seek_and_panic_silence_a_ringing_string() {
    let stops: [fn() -> Command; 4] = [
        || Command::Transport(TransportCmd::Stop),
        || Command::Transport(TransportCmd::Pause),
        || Command::Transport(TransportCmd::Seek(BAR)),
        || Command::Panic,
    ];
    for stop in stops {
        let (mut engine, mut handle) = playing(&held_low_e());
        let ringing = offline::render(&mut engine, 9600, 64);
        assert!(peak(&ringing[9000..]) > 0.01);
        handle.send(stop()).expect("room");
        // the 30 ms fade and the limiter's look-ahead
        offline::render(&mut engine, 4800, 64);
        let after = offline::render(&mut engine, 9600, 64);
        assert_eq!(peak(&after), 0.0, "{:?}", stop());
    }
}
