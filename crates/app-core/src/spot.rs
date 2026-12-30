//! Where a pointer is, finer than a cell (PLAN.md 6.8).
//!
//! A window says where in its cell the pointer is; a terminal cannot. The
//! gestures have a rule for each: with cells alone the end rows of a fader mean
//! the ends of its scale and the cell of its cap means "unchanged", and with a
//! place in the cell values and times follow the pointer itself. Everything
//! here is in units of 1/256 of a cell, so that positions stay integers.

use project::timing::Tick;

use crate::geom::CellRect;
use crate::pointer::Pointer;

/// Units of one cell, across or down.
pub(crate) const UNITS: i64 = 256;
/// How far from its press a pointer may be and still be a click: half a column
/// or a quarter of a row, which is about as many points either way.
const CLICK_REACH: (i64, i64) = (UNITS / 2, UNITS / 4);
/// The widest zone at the end of a note or a clip that resizes it.
const END_ZONE: i64 = UNITS * 3 / 4;

/// Where in its cell a pointer is, from the top left corner, in 1/256.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Within {
    pub x: u8,
    pub y: u8,
}

/// A cell and, from a window, the place in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    pub col: u16,
    pub row: u16,
    pub within: Option<Within>,
}

impl From<(u16, u16)> for Spot {
    fn from((col, row): (u16, u16)) -> Self {
        let within = None;
        Self { col, row, within }
    }
}

impl From<Pointer> for Spot {
    fn from(pointer: Pointer) -> Self {
        Self {
            col: pointer.col,
            row: pointer.row,
            within: pointer.within,
        }
    }
}

impl Spot {
    pub(crate) fn cell(self) -> (u16, u16) {
        (self.col, self.row)
    }

    /// Units from the left edge of the grid, if they are known.
    pub(crate) fn x(self) -> Option<i64> {
        let within = self.within?;
        Some(i64::from(self.col) * UNITS + i64::from(within.x))
    }

    /// Units from the top edge of the grid, if they are known.
    pub(crate) fn y(self) -> Option<i64> {
        let within = self.within?;
        Some(i64::from(self.row) * UNITS + i64::from(within.y))
    }

    /// Whether this is too far from `press` to be the same click: another cell,
    /// or [`CLICK_REACH`] where the places are known.
    pub(crate) fn left(self, press: Self) -> bool {
        let far = |a: Option<i64>, b: Option<i64>, reach| Some((a? - b?).abs() >= reach);
        let (reach_x, reach_y) = CLICK_REACH;
        far(self.x(), press.x(), reach_x)
            .zip(far(self.y(), press.y(), reach_y))
            .map_or(self.cell() != press.cell(), |(x, y)| x || y)
    }
}

/// The time columns a drag works on, frozen at its press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TimeCols {
    pub cells: CellRect,
    pub ticks_per_col: Tick,
}

impl TimeCols {
    /// How far in time the pointer went from `press` to `to`, both kept inside
    /// the columns. Within half a column it did not move, so that a note or a
    /// clip off the snap grid does not jump onto it when it is only moved to
    /// another row.
    pub(crate) fn moved(self, press: Spot, to: Spot) -> Tick {
        let (left, width) = (self.cells.x, self.cells.w);
        if let (Some(press), Some(to)) = (press.x(), to.x()) {
            let left = i64::from(left) * UNITS;
            let right = left + i64::from(width) * UNITS;
            let dx = to.clamp(left, right) - press.clamp(left, right);
            if dx.abs() < CLICK_REACH.0 {
                return 0;
            }
            return (dx * self.ticks_per_col + UNITS / 2).div_euclid(UNITS);
        }
        let last = left + width.saturating_sub(1);
        let col = |spot: Spot| Tick::from(spot.col.clamp(left, last));
        (col(to) - col(press)) * self.ticks_per_col
    }
}

/// A value on a line that a pointer drags along it, frozen at the press. The
/// ends are where the value is empty and full.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Slide {
    empty: i64,
    full: i64,
    /// How full the value was, and where the pointer took it, as a distance
    /// from its mark; `None` for a press beside the mark, which jumps there.
    held: Option<(f32, i64)>,
}

/// How far from its mark a value can be taken: half a cell.
const HOLD_REACH: i64 = UNITS / 2;

impl Slide {
    /// A press at `press` on the line from `empty` to `full` with a value at
    /// `fill`.
    pub(crate) fn new((empty, full): (i64, i64), press: i64, fill: f32) -> Self {
        let mut slide = Self::holding((empty, full), press, fill);
        slide.held = slide.held.filter(|(_, off)| off.abs() <= HOLD_REACH);
        slide
    }

    /// A press that takes hold of the value wherever it is.
    pub(crate) fn holding((empty, full): (i64, i64), press: i64, fill: f32) -> Self {
        let mark = empty + (fill * (full - empty) as f32).round() as i64;
        Self {
            empty,
            full,
            held: Some((fill, press - mark)),
        }
    }

    /// How full the value is with the pointer at `at`, past an end exactly 0
    /// or 1; `None` where it was at the press.
    pub(crate) fn fill_at(self, at: i64) -> Option<f32> {
        let off = self.held.map_or(0, |(_, off)| off);
        let length = (self.full - self.empty) as f32;
        let fill = ((at - off - self.empty) as f32 / length).clamp(0.0, 1.0);
        let unit = 0.5 / length.abs();
        let still = |(start, _): (f32, i64)| (fill - start).abs() <= unit;
        (!self.held.is_some_and(still)).then_some(fill)
    }
}

/// Something drawn between two times of a row, in units from its left edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Extent {
    pub from: i64,
    pub to: i64,
    /// It ends inside the window, so it can be resized.
    pub has_end: bool,
}

impl Extent {
    pub(crate) fn holds(self, x: i64) -> bool {
        (self.from..self.to).contains(&x)
    }

    /// As [`Extent::holds`], but at least a cell wide: what is too narrow to
    /// aim at is taken from the space after it.
    pub(crate) fn is_near(self, x: i64) -> bool {
        (self.from..self.to.max(self.from + UNITS)).contains(&x)
    }

    /// Whether `x` is on the end that resizes: at most a third of the whole,
    /// and not the space after it ([`Extent::is_near`]), which moves it.
    pub(crate) fn is_end(self, x: i64) -> bool {
        let zone = END_ZONE.min((self.to - self.from) / 3);
        self.has_end && x < self.to && x >= self.to - zone
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spot(col: u16, row: u16, (x, y): (u8, u8)) -> Spot {
        let within = Some(Within { x, y });
        Spot { col, row, within }
    }

    #[test]
    fn a_click_may_shake_a_little_and_cross_into_another_cell() {
        let press = spot(4, 4, (250, 250));
        assert!(!spot(5, 5, (10, 10)).left(press));
        assert!(spot(5, 4, (122, 250)).left(press), "half a column");
        assert!(spot(4, 4, (250, 186)).left(press), "a quarter of a row");
        let cell = Spot::from((4, 4));
        assert!(!Spot::from((4, 4)).left(cell));
        assert!(Spot::from((5, 4)).left(cell));
    }

    #[test]
    fn time_follows_the_pointer_from_half_a_column_on() {
        let cols = TimeCols {
            cells: CellRect::new(10, 0, 20, 1),
            ticks_per_col: 240,
        };
        let press = spot(12, 0, (200, 0));
        assert_eq!(cols.moved(press, spot(13, 0, (71, 0))), 0);
        assert_eq!(cols.moved(press, spot(13, 0, (72, 0))), 120);
        assert_eq!(cols.moved(press, spot(11, 0, (200, 0))), -240);
        // Outside the columns their edge counts.
        let whole = Spot::from((12, 0));
        assert_eq!(cols.moved(whole, Spot::from((99, 0))), 17 * 240);
        assert_eq!(
            cols.moved(spot(12, 0, (0, 0)), spot(99, 0, (0, 0))),
            18 * 240
        );
    }

    #[test]
    fn a_value_is_held_where_it_was_taken_or_jumps_to_the_press() {
        // From row 10 up to row 0, taken a little below its mark.
        let line = (2560, 0);
        let slide = Slide::new(line, 1300, 0.5);
        assert_eq!(slide.fill_at(1300), None, "the press changes nothing");
        let up = slide.fill_at(1300 - 256).unwrap();
        assert!((up - 0.6).abs() < 1e-6, "{up}");
        assert_eq!(slide.fill_at(-9999), Some(1.0));
        assert_eq!(slide.fill_at(9999), Some(0.0));
        assert_eq!(slide.fill_at(1300), None, "back at the press");
        // Beside the mark the value comes to the pointer.
        assert_eq!(
            Slide::new(line, 2560 / 4, 0.5).fill_at(2560 / 4),
            Some(0.75)
        );
        // A value past the end of its scale stays there.
        let below = Slide::new(line, 2560, 0.0);
        assert_eq!(below.fill_at(3000), None);
    }

    #[test]
    fn the_end_of_a_short_thing_is_a_third_of_it() {
        let long = Extent {
            from: 0,
            to: 2560,
            has_end: true,
        };
        assert!(long.is_end(2560 - END_ZONE) && !long.is_end(2559 - END_ZONE));
        let short = Extent { to: 300, ..long };
        assert!(short.is_end(200) && !short.is_end(199));
        assert!(!short.is_end(300), "after it");
        let cut = Extent {
            has_end: false,
            ..long
        };
        assert!(!cut.is_end(2559));
        let thin = Extent { to: 20, ..long };
        assert!(!thin.holds(100) && thin.is_near(100));
    }
}
