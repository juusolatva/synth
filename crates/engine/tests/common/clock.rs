//! A rig for the count-in, metronome and recording tests: an engine whose
//! track 0 logs each note with the frame it reached the instrument.

use std::sync::{Arc, Mutex};

use dsp::{BLOCK, StereoBuf};
use engine::live::{LiveNote, LiveProducer};
use engine::mixer::StripRef;
use engine::{
    Command, Engine, EngineConfig, EngineHandle, Event, Instrument, NoteEvent, TimedEvent,
    TransportCmd,
};
use project::compile::{Score, compile_all};
use project::ids::ParamId;
use project::model::Note;
use project::timing::{TempoSeg, Tick, frame_of, tempo_segments};

use super::rig::{instrument_cmd, neutral, strip_cmd};
use super::{BAR, clip, pattern, project, track};

pub type Log = Arc<Mutex<Vec<(i64, NoteEvent)>>>;

#[derive(Debug)]
struct FrameLog {
    log: Log,
    blocks: i64,
}

impl Instrument for FrameLog {
    fn set_param(&mut self, _id: ParamId, _value: f32) {}
    fn render(&mut self, events: &[TimedEvent], _out: &mut StereoBuf) {
        let start = self.blocks * BLOCK as i64;
        let seen = events.iter().map(|e| (start + i64::from(e.frame), e.event));
        self.log.lock().unwrap().extend(seen);
        self.blocks += 1;
    }
    fn handle(&mut self, _event: NoteEvent) {}
    fn all_notes_off(&mut self) {}
}

/// Where and how fast a song plays.
#[derive(Debug, Clone, Copy)]
pub struct Timebase {
    pub sample_rate: u32,
    pub bpm: f32,
}

/// 48 kHz at 120 bpm: a beat is 24000 frames and a tick 25.
pub const PLAIN: Timebase = Timebase {
    sample_rate: super::SR,
    bpm: 120.0,
};

impl Timebase {
    /// The tempo map: this one tempo.
    pub fn tempo(self) -> Vec<TempoSeg> {
        let point = project::model::TempoPoint {
            tick: 0,
            bpm: self.bpm,
        };
        tempo_segments(&[point], self.sample_rate)
    }

    /// The frame of `tick` at this one tempo.
    pub fn frame(self, tick: Tick) -> i64 {
        frame_of(tick, &self.tempo())
    }

    /// The frames of a count-in of `ticks`: whole blocks.
    pub fn count_in_frames(self, ticks: Tick) -> i64 {
        let block = BLOCK as i64;
        (self.frame(ticks) + block - 1) / block * block
    }

    /// Four bars of one pattern on track slot 0.
    pub fn song(self, notes: Vec<Note>, loop_region: Option<(Tick, Tick)>) -> Arc<Score> {
        let p = project(
            &[(0, self.bpm)],
            vec![pattern(1, 4 * BAR, 0.0, notes)],
            vec![track(1, 0, vec![clip(1, 0, 4 * BAR, 0)])],
            loop_region,
        );
        Arc::new(compile_all(&p, self.sample_rate))
    }
}

pub struct Rig {
    pub engine: Engine,
    pub handle: EngineHandle,
    pub live: LiveProducer,
    pub log: Log,
}

impl Rig {
    pub fn new(sample_rate: u32) -> Self {
        let (engine, mut handle) = Engine::bare(EngineConfig { sample_rate });
        let live = handle.take_live().unwrap();
        let log = Log::default();
        let mut rig = Self {
            engine,
            handle,
            live,
            log,
        };
        rig.send(strip_cmd(StripRef::Track(0), &neutral()));
        let instrument = FrameLog {
            log: Arc::clone(&rig.log),
            blocks: 0,
        };
        rig.send(instrument_cmd(0, instrument));
        rig
    }

    /// A rig at `PLAIN`'s rate with `score` installed, stopped.
    pub fn with_score(score: Arc<Score>) -> Self {
        let mut rig = Self::new(super::SR);
        rig.send(Command::SetScore(score));
        rig
    }

    pub fn send(&mut self, cmd: Command) {
        self.handle.send(cmd).unwrap();
    }

    pub fn transport(&mut self, cmd: TransportCmd) {
        self.send(Command::Transport(cmd));
    }

    pub fn key(&mut self, pitch: u8, vel: u8) {
        let note = LiveNote {
            track: 0,
            pitch,
            vel,
        };
        self.live.push(note).unwrap();
    }

    /// Renders `frames` and returns the left channel.
    pub fn run(&mut self, frames: i64) -> Vec<f32> {
        let mut out = vec![0.0; 2 * usize::try_from(frames).unwrap()];
        self.engine.process(&mut out);
        self.handle.collect_garbage();
        out.iter().step_by(2).copied().collect()
    }

    /// The events since the last call, score acknowledgements left out.
    pub fn events(&mut self) -> Vec<Event> {
        std::iter::from_fn(|| self.handle.poll_event())
            .filter(|e| !matches!(e, Event::ScoreAck(_)))
            .collect()
    }

    /// The pitches started so far, with their frames.
    pub fn ons(&self) -> Vec<(i64, u8)> {
        let log = self.log.lock().unwrap();
        log.iter()
            .filter_map(|&(frame, event)| match event {
                NoteEvent::On { pitch, .. } => Some((frame, pitch)),
                _ => None,
            })
            .collect()
    }
}
