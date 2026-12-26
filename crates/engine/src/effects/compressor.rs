//! Compressor insert (PLAN.md 5.3, 5.8): a stereo-linked feed-forward
//! compressor with a soft knee, an optional key high-pass and key listen.

use std::f32::consts::FRAC_1_SQRT_2;

use dsp::StereoBuf;
use dsp::biquad::{Band, Biquad, BiquadCoeffs, BiquadKind};
use dsp::coeff::sanitize;
use dsp::db::db_to_gain;
use dsp::dynamics::{Curve, GainSmoother, reduction_db};
use dsp::smoothed::Smoothed;
use project::model::EffectKind;

use super::{Effect, ProcessCtx, param_descs};

const THRESHOLD: u16 = 0;
const RATIO: u16 = 1;
const ATTACK: u16 = 2;
const RELEASE: u16 = 3;
const KNEE: u16 = 4;
const MAKEUP: u16 = 5;
const MIX: u16 = 6;
const KEY_HPF: u16 = 7;
const KEY_LISTEN: u16 = 8;

/// Only exactly 0 turns the key high-pass off; any other value filters (the
/// design clamps the corner up to 10 Hz), so no key press is a dead step.
fn hpf_on(hz: f32) -> bool {
    hz > 0.0
}
/// Makeup and mix glide over this long, so edits do not click.
const SMOOTH_S: f32 = 0.005;
/// Detector floor: a silent key reads -120 dB, far below any threshold.
const LEVEL_FLOOR: f32 = 1e-6;

/// The instantaneous-peak detector, gain smoother and key filters.
#[derive(Debug)]
pub struct Compressor {
    sr: f32,
    curve: Curve,
    attack_ms: f32,
    release_ms: f32,
    smoother: GainSmoother,
    makeup_db: Smoothed,
    mix: Smoothed,
    key_hpf_hz: f32,
    hpf: [Biquad; 2],
    key_listen: bool,
    had_key: bool,
    fresh: bool,
    gr_block_db: f32,
}

impl Compressor {
    /// A compressor at its default parameters.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let d = param_descs(EffectKind::Compressor);
        let mut fx = Self {
            sr: sample_rate,
            curve: Curve {
                threshold_db: d[0].default,
                ratio: d[1].default,
                knee_db: d[4].default,
            },
            attack_ms: d[2].default,
            release_ms: d[3].default,
            smoother: GainSmoother::new(d[2].default, d[3].default, sample_rate),
            makeup_db: Smoothed::new(d[5].default, SMOOTH_S, sample_rate),
            mix: Smoothed::new(d[6].default, SMOOTH_S, sample_rate),
            key_hpf_hz: d[7].default,
            hpf: [
                Biquad::new(BiquadCoeffs::IDENTITY),
                Biquad::new(BiquadCoeffs::IDENTITY),
            ],
            key_listen: false,
            had_key: false,
            fresh: true,
            gr_block_db: 0.0,
        };
        fx.design_hpf();
        fx
    }

    fn design_hpf(&mut self) {
        let c = BiquadCoeffs::design(
            BiquadKind::HighPass,
            Band {
                sample_rate: self.sr,
                freq_hz: self.key_hpf_hz,
                q: FRAC_1_SQRT_2,
            },
        );
        for f in &mut self.hpf {
            f.set_coeffs(c);
        }
    }

    /// Retunes the key high-pass. The filters freeze while it is off, so
    /// switching it on starts them from silence, not from stale state.
    fn set_key_hpf(&mut self, hz: f32) {
        if !hpf_on(self.key_hpf_hz) && hpf_on(hz) {
            for f in &mut self.hpf {
                f.reset();
            }
        }
        self.key_hpf_hz = hz;
        self.design_hpf();
    }

    fn set_smoothed(s: &mut Smoothed, v: f32, snap: bool) {
        if snap {
            s.snap(v);
        } else {
            s.set_target(v);
        }
    }

    /// The key sample pair for frame `i`: the routed key, else the own input.
    #[inline]
    fn key_at(&mut self, ctx: &ProcessCtx, own: (f32, f32), i: usize) -> (f32, f32) {
        let (kl, kr) = match ctx.sidechain {
            Some(k) => (sanitize(k.l[i]), sanitize(k.r[i])),
            None => own,
        };
        if hpf_on(self.key_hpf_hz) {
            (self.hpf[0].process(kl), self.hpf[1].process(kr))
        } else {
            (kl, kr)
        }
    }

    /// A key route appeared or vanished: the detector starts clean.
    fn note_route(&mut self, has_key: bool) {
        if has_key == self.had_key {
            return;
        }
        self.had_key = has_key;
        self.smoother.reset();
        for f in &mut self.hpf {
            f.reset();
        }
    }

    /// One output frame from the input pair and its key pair.
    #[inline]
    fn frame(&mut self, input: (f32, f32), key: (f32, f32)) -> (f32, f32) {
        let gr = self.reduction_for(key);
        let makeup_db = self.makeup_db.next_value();
        let mix = self.mix.next_value();
        if self.key_listen {
            return key;
        }
        let g = db_to_gain(makeup_db - gr);
        let wet = |x: f32| x + (x * g - x) * mix;
        (wet(input.0), wet(input.1))
    }

    /// Detector, curve and smoother for one key frame: the reduction in dB.
    #[inline]
    fn reduction_for(&mut self, key: (f32, f32)) -> f32 {
        let lvl = key.0.abs().max(key.1.abs()).max(LEVEL_FLOOR);
        let gr = self
            .smoother
            .step(reduction_db(20.0 * lvl.log10(), self.curve));
        self.gr_block_db = self.gr_block_db.max(gr);
        gr
    }
}

impl Effect for Compressor {
    fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr;
        self.smoother.set_times(self.attack_ms, self.release_ms, sr);
        self.makeup_db.set_time(SMOOTH_S, sr);
        self.mix.set_time(SMOOTH_S, sr);
        self.design_hpf();
        self.reset();
    }

    fn reset(&mut self) {
        self.smoother.reset();
        for f in &mut self.hpf {
            f.reset();
        }
        self.makeup_db.snap(self.makeup_db.target());
        self.mix.snap(self.mix.target());
        self.had_key = false;
        self.fresh = true;
        self.gr_block_db = 0.0;
    }

    fn set_param(&mut self, id: u16, v: f32) {
        let Some(d) = param_descs(EffectKind::Compressor).get(usize::from(id)) else {
            return;
        };
        if v.is_nan() {
            return;
        }
        let v = d.clamp(v);
        match id {
            THRESHOLD => self.curve.threshold_db = v,
            RATIO => self.curve.ratio = v,
            KNEE => self.curve.knee_db = v,
            ATTACK | RELEASE => {
                if id == ATTACK {
                    self.attack_ms = v;
                } else {
                    self.release_ms = v;
                }
                self.smoother
                    .set_times(self.attack_ms, self.release_ms, self.sr);
            }
            MAKEUP => Self::set_smoothed(&mut self.makeup_db, v, self.fresh),
            MIX => Self::set_smoothed(&mut self.mix, v, self.fresh),
            KEY_HPF => self.set_key_hpf(v),
            KEY_LISTEN => self.key_listen = v >= 0.5,
            _ => {}
        }
    }

    fn process(&mut self, buf: &mut StereoBuf, ctx: &ProcessCtx, n: usize) {
        let n = n.min(buf.l.len());
        let has_key = ctx.sidechain.is_some();
        self.note_route(has_key);
        self.fresh = false;
        self.gr_block_db = 0.0;
        for i in 0..n {
            let (l, r) = (sanitize(buf.l[i]), sanitize(buf.r[i]));
            let key = self.key_at(ctx, (l, r), i);
            (buf.l[i], buf.r[i]) = self.frame((l, r), key);
        }
    }

    fn accepts_sidechain(&self) -> bool {
        true
    }

    fn meter(&self) -> Option<f32> {
        Some(self.gr_block_db)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dsp::dynamics::static_out_db;

    const SR: f32 = 48_000.0;

    fn ctx(key: Option<&StereoBuf>) -> ProcessCtx<'_> {
        ProcessCtx {
            sidechain: key,
            bpm: 120.0,
            playing: false,
            clock: Default::default(),
        }
    }

    fn comp(params: &[(u16, f32)]) -> Compressor {
        let mut fx = Compressor::new(SR);
        for &(id, v) in params {
            fx.set_param(id, v);
        }
        fx
    }

    /// Renders mono `input` (both channels) in 64-frame blocks; `key` is an
    /// optional mono key signal of the same length.
    fn render(fx: &mut Compressor, input: &[f32], key: Option<&[f32]>) -> Vec<f32> {
        let mut out = Vec::with_capacity(input.len());
        for (b, chunk) in input.chunks(64).enumerate() {
            let mut buf = StereoBuf::SILENT;
            let mut kb = StereoBuf::SILENT;
            buf.l[..chunk.len()].copy_from_slice(chunk);
            buf.r[..chunk.len()].copy_from_slice(chunk);
            if let Some(k) = key {
                let kc = &k[b * 64..b * 64 + chunk.len()];
                kb.l[..kc.len()].copy_from_slice(kc);
                kb.r[..kc.len()].copy_from_slice(kc);
            }
            let c = ctx(key.map(|_| &kb));
            fx.process(&mut buf, &c, chunk.len());
            out.extend_from_slice(&buf.l[..chunk.len()]);
        }
        out
    }

    fn lin(db: f32) -> f32 {
        10.0f32.powf(db / 20.0)
    }

    fn db(x: f32) -> f32 {
        20.0 * x.abs().log10()
    }

    fn sine(freq_hz: f32, amp: f32, frames: usize) -> Vec<f32> {
        (0..frames)
            .map(|t| {
                let ph = std::f64::consts::TAU * f64::from(freq_hz) * t as f64 / f64::from(SR);
                amp * ph.sin() as f32
            })
            .collect()
    }

    fn settled_gain_db(params: &[(u16, f32)], in_db: f32) -> f32 {
        let mut fx = comp(params);
        let out = render(&mut fx, &vec![lin(in_db); 96_000], None);
        db(*out.last().unwrap()) - in_db
    }

    #[test]
    fn static_curve_matches_formula_at_levels() {
        let cases: [(&[(u16, f32)], Curve); 3] = [
            (
                &[(0, -24.0), (1, 4.0), (4, 12.0)],
                Curve {
                    threshold_db: -24.0,
                    ratio: 4.0,
                    knee_db: 12.0,
                },
            ),
            (
                &[(0, -12.0), (1, 20.0), (4, 0.0)],
                Curve {
                    threshold_db: -12.0,
                    ratio: 20.0,
                    knee_db: 0.0,
                },
            ),
            (
                &[(0, -24.0), (1, 1.0), (4, 12.0)],
                Curve {
                    threshold_db: -24.0,
                    ratio: 1.0,
                    knee_db: 12.0,
                },
            ),
        ];
        for (params, curve) in cases {
            for x in [-60.0, -40.0, -33.0, -30.0, -24.0, -18.0, -12.0, -6.0, 0.0] {
                let got = settled_gain_db(params, x);
                let want = static_out_db(x, curve) - x;
                assert!(
                    (got - want).abs() < 0.01,
                    "{curve:?} x={x}: {got} vs {want}"
                );
            }
        }
    }

    #[test]
    fn static_curve_sine_mean_gr() {
        // Fast attack and slow release make the smoothed reduction follow the
        // peak level; the mean over the settled second must be within 0.5 dB
        // of the static reduction at the peak.
        let mut fx = comp(&[(0, -24.0), (1, 4.0), (2, 0.1), (3, 2000.0), (4, 0.0)]);
        let input = sine(440.0, lin(-6.0), 96_000);
        let out = render(&mut fx, &input, None);
        let (mut sum, mut cnt) = (0.0f32, 0u32);
        for (x, y) in input.iter().zip(&out).skip(48_000) {
            if x.abs() > 0.2 {
                sum += db(*x) - db(*y);
                cnt += 1;
            }
        }
        let mean_gr = sum / cnt as f32;
        let curve = Curve {
            threshold_db: -24.0,
            ratio: 4.0,
            knee_db: 0.0,
        };
        let want = reduction_db(-6.0, curve);
        assert!((mean_gr - want).abs() < 0.5, "{mean_gr} vs {want}");
    }

    #[test]
    fn knee_interior_point_is_between_the_two_lines() {
        // Inside the knee the gain is below the identity line (0 dB) and the
        // local slope of the curve lies between 1/R and 1: that is, the
        // reduction grows by less than the full (1 - 1/R) per dB of input.
        let p = [(0, -24.0), (1, 4.0), (4, 12.0)];
        let g: Vec<f32> = [-27.0, -24.0, -21.0]
            .iter()
            .map(|&x| settled_gain_db(&p, x))
            .collect();
        // (1/R - 1) * (d + W/2)^2 / (2W) at d = -3, 0, 3 (W = 12, R = 4).
        for (got, want) in g.iter().zip([-0.28125, -1.125, -2.53125]) {
            assert!((got - want).abs() < 0.01, "{got} vs {want}");
        }
        assert!(g[0] > g[1] && g[1] > g[2] && g[2] > -3.0 * 0.75 - 0.5);
        for w in g.windows(2) {
            let slope = (w[1] - w[0]) / 3.0 + 1.0; // d(out)/d(in)
            assert!(slope > 0.25 && slope < 1.0, "{slope}");
        }
    }

    #[test]
    fn makeup_adds_after_reduction() {
        let base = [(0, -24.0), (1, 4.0), (4, 0.0)];
        let plain = settled_gain_db(&base, -12.0);
        let mut with = base.to_vec();
        with.push((5, 6.0));
        let boosted = settled_gain_db(&with, -12.0);
        assert!((boosted - plain - 6.0).abs() < 0.01, "{plain} {boosted}");
    }

    #[test]
    fn mix_zero_is_bit_exact_dry_and_mix_half_is_average() {
        let input = sine(220.0, 0.8, 4800);
        let dry = render(&mut comp(&[(6, 0.0)]), &input, None);
        assert_eq!(dry, input);
        let full = render(&mut comp(&[(6, 1.0)]), &input, None);
        let half = render(&mut comp(&[(6, 0.5)]), &input, None);
        for i in 0..input.len() {
            let avg = (full[i] + input[i]) / 2.0;
            assert!((half[i] - avg).abs() < 1e-6, "{i}");
        }
    }

    #[test]
    fn key_step_reaches_90_percent_of_steady_gr_within_3ms() {
        let mut fx = comp(&[(0, -30.0), (1, 10.0), (2, 1.0), (4, 0.0)]);
        let step = 4800;
        let mut key = vec![0.0; step];
        key.extend(vec![lin(-6.0); 4800]);
        let input = vec![0.5; key.len()];
        let out = render(&mut fx, &input, Some(&key));
        let steady = 24.0 * (1.0 - 0.1);
        let hit = (step..out.len())
            .find(|&i| db(0.5) - db(out[i]) >= 0.9 * steady)
            .expect("reaches 90%");
        let ms = (hit - step) as f32 / SR * 1000.0;
        assert!(ms < 3.0, "{ms} ms");
    }

    #[test]
    fn release_returns_to_zero_exactly() {
        let mut fx = comp(&[(0, -30.0), (1, 10.0), (3, 10.0)]);
        let mut key = vec![0.9; 4800];
        key.extend(vec![0.0; 48_000]);
        let input = vec![0.5; key.len()];
        let out = render(&mut fx, &input, Some(&key));
        assert!(out[4700] < 0.45);
        assert!(out[out.len() - 1000..].iter().all(|&y| y == 0.5));
        assert_eq!(fx.meter(), Some(0.0));
    }

    #[test]
    fn silent_key_gives_zero_gr_and_no_fallback() {
        let mut fx = comp(&[(0, -40.0), (1, 20.0)]);
        let input = sine(100.0, 0.9, 4800);
        let out = render(&mut fx, &input, Some(&vec![0.0; 4800]));
        assert_eq!(out, input);
        assert_eq!(fx.meter(), Some(0.0));
    }

    #[test]
    fn unrouted_equals_key_set_to_own_input() {
        let input = sine(330.0, 0.9, 9600);
        let p = [(0, -30.0), (1, 6.0), (7, 100.0)];
        let own = render(&mut comp(&p), &input, None);
        let keyed = render(&mut comp(&p), &input, Some(&input));
        assert_eq!(own, keyed);
    }

    #[test]
    fn key_hpf_off_is_bit_exact() {
        let input = sine(60.0, 0.9, 9600);
        let a = render(&mut comp(&[(0, -30.0), (7, 0.0)]), &input, None);
        let b = render(&mut comp(&[(0, -30.0)]), &input, None);
        // 0 is "off" and the default: the key is never touched.
        assert_eq!(a, b);
    }

    #[test]
    fn any_key_hpf_above_zero_filters() {
        // The first keypress from 0 (10 Hz) and a value under 20 Hz used to
        // do nothing (audit D5).
        let input = sine(60.0, 0.9, 9600);
        let off = render(&mut comp(&[(0, -30.0)]), &input, None);
        for hz in [1.0, 10.0, 19.99, 20.0] {
            let on = render(&mut comp(&[(0, -30.0), (7, hz)]), &input, None);
            assert_ne!(on, off, "{hz} Hz");
        }
    }

    #[test]
    fn key_hpf_attenuation_matches_butterworth() {
        let mut fx = comp(&[(7, 200.0), (8, 1.0)]);
        let out = render(&mut fx, &sine(50.0, 0.5, 48_000), None);
        let peak = out[24_000..].iter().fold(0.0f32, |m, y| m.max(y.abs()));
        let got = db(peak) - db(0.5);
        let want = -10.0 * (1.0 + (200.0f32 / 50.0).powi(4)).log10();
        assert!((got - want).abs() < 0.2, "{got} vs {want}");
    }

    #[test]
    fn key_listen_outputs_filtered_key() {
        let mut fx = comp(&[(8, 1.0), (6, 0.3)]);
        let input = sine(200.0, 0.4, 960);
        let key = sine(900.0, 0.7, 960);
        assert_eq!(render(&mut fx, &input, Some(&key)), key);
        assert!(fx.meter().is_some());
        // Unrouted, the key is the own input.
        let own = render(&mut comp(&[(8, 1.0)]), &input, None);
        assert_eq!(own, input);
    }

    #[test]
    fn route_none_to_some_resets_detector() {
        let mut fx = comp(&[(0, -40.0), (1, 20.0), (3, 2000.0)]);
        let loud = vec![0.9; 9600];
        render(&mut fx, &loud, None);
        assert!(fx.smoother.value() > 10.0);
        let out = render(&mut fx, &vec![0.5; 64], Some(&vec![0.0; 64]));
        assert!(out.iter().all(|&y| y == 0.5));
    }

    #[test]
    fn stereo_link_equal_gain_both_channels() {
        let mut fx = comp(&[(0, -30.0), (1, 8.0)]);
        let mut b = StereoBuf::SILENT;
        let mut last = (0.0, 0.0);
        for _ in 0..200 {
            b.l = [0.8; 64];
            b.r = [0.1; 64];
            fx.process(&mut b, &ctx(None), 64);
            last = (b.l[63], b.r[63]);
        }
        assert!(last.0 < 0.5, "{last:?}");
        assert!((last.0 / 0.8 - last.1 / 0.1).abs() < 1e-6, "{last:?}");
    }

    #[test]
    fn meter_reports_block_max_gr() {
        let mut fx = comp(&[(0, -30.0), (1, 10.0), (4, 0.0)]);
        let mut b = StereoBuf::SILENT;
        b.l = [0.5; 64];
        b.r = [0.5; 64];
        fx.process(&mut b, &ctx(None), 64);
        let m = fx.meter().unwrap();
        let last = db(0.5) - db(b.l[63]);
        assert!(m > 0.0 && (m - last).abs() < 1e-3, "{m} {last}");
        assert_eq!(m, fx.smoother.value());
    }

    #[test]
    fn bypass_compressor_publishes_zero_gr() {
        let mut fx = comp(&[(0, -30.0), (1, 10.0)]);
        render(&mut fx, &vec![0.9; 6400], None);
        assert!(fx.meter().unwrap() > 3.0);
        // The strip parks a bypassed insert with reset().
        fx.reset();
        assert_eq!(fx.meter(), Some(0.0));
    }

    #[test]
    fn nan_and_inf_input_leave_state_finite() {
        let mut fx = comp(&[(0, -30.0), (7, 100.0)]);
        let mut input = sine(100.0, 0.8, 640);
        input[10] = f32::NAN;
        input[20] = f32::INFINITY;
        input[30] = f32::NEG_INFINITY;
        let mut key = input.clone();
        key[40] = f32::NAN;
        let out = render(&mut fx, &input, Some(&key));
        assert!(out.iter().all(|y| y.is_finite()));
        let out = render(&mut fx, &sine(100.0, 0.8, 640), None);
        assert!(out.iter().all(|y| y.is_finite()));
        assert!(fx.meter().unwrap().is_finite());
    }

    #[test]
    fn key_hpf_switched_on_starts_from_clean_state() {
        let loud = sine(100.0, 0.9, 4800);
        let probe = sine(300.0, 0.5, 960);
        let mut used = comp(&[(7, 200.0), (8, 1.0)]);
        render(&mut used, &loud, None);
        // Off, the filters freeze with the loud signal's state in them.
        used.set_param(7, 0.0);
        render(&mut used, &loud[..1000], None);
        used.set_param(7, 200.0);
        let fresh = render(&mut comp(&[(7, 200.0), (8, 1.0)]), &probe, None);
        assert_eq!(render(&mut used, &probe, None), fresh);
    }
}
