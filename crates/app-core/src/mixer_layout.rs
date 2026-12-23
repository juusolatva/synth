//! The Mixer screen's geometry and dB scale (M12 2.8). app-core is the single
//! owner of both: the frontend draws strictly from [`MixerLayout`] and the
//! fills in the view, and a pointing device (M12b) inverts the same
//! functions. Every x and y here is a cell offset from [`MixerLayout::origin`].

use crate::geom::{CellPos, CellRect};
use crate::mixer_pan::PanThumb;
use crate::roll_state::MixerViewport;

/// Cells of one strip, and the distance between two strips (a 1-cell gap).
pub const STRIP_WIDTH: u16 = 11;
pub const STRIP_PITCH: u16 = STRIP_WIDTH + 1;

/// Cells of the insert editor's panel, borders included.
pub const EDITOR_WIDTH: u16 = 46;

/// Border rows and columns of the screen's block.
const BORDER: u16 = 2;
/// Name, flags, pan and dB rows of a strip.
const FIXED_STRIP_ROWS: u16 = 4;
/// The detail line under the strips.
const DETAIL_ROWS: u16 = 1;
const INSERT_ROWS: u8 = 4;
/// From this body height the strips have two send rows, else one.
const TALL_BODY: u16 = 25;
/// Columns kept for the pinned master.
const MASTER_COLS: u16 = STRIP_PITCH;

/// Meter and fader share one dB scale, so 0 dB is on one row for both.
pub const SCALE_MIN_DB: f32 = -60.0;
pub const SCALE_MAX_DB: f32 = 6.0;
/// The meter bands: yellow from -12 dB, red from -3 dB.
pub const YELLOW_DB: f32 = -12.0;
pub const RED_DB: f32 = -3.0;
/// Gain reduction that fills the whole GR column.
pub const GR_FULL_DB: f32 = 24.0;

/// Where `db` lies on the meter and fader scale, 0..=1.
#[must_use]
pub fn scale_fill(db: f32) -> f32 {
    let span = SCALE_MAX_DB - SCALE_MIN_DB;
    ((db.clamp(SCALE_MIN_DB, SCALE_MAX_DB) - SCALE_MIN_DB) / span).clamp(0.0, 1.0)
}

/// `db` in eighths of a cell over a column of `rows` cells.
#[must_use]
pub fn scale_eighths(db: f32, rows: u8) -> u16 {
    fill_eighths(scale_fill(db), rows)
}

/// `fill` (0..=1) in eighths of a cell over a column of `rows` cells: the one
/// rounding rule the meter bars and the fader cap share.
fn fill_eighths(fill: f32, rows: u8) -> u16 {
    (fill.clamp(0.0, 1.0) * f32::from(rows) * 8.0).round() as u16
}

/// The row of a fader cap at `fill` in a column of `rows` cells, counted
/// from the top of the column. It is the row of the meter's top lit cell for
/// the same level (the cell holding the last eighth), so a 0 dB fader sits
/// level with a 0 dB meter peak whatever the height.
#[must_use]
pub fn fader_cap_row(fill: f32, rows: u8) -> u8 {
    let rows = rows.max(1);
    let lit = fill_eighths(fill, rows).max(1) - 1;
    let from_bottom = u8::try_from(lit / 8).unwrap_or(u8::MAX);
    rows - 1 - from_bottom.min(rows - 1)
}

/// The level at the middle of cap row `row` (the inverse of
/// [`fader_cap_row`] for a pointing device).
#[must_use]
pub fn fader_db_at_row(row: u8, rows: u8) -> f32 {
    let rows = rows.max(1);
    let from_bottom = rows - 1 - row.min(rows - 1);
    let fill = (f32::from(from_bottom) + 0.5) / f32::from(rows);
    SCALE_MIN_DB + fill * (SCALE_MAX_DB - SCALE_MIN_DB)
}

impl MixerViewport {
    /// What fits in a screen body of this size, for the frontend's viewport
    /// report.
    #[must_use]
    pub fn fit(body: CellRect) -> Self {
        let inner_w = body.w.saturating_sub(BORDER);
        let send_rows = if body.h >= TALL_BODY { 2 } else { 1 };
        let used = BORDER + DETAIL_ROWS + FIXED_STRIP_ROWS + u16::from(INSERT_ROWS) + send_rows;
        let meter_rows = body.h.saturating_sub(used).clamp(2, u16::from(u8::MAX));
        let strips =
            |reserved: u16| (inner_w.saturating_sub(reserved + MASTER_COLS) / STRIP_PITCH).max(1);
        Self {
            strips: strips(0),
            strips_with_editor: strips(EDITOR_WIDTH),
            meter_rows: u8::try_from(meter_rows).unwrap_or(u8::MAX),
            insert_rows: INSERT_ROWS,
            send_rows: u8::try_from(send_rows).unwrap_or(1),
        }
    }
}

/// The rows of one strip, from the top of the mixer area.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixerRows {
    pub name: u16,
    pub flags: u16,
    pub pan: u16,
    pub db: u16,
    pub insert_first: u16,
    pub send_first: u16,
    /// The first row of the meter block; its top row holds the clip cell.
    pub meter_top: u16,
    pub meter_rows: u16,
}

/// Cell offsets inside a strip of the `M`, `S` and `K` flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlagCells {
    pub mute: u8,
    pub solo: u8,
    pub key_only: u8,
}

/// Where everything of the Mixer screen is. The meter block reads, left to
/// right inside a strip: the two meter columns, the fader column and the
/// gain-reduction column.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MixerLayout {
    /// The top-left cell of the first strip, relative to the screen block's
    /// own top-left (inside its border). A pointing device adds the
    /// block's absolute position.
    pub origin: (u16, u16),
    pub strip_width: u16,
    pub strip_pitch: u16,
    /// Offsets of the first scrolling strip and of the pinned master.
    pub first_strip_x: u16,
    pub master_x: u16,
    /// The divider cells: before the first visible return (when a track is
    /// visible before it) and before the master.
    pub divider_x: Vec<u16>,
    pub rows: MixerRows,
    pub flag_cells: FlagCells,
    pub fader_col: u8,
    pub pan_cols: (u8, u8),
    pub meter_cols: (u8, u8),
    pub gr_col: u8,
    /// The clip cell's row inside the meter block.
    pub clip_row: u8,
    /// The x of the insert editor's panel, right of the master, and its
    /// width; `None` while the editor is closed.
    pub editor_x: Option<u16>,
    pub editor_width: u16,
}

impl MixerLayout {
    /// The layout for `viewport`; `divider_before` is the index among the
    /// visible scrolling strips of the first return.
    #[must_use]
    pub fn new(viewport: &MixerViewport, divider_before: Option<usize>, editor_open: bool) -> Self {
        let strips = viewport.visible_strips(editor_open);
        let insert_first = 4;
        let send_first = insert_first + u16::from(viewport.insert_rows);
        let master_x = strips * STRIP_PITCH;
        let mut divider_x: Vec<u16> = divider_before
            .into_iter()
            .filter(|i| *i > 0)
            .map(|i| i as u16 * STRIP_PITCH - 1)
            .collect();
        divider_x.push(master_x.saturating_sub(1));
        Self {
            origin: (1, 1),
            strip_width: STRIP_WIDTH,
            strip_pitch: STRIP_PITCH,
            first_strip_x: 0,
            master_x,
            divider_x,
            rows: MixerRows {
                name: 0,
                flags: 1,
                pan: 2,
                db: 3,
                insert_first,
                send_first,
                meter_top: send_first + u16::from(viewport.send_rows),
                meter_rows: u16::from(viewport.meter_rows),
            },
            flag_cells: FlagCells {
                mute: 1,
                solo: 3,
                key_only: 5,
            },
            fader_col: 4,
            // The whole strip: one cell per thumb position.
            pan_cols: (0, PanThumb::LAST),
            meter_cols: (1, 2),
            gr_col: 6,
            clip_row: 0,
            editor_x: editor_open.then_some(master_x + STRIP_PITCH),
            editor_width: EDITOR_WIDTH,
        }
    }
}

/// Which strip a cell is in: a scrolling one by its index among the shown
/// strips, or the pinned master.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixerSlot {
    Strip(usize),
    Master,
}

/// The part of a strip, or the editor panel, under a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MixerHit {
    Name,
    Flags,
    /// The pan row cell, 0..=10 from the left (the [`crate::PanThumb`] scale).
    Pan(u8),
    /// The dB and pan readout row.
    Db,
    Insert(u8),
    Send(u8),
    /// The fader column row, 0 at the top of the bars (the argument of
    /// [`fader_cap_row`] and [`fader_db_at_row`] over
    /// [`MixerLayout::fader_rows`] rows).
    Fader(u8),
    /// A meter column, the gain-reduction column or the clip cell.
    Meter,
    /// The insert editor's panel.
    Editor,
}

/// What [`MixerLayout::hit`] found: the strip (none for the editor panel)
/// and the part.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MixerCell {
    pub slot: Option<MixerSlot>,
    pub hit: MixerHit,
}

/// A cell inside one strip: the column within it and the row.
#[derive(Debug, Clone, Copy)]
struct StripPos {
    col: u16,
    y: u16,
}

impl MixerLayout {
    /// Rows of the fader column and of the meter bars: the meter block less
    /// its clip row.
    #[must_use]
    pub fn fader_rows(&self) -> u8 {
        u8::try_from(self.rows.meter_rows.saturating_sub(1)).unwrap_or(u8::MAX)
    }

    /// The strip holding `pos` (an offset from [`MixerLayout::origin`]) and
    /// the position inside it. Gap columns and dividers hold none.
    fn strip_at(&self, pos: CellPos, strips: usize) -> Option<(MixerSlot, StripPos)> {
        let inside = |col: u16| StripPos { col, y: pos.y };
        if let Some(col) = pos
            .x
            .checked_sub(self.master_x)
            .filter(|c| *c < self.strip_width)
        {
            return Some((MixerSlot::Master, inside(col)));
        }
        let rel = pos.x.checked_sub(self.first_strip_x)?;
        let (index, col) = (rel / self.strip_pitch, rel % self.strip_pitch);
        let shown = usize::from(index) < strips && col < self.strip_width;
        shown.then_some((MixerSlot::Strip(usize::from(index)), inside(col)))
    }

    /// Whether `pos` is in the insert editor's panel (while it is open).
    fn in_editor(&self, pos: CellPos) -> bool {
        let Some(left) = self.editor_x else {
            return false;
        };
        let height = self.rows.meter_top + self.rows.meter_rows;
        pos.x
            .checked_sub(left)
            .is_some_and(|dx| dx < self.editor_width)
            && pos.y < height
    }

    /// The part of the screen at `pos`, an offset from
    /// [`MixerLayout::origin`]; `strips` is how many scrolling strips are
    /// shown. The inverse of the drawing for the cells that have a meaning;
    /// blank cells and the gaps give `None`.
    #[must_use]
    pub fn hit(&self, pos: CellPos, strips: usize) -> Option<MixerCell> {
        if self.in_editor(pos) {
            return Some(MixerCell {
                slot: None,
                hit: MixerHit::Editor,
            });
        }
        let (slot, at) = self.strip_at(pos, strips)?;
        Some(MixerCell {
            slot: Some(slot),
            hit: self.strip_part(at)?,
        })
    }

    /// The part of a strip at `at`.
    fn strip_part(&self, at: StripPos) -> Option<MixerHit> {
        let rows = &self.rows;
        let y = at.y;
        match y {
            _ if y == rows.name => Some(MixerHit::Name),
            _ if y == rows.flags => Some(MixerHit::Flags),
            _ if y == rows.pan => self.pan_cell(at),
            _ if y == rows.db => Some(MixerHit::Db),
            _ if y < rows.meter_top => Some(self.slot_part(at)),
            _ => self.meter_part(at),
        }
    }

    /// The insert or send slot at row `at.y` (above the meter block).
    fn slot_part(&self, at: StripPos) -> MixerHit {
        let rows = &self.rows;
        let narrow = |v: u16| u8::try_from(v).unwrap_or(u8::MAX);
        if at.y < rows.send_first {
            MixerHit::Insert(narrow(at.y - rows.insert_first))
        } else {
            MixerHit::Send(narrow(at.y - rows.send_first))
        }
    }

    /// The meter block: the clip row, then the bars.
    fn meter_part(&self, at: StripPos) -> Option<MixerHit> {
        let rows = &self.rows;
        if at.y == rows.meter_top {
            return self.is_meter_col(at).then_some(MixerHit::Meter);
        }
        (at.y < rows.meter_top + rows.meter_rows)
            .then(|| self.bars_part(at))
            .flatten()
    }

    fn pan_cell(&self, at: StripPos) -> Option<MixerHit> {
        let (first, last) = (u16::from(self.pan_cols.0), u16::from(self.pan_cols.1));
        (first..=last)
            .contains(&at.col)
            .then(|| MixerHit::Pan(u8::try_from(at.col - first).unwrap_or(0)))
    }

    fn is_meter_col(&self, at: StripPos) -> bool {
        let (left, right) = self.meter_cols;
        [left, right, self.gr_col].map(u16::from).contains(&at.col)
    }

    /// A cell of the bars: the fader column or a meter column.
    fn bars_part(&self, at: StripPos) -> Option<MixerHit> {
        if at.col == u16::from(self.fader_col) {
            let row = at.y - (self.rows.meter_top + 1);
            Some(MixerHit::Fader(u8::try_from(row).unwrap_or(u8::MAX)))
        } else {
            self.is_meter_col(at).then_some(MixerHit::Meter)
        }
    }

    /// The top-left cell of the first strip in absolute cells, for a screen
    /// body at `body`.
    #[must_use]
    pub fn absolute_origin(&self, body: CellRect) -> (u16, u16) {
        (
            body.x.saturating_add(self.origin.0),
            body.y.saturating_add(self.origin.1),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_covers_the_range_and_clamps() {
        assert_eq!(scale_fill(-60.0), 0.0);
        assert_eq!(scale_fill(-100.0), 0.0);
        assert_eq!(scale_fill(6.0), 1.0);
        assert_eq!(scale_fill(20.0), 1.0);
        assert!((scale_fill(0.0) - 60.0 / 66.0).abs() < 1e-6);
        assert_eq!(scale_eighths(6.0, 12), 96);
        assert_eq!(scale_eighths(-60.0, 12), 0);
    }

    #[test]
    fn fader_rows_round_trip_through_the_scale() {
        for rows in 1..=24u8 {
            for row in 0..rows {
                let db = fader_db_at_row(row, rows);
                assert_eq!(fader_cap_row(scale_fill(db), rows), row, "{row}/{rows}");
            }
        }
        assert_eq!(
            fader_cap_row(1.0, 12),
            0,
            "the top of the scale is the top row"
        );
        assert_eq!(fader_cap_row(0.0, 12), 11);
    }

    /// The row from the top of the highest lit meter cell for `db`.
    fn meter_top_row(db: f32, rows: u8) -> u8 {
        let lit = scale_eighths(db, rows).max(1) - 1;
        rows - 1 - u8::try_from(lit / 8).unwrap().min(rows - 1)
    }

    #[test]
    fn zero_db_fader_row_is_the_meters_zero_db_row_for_every_height() {
        // 11 and 22 rows put 0 dB exactly on a cell boundary.
        for rows in 1..=64u8 {
            assert_eq!(
                fader_cap_row(scale_fill(0.0), rows),
                meter_top_row(0.0, rows),
                "{rows} rows"
            );
        }
        assert_eq!(fader_cap_row(scale_fill(0.0), 11), 1);
    }
}
