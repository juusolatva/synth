//! Phaser insert (PLAN.md 5.3): a chain of first-order all-passes per channel
//! whose corner is swept, with feedback around the chain.
//!
//! Each stage is the normalized (lattice) all-pass, `(a + z^-1) / (1 + a z^-1)`:
//! its state update is a rotation, so it stays lossless while the coefficient
//! moves. With `|feedback| < 1` the loop is then bounded for any sweep.

use dsp::StereoBuf;
use dsp::coeff::{flush, limit, sanitize};
use dsp::smoothed::Smoothed;
use project::model::EffectKind;

use super::glide::Glide;
use super::sweep::{Sweep, cycles};
use super::{Effect, ProcessCtx, param_descs, retarget};

const RATE: u16 = 0;
const SYNC: u16 = 1;
const DEPTH: u16 = 2;
const CENTER: u16 = 3;
const FEEDBACK: u16 = 4;
const STAGES: u16 = 5;
const STEREO: u16 = 6;
const MIX: u16 = 7;

const MAX_STAGES: usize = 8;
/// The stage counts to choose from, shortest first.
const STAGE_COUNTS: [usize; 3] = [4, 6, 8];
/// The range of the swept corner: the floor in Hz and the ceiling as a
/// fraction of the sample rate.
const MIN_HZ: f32 = 50.0;
const MAX_HZ_OF_SR: f32 = 0.45;
/// The corner moves at most this many octaves in [`SLEW_S`] seconds, so only a
/// jump of the sweep or of a knob is limited.
const SLEW_OCT: f32 = 8.0;
const SLEW_S: f32 = 0.005;
const SMOOTH_S: f32 = 0.005;
/// Repeats are counted until they fall below -100 dB.
const TAIL_LEVEL: f32 = 1e-5;
/// Passes of the chain the tail allows beyond the repeats of the feedback.
const TAIL_EXTRA_PASSES: f32 = 3.0;
const MAX_TAIL_S: f32 = 20.0;

/// The states of one channel's chain and what it feeds back.
#[derive(Debug, Clone, Copy, Default)]
struct Chain {
    states: [f32; MAX_STAGES],
    last: f32,
}

impl Chain {
    /// One sample through all eight stages, tapped after each of
    /// [`STAGE_COUNTS`] and mixed by `weights`.
    #[inline]
    fn step(&mut self, x: f32, a: f32, weights: &[f32; 3]) -> f32 {
        let c = (1.0 - a * a).max(0.0).sqrt();
        let mut y = x;
        let mut mixed = 0.0;
        let mut done = 0;
        for (&count, &weight) in STAGE_COUNTS.iter().zip(weights) {
            for state in &mut self.states[done..count] {
                let out = a * y + c * *state;
                *state = flush(c * y - a * *state);
                y = out;
            }
            done = count;
            mixed += weight * y;
        }
        self.last = flush(mixed);
        mixed
    }
}

/// The settings that the sweep's slew smooths.
#[derive(Debug, Clone, Copy)]
struct Shape {
    depth_oct: f32,
    center_hz: f32,
    stereo: f32,
}

/// Stereo phaser.
#[derive(Debug)]
pub struct Phaser {
    sr: f32,
    chains: [Chain; 2],
    sweep: Sweep,
    shape: Shape,
    /// Index into [`STAGE_COUNTS`].
    stages: usize,
    weights: [Smoothed; 3],
    feedback: Smoothed,
    mix: Smoothed,
    /// The corner of each channel as `log2` of Hz, after the slew.
    octaves: [f32; 2],
    coefficients: Glide<2>,
    fresh: bool,
}

/// The all-pass coefficient for a corner of `2^octave` Hz.
fn coefficient(octave: f32, sr: f32) -> f32 {
    let t = (std::f32::consts::PI * octave.exp2() / sr).tan();
    (t - 1.0) / (t + 1.0)
}

impl Phaser {
    /// A phaser at its default parameters.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let d = param_descs(EffectKind::Phaser);
        let at = |id: u16| d[usize::from(id)].default;
        let smoothed = |v| Smoothed::new(v, SMOOTH_S, sample_rate);
        let mut fx = Self {
            sr: sample_rate,
            chains: [Chain::default(); 2],
            sweep: Sweep::new(sample_rate, at(RATE)),
            shape: Shape {
                depth_oct: at(DEPTH),
                center_hz: at(CENTER),
                stereo: at(STEREO),
            },
            stages: at(STAGES) as usize,
            weights: [smoothed(0.0); 3],
            feedback: smoothed(at(FEEDBACK)),
            mix: smoothed(at(MIX)),
            octaves: [0.0; 2],
            coefficients: Glide::new(),
            fresh: true,
        };
        fx.set_stages(fx.stages);
        fx
    }

    fn set_stages(&mut self, stages: usize) {
        self.stages = stages.min(STAGE_COUNTS.len() - 1);
        for (i, weight) in self.weights.iter_mut().enumerate() {
            let to = if i == self.stages { 1.0 } else { 0.0 };
            retarget(weight, to, self.fresh);
        }
    }

    /// Where the sweep wants each channel's corner at `phase`, in `log2` Hz.
    fn targets(&self, phase: u64) -> [f32; 2] {
        let Shape {
            depth_oct,
            center_hz,
            stereo,
        } = self.shape;
        let (low, high) = (MIN_HZ.log2(), (MAX_HZ_OF_SR * self.sr).log2());
        [0.0, f64::from(stereo) * 0.5].map(|shift| {
            let wave = (std::f64::consts::TAU * (cycles(phase) + shift)).sin() as f32;
            limit(center_hz.log2() + depth_oct * wave, low, high)
        })
    }

    /// Takes up the sweep where `ctx` has it, without a slew from before.
    fn start(&mut self, ctx: &ProcessCtx) {
        self.octaves = self.targets(self.sweep.phase_now(&ctx.clock));
        let sr = self.sr;
        self.coefficients
            .snap(self.octaves.map(|o| coefficient(o, sr)));
        self.fresh = false;
    }

    /// Moves the corners towards `phase` over `frames` frames.
    fn aim(&mut self, phase: u64, frames: usize) {
        let most = SLEW_OCT * frames as f32 / (SLEW_S * self.sr);
        let targets = self.targets(phase);
        for (octave, to) in self.octaves.iter_mut().zip(targets) {
            *octave += limit(to - *octave, -most, most);
        }
        let sr = self.sr;
        self.coefficients
            .aim(self.octaves.map(|o| coefficient(o, sr)), frames);
    }

    #[inline]
    fn frame(&mut self, l: &mut f32, r: &mut f32) {
        let a = self.coefficients.next_frame();
        let feedback = self.feedback.next_value();
        let mix = self.mix.next_value();
        let mut weights = [0.0; 3];
        for (weight, smoothed) in weights.iter_mut().zip(&mut self.weights) {
            *weight = smoothed.next_value();
        }
        for ((chain, x), a) in self.chains.iter_mut().zip([l, r]).zip(a) {
            let input = sanitize(*x) + feedback * chain.last;
            let wet = chain.step(input, a, &weights);
            *x = *x * (1.0 - mix) + wet * mix;
        }
    }

    fn all_smoothed(&mut self) -> impl Iterator<Item = &mut Smoothed> {
        self.weights
            .iter_mut()
            .chain([&mut self.feedback, &mut self.mix])
    }
}

impl Effect for Phaser {
    fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr;
        self.sweep.set_sample_rate(sr);
        for smoothed in self.all_smoothed() {
            smoothed.set_time(SMOOTH_S, sr);
        }
        self.reset();
    }

    fn reset(&mut self) {
        self.chains = [Chain::default(); 2];
        self.sweep.reset();
        for smoothed in self.all_smoothed() {
            smoothed.snap(smoothed.target());
        }
        self.fresh = true;
    }

    fn set_param(&mut self, id: u16, v: f32) {
        let Some(d) = param_descs(EffectKind::Phaser).get(usize::from(id)) else {
            return;
        };
        if v.is_nan() {
            return;
        }
        let (v, snap) = (d.clamp(v), self.fresh);
        match id {
            RATE => self.sweep.set_rate_hz(v),
            SYNC => self.sweep.set_sync(v as usize),
            DEPTH => self.shape.depth_oct = v,
            CENTER => self.shape.center_hz = v,
            FEEDBACK => retarget(&mut self.feedback, v, snap),
            STAGES => self.set_stages(v as usize),
            STEREO => self.shape.stereo = v,
            MIX => retarget(&mut self.mix, v, snap),
            _ => {}
        }
    }

    fn process(&mut self, buf: &mut StereoBuf, ctx: &ProcessCtx, n: usize) {
        let n = n.min(buf.l.len());
        if self.fresh {
            self.start(ctx);
        }
        for point in self.sweep.block(&ctx.clock, n) {
            self.aim(point.phase, point.frames.len());
            for i in point.frames {
                self.frame(&mut buf.l[i], &mut buf.r[i]);
            }
        }
    }

    /// An estimate from the lowest corner of the sweep, where the chain rings
    /// longest: one pass delays low frequencies by `N * sr / (pi * f)` frames.
    fn tail_samples(&self) -> usize {
        let lowest = (self.shape.center_hz * (-self.shape.depth_oct).exp2()).max(MIN_HZ);
        let pass = STAGE_COUNTS[self.stages] as f32 * self.sr / (std::f32::consts::PI * lowest);
        let feedback = self.feedback.target().abs();
        let repeats = if feedback > 0.0 {
            (TAIL_LEVEL.ln() / feedback.ln()).ceil()
        } else {
            0.0
        };
        (pass * (repeats + TAIL_EXTRA_PASSES))
            .min(MAX_TAIL_S * self.sr)
            .ceil() as usize
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_util::{SR, max_step, run, sine};
    use super::*;

    fn phaser(params: &[(u16, f32)]) -> Phaser {
        let mut fx = Phaser::new(SR);
        for &(id, v) in params {
            fx.set_param(id, v);
        }
        fx
    }

    fn noise(i: usize) -> (f32, f32) {
        let x = (i as u32).wrapping_mul(2_654_435_761).rotate_left(13);
        let y = x.wrapping_mul(1_103_515_245);
        let unit = |v: u32| (v >> 8) as f32 / (1 << 23) as f32 - 1.0;
        (unit(x), unit(y))
    }

    /// The gain at `hz` of the impulse response `h`.
    fn gain_at(h: &[f32], hz: f64) -> f64 {
        let step = std::f64::consts::TAU * hz / f64::from(SR);
        let (re, im) = h.iter().enumerate().fold((0.0, 0.0), |(re, im), (i, &x)| {
            let (sin, cos) = (step * i as f64).sin_cos();
            (re + f64::from(x) * cos, im - f64::from(x) * sin)
        });
        f64::hypot(re, im)
    }

    /// The gain on a logarithmic grid of frequencies, still and without
    /// feedback.
    fn response(stages: f32, mix: f32) -> Vec<f64> {
        let mut fx = phaser(&[(DEPTH, 0.0), (FEEDBACK, 0.0), (STAGES, stages), (MIX, mix)]);
        let (h, _) = run(&mut fx, 8192, |i| {
            let x = f32::from(u8::from(i == 0));
            (x, x)
        });
        (0..600)
            .map(|k| gain_at(&h, 30.0 * 700f64.powf(f64::from(k) / 599.0)))
            .collect()
    }

    #[test]
    fn the_chain_alone_has_unit_magnitude() {
        for stages in [0.0, 1.0, 2.0] {
            for gain in response(stages, 1.0) {
                assert!((gain - 1.0).abs() < 1e-3, "{stages}: {gain}");
            }
        }
    }

    #[test]
    fn half_and_half_has_two_three_and_four_notches() {
        for (stages, want) in [(0.0, 2), (1.0, 3), (2.0, 4)] {
            let gains = response(stages, 0.5);
            let notches = gains
                .windows(3)
                .filter(|w| w[1] < 0.2 && w[1] <= w[0] && w[1] < w[2])
                .count();
            assert_eq!(notches, want, "{stages}");
        }
    }

    #[test]
    fn the_fastest_sweep_at_full_feedback_stays_bounded() {
        for (feedback, sync) in [(0.9, 0.0), (-0.9, 0.0), (0.9, 15.0)] {
            let mut fx = phaser(&[
                (RATE, 10.0),
                (SYNC, sync),
                (DEPTH, 4.0),
                (CENTER, 5000.0),
                (FEEDBACK, feedback),
                (STAGES, 2.0),
                (STEREO, 1.0),
                (MIX, 1.0),
            ]);
            let (l, r) = run(&mut fx, 96_000, noise);
            let peak = l.iter().chain(&r).fold(0.0f32, |m, x| m.max(x.abs()));
            // At most 1 / (1 - |feedback|) in energy.
            assert!(peak.is_finite() && peak < 20.0, "{feedback} {sync}: {peak}");
        }
    }

    #[test]
    fn silence_leaves_no_subnormal_state() {
        let mut fx = phaser(&[(FEEDBACK, 0.9), (STAGES, 2.0)]);
        run(&mut fx, 4800, noise);
        run(&mut fx, 960_000, |_| (0.0, 0.0));
        for chain in &fx.chains {
            let states = chain.states.iter().chain([&chain.last]);
            assert!(states.clone().all(|s| *s == 0.0 || s.is_normal()));
        }
    }

    #[test]
    fn the_tail_covers_the_measured_decay() {
        for (feedback, stages, center, depth) in [
            (0.0, 0.0, 800.0, 0.0),
            (0.9, 2.0, 100.0, 0.0),
            (-0.9, 2.0, 100.0, 0.0),
            (0.9, 2.0, 100.0, 1.0),
            (0.6, 1.0, 2000.0, 4.0),
        ] {
            let params = [
                (FEEDBACK, feedback),
                (STAGES, stages),
                (CENTER, center),
                (DEPTH, depth),
                (MIX, 1.0),
            ];
            let mut fx = phaser(&params);
            let tail = fx.tail_samples();
            let burst = 4800;
            let (l, r) = run(&mut fx, burst + tail + 9600, |i| {
                if i < burst { noise(i) } else { (0.0, 0.0) }
            });
            let after = l[burst + tail..].iter().chain(&r[burst + tail..]);
            let peak = after.fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(peak < 1e-3, "{params:?}: {peak} after {tail}");
        }
    }

    /// The largest step of a 220 Hz sine through a phaser at `params` while
    /// `id` is switched between `a` and `b`, at instants all over the sine's
    /// cycle.
    fn step_of_switching(params: &[(u16, f32)], id: u16, [a, b]: [f32; 2]) -> f32 {
        let mut fx = phaser(params);
        fx.set_param(id, a);
        let signal = sine(220.0);
        let mut all = run(&mut fx, 9600, &signal).0;
        for (turn, value) in [b, a, b, a, b, a].into_iter().enumerate() {
            fx.set_param(id, value);
            let from = all.len();
            all.extend(run(&mut fx, 4800 + turn * 37, |i| signal(from + i)).0);
        }
        max_step(&all[4800..])
    }

    #[test]
    fn a_change_of_the_stage_count_does_not_click() {
        let params = [(DEPTH, 0.0), (FEEDBACK, 0.0), (MIX, 1.0)];
        let step = step_of_switching(&params, STAGES, [0.0, 2.0]);
        // 0.88 if the taps were switched; the sine itself steps by 0.0144.
        assert!(step < 0.03, "{step}");
    }

    #[test]
    fn a_jump_of_the_feedback_does_not_click() {
        let params = [(DEPTH, 0.0), (CENTER, 200.0), (MIX, 1.0)];
        let step = step_of_switching(&params, FEEDBACK, [0.9, -0.9]);
        // 2.1 if the feedback were switched.
        assert!(step < 0.1, "{step}");
    }

    #[test]
    fn a_jump_of_the_corner_does_not_click() {
        let params = [(DEPTH, 0.0), (FEEDBACK, 0.0), (STAGES, 2.0), (MIX, 1.0)];
        let step = step_of_switching(&params, CENTER, [100.0, 5000.0]);
        // 1.4 if the corner jumped; a sweep of 5.6 octaves in 4 ms is heard
        // as a fast bend, not as a step.
        assert!(step < 0.25, "{step}");
    }

    #[test]
    fn a_reset_phaser_is_a_fresh_one() {
        let params = [(RATE, 2.0), (STAGES, 1.0), (FEEDBACK, -0.7)];
        let mut used = phaser(&params);
        run(&mut used, 7000, noise);
        used.reset();
        let mut fresh = phaser(&params);
        assert_eq!(
            run(&mut used, 7000, sine(330.0)),
            run(&mut fresh, 7000, sine(330.0))
        );
    }
}
