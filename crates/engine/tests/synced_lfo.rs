//! Tempo-synced LFOs against the transport (PLAN.md 3.6): an LFO that does not
//! retrigger stands where the song does, whatever led there.

mod common;

use std::sync::{Arc, Mutex};

use common::rig::{drum_project, instrument_cmd};
use common::{BAR, BEAT, SR, clip, compile, note, pattern, project, track};
use dsp::lfo::LfoWave;
use dsp::osc::Waveform;
use dsp::{BLOCK, StereoBuf};
use engine::offline::{RenderOptions, RenderRange, VecSink, render_project};
use engine::synth::{LfoSettings, OscSettings, SynthPatch, compile_patch};
use engine::{
    BeatClock, Command, Engine, EngineConfig, EngineHandle, Instrument, NoteEvent, TimedEvent,
    TransportCmd,
};
use project::compile::Score;
use project::ids::{ParamId, PatchId};
use project::model::{InstrumentRef, Note, Project};
use project::patch::{LfoSync, ModDest, ModSlot, ModSource};
use project::timing::{Tick, frame_of};

const PITCH: u8 = 60;

/// One track playing `notes`, four bars long.
fn song(bpm: f32, notes: Vec<Note>, loop_region: Option<(Tick, Tick)>) -> Project {
    project(
        &[(0, bpm)],
        vec![pattern(1, 4 * BAR, 0.0, notes)],
        vec![track(1, 0, vec![clip(1, 0, 4 * BAR, 0)])],
        loop_region,
    )
}

/// A square wave under a square tremolo of full depth: a note is silent in the
/// first half of each LFO cycle and sounds in the second.
fn gate(sync: LfoSync, retrigger: bool) -> SynthPatch {
    let mut patch = SynthPatch::sine();
    patch.oscs[0] = OscSettings {
        wave: Waveform::Square,
        level: 0.5,
        ..OscSettings::default()
    };
    patch.lfo = LfoSettings {
        wave: LfoWave::Square,
        sync,
        retrigger,
        ..patch.lfo
    };
    patch.routing.lfo_to_amp = 1.0;
    patch
}

struct Player {
    engine: Engine,
    handle: EngineHandle,
}

impl Player {
    fn new(patch: SynthPatch) -> Self {
        let (engine, handle) = Engine::with_patch(EngineConfig { sample_rate: SR }, patch);
        Self { engine, handle }
    }

    fn send(&mut self, cmd: Command) {
        self.handle.send(cmd).expect("the queue has room");
    }

    fn play(&mut self, score: Arc<Score>) {
        self.send(Command::SetScore(score));
        self.send(Command::Transport(TransportCmd::Play));
    }

    /// The left channel of the next `blocks` blocks.
    fn run(&mut self, blocks: usize) -> Vec<f32> {
        let mut out = vec![0.0f32; blocks * BLOCK * 2];
        self.engine.process(&mut out);
        self.handle.collect_garbage();
        out.iter().step_by(2).copied().collect()
    }

    /// The output frames, taken back by the master's delay, at which the sound
    /// comes on, to within 32 frames.
    fn onsets(&self, out: &[f32]) -> Vec<i64> {
        let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        let latency = self.engine.latency_frames() as i64;
        let loud: Vec<bool> = out
            .chunks(32)
            .map(|w| w.iter().any(|x| x.abs() > 0.5 * peak))
            .collect();
        (1..loud.len())
            .filter(|&i| loud[i] && !loud[i - 1])
            .map(|i| 32 * i as i64 - latency)
            .collect()
    }
}

/// Frames per tick.
fn tpf(bpm: f64) -> f64 {
    f64::from(SR) * 60.0 / (bpm * 960.0)
}

/// Each of `ticks` is `phase` into a cycle of `length`, within 3 ticks (a
/// control tick is under 1, and the onset window a little over 1).
fn assert_on_the_grid(ticks: &[f64], length: f64, phase: f64) {
    for &tick in ticks {
        let off = (tick - phase + length / 2.0).rem_euclid(length) - length / 2.0;
        assert!(off.abs() < 3.0, "{tick} is {off} off the grid of {ticks:?}");
    }
}

#[test]
fn a_locked_lfo_is_on_the_beat_and_stays_there_after_a_tempo_change() {
    // The note starts off the beat: its own start must not set the phase.
    let notes = vec![note(300, 4 * BAR - 300, PITCH, 100)];
    let at = |bpm| compile(&song(bpm, notes.clone(), None));
    let mut player = Player::new(gate(LfoSync::N1_4, false));
    player.play(at(120.0));
    let swap = 1000;
    let mut out = player.run(swap);
    player.send(Command::SetScore(at(90.0)));
    out.extend(player.run(3000));
    let swap = (swap * BLOCK) as f64;
    let ticks: Vec<f64> = player
        .onsets(&out)
        .into_iter()
        .map(|frame| {
            let frame = frame as f64;
            frame.min(swap) / tpf(120.0) + (frame - swap).max(0.0) / tpf(90.0)
        })
        .collect();
    let after = ticks.iter().filter(|&&t| t > swap / tpf(120.0)).count();
    assert!(ticks.len() >= 6 && after >= 4, "{ticks:?}");
    assert_on_the_grid(&ticks, 960.0, 480.0);
}

#[test]
fn a_locked_lfo_is_the_same_in_each_pass_of_a_loop_of_whole_cycles() {
    // Three beats are two cycles of 1/4D, and at this tempo not whole blocks.
    let notes = vec![note(200, 3 * BEAT - 200, PITCH, 100)];
    let p = song(97.0, notes, Some((0, 3 * BEAT)));
    let score = compile(&p);
    let loop_frames = frame_of(3 * BEAT, &score.tempo);
    let mut player = Player::new(gate(LfoSync::N1_4D, false));
    player.play(score);
    let out = player.run(5 * loop_frames as usize / BLOCK);
    let ticks: Vec<f64> = player
        .onsets(&out)
        .into_iter()
        .map(|frame| (frame % loop_frames) as f64 / tpf(97.0))
        .collect();
    assert!(ticks.len() >= 9, "{ticks:?}");
    assert_on_the_grid(&ticks, 1440.0, 720.0);
}

#[test]
fn a_synced_lfo_that_retriggers_takes_its_phase_from_the_note() {
    let notes = vec![note(300, 3 * BAR, PITCH, 100)];
    let mut player = Player::new(gate(LfoSync::N1_4, true));
    player.play(compile(&song(120.0, notes, None)));
    let out = player.run(2000);
    let ticks: Vec<f64> = player
        .onsets(&out)
        .into_iter()
        .map(|frame| frame as f64 / tpf(120.0))
        .collect();
    assert!(ticks.len() >= 4, "{ticks:?}");
    assert_on_the_grid(&ticks, 960.0, 300.0 + 480.0);
}

#[test]
fn a_stopped_synced_lfo_runs_at_the_tempo() {
    let mut player = Player::new(gate(LfoSync::N1_4, false));
    player.send(Command::SetScore(compile(&song(90.0, vec![], None))));
    player.send(Command::NoteOn {
        track: 0,
        pitch: PITCH,
        vel: 100,
    });
    let out = player.run(2000);
    let onsets = player.onsets(&out);
    assert!(onsets.len() >= 3, "{onsets:?}");
    // A beat at 90 bpm is 32000 frames.
    for pair in onsets.windows(2) {
        assert!((pair[1] - pair[0] - 32_000).abs() <= 64, "{onsets:?}");
    }
}

/// A saw tremolo and sample and hold on the pitch, both locked.
fn locked_pair() -> SynthPatch {
    let mut patch = gate(LfoSync::N1_2, false);
    patch.lfo.wave = LfoWave::Saw;
    patch.amp_env.release_s = 0.02;
    patch.lfo2 = LfoSettings {
        wave: LfoWave::SampleAndHold,
        sync: LfoSync::N1_16,
        ..patch.lfo2
    };
    patch.mods.0[0] = ModSlot {
        from: ModSource::Lfo2,
        to: ModDest::Pitch,
        amount: 0.5,
        via: ModSource::Off,
    };
    patch
}

#[test]
fn a_locked_lfo_is_the_same_from_a_seek_as_from_the_start() {
    // The first note leaves the voice's LFOs somewhere else than at rest.
    let notes = vec![
        note(0, 240, PITCH, 100),
        note(2 * BEAT, 2 * BEAT, PITCH, 100),
    ];
    let score = compile(&song(120.0, notes, None));
    // Two beats: 750 whole blocks.
    let skipped = 750;
    let mut through = Player::new(locked_pair());
    through.play(Arc::clone(&score));
    let whole = through.run(skipped + 600);
    let mut sought = Player::new(locked_pair());
    sought.send(Command::SetScore(score));
    sought.send(Command::Transport(TransportCmd::Seek(2 * BEAT)));
    sought.send(Command::Transport(TransportCmd::Play));
    let tail = sought.run(600);
    assert!(tail.iter().any(|x| x.abs() > 0.05));
    assert_eq!(whole[skipped * BLOCK..], tail[..]);
}

#[test]
fn an_export_sounds_as_playback_does_after_notes_played_while_stopped() {
    let mut p = drum_project(InstrumentRef::Synth(PatchId(1)));
    let patch = &mut p.patches[0];
    patch.amp_env.release_s = 0.02;
    patch.lfo.sync = LfoSync::N1_8T;
    patch.routing.lfo_to_cutoff_oct = 2.0;
    patch.lfo2.wave = project::patch::LfoWave::SampleAndHold;
    patch.lfo2.sync = LfoSync::N1_16;
    patch.mods.0[0] = locked_pair().mods.0[0];
    let live_patch = compile_patch(patch);
    p.patterns = vec![pattern(1, BAR, 0.0, vec![note(BEAT, BEAT, PITCH, 100)])];
    p.tracks[0].clips = vec![clip(1, 0, BAR, 0)];

    let options = RenderOptions {
        sample_rate: SR,
        range: RenderRange::Song,
        max_tail_s: 0.0,
        ..RenderOptions::default()
    };
    let mut sink = VecSink::default();
    render_project(&p, &options, &mut sink, None).expect("the song renders");
    let export: Vec<f32> = sink.samples.iter().step_by(2).copied().collect();

    let (engine, handle) = Engine::bare(EngineConfig { sample_rate: SR });
    let mut live = Player { engine, handle };
    for cmd in engine::build::mixer_commands(&p, SR) {
        live.send(cmd);
    }
    live.send(Command::SetPatch(Box::new(engine::PatchSwap {
        track: 0,
        patch: live_patch,
    })));
    live.send(Command::SetScore(compile(&p)));
    live.send(Command::NoteOn {
        track: 0,
        pitch: PITCH,
        vel: 100,
    });
    live.run(100);
    live.send(Command::NoteOff {
        track: 0,
        pitch: PITCH,
    });
    live.run(1000);
    live.send(Command::Transport(TransportCmd::Play));
    let latency = live.engine.latency_frames();
    let played = live.run((export.len() + latency) / BLOCK + 1);
    assert!(export.iter().any(|x| x.abs() > 0.05));
    let worst = export
        .iter()
        .zip(&played[latency..])
        .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
    assert!(worst < 1e-5, "{worst}");
}

/// Silent; logs the clock of every block.
#[derive(Debug)]
struct ClockLog(Arc<Mutex<Vec<BeatClock>>>);

impl Instrument for ClockLog {
    fn set_param(&mut self, _id: ParamId, _value: f32) {}
    fn set_clock(&mut self, clock: &BeatClock) {
        self.0.lock().unwrap().push(*clock);
    }
    fn render(&mut self, _events: &[TimedEvent], _out: &mut StereoBuf) {}
    fn handle(&mut self, _event: NoteEvent) {}
    fn all_notes_off(&mut self) {}
}

/// The clocks of `blocks` blocks of `score` after `transport`.
fn clocks(score: Arc<Score>, transport: &[TransportCmd], blocks: usize) -> Vec<BeatClock> {
    let log = Arc::default();
    let mut player = Player::new(SynthPatch::sine());
    player.send(instrument_cmd(0, ClockLog(Arc::clone(&log))));
    player.send(Command::SetScore(score));
    for &cmd in transport {
        player.send(Command::Transport(cmd));
    }
    player.run(blocks);
    let log = log.lock().unwrap();
    log.clone()
}

/// The ticks a block of 64 frames lasts at 97 bpm.
const STEP: f64 = 64.0 * 97.0 * 960.0 / (60.0 * SR as f64);

fn odd_song(loop_region: Option<(Tick, Tick)>) -> Arc<Score> {
    compile(&song(97.0, vec![], loop_region))
}

#[test]
fn the_clock_stands_still_while_stopped() {
    let log = clocks(odd_song(None), &[TransportCmd::Seek(BAR)], 3);
    for clock in log {
        assert!(!clock.running && clock.wrap.is_none());
        assert_eq!(clock.bpm, 97.0);
        assert!((clock.tick - BAR as f64).abs() < 0.1, "{clock:?}");
    }
}

#[test]
fn the_clock_runs_through_a_count_in_into_the_song() {
    let go = [TransportCmd::Seek(BAR), TransportCmd::PlayAfter(BEAT)];
    let log = clocks(odd_song(None), &go, 600);
    // The count-in is whole blocks, so it starts a little over a beat early.
    let lead = BAR as f64 - log[0].tick;
    assert!(lead >= BEAT as f64 && lead < BEAT as f64 + STEP, "{lead}");
    for pair in log.windows(2) {
        assert!(pair[0].running && pair[0].wrap.is_none());
        let step = pair[1].tick - pair[0].tick;
        assert!((step - STEP).abs() < 0.1, "{pair:?}");
    }
    assert!(log[599].tick > BAR as f64 + 100.0, "into the song");
}

#[test]
fn the_clock_gives_the_frame_of_a_loop_wrap() {
    let log = clocks(odd_song(Some((0, BEAT))), &[TransportCmd::Play], 1200);
    let wraps: Vec<&BeatClock> = log.iter().filter(|c| c.wrap.is_some()).collect();
    assert!(wraps.len() >= 2, "{}", wraps.len());
    for clock in wraps {
        let (at, tick) = clock.wrap.expect("filtered");
        let at = usize::from(at);
        assert!(tick.abs() < 0.1, "{clock:?}");
        assert!(
            (clock.tick_at(at - 1) - BEAT as f64).abs() < 0.1,
            "{clock:?}"
        );
        assert!(clock.tick_at(at).abs() < 0.1, "{clock:?}");
    }
    assert!(log.iter().all(|c| c.tick > -0.1 && c.tick < BEAT as f64));
}
