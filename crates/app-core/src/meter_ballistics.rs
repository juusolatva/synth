//! Peak-hold ballistics for the transport meter (PLAN.md 5.5: the UI owns
//! ballistics). Pure and engine-free so tests drive it with direct inputs.

use crate::app::METER_FLOOR_DB;

/// How long the hold tick stays at a peak before it falls, in ms.
pub(crate) const HOLD_MS: f32 = 1500.0;
/// How fast the hold tick falls once the hold time is over, in dB per second.
pub(crate) const HOLD_FALL_DB_PER_S: f32 = 20.0;

/// The hold tick of a peak meter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MeterBallistics {
    /// The held level in dBFS, never below the displayed peak.
    pub peak_hold_db: f32,
    /// Time since the hold was last set, in ms.
    pub hold_age_ms: f32,
}

impl Default for MeterBallistics {
    fn default() -> Self {
        Self {
            peak_hold_db: METER_FLOOR_DB,
            hold_age_ms: 0.0,
        }
    }
}

impl MeterBallistics {
    /// Advances by `dt_ms` given the displayed peak (after its own fall).
    /// A peak at or above the hold takes over at once; otherwise the hold
    /// stays for `HOLD_MS` and then falls, but never below the displayed peak.
    pub fn step(&mut self, peak_db: f32, dt_ms: f32) {
        if peak_db >= self.peak_hold_db {
            self.peak_hold_db = peak_db;
            self.hold_age_ms = 0.0;
            return;
        }
        let before = self.hold_age_ms;
        self.hold_age_ms = (before + dt_ms.max(0.0)).min(f32::MAX / 2.0);
        let falling_ms = (self.hold_age_ms - before.max(HOLD_MS)).max(0.0);
        let fallen = self.peak_hold_db - HOLD_FALL_DB_PER_S * falling_ms / 1000.0;
        self.peak_hold_db = fallen.max(peak_db).max(METER_FLOOR_DB);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn held_at(db: f32) -> MeterBallistics {
        let mut b = MeterBallistics::default();
        b.step(db, 16.0);
        b
    }

    #[test]
    fn peak_hold_rises_instantly() {
        let mut b = held_at(-30.0);
        b.step(-6.0, 16.0);
        assert_eq!(b.peak_hold_db, -6.0);
        assert_eq!(b.hold_age_ms, 0.0);
    }

    #[test]
    fn peak_hold_holds_1500ms_then_falls_20db_per_s() {
        let mut b = held_at(-6.0);
        for _ in 0..15 {
            b.step(METER_FLOOR_DB, 100.0); // 1500 ms in total
        }
        assert_eq!(b.peak_hold_db, -6.0, "still held at 1500 ms");
        b.step(METER_FLOOR_DB, 500.0);
        assert!((b.peak_hold_db - -16.0).abs() < 1e-3, "{}", b.peak_hold_db);
        b.step(METER_FLOOR_DB, 100_000.0);
        assert_eq!(b.peak_hold_db, METER_FLOOR_DB);
    }

    #[test]
    fn a_step_across_the_hold_end_falls_only_for_the_excess() {
        let mut b = held_at(-6.0);
        b.step(METER_FLOOR_DB, 2000.0); // 500 ms past the hold
        assert!((b.peak_hold_db - -16.0).abs() < 1e-3, "{}", b.peak_hold_db);
    }

    #[test]
    fn the_hold_never_falls_below_the_displayed_peak() {
        let mut b = held_at(-6.0);
        b.step(-20.0, 10_000.0);
        assert_eq!(b.peak_hold_db, -20.0);
    }
}
