use std::f64::consts::TAU;

use super::adaa::Adaa;
use super::shaper::Curve;
use super::*;
use crate::oversample::MAX_FACTOR;

mod alias;
mod amps;
mod safety;
mod voiced;

const SR: f32 = 48_000.0;

/// What comes out of a pedal that gets the same signal on both channels.
#[derive(Debug, Clone, Copy, PartialEq)]
struct One {
    dry: f32,
    wet: f32,
}

fn mono([l, r]: Stereo) -> f32 {
    assert_eq!(l.to_bits(), r.to_bits(), "the channels differ");
    l
}

impl Pedal {
    /// One channel.
    fn one(&mut self, x: f32, drive_db: f32) -> One {
        let out = self.process([x, x], drive_db);
        One {
            dry: mono(out.dry),
            wet: mono(out.wet),
        }
    }
}

impl Amp {
    /// One channel.
    pub(crate) fn one(&mut self, x: f32) -> f32 {
        mono(self.process([x, x]))
    }
}

impl Adaa {
    /// One channel.
    fn one(&mut self, signal: f64, bias: f64, curve: Curve) -> f64 {
        self.process([signal; 2], bias, curve)[0]
    }
}

const RATES: [f32; 3] = [48_000.0, 96_000.0, 192_000.0];

/// Two signals that have nothing in common.
fn two_signals() -> impl Iterator<Item = Stereo> {
    let right = sine(0.05, 1234.0, 3000).map(|x| x + 0.01);
    sine(0.3, 220.0, 3000).zip(right).map(|(l, r)| [l, r])
}

fn assert_channels_apart(kind: PedalKind, rate: f32) {
    let mut pedals = [(); 3].map(|()| Pedal::new(kind, rate));
    let [both, left, right] = &mut pedals;
    for (i, x) in two_signals().enumerate() {
        // The Drive moves too.
        let drive = 6.0 + (i / 500) as f32 * 5.0;
        let out = both.process(x, drive);
        let (l, r) = (left.one(x[0], drive), right.one(x[1], drive));
        assert_eq!(out.wet, [l.wet, r.wet], "{kind:?} at {rate}, {i}");
        assert_eq!(out.dry, [l.dry, r.dry], "{kind:?} at {rate}, {i}");
    }
}

/// A channel of a pedal sounds as it does alone, whatever the other one plays,
/// and the two are not swapped.
#[test]
fn the_channels_of_a_pedal_do_not_touch_each_other() {
    for kind in PedalKind::ALL {
        RATES
            .iter()
            .for_each(|&rate| assert_channels_apart(kind, rate));
    }
}

#[test]
fn the_channels_of_an_amp_do_not_touch_each_other() {
    for kind in AmpKind::ALL {
        let mut amps = [(); 3].map(|()| Amp::new(kind, SR));
        let [both, left, right] = &mut amps;
        for x in two_signals() {
            assert_eq!(
                both.process(x),
                [left.one(x[0]), right.one(x[1])],
                "{kind:?}"
            );
        }
    }
}

fn sine(amp: f32, hz: f32, n: usize) -> impl Iterator<Item = f32> {
    (0..n).map(move |i| amp * (std::f32::consts::TAU * hz * i as f32 / SR).sin())
}

/// The peak amplitude of a sine at `level_db`, dBFS RMS.
fn amplitude(level_db: f32) -> f32 {
    10f32.powf(level_db / 20.0) * std::f32::consts::SQRT_2
}

#[test]
fn antiderivatives_match_numeric_integrals() {
    const STEP: f64 = 1e-4;
    let fuzz = [0.02, 0.12, 0.5, 1.17].map(|gap| Curve::Fuzz { gap });
    for curve in [Curve::Soft, Curve::Hard].into_iter().chain(fuzz) {
        assert_eq!(curve.value(0.0), 0.0);
        assert_eq!(curve.integral(0.0), 0.0);
        for side in [1.0, -1.0] {
            let mut sum = 0.0;
            for i in 0..60_000 {
                let (a, b) = (side * STEP * f64::from(i), side * STEP * f64::from(i + 1));
                sum += 0.5 * (curve.value(a) + curve.value(b)) * (b - a);
                let off = (curve.integral(b) - sum).abs();
                assert!(off < 1e-6, "{curve:?} at {b}: off by {off}");
                assert!(curve.value(b).abs() <= 1.0, "{curve:?} at {b}");
                // No jumps.
                assert!((curve.value(b) - curve.value(a)).abs() <= STEP * 1.001);
            }
        }
    }
}
