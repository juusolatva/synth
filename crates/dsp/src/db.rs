//! Decibel and linear gain conversions (PLAN.md 5.2, 5.6).

/// Levels at or below this many dB are treated as silence (gain 0).
pub const SILENCE_DB: f32 = -90.0;

/// Converts decibels to linear gain. Anything at or below [`SILENCE_DB`] is exactly 0.
#[inline]
#[must_use]
pub fn db_to_gain(db: f32) -> f32 {
    if db <= SILENCE_DB {
        0.0
    } else {
        10.0_f32.powf(db / 20.0)
    }
}

/// Converts linear gain to decibels, clamped below at [`SILENCE_DB`].
/// Zero, negative and NaN input all return [`SILENCE_DB`].
#[inline]
#[must_use]
pub fn gain_to_db(gain: f32) -> f32 {
    if gain > 0.0 {
        (20.0 * gain.log10()).max(SILENCE_DB)
    } else {
        SILENCE_DB
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_values() {
        assert_eq!(db_to_gain(0.0), 1.0);
        assert!((db_to_gain(-6.0) - 0.501_187).abs() < 1e-5);
        assert!((db_to_gain(6.0) - 1.995_262).abs() < 1e-5);
        assert!((gain_to_db(0.5) + 6.020_6).abs() < 1e-3);
    }

    #[test]
    fn silence_floor() {
        assert_eq!(db_to_gain(SILENCE_DB), 0.0);
        assert_eq!(db_to_gain(f32::NEG_INFINITY), 0.0);
        assert_eq!(gain_to_db(0.0), SILENCE_DB);
        assert_eq!(gain_to_db(-1.0), SILENCE_DB);
        assert_eq!(gain_to_db(f32::NAN), SILENCE_DB);
        assert_eq!(gain_to_db(1e-12), SILENCE_DB);
    }

    #[test]
    fn round_trip() {
        for i in -89..=12 {
            let db = i as f32;
            assert!((gain_to_db(db_to_gain(db)) - db).abs() < 1e-3, "{db} dB");
        }
    }
}
