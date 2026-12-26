//! The sweep of a modulation effect (PLAN.md 5.3): where its LFO stands, as a
//! fraction of a cycle.
//!
//! The phase is an integer (one cycle is 2^64), so nothing drifts and a run of
//! frames ends at the same phase however it is cut up. A synced sweep takes its
//! phase from the song position while the song runs, so a seek, a loop and an
//! export hear the same phase at the same tick. It runs on at the tempo's rate
//! while the song is stopped. A free sweep runs at its rate in Hz and is not
//! locked to the song.

use std::ops::Range;

use project::note_len::NOTE_LENGTHS;
use project::timing::{PPQ, Tick};

use crate::instrument::BeatClock;

/// Frames from one control point to the next. An effect works out its
/// modulation target there and interpolates it per frame.
pub const CONTROL_FRAMES: usize = 16;

/// One cycle of the phase accumulator, 2^64.
const CYCLE: f64 = 18_446_744_073_709_551_616.0;

/// A phase as cycles, `0..1`.
#[inline]
#[must_use]
pub fn cycles(phase: u64) -> f64 {
    // The top 53 bits, which an f64 holds exactly, so it never rounds up to 1.
    (phase >> 11) as f64 / (CYCLE / 2048.0)
}

/// `cycles`, whole cycles dropped, as a phase. Also for a negative position,
/// as in a count-in.
#[inline]
fn phase_of(cycles: f64) -> u64 {
    ((cycles - cycles.floor()) * CYCLE) as u64
}

/// The segment of a block that ends in one control point.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ControlPoint {
    /// The frames of the segment.
    pub frames: Range<usize>,
    /// The phase at `frames.end`.
    pub phase: u64,
}

/// How the phase moves through one block.
#[derive(Debug, Clone, Copy)]
enum Motion {
    /// Stands where the song is; one cycle is `length` ticks.
    Locked { clock: BeatClock, length: Tick },
    /// Runs on from `from`, `step` per frame.
    Running { from: u64, step: u64 },
}

impl Motion {
    #[inline]
    fn at(&self, frame: usize) -> u64 {
        match self {
            Self::Locked { clock, length } => phase_of(clock.tick_at(frame) / *length as f64),
            Self::Running { from, step } => from.wrapping_add(step.wrapping_mul(frame as u64)),
        }
    }
}

/// The rate, sync setting and phase of one effect's sweep.
#[derive(Debug, Clone)]
pub struct Sweep {
    sample_rate: f32,
    rate_hz: f32,
    /// 0 is off; else `NOTE_LENGTHS[sync - 1]` is one cycle.
    sync: usize,
    phase: u64,
}

impl Sweep {
    /// A free sweep at `rate_hz`, at the start of its cycle.
    #[must_use]
    pub fn new(sample_rate: f32, rate_hz: f32) -> Self {
        Self {
            sample_rate,
            rate_hz,
            sync: 0,
            phase: 0,
        }
    }

    pub fn set_sample_rate(&mut self, sample_rate: f32) {
        self.sample_rate = sample_rate;
    }

    /// The free rate. A synced sweep ignores it.
    pub fn set_rate_hz(&mut self, rate_hz: f32) {
        self.rate_hz = rate_hz;
    }

    /// 0 for free, else one past the index into `NOTE_LENGTHS`. A larger value
    /// counts as the last.
    pub fn set_sync(&mut self, sync: usize) {
        self.sync = sync.min(NOTE_LENGTHS.len());
    }

    /// Back to the start of the cycle.
    pub fn reset(&mut self) {
        self.phase = 0;
    }

    /// The phase at frame 0 of the block of `clock`.
    #[must_use]
    pub fn phase_now(&self, clock: &BeatClock) -> u64 {
        self.motion(clock).at(0)
    }

    /// Takes the sweep through a block of `n` frames and gives its control
    /// points: one every [`CONTROL_FRAMES`], and one at the end.
    pub fn block(
        &mut self,
        clock: &BeatClock,
        n: usize,
    ) -> impl Iterator<Item = ControlPoint> + use<> {
        let motion = self.motion(clock);
        // A locked sweep leaves its phase behind, so stopping does not jump.
        self.phase = motion.at(n);
        (0..n).step_by(CONTROL_FRAMES).map(move |start| {
            let end = (start + CONTROL_FRAMES).min(n);
            ControlPoint {
                frames: start..end,
                phase: motion.at(end),
            }
        })
    }

    fn motion(&self, clock: &BeatClock) -> Motion {
        let length = self.sync.checked_sub(1).map(|i| NOTE_LENGTHS[i].1);
        let hz = match length {
            Some(length) if clock.running => {
                return Motion::Locked {
                    clock: *clock,
                    length,
                };
            }
            Some(length) => f64::from(clock.bpm) / 60.0 * (PPQ as f64 / length as f64),
            None => f64::from(self.rate_hz),
        };
        Motion::Running {
            from: self.phase,
            step: (hz / f64::from(self.sample_rate) * CYCLE) as u64,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;
    /// `NOTE_LENGTHS` 1/4, one past its index.
    const QUARTER: usize = 6;

    /// A running clock at 120 bpm (25 frames a tick) from `tick`.
    fn running(tick: f64) -> BeatClock {
        BeatClock {
            running: true,
            tick,
            ticks_per_frame: 0.04,
            ..BeatClock::default()
        }
    }

    fn synced() -> Sweep {
        let mut sweep = Sweep::new(SR, 1.0);
        sweep.set_sync(QUARTER);
        sweep
    }

    fn points(sweep: &mut Sweep, clock: &BeatClock, n: usize) -> Vec<ControlPoint> {
        sweep.block(clock, n).collect()
    }

    /// `phase` is `expected` cycles, to within rounding.
    fn assert_cycles(phase: u64, expected: f64) {
        let off = (cycles(phase) - expected + 0.5).rem_euclid(1.0) - 0.5;
        assert!(off.abs() < 1e-9, "{} not {expected}", cycles(phase));
    }

    #[test]
    fn control_points_are_every_16_frames_and_at_the_end() {
        let mut sweep = Sweep::new(SR, 1.0);
        let frames: Vec<Range<usize>> = sweep
            .block(&BeatClock::default(), 40)
            .map(|p| p.frames)
            .collect();
        assert_eq!(frames, [0..16, 16..32, 32..40]);
    }

    #[test]
    fn a_free_sweep_runs_at_its_rate_whatever_the_song_does() {
        let mut sweep = Sweep::new(SR, 3.0);
        for block in 0..750 {
            let clock = running(f64::from(block) * 17.0);
            for p in sweep.block(&clock, 64) {
                let at = block as usize * 64 + p.frames.end;
                assert_cycles(p.phase, 3.0 * at as f64 / f64::from(SR));
            }
        }
    }

    #[test]
    fn a_synced_sweep_that_runs_stands_where_the_song_is() {
        let clock = running(1200.0);
        let mut fresh = synced();
        let mut used = synced();
        used.block(&BeatClock::default(), 1000).for_each(drop);
        let got = points(&mut used, &clock, 64);
        assert_eq!(got, points(&mut fresh, &clock, 64), "history is forgotten");
        for p in got {
            assert_cycles(p.phase, (1200.0 + 0.04 * p.frames.end as f64) / 960.0);
        }
    }

    #[test]
    fn a_count_in_has_negative_ticks() {
        let mut sweep = synced();
        assert_cycles(sweep.phase_now(&running(-240.0)), 0.75);
        for p in sweep.block(&running(-1.0), 64) {
            assert_cycles(p.phase, (0.04 * p.frames.end as f64 - 1.0) / 960.0);
        }
    }

    #[test]
    fn a_loop_wrap_inside_a_block_moves_the_phase() {
        // The loop ends at frame 20 and starts again half a cycle on, where
        // running straight ahead would not be.
        let clock = BeatClock {
            wrap: Some((20, 480.0)),
            ..running(2879.2)
        };
        let got = points(&mut synced(), &clock, 64);
        assert_cycles(got[0].phase, (2879.2 + 16.0 * 0.04) / 960.0);
        for p in &got[1..] {
            assert_cycles(p.phase, 0.5 + (p.frames.end - 20) as f64 * 0.04 / 960.0);
        }
    }

    #[test]
    fn a_stopped_synced_sweep_runs_at_the_tempo_from_where_it_was() {
        let mut sweep = synced();
        sweep.block(&running(240.0), 64).for_each(drop);
        let stopped = BeatClock {
            bpm: 90.0,
            ..BeatClock::default()
        };
        let from = (240.0 + 64.0 * 0.04) / 960.0;
        assert_cycles(sweep.phase_now(&stopped), from);
        for p in sweep.block(&stopped, 64) {
            // 90 bpm is 1.5 quarters a second.
            assert_cycles(p.phase, from + 1.5 * p.frames.end as f64 / f64::from(SR));
        }
    }

    #[test]
    fn a_run_ends_at_the_same_phase_however_it_is_cut() {
        let mut whole = Sweep::new(SR, 7.3);
        whole.block(&BeatClock::default(), 4096).for_each(drop);
        for size in [1, 17, 64, 512, 1021] {
            let mut cut = Sweep::new(SR, 7.3);
            let mut left = 4096;
            while left > 0 {
                let n = size.min(left);
                cut.block(&BeatClock::default(), n).for_each(drop);
                left -= n;
            }
            assert_eq!(cut.phase, whole.phase, "{size}");
        }
    }

    #[test]
    fn reset_and_out_of_range_settings() {
        let mut sweep = synced();
        sweep.block(&running(500.0), 64).for_each(drop);
        sweep.reset();
        assert_eq!(sweep.phase, 0);
        sweep.set_sync(usize::MAX);
        assert_eq!(sweep.sync, NOTE_LENGTHS.len());
        sweep.set_sync(0);
        sweep.set_rate_hz(-1.0);
        sweep.block(&BeatClock::default(), 64).for_each(drop);
        assert_eq!(sweep.phase, 0, "a negative rate stands still");
        assert!(cycles(u64::MAX) < 1.0);
    }
}
