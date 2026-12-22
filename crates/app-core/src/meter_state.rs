//! The single meter reader (PLAN.md 5.5, M12 2.6). `App::poll_meters` takes
//! every live strip's [`MeterReading`] once per tick and advances this state;
//! each `take` swaps the engine's peaks to 0, so no one else may read a slot.
//! The UI owns the ballistics: peak fall, hold, smoothed RMS, gain-reduction
//! fall and the clip latch.

use engine::MeterReading;
use project::routing::{MASTER_INDEX, STRIP_COUNT};

use crate::app::METER_FLOOR_DB;
use crate::meter_ballistics::MeterBallistics;

/// Peak and gain-reduction fall rate in dB per second.
const FALL_DB_PER_S: f32 = 20.0;
/// Time constant of the RMS smoothing, in seconds.
const RMS_TAU_S: f32 = 0.3;

/// Largest linear peak or RMS taken from the engine (+60 dBFS). A reading
/// beyond it is already nonsense; the limit keeps squaring and smoothing finite.
const MAX_LEVEL: f32 = 1000.0;
/// Largest gain reduction taken from the engine, in dB.
const MAX_GR_DB: f32 = 200.0;

/// Which strips exist, indexed like the routing table (tracks 0-63, returns
/// 64-71, master 72). The value is the strip's unique id (the master's is 0),
/// so a strip replaced between two polls is told apart from the old one even
/// when it reuses the slot.
pub(crate) type LiveSlots = [Option<u32>; STRIP_COUNT];

/// A reading as a number in `0..=max`: NaN, infinity and negatives become 0.
fn sane(value: f32, max: f32) -> f32 {
    if value.is_finite() {
        value.clamp(0.0, max)
    } else {
        0.0
    }
}

/// The displayed meter values of one strip. Channel 0 is left, 1 is right.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct StripMeter {
    /// Displayed peak in dBFS after the fall, at least `METER_FLOOR_DB`.
    pub peak_db: [f32; 2],
    /// The hold tick over each peak.
    pub hold: [MeterBallistics; 2],
    /// Smoothed RMS in dBFS (a number for the detail line).
    pub rms_db: [f32; 2],
    /// Smoothed mean square in the power domain (linear).
    pub rms_sq: [f32; 2],
    /// Set when the clip count changed; cleared by the user.
    pub clip_latched: bool,
    /// The engine's last clip count, `None` until the first reading.
    pub last_clip: Option<u32>,
    /// Displayed gain reduction in dB (at least 0) after the fall.
    pub gr_db: f32,
}

impl Default for StripMeter {
    fn default() -> Self {
        Self {
            peak_db: [METER_FLOOR_DB; 2],
            hold: [MeterBallistics::default(); 2],
            rms_db: [METER_FLOOR_DB; 2],
            rms_sq: [0.0; 2],
            clip_latched: false,
            last_clip: None,
            gr_db: 0.0,
        }
    }
}

impl StripMeter {
    /// Advances by `dt_s` seconds given what the engine published since the
    /// last reading.
    fn advance(&mut self, dt_s: f32, reading: &MeterReading) {
        let peaks = [reading.peak_l, reading.peak_r].map(|v| sane(v, MAX_LEVEL));
        let rms = [reading.rms_l, reading.rms_r].map(|v| sane(v, MAX_LEVEL));
        let smoothing = 1.0 - (-dt_s / RMS_TAU_S).exp();
        for ch in 0..2 {
            let new_peak = dsp::db::gain_to_db(peaks[ch]).max(METER_FLOOR_DB);
            let fallen = (self.peak_db[ch] - FALL_DB_PER_S * dt_s).max(METER_FLOOR_DB);
            self.peak_db[ch] = new_peak.max(fallen);
            self.hold[ch].step(self.peak_db[ch], dt_s * 1000.0);
            let power = rms[ch] * rms[ch];
            self.rms_sq[ch] += smoothing * (power - self.rms_sq[ch]);
            self.rms_db[ch] = dsp::db::gain_to_db(self.rms_sq[ch].sqrt()).max(METER_FLOOR_DB);
        }
        self.gr_db = sane(reading.gr_db, MAX_GR_DB)
            .max(self.gr_db - FALL_DB_PER_S * dt_s)
            .max(0.0);
        self.note_clips(reading.clip_count);
    }

    /// The first reading only sets the baseline: the engine's count is
    /// monotonic over its whole life and starts at 0 on a rebuilt engine.
    fn note_clips(&mut self, count: u32) {
        if self.last_clip.is_some_and(|last| last != count) {
            self.clip_latched = true;
        }
        self.last_clip = Some(count);
    }

    /// The louder channel's peak and hold, as the transport bar shows them.
    pub fn loudest(&self) -> (f32, f32) {
        (
            self.peak_db[0].max(self.peak_db[1]),
            self.hold[0].peak_hold_db.max(self.hold[1].peak_hold_db),
        )
    }
}

/// The meters of every strip.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MeterState {
    pub slots: [StripMeter; STRIP_COUNT],
    live: LiveSlots,
}

impl Default for MeterState {
    fn default() -> Self {
        let mut live = [None; STRIP_COUNT];
        live[MASTER_INDEX] = Some(0);
        Self {
            slots: [StripMeter::default(); STRIP_COUNT],
            live,
        }
    }
}

impl MeterState {
    /// Back to the floor with no clip baseline (a new engine or a new project
    /// starts counting afresh).
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    /// Calls `read` once per live slot and advances that slot by `dt_s`
    /// seconds. A slot whose strip appeared, vanished or was replaced by
    /// another one since the last poll starts over, so a reused slot never
    /// inherits the old strip's meter.
    pub fn poll(
        &mut self,
        dt_s: f32,
        live: &LiveSlots,
        mut read: impl FnMut(usize) -> MeterReading,
    ) {
        for (i, (slot, id)) in self.slots.iter_mut().zip(live).enumerate() {
            if *id != self.live[i] {
                *slot = StripMeter::default();
                self.live[i] = *id;
            }
            if id.is_some() {
                slot.advance(dt_s, &read(i));
            }
        }
    }

    /// Clears the clip latch of one strip (the `c` key).
    pub fn clear_clip(&mut self, slot: usize) {
        if let Some(m) = self.slots.get_mut(slot) {
            m.clip_latched = false;
        }
    }

    /// Clears every clip latch (the `C` key).
    pub fn clear_all_clips(&mut self) {
        for m in &mut self.slots {
            m.clip_latched = false;
        }
    }

    /// The master strip's meter.
    pub fn master(&self) -> &StripMeter {
        &self.slots[MASTER_INDEX]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn live_with(slots: &[usize]) -> LiveSlots {
        let mut live = [None; STRIP_COUNT];
        live[MASTER_INDEX] = Some(0);
        for &s in slots {
            live[s] = Some(s as u32 + 1);
        }
        live
    }

    fn peak(linear: f32) -> MeterReading {
        MeterReading {
            peak_l: linear,
            peak_r: linear,
            ..MeterReading::default()
        }
    }

    fn rms(linear: f32) -> MeterReading {
        MeterReading {
            rms_l: linear,
            rms_r: linear,
            ..MeterReading::default()
        }
    }

    /// Polls slot 0 only, feeding `first` once and then silence per step.
    fn poll_one(state: &mut MeterState, dt_s: f32, reading: MeterReading) {
        state.poll(dt_s, &live_with(&[0]), |i| {
            if i == 0 {
                reading
            } else {
                MeterReading::default()
            }
        });
    }

    #[test]
    fn strip_peak_falls_20_db_per_s() {
        let mut state = MeterState::default();
        poll_one(&mut state, 0.016, peak(1.0));
        assert_eq!(state.slots[0].peak_db, [0.0, 0.0]);
        poll_one(&mut state, 0.5, MeterReading::default());
        for peak in state.slots[0].peak_db {
            assert!((peak - -10.0).abs() < 1e-4);
        }
        poll_one(&mut state, 100.0, MeterReading::default());
        assert_eq!(state.slots[0].peak_db, [METER_FLOOR_DB; 2]);
    }

    #[test]
    fn strip_hold_1_5_s_then_falls() {
        let mut state = MeterState::default();
        poll_one(&mut state, 0.016, peak(1.0));
        for _ in 0..15 {
            poll_one(&mut state, 0.1, MeterReading::default());
        }
        let m = &state.slots[0];
        assert_eq!(m.hold[0].peak_hold_db, 0.0, "held until 1.5 s");
        assert!(m.peak_db[0] < -29.0, "the bar fell meanwhile");
        poll_one(&mut state, 0.5, MeterReading::default());
        let held = state.slots[0].hold[1].peak_hold_db;
        assert!((held - -10.0).abs() < 1e-3, "{held}");
    }

    #[test]
    fn rms_smoothing_300ms_time_constant() {
        let mut one = MeterState::default();
        poll_one(&mut one, 0.3, rms(1.0));
        let want = 1.0 - (-1.0f32).exp();
        assert!((one.slots[0].rms_sq[0] - want).abs() < 1e-5);
        let db = dsp::db::gain_to_db(want.sqrt());
        assert!((one.slots[0].rms_db[0] - db).abs() < 1e-3);
        // The same time in small steps lands on the same value.
        let mut many = MeterState::default();
        for _ in 0..10 {
            poll_one(&mut many, 0.03, rms(1.0));
        }
        assert!((many.slots[0].rms_sq[1] - want).abs() < 1e-4);
    }

    #[test]
    fn gr_falls_20_db_per_s_and_stays_non_negative() {
        let mut state = MeterState::default();
        let gr = |db| MeterReading {
            gr_db: db,
            ..MeterReading::default()
        };
        poll_one(&mut state, 0.016, gr(12.0));
        assert_eq!(state.slots[0].gr_db, 12.0);
        poll_one(&mut state, 0.25, gr(0.0));
        assert!((state.slots[0].gr_db - 7.0).abs() < 1e-4);
        poll_one(&mut state, 10.0, gr(0.0));
        assert_eq!(state.slots[0].gr_db, 0.0);
    }

    fn clips(count: u32) -> MeterReading {
        MeterReading {
            clip_count: count,
            ..MeterReading::default()
        }
    }

    #[test]
    fn clip_latch_sets_on_count_change_and_c_clears() {
        let mut state = MeterState::default();
        poll_one(&mut state, 0.016, clips(7));
        assert!(
            !state.slots[0].clip_latched,
            "the first reading is the baseline"
        );
        poll_one(&mut state, 0.016, clips(7));
        assert!(!state.slots[0].clip_latched, "no change, no latch");
        poll_one(&mut state, 0.016, clips(9));
        assert!(state.slots[0].clip_latched);
        poll_one(&mut state, 0.016, clips(9));
        assert!(state.slots[0].clip_latched, "it stays until cleared");
        state.slots[MASTER_INDEX].clip_latched = true;
        state.clear_clip(0);
        assert!(!state.slots[0].clip_latched && state.slots[MASTER_INDEX].clip_latched);
        state.slots[0].clip_latched = true;
        state.clear_all_clips();
        assert!(state.slots.iter().all(|m| !m.clip_latched));
    }

    #[test]
    fn clip_baseline_after_reset_does_not_latch() {
        let mut state = MeterState::default();
        poll_one(&mut state, 0.016, clips(3));
        state.reset();
        // A rebuilt engine reports 0, or any count: only the baseline.
        poll_one(&mut state, 0.016, clips(0));
        poll_one(&mut state, 0.016, clips(0));
        assert!(!state.slots[0].clip_latched);
        assert_eq!(state.slots[0].last_clip, Some(0));
    }

    #[test]
    fn state_resets_when_a_strip_appears_or_vanishes() {
        let mut state = MeterState::default();
        poll_one(&mut state, 0.016, clips(1));
        poll_one(&mut state, 0.016, peak(1.0));
        poll_one(&mut state, 0.016, clips(2));
        assert!(state.slots[0].clip_latched && state.slots[0].peak_db[0] > -60.0);
        // The strip vanishes: its state is back to the default and unread.
        let mut reads = 0;
        state.poll(0.016, &live_with(&[]), |_| {
            reads += 1;
            MeterReading::default()
        });
        assert_eq!(reads, 1, "only the master is read");
        assert_eq!(state.slots[0], StripMeter::default());
        // A new strip in the same slot starts with a fresh baseline.
        poll_one(&mut state, 0.016, clips(5));
        assert_eq!(state.slots[0].last_clip, Some(5));
        assert!(!state.slots[0].clip_latched);
    }

    #[test]
    fn a_strip_replaced_between_polls_starts_fresh() {
        let mut state = MeterState::default();
        poll_one(&mut state, 0.016, clips(1));
        poll_one(&mut state, 0.016, clips(2));
        assert!(state.slots[0].clip_latched);
        // Another strip (id 99) took slot 0 before the next poll.
        let mut live = live_with(&[0]);
        live[0] = Some(99);
        state.poll(0.016, &live, |_| clips(7));
        assert!(!state.slots[0].clip_latched);
        assert_eq!(state.slots[0].last_clip, Some(7));
    }

    #[test]
    fn each_slot_taken_once_per_tick() {
        let mut state = MeterState::default();
        let mut taken = [0u32; STRIP_COUNT];
        state.poll(0.016, &live_with(&[0, 3, 64, 71]), |i| {
            taken[i] += 1;
            MeterReading::default()
        });
        for (i, n) in taken.iter().enumerate() {
            let want = u32::from([0, 3, 64, 71, MASTER_INDEX].contains(&i));
            assert_eq!(*n, want, "slot {i}");
        }
    }

    #[test]
    fn absurd_readings_stay_finite_and_the_meter_recovers() {
        let absurd = [1e30, f32::INFINITY, f32::NEG_INFINITY, f32::NAN];
        for v in absurd {
            let mut state = MeterState::default();
            let reading = MeterReading {
                peak_l: v,
                peak_r: v,
                rms_l: v,
                rms_r: v,
                gr_db: v,
                ..MeterReading::default()
            };
            poll_one(&mut state, 0.016, reading);
            poll_one(&mut state, 0.016, rms(0.5));
            let m = &state.slots[0];
            let shown = m.peak_db.iter().chain(&m.rms_db).chain(&m.rms_sq);
            assert!(shown.chain([&m.gr_db]).all(|x| x.is_finite()), "{v}: {m:?}");
            for _ in 0..400 {
                poll_one(&mut state, 0.1, MeterReading::default());
            }
            let m = &state.slots[0];
            assert_eq!(m.peak_db, [METER_FLOOR_DB; 2], "{v}");
            assert_eq!(m.gr_db, 0.0, "{v}");
            assert_eq!(m.rms_db, [METER_FLOOR_DB; 2], "{v}");
        }
    }

    #[test]
    fn nan_readings_stay_finite() {
        let mut state = MeterState::default();
        poll_one(&mut state, 0.016, rms(f32::NAN));
        let m = &state.slots[0];
        assert!(m.rms_sq.iter().chain(&m.rms_db).all(|v| v.is_finite()));
    }
}
