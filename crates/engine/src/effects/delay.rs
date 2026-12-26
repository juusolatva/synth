//! Delay insert (PLAN.md 5.3): a stereo feedback delay with a damped
//! feedback path. Time changes slew the read position, so a jump bends the
//! pitch instead of clicking.

use dsp::StereoBuf;
use dsp::coeff::limit;
use dsp::delay_line::DelayLine;
use dsp::onepole::OnePoleLp;
use dsp::smoothed::Smoothed;
use project::model::EffectKind;

use super::{Effect, ProcessCtx, param_descs};

const TIME: u16 = 0;
const FEEDBACK: u16 = 1;
const DAMP: u16 = 2;
const MIX: u16 = 3;

/// Longest delay time in seconds (the `time_ms` maximum).
const MAX_TIME_S: f32 = 4.0;
/// Largest read-position move per sample: the read rate stays in 0.5 ..= 1.5.
const SLEW: f32 = 0.5;
/// "100%" feedback is allowed in the UI and bounded here.
pub(crate) const MAX_FEEDBACK: f32 = 0.98;
/// Repeats are counted until they fall below -100 dB.
const TAIL_LEVEL: f32 = 1e-5;
/// The tail estimate never exceeds this many seconds.
const MAX_TAIL_S: f32 = 20.0;
const MIX_SMOOTH_S: f32 = 0.005;

/// One channel: the line and its feedback damping filter.
#[derive(Debug, Clone)]
struct Tap {
    line: DelayLine,
    damp: OnePoleLp,
}

impl Tap {
    fn new(sr: f32) -> Self {
        Self {
            line: DelayLine::new(max_samples(sr)),
            damp: OnePoleLp::default(),
        }
    }

    /// One sample: the wet read, then the feedback write.
    #[inline]
    fn step(&mut self, x: f32, pos: f32, fb: f32) -> f32 {
        let d = self.line.read(pos);
        self.line.push(x + self.damp.process(d) * fb);
        d
    }

    fn reset(&mut self) {
        self.line.reset();
        self.damp.reset();
    }
}

fn max_samples(sr: f32) -> usize {
    (MAX_TIME_S * sr).ceil() as usize
}

/// Stereo feedback delay.
#[derive(Debug)]
pub struct Delay {
    sr: f32,
    taps: [Tap; 2],
    /// Current read position in samples, slewing towards `target`.
    pos: f32,
    target: f32,
    feedback: f32,
    damp_hz: f32,
    mix: Smoothed,
    fresh: bool,
}

impl Delay {
    /// A delay at its default parameters (allocates; UI thread only).
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let d = param_descs(EffectKind::Delay);
        let mut fx = Self {
            sr: sample_rate,
            taps: [Tap::new(sample_rate), Tap::new(sample_rate)],
            pos: 1.0,
            target: 1.0,
            feedback: d[1].default,
            damp_hz: d[2].default,
            mix: Smoothed::new(d[3].default, MIX_SMOOTH_S, sample_rate),
            fresh: true,
        };
        fx.set_time_ms(d[0].default);
        fx.apply_damp();
        fx.pos = fx.target;
        fx
    }

    fn set_time_ms(&mut self, ms: f32) {
        self.target = limit(ms * self.sr / 1000.0, 1.0, MAX_TIME_S * self.sr);
        if self.fresh {
            self.pos = self.target;
        }
    }

    fn apply_damp(&mut self) {
        for t in &mut self.taps {
            t.damp.set_cutoff(self.damp_hz, self.sr);
        }
    }

    fn effective_feedback(&self) -> f32 {
        self.feedback.min(MAX_FEEDBACK)
    }
}

impl Effect for Delay {
    fn prepare(&mut self, sr: f32, _max_block: usize) {
        if sr != self.sr || self.taps[0].line.max_delay() < MAX_TIME_S * sr {
            self.taps = [Tap::new(sr), Tap::new(sr)];
        }
        let ms = self.target * 1000.0 / self.sr;
        self.sr = sr;
        self.mix.set_time(MIX_SMOOTH_S, sr);
        self.fresh = true;
        self.set_time_ms(ms);
        self.apply_damp();
        self.reset();
    }

    fn reset(&mut self) {
        for t in &mut self.taps {
            t.reset();
        }
        self.pos = self.target;
        self.mix.snap(self.mix.target());
        self.fresh = true;
    }

    fn set_param(&mut self, id: u16, v: f32) {
        let Some(d) = param_descs(EffectKind::Delay).get(usize::from(id)) else {
            return;
        };
        if v.is_nan() {
            return;
        }
        let v = d.clamp(v);
        match id {
            TIME => self.set_time_ms(v),
            FEEDBACK => self.feedback = v,
            DAMP => {
                self.damp_hz = v;
                self.apply_damp();
            }
            MIX if self.fresh => self.mix.snap(v),
            MIX => self.mix.set_target(v),
            _ => {}
        }
    }

    fn process(&mut self, buf: &mut StereoBuf, _ctx: &ProcessCtx, n: usize) {
        let n = n.min(buf.l.len());
        let fb = self.effective_feedback();
        self.fresh = false;
        for i in 0..n {
            self.pos += limit(self.target - self.pos, -SLEW, SLEW);
            let mix = self.mix.next_value();
            let (l, r) = (buf.l[i], buf.r[i]);
            let wl = self.taps[0].step(l, self.pos, fb);
            let wr = self.taps[1].step(r, self.pos, fb);
            buf.l[i] = l * (1.0 - mix) + wl * mix;
            buf.r[i] = r * (1.0 - mix) + wr * mix;
        }
    }

    fn tail_samples(&self) -> usize {
        let fb = self.effective_feedback();
        let repeats = if fb <= 0.0 {
            1.0
        } else {
            (TAIL_LEVEL.ln() / fb.ln()).ceil().max(1.0)
        };
        (self.target * repeats).min(MAX_TAIL_S * self.sr).ceil() as usize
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
            clock: Default::default(),
        }
    }

    fn delay_at(sr: f32, params: &[(u16, f32)]) -> Delay {
        let mut fx = Delay::new(sr);
        for &(id, v) in params {
            fx.set_param(id, v);
        }
        fx
    }

    /// Renders mono `input` (both channels) and returns the left output.
    fn render(fx: &mut Delay, input: &[f32]) -> Vec<f32> {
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

    fn impulse(len: usize) -> Vec<f32> {
        let mut v = vec![0.0; len];
        v[0] = 1.0;
        v
    }

    fn argmax(v: &[f32]) -> usize {
        (0..v.len())
            .max_by(|&a, &b| v[a].abs().total_cmp(&v[b].abs()))
            .unwrap()
    }

    fn wet_only(time_ms: f32, sr: f32) -> Delay {
        delay_at(sr, &[(TIME, time_ms), (FEEDBACK, 0.0), (MIX, 1.0)])
    }

    #[test]
    fn time_accuracy_within_one_sample() {
        for sr in [44_100.0f32, 48_000.0, 96_000.0] {
            for ms in [1.0f32, 10.0, 250.0, 4000.0] {
                let mut fx = wet_only(ms, sr);
                let len = (ms * sr / 1000.0) as usize + 256;
                let out = render(&mut fx, &impulse(len));
                let want = ms * sr / 1000.0;
                let got = argmax(&out) as f32;
                assert!((got - want).abs() <= 1.0, "{sr} {ms}: {got} vs {want}");
            }
        }
    }

    #[test]
    fn fractional_time_energy_between_frames() {
        // 1 ms at 44.1 kHz is 44.1 samples: the impulse splits 0.9 / 0.1.
        let mut fx = wet_only(1.0, 44_100.0);
        let out = render(&mut fx, &impulse(128));
        assert!((out[44] - 0.9).abs() < 1e-4 && (out[45] - 0.1).abs() < 1e-4);
        assert!((out.iter().sum::<f32>() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn feedback_100_percent_is_bounded() {
        let mut fx = delay_at(SR, &[(TIME, 5.0), (FEEDBACK, 1.0), (MIX, 1.0)]);
        let mut seed = 12345u32;
        let noise: Vec<f32> = (0..480_000)
            .map(|_| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 8) as f32 / (1 << 23) as f32 - 1.0
            })
            .collect();
        let out = render(&mut fx, &noise);
        assert!(out.iter().all(|y| y.abs() < 60.0));
    }

    #[test]
    fn feedback_decay_matches_formula() {
        // 10 ms = 480 samples; each repeat passes the unity-DC damping filter,
        // so the sum of repeat k is feedback^(k-1).
        let fb = 0.5f32;
        let mut fx = delay_at(
            SR,
            &[(TIME, 10.0), (FEEDBACK, fb), (MIX, 1.0), (DAMP, 20_000.0)],
        );
        let out = render(&mut fx, &impulse(480 * 6));
        for k in 1..5usize {
            let sum: f32 = out[480 * k - 8..480 * k + 200].iter().sum();
            let want = fb.powi(k as i32 - 1);
            assert!((sum - want).abs() < 2e-3, "repeat {k}: {sum} vs {want}");
        }
    }

    #[test]
    fn time_change_read_rate_is_bounded() {
        let mut fx = delay_at(SR, &[(TIME, 4000.0), (MIX, 1.0)]);
        render(&mut fx, &vec![0.1; 640]);
        fx.set_param(TIME, 10.0);
        let mut prev = fx.pos;
        let mut steps = 0usize;
        while (fx.pos - fx.target).abs() > 0.0 {
            let mut b = StereoBuf::SILENT;
            fx.process(&mut b, &ctx(), 1);
            let rate = 1.0 - (fx.pos - prev);
            assert!((0.5..=1.5).contains(&rate), "{rate}");
            prev = fx.pos;
            steps += 1;
        }
        let jump = 4.0 * SR - 0.01 * SR;
        assert!(steps as f32 <= 2.0 * jump + 1.0);
        // A 4 s to 1 ms jump settles in exactly 2 * D samples.
        let mut fx = delay_at(SR, &[(TIME, 4000.0)]);
        render(&mut fx, &[0.0; 64]);
        fx.set_param(TIME, 1.0);
        let d = fx.pos - fx.target;
        let mut n = 0usize;
        while fx.pos != fx.target {
            let mut b = StereoBuf::SILENT;
            fx.process(&mut b, &ctx(), 1);
            n += 1;
        }
        assert_eq!(n as f32, (2.0 * d).ceil());
    }

    #[test]
    fn damping_darkens_repeats() {
        let high = |hz: f32| {
            let mut fx = delay_at(SR, &[(TIME, 10.0), (FEEDBACK, 0.8), (MIX, 1.0), (DAMP, hz)]);
            let out = render(&mut fx, &impulse(480 * 4));
            // Energy of the second repeat's first difference (a high-pass).
            out[956..1440]
                .windows(2)
                .map(|w| (w[1] - w[0]).powi(2))
                .sum::<f32>()
        };
        assert!(high(500.0) < 0.5 * high(20_000.0));
    }

    #[test]
    fn mix_zero_is_dry() {
        let mut fx = delay_at(SR, &[(MIX, 0.0), (FEEDBACK, 0.9)]);
        let input: Vec<f32> = (0..2000).map(|i| (i as f32 * 0.01).sin()).collect();
        assert_eq!(render(&mut fx, &input), input);
    }

    #[test]
    fn silence_in_gives_exact_zero_out_after_tail() {
        let mut fx = delay_at(SR, &[(TIME, 5.0), (FEEDBACK, 0.9), (MIX, 1.0)]);
        let tail = fx.tail_samples();
        let out = render(&mut fx, &impulse(SR as usize * 6));
        assert!(out[tail + 1..].iter().all(|y| y.abs() < 2e-5));
        assert!(out[SR as usize * 5..].iter().all(|&y| y == 0.0));
    }

    #[test]
    fn tail_samples_covers_measured_decay() {
        for fb in [0.0f32, 0.3, 0.6, 0.9, 1.0] {
            let mut fx = delay_at(SR, &[(TIME, 20.0), (FEEDBACK, fb), (MIX, 1.0)]);
            let tail = fx.tail_samples();
            let out = render(&mut fx, &impulse(tail + 48_000));
            let late = out[tail + 1..].iter().fold(0.0f32, |m, y| m.max(y.abs()));
            assert!(late < 1.1e-5, "fb {fb}: {late}");
        }
    }

    #[test]
    fn max_time_does_not_overrun_buffer() {
        for sr in [44_100.0f32, 96_000.0, 192_000.0] {
            let mut fx = delay_at(sr, &[(TIME, f32::MAX), (FEEDBACK, 1.0)]);
            let out = render(&mut fx, &vec![0.5; 4096]);
            assert!(out.iter().all(|y| y.is_finite()));
            assert!(fx.target <= 4.0 * sr);
        }
    }

    #[test]
    fn delay_tail_has_no_subnormals_without_ftzguard() {
        for sr in [44_100.0f32, 48_000.0, 96_000.0] {
            for fb in [0.35f32, 0.9] {
                let mut fx = delay_at(sr, &[(TIME, 3.0), (FEEDBACK, fb), (MIX, 1.0)]);
                let out = render(&mut fx, &impulse(sr as usize * 12));
                assert!(out.iter().all(|y| !y.is_subnormal()), "{sr} {fb}");
            }
        }
    }

    #[test]
    fn delay_reset_matches_fresh_instance() {
        let params = [(TIME, 7.0), (FEEDBACK, 0.7), (MIX, 0.6)];
        let input: Vec<f32> = (0..4000).map(|i| (i as f32 * 0.03).sin()).collect();
        let mut used = delay_at(SR, &params);
        render(&mut used, &input);
        used.reset();
        let mut fresh = delay_at(SR, &params);
        assert_eq!(render(&mut used, &input), render(&mut fresh, &input));
    }

    #[test]
    fn nan_input_does_not_poison_state() {
        let mut fx = delay_at(SR, &[(TIME, 2.0), (FEEDBACK, 0.5), (MIX, 0.5)]);
        let mut input = vec![0.2; 600];
        input[5] = f32::NAN;
        input[9] = f32::INFINITY;
        render(&mut fx, &input);
        let out = render(&mut fx, &vec![0.2; 600]);
        assert!(out.iter().all(|y| y.is_finite()));
    }
}
