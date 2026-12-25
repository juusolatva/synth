//! Note lengths that a tempo-synced LFO can take.

use crate::timing::{PPQ, Tick};

/// `(label, ticks)`, longest first. `D` is dotted, `T` a triplet. The order is
/// that of [`LfoSync`](crate::patch::LfoSync), whose index is what an edit, a
/// lane and the engine carry.
pub const NOTE_LENGTHS: [(&str, Tick); 15] = [
    ("4/1", 16 * PPQ),
    ("2/1", 8 * PPQ),
    ("1/1", 4 * PPQ),
    ("1/2", 2 * PPQ),
    ("1/4D", PPQ * 3 / 2),
    ("1/4", PPQ),
    ("1/8D", PPQ * 3 / 4),
    ("1/4T", PPQ * 2 / 3),
    ("1/8", PPQ / 2),
    ("1/16D", PPQ * 3 / 8),
    ("1/8T", PPQ / 3),
    ("1/16", PPQ / 4),
    ("1/16T", PPQ / 6),
    ("1/32", PPQ / 8),
    ("1/32T", PPQ / 12),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_lengths_are_pinned() {
        let ticks: Vec<Tick> = NOTE_LENGTHS.iter().map(|l| l.1).collect();
        assert_eq!(
            ticks,
            [
                15360, 7680, 3840, 1920, 1440, 960, 720, 640, 480, 360, 320, 240, 160, 120, 80
            ]
        );
        assert!(ticks.windows(2).all(|w| w[0] > w[1]), "longest first");
    }
}
