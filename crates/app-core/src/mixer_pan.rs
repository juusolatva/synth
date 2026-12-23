//! The pan slider's thumb cell, shared by the drawing and (M12b) the mouse.

/// The cell, 0..=10 from the left, of the pan thumb: steps of 0.2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PanThumb(pub u8);

/// Cells from the centre to either end.
const HALF: u8 = 5;

impl PanThumb {
    /// The rightmost cell.
    pub const LAST: u8 = 2 * HALF;

    /// The thumb for a pan of -1..=1. Rounds the distance from the centre, so
    /// L and R of the same amount mirror.
    #[must_use]
    pub fn of(pan: f32) -> Self {
        let pan = pan.clamp(-1.0, 1.0);
        let steps = (pan.abs() * f32::from(HALF)).round() as u8;
        Self(if pan < 0.0 {
            HALF - steps
        } else {
            HALF + steps
        })
    }

    /// The pan at this cell (the inverse of [`PanThumb::of`] for a pointing
    /// device).
    #[must_use]
    pub fn pan(self) -> f32 {
        (f32::from(self.0.min(Self::LAST)) - f32::from(HALF)) / f32::from(HALF)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pan_thumb_mirrors_and_inverts() {
        for n in 0..=40 {
            let pan = n as f32 / 40.0;
            let (l, r) = (PanThumb::of(-pan), PanThumb::of(pan));
            assert_eq!(l.0 + r.0, PanThumb::LAST, "pan {pan}");
        }
        let cells = |p: [f32; 3]| p.map(|p| PanThumb::of(p).0);
        assert_eq!(cells([-1.0, 0.0, 1.0]), [0, 5, 10]);
        assert_eq!(cells([-0.25, 0.2, 0.75]), [4, 6, 9]);
        for cell in 0..=PanThumb::LAST {
            assert_eq!(PanThumb::of(PanThumb(cell).pan()), PanThumb(cell));
        }
    }
}
