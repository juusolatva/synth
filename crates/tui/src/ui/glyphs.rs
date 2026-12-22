//! Block glyphs for bars and meters.

/// Cells filled from the bottom, 1/8 to 8/8 of the cell.
pub(super) const VBLOCKS: [&str; 8] = [
    "\u{2581}", "\u{2582}", "\u{2583}", "\u{2584}", "\u{2585}", "\u{2586}", "\u{2587}", "\u{2588}",
];
/// Cells filled from the left, 1/8 to 8/8 of the cell.
pub(super) const HBLOCKS: [&str; 8] = [
    "\u{258f}", "\u{258e}", "\u{258d}", "\u{258c}", "\u{258b}", "\u{258a}", "\u{2589}", "\u{2588}",
];

/// A cell filled from the bottom by `eighths` (0 is empty, 8 or more full).
pub(super) fn vbar_cell(eighths: u16) -> &'static str {
    match eighths {
        0 => " ",
        e => VBLOCKS[usize::from(e.min(8)) - 1],
    }
}

/// A cell filled from the left by `eighths` (0 is empty, 8 or more full).
pub(super) fn hbar_cell(eighths: u16) -> &'static str {
    match eighths {
        0 => " ",
        e => HBLOCKS[usize::from(e.min(8)) - 1],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cells_cover_empty_partial_and_full() {
        assert_eq!(vbar_cell(0), " ");
        assert_eq!(vbar_cell(1), "\u{2581}");
        assert_eq!(vbar_cell(8), "\u{2588}");
        assert_eq!(vbar_cell(99), "\u{2588}");
        assert_eq!(hbar_cell(4), "\u{258c}");
    }
}
