//! Tremolo insert (PLAN.md 5.3): a swept gain, the same on both channels or
//! as a balance from one side to the other. It holds no audio.

use dsp::StereoBuf;
use dsp::coeff::limit;
use dsp::lfo::{Lfo, LfoWave, SongPhase};
use project::model::EffectKind;

use super::glide::Glide;
use super::sweep::{Sweep, cycles};
use super::{Effect, ProcessCtx, param_descs};

const RATE: u16 = 0;
const SYNC: u16 = 1;
const DEPTH: u16 = 2;
const SHAPE: u16 = 3;
const MODE: u16 = 4;

/// A gain moves from 0 to 1 in this time at the fastest, so that the edges of
/// a square or ramp, and jumps of the sweep or a knob, do not click.
const EDGE_S: f32 = 0.002;

/// The LFO wave of each shape, where in its cycle it starts, so that the beat
/// is loud, and its sign. The ramp falls from loud to quiet.
const SHAPES: [(LfoWave, f64, f32); 4] = [
    (LfoWave::Sine, 0.25, 1.0),
    (LfoWave::Triangle, 0.25, 1.0),
    (LfoWave::Square, 0.0, 1.0),
    (LfoWave::Saw, 0.5, -1.0),
];

/// Tremolo, or a pan from side to side.
#[derive(Debug)]
pub struct Tremolo {
    sr: f32,
    sweep: Sweep,
    lfo: Lfo,
    depth: f32,
    shape: usize,
    pan: bool,
    targets: Glide<2>,
    /// The gain of each channel, after the slew.
    gains: [f32; 2],
    fresh: bool,
}

impl Tremolo {
    /// A tremolo at its default parameters.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let d = param_descs(EffectKind::Tremolo);
        let at = |id: u16| d[usize::from(id)].default;
        Self {
            sr: sample_rate,
            sweep: Sweep::new(sample_rate, at(RATE)),
            lfo: Lfo::new(1),
            depth: at(DEPTH),
            shape: at(SHAPE) as usize,
            pan: at(MODE) >= 0.5,
            targets: Glide::new(),
            gains: [1.0; 2],
            fresh: true,
        }
    }

    /// The gain the sweep asks of each channel at `phase`.
    fn gains_at(&mut self, phase: u64) -> [f32; 2] {
        let (wave, offset, sign) = SHAPES[self.shape.min(SHAPES.len() - 1)];
        self.lfo.set_wave(wave);
        let at = SongPhase {
            cycles: cycles(phase) + offset,
            seed: 0,
        };
        let u = sign * self.lfo.next_locked(at);
        if self.pan {
            let v = self.depth * u;
            [(1.0 - v).max(0.0).sqrt(), (1.0 + v).max(0.0).sqrt()]
        } else {
            [1.0 - self.depth * (1.0 - u) / 2.0; 2]
        }
    }

    /// Takes up the sweep where `ctx` has it, without a slew from before.
    fn start(&mut self, ctx: &ProcessCtx) {
        let phase = self.sweep.phase_now(&ctx.clock);
        self.gains = self.gains_at(phase);
        self.targets.snap(self.gains);
        self.fresh = false;
    }
}

impl Effect for Tremolo {
    fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr;
        self.sweep.set_sample_rate(sr);
        self.reset();
    }

    fn reset(&mut self) {
        self.sweep.reset();
        self.fresh = true;
    }

    fn set_param(&mut self, id: u16, v: f32) {
        let Some(d) = param_descs(EffectKind::Tremolo).get(usize::from(id)) else {
            return;
        };
        if v.is_nan() {
            return;
        }
        let v = d.clamp(v);
        match id {
            RATE => self.sweep.set_rate_hz(v),
            SYNC => self.sweep.set_sync(v as usize),
            DEPTH => self.depth = v,
            SHAPE => self.shape = v as usize,
            MODE => self.pan = v >= 0.5,
            _ => {}
        }
    }

    fn process(&mut self, buf: &mut StereoBuf, ctx: &ProcessCtx, n: usize) {
        let n = n.min(buf.l.len());
        if self.fresh {
            self.start(ctx);
        }
        let most = 1.0 / (EDGE_S * self.sr);
        for point in self.sweep.block(&ctx.clock, n) {
            let to = self.gains_at(point.phase);
            self.targets.aim(to, point.frames.len());
            for i in point.frames {
                for (gain, to) in self.gains.iter_mut().zip(self.targets.next_frame()) {
                    *gain += limit(to - *gain, -most, most);
                }
                buf.l[i] *= self.gains[0];
                buf.r[i] *= self.gains[1];
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_util::{SR, max_step, run, sine};
    use super::*;

    fn tremolo(params: &[(u16, f32)]) -> Tremolo {
        let mut fx = Tremolo::new(SR);
        for &(id, v) in params {
            fx.set_param(id, v);
        }
        fx
    }

    /// The gains over one second: a constant input of 1 through `params`.
    fn gains(params: &[(u16, f32)]) -> (Vec<f32>, Vec<f32>) {
        run(&mut tremolo(params), SR as usize, |_| (1.0, 1.0))
    }

    #[test]
    fn no_depth_leaves_the_input_bit_for_bit() {
        for mode in [0.0, 1.0] {
            let mut fx = tremolo(&[(DEPTH, 0.0), (MODE, mode), (SHAPE, 2.0)]);
            let signal = sine(1234.0);
            let (l, r) = run(&mut fx, 24_000, &signal);
            for i in 0..24_000 {
                let x = signal(i).0.to_bits();
                assert_eq!((l[i].to_bits(), r[i].to_bits()), (x, x), "frame {i}");
            }
        }
    }

    #[test]
    fn every_shape_starts_loud_and_reaches_the_depth() {
        for shape in 0..4u8 {
            let (l, r) = gains(&[(RATE, 2.0), (DEPTH, 0.75), (SHAPE, f32::from(shape))]);
            assert_eq!(l, r);
            assert!(l[0] > 0.99, "{shape}: starts at {}", l[0]);
            assert!(l.iter().all(|g| (0.2499..=1.0).contains(g)), "{shape}");
            let low = l.iter().fold(1.0f32, |m, &g| m.min(g));
            assert!(low < 0.27, "{shape}: {low}");
        }
        // The ramp falls through its cycle.
        let (l, _) = gains(&[(RATE, 1.0), (DEPTH, 1.0), (SHAPE, 3.0)]);
        assert!(l[12_000] > l[24_000] && l[24_000] > l[36_000]);
    }

    #[test]
    fn a_pan_keeps_the_power() {
        for shape in 0..4u8 {
            let params = [
                (RATE, 2.0),
                (DEPTH, 1.0),
                (MODE, 1.0),
                (SHAPE, shape.into()),
            ];
            let (l, r) = gains(&params);
            assert!(l.iter().zip(&r).any(|(l, r)| (l - r).abs() > 1.0));
            // Away from the 2 ms edges of the square and the ramp.
            let settled = l.iter().zip(&r).skip(200).take(11_000);
            for (l, r) in settled {
                assert!((l * l + r * r - 2.0).abs() < 2e-3, "{shape}: {l} {r}");
            }
        }
    }

    #[test]
    fn no_setting_steps_a_gain_faster_than_the_edge_time() {
        let most = 1.0 / (EDGE_S * SR) + 1e-6;
        let mut fx = tremolo(&[(RATE, 20.0), (DEPTH, 1.0), (SHAPE, 2.0)]);
        let mut all = run(&mut fx, 9600, |_| (1.0, 1.0)).0;
        for (id, v) in [(SHAPE, 3.0), (MODE, 1.0), (SYNC, 15.0), (DEPTH, 0.0)] {
            fx.set_param(id, v);
            all.extend(run(&mut fx, 9600, |_| (1.0, 1.0)).0);
        }
        assert!(max_step(&all) <= most, "{}", max_step(&all));
    }

    #[test]
    fn a_reset_tremolo_is_a_fresh_one() {
        let params = [(RATE, 3.0), (SHAPE, 2.0), (DEPTH, 1.0)];
        let mut used = tremolo(&params);
        run(&mut used, 7000, sine(500.0));
        used.reset();
        let mut fresh = tremolo(&params);
        assert_eq!(
            run(&mut used, 7000, sine(330.0)),
            run(&mut fresh, 7000, sine(330.0))
        );
    }
}
