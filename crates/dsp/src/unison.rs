//! Unison: several detuned copies of one oscillator, spread over the stereo
//! field (PLAN.md 3.3).
//!
//! The bank plays in the place of an [`Osc`] and takes its frequency, waveform
//! and pulse width from it. Phases are `u32` and the PolyBLEP is branchless
//! `f32`, in groups of four copies that the compiler can vectorize.

use crate::osc::{MAX_FREQ_RATIO, Osc, Waveform, table_sine};

/// Most copies of one oscillator.
pub const MAX_COPIES: usize = 8;
/// Copies worked out together.
const LANES: usize = 4;
/// One cycle of a `u32` phase.
const CYCLE: f64 = 4_294_967_296.0;

/// How far the copies sit from the note: the curve's value at a third, two
/// thirds and the whole of the way out, as fractions of the detune. These are
/// the JP-8000's offsets as published by Szabo, made symmetric. Equal spacing
/// is `[0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0]`.
const SPACING: [f64; 4] = [0.0, 0.1813, 0.575, 1.0];

/// Where the copies start, by their number: the phase of the lower copy of
/// each mirrored pair in cycles, the outermost pair first. The upper copy
/// starts at minus that and a centre copy at 0, so the sum starts at 0 as one
/// oscillator does. Chosen by ear with seven copies, about 3 dB below the level
/// a note settles at, and the other counts were searched to start alike.
const START_PHASES: [[f64; MAX_COPIES / 2]; MAX_COPIES + 1] = [
    [0.0; 4],
    [0.0; 4],
    [0.8619, 0.0, 0.0, 0.0],
    [0.596, 0.0, 0.0, 0.0],
    [0.5974, 0.7795, 0.0, 0.0],
    [0.5751, 0.6969, 0.0, 0.0],
    [0.7134, 0.402, 0.8073, 0.0],
    [0.0929, 0.4824, 0.189, 0.0],
    [0.3627, 0.8646, 0.4324, 0.7096],
];

/// The most a copy's gain moves in one [`Unison::follow`] after a change of the
/// spread, for a copy that would be at 1 alone. A voice follows every 16
/// frames, so the furthest move takes about 15 ms at 48 kHz: a jump clicks.
const GAIN_STEP: f32 = 1.0 / 32.0;

/// How one oscillator is stacked.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stack {
    /// Copies, 1..=8; less than 2 is the oscillator alone.
    pub voices: u8,
    /// How far the outermost copies sit from the note.
    pub detune_cents: f32,
    /// 0..=1: how far the copies are panned apart.
    pub spread: f32,
}

impl Stack {
    fn copies(self) -> usize {
        usize::from(self.voices).clamp(1, MAX_COPIES)
    }
}

/// Where copy `k` of `n` stands, -1..1 in pitch order.
fn position(k: usize, n: usize) -> f64 {
    if n < 2 {
        0.0
    } else {
        2.0 * k as f64 / (n - 1) as f64 - 1.0
    }
}

/// The detune of a copy at `u`, as a fraction of the outermost's.
fn spacing(u: f64) -> f64 {
    let x = u.abs() * (SPACING.len() - 1) as f64;
    let i = (x as usize).min(SPACING.len() - 2);
    (SPACING[i] + (SPACING[i + 1] - SPACING[i]) * (x - i as f64)).copysign(u)
}

/// The mirrored pair that copy `k` of `n` belongs to, counted from outside,
/// and 1 for its lower copy or -1 for its upper one. None for a centre copy.
fn pair(k: usize, n: usize) -> Option<(usize, f64)> {
    let mirror = n - 1 - k;
    match k.cmp(&mirror) {
        std::cmp::Ordering::Less => Some((k, 1.0)),
        std::cmp::Ordering::Greater => Some((mirror, -1.0)),
        std::cmp::Ordering::Equal => None,
    }
}

/// The phase of copy `k` of `n` ahead of the oscillator's.
fn start_phase(k: usize, n: usize) -> u32 {
    let cycles = pair(k, n).map_or(0.0, |(j, side)| side * START_PHASES[n][j]);
    (cycles.rem_euclid(1.0) * CYCLE) as u32
}

/// Left and right gain of copy `k` of `n`. Sides alternate from the outside
/// in, so the pitch does not lean to one of them, and a pair is mirrored, so
/// both sides have the same power.
fn gains(k: usize, n: usize, spread: f32) -> [f32; 2] {
    let gain = 1.0 / (n as f64).sqrt();
    let pan = pair(k, n).map_or(0.0, |(j, side)| {
        let turn = if j % 2 == 0 { side } else { -side };
        turn * f64::from(spread) * position(k, n).abs()
    });
    [(1.0 - pan), (1.0 + pan)].map(|power| (gain * power.max(0.0).sqrt()) as f32)
}

/// A phase as `0..1`.
#[inline]
fn unit(phase: u32) -> f32 {
    (phase >> 8) as i32 as f32 * (1.0 / 16_777_216.0)
}

/// The PolyBLEP residual of [`Osc`] without branches: `t` is the phase in
/// `0..1` and `idt` one over the phase increment.
#[inline]
fn blep(t: f32, idt: f32) -> f32 {
    let after = (1.0 - t * idt).max(0.0);
    let before = (1.0 - (1.0 - t) * idt).max(0.0);
    before * before - after * after
}

/// The copies of one oscillator. With fewer than two it is idle and the
/// oscillator plays by itself.
#[derive(Debug, Clone)]
pub struct Unison {
    stack: Stack,
    /// Copies that play.
    copies: usize,
    phase: [u32; MAX_COPIES],
    step: [u32; MAX_COPIES],
    /// One over each copy's phase increment.
    idt: [f32; MAX_COPIES],
    /// Each copy's frequency over the oscillator's.
    ratio: [f64; MAX_COPIES],
    /// Left and right gain of each copy, and what they are on their way to.
    left: [f32; MAX_COPIES],
    right: [f32; MAX_COPIES],
    wanted: [[f32; 2]; MAX_COPIES],
    moving: bool,
}

impl Default for Unison {
    fn default() -> Self {
        Self {
            stack: Stack::default(),
            copies: 1,
            phase: [0; MAX_COPIES],
            step: [0; MAX_COPIES],
            idt: [0.0; MAX_COPIES],
            ratio: [1.0; MAX_COPIES],
            left: [0.0; MAX_COPIES],
            right: [0.0; MAX_COPIES],
            wanted: [[0.0; 2]; MAX_COPIES],
            moving: false,
        }
    }
}

impl Unison {
    /// Back to the oscillator alone, for a note from silence: the next
    /// [`Self::follow`] starts the copies at their own phases.
    pub fn reset(&mut self) {
        self.stack = Stack::default();
        self.copies = 1;
    }

    /// Copies that play in the oscillator's place (1: it plays by itself).
    #[inline]
    #[must_use]
    pub fn copies(&self) -> usize {
        self.copies
    }

    /// Whether there are copies and they are panned apart.
    #[inline]
    #[must_use]
    pub fn is_spread(&self) -> bool {
        self.copies > 1 && self.stack.spread > 0.0
    }

    /// Takes over `stack` and the frequency of `osc`. A change of the number
    /// of copies takes effect at once and carries the oscillator's phase over:
    /// the copies never all land on one phase, which would be far louder. A
    /// change of the spread moves the copies there over the next calls.
    pub fn follow(&mut self, stack: Stack, osc: &mut Osc) {
        if stack != self.stack {
            self.restack(stack, osc);
        }
        if self.moving {
            self.pan();
        }
        if self.copies > 1 {
            self.tune(osc);
        }
    }

    fn restack(&mut self, stack: Stack, osc: &mut Osc) {
        let (from, to) = (self.copies, stack.copies());
        if from != to {
            let base = if from == 1 {
                (osc.phase * CYCLE) as u32
            } else {
                self.phase[0].wrapping_sub(start_phase(0, from))
            };
            if to == 1 {
                osc.phase = f64::from(base) / CYCLE;
            }
            self.phase = std::array::from_fn(|k| {
                if k < to {
                    base.wrapping_add(start_phase(k, to))
                } else {
                    0
                }
            });
            self.copies = to;
        }
        self.stack = stack;
        self.place(stack);
        if from == to {
            self.moving = true;
        } else {
            self.left = self.wanted.map(|[left, _]| left);
            self.right = self.wanted.map(|[_, right]| right);
            self.moving = false;
        }
    }

    /// Moves the copies' gains one step towards the wanted ones.
    #[inline(never)]
    fn pan(&mut self) {
        let step = GAIN_STEP / (self.copies as f32).sqrt();
        self.moving = false;
        for (k, wanted) in self.wanted.iter().enumerate() {
            for (gain, to) in [&mut self.left[k], &mut self.right[k]]
                .into_iter()
                .zip(wanted)
            {
                let away = to - *gain;
                if away.abs() > step {
                    *gain += step.copysign(away);
                    self.moving = true;
                } else {
                    *gain = *to;
                }
            }
        }
    }

    /// Each copy's pitch and the gains it is to have. The lanes past the last
    /// copy are silent.
    fn place(&mut self, stack: Stack) {
        let n = self.copies;
        let octaves = f64::from(stack.detune_cents) / 1200.0;
        for k in 0..MAX_COPIES {
            self.wanted[k] = if k < n {
                gains(k, n, stack.spread)
            } else {
                [0.0; 2]
            };
            self.ratio[k] = if k < n {
                (spacing(position(k, n)) * octaves).exp2()
            } else {
                0.0
            };
        }
    }

    fn tune(&mut self, osc: &Osc) {
        for k in 0..MAX_COPIES {
            let inc = (osc.inc * self.ratio[k]).min(MAX_FREQ_RATIO);
            self.step[k] = (inc * CYCLE).round() as u32;
            self.idt[k] = 1.0 / (inc as f32).max(1e-9);
        }
    }

    /// The left and right sample of all copies, of the waveform and width of
    /// `osc`. `bend` multiplies their frequencies for this sample only, as
    /// [`Osc::next_bent`] does.
    #[inline]
    pub fn next_sample(&mut self, osc: &Osc, bend: Option<f32>) -> [f32; 2] {
        let Some(bend) = bend else {
            return self.shaped(osc, |bank, k| (bank.step[k], bank.idt[k]));
        };
        let bend = bend.max(0.0);
        let ceiling = (MAX_FREQ_RATIO * CYCLE) as f32;
        let narrower = 1.0 / bend.max(1e-6);
        let narrowest = (1.0 / MAX_FREQ_RATIO) as f32;
        self.shaped(osc, move |bank, k| {
            let step = (bank.step[k] as f32 * bend).min(ceiling) as u32;
            (step, (bank.idt[k] * narrower).max(narrowest))
        })
    }

    /// One sample of the waveform of `osc`, each copy moved by `motion`.
    #[inline(always)]
    fn shaped(&mut self, osc: &Osc, motion: impl Fn(&Self, usize) -> (u32, f32)) -> [f32; 2] {
        match osc.wave {
            Waveform::Sine => self.run(motion, |phase, _| table_sine(f64::from(phase) / CYCLE)),
            Waveform::Triangle => self.run(motion, |phase, _| {
                let t = unit(phase.wrapping_add(0xC000_0000));
                4.0 * (t - 0.5).abs() - 1.0
            }),
            Waveform::Saw => self.run(motion, |phase, idt| {
                let t = unit(phase.wrapping_add(0x8000_0000));
                2.0 * t - 1.0 - blep(t, idt)
            }),
            Waveform::Square => {
                let width = osc.pulse_width as f32;
                let edge = (osc.pulse_width * CYCLE) as u32;
                self.run(motion, move |phase, idt| {
                    let t = unit(phase);
                    let naive = if t < width { 1.0 } else { -1.0 };
                    let fall = blep(unit(phase.wrapping_sub(edge)), idt);
                    naive + blep(t, idt) - fall - (2.0 * width - 1.0)
                })
            }
        }
    }

    /// Sums `wave(phase, idt)` over the copies and moves them on.
    #[inline(always)]
    fn run(
        &mut self,
        motion: impl Fn(&Self, usize) -> (u32, f32),
        wave: impl Fn(u32, f32) -> f32,
    ) -> [f32; 2] {
        let mut sum = [0.0; 2];
        for group in 0..self.copies.div_ceil(LANES).min(MAX_COPIES / LANES) {
            let first = group * LANES;
            let mut out = [0.0; LANES];
            for (j, sample) in out.iter_mut().enumerate() {
                let (step, idt) = motion(self, first + j);
                *sample = wave(self.phase[first + j], idt);
                self.phase[first + j] = self.phase[first + j].wrapping_add(step);
            }
            for (j, sample) in out.iter().enumerate() {
                sum[0] += sample * self.left[first + j];
                sum[1] += sample * self.right[first + j];
            }
        }
        sum
    }
}

#[cfg(test)]
mod tests;
