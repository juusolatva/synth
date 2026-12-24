//! The metronome: a short sine on every beat, higher on the first of a bar,
//! added after the master chain and delayed by the master's latency so that
//! it lines up with the music.

use std::f32::consts::TAU;

use dsp::db::db_to_gain;
use dsp::{BLOCK, StereoBuf};
use project::timing::{PPQ, TempoSeg, Tick, frame_of, tick_of};

use crate::sequencer::Segment;

const CLICK_S: f32 = 0.020;
const ATTACK_S: f32 = 0.001;
const PEAK_DB: f32 = -12.0;
const BAR_HZ: f32 = 1500.0;
const BEAT_HZ: f32 = 1000.0;
/// The level the decay reaches at the end of a click (-60 dB).
const END_LEVEL: f32 = 0.001;
/// Beats shorter than a 1/64 note are taken as that, which bounds the work.
const MIN_BEAT_TICKS: u32 = (PPQ / 16) as u32;

/// The time signature as the click needs it: `Score` has none.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Meter {
    pub(crate) beat_ticks: u32,
    pub(crate) beats_per_bar: u8,
}

/// How a click sounds: the first of a bar, or any other beat.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Click {
    Bar,
    Beat,
}

#[derive(Debug)]
pub(crate) struct Metronome {
    /// `None` while off.
    meter: Option<Meter>,
    voice: Voice,
    /// The clicks of the coming block, by the frame they start at.
    starts: [Option<Click>; BLOCK],
    scheduled: bool,
    /// The voice's last samples, as many as the master's latency.
    delay: Box<[f32]>,
    head: usize,
    /// Frames until the voice and the delay line are silent again.
    tail: usize,
}

impl Metronome {
    /// Allocates the delay line.
    pub(crate) fn new(sample_rate: f32, latency_frames: usize) -> Self {
        Self {
            meter: None,
            voice: Voice::new(sample_rate),
            starts: [None; BLOCK],
            scheduled: false,
            delay: vec![0.0; latency_frames].into_boxed_slice(),
            head: 0,
            tail: 0,
        }
    }

    /// Turns the click on with `meter`, or off. A click that sounds rings out.
    pub(crate) fn set(&mut self, meter: Option<Meter>) {
        self.meter = meter;
    }

    /// Schedules the beats among the song frames of `segment`.
    pub(crate) fn schedule(&mut self, segment: &Segment, tempo: &[TempoSeg]) {
        let Some(meter) = self.meter else {
            return;
        };
        let beat = Tick::from(meter.beat_ticks.max(MIN_BEAT_TICKS));
        let bar = beat.saturating_mul(Tick::from(meter.beats_per_bar.max(1)));
        // The last beat at or before the segment's start, then onwards.
        let first = tick_of(segment.start, tempo).div_euclid(beat) * beat;
        let beats = std::iter::successors(Some(first), |tick| tick.checked_add(beat))
            .map(|tick| (tick, frame_of(tick, tempo)))
            .take_while(|&(_, frame)| frame < segment.end)
            .filter(|&(_, frame)| frame >= segment.start);
        for (tick, frame) in beats {
            let click = if tick.rem_euclid(bar) == 0 {
                Click::Bar
            } else {
                Click::Beat
            };
            self.click_at(segment.rel(frame), click);
        }
    }

    /// Schedules `click` at a frame of the coming block.
    fn click_at(&mut self, frame: u16, click: Click) {
        if let Some(start) = self.starts.get_mut(usize::from(frame)) {
            *start = Some(click);
            self.scheduled = true;
        }
    }

    /// Adds the block's share of the clicks to `buf`. Leaves it untouched,
    /// bit for bit, while there is nothing to hear.
    pub(crate) fn mix(&mut self, buf: &mut StereoBuf) {
        if !self.scheduled && self.tail == 0 {
            return;
        }
        self.scheduled = false;
        for i in 0..BLOCK {
            if let Some(click) = self.starts[i].take() {
                self.voice.start(click);
                self.tail = self.voice.len + self.delay.len();
            }
            let out = self.delayed();
            buf.l[i] = (buf.l[i] + out).clamp(-1.0, 1.0);
            buf.r[i] = (buf.r[i] + out).clamp(-1.0, 1.0);
        }
    }

    /// The next sample of the click, `latency` frames late.
    fn delayed(&mut self) -> f32 {
        let now = self.voice.next_sample();
        self.tail = self.tail.saturating_sub(1);
        let Some(slot) = self.delay.get_mut(self.head) else {
            return now;
        };
        let out = std::mem::replace(slot, now);
        self.head = (self.head + 1) % self.delay.len();
        out
    }
}

/// The sine of one click: a linear attack, then an exponential decay.
#[derive(Debug)]
struct Voice {
    sample_rate: f32,
    peak: f32,
    attack: usize,
    len: usize,
    decay: f32,
    /// Frames played; `len` when silent.
    at: usize,
    /// In cycles.
    phase: f32,
    step: f32,
    env: f32,
}

impl Voice {
    fn new(sample_rate: f32) -> Self {
        let len = (CLICK_S * sample_rate).round() as usize;
        let attack = ((ATTACK_S * sample_rate).round() as usize).max(1);
        let decay_frames = len.saturating_sub(attack).max(1);
        Self {
            sample_rate,
            peak: db_to_gain(PEAK_DB),
            attack,
            len,
            decay: END_LEVEL.powf(1.0 / decay_frames as f32),
            at: len,
            phase: 0.0,
            step: 0.0,
            env: 0.0,
        }
    }

    fn start(&mut self, click: Click) {
        let hz = match click {
            Click::Bar => BAR_HZ,
            Click::Beat => BEAT_HZ,
        };
        self.step = hz / self.sample_rate;
        self.at = 0;
        self.phase = 0.0;
        self.env = 0.0;
    }

    fn next_sample(&mut self) -> f32 {
        if self.at >= self.len {
            return 0.0;
        }
        self.env = if self.at <= self.attack {
            self.at as f32 / self.attack as f32
        } else {
            self.env * self.decay
        };
        let out = self.peak * self.env * (self.phase * TAU).sin();
        self.phase = (self.phase + self.step).fract();
        self.at += 1;
        out
    }
}
