//! Damped sinusoids, run in lanes so that the compiler vectorises them.

use std::f32::consts::TAU;

use super::{SR, Stereo};

/// One damped sinusoid. Its envelope is exp(-t/T) (1 - rise * exp(-t/rise_s)).
#[derive(Debug, Clone, Copy)]
pub(super) struct Mode {
    pub(super) hz: f32,
    pub(super) t60: f32,
    pub(super) rise_s: f32,
    pub(super) rise: f32,
    pub(super) gain: [f32; 2],
    pub(super) phase: f32,
    /// The frame it starts at.
    pub(super) start: usize,
}

/// How many modes run side by side. Part of the sound's bits.
const LANES: usize = 16;

/// The state of one group of modes: a rotating phasor and the rise envelope.
#[derive(Default)]
struct Lanes {
    x: [f32; LANES],
    y: [f32; LANES],
    cos: [f32; LANES],
    sin: [f32; LANES],
    rise: [f32; LANES],
    rise_step: [f32; LANES],
    left: [f32; LANES],
    right: [f32; LANES],
    /// Frames after the group's first start at which each lane starts.
    wait: [usize; LANES],
}

impl Lanes {
    /// The fixed part of each mode; the lanes stay silent until started.
    fn load(group: &[Mode], first: usize) -> Self {
        let mut lanes = Self::default();
        for (i, m) in group.iter().enumerate() {
            let radius = 10f32.powf(-3.0 / (m.t60 * SR));
            let (sin, cos) = (TAU * m.hz / SR).sin_cos();
            lanes.cos[i] = radius * cos;
            lanes.sin[i] = radius * sin;
            lanes.rise_step[i] = (-1.0 / (m.rise_s.max(1e-5) * SR)).exp();
            lanes.wait[i] = m.start - first;
            lanes.left[i] = m.gain[0];
            lanes.right[i] = m.gain[1];
        }
        lanes
    }

    /// Starts the modes due `n` frames after the group's first one.
    fn start(&mut self, group: &[Mode], n: usize) {
        for (i, m) in group.iter().enumerate() {
            if self.wait[i] == n {
                (self.y[i], self.x[i]) = m.phase.sin_cos();
                self.rise[i] = m.rise;
            }
        }
    }

    /// Adds one frame of every lane to `out` and moves them on.
    #[inline]
    fn step(&mut self, out: &mut [f32; 2]) {
        let mut l = [0f32; LANES];
        let mut r = [0f32; LANES];
        for i in 0..LANES {
            let v = self.y[i] * (1.0 - self.rise[i]);
            l[i] = v * self.left[i];
            r[i] = v * self.right[i];
            let x = self.x[i] * self.cos[i] - self.y[i] * self.sin[i];
            self.y[i] = self.x[i] * self.sin[i] + self.y[i] * self.cos[i];
            self.x[i] = x;
            self.rise[i] *= self.rise_step[i];
        }
        out[0] += l.iter().sum::<f32>();
        out[1] += r.iter().sum::<f32>();
    }
}

/// The frames a group needs until its longest mode has died.
fn life(group: &[Mode], first: usize) -> usize {
    let seconds = group.iter().fold(0.0f32, |life, m| {
        life.max(1.4 * m.t60 + (m.start - first) as f32 / SR)
    });
    (seconds * SR) as usize
}

/// The sum of the modes over `frames`. Sorts them by start.
pub(super) fn render(modes: &mut [Mode], frames: usize) -> Stereo {
    let mut out = vec![[0.0; 2]; frames];
    modes.sort_by_key(|m| m.start);
    for group in modes.chunks(LANES) {
        let first = group[0].start;
        let mut lanes = Lanes::load(group, first);
        let end = (first + life(group, first)).min(frames);
        let latest = group.iter().map(|m| m.start - first).max().unwrap_or(0);
        for (n, frame) in out[first..end].iter_mut().enumerate() {
            if n <= latest {
                lanes.start(group, n);
            }
            lanes.step(frame);
        }
    }
    out
}
