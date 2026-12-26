//! The three transfer curves and their antiderivatives. Each curve is 0 at 0,
//! bounded by 1 and uses only `+ - * /` and `sqrt`.

use super::voicing::{FUZZ_BOTTOM, FUZZ_TOP, HARD_KNEE, SOFT_NEG_KNEE};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum Curve {
    /// `u / sqrt(1 + (u/k)^2)`, with its own `k` on each side.
    Soft,
    /// Linear, a quadratic knee, then 1.
    Hard,
    /// Nothing up to `gap`, then linear up to a rail of its own on each side.
    Fuzz { gap: f32 },
}

impl Curve {
    /// The curve at `u`.
    #[inline]
    pub(super) fn value(self, u: f64) -> f64 {
        match self {
            Self::Soft => {
                let k = soft_knee(u);
                let v = u / k;
                k * v / (1.0 + v * v).sqrt()
            }
            Self::Hard => hard(u.abs()).copysign(u),
            Self::Fuzz { gap } => (u.abs() - f64::from(gap))
                .clamp(0.0, fuzz_rail(u))
                .copysign(u),
        }
    }

    /// The integral of the curve from 0 to `u`.
    #[inline]
    pub(super) fn integral(self, u: f64) -> f64 {
        match self {
            Self::Soft => {
                let k = soft_knee(u);
                let v = u / k;
                k * k * ((1.0 + v * v).sqrt() - 1.0)
            }
            Self::Hard => hard_integral(u.abs()),
            Self::Fuzz { gap } => {
                let top = fuzz_rail(u);
                let s = (u.abs() - f64::from(gap)).max(0.0);
                if s <= top {
                    0.5 * s * s
                } else {
                    top * s - 0.5 * top * top
                }
            }
        }
    }
}

impl Curve {
    /// [`Curve::integral`] of two channels. The curve is looked at once, so
    /// that the soft one's roots are taken side by side.
    #[inline]
    pub(super) fn integrals(self, u: [f64; 2]) -> [f64; 2] {
        match self {
            Self::Soft => {
                let k = u.map(soft_knee);
                let v = [u[0] / k[0], u[1] / k[1]];
                let root = [(1.0 + v[0] * v[0]).sqrt(), (1.0 + v[1] * v[1]).sqrt()];
                [k[0] * k[0] * (root[0] - 1.0), k[1] * k[1] * (root[1] - 1.0)]
            }
            Self::Hard | Self::Fuzz { .. } => u.map(|u| self.integral(u)),
        }
    }
}

/// The slope at 0 is 1 on both sides.
#[inline]
fn soft_knee(u: f64) -> f64 {
    if u >= 0.0 { 1.0 } else { SOFT_NEG_KNEE }
}

/// For `a >= 0`.
#[inline]
fn hard(a: f64) -> f64 {
    const W: f64 = HARD_KNEE;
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
    const W: f64 = HARD_KNEE;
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
