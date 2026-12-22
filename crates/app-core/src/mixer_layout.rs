//! The Mixer screen's geometry and dB scale (M12 2.8). app-core is the single
//! owner of both: the frontend draws strictly from [`MixerLayout`] and the
//! fills in the view, and a pointing device (M12b) inverts the same
//! functions. Every x and y here is a cell offset from [`MixerLayout::origin`].

use crate::roll_state::MixerViewport;

/// Cells of one strip, and the distance between two strips (a 1-cell gap).
pub const STRIP_WIDTH: u16 = 9;
pub const STRIP_PITCH: u16 = 10;

/// Cells of the insert editor's panel, borders included.
pub const EDITOR_WIDTH: u16 = 46;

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
            pan_cols: (2, 6),
            meter_cols: (1, 2),
            gr_col: 6,
            clip_row: 0,
            editor_x: editor_open.then_some(master_x + STRIP_PITCH),
            editor_width: EDITOR_WIDTH,
        }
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
