//! The master fader as an edit (M12 2.6): undoable, dirty, saved and
//! independent of the audio engine.

use project::dirty::StripParam;
use project::edit::Edit;
use project::ids::StripId;
use project::validate::FADER_MIN_DB as PROJECT_MIN_DB;

use crate::app::{App, FADER_MAX_DB};
use crate::coalesce::fader_key;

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

impl App {
    /// Steps the master fader by `db` (the global `-`/`=`/`+` keys). A held
    /// key is one undo step.
    pub(crate) fn nudge_master_fader(&mut self, db: f32) {
        let now = self.project.mixer.master.fader_db;
        let value = fader_step(now, db.signum(), db.abs());
        if value == now {
            return;
        }
        self.edit(
            "Master fader",
            Edit::SetStripParam {
                target: StripId::Master,
                param: StripParam::FaderDb,
                value,
            },
            Some(fader_key(StripId::Master)),
        );
    }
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
