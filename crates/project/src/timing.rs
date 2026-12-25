//! Musical time (PLAN.md 2.2).
//!
//! Positions are integer ticks, never accumulated floating-point time.

use crate::model::TempoPoint;
use crate::validate::clamp_bpm;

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

/// Length of one bar in ticks for `time_signature` (numerator, denominator).
///
/// Unlike [`bar_ticks`] this never panics and never returns zero: a zero
/// numerator or denominator counts as 1, so the result is a valid grid size.
#[must_use]
pub fn bar_len_ticks(time_signature: (u8, u8)) -> Tick {
    bar_ticks(time_signature.0.max(1), time_signature.1.max(1))
}

/// Length of one beat (one denominator note) in ticks, at least 1.
#[must_use]
pub fn beat_len_ticks(time_signature: (u8, u8)) -> Tick {
    (PPQ * 4 / Tick::from(time_signature.1.max(1))).max(1)
}

/// A tick as bar, beat and ticks into the beat, for display (bar and beat count from 1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BarPos {
    /// 1-based bar. Ticks before the song start give bars 0, -1, ...
    pub bar: i64,
    /// 1-based beat inside the bar.
    pub beat: u32,
    /// Ticks since the start of the beat.
    pub tick_in_beat: u32,
}

/// The bar, beat and tick of `tick` for `time_signature`.
#[must_use]
pub fn bar_pos(tick: Tick, time_signature: (u8, u8)) -> BarPos {
    let bar_len = bar_len_ticks(time_signature);
    let beat_len = beat_len_ticks(time_signature);
    let in_bar = tick.rem_euclid(bar_len);
    BarPos {
        bar: tick.div_euclid(bar_len).saturating_add(1),
        beat: u32::try_from(in_bar / beat_len + 1).unwrap_or(u32::MAX),
        tick_in_beat: u32::try_from(in_bar % beat_len).unwrap_or(0),
    }
}

/// The first tick of the bar with 0-based index `bar_index0` (negative: before the song).
#[must_use]
pub fn tick_of_bar(bar_index0: i64, time_signature: (u8, u8)) -> Tick {
    bar_index0.saturating_mul(bar_len_ticks(time_signature))
}

/// The largest multiple of `grid_ticks` that is `<= tick`. A grid below 1 counts as 1.
#[must_use]
pub fn snap_floor(tick: Tick, grid_ticks: Tick) -> Tick {
    let grid = grid_ticks.max(1);
    tick.div_euclid(grid).saturating_mul(grid)
}

/// The multiple of `grid_ticks` nearest to `tick`; a tie rounds up.
#[must_use]
pub fn snap_nearest(tick: Tick, grid_ticks: Tick) -> Tick {
    let grid = grid_ticks.max(1);
    let floor = snap_floor(tick, grid);
    if (tick - floor) * 2 >= grid {
        floor.saturating_add(grid)
    } else {
        floor
    }
}

/// One constant-tempo stretch of the song, converted to frames for one sample rate.
///
/// The sample rate is stored in the segment (rather than passed to every call) so
/// that `frame_of` and `tick_of` need only the segment list. A device rate change
/// rebuilds the list with [`tempo_segments`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TempoSeg {
    /// First tick of the segment.
    pub tick: Tick,
    /// Frame at `tick` (song frame 0 is tick 0; negative ticks give negative frames).
    pub start_frame: i64,
    /// Tempo in quarter notes per minute, clamped to `20..=999`.
    pub bpm: f32,
    /// Sample rate the frames are expressed in.
    pub sample_rate: u32,
}

/// Frames per tick for a tempo (f64, exact enough that one rounding per call is all the error).
fn frames_per_tick(bpm: f32, sample_rate: u32) -> f64 {
    60.0 * f64::from(sample_rate) / (f64::from(bpm) * PPQ as f64)
}

/// Exact (unrounded) frames `ticks` ticks long at a tempo.
fn exact_frames(bpm: f32, sample_rate: u32, ticks: Tick) -> f64 {
    // Whole-song f64 math: |tick| <= 2^40 keeps the product well inside 2^53 precision
    // for the sample rates in use.
    ticks as f64 * 60.0 * f64::from(sample_rate) / (f64::from(bpm) * PPQ as f64)
}

/// Frames from the segment origin to `tick`, rounded to the nearest frame.
fn frames_from(seg: &TempoSeg, tick: Tick) -> i64 {
    exact_frames(seg.bpm, seg.sample_rate, tick - seg.tick).round() as i64
}

/// Builds the segment list for `points` (sorted by tick, as validation guarantees).
///
/// Each segment origin is the exact (f64) running sum of the previous
/// segments' lengths, rounded once. Rounding never feeds into the next
/// origin, so the error of any `start_frame` stays within half a frame
/// however many tempo points there are, and [`frame_of`] adds at most half a
/// frame more. Tempos are clamped to `20..=999` bpm. An empty `points` gives
/// an empty list.
#[must_use]
pub fn tempo_segments(points: &[TempoPoint], sample_rate: u32) -> Vec<TempoSeg> {
    let mut segs: Vec<TempoSeg> = Vec::with_capacity(points.len());
    // Exact origin (in frames) of the last segment.
    let mut origin = 0.0_f64;
    for p in points {
        let bpm = clamp_bpm(p.bpm);
        origin = match segs.last() {
            // Before the first point the first point's own tempo extrapolates from tick 0.
            None => exact_frames(bpm, sample_rate, p.tick),
            Some(prev) => origin + exact_frames(prev.bpm, sample_rate, p.tick - prev.tick),
        };
        segs.push(TempoSeg {
            tick: p.tick,
            start_frame: origin.round() as i64,
            bpm,
            sample_rate,
        });
    }
    segs
}

/// The segment governing `tick`: the last with `seg.tick <= tick`, else the first.
fn seg_for_tick(tick: Tick, segs: &[TempoSeg]) -> Option<&TempoSeg> {
    let i = segs.partition_point(|s| s.tick <= tick);
    segs.get(i.saturating_sub(1))
}

/// Frame of a tick. Ticks before the first segment extrapolate from it, and
/// negative ticks are allowed (count-in). Returns 0 for an empty list.
#[must_use]
pub fn frame_of(tick: Tick, segs: &[TempoSeg]) -> i64 {
    seg_for_tick(tick, segs).map_or(0, |s| s.start_frame.saturating_add(frames_from(s, tick)))
}

/// The largest tick whose [`frame_of`] is `<= frame` (the exact inverse on the
/// tick grid). Returns 0 for an empty list.
///
/// Uses the closed-form estimate for the governing segment, then corrects it by
/// stepping, so rounding at segment boundaries cannot make it off by one.
#[must_use]
pub fn tick_of(frame: i64, segs: &[TempoSeg]) -> Tick {
    let i = segs.partition_point(|s| s.start_frame <= frame);
    let Some(seg) = segs.get(i.saturating_sub(1)) else {
        return 0;
    };
    let fpt = frames_per_tick(seg.bpm, seg.sample_rate);
    let est = ((frame - seg.start_frame) as f64 / fpt).floor() as i64;
    let mut t = seg.tick.saturating_add(est);
    while frame_of(t.saturating_add(1), segs) <= frame && t < Tick::MAX {
        t += 1;
    }
    while frame_of(t, segs) > frame && t > Tick::MIN {
        t -= 1;
    }
    t
}

/// The fractional tick at `frame`, for reading a value that changes along the
/// song. It is computed from the tempo segment's origin each time, so nothing
/// accumulates, and it is never below `tick_of(frame)`: [`frame_of`] rounds,
/// and every tick with `frame_of(tick) <= frame` counts as reached. Returns 0
/// for an empty list.
#[must_use]
pub fn tick_at(frame: i64, segs: &[TempoSeg]) -> f64 {
    let i = segs.partition_point(|s| s.start_frame <= frame);
    let Some(seg) = segs.get(i.saturating_sub(1)) else {
        return 0.0;
    };
    let ticks =
        frame.saturating_sub(seg.start_frame) as f64 / frames_per_tick(seg.bpm, seg.sample_rate);
    (seg.tick as f64 + ticks).max(tick_of(frame, segs) as f64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pts(v: &[(Tick, f32)]) -> Vec<TempoPoint> {
        v.iter()
            .map(|&(tick, bpm)| TempoPoint { tick, bpm })
            .collect()
    }

    #[test]
    fn one_beat_at_120_is_half_a_second() {
        let segs = tempo_segments(&pts(&[(0, 120.0)]), 48_000);
        assert_eq!(frame_of(PPQ, &segs), 24_000);
        assert_eq!(frame_of(0, &segs), 0);
        assert_eq!(frame_of(-PPQ, &segs), -24_000, "count-in extrapolates");
    }

    #[test]
    fn tempo_change_is_exact_at_the_boundary() {
        // 4 beats at 120 = 2 s; then 60 bpm: 1 beat = 1 s.
        let segs = tempo_segments(&pts(&[(0, 120.0), (4 * PPQ, 60.0)]), 48_000);
        assert_eq!(segs[1].start_frame, 96_000);
        assert_eq!(frame_of(4 * PPQ, &segs), 96_000);
        assert_eq!(frame_of(5 * PPQ, &segs), 96_000 + 48_000);
        assert_eq!(frame_of(4 * PPQ - 1, &segs), 96_000 - 25);
    }

    #[test]
    fn first_segment_not_at_zero_extrapolates_backwards() {
        let segs = tempo_segments(&pts(&[(PPQ, 120.0)]), 48_000);
        assert_eq!(segs[0].start_frame, 24_000);
        assert_eq!(frame_of(0, &segs), 0);
    }

    #[test]
    fn empty_list_is_harmless() {
        assert_eq!(frame_of(100, &[]), 0);
        assert_eq!(tick_of(100, &[]), 0);
    }

    #[test]
    fn bpm_is_clamped_and_nan_safe() {
        let segs = tempo_segments(&pts(&[(0, f32::NAN), (PPQ, 1.0e9)]), 48_000);
        assert!(segs.iter().all(|s| (20.0..=999.0).contains(&s.bpm)));
    }

    const RATES: [u32; 4] = [22_050, 44_100, 48_000, 96_000];

    #[test]
    fn frame_of_is_monotonic_and_strict_when_a_tick_is_a_frame() {
        let p = pts(&[(0, 999.0), (1000, 20.0), (5000, 333.3), (9000, 999.0)]);
        let segs = tempo_segments(&p, 22_050);
        assert!(frames_per_tick(999.0, 22_050) >= 1.0);
        let mut prev = frame_of(-3000, &segs);
        for t in -2999..20_000 {
            let f = frame_of(t, &segs);
            assert!(f > prev, "tick {t}: {f} <= {prev}");
            prev = f;
        }
    }

    #[test]
    fn tick_of_inverts_frame_of() {
        let p = pts(&[
            (0, 120.0),
            (3840, 97.3),
            (10_000, 999.0),
            (50_000, 20.0),
            (90_000, 187.5),
        ]);
        for sr in RATES {
            let segs = tempo_segments(&p, sr);
            let mut t = -5000;
            while t < 200_000 {
                assert_eq!(tick_of(frame_of(t, &segs), &segs), t, "sr {sr} tick {t}");
                t += 7;
            }
            for b in &segs {
                assert_eq!(tick_of(b.start_frame, &segs), b.tick);
                assert_eq!(tick_of(b.start_frame - 1, &segs), b.tick - 1);
            }
        }
    }

    #[test]
    fn tick_of_with_sub_frame_ticks_takes_the_largest() {
        // 999 bpm at 22050: 1.38 frames per tick is fine, but 20 bpm at 96k is 288;
        // to get < 1 frame per tick, use a tiny rate.
        let segs = tempo_segments(&pts(&[(0, 999.0)]), 1000);
        for f in 0..200 {
            let t = tick_of(f, &segs);
            assert!(frame_of(t, &segs) <= f);
            assert!(frame_of(t + 1, &segs) > f);
        }
    }

    #[test]
    fn long_songs_do_not_drift() {
        let t_end: Tick = 1_000_000_000;
        for sr in RATES {
            // One tempo for the whole song, split into many segments of the same bpm.
            let one = tempo_segments(&pts(&[(0, 137.0)]), sr);
            let many: Vec<_> = (0..1000).map(|i| (i * 1_000_000, 137.0)).collect();
            let many = tempo_segments(&pts(&many), sr);
            let direct =
                (t_end as f64 * 60.0 * f64::from(sr) / (137.0 * PPQ as f64)).round() as i64;
            assert_eq!(frame_of(t_end, &one), direct);
            // Segment origins are exact sums rounded once, so splitting never adds error.
            let diff = (frame_of(t_end, &many) - direct).abs();
            assert!(diff <= 1, "sr {sr}: drift {diff}");
        }
    }

    #[test]
    fn many_close_tempo_points_do_not_accumulate_rounding() {
        // 100,000 points 7 ticks apart: the old per-segment rounding drifted by ~26,000 frames.
        let many: Vec<_> = (0..100_000).map(|i| (i * 7, 137.0)).collect();
        let segs = tempo_segments(&pts(&many), 48_000);
        let t_end: Tick = 99_999 * 7 + 3;
        let direct = (t_end as f64 * 60.0 * 48_000.0 / (137.0 * PPQ as f64)).round() as i64;
        let diff = (frame_of(t_end, &segs) - direct).abs();
        assert!(diff <= 1, "drift {diff}");
    }

    #[test]
    fn tick_at_has_reached_every_tick_whose_frame_has_come() {
        let segs = tempo_segments(&pts(&[(0, 130.0)]), 48_000);
        assert_eq!(frame_of(240, &segs), 5538, "rounded down from 5538.46");
        assert_eq!(tick_at(5538, &segs), 240.0);
        let before = tick_at(5537, &segs);
        assert!(before > 239.9 && before < 240.0, "{before}");
        assert_eq!(tick_at(100, &[]), 0.0);
    }

    #[test]
    fn tick_at_is_fractional_monotonic_and_follows_tempo_changes() {
        let segs = tempo_segments(&pts(&[(0, 130.0), (1000, 77.7), (5000, 999.0)]), 44_100);
        let mut prev = tick_at(-500, &segs);
        for frame in -499..200_000 {
            let tick = tick_at(frame, &segs);
            let whole = tick_of(frame, &segs);
            assert!(tick > prev, "frame {frame}");
            assert!(tick >= whole as f64 && tick < (whole + 1) as f64 + 0.05);
            prev = tick;
        }
    }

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
