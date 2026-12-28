//! The ride through the whole engine: a score on a kit that has it, the
//! transport, callback sizes and export.

mod common;

use common::rig::hold_crash_bank;
use common::{SR, callbacks, clip, compile, note, pattern};
use engine::offline::{self, RenderOptions, VecSink, render_project};
use engine::{Command, Engine, EngineConfig, TransportCmd};
use project::ids::{KitId, PatchId, TrackId};
use project::model::{InstrumentRef, KitSpec, PadSource, PadSpec, Project, Track};
use project::patch::{PatchSpec, presets};

const CRASH: u8 = 49;
const RIDE: u8 = 51;
const BAR: i64 = 3840;

/// A track playing the factory kit, the crash in one choke group with the ride.
fn kit_project(notes: &[(i64, u8)]) -> Project {
    hold_crash_bank();
    let mut p = Project::default();
    let mut pads = Vec::new();
    for (id, (pad, preset)) in (1..).zip(presets::basic_kit()) {
        let id = PatchId(id);
        p.patches.push(PatchSpec { id, ..preset });
        let choke = if [CRASH, RIDE].contains(&pad.note) {
            2
        } else {
            pad.choke
        };
        pads.push(PadSpec {
            source: PadSource::Patch(id),
            choke,
            ..pad
        });
    }
    let kit = KitId(100);
    p.drum_kits.push(KitSpec {
        id: kit,
        name: presets::BASIC_KIT_NAME.to_owned(),
        pads,
    });
    p.tracks.push(Track {
        id: TrackId(101),
        instrument: InstrumentRef::DrumKit(kit),
        ..Track::default()
    });
    let notes = (1..).zip(notes);
    let notes = notes.map(|(_, &(start, pitch))| note(start, 120, pitch, 127));
    p.patterns = vec![pattern(1, BAR, 0.0, notes.collect())];
    p.tracks[0].clips = vec![clip(1, 0, BAR, 0)];
    p.recompute_next_id();
    p
}

/// The commands that load `p` and start it.
fn play(p: &Project) -> Vec<Command> {
    let snapshot = p
        .strip_snapshot(project::ids::StripId::Track(TrackId(101)))
        .expect("the track");
    let kit = engine::build::instrument_swap(&snapshot, SR).expect("a kit");
    vec![
        Command::SetInstrument(kit),
        Command::SetScore(compile(p)),
        Command::Transport(TransportCmd::Play),
    ]
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

/// Notes of the two cymbals at ticks that fall inside blocks.
const NOTES: [(i64, u8); 5] = [
    (1, RIDE),
    (479, RIDE),
    (1003, CRASH),
    (1501, RIDE),
    (2207, RIDE),
];

/// Loads and plays `p` with `commands` at their blocks.
fn render(p: &Project, sizes: &[usize], commands: Vec<(usize, Command)>) -> Vec<f32> {
    callbacks::render_script(sizes, play(p), commands)
}

#[test]
fn a_ride_score_renders_alike_at_any_callback_size() {
    let p = kit_project(&NOTES);
    let pause = || Command::Transport(TransportCmd::Pause);
    let go = || Command::Transport(TransportCmd::Play);
    let hit = || Command::NoteOn {
        track: 0,
        pitch: RIDE,
        vel: 90,
    };
    callbacks::assert_size_invariant(0.05, |sizes| {
        // a panic, and a hit while it still fades; then a pause and a resume
        let commands = vec![
            (100, Command::Panic),
            (100, hit()),
            (200, pause()),
            (300, go()),
            (500, Command::Transport(TransportCmd::Seek(0))),
        ];
        render(&p, sizes, commands)
    });
}

#[test]
fn stop_pause_seek_and_panic_silence_a_ringing_ride() {
    let stops: [fn() -> Command; 4] = [
        || Command::Transport(TransportCmd::Stop),
        || Command::Transport(TransportCmd::Pause),
        || Command::Transport(TransportCmd::Seek(BAR)),
        || Command::Panic,
    ];
    for stop in stops {
        let (mut engine, mut handle) = Engine::new(EngineConfig { sample_rate: SR });
        for command in play(&kit_project(&[(0, RIDE)])) {
            handle.send(command).expect("room");
        }
        let ringing = offline::render(&mut engine, 9600, 64);
        assert!(peak(&ringing[9000..]) > 0.01);
        handle.send(stop()).expect("room");
        // the 30 ms fade and the limiter's look-ahead
        offline::render(&mut engine, 4800, 64);
        let after = offline::render(&mut engine, 9600, 64);
        assert_eq!(peak(&after), 0.0, "{:?}", stop());
    }
}

#[test]
fn an_export_repeats_and_does_not_cut_the_ring() {
    let p = kit_project(&[(0, RIDE)]);
    let export = || {
        let mut sink = VecSink::default();
        render_project(&p, &RenderOptions::default(), &mut sink, None).expect("renders");
        sink.samples
    };
    let out = export();
    assert!(out == export(), "repeated exports are bit-identical");
    assert!(peak(&out) > 0.05);
    // Played on past the end of the file, the ring stays under -80 dBFS.
    let (mut engine, mut handle) = Engine::new(EngineConfig { sample_rate: SR });
    for command in play(&p) {
        handle.send(command).expect("room");
    }
    let played = offline::render(&mut engine, 12 * SR as usize, 512);
    let rest = &played[out.len()..];
    assert!(
        peak(rest) < 1e-4,
        "{} after {} samples",
        peak(rest),
        out.len()
    );
}
