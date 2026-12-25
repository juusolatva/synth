//! The three transfer curves and their antiderivatives. Each curve is 0 at 0,
//! bounded by 1 and uses only `+ - * /` and `sqrt`.

use super::PedalKind;
use super::voicing::{DISTORTION_KNEE, FUZZ_BOTTOM, FUZZ_GAP, FUZZ_TOP, OVERDRIVE_NEG_KNEE};

impl PedalKind {
    /// The curve at `u`.
    #[inline]
    pub(super) fn value(self, u: f64) -> f64 {
        match self {
            Self::Overdrive => {
                let v = u / soft_knee(u);
                soft_knee(u) * v / (1.0 + v * v).sqrt()
            }
            Self::Distortion => hard(u.abs()).copysign(u),
            Self::Fuzz => (u.abs() - FUZZ_GAP).clamp(0.0, fuzz_rail(u)).copysign(u),
        }
    }

    /// The integral of the curve from 0 to `u`.
    #[inline]
    pub(super) fn integral(self, u: f64) -> f64 {
        match self {
            Self::Overdrive => {
                let k = soft_knee(u);
                let v = u / k;
                k * k * ((1.0 + v * v).sqrt() - 1.0)
            }
            Self::Distortion => hard_integral(u.abs()),
            Self::Fuzz => {
                let top = fuzz_rail(u);
                let s = (u.abs() - FUZZ_GAP).max(0.0);
                if s <= top {
                    0.5 * s * s
                } else {
                    top * s - 0.5 * top * top
                }
            }
        }
    }
}

/// Overdrive: `u / sqrt(1 + (u/k)^2)`, with its own `k` on each side. The
/// slope at 0 is 1 on both.
#[inline]
fn soft_knee(u: f64) -> f64 {
    if u >= 0.0 { 1.0 } else { OVERDRIVE_NEG_KNEE }
}

/// Distortion, for `a >= 0`: linear, a quadratic knee, then 1.
#[inline]
fn hard(a: f64) -> f64 {
    const W: f64 = DISTORTION_KNEE;
    if a <= 1.0 - W {
        a
    } else if a < 1.0 + W {
        let d = a - 1.0 + W;
        a - d * d / (4.0 * W)
    } else {
        1.0
    }
}

#[inline]
fn hard_integral(a: f64) -> f64 {
    const W: f64 = DISTORTION_KNEE;
    if a <= 1.0 - W {
        0.5 * a * a
    } else if a < 1.0 + W {
        let d = a - 1.0 + W;
        0.5 * a * a - d * d * d / (12.0 * W)
    } else {
        0.5 * (1.0 + W) * (1.0 + W) - 2.0 * W * W / 3.0 + (a - 1.0 - W)
    }
}

#[inline]
fn fuzz_rail(u: f64) -> f64 {
    if u >= 0.0 { FUZZ_TOP } else { FUZZ_BOTTOM }
}
