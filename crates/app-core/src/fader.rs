//! Fader stepping (M12 2.6): the travel is -60..=6 dB and one step below it
//! reaches "-inf".

use project::validate::FADER_MIN_DB as PROJECT_MIN_DB;

use crate::app::FADER_MAX_DB;

/// The lowest step of the fader's normal travel; one step below is "-inf".
const TRAVEL_MIN_DB: f32 = -60.0;

/// The fader level after one step of `step_db` in direction `dir` (+1 or -1).
/// The travel is -60..=6 dB; one step below the bottom reaches the project's
/// minimum (-120, shown as "-inf") and one step up from there returns to -60.
pub(crate) fn fader_step(db: f32, dir: f32, step_db: f32) -> f32 {
    if db < TRAVEL_MIN_DB {
        return if dir < 0.0 {
            PROJECT_MIN_DB
        } else {
            TRAVEL_MIN_DB
        };
    }
    if dir < 0.0 && db <= TRAVEL_MIN_DB {
        return PROJECT_MIN_DB;
    }
    (db + dir * step_db).clamp(TRAVEL_MIN_DB, FADER_MAX_DB)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fader_step_crosses_minus_inf() {
        assert_eq!(fader_step(0.0, -1.0, 1.0), -1.0);
        assert_eq!(fader_step(-59.0, -1.0, 1.0), -60.0);
        assert_eq!(
            fader_step(-59.5, -1.0, 1.0),
            -60.0,
            "stops at the bottom first"
        );
        assert_eq!(fader_step(-60.0, -1.0, 1.0), -120.0);
        assert_eq!(fader_step(-120.0, -1.0, 1.0), -120.0);
        assert_eq!(fader_step(-120.0, 1.0, 1.0), -60.0);
        assert_eq!(fader_step(-100.0, 1.0, 1.0), -60.0);
        assert_eq!(fader_step(-100.0, -1.0, 1.0), -120.0);
        assert_eq!(fader_step(-60.0, 1.0, 1.0), -59.0);
        assert_eq!(fader_step(5.5, 1.0, 1.0), 6.0);
        assert_eq!(fader_step(6.0, 1.0, 1.0), 6.0);
    }
}
