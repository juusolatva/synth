//! First-order antiderivative antialiasing: instead of the curve at each
//! sample, its mean over the straight line from the sample before, which is
//! `(F(u) - F(u1)) / (u - u1)`. It delays by half a sample.

use super::shaper::Curve;

/// Below this step the difference quotient loses its precision and the curve
/// is read at the middle instead.
const MIN_STEP: f64 = 1e-6;

/// The previous input and its integral. The signal and the bias are kept
/// apart, so that a bias that moves does not make a step of a signal that does
/// not.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Adaa {
    s1: f64,
    u1: f64,
    f1: f64,
}

impl Adaa {
    /// As after a long silence at `bias`.
    pub(super) fn settle(&mut self, bias: f64, curve: Curve) {
        self.s1 = 0.0;
        self.retune(bias, curve);
    }

    /// Takes the last input again at the new bias and curve. To be called when
    /// either has changed: the difference of two curves' integrals over a
    /// small step would be a spike.
    #[inline]
    pub(super) fn retune(&mut self, bias: f64, curve: Curve) {
        self.u1 = self.s1 + bias;
        self.f1 = curve.integral(self.u1);
    }

    /// The curve's mean from the last `signal + bias` to this one. Both must
    /// be finite.
    #[inline]
    pub(super) fn process(&mut self, signal: f64, bias: f64, curve: Curve) -> f64 {
        let u = signal + bias;
        let f = curve.integral(u);
        let step = u - self.u1;
        let y = if step.abs() < MIN_STEP {
            curve.value(0.5 * (u + self.u1))
        } else {
            (f - self.f1) / step
        };
        self.s1 = signal;
        self.u1 = u;
        self.f1 = f;
        y
    }
}
