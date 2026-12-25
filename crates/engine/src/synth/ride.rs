//! The ride cymbal of an instrument or a drum pad (PLAN.md 3.3). Hits add to
//! what rings. It has no envelope and ignores pitch and note-off: it rings
//! until it is choked or stopped, or has gone unheard.

use std::ops::Range;

use dsp::StereoBuf;
use dsp::ride::{LEVEL, Ride};

use super::VOICE_GAIN;
use super::voice::{BlockParams, CHOKE_S, PANIC_RELEASE_S};

/// A hit this soon after the last is the same hit: the notes of a sequenced
/// chord are one hit, while keys pressed by hand can be far enough apart to add.
const REPEAT_S: f32 = 0.005;
/// This long after the last hit nothing is heard: cleared, it costs nothing.
const IDLE_S: f32 = 10.0;
/// The softest hit, in dB under a hard one.
const SOFTEST_DB: f32 = -40.0;

#[derive(Debug)]
pub(crate) struct RideSound {
    ride: Box<Ride>,
    sample_rate: f32,
    /// Frames rendered since the last hit; `None` while silent.
    age: Option<u32>,
    /// 1, or less while fading out.
    gain: f32,
    /// What `gain` loses each frame: 0 unless fading out.
    step: f32,
}

impl RideSound {
    /// Allocates the delay lines. Call off the audio thread.
    pub(crate) fn new(sample_rate: f32) -> Self {
        Self {
            ride: Box::new(Ride::new(sample_rate)),
            sample_rate,
            age: None,
            gain: 1.0,
            step: 0.0,
        }
    }

    pub(crate) fn is_ringing(&self) -> bool {
        self.age.is_some()
    }

    /// Strikes with the amplitude `vel_gain` of the note's velocity. A ride
    /// that is fading out is cleared first: it cannot do both.
    pub(crate) fn hit(&mut self, vel_gain: f32) {
        if self.step > 0.0 {
            self.clear();
        }
        let repeat = self.frames(REPEAT_S);
        if self.age.is_some_and(|age| age < repeat) {
            return;
        }
        self.ride.hit((20.0 * vel_gain.log10()).max(SOFTEST_DB));
        self.age = Some(0);
    }

    /// Cut off by another pad of the choke group.
    pub(crate) fn choke(&mut self) {
        self.fade_out(CHOKE_S);
    }

    /// Stop, pause, seek and panic.
    pub(crate) fn stop(&mut self) {
        self.fade_out(PANIC_RELEASE_S);
    }

    /// Call once per block.
    pub(crate) fn housekeeping(&mut self) {
        if self.is_ringing() {
            self.ride.housekeeping();
        }
    }

    /// Adds frames `range` into `out`, under the pan and trim of `bp`.
    #[inline]
    pub(crate) fn render(&mut self, bp: &BlockParams, out: &mut StereoBuf, range: Range<usize>) {
        if self.is_ringing() {
            self.ring(bp, out, range);
        }
    }

    // kept out of the callers, so that the voice code around them is compiled
    // as it was without it
    #[inline(never)]
    fn ring(&mut self, bp: &BlockParams, out: &mut StereoBuf, range: Range<usize>) {
        let idle = self.frames(IDLE_S);
        let mut age = self.age.unwrap_or(0);
        for i in range {
            let (l, r) = self.ride.next_frame();
            // the output ramps carry the voices' headroom, which the ride's
            // own level already allows for
            out.l[i] += LEVEL * l * (bp.out_l.at(i) / VOICE_GAIN) * self.gain;
            out.r[i] += LEVEL * r * (bp.out_r.at(i) / VOICE_GAIN) * self.gain;
            self.gain -= self.step;
            age += 1;
            if age >= idle || self.gain <= 0.0 {
                self.clear();
                return;
            }
        }
        self.age = Some(age);
    }

    /// Fades to silence over `time_s`, or keeps a fade that is quicker.
    fn fade_out(&mut self, time_s: f32) {
        if self.is_ringing() {
            let step = self.gain / self.frames(time_s).max(1) as f32;
            self.step = self.step.max(step);
        }
    }

    fn clear(&mut self) {
        self.ride.clear();
        self.age = None;
        self.gain = 1.0;
        self.step = 0.0;
    }

    fn frames(&self, time_s: f32) -> u32 {
        (time_s * self.sample_rate).round() as u32
    }
}

#[cfg(test)]
mod tests;
