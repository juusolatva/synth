//! The maths of a row that is either off (0) or on a log axis
//! ([`ScaleKind::LogOrOff`](crate::param_list::ScaleKind::LogOrOff)): its
//! steps and its value bar. The clamp rule is
//! `project::patch_param::log_or_off`.

use crate::geom_inst::LAST_BAR_CELL;
use crate::param_list::ParamRow;

/// A value in stored units.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Stored(pub f32);

/// A distance on a log axis.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Octaves(pub f32);

/// Where a value lies on the bar, 0..=1.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BarFill(pub f32);

/// The values such a row takes when on.
#[derive(Debug, Clone, Copy)]
pub(crate) struct OffScale {
    pub floor: f32,
    pub max: f32,
}

/// The share of the bar that the first cell, off, takes: one cell's step.
fn off_share() -> f32 {
    1.0 / f32::from(LAST_BAR_CELL)
}

/// `octaves` rounded to a whole number of the row's fine steps.
pub(crate) fn fine_octaves(row: &ParamRow, octaves: Octaves) -> f32 {
    if row.fine > 0.0 {
        (octaves.0 / row.fine).round() * row.fine
    } else {
        octaves.0
    }
}

impl OffScale {
    /// `by` from `from`, before clamping: up from off goes to `on`, down from
    /// off or from the floor goes to (or stays) off.
    pub(crate) fn stepped(self, from: Stored, by: Octaves, on: f32) -> f32 {
        // A value a rounding error above the floor is at the floor.
        const AT_FLOOR: f32 = 1.0001;
        let Stored(from) = from;
        if from <= 0.0 {
            if by.0 > 0.0 { on } else { 0.0 }
        } else if by.0 < 0.0 && from <= self.floor * AT_FLOOR {
            0.0
        } else {
            from * by.0.exp2()
        }
    }

    /// Empty when off, else the cells after the first are a log axis from the
    /// floor to the maximum.
    pub(crate) fn fill(self, stored: Stored) -> f32 {
        if stored.0.is_nan() || stored.0 <= 0.0 {
            return 0.0;
        }
        let s = off_share();
        let along = (stored.0 / self.floor).ln() / (self.max / self.floor).ln();
        (s + (1.0 - s) * along).clamp(s, 1.0)
    }

    /// The inverse of [`fill`](Self::fill) for a bar that is on, as octaves
    /// above the floor.
    pub(crate) fn octaves_at(self, fill: BarFill) -> Octaves {
        let s = off_share();
        let along = ((fill.0 - s) / (1.0 - s)).max(0.0);
        Octaves((self.max / self.floor).log2() * along)
    }
}
