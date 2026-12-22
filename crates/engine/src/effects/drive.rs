//! Drive insert (PLAN.md 5.3): a tanh or hard-clip waveshaper with a tone
//! low-pass, output trim and dry/wet mix. The drive amount, trim and mix are
//! smoothed and a mode change crossfades over 5 ms, so no edit steps.

use dsp::StereoBuf;
use dsp::coeff::sanitize;
use dsp::db::db_to_gain;
use dsp::onepole::OnePoleLp;
use dsp::shaper::{Shape, shape};
use dsp::smoothed::Smoothed;
use project::model::EffectKind;

use super::{Effect, ProcessCtx, param_descs, retarget};

const MODE: u16 = 0;
const DRIVE: u16 = 1;
const TONE: u16 = 2;
const OUTPUT: u16 = 3;
const MIX: u16 = 4;

/// At or above this the tone low-pass is skipped.
const TONE_OFF_HZ: f32 = 19_900.0;
const SMOOTH_S: f32 = 0.005;
const FADE_S: f32 = 0.005;

/// Crossfade weight of the hard-clip shaper: 0 is tanh, 1 is hard clip,
/// moving linearly so a reversal mid-fade stays continuous.
#[derive(Debug, Clone, Copy)]
struct ModeFade {
    weight: f32,
    target: f32,
    step: f32,
}

impl ModeFade {
    fn new(sr: f32) -> Self {
        Self {
            weight: 0.0,
            target: 0.0,
            step: 1.0 / (FADE_S * sr).max(1.0),
        }
    }

    fn advance(&mut self) -> f32 {
        let d = self.target - self.weight;
        self.weight += d.clamp(-self.step, self.step);
        self.weight
    }

    fn snap(&mut self) {
        self.weight = self.target;
    }
}

/// Waveshaping drive.
#[derive(Debug)]
pub struct Drive {
    sr: f32,
    fade: ModeFade,
    drive_db: Smoothed,
    output_db: Smoothed,
    mix: Smoothed,
    tone_hz: f32,
    tone: [OnePoleLp; 2],
    fresh: bool,
}

impl Drive {
    /// A drive at its default parameters.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let d = param_descs(EffectKind::Drive);
        let mut fx = Self {
            sr: sample_rate,
            fade: ModeFade::new(sample_rate),
            drive_db: Smoothed::new(d[1].default, SMOOTH_S, sample_rate),
            output_db: Smoothed::new(d[3].default, SMOOTH_S, sample_rate),
            mix: Smoothed::new(d[4].default, SMOOTH_S, sample_rate),
            tone_hz: d[2].default,
            tone: [OnePoleLp::default(); 2],
            fresh: true,
        };
        fx.apply_tone();
        fx
    }

    fn apply_tone(&mut self) {
        for t in &mut self.tone {
            t.set_cutoff(self.tone_hz, self.sr);
        }
    }

    /// The shaped sample, blending the two shapers while a mode fade runs.
    #[inline]
    fn shaped(x: f32, drive_db: f32, weight: f32) -> f32 {
        if weight <= 0.0 {
            shape(x, drive_db, Shape::Tanh)
        } else if weight >= 1.0 {
            shape(x, drive_db, Shape::HardClip)
        } else {
            shape(x, drive_db, Shape::Tanh) * (1.0 - weight)
                + shape(x, drive_db, Shape::HardClip) * weight
        }
    }

    /// The tone filter for channel `ch`; skipped bit-exactly when open, but
    /// its state keeps following the signal.
    #[inline]
    fn tone(&mut self, ch: usize, y: f32) -> f32 {
        if self.tone_hz >= TONE_OFF_HZ {
            self.tone[ch].track(y);
            y
        } else {
            self.tone[ch].process(y)
        }
    }
}

impl Effect for Drive {
    fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr;
        self.fade.step = 1.0 / (FADE_S * sr).max(1.0);
        for s in [&mut self.drive_db, &mut self.output_db, &mut self.mix] {
            s.set_time(SMOOTH_S, sr);
        }
        self.apply_tone();
        self.reset();
    }

    fn reset(&mut self) {
        for s in [&mut self.drive_db, &mut self.output_db, &mut self.mix] {
            s.snap(s.target());
        }
        self.fade.snap();
        for t in &mut self.tone {
            t.reset();
        }
        self.fresh = true;
    }

    fn set_param(&mut self, id: u16, v: f32) {
        let Some(d) = param_descs(EffectKind::Drive).get(usize::from(id)) else {
            return;
        };
        if v.is_nan() {
            return;
        }
        let (v, snap) = (d.clamp(v), self.fresh);
        match id {
            MODE => {
                self.fade.target = v;
                if snap {
                    self.fade.snap();
                }
            }
            DRIVE => retarget(&mut self.drive_db, v, snap),
            TONE => {
                self.tone_hz = v;
                self.apply_tone();
            }
            OUTPUT => retarget(&mut self.output_db, v, snap),
            MIX => retarget(&mut self.mix, v, snap),
            _ => {}
        }
    }

    fn process(&mut self, buf: &mut StereoBuf, _ctx: &ProcessCtx, n: usize) {
        let n = n.min(buf.l.len());
        self.fresh = false;
        for i in 0..n {
            let weight = self.fade.advance();
            let drive = self.drive_db.next_value();
            let out = db_to_gain(self.output_db.next_value());
            let mix = self.mix.next_value();
            for (ch, s) in [&mut buf.l[i], &mut buf.r[i]].into_iter().enumerate() {
                let x = sanitize(*s);
                let y = Self::shaped(x, drive, weight);
                let y = self.tone(ch, y) * out;
                *s = x * (1.0 - mix) + y * mix;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn ctx() -> ProcessCtx<'static> {
        ProcessCtx {
            sidechain: None,
            bpm: 120.0,
            playing: false,
        }
    }

    fn drive_with(params: &[(u16, f32)]) -> Drive {
        let mut fx = Drive::new(SR);
        fx.prepare(SR, 64);
        for &(id, v) in params {
            fx.set_param(id, v);
        }
        fx
    }

    /// Renders mono `input` (both channels) and returns the left output.
    fn render(fx: &mut Drive, input: &[f32]) -> Vec<f32> {
        let mut out = Vec::with_capacity(input.len());
        for chunk in input.chunks(64) {
            let mut b = StereoBuf::SILENT;
            b.l[..chunk.len()].copy_from_slice(chunk);
            b.r[..chunk.len()].copy_from_slice(chunk);
            fx.process(&mut b, &ctx(), chunk.len());
            out.extend_from_slice(&b.l[..chunk.len()]);
        }
        out
    }

    fn sine(amp: f32, hz: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| amp * (std::f32::consts::TAU * hz * i as f32 / SR).sin())
            .collect()
    }

    fn rms(v: &[f32]) -> f32 {
        (v.iter().map(|y| y * y).sum::<f32>() / v.len() as f32).sqrt()
    }

    #[test]
    fn zero_in_zero_out() {
        for mode in [0.0, 1.0] {
            let mut fx = drive_with(&[(MODE, mode), (DRIVE, 30.0)]);
            assert!(render(&mut fx, &[0.0; 512]).iter().all(|&y| y == 0.0));
        }
    }

    #[test]
    fn no_dc_on_symmetric_sine() {
        for mode in [0.0, 1.0] {
            let mut fx = drive_with(&[(MODE, mode), (DRIVE, 24.0)]);
            let out = render(&mut fx, &sine(0.7, 100.0, 48_000));
            let mean = out[4800..].iter().sum::<f32>() / (out.len() - 4800) as f32;
            assert!(mean.abs() < 1e-6, "{mode}: {mean}");
        }
    }

    #[test]
    fn drive_zero_db_near_linear() {
        let mut fx = drive_with(&[(DRIVE, 0.0)]);
        let n = 48_000;
        let out = render(&mut fx, &sine(0.25, 1000.0, n));
        // Project onto the fundamental; the rest of the energy is distortion.
        let (mut s, mut c) = (0.0f64, 0.0f64);
        for (i, &y) in out.iter().enumerate() {
            let ph = f64::from(std::f32::consts::TAU) * 1000.0 * i as f64 / f64::from(SR);
            s += f64::from(y) * ph.sin();
            c += f64::from(y) * ph.cos();
        }
        let fund = 2.0 * (s * s + c * c).sqrt() / n as f64;
        let total = f64::from(rms(&out)) * std::f64::consts::SQRT_2;
        let thd = (total * total - fund * fund).max(0.0).sqrt() / fund;
        assert!(20.0 * thd.max(1e-12).log10() < -60.0, "{thd}");
        assert!((fund - 0.25).abs() < 1e-3);
    }

    #[test]
    fn tanh_full_scale_maps_to_one_for_every_drive() {
        for d in [0.0, 6.0, 12.0, 24.0, 36.0] {
            let mut fx = drive_with(&[(DRIVE, d)]);
            let out = render(&mut fx, &[1.0; 256]);
            assert!((out[255] - 1.0).abs() < 1e-5, "{d}: {}", out[255]);
        }
    }

    #[test]
    fn hard_clip_bound() {
        for d in [0.0, 6.0, 12.0, 36.0] {
            let mut fx = drive_with(&[(MODE, 1.0), (DRIVE, d)]);
            let out = render(&mut fx, &sine(2.0, 440.0, 4800));
            assert!(out.iter().all(|y| y.abs() <= 1.0), "{d}");
            let mut fx = drive_with(&[(MODE, 1.0), (DRIVE, d)]);
            let out = render(&mut fx, &sine(1.9953, 440.0, 4800));
            assert!(out.iter().all(|y| y.abs() <= 1.0), "{d}");
        }
    }

    #[test]
    fn tone_filter_monotonic_and_bypass_exact_at_20k() {
        let level = |hz: f32| {
            let mut fx = drive_with(&[(DRIVE, 0.0), (TONE, hz)]);
            rms(&render(&mut fx, &sine(0.5, 8000.0, 9600))[4800..])
        };
        let levels: Vec<f32> = [20_000.0, 10_000.0, 5_000.0, 2_000.0, 500.0]
            .iter()
            .map(|&hz| level(hz))
            .collect();
        assert!(levels.windows(2).all(|w| w[1] < w[0]), "{levels:?}");
        let mut open = drive_with(&[(DRIVE, 12.0), (TONE, 20_000.0)]);
        let mut open2 = drive_with(&[(DRIVE, 12.0), (TONE, 19_950.0)]);
        let input = sine(0.6, 3000.0, 2000);
        assert_eq!(render(&mut open, &input), render(&mut open2, &input));
        let want: Vec<f32> = input.iter().map(|&x| shape(x, 12.0, Shape::Tanh)).collect();
        let got = render(&mut open, &input);
        assert!(got.iter().zip(&want).all(|(a, b)| (a - b).abs() < 1e-6));
    }

    #[test]
    fn tone_toggle_has_no_step() {
        let mut fx = drive_with(&[(DRIVE, 6.0), (TONE, 20_000.0)]);
        let input = vec![0.4; 2000];
        let before = *render(&mut fx, &input).last().unwrap();
        fx.set_param(TONE, 2000.0);
        let after = render(&mut fx, &input);
        // The filter state followed the input while skipped: no dip to zero.
        assert!((after[0] - before).abs() < 1e-3, "{} {before}", after[0]);
    }

    fn max_step(v: &[f32]) -> f32 {
        v.windows(2).fold(0.0f32, |m, w| m.max((w[1] - w[0]).abs()))
    }

    #[test]
    fn mode_switch_crossfades_without_step() {
        let input = sine(0.5, 200.0, 2400);
        // The steepest natural slope of either shaper on this signal.
        let natural = [0.0, 1.0]
            .iter()
            .map(|&m| {
                max_step(&render(
                    &mut drive_with(&[(DRIVE, 20.0), (MODE, m)]),
                    &input,
                ))
            })
            .fold(0.0f32, f32::max);
        let mut fx = drive_with(&[(DRIVE, 20.0), (MODE, 0.0)]);
        let mut out = render(&mut fx, &input);
        fx.set_param(MODE, 1.0);
        out.extend(render(&mut fx, &input));
        assert!(
            max_step(&out) < natural * 1.2,
            "{} vs {natural}",
            max_step(&out)
        );
        let tail = render(&mut fx, &sine(0.5, 200.0, 1000));
        assert!(tail.iter().all(|y| y.abs() <= 1.0));
    }

    #[test]
    fn drive_change_is_smoothed() {
        let mut fx = drive_with(&[(DRIVE, 0.0)]);
        let input = vec![0.2; 64 * 40];
        render(&mut fx, &input[..640]);
        fx.set_param(DRIVE, 36.0);
        let out = render(&mut fx, &input[640..]);
        // The level glides rather than jumping within the first samples.
        assert!((out[0] - out[1]).abs() < 0.05 && out[0] < 0.5);
        assert!(*out.last().unwrap() > 0.99);
    }

    #[test]
    fn output_db_gain() {
        let mut fx = drive_with(&[(DRIVE, 0.0), (OUTPUT, -6.0)]);
        let out = render(&mut fx, &sine(0.5, 440.0, 4800));
        let want = 0.5 * 10f32.powf(-6.0 / 20.0);
        let peak = out[2400..].iter().fold(0.0f32, |m, y| m.max(y.abs()));
        assert!((peak - want).abs() < 2e-3, "{peak} vs {want}");
    }

    #[test]
    fn mix_blend() {
        let input = sine(0.5, 440.0, 2000);
        let dry = render(&mut drive_with(&[(MIX, 0.0)]), &input);
        assert_eq!(dry, input);
        let wet = render(&mut drive_with(&[(MIX, 1.0)]), &input);
        let half = render(&mut drive_with(&[(MIX, 0.5)]), &input);
        for i in 0..input.len() {
            assert!((half[i] - 0.5 * (input[i] + wet[i])).abs() < 1e-6);
        }
    }

    #[test]
    fn nan_safe() {
        let mut fx = drive_with(&[(TONE, 1000.0)]);
        let bad = [f32::NAN, f32::INFINITY, 0.3, f32::NEG_INFINITY];
        assert!(render(&mut fx, &bad).iter().all(|y| y.is_finite()));
        assert!(render(&mut fx, &[0.1; 64]).iter().all(|y| y.is_finite()));
    }
}
