//! Snap and zoom tables of the piano roll and the arrangement (PLAN.md 6.4).
//!
//! The UI state (`RollUi`, `ArrUi`) holds an index into these tables; the
//! tables are plain data so tests and the view model can read them.

use project::timing::{Tick, bar_len_ticks, beat_len_ticks};

/// One entry of the piano roll's snap list.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapDiv {
    /// Status-line and transport label, e.g. `1/16`.
    pub label: &'static str,
    /// Grid size in ticks.
    pub ticks: Tick,
}

/// Piano roll snap values, coarse to fine. Triplets have a `T` suffix.
pub const SNAPS: [SnapDiv; 8] = [
    SnapDiv {
        label: "1/4",
        ticks: 960,
    },
    SnapDiv {
        label: "1/8",
        ticks: 480,
    },
    SnapDiv {
        label: "1/8T",
        ticks: 320,
    },
    SnapDiv {
        label: "1/16",
        ticks: 240,
    },
    SnapDiv {
        label: "1/16T",
        ticks: 160,
    },
    SnapDiv {
        label: "1/32",
        ticks: 120,
    },
    SnapDiv {
        label: "1/32T",
        ticks: 80,
    },
    SnapDiv {
        label: "1/64",
        ticks: 60,
    },
];

/// Index into [`SNAPS`] of the default snap (1/16, one step of the M7 grid).
pub const DEFAULT_SNAP_INDEX: usize = 3;

/// Piano roll horizontal zoom levels, in ticks per terminal column.
pub const ROLL_ZOOMS_TICKS_PER_COL: [Tick; 6] = [30, 60, 120, 240, 480, 960];

/// Index into [`ROLL_ZOOMS_TICKS_PER_COL`] of the default zoom (120: two columns per 1/16).
pub const DEFAULT_ROLL_ZOOM_INDEX: usize = 2;

/// Arrangement horizontal zoom levels, in ticks per terminal column.
pub const ARR_ZOOMS_TICKS_PER_COL: [Tick; 7] = [60, 120, 240, 480, 960, 1920, 3840];

/// Index into [`ARR_ZOOMS_TICKS_PER_COL`] of the default zoom (120, PLAN.md 6.4).
pub const DEFAULT_ARR_ZOOM_INDEX: usize = 1;

/// One entry of the arrangement's snap list. These depend on the time
/// signature, so they are not a tick table like [`SNAPS`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ArrSnap {
    Bar,
    HalfBar,
    Beat,
}

/// Arrangement snap values, coarse to fine.
pub const ARR_SNAPS: [ArrSnap; 3] = [ArrSnap::Bar, ArrSnap::HalfBar, ArrSnap::Beat];

/// Index into [`ARR_SNAPS`] of the default snap (a bar).
pub const DEFAULT_ARR_SNAP_INDEX: usize = 0;

impl ArrSnap {
    /// Status-line and transport label.
    #[must_use]
    pub const fn label(self) -> &'static str {
        match self {
            Self::Bar => "bar",
            Self::HalfBar => "1/2 bar",
            Self::Beat => "beat",
        }
    }

    /// Grid size in ticks for `time_signature`, at least 1.
    #[must_use]
    pub fn ticks(self, time_signature: (u8, u8)) -> Tick {
        match self {
            Self::Bar => bar_len_ticks(time_signature),
            Self::HalfBar => (bar_len_ticks(time_signature) / 2).max(1),
            Self::Beat => beat_len_ticks(time_signature),
        }
    }
}

#[cfg(test)]
mod tests {
    use project::timing::PPQ;

    use super::*;
    use crate::grid::STEP_TICKS;

    #[test]
    fn snap_tables_are_ordered_and_the_defaults_match_the_m7_grid() {
        assert!(SNAPS.windows(2).all(|w| w[0].ticks > w[1].ticks));
        assert!(
            SNAPS
                .iter()
                .all(|s| PPQ * 4 % s.ticks == 0 || s.label.ends_with('T'))
        );
        assert_eq!(SNAPS[DEFAULT_SNAP_INDEX].label, "1/16");
        assert_eq!(SNAPS[DEFAULT_SNAP_INDEX].ticks, STEP_TICKS);
        assert_eq!(ROLL_ZOOMS_TICKS_PER_COL[DEFAULT_ROLL_ZOOM_INDEX], 120);
        assert_eq!(ARR_ZOOMS_TICKS_PER_COL[DEFAULT_ARR_ZOOM_INDEX], 120);
        assert!(ROLL_ZOOMS_TICKS_PER_COL.windows(2).all(|w| w[0] < w[1]));
        assert!(ARR_ZOOMS_TICKS_PER_COL.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(ARR_SNAPS[DEFAULT_ARR_SNAP_INDEX], ArrSnap::Bar);
    }

    #[test]
    fn arrangement_snaps_follow_the_time_signature() {
        for (ts, bar, half, beat) in [
            ((4, 4), 3840, 1920, 960),
            ((3, 4), 2880, 1440, 960),
            ((6, 8), 2880, 1440, 480),
            ((7, 8), 3360, 1680, 480),
        ] {
            assert_eq!(ArrSnap::Bar.ticks(ts), bar, "{ts:?}");
            assert_eq!(ArrSnap::HalfBar.ticks(ts), half, "{ts:?}");
            assert_eq!(ArrSnap::Beat.ticks(ts), beat, "{ts:?}");
        }
        assert!(ARR_SNAPS.iter().all(|s| s.ticks((0, 0)) >= 1));
        assert!(ARR_SNAPS.iter().all(|s| !s.label().is_empty()));
    }
}
