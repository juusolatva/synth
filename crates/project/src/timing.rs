//! Musical time (PLAN.md 2.2).
//!
//! Positions are integer ticks, never accumulated floating-point time.

/// Ticks per quarter note.
pub const PPQ: i64 = 960;

/// A musical position or duration in ticks at [`PPQ`].
pub type Tick = i64;

/// Length of one bar in ticks for a time signature `numerator/denominator`.
///
/// # Panics
/// If `denominator` is zero.
#[must_use]
pub const fn bar_ticks(numerator: u8, denominator: u8) -> Tick {
    assert!(
        denominator != 0,
        "time signature denominator must be non-zero"
    );
    numerator as Tick * PPQ * 4 / denominator as Tick
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn note_lengths() {
        assert_eq!(PPQ / 4, 240, "1/16");
        assert_eq!(PPQ / 3, 320, "eighth-note triplet is exact");
        assert_eq!(bar_ticks(4, 4), 3840);
        assert_eq!(bar_ticks(3, 4), 2880);
        assert_eq!(bar_ticks(6, 8), 2880);
        assert_eq!(bar_ticks(7, 8), 3360);
    }
}
