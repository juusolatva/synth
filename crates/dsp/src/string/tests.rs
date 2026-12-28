//! What the tests of the string share: playing it and measuring what comes out.

use std::f64::consts::TAU;

use super::*;
use crate::denormal::FtzGuard;

mod behaviour;
mod events;
mod feedback;
mod ringing;
mod settings;
mod tuning;

const SR: Rate = Rate(48_000.0);
/// Frames between control ticks, as in the engine.
const TICK: usize = 16;

/// A MIDI note.
#[derive(Debug, Clone, Copy)]
struct Note(u8);

impl Note {
    fn hz(self) -> Hz {
        Hz(crate::pitch::midi_to_hz(f32::from(self.0)))
    }

    /// A string of the default sound, just picked at this note.
    fn plucked(self, rate: Rate) -> StringVoice {
        let mut string = StringVoice::new(1, rate.0);
        string.pluck(self.hz().0, self.0, 0.8);
        string
    }
}

/// A length of time, or a time from the start.
#[derive(Debug, Clone, Copy)]
struct Secs(f32);

impl Rate {
    fn frames(self, time: Secs) -> usize {
        (self.0 * time.0).round() as usize
    }
}

/// A string with one setting or more changed from the defaults.
fn string_with(rate: Rate, change: impl FnOnce(&mut StringSettings)) -> StringVoice {
    let mut settings = StringSettings::default();
    change(&mut settings);
    let mut string = StringVoice::new(1, rate.0);
    string.set(&settings);
    string
}

/// Playing a string with ticks on the grid.
trait Play {
    fn play(&mut self, hz: Hz, time: Secs) -> Vec<f32>;

    /// As [`Play::play`], with what each polarisation wrote beside the output.
    fn play_lines(&mut self, hz: Hz, time: Secs) -> (Vec<f32>, [Vec<f32>; 2]);
}

impl Play for StringVoice {
    fn play(&mut self, hz: Hz, time: Secs) -> Vec<f32> {
        self.play_lines(hz, time).0
    }

    fn play_lines(&mut self, hz: Hz, time: Secs) -> (Vec<f32>, [Vec<f32>; 2]) {
        let _ftz = FtzGuard::new();
        let count = self.rate().frames(time);
        let mut lines = [vec![0.0; count], vec![0.0; count]];
        let out = (0..count)
            .map(|i| {
                if i % TICK == 0 {
                    self.tick(hz.0, TICK);
                }
                let v = self.next_sample();
                let [a, b] = self.lines.read_linear(1.0);
                (lines[0][i], lines[1][i]) = (a, b);
                v
            })
            .collect();
        (out, lines)
    }
}

/// What the tests measure on a stretch of samples.
trait Signal {
    /// The part between two times.
    fn part(&self, rate: Rate, from: Secs, to: Secs) -> &[f32];

    /// The amplitude of the component at `hz`, through a Hann window.
    fn amplitude(&self, rate: Rate, hz: Hz) -> f64;

    /// How far the strongest component near `hz` is from it, in cents: a
    /// coarse search over +-20 cents, then golden section.
    fn cents_off(&self, rate: Rate, hz: Hz) -> f64;

    fn rms(&self) -> f64;

    fn peak(&self) -> f32;

    /// The largest jump from one sample to the next.
    fn max_step(&self) -> f32;
}

impl Signal for [f32] {
    fn part(&self, rate: Rate, from: Secs, to: Secs) -> &[f32] {
        &self[rate.frames(from)..rate.frames(to)]
    }

    fn amplitude(&self, rate: Rate, hz: Hz) -> f64 {
        let n = self.len() as f64;
        let step = |angle: f64| {
            let (sin, cos) = angle.sin_cos();
            move |(s, c): (f64, f64)| (s * cos + c * sin, c * cos - s * sin)
        };
        let wave = step(TAU * f64::from(hz.0) / f64::from(rate.0));
        let hann = step(TAU / n);
        let (mut at, mut window) = ((0.0, 1.0), (0.0, 1.0));
        let (mut re, mut im) = (0.0, 0.0);
        for &v in self {
            let v = f64::from(v) * (0.5 - 0.5 * window.1);
            re += v * at.1;
            im += v * at.0;
            (at, window) = (wave(at), hann(window));
        }
        4.0 * re.hypot(im) / n
    }

    fn cents_off(&self, rate: Rate, hz: Hz) -> f64 {
        let at = |cents: f64| self.amplitude(rate, Hz(hz.0 * (cents as f32 / 1200.0).exp2()));
        let best = (-4..=4)
            .map(|i| f64::from(i) * 5.0)
            .map(|c| (c, at(c)))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(0.0, |found| found.0);
        let (mut lo, mut hi) = (best - 5.0, best + 5.0);
        while hi - lo > 0.05 {
            let third = 0.382 * (hi - lo);
            if at(lo + third) > at(hi - third) {
                hi -= third;
            } else {
                lo += third;
            }
        }
        0.5 * (lo + hi)
    }

    fn rms(&self) -> f64 {
        let squares: f64 = self.iter().map(|&v| f64::from(v).powi(2)).sum();
        (squares / self.len() as f64).sqrt()
    }

    fn peak(&self) -> f32 {
        self.iter().fold(0.0, |m, v| m.max(v.abs()))
    }

    fn max_step(&self) -> f32 {
        self.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
    }
}

/// A ratio of levels in dB.
trait Decibels {
    fn db(self) -> f64;
}

impl Decibels for f64 {
    fn db(self) -> f64 {
        20.0 * self.log10()
    }
}
