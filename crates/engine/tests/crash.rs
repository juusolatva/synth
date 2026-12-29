//! The crash through the whole engine: a score on a kit and on a synth track,
//! the transport, callback sizes and export.

mod common;

use std::sync::{Arc, Weak};
use std::thread;
use std::time::{Duration, Instant};

use common::rig::crash_spec;
use common::{SR, callbacks, clip, compile, note, pattern};
use engine::crash::{self, CrashBank, SLOTS};
use engine::offline::{self, RenderOptions, VecSink, render_project};
use engine::{Command, Engine, EngineConfig, EngineHandle, TransportCmd};
use project::ids::{KitId, PatchId, StripId, TrackId};
use project::model::{InstrumentRef, KitSpec, PadSource, PadSpec, Project, Track};
use project::patch::presets;

const CRASH: u8 = 49;
const RIDE: u8 = 51;
const BAR: i64 = 3840;
const TRACK: TrackId = TrackId(101);
/// A rate that no other test here holds a bank of, so that only the pin of
/// `prepare` can keep it.
const LIVE: u32 = 44_077;

/// Notes at ticks inside blocks: enough hits to have more than eight ringing,
/// and the ride, which chokes the crash once.
fn notes() -> Vec<(i64, u8, u8)> {
    let mut notes: Vec<(i64, u8, u8)> = (0..14)
        .map(|k| (1 + 67 * k, CRASH, 40 + 6 * k as u8))
        .collect();
    notes.push((1000, RIDE, 1));
    notes.extend([(1101, CRASH, 127), (1303, CRASH, 100)]);
    notes
}

/// One bar of `notes` on the only track, which plays `instrument`.
fn song(mut p: Project, instrument: InstrumentRef, notes: &[(i64, u8, u8)]) -> Project {
    p.tracks.push(Track {
        id: TRACK,
        instrument,
        ..Track::default()
    });
    let notes = notes
        .iter()
        .map(|&(start, pitch, vel)| note(start, 120, pitch, vel));
    p.patterns = vec![pattern(1, BAR, 0.0, notes.collect())];
    p.tracks[0].clips = vec![clip(1, 0, BAR, 0)];
    p.recompute_next_id();
    p
}

/// The factory kit with a calculated crash, in one choke group with the ride.
fn kit_project(notes: &[(i64, u8, u8)]) -> Project {
    let mut p = Project::default();
    let mut pads = Vec::new();
    for (id, (pad, preset)) in (1..).zip(presets::basic_kit()) {
        let id = PatchId(id);
        let patch = if pad.note == CRASH {
            crash_spec(id)
        } else {
            project::patch::PatchSpec { id, ..preset }
        };
        p.patches.push(patch);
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
    song(p, InstrumentRef::DrumKit(kit), notes)
}

/// The kit of [`kit_project`] with only its crash pad.
fn crash_pad_project(notes: &[(i64, u8, u8)]) -> Project {
    let mut p = kit_project(notes);
    p.drum_kits[0].pads.retain(|pad| pad.note == CRASH);
    p
}

fn synth_project(notes: &[(i64, u8, u8)]) -> Project {
    let mut p = Project::default();
    p.patches.push(crash_spec(PatchId(1)));
    song(p, InstrumentRef::Synth(PatchId(1)), notes)
}

fn instrument(p: &Project, sample_rate: u32) -> Command {
    let snapshot = p.strip_snapshot(StripId::Track(TRACK)).expect("the track");
    let swap = engine::build::instrument_swap(&snapshot, sample_rate);
    Command::SetInstrument(swap.expect("an instrument"))
}

/// The commands that load `p` and start it.
fn play(p: &Project) -> Vec<Command> {
    vec![
        instrument(p, SR),
        Command::SetScore(compile(p)),
        Command::Transport(TransportCmd::Play),
    ]
}

/// An engine with the mixer of `p`, as an export builds it, playing it.
fn engine_playing(p: &Project) -> (Engine, EngineHandle) {
    let (engine, mut handle) = Engine::bare(EngineConfig { sample_rate: SR });
    let mut commands = engine::build::mixer_commands(p, SR);
    commands.extend(play(p));
    send(&mut handle, commands);
    (engine, handle)
}

fn send(handle: &mut EngineHandle, commands: Vec<Command>) {
    for command in commands {
        handle.send(command).expect("room");
    }
}

fn export(p: &Project, sample_rate: u32) -> Vec<f32> {
    let options = RenderOptions {
        sample_rate,
        ..RenderOptions::default()
    };
    let mut sink = VecSink::default();
    render_project(p, &options, &mut sink, None).expect("renders");
    sink.samples
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

fn apart(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).fold(0.0, |m, (x, y)| m.max((x - y).abs()))
}

#[test]
fn a_crash_score_renders_alike_at_any_callback_size() {
    let _bank = crash::prepare_blocking(SR);
    for p in [kit_project(&notes()), synth_project(&notes())] {
        let stop = || Command::Transport(TransportCmd::Stop);
        let go = || Command::Transport(TransportCmd::Play);
        let hit = || Command::NoteOn {
            track: 0,
            pitch: CRASH,
            vel: 90,
        };
        callbacks::assert_size_invariant(0.02, |sizes| {
            let commands = vec![
                (300, Command::Panic),
                (300, hit()),
                (450, stop()),
                (460, go()),
                (700, Command::Transport(TransportCmd::Seek(0))),
            ];
            callbacks::render_script(sizes, play(&p), commands)
        });
    }
}

#[test]
fn an_export_repeats_and_equals_playback_from_the_start() {
    let _bank = crash::prepare_blocking(SR);
    for p in [kit_project(&notes()), synth_project(&notes())] {
        let out = export(&p, SR);
        assert!(out == export(&p, SR), "repeated exports are bit-identical");
        assert!(peak(&out) > 0.02);
        let (mut engine, _handle) = engine_playing(&p);
        let latency = engine.latency_frames();
        let skip = 2 * latency;
        let played = offline::render(&mut engine, out.len() / 2 + latency, 512);
        // the export fades the very end of its tail
        let n = out.len() - 2 * 4800;
        let off = apart(&played[skip..skip + n], &out[..n]);
        assert!(off < 1e-6, "off by {off}");
    }
}

/// Plays, is hit by hand, and plays again after a stop: the second time sounds
/// like the first, with the same takes of the cymbal.
#[test]
fn playing_again_gives_the_same_output() {
    let _bank = crash::prepare_blocking(SR);
    // the crash alone: the noise of other sounds runs on from play to play
    for p in [synth_project(&notes()), crash_pad_project(&notes())] {
        assert_plays_alike_twice(&p);
    }
}

fn assert_plays_alike_twice(p: &Project) {
    let (mut engine, mut handle) = engine_playing(p);
    let first = offline::render(&mut engine, 96_000, 512);
    assert!(peak(&first) > 0.02);
    send(&mut handle, vec![Command::Transport(TransportCmd::Stop)]);
    offline::render(&mut engine, 24_000, 512);
    // counted while stopped, and forgotten when the transport starts
    let hit = Command::NoteOn {
        track: 0,
        pitch: CRASH,
        vel: 127,
    };
    send(&mut handle, vec![hit]);
    offline::render(&mut engine, 6 * SR as usize + 24_000, 512);
    send(&mut handle, vec![Command::Transport(TransportCmd::Play)]);
    let again = offline::render(&mut engine, 96_000, 512);
    let off = apart(&first, &again);
    assert!(off < 1e-5, "off by {off}");
}

/// Waits for the worker that `prepare` starts to fill the bank. The limit only
/// ends a hang: with coverage counted on a busy runner, this takes minutes.
fn wait_until_filled(bank: &Weak<CrashBank>) {
    let start = Instant::now();
    loop {
        let ready = bank.upgrade().expect("pinned").ready();
        if ready == SLOTS {
            return;
        }
        let waited = start.elapsed();
        assert!(waited < Duration::from_secs(600), "{ready} buffers");
        thread::sleep(Duration::from_millis(20));
    }
}

/// The only test here that prepares the live bank.
#[test]
fn prepare_fills_a_bank_that_stays_through_a_render_at_another_rate() {
    crash::prepare(LIVE);
    // no `Arc` is held here: the pin alone keeps the bank
    let live = Arc::downgrade(&crash::bank(LIVE));
    wait_until_filled(&live);
    let out = export(&synth_project(&[(0, CRASH, 127)]), 44_100);
    assert!(peak(&out) > 0.02, "not silent");
    let kept = live.upgrade().expect("still pinned");
    assert!(Arc::ptr_eq(&kept, &crash::bank(LIVE)));
}

#[test]
fn a_song_without_a_crash_calculates_nothing() {
    let p = kit_project(&notes());
    assert!(crash::needed(&p));
    let mut without = Project {
        patches: presets::factory(),
        ..Project::default()
    };
    // whatever the factory sounds are, none of these is the crash
    without.patches.retain(|s| !s.uses_crash());
    assert!(!crash::needed(&without));
    // a rate of its own, so that no other test fills this bank
    let bank = crash::bank(44_111);
    let without = song(without, InstrumentRef::Synth(PatchId(0)), &[(0, 60, 100)]);
    export(&without, 44_111);
    assert_eq!(bank.ready(), 0);
}
