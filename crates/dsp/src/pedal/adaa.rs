//! First-order antiderivative antialiasing: instead of the curve at each
//! sample, its mean over the straight line from the sample before, which is
//! `(F(u) - F(u1)) / (u - u1)`. It delays by half a sample.

use super::PedalKind;

/// Below this step the difference quotient loses its precision and the curve
/// is read at the middle instead.
const MIN_STEP: f64 = 1e-6;

/// The previous input and its integral. Every curve's integral is 0 at 0, so
/// the default is the state after silence.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Adaa {
    u1: f64,
    f1: f64,
}

impl Adaa {
    /// `u` must be finite.
    #[inline]
    pub(super) fn process(&mut self, u: f64, kind: PedalKind) -> f32 {
        let f = kind.integral(u);
        let step = u - self.u1;
        let y = if step.abs() < MIN_STEP {
            kind.value(0.5 * (u + self.u1))
        } else {
            (f - self.f1) / step
        };
        self.u1 = u;
        self.f1 = f;
        y as f32
    }

    pub(super) fn reset(&mut self) {
        *self = Self::default();
    }
}
