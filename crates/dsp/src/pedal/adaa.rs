//! First-order antiderivative antialiasing: instead of the curve at each
//! sample, its mean over the straight line from the sample before, which is
//! `(F(u) - F(u1)) / (u - u1)`. It delays by half a sample.

use super::shaper::Curve;

/// Below this step the difference quotient loses its precision and the curve
/// is read at the middle instead.
const MIN_STEP: f64 = 1e-6;

/// The previous input of both channels and its integral. The signal and the bias are kept
/// apart, so that a bias that moves does not make a step of a signal that does
/// not.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Adaa {
    s1: [f64; 2],
    u1: [f64; 2],
    f1: [f64; 2],
}

impl Adaa {
    /// As after a long silence at `bias`.
    pub(super) fn settle(&mut self, bias: f64, curve: Curve) {
        self.s1 = [0.0; 2];
        self.retune(bias, curve);
    }

    /// Takes the last input again at the new bias and curve. To be called when
    /// either has changed: the difference of two curves' integrals over a
    /// small step would be a spike.
    #[inline]
    pub(super) fn retune(&mut self, bias: f64, curve: Curve) {
        self.u1 = self.s1.map(|s| s + bias);
        self.f1 = curve.integrals(self.u1);
    }

    /// The curve's mean from the last `signal + bias` to this one, for both
    /// channels. All must be finite.
    #[inline]
    pub(super) fn process(&mut self, signal: [f64; 2], bias: f64, curve: Curve) -> [f64; 2] {
        let u = [signal[0] + bias, signal[1] + bias];
        let f = curve.integrals(u);
        let step = [u[0] - self.u1[0], u[1] - self.u1[1]];
        let mut y = [(f[0] - self.f1[0]) / step[0], (f[1] - self.f1[1]) / step[1]];
        for ch in 0..2 {
            if step[ch].abs() < MIN_STEP {
                y[ch] = curve.value(0.5 * (u[ch] + self.u1[ch]));
            }
        }
        self.s1 = signal;
        self.u1 = u;
        self.f1 = f;
        y
    }
}
