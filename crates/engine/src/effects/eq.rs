//! Equaliser insert: high-pass, four bands and low-pass, all RBJ biquads.

use core::f32::consts::FRAC_1_SQRT_2;

use dsp::StereoBuf;
use dsp::biquad::{Band, Biquad, BiquadCoeffs, BiquadKind};
use project::model::EffectKind;

use super::{Effect, ProcessCtx, param_descs};

const PARAMS: usize = 14;
const HP_OFF_HZ: f32 = 20.0;
const LP_OFF_HZ: f32 = 20_000.0;
const BAND_ACTIVE_DB: f32 = 0.01;
const HP: u16 = 0;
const LP: u16 = 1;
const FIRST_BAND: u16 = 2;

/// A parameter id of the EQ (`HP`, `LP` or a band parameter).
#[derive(Debug, Clone, Copy)]
struct ParamIx(u16);

/// A band number, 0 (low shelf) to 3 (high shelf).
#[derive(Debug, Clone, Copy)]
struct BandPos(usize);

/// A stage's coefficients and whether it runs.
#[derive(Debug, Clone, Copy)]
struct Design {
    on: bool,
    coeffs: BiquadCoeffs,
}

/// How a pass filter reads its frequency: the kind, the index into the
/// values and when the filter counts as off.
struct PassFilter {
    kind: BiquadKind,
    value: usize,
    is_on: fn(f32) -> bool,
}

const HIGH_PASS: PassFilter = PassFilter {
    kind: BiquadKind::HighPass,
    value: 0,
    is_on: |hz| hz > HP_OFF_HZ,
};
const LOW_PASS: PassFilter = PassFilter {
    kind: BiquadKind::LowPass,
    value: 1,
    is_on: |hz| hz < LP_OFF_HZ,
};

/// A stereo biquad pair that can be skipped.
#[derive(Debug)]
struct Stage {
    on: bool,
    l: Biquad,
    r: Biquad,
}

impl Stage {
    fn new() -> Self {
        Self {
            on: false,
            l: Biquad::new(BiquadCoeffs::IDENTITY),
            r: Biquad::new(BiquadCoeffs::IDENTITY),
        }
    }

    /// Turns the stage on with `c`, or off (clearing the state).
    fn update(&mut self, design: Design) {
        let Design { on, coeffs: c } = design;
        if !on {
            self.reset();
        }
        self.on = on;
        self.l.set_coeffs(c);
        self.r.set_coeffs(c);
    }

    fn reset(&mut self) {
        self.l.reset();
        self.r.reset();
    }

    /// One stereo sample through the stage. The two channels are independent
    /// recurrences, so they overlap in the CPU pipeline.
    #[inline]
    fn tick(&mut self, l: f32, r: f32) -> (f32, f32) {
        (self.l.process(l), self.r.process(r))
    }
}

/// HP, low shelf, two peaking bands, high shelf, LP. A stage that is flat or
/// "off" is skipped, so a default `Eq` is an exact identity.
#[derive(Debug)]
pub struct Eq {
    sr: f32,
    /// HP, bands 1..4, LP in signal order.
    stages: [Stage; 6],
    values: [f32; PARAMS],
    force_bands: bool,
}

/// Index into `stages` for a parameter id.
fn stage_index(id: ParamIx) -> usize {
    match id.0 {
        HP => 0,
        LP => 5,
        id => 1 + usize::from(id - FIRST_BAND) / 3,
    }
}

fn band_kind(band: BandPos, gain_db: f32) -> BiquadKind {
    match band.0 {
        0 => BiquadKind::LowShelf { gain_db },
        3 => BiquadKind::HighShelf { gain_db },
        _ => BiquadKind::Peaking { gain_db },
    }
}

impl Eq {
    /// A flat EQ (call [`Effect::prepare`] to change the sample rate).
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let d = param_descs(EffectKind::Eq);
        let mut values = [0.0; PARAMS];
        for (v, d) in values.iter_mut().zip(d) {
            *v = d.default;
        }
        let mut eq = Self {
            sr: sample_rate,
            stages: std::array::from_fn(|_| Stage::new()),
            values,
            force_bands: false,
        };
        eq.redesign_all();
        eq
    }

    /// Test hook: run the four bands even at 0 dB.
    #[doc(hidden)]
    pub fn force_all_bands_active(&mut self) {
        self.force_bands = true;
        self.redesign_all();
    }

    fn redesign_all(&mut self) {
        for id in [
            HP,
            LP,
            FIRST_BAND,
            FIRST_BAND + 3,
            FIRST_BAND + 6,
            FIRST_BAND + 9,
        ] {
            self.redesign(ParamIx(id));
        }
    }

    fn redesign(&mut self, id: ParamIx) {
        let idx = stage_index(id);
        let design = match id.0 {
            HP => self.pass_filter(&HIGH_PASS),
            LP => self.pass_filter(&LOW_PASS),
            _ => self.band(BandPos(idx - 1)),
        };
        self.stages[idx].update(design);
    }

    fn pass_filter(&self, filter: &PassFilter) -> Design {
        let hz = self.values[filter.value];
        Design {
            on: (filter.is_on)(hz),
            coeffs: BiquadCoeffs::design(
                filter.kind,
                Band {
                    sample_rate: self.sr,
                    freq_hz: hz,
                    q: FRAC_1_SQRT_2,
                },
            ),
        }
    }

    fn band(&self, band: BandPos) -> Design {
        let base = usize::from(FIRST_BAND) + band.0 * 3;
        let (hz, gain_db, q) = (
            self.values[base],
            self.values[base + 1],
            self.values[base + 2],
        );
        Design {
            on: self.force_bands || gain_db.abs() >= BAND_ACTIVE_DB,
            coeffs: BiquadCoeffs::design(
                band_kind(band, gain_db),
                Band {
                    sample_rate: self.sr,
                    freq_hz: hz,
                    q,
                },
            ),
        }
    }
}

impl Effect for Eq {
    fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr;
        self.redesign_all();
    }

    fn reset(&mut self) {
        for s in &mut self.stages {
            s.reset();
        }
    }

    fn set_param(&mut self, id: u16, v: f32) {
        let Some(d) = param_descs(EffectKind::Eq).get(usize::from(id)) else {
            return;
        };
        if v.is_nan() {
            return;
        }
        self.values[usize::from(id)] = d.clamp(v);
        self.redesign(ParamIx(id));
    }

    fn process(&mut self, buf: &mut StereoBuf, _ctx: &ProcessCtx, n: usize) {
        let n = n.min(buf.l.len());
        // Sample-major: every sample goes through all active stages before
        // the next one starts, so the per-stage recurrences of consecutive
        // samples overlap instead of running one long dependency chain each.
        // Each channel and stage sees the same inputs in the same order as a
        // stage-major pass, so the result is bit-identical.
        for (l, r) in buf.l[..n].iter_mut().zip(&mut buf.r[..n]) {
            let mut frame = (*l, *r);
            for s in self.stages.iter_mut().filter(|s| s.on) {
                frame = s.tick(frame.0, frame.1);
            }
            (*l, *r) = frame;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use dsp::biquad::Probe;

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

    /// Noise amplitude of every test signal.
    const AMP: f32 = 0.5;

    struct Noise(u32);

    impl Noise {
        fn next(&mut self) -> f32 {
            self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            ((self.0 >> 8) as f32 / 8_388_608.0 - 1.0) * AMP
        }
    }

    fn noise_block(n: &mut Noise) -> StereoBuf {
        let mut b = StereoBuf::SILENT;
        for i in 0..64 {
            b.l[i] = n.next();
            b.r[i] = n.next();
        }
        b
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    fn set(eq: &mut Eq, pairs: &[(&str, f32)]) {
        for (k, v) in pairs {
            let id = super::super::param_index(EffectKind::Eq, k).unwrap();
            eq.set_param(id, *v);
        }
    }

    /// Runs `length` of noise through `eq`; returns (input, output) left channels.
    fn run_noise(eq: &mut Eq, length: Duration) -> (Vec<f32>, Vec<f32>) {
        let mut n = Noise(7);
        let (mut inp, mut out) = (Vec::new(), Vec::new());
        for _ in 0..(length.as_secs_f32() * SR / 64.0) as usize {
            let mut b = noise_block(&mut n);
            inp.extend_from_slice(&b.l);
            eq.process(&mut b, &ctx(), 64);
            out.extend_from_slice(&b.l);
        }
        (inp, out)
    }

    fn error_rms_ratio(inp: &[f32], out: &[f32]) -> f64 {
        let err: Vec<f32> = inp.iter().zip(out).map(|(a, b)| a - b).collect();
        rms(&err) / rms(inp)
    }

    #[test]
    fn default_eq_is_exact_identity() {
        let mut eq = Eq::new(SR);
        let (inp, out) = run_noise(&mut eq, Duration::from_secs(1));
        assert_eq!(inp, out);
    }

    #[test]
    fn zero_db_biquads_null_below_minus_120_db() {
        let mut eq = Eq::new(SR);
        eq.force_all_bands_active();
        let (inp, out) = run_noise(&mut eq, Duration::from_secs(10));
        assert!(out.iter().all(|x| x.is_finite()));
        assert!(error_rms_ratio(&inp, &out) < 1e-6);
    }

    /// Independent f64 direct-form-I cascade.
    fn reference(inp: &[f32], cs: &[BiquadCoeffs]) -> Vec<f64> {
        let mut x: Vec<f64> = inp.iter().map(|v| f64::from(*v)).collect();
        for c in cs {
            let (mut x1, mut x2, mut y1, mut y2) = (0.0, 0.0, 0.0, 0.0);
            for s in &mut x {
                let y = c.b0 * *s + c.b1 * x1 + c.b2 * x2 - c.a1 * y1 - c.a2 * y2;
                (x2, x1, y2, y1) = (x1, *s, y1, y);
                *s = y;
            }
        }
        x
    }

    #[test]
    fn small_gain_matches_f64_reference() {
        let mut eq = Eq::new(SR);
        for b in 1..=4 {
            set(&mut eq, &[(&format!("b{b}_gain_db"), 0.011)]);
        }
        let (inp, out) = run_noise(&mut eq, Duration::from_secs(2));
        let kinds = [(0, 100.0), (1, 400.0), (2, 2500.0), (3, 8000.0)];
        let cs: Vec<BiquadCoeffs> = kinds
            .iter()
            .map(|(band, hz)| {
                BiquadCoeffs::design(
                    band_kind(BandPos(*band), 0.011),
                    Band {
                        sample_rate: SR,
                        freq_hz: *hz,
                        q: FRAC_1_SQRT_2,
                    },
                )
            })
            .collect();
        let want = reference(&inp, &cs);
        let err: f64 = want
            .iter()
            .zip(&out)
            .map(|(w, o)| (w - f64::from(*o)).powi(2))
            .sum();
        let sig: f64 = want.iter().map(|w| w * w).sum();
        assert!((err / sig).sqrt() < 1e-6);
        for i in 0..20 {
            let f = 40.0 * 1.35f32.powi(i);
            let mag: f64 = cs
                .iter()
                .map(|c| {
                    c.magnitude_at(Probe {
                        sample_rate: SR,
                        freq_hz: f,
                    })
                })
                .product();
            assert!((20.0 * mag.log10()).abs() < 0.011 * 4.0 + 1e-9, "{f}");
        }
    }

    /// Steady-state amplitude of a sine through `eq`.
    fn measured_gain(eq: &mut Eq, freq_hz: f32) -> f64 {
        let mut peak = 0.0f32;
        let mut t = 0u64;
        for block in 0..400 {
            let mut b = StereoBuf::SILENT;
            for i in 0..64 {
                let ph = std::f64::consts::TAU * f64::from(freq_hz) * t as f64 / f64::from(SR);
                b.l[i] = ph.sin() as f32;
                b.r[i] = b.l[i];
                t += 1;
            }
            eq.process(&mut b, &ctx(), 64);
            if block >= 300 {
                peak = b.l.iter().fold(peak, |m, x| m.max(x.abs()));
            }
        }
        f64::from(peak)
    }

    fn assert_matches_design(setup: &[(&str, f32)], kind: BiquadKind, band: Band) {
        let c = BiquadCoeffs::design(kind, band);
        for i in 0..20 {
            let f = 60.0 * 1.28f32.powi(i);
            let mut eq = Eq::new(SR);
            set(&mut eq, setup);
            let got = 20.0 * measured_gain(&mut eq, f).log10();
            let want = 20.0
                * c.magnitude_at(Probe {
                    sample_rate: SR,
                    freq_hz: f,
                })
                .log10();
            assert!(
                (got - want).abs() < 0.05,
                "{kind:?} {f} Hz: {got} vs {want}"
            );
        }
    }

    #[test]
    fn measured_magnitude_matches_design_for_every_stage() {
        let band = |freq_hz, q| Band {
            sample_rate: SR,
            freq_hz,
            q,
        };
        let q = FRAC_1_SQRT_2;
        let hp = [("hp_hz", 800.0)];
        assert_matches_design(&hp, BiquadKind::HighPass, band(800.0, q));
        let lp = [("lp_hz", 3000.0)];
        assert_matches_design(&lp, BiquadKind::LowPass, band(3000.0, q));
        let b1 = [("b1_hz", 200.0), ("b1_gain_db", 6.0), ("b1_q", 1.0)];
        assert_matches_design(&b1, BiquadKind::LowShelf { gain_db: 6.0 }, band(200.0, 1.0));
        let b2 = [("b2_hz", 700.0), ("b2_gain_db", -9.0), ("b2_q", 2.0)];
        assert_matches_design(&b2, BiquadKind::Peaking { gain_db: -9.0 }, band(700.0, 2.0));
        let b3 = [("b3_hz", 3000.0), ("b3_gain_db", 5.0)];
        assert_matches_design(&b3, BiquadKind::Peaking { gain_db: 5.0 }, band(3000.0, q));
        let b4 = [("b4_hz", 6000.0), ("b4_gain_db", -7.0)];
        assert_matches_design(
            &b4,
            BiquadKind::HighShelf { gain_db: -7.0 },
            band(6000.0, q),
        );
    }

    #[test]
    fn plan_example_hp_150_and_3k_boost() {
        let mut eq = Eq::new(SR);
        set(
            &mut eq,
            &[("hp_hz", 150.0), ("b3_hz", 3000.0), ("b3_gain_db", 2.0)],
        );
        let g = |eq: &mut Eq, f| 20.0 * measured_gain(eq, f).log10();
        assert!(g(&mut eq, 30.0) < -20.0);
        assert!((g(&mut eq, 3000.0) - 2.0).abs() < 0.2);
    }

    #[test]
    fn reset_clears_state() {
        let mut eq = Eq::new(SR);
        set(&mut eq, &[("hp_hz", 500.0), ("b2_gain_db", 6.0)]);
        let mut loud = StereoBuf::SILENT;
        loud.l = [1.0; 64];
        loud.r = [1.0; 64];
        eq.process(&mut loud, &ctx(), 64);
        eq.reset();
        let mut silent = StereoBuf::SILENT;
        eq.process(&mut silent, &ctx(), 64);
        assert_eq!(silent, StereoBuf::SILENT);
    }

    #[test]
    fn turning_a_stage_off_clears_its_state() {
        let mut eq = Eq::new(SR);
        set(&mut eq, &[("b2_gain_db", 12.0)]);
        let mut loud = StereoBuf::SILENT;
        loud.l = [1.0; 64];
        eq.process(&mut loud, &ctx(), 64);
        set(&mut eq, &[("b2_gain_db", 0.0)]);
        set(&mut eq, &[("b2_gain_db", 12.0)]);
        let mut silent = StereoBuf::SILENT;
        eq.process(&mut silent, &ctx(), 64);
        assert_eq!(silent, StereoBuf::SILENT);
    }

    #[test]
    fn pass_filters_are_off_only_at_the_ends_of_their_range() {
        // At 96 kHz 19.8 kHz is a usable low-pass, and 20.2 Hz a usable
        // high-pass; both used to count as "off" (audit B3).
        let nyquist_tone = || {
            let mut b = StereoBuf::SILENT;
            for (i, x) in b.l.iter_mut().enumerate() {
                *x = if i % 2 == 0 { 1.0 } else { -1.0 };
            }
            b.r = b.l;
            b
        };
        let mut eq = Eq::new(96_000.0);
        let mut b = nyquist_tone();
        eq.process(&mut b, &ctx(), 64);
        assert_eq!(b, nyquist_tone(), "ends of the range: identity");
        set(&mut eq, &[("lp_hz", 19_800.0)]);
        let mut b = nyquist_tone();
        for _ in 0..8 {
            b = nyquist_tone();
            eq.process(&mut b, &ctx(), 64);
        }
        assert!(b.l[63].abs() < 0.5, "19.8 kHz low-pass runs: {}", b.l[63]);

        let mut eq = Eq::new(96_000.0);
        set(&mut eq, &[("hp_hz", 20.2)]);
        let mut b = StereoBuf::SILENT;
        b.l = [1.0; 64];
        eq.process(&mut b, &ctx(), 64);
        assert!(b.l[0] != 1.0 || b.l[63] != 1.0, "20.2 Hz high-pass runs");
    }

    #[test]
    fn extreme_params_never_produce_nan() {
        for extreme in [
            f32::MIN,
            f32::MAX,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
        ] {
            let mut eq = Eq::new(SR);
            for id in 0..PARAMS as u16 {
                eq.set_param(id, extreme);
            }
            let (_, out) = run_noise(&mut eq, Duration::from_secs(10));
            assert!(out.iter().all(|x| x.is_finite()), "{extreme}");
        }
        let mut eq = Eq::new(SR);
        for (id, d) in param_descs(EffectKind::Eq).iter().enumerate() {
            eq.set_param(id as u16, d.min);
        }
        let (_, out) = run_noise(&mut eq, Duration::from_secs(10));
        assert!(out.iter().all(|x| x.is_finite()));
    }

    /// The sample-major `process` equals running each stage over the whole
    /// block in turn (the order the audio went through before the change).
    #[test]
    fn sample_major_matches_stage_major_bit_for_bit() {
        let mut eq = Eq::new(SR);
        for (id, v) in [(0, 120.0), (1, 12_000.0), (3, 3.0), (6, -3.0), (9, 2.0)] {
            eq.set_param(id, v);
        }
        let mut reference = Eq::new(SR);
        for (id, v) in [(0, 120.0), (1, 12_000.0), (3, 3.0), (6, -3.0), (9, 2.0)] {
            reference.set_param(id, v);
        }
        let mut n = Noise(7);
        for _ in 0..20 {
            let mut a = noise_block(&mut n);
            let mut b = a;
            eq.process(&mut a, &ctx(), 64);
            for s in reference.stages.iter_mut().filter(|s| s.on) {
                for x in &mut b.l[..64] {
                    *x = s.l.process(*x);
                }
                for x in &mut b.r[..64] {
                    *x = s.r.process(*x);
                }
            }
            assert_eq!((a.l, a.r), (b.l, b.r));
        }
    }
}
