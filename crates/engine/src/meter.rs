//! Level meters (PLAN.md 5.5): the audio thread accumulates per callback in a
//! [`MeterAcc`] and publishes it with atomics into a [`MeterSlot`]; the UI
//! reads with [`MeterSlot::take`].
//!
//! Peaks and gain reduction are non-negative floats, so their bit patterns
//! order like integers and `fetch_max` keeps the true maximum since the UI's
//! last read, even when the UI reads far less often than the callbacks run.

use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

use dsp::BLOCK;

use crate::master::MasterStats;

/// Track meter slots (one per track strip).
pub const METER_TRACKS: usize = 64;
/// Return meter slots.
pub const METER_RETURNS: usize = 8;

/// One meter's published values (f32 bits; peaks and `gr_db` are non-negative).
#[derive(Debug, Default)]
pub struct MeterSlot {
    peak_l: AtomicU32,
    peak_r: AtomicU32,
    rms_l: AtomicU32,
    rms_r: AtomicU32,
    clip_count: AtomicU32,
    gr_db: AtomicU32,
}

/// What [`MeterSlot::take`] returns.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct MeterReading {
    /// Highest sample peak since the previous `take`.
    pub peak_l: f32,
    pub peak_r: f32,
    /// RMS of the latest published callback.
    pub rms_l: f32,
    pub rms_r: f32,
    /// Samples over full scale since the engine started: strips count
    /// `|x| > 1.0`, the master `|x| >= 1.0`. Only ever grows, but it is a
    /// `u32` and wraps (after about 12 h of constant clipping at 96 kHz,
    /// stereo), so compare two readings with `!=`, never with `>`.
    pub clip_count: u32,
    /// Largest gain reduction since the previous `take`, in dB: the strip's
    /// loudest compressor insert on a track or return, and on the master the
    /// larger of the limiter and the master's inserts (sampled per block).
    pub gr_db: f32,
}

/// The audio thread's running totals for one slot between two publishes.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct MeterAcc {
    peak_l: f32,
    peak_r: f32,
    sum_sq_l: f64,
    sum_sq_r: f64,
    frames: u32,
    clips: u32,
    gr_db: f32,
}

impl MeterAcc {
    /// Adds one rendered block. `clips` counts `|x| > 1.0`.
    pub(crate) fn add_block(&mut self, l: &[f32; BLOCK], r: &[f32; BLOCK]) {
        let (pl, sl, cl) = scan(l, |x| x > 1.0);
        let (pr, sr, cr) = scan(r, |x| x > 1.0);
        self.peak_l = self.peak_l.max(pl);
        self.peak_r = self.peak_r.max(pr);
        self.sum_sq_l += sl;
        self.sum_sq_r += sr;
        self.clips += cl + cr;
        self.frames += BLOCK as u32;
    }

    /// Adds one block measured by the master chain (clips are `>= 1.0` there).
    pub(crate) fn add_master(&mut self, s: &MasterStats) {
        self.peak_l = self.peak_l.max(s.peak_l);
        self.peak_r = self.peak_r.max(s.peak_r);
        self.sum_sq_l += s.sum_sq_l;
        self.sum_sq_r += s.sum_sq_r;
        self.clips += s.clips;
        self.note_gr_db(s.gr_db);
        self.frames += BLOCK as u32;
    }

    pub(crate) fn note_gr_db(&mut self, db: f32) {
        self.gr_db = self.gr_db.max(db);
    }

    /// The largest gain reduction noted so far; resets it to 0.
    pub(crate) fn take_gr_db(&mut self) -> f32 {
        std::mem::take(&mut self.gr_db)
    }
}

/// Peak, sum of squares and over-count of one channel.
fn scan(ch: &[f32; BLOCK], over: impl Fn(f32) -> bool) -> (f32, f64, u32) {
    let mut peak = 0.0f32;
    let mut sum_sq = 0.0f64;
    let mut clips = 0;
    for &x in ch {
        let a = x.abs();
        peak = peak.max(a);
        sum_sq += f64::from(x) * f64::from(x);
        clips += u32::from(over(a));
    }
    (peak, sum_sq, clips)
}

impl MeterSlot {
    /// Audio thread: publishes and resets `acc`. A callback that completed no
    /// block (`frames == 0`, e.g. 1 or 17 frames) touches nothing.
    pub(crate) fn publish(&self, acc: &mut MeterAcc) {
        if acc.frames == 0 {
            return;
        }
        let frames = f64::from(acc.frames);
        let rms = |sum_sq: f64| {
            let v = (sum_sq / frames).sqrt() as f32;
            if v.is_finite() { v } else { 0.0 }
        };
        fetch_max_f32(&self.peak_l, acc.peak_l);
        fetch_max_f32(&self.peak_r, acc.peak_r);
        fetch_max_f32(&self.gr_db, acc.gr_db);
        self.rms_l.store(rms(acc.sum_sq_l).to_bits(), Relaxed);
        self.rms_r.store(rms(acc.sum_sq_r).to_bits(), Relaxed);
        self.clip_count.fetch_add(acc.clips, Relaxed);
        *acc = MeterAcc::default();
    }

    /// Audio thread: zeroes peaks, gain reduction and RMS (plain stores; a
    /// race with the UI's `take` only loses a reading). `clip_count` stays
    /// monotonic.
    pub(crate) fn clear_levels(&self) {
        for a in [
            &self.peak_l,
            &self.peak_r,
            &self.gr_db,
            &self.rms_l,
            &self.rms_r,
        ] {
            a.store(0, Relaxed);
        }
    }

    /// Audio thread: a removed strip shows silence (RMS 0). Its last peak and
    /// gain reduction stay readable (the retire publish), and are cleared by
    /// `clear_levels` when a strip is installed into the slot.
    pub(crate) fn publish_silent(&self) {
        self.rms_l.store(0, Relaxed);
        self.rms_r.store(0, Relaxed);
    }

    /// UI thread: swaps peaks and gain reduction to 0, loads RMS and clips.
    pub fn take(&self) -> MeterReading {
        let swap = |a: &AtomicU32| f32::from_bits(a.swap(0, Relaxed));
        let load = |a: &AtomicU32| f32::from_bits(a.load(Relaxed));
        MeterReading {
            peak_l: swap(&self.peak_l),
            peak_r: swap(&self.peak_r),
            rms_l: load(&self.rms_l),
            rms_r: load(&self.rms_r),
            clip_count: self.clip_count.load(Relaxed),
            gr_db: swap(&self.gr_db),
        }
    }
}

/// Stores `value` as a maximum; NaN and negative values are ignored.
fn fetch_max_f32(slot: &AtomicU32, value: f32) {
    if value > 0.0 {
        slot.fetch_max(value.to_bits(), Relaxed);
    }
}

/// Every meter the engine publishes.
#[derive(Debug)]
pub struct MeterBank {
    tracks: [MeterSlot; METER_TRACKS],
    returns: [MeterSlot; METER_RETURNS],
    master: MeterSlot,
}

impl Default for MeterBank {
    fn default() -> Self {
        Self {
            tracks: std::array::from_fn(|_| MeterSlot::default()),
            returns: std::array::from_fn(|_| MeterSlot::default()),
            master: MeterSlot::default(),
        }
    }
}

impl MeterBank {
    /// The meter of track slot `slot` (clamped to the last slot).
    #[must_use]
    pub fn track(&self, slot: usize) -> &MeterSlot {
        &self.tracks[slot.min(METER_TRACKS - 1)]
    }

    /// The meter of return slot `slot` (clamped to the last slot).
    #[must_use]
    pub fn return_(&self, slot: usize) -> &MeterSlot {
        &self.returns[slot.min(METER_RETURNS - 1)]
    }

    #[must_use]
    pub fn master(&self) -> &MeterSlot {
        &self.master
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acc_of(l: f32, r: f32, blocks: usize) -> MeterAcc {
        let mut acc = MeterAcc::default();
        for _ in 0..blocks {
            acc.add_block(&[l; BLOCK], &[r; BLOCK]);
        }
        acc
    }

    #[test]
    fn peak_is_max_since_take() {
        let slot = MeterSlot::default();
        for p in [0.2, 0.9, 0.1] {
            slot.publish(&mut acc_of(p, p / 2.0, 1));
        }
        let r = slot.take();
        assert_eq!((r.peak_l, r.peak_r), (0.9, 0.45));
        let r = slot.take();
        assert_eq!((r.peak_l, r.peak_r), (0.0, 0.0));
    }

    #[test]
    fn rms_is_latest() {
        let slot = MeterSlot::default();
        slot.publish(&mut acc_of(0.8, 0.8, 2));
        slot.publish(&mut acc_of(0.5, 0.25, 3));
        let r = slot.take();
        assert!((r.rms_l - 0.5).abs() < 1e-6 && (r.rms_r - 0.25).abs() < 1e-6);
        let again = slot.take();
        assert_eq!(
            (again.rms_l, again.rms_r),
            (r.rms_l, r.rms_r),
            "rms is not reset"
        );
    }

    #[test]
    fn clip_count_is_monotonic() {
        let slot = MeterSlot::default();
        slot.publish(&mut acc_of(1.5, 0.5, 1));
        let first = slot.take().clip_count;
        slot.publish(&mut acc_of(0.5, 0.5, 1));
        let second = slot.take().clip_count;
        slot.publish(&mut acc_of(0.5, 2.0, 2));
        let third = slot.take().clip_count;
        assert_eq!(
            (first, second, third),
            (BLOCK as u32, BLOCK as u32, 3 * BLOCK as u32)
        );
    }

    #[test]
    fn exactly_full_scale_is_not_a_strip_clip_but_is_a_master_clip() {
        let mut acc = acc_of(1.0, 1.0, 1);
        assert_eq!(acc.clips, 0);
        acc.add_master(&MasterStats {
            clips: 3,
            ..MasterStats::default()
        });
        assert_eq!(acc.clips, 3);
    }

    #[test]
    fn removed_strip_publishes_silence() {
        let slot = MeterSlot::default();
        slot.publish(&mut acc_of(0.5, 0.5, 1));
        slot.publish_silent();
        let r = slot.take();
        assert_eq!((r.rms_l, r.rms_r), (0.0, 0.0));
    }

    #[test]
    fn clear_levels_leaves_no_stale_peak_gain_reduction_or_rms() {
        let slot = MeterSlot::default();
        let mut acc = acc_of(0.5, 0.25, 1);
        acc.note_gr_db(6.0);
        slot.publish(&mut acc);
        slot.clear_levels();
        let r = slot.take();
        assert_eq!(
            (r.peak_l, r.peak_r, r.gr_db, r.rms_l, r.rms_r),
            (0.0, 0.0, 0.0, 0.0, 0.0)
        );
    }

    #[test]
    fn a_callback_that_finished_no_block_publishes_nothing() {
        let slot = MeterSlot::default();
        let mut acc = MeterAcc::default();
        acc.note_gr_db(3.0);
        slot.publish(&mut acc);
        assert_eq!(slot.take(), MeterReading::default());
        assert_eq!(acc.gr_db, 3.0, "the accumulator keeps its totals");
    }

    #[test]
    fn publish_resets_the_accumulator_and_stays_finite() {
        let slot = MeterSlot::default();
        let mut acc = acc_of(f32::NAN, 0.5, 1);
        slot.publish(&mut acc);
        let r = slot.take();
        assert!(r.rms_l == 0.0 && r.peak_l.is_finite() && r.peak_r == 0.5);
        assert_eq!((acc.frames, acc.clips), (0, 0));
    }

    #[test]
    fn gain_reduction_keeps_the_maximum() {
        let slot = MeterSlot::default();
        for db in [1.0, 4.0, 2.0] {
            let mut acc = acc_of(0.1, 0.1, 1);
            acc.note_gr_db(db);
            slot.publish(&mut acc);
        }
        assert_eq!(slot.take().gr_db, 4.0);
        assert_eq!(slot.take().gr_db, 0.0);
    }

    #[test]
    fn bank_slots_are_independent() {
        let bank = MeterBank::default();
        bank.track(3).publish(&mut acc_of(0.5, 0.5, 1));
        assert_eq!(
            (
                bank.track(2).take().peak_l,
                bank.return_(3).take().peak_l,
                bank.master().take().peak_l,
                bank.track(3).take().peak_l,
            ),
            (0.0, 0.0, 0.0, 0.5)
        );
    }
}
