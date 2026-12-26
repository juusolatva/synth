//! Reverb insert (PLAN.md 5.3): Freeverb, eight damped combs in parallel
//! followed by four allpasses per channel, with the right channel detuned by
//! 23 samples (at 44.1 kHz) for stereo width.

use dsp::StereoBuf;
use dsp::coeff::sanitize;
use dsp::comb::{Allpass, Comb, scaled_len};
use dsp::smoothed::Smoothed;
use project::model::EffectKind;

use super::{Effect, ProcessCtx, param_descs, retarget};

const SIZE: u16 = 0;
const DAMPING: u16 = 1;
const WIDTH: u16 = 2;
const WET: u16 = 3;
const DRY: u16 = 4;

/// Freeverb tunings at 44.1 kHz.
const COMB_LENS: [usize; 8] = [1116, 1188, 1277, 1356, 1422, 1491, 1557, 1617];
const ALLPASS_LENS: [usize; 4] = [556, 441, 341, 225];
/// The right channel's lines are this much longer (at 44.1 kHz).
const STEREO_SPREAD: usize = 23;
/// Input gain: keeps eight summed combs well below clipping.
const INPUT_GAIN: f32 = 0.015;
/// The wet gain of the reference implementation.
const WET_SCALE: f32 = 3.0;
const SMOOTH_S: f32 = 0.005;
/// The tail is counted until the repeats of a sustained (steady-state)
/// input fall below -100 dB.
const TAIL_LEVEL: f32 = 1e-5;
const MAX_TAIL_S: f32 = 30.0;
/// An input below this magnitude (-180 dB) counts as silence.
const QUIET: f32 = 1e-9;

/// One channel: eight combs summed, then four allpasses in series.
#[derive(Debug, Clone)]
struct Channel {
    combs: Vec<Comb>,
    allpasses: Vec<Allpass>,
}

/// Where a channel's delay lines sit: the sample rate and the extra length
/// (at 44.1 kHz) added to every line.
#[derive(Debug, Clone, Copy)]
struct Layout {
    sr: f32,
    spread: usize,
}

impl Layout {
    fn line(self, base: usize) -> usize {
        scaled_len(base + self.spread, self.sr)
    }
}

/// Feedback and damping applied to every comb of a channel.
#[derive(Debug, Clone, Copy)]
struct Tone {
    feedback: f32,
    damping: f32,
}

/// One stereo input frame.
#[derive(Debug, Clone, Copy)]
struct Frame {
    l: f32,
    r: f32,
}

impl Frame {
    fn is_quiet(self) -> bool {
        self.l.abs() < QUIET && self.r.abs() < QUIET
    }
}

impl Channel {
    fn new(layout: Layout) -> Self {
        Self {
            combs: COMB_LENS
                .iter()
                .map(|&b| Comb::new(layout.line(b)))
                .collect(),
            allpasses: ALLPASS_LENS
                .iter()
                .map(|&b| Allpass::new(layout.line(b)))
                .collect(),
        }
    }

    #[inline]
    fn process(&mut self, inp: f32) -> f32 {
        let sum: f32 = self.combs.iter_mut().map(|c| c.process(inp)).sum();
        self.allpasses.iter_mut().fold(sum, |x, a| a.process(x))
    }

    fn set_tone(&mut self, tone: Tone) {
        for c in &mut self.combs {
            c.set_feedback(tone.feedback);
            c.set_damping(tone.damping);
        }
    }

    fn longest_comb(&self) -> usize {
        self.combs.iter().map(Comb::len).max().unwrap_or(1)
    }

    fn clear(&mut self) {
        self.combs.iter_mut().for_each(Comb::reset);
        self.allpasses.iter_mut().for_each(Allpass::reset);
    }
}

/// Stereo Freeverb.
#[derive(Debug)]
pub struct Reverb {
    sr: f32,
    chans: [Channel; 2],
    size: f32,
    damping: f32,
    width: Smoothed,
    wet: Smoothed,
    dry: Smoothed,
    fresh: bool,
    /// Consecutive silent input frames since the last sound.
    quiet_run: usize,
    /// The tail has been cleared and nothing has been fed since.
    idle: bool,
    tail_len: usize,
}

impl Reverb {
    /// A reverb at its default parameters (allocates; UI thread only).
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let d = param_descs(EffectKind::Reverb);
        let mut fx = Self {
            sr: sample_rate,
            chans: Self::channels(sample_rate),
            size: d[0].default,
            damping: d[1].default,
            width: Smoothed::new(d[2].default, SMOOTH_S, sample_rate),
            wet: Smoothed::new(d[3].default, SMOOTH_S, sample_rate),
            dry: Smoothed::new(d[4].default, SMOOTH_S, sample_rate),
            fresh: true,
            quiet_run: 0,
            idle: true,
            tail_len: 0,
        };
        fx.apply_tone();
        fx
    }

    fn channels(sr: f32) -> [Channel; 2] {
        [0, STEREO_SPREAD].map(|spread| Channel::new(Layout { sr, spread }))
    }

    fn feedback(&self) -> f32 {
        self.size * 0.28 + 0.7
    }

    fn apply_tone(&mut self) {
        let fb = self.feedback();
        let tone = Tone {
            feedback: fb,
            damping: self.damping * 0.4,
        };
        for c in &mut self.chans {
            c.set_tone(tone);
        }
        // A comb fed by a constant input settles at 1/(1 - fb) times its
        // input, so the tail is sized from that stored energy and not from
        // a single impulse.
        let repeats = ((TAIL_LEVEL * (1.0 - fb)).ln() / fb.ln()).ceil().max(1.0);
        let frames = repeats * self.chans[1].longest_comb() as f32;
        let tail_len = frames.min(MAX_TAIL_S * self.sr) as usize;
        if tail_len < self.tail_len {
            // The ringing tail was sized for the old, longer feedback:
            // count the silence again against the new length.
            self.quiet_run = 0;
        }
        self.tail_len = tail_len;
    }

    /// Counts silent input; once the tail has run out the state is cleared
    /// (a step below -100 dB, `TAIL_LEVEL`, even after sustained input) and the wet path is skipped until sound
    /// returns, which also reaches an exact zero.
    #[inline]
    fn track_silence(&mut self, frame: Frame) {
        if !frame.is_quiet() {
            self.quiet_run = 0;
            self.idle = false;
        } else if !self.idle {
            self.quiet_run += 1;
            if self.quiet_run >= self.tail_len {
                self.clear();
            }
        }
    }

    fn clear(&mut self) {
        for c in &mut self.chans {
            c.clear();
        }
        self.idle = true;
    }
}

impl Effect for Reverb {
    fn prepare(&mut self, sr: f32, _max_block: usize) {
        if sr != self.sr {
            self.sr = sr;
            self.chans = Self::channels(sr);
        }
        for s in [&mut self.width, &mut self.wet, &mut self.dry] {
            s.set_time(SMOOTH_S, sr);
        }
        self.apply_tone();
        self.reset();
    }

    fn reset(&mut self) {
        self.clear();
        for s in [&mut self.width, &mut self.wet, &mut self.dry] {
            s.snap(s.target());
        }
        self.quiet_run = 0;
        self.fresh = true;
    }

    fn set_param(&mut self, id: u16, v: f32) {
        let Some(d) = param_descs(EffectKind::Reverb).get(usize::from(id)) else {
            return;
        };
        if v.is_nan() {
            return;
        }
        let (v, snap) = (d.clamp(v), self.fresh);
        match id {
            SIZE | DAMPING => {
                if id == SIZE {
                    self.size = v;
                } else {
                    self.damping = v;
                }
                self.apply_tone();
            }
            WIDTH => retarget(&mut self.width, v, snap),
            WET => retarget(&mut self.wet, v, snap),
            DRY => retarget(&mut self.dry, v, snap),
            _ => {}
        }
    }

    fn process(&mut self, buf: &mut StereoBuf, _ctx: &ProcessCtx, n: usize) {
        let n = n.min(buf.l.len());
        self.fresh = false;
        for i in 0..n {
            let (l, r) = (sanitize(buf.l[i]), sanitize(buf.r[i]));
            let (wet, dry, width) = (
                self.wet.next_value() * WET_SCALE,
                self.dry.next_value(),
                self.width.next_value(),
            );
            self.track_silence(Frame { l, r });
            let (wl, wr) = if self.idle {
                (0.0, 0.0)
            } else {
                let inp = (l + r) * INPUT_GAIN;
                (self.chans[0].process(inp), self.chans[1].process(inp))
            };
            let (wet1, wet2) = (wet * (width * 0.5 + 0.5), wet * ((1.0 - width) * 0.5));
            buf.l[i] = wl * wet1 + wr * wet2 + l * dry;
            buf.r[i] = wr * wet1 + wl * wet2 + r * dry;
        }
    }

    fn tail_samples(&self) -> usize {
        self.tail_len
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;
    const RATES: [f32; 3] = [44_100.0, 48_000.0, 96_000.0];

    fn ctx() -> ProcessCtx<'static> {
        ProcessCtx {
            sidechain: None,
            bpm: 120.0,
            playing: false,
            clock: Default::default(),
        }
    }

    fn reverb_at(sr: f32, params: &[(u16, f32)]) -> Reverb {
        let mut fx = Reverb::new(sr);
        fx.prepare(sr, 64);
        for &(id, v) in params {
            fx.set_param(id, v);
        }
        fx
    }

    /// Renders a stereo input (zero padded to `len`) and returns (left, right).
    fn render(fx: &mut Reverb, input: (&[f32], &[f32]), len: usize) -> (Vec<f32>, Vec<f32>) {
        let (mut ol, mut or) = (Vec::with_capacity(len), Vec::with_capacity(len));
        let mut pos = 0;
        while pos < len {
            let n = (len - pos).min(64);
            let mut b = StereoBuf::SILENT;
            for k in 0..n {
                b.l[k] = input.0.get(pos + k).copied().unwrap_or(0.0);
                b.r[k] = input.1.get(pos + k).copied().unwrap_or(0.0);
            }
            fx.process(&mut b, &ctx(), n);
            ol.extend_from_slice(&b.l[..n]);
            or.extend_from_slice(&b.r[..n]);
            pos += n;
        }
        (ol, or)
    }

    fn render_impulse(fx: &mut Reverb, len: usize) -> (Vec<f32>, Vec<f32>) {
        render(fx, (&[1.0], &[1.0]), len)
    }

    fn peak(v: &[f32]) -> f32 {
        v.iter().fold(0.0, |m, y| m.max(y.abs()))
    }

    /// Checks one rendered channel: no subnormals and quiet after the tail.
    fn assert_clean_tail(ch: &[f32], tail: usize, window: usize) {
        assert!(ch.iter().all(|y| !y.is_subnormal()));
        assert!(ch[tail..].chunks(window).all(|w| peak(w) < 1e-5));
    }

    /// With the idle clear on, the output after the tail is exactly zero.
    #[test]
    fn the_idle_clear_silences_the_output_after_the_tail() {
        for sr in RATES {
            let mut fx = reverb_at(sr, &[(SIZE, 1.0), (DAMPING, 0.5), (WET, 1.0)]);
            let tail = fx.tail_samples();
            let (l, r) = render_impulse(&mut fx, tail + sr as usize);
            let window = (sr / 10.0) as usize;
            for ch in [&l, &r] {
                assert!(ch[ch.len() - window..].iter().all(|&y| y == 0.0));
            }
        }
    }

    #[test]
    fn reverb_tail_below_minus_100_db_without_subnormals() {
        let cases = RATES
            .iter()
            .flat_map(|&sr| [0.0f32, 0.5].map(|damping| (sr, damping)));
        for (sr, damping) in cases {
            let mut fx = reverb_at(sr, &[(SIZE, 1.0), (DAMPING, damping), (WET, 1.0)]);
            let tail = fx.tail_samples();
            fx.tail_len = usize::MAX; // the network's own decay, no idle clear
            let (l, r) = render_impulse(&mut fx, tail + sr as usize);
            assert_clean_tail(&l, tail, (sr / 10.0) as usize);
            assert_clean_tail(&r, tail, (sr / 10.0) as usize);
        }
    }

    #[test]
    fn lengths_scale_with_sample_rate_and_right_is_plus_23() {
        for sr in RATES {
            let fx = Reverb::new(sr);
            for (i, &base) in COMB_LENS.iter().enumerate() {
                assert_eq!(fx.chans[0].combs[i].len(), scaled_len(base, sr));
                assert_eq!(fx.chans[1].combs[i].len(), scaled_len(base + 23, sr));
            }
            for (i, &base) in ALLPASS_LENS.iter().enumerate() {
                assert_eq!(fx.chans[0].allpasses[i].len(), scaled_len(base, sr));
                assert_eq!(fx.chans[1].allpasses[i].len(), scaled_len(base + 23, sr));
            }
        }
        let at_44k = Reverb::new(44_100.0);
        assert_eq!(at_44k.chans[0].combs[0].len(), 1116);
        assert_eq!(at_44k.chans[1].combs[0].len(), 1139);
    }

    #[test]
    fn stereo_decorrelated_for_mono_input() {
        let mut fx = reverb_at(SR, &[(WET, 1.0), (DRY, 0.0)]);
        let (l, r) = render_impulse(&mut fx, 24_000);
        assert!(peak(&l) > 1e-4 && peak(&r) > 1e-4);
        let diff: f32 = l.iter().zip(&r).map(|(a, b)| (a - b).abs()).sum();
        let sum: f32 = l.iter().map(|a| a.abs()).sum();
        assert!(diff > 0.2 * sum, "{diff} vs {sum}");
    }

    #[test]
    fn wet_zero_dry_one_is_bit_exact() {
        let mut fx = reverb_at(SR, &[(WET, 0.0), (DRY, 1.0)]);
        let input: Vec<f32> = (0..4000).map(|i| (i as f32 * 0.07).sin() * 0.8).collect();
        let (l, r) = render(&mut fx, (&input, &input), input.len());
        assert_eq!((&l, &r), (&input, &input));
    }

    #[test]
    fn width_zero_is_mono() {
        let mut fx = reverb_at(SR, &[(WIDTH, 0.0), (WET, 1.0), (DRY, 0.0)]);
        let (l, r) = render_impulse(&mut fx, 12_000);
        assert!(peak(&l) > 1e-4);
        for (a, b) in l.iter().zip(&r) {
            assert!((a - b).abs() <= 1e-6 * a.abs().max(1e-3), "{a} {b}");
        }
    }

    #[test]
    fn reset_clears_tail() {
        let mut fx = reverb_at(SR, &[(WET, 1.0), (DRY, 0.0)]);
        render_impulse(&mut fx, 4096);
        fx.reset();
        let (l, r) = render(&mut fx, (&[], &[]), 4096);
        assert!(l.iter().chain(&r).all(|&y| y == 0.0));
        // And a reset instance matches a fresh one.
        let mut fresh = reverb_at(SR, &[(WET, 1.0), (DRY, 0.0)]);
        let mut used = reverb_at(SR, &[(WET, 1.0), (DRY, 0.0)]);
        render_impulse(&mut used, 3000);
        used.reset();
        assert_eq!(
            render_impulse(&mut used, 3000),
            render_impulse(&mut fresh, 3000)
        );
    }

    #[test]
    fn nan_input_does_not_poison_state() {
        let mut fx = reverb_at(SR, &[(WET, 1.0)]);
        let bad = [f32::NAN, f32::INFINITY, 0.5, f32::NEG_INFINITY];
        let (l, r) = render(&mut fx, (&bad, &bad), 8000);
        assert!(l.iter().chain(&r).all(|y| y.is_finite()));
        let (l, r) = render_impulse(&mut fx, 8000);
        assert!(l.iter().chain(&r).all(|y| y.is_finite()));
    }

    #[test]
    fn tail_samples_at_least_measured_time() {
        for size in [0.0f32, 0.5, 1.0] {
            let mut fx = reverb_at(SR, &[(SIZE, size), (DAMPING, 0.5), (WET, 1.0), (DRY, 0.0)]);
            let tail = fx.tail_samples();
            fx.tail_len = usize::MAX; // the network's own decay, no idle clear
            let (l, r) = render_impulse(&mut fx, tail + 4800);
            let last_audible = l
                .iter()
                .zip(&r)
                .rposition(|(a, b)| a.abs().max(b.abs()) > 1e-5);
            assert!(last_audible.is_none_or(|p| p <= tail), "size {size}");
        }
        assert!(Reverb::new(SR).tail_samples() < (MAX_TAIL_S * SR) as usize);
    }

    /// The last frame whose magnitude is above `level`, if any.
    fn last_above(l: &[f32], r: &[f32], level: f32) -> Option<usize> {
        l.iter()
            .zip(r)
            .rposition(|(a, b)| a.abs().max(b.abs()) > level)
    }

    /// The idle clear is switched off (an unreachable tail length), so the
    /// measured decay is the comb and allpass network's own.
    #[test]
    fn natural_decay_matches_tail_samples_without_the_idle_clear() {
        for sr in RATES {
            for size in [0.0f32, 0.5, 1.0] {
                let mut fx = reverb_at(sr, &[(SIZE, size), (DAMPING, 0.0), (WET, 1.0), (DRY, 0.0)]);
                let tail = fx.tail_samples();
                fx.tail_len = usize::MAX;
                let (l, r) = render_impulse(&mut fx, 2 * tail);
                let measured = last_above(&l, &r, TAIL_LEVEL).expect("the impulse rings");
                let case = format!("sr {sr} size {size}: measured {measured}, tail {tail}");
                assert!(measured <= tail, "tail too short: {case}");
                assert!(tail <= 2 * measured, "tail grossly too long: {case}");
            }
        }
    }

    /// Sustained input leaves the combs with up to 1/(1 - feedback) times an
    /// impulse's energy; the tail must still cover its natural decay.
    #[test]
    fn natural_decay_after_sustained_input_is_below_the_tail_level_at_tail_samples() {
        let sine: Vec<f32> = (0..3 * SR as usize)
            .map(|i| (i as f32 * 2.0 * std::f32::consts::PI * 20.0 / SR).sin())
            .collect();
        let dc = vec![1.0; 3 * SR as usize];
        for size in [0.0f32, 0.5, 1.0] {
            for (name, input) in [("dc", &dc), ("20 Hz", &sine)] {
                let mut fx = reverb_at(SR, &[(SIZE, size), (DAMPING, 0.0), (WET, 1.0), (DRY, 0.0)]);
                let tail = fx.tail_samples();
                fx.tail_len = usize::MAX;
                render(&mut fx, (input, input), input.len());
                let (l, r) = render(&mut fx, (&[], &[]), tail + 4800);
                let above = last_above(&l, &r, TAIL_LEVEL);
                assert!(
                    above.is_none_or(|p| p <= tail),
                    "{name} size {size}: still {above:?} above the level at tail {tail}"
                );
            }
        }
    }

    #[test]
    fn shrinking_the_tail_never_cuts_a_ringing_tail() {
        let mut fx = reverb_at(SR, &[(SIZE, 1.0), (WET, 1.0), (DRY, 0.0)]);
        let long = fx.tail_samples();
        render_impulse(&mut fx, 3 * SR as usize);
        fx.set_param(SIZE, 0.0);
        let short = fx.tail_samples();
        assert!(short < long && short < 3 * SR as usize);
        // The old tail still rings after the edit and is not stepped to zero.
        let (l, r) = render(&mut fx, (&[], &[]), 1024);
        assert!(peak(&l).max(peak(&r)) > 1e-4);
        assert!(l.iter().chain(&r).all(|y| !y.is_subnormal()));
        // The silence is counted from the edit: still ringing just before
        // `short` frames have passed, idle once they have.
        let (l, r) = render(&mut fx, (&[], &[]), short - 1024 - 64);
        assert!(!fx.idle && last_above(&l, &r, 0.0).is_some());
        render(&mut fx, (&[], &[]), 128);
        assert!(fx.idle);
    }
}
