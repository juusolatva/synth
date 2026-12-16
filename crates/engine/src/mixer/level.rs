//! dB-to-gain helpers for strip parameters, with the clamps of PLAN.md 5.2.
//!
//! Precondition for all of them: the argument is not NaN (the command handler
//! drops NaN first, PLAN.md 5.3). Infinities clamp like any large value.

use dsp::db::{SILENCE_DB, db_to_gain};

/// Highest fader and send level in dB.
pub const FADER_MAX_DB: f32 = 6.0;
/// Lowest trim in dB.
pub const TRIM_MIN_DB: f32 = -60.0;
/// Highest trim in dB.
pub const TRIM_MAX_DB: f32 = 24.0;
/// Fader and send targets are stored no lower than this (matches the model).
pub const LEVEL_FLOOR_DB: f32 = -120.0;

/// Fader gain: at or below -90 dB exactly 0.0, above +6 dB clamped to +6.
#[must_use]
pub fn fader_gain(db: f32) -> f32 {
    db_to_gain(db.min(FADER_MAX_DB))
}

/// Trim gain, clamped to -60..=+24 dB.
#[must_use]
pub fn trim_gain(db: f32) -> f32 {
    db_to_gain(db.clamp(TRIM_MIN_DB, TRIM_MAX_DB))
}

/// Send gain: at or below -90 dB exactly 0.0, above +6 dB clamped to +6.
#[must_use]
pub fn send_gain(db: f32) -> f32 {
    fader_gain(db)
}

/// Pan, clamped to -1..=1.
#[must_use]
pub fn clamp_pan(p: f32) -> f32 {
    p.clamp(-1.0, 1.0)
}

/// The stored form of a fader or send level in dB.
#[must_use]
pub fn clamp_level_db(db: f32) -> f32 {
    db.clamp(LEVEL_FLOOR_DB, FADER_MAX_DB)
}

/// The stored form of a trim in dB.
#[must_use]
pub fn clamp_trim_db(db: f32) -> f32 {
    db.clamp(TRIM_MIN_DB, TRIM_MAX_DB)
}

/// Whether a send level counts as off in the introspection state.
#[must_use]
pub fn send_is_off(db: f32) -> bool {
    db <= SILENCE_DB
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_or_below_minus_90_is_exactly_silent() {
        let g = [-90.0, -91.0, -120.0, f32::NEG_INFINITY].map(fader_gain);
        assert_eq!(g, [0.0; 4]);
        assert_eq!(send_gain(-90.0), 0.0);
    }

    #[test]
    fn fader_and_send_clamp_at_plus_6() {
        let top = db_to_gain(6.0);
        assert_eq!(
            [fader_gain(6.0), fader_gain(24.0), fader_gain(f32::INFINITY)],
            [top; 3]
        );
        assert_eq!([send_gain(7.0), send_gain(f32::INFINITY)], [top; 2]);
    }

    #[test]
    fn trim_clamps_to_minus_60_and_plus_24() {
        assert_eq!(trim_gain(-100.0), db_to_gain(-60.0));
        assert_eq!(trim_gain(f32::NEG_INFINITY), db_to_gain(-60.0));
        assert_eq!(trim_gain(100.0), db_to_gain(24.0));
        assert_eq!(trim_gain(f32::INFINITY), db_to_gain(24.0));
    }

    #[test]
    fn gains_are_monotonic_in_range() {
        let mut prev = 0.0;
        for i in -89..=6 {
            let g = fader_gain(i as f32);
            assert!(g > prev, "{i} dB");
            prev = g;
        }
        let mut prev = 0.0;
        for i in -60..=24 {
            let g = trim_gain(i as f32);
            assert!(g > prev, "{i} dB");
            prev = g;
        }
    }

    #[test]
    fn round_trip_with_dsp_db() {
        for i in -80..=6 {
            let db = i as f32;
            assert!((dsp::db::gain_to_db(fader_gain(db)) - db).abs() < 1e-3);
        }
        for i in -60..=24 {
            let db = i as f32;
            assert!((dsp::db::gain_to_db(trim_gain(db)) - db).abs() < 1e-3);
        }
    }

    #[test]
    fn pan_and_stored_levels_are_bounded() {
        assert_eq!(
            [clamp_pan(-3.0), clamp_pan(0.25), clamp_pan(f32::INFINITY)],
            [-1.0, 0.25, 1.0]
        );
        assert_eq!(
            [clamp_level_db(-500.0), clamp_level_db(9.0)],
            [LEVEL_FLOOR_DB, FADER_MAX_DB]
        );
        assert_eq!([clamp_trim_db(-99.0), clamp_trim_db(99.0)], [-60.0, 24.0]);
        assert!(send_is_off(-90.0) && !send_is_off(-89.0));
    }
}
