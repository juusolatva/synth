use std::f64::consts::TAU;

use super::*;

const SR: f32 = 48_000.0;

/// The alias measurement: samples before the window and in it, the input
/// sine's amplitude, the drive (36 dB) and the top of what counts.
const WARM: usize = 4096;
const WINDOW: usize = 4096;
const AMP: f64 = 0.5;
const DRIVE: f64 = 63.0957;
const TOP_HZ: f64 = 20_000.0;

/// Frequencies of the input, each with the most its aliases may be, in dB
/// below the whole output.
const LIMITS: [(f64, f64); 3] = [(1245.0, -47.0), (2489.0, -44.0), (4978.0, -40.0)];

/// The odd prime bin at or above the one nearest to `hz`, so that no alias
/// falls on a harmonic.
fn bin_for(rate: f32, hz: f64) -> usize {
    let near = (hz * WINDOW as f64 / f64::from(rate)).round() as usize | 1;
    (near..)
        .step_by(2)
        .find(|b| {
            (3..)
                .step_by(2)
                .take_while(|d| d * d <= *b)
                .all(|d| b % d != 0)
        })
        .expect("there is a prime")
}

/// A sine to measure the aliases of.
#[derive(Clone, Copy)]
struct Probe {
    rate: f32,
    bin: usize,
}

impl Probe {
    /// What `shaper` makes of the sine, after the warm-up.
    fn render(self, mut shaper: impl FnMut(f32) -> f32) -> Vec<f32> {
        (0..WARM + WINDOW)
            .map(|i| {
                let phase = TAU * self.bin as f64 * (i % WINDOW) as f64 / WINDOW as f64;
                shaper((AMP * phase.sin()) as f32)
            })
            .skip(WARM)
            .collect()
    }

    /// The energy off the harmonics of the input relative to the whole, both
    /// below [`TOP_HZ`], in dB. By a plain DFT.
    fn alias_db(self, shaper: impl FnMut(f32) -> f32) -> f64 {
        let samples = self.render(shaper);
        let bins = (TOP_HZ * WINDOW as f64 / f64::from(self.rate)) as usize;
        let (mut total, mut alias) = (0.0f64, 0.0f64);
        for k in 1..bins.min(WINDOW / 2) {
            let (step_s, step_c) = (TAU * k as f64 / WINDOW as f64).sin_cos();
            let (mut s, mut c) = (0.0f64, 1.0f64);
            let (mut re, mut im) = (0.0f64, 0.0f64);
            for &x in &samples {
                re += f64::from(x) * c;
                im -= f64::from(x) * s;
                (s, c) = (s * step_c + c * step_s, c * step_c - s * step_s);
            }
            let power = re * re + im * im;
            total += power;
            if k % self.bin != 0 {
                alias += power;
            }
        }
        10.0 * (alias / total).log10()
    }

    /// The shaper as the pedal runs it, without the filters around it.
    fn antialiased(self, kind: PedalKind) -> f64 {
        let mut stage = Stage::new(kind, Factor::of(self.rate));
        let gain = DRIVE * f64::from(kind.voicing().gain);
        self.alias_db(|x| stage.process(x, |v| gain * f64::from(v)).wet)
    }

    /// The curve alone at the sample rate.
    fn naive(self, kind: PedalKind) -> f64 {
        let gain = DRIVE * f64::from(kind.voicing().gain);
        self.alias_db(|x| kind.value(gain * f64::from(x)) as f32)
    }

    /// The curve between the resamplers, without the antialiasing.
    fn oversampled_only(self, kind: PedalKind) -> f64 {
        let factor = Factor::of(self.rate);
        let (mut up, mut down) = (Upsampler::new(factor), Decimator::new(factor));
        let gain = DRIVE * f64::from(kind.voicing().gain);
        self.alias_db(|x| {
            let high = up.process(x);
            down.process(high.map(|v| kind.value(gain * f64::from(v)) as f32))
        })
    }
}

fn check_alias_limits(rate: f32) {
    for (hz, limit_db) in LIMITS {
        let probe = Probe {
            rate,
            bin: bin_for(rate, hz),
        };
        for kind in PedalKind::ALL {
            let got = probe.antialiased(kind);
            let naive = probe.naive(kind);
            assert!(got <= limit_db, "{kind:?} {hz} Hz at {rate}: {got:.1} dB");
            assert!(
                got <= naive - 20.0,
                "{kind:?} {hz} Hz at {rate}: {got:.1} dB, naive {naive:.1} dB"
            );
        }
    }
}

// One test per rate, so that they run side by side.
#[test]
fn alias_limits_at_44100() {
    check_alias_limits(44_100.0);
}

#[test]
fn alias_limits_at_48000() {
    check_alias_limits(48_000.0);
}

#[test]
fn alias_limits_at_96000() {
    check_alias_limits(96_000.0);
}

#[test]
fn alias_limits_at_192000() {
    check_alias_limits(192_000.0);
}

/// The limits need the antialiasing: resampling alone misses them.
#[test]
fn alias_limits_fail_without_adaa() {
    for rate in [48_000.0, 192_000.0] {
        for (hz, limit_db) in &LIMITS[1..] {
            let probe = Probe {
                rate,
                bin: bin_for(rate, *hz),
            };
            for kind in PedalKind::ALL {
                let got = probe.oversampled_only(kind);
                assert!(got > *limit_db, "{kind:?} {hz} Hz at {rate}: {got:.1} dB");
            }
        }
    }
}

#[test]
fn antiderivatives_match_numeric_integrals() {
    const STEP: f64 = 1e-4;
    for kind in PedalKind::ALL {
        assert_eq!(kind.value(0.0), 0.0);
        assert_eq!(kind.integral(0.0), 0.0);
        for side in [1.0, -1.0] {
            let mut sum = 0.0;
            for i in 0..60_000 {
                let (a, b) = (side * STEP * f64::from(i), side * STEP * f64::from(i + 1));
                sum += 0.5 * (kind.value(a) + kind.value(b)) * (b - a);
                let off = (kind.integral(b) - sum).abs();
                assert!(off < 1e-6, "{kind:?} at {b}: off by {off}");
                assert!(kind.value(b).abs() <= 1.0, "{kind:?} at {b}");
                // No jumps.
                assert!((kind.value(b) - kind.value(a)).abs() <= STEP * 1.001);
            }
        }
    }
}

fn sine(amp: f32, hz: f32, n: usize) -> impl Iterator<Item = f32> {
    (0..n).map(move |i| amp * (std::f32::consts::TAU * hz * i as f32 / SR).sin())
}

/// The greatest difference between dry and wet at unity gain for a signal too
/// small to bend the curve, relative to its amplitude.
fn null_error(kind: PedalKind, rate: f32) -> f32 {
    const AMP: f32 = 1e-3;
    let mut stage = Stage::new(kind, Factor::of(rate));
    let worst = sine(AMP, 1000.0, 4800)
        .chain(sine(AMP, 11_000.0, 4800))
        .map(|x| {
            let out = stage.process(x, f64::from);
            (out.dry - out.wet).abs()
        })
        .fold(0.0f32, f32::max);
    worst / AMP
}

/// The fuzz has a gap at 0 and so no small signal to null.
#[test]
fn dry_and_wet_null_on_a_small_signal() {
    for rate in [48_000.0, 96_000.0, 192_000.0] {
        for kind in [PedalKind::Overdrive, PedalKind::Distortion] {
            let error = null_error(kind, rate);
            assert!(error < 1e-5, "{kind:?} at {rate}: {error}");
        }
    }
}

#[test]
fn dry_keeps_the_level_of_the_input() {
    for rate in [48_000.0, 96_000.0, 192_000.0] {
        let mut pedal = Pedal::new(PedalKind::Fuzz, rate);
        let out: Vec<f32> = (0..9600)
            .map(|i| {
                let x = (std::f32::consts::TAU * 1000.0 * i as f32 / rate).sin();
                pedal.process(x, 10.0).dry
            })
            .collect();
        let peak = out[4800..].iter().fold(0.0f32, |m, y| m.max(y.abs()));
        assert!((peak - 1.0).abs() < 0.002, "{rate}: {peak}");
    }
}

#[test]
fn zero_in_gives_zero_out() {
    for kind in PedalKind::ALL {
        for rate in [48_000.0, 96_000.0, 192_000.0] {
            let mut pedal = Pedal::new(kind, rate);
            for _ in 0..1000 {
                let out = pedal.process(0.0, 63.0);
                assert_eq!((out.dry, out.wet), (0.0, 0.0), "{kind:?} at {rate}");
            }
        }
    }
}

#[test]
fn silence_after_a_signal_ends_in_exact_zero() {
    for kind in PedalKind::ALL {
        let mut pedal = Pedal::new(kind, SR);
        for x in sine(0.8, 110.0, 4800) {
            pedal.process(x, 63.0);
        }
        let mut out = PedalOut { dry: 1.0, wet: 1.0 };
        for _ in 0..96_000 {
            out = pedal.process(0.0, 63.0);
            assert!(!out.dry.is_subnormal() && !out.wet.is_subnormal());
        }
        assert_eq!((out.dry, out.wet), (0.0, 0.0), "{kind:?}");
    }
}

/// The asymmetric curves make DC, which the blocker takes away.
#[test]
fn no_dc_is_left_or_builds_up() {
    for kind in PedalKind::ALL {
        let mut pedal = Pedal::new(kind, SR);
        // Whole cycles of 100 Hz in every block of a second.
        let mut second = || {
            let out: Vec<f32> = sine(0.7, 100.0, 48_000)
                .map(|x| pedal.process(x, 16.0).wet)
                .collect();
            let peak = out.iter().fold(0.0f32, |m, y| m.max(y.abs()));
            (out.iter().sum::<f32>() / out.len() as f32, peak)
        };
        let (_, first_peak) = second();
        for _ in 0..3 {
            let (mean, peak) = second();
            assert!(mean.abs() < 1e-3, "{kind:?}: {mean}");
            assert!(peak <= first_peak * 1.001, "{kind:?}: {peak}");
        }
    }
}

#[test]
fn non_finite_and_huge_input_is_safe() {
    let bad = [
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        f32::MAX,
        -f32::MAX,
    ];
    for kind in PedalKind::ALL {
        let mut pedal = Pedal::new(kind, SR);
        for x in bad {
            for gain in [1.0, f32::NAN, f32::INFINITY, f32::MAX] {
                let out = pedal.process(x, gain);
                assert!(out.dry.is_finite() && out.wet.is_finite(), "{kind:?}");
                let out = pedal.process(0.5, gain);
                assert!(out.dry.is_finite() && out.wet.is_finite(), "{kind:?}");
            }
        }
        // And it comes back: the states were not poisoned.
        let after: Vec<PedalOut> = sine(0.5, 440.0, 96_000)
            .map(|x| pedal.process(x, 4.0))
            .collect();
        let last = &after[95_000..];
        assert!(last.iter().any(|o| o.wet.abs() > 0.01), "{kind:?}");
        assert!(last.iter().all(|o| o.dry.abs() < 0.6 && o.wet.abs() < 2.0));
    }
}

#[test]
fn reset_starts_again_bit_for_bit() {
    for kind in PedalKind::ALL {
        let mut pedal = Pedal::new(kind, SR);
        let run = |pedal: &mut Pedal| -> Vec<PedalOut> {
            sine(0.6, 220.0, 500)
                .map(|x| pedal.process(x, 8.0))
                .collect()
        };
        let first = run(&mut pedal);
        pedal.reset();
        assert_eq!(run(&mut pedal), first, "{kind:?}");
    }
}

/// A sine and the drive it goes into a pedal with.
#[derive(Clone, Copy)]
struct Input {
    amp: f32,
    hz: f32,
    gain: f32,
}

/// The amplitude of the sine of the filter checks.
const PROBE_AMP: f32 = 0.05;

const REFERENCE: Input = Input {
    amp: PROBE_AMP,
    hz: 1000.0,
    gain: 1.0,
};

/// The RMS of the wet output, over half a second of `input` after as long
/// again to settle.
fn wet_rms(kind: PedalKind, input: Input) -> f32 {
    let mut pedal = Pedal::new(kind, SR);
    let out: Vec<f32> = sine(input.amp, input.hz, 48_000)
        .map(|x| pedal.process(x, input.gain).wet)
        .skip(24_000)
        .collect();
    (out.iter().map(|y| y * y).sum::<f32>() / out.len() as f32).sqrt()
}

/// How loud the wet output is at `probe` compared with 1 kHz, for a sine that
/// reaches `level` at the shaper before the voicing's filters.
struct Response {
    hz: f32,
    level: f32,
}

impl Response {
    fn of(self, kind: PedalKind) -> f32 {
        let reference = Input {
            gain: self.level / (PROBE_AMP * kind.voicing().gain),
            ..REFERENCE
        };
        let probe = Input {
            hz: self.hz,
            ..reference
        };
        wet_rms(kind, probe) / wet_rms(kind, reference)
    }
}

/// Above the fuzz's gap and, for the others, about where they start to clip.
const HOT: f32 = 1.2;

#[test]
fn drive_gain_reaches_the_shaper() {
    for kind in PedalKind::ALL {
        let at = |gain| wet_rms(kind, Input { gain, ..REFERENCE });
        let (low, high) = (at(1.0), at(10.0));
        assert!(high > 2.0 * low && high > 0.05, "{kind:?}: {low} {high}");
    }
}

/// The dry output is what the resampler makes of the input, not the input:
/// otherwise a mix would comb.
#[test]
fn dry_is_the_resampled_input() {
    for kind in PedalKind::ALL {
        for rate in [48_000.0, 96_000.0] {
            let mut pedal = Pedal::new(kind, rate);
            let mut stage = Stage::new(kind, Factor::of(rate));
            let mut furthest = 0.0f32;
            for (i, x) in sine(0.5, 9000.0, 4800).enumerate() {
                let dry = pedal.process(x, 4.0).dry;
                assert_eq!(dry, stage.process(x, f64::from).dry, "{kind:?} {i}");
                furthest = furthest.max((dry - x).abs());
            }
            assert!(furthest > 0.1, "{kind:?} at {rate}: {furthest}");
        }
    }
}

/// Every pedal takes some of the bass away before the shaper.
#[test]
fn a_high_pass_stands_before_the_shaper() {
    for kind in PedalKind::ALL {
        let low = Response {
            hz: 30.0,
            level: HOT,
        }
        .of(kind);
        assert!(low < 0.75, "{kind:?}: {low}");
    }
}

/// The overdrive lets some of the bass past its high-pass: far more than a
/// high-pass at several hundred Hz alone would leave.
#[test]
fn the_overdrive_bleeds_the_bass_past_its_high_pass() {
    let low = Response {
        hz: 30.0,
        level: 0.1,
    }
    .of(PedalKind::Overdrive);
    assert!(low > 0.1, "{low}");
}

/// Every pedal takes the top away after the shaper.
#[test]
fn a_low_pass_stands_after_the_shaper() {
    for kind in PedalKind::ALL {
        let high = Response {
            hz: 15_000.0,
            level: HOT,
        }
        .of(kind);
        assert!(high < 0.6, "{kind:?}: {high}");
    }
}
