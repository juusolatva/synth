//! The crash cymbal of an instrument or a drum pad (PLAN.md 3.3): it adds up
//! calculated buffers from a [`CrashBank`]. Every hit rings on over the ones
//! before it. It has no envelope and ignores pitch and note-off.

mod choice;

use std::ops::Range;
use std::sync::Arc;

use dsp::StereoBuf;
use dsp::crash::{Strength, Variation};

use super::VOICE_GAIN;
use super::voice::{BlockParams, CHOKE_S, PANIC_RELEASE_S};
use crate::crash::CrashBank;
use choice::{Sound, choose, nearest};

/// Sets a hard hit against the factory drums: its first 1.4 s are at about
/// -28 dBFS RMS with no pan and no trim.
const LEVEL: f32 = 1.525;
/// Hits that can ring at once.
const SOUNDING: usize = 8;
/// Those, and room for voices that are fading out.
const VOICES: usize = SOUNDING + 2;
/// A hit this soon after the last is the same hit, as for the ride.
const REPEAT_S: f32 = 0.005;
/// The softest hit, in dB under a hard one.
const SOFTEST_DB: f32 = -40.0;
/// What earlier hits have put into the cymbal is gone to 1/e after this.
const STORED_S: f32 = 0.7;
/// What a new hit leaves of each ringing one, and how long it takes.
const DUCK: f32 = 0.84;
const DUCK_S: f32 = 0.030;

/// Where voices are added, and under which pan and trim.
struct Target<'a> {
    bp: &'a BlockParams,
    out: &'a mut StereoBuf,
}

/// One ringing hit.
#[derive(Debug, Clone, Copy, Default)]
struct Voice {
    on: bool,
    sound: Sound,
    /// Frames played.
    pos: usize,
    /// What later hits have left of it, on its way down to `duck_target`.
    duck: f32,
    duck_target: f32,
    duck_step: f32,
    /// 1, or less while fading out.
    fade: f32,
    /// What `fade` loses each frame: 0 unless fading out.
    fade_step: f32,
}

impl Voice {
    fn start(sound: Sound) -> Self {
        Self {
            on: true,
            sound,
            duck: 1.0,
            duck_target: 1.0,
            fade: 1.0,
            ..Self::default()
        }
    }

    fn is_fading(&self) -> bool {
        self.on && self.fade_step > 0.0
    }

    /// How loud it plays, leaving the decay of its buffer aside.
    fn loudness(&self) -> f32 {
        (self.sound.gains[0] + self.sound.gains[1]) * self.duck * self.fade
    }

    /// Fades to silence over `frames`, or keeps a fade that is quicker.
    fn fade_out(&mut self, frames: u32) {
        let step = self.fade / frames.max(1) as f32;
        self.fade_step = self.fade_step.max(step);
    }

    fn duck(&mut self, frames: u32) {
        self.duck_target *= DUCK;
        self.duck_step = (self.duck - self.duck_target) / frames.max(1) as f32;
    }

    /// Adds frames `range` into `out`, until the buffers or the fade end.
    fn add(&mut self, bank: &CrashBank, to: &mut Target, range: Range<usize>) {
        let [Some(a), Some(b)] = self.sound.slots.map(|n| bank.slot(usize::from(n))) else {
            self.on = false;
            return;
        };
        let [ga, gb] = self.sound.gains;
        let frames = a.len().min(b.len());
        for i in range {
            let (Some(x), Some(y)) = (a.get(self.pos), b.get(self.pos)) else {
                break;
            };
            let gain = LEVEL * self.duck * self.fade;
            // the output ramps carry the voices' headroom, which the buffers
            // do not need
            to.out.l[i] += gain * (ga * x[0] + gb * y[0]) * (to.bp.out_l.at(i) / VOICE_GAIN);
            to.out.r[i] += gain * (ga * x[1] + gb * y[1]) * (to.bp.out_r.at(i) / VOICE_GAIN);
            self.pos += 1;
            self.duck = (self.duck - self.duck_step).max(self.duck_target);
            self.fade -= self.fade_step;
            if self.fade <= 0.0 || self.pos >= frames {
                self.on = false;
                return;
            }
        }
    }
}

#[derive(Debug)]
pub(crate) struct CrashSound {
    /// Held for as long as the instrument lives, never dropped on the audio
    /// thread: it goes with the instrument through the garbage queue.
    bank: Arc<CrashBank>,
    voices: [Voice; VOICES],
    /// Hits so far of each strength, which picks the variation.
    taken: [usize; Strength::ALL.len()],
    /// The energy earlier hits have put in, as a hard hit is 1.
    stored: f32,
    /// Frames rendered since the last hit.
    since_hit: u32,
}

impl CrashSound {
    /// Call off the audio thread, where `bank` comes from.
    pub(crate) fn new(bank: Arc<CrashBank>) -> Self {
        Self {
            bank,
            voices: [Voice::default(); VOICES],
            taken: [0; Strength::ALL.len()],
            stored: 0.0,
            since_hit: u32::MAX,
        }
    }

    pub(crate) fn is_ringing(&self) -> bool {
        self.voices.iter().any(|v| v.on)
    }

    /// Strikes with the amplitude `vel_gain` of the note's velocity.
    pub(crate) fn hit(&mut self, vel_gain: f32) {
        self.hit_level((20.0 * vel_gain.log10()).max(SOFTEST_DB));
    }

    /// Strikes at `level` dB under a hard hit.
    fn hit_level(&mut self, level: f32) {
        if self.since_hit < self.frames(REPEAT_S) {
            return;
        }
        let variation = self.take_variation(level);
        // With no buffer ready the hit is silent, and nothing else rings.
        let Some(sound) = choose(&self.bank, level, variation) else {
            self.since_hit = 0;
            return;
        };
        let room = self.take_room(level);
        self.since_hit = 0;
        let duck = self.frames(DUCK_S);
        for v in self.voices.iter_mut().filter(|v| v.on) {
            v.duck(duck);
        }
        let slot = self.free_voice();
        self.voices[slot] = Voice::start(sound.scaled(room));
    }

    fn take_variation(&mut self, level: f32) -> Variation {
        let taken = &mut self.taken[nearest(level)];
        let variation = Variation::new(*taken);
        *taken = (*taken + 1) % Variation::COUNT;
        variation
    }

    /// A hit on a ringing cymbal comes in lower: returns its gain, and adds it
    /// to what is stored.
    fn take_room(&mut self, level: f32) -> f32 {
        if !self.is_ringing() {
            self.stored = 0.0;
        }
        let elapsed = self.since_hit as f32 / self.bank.rate() as f32;
        self.stored *= (-elapsed / STORED_S).exp();
        let room_db = -10.0 * (1.0 + 0.5 * self.stored).log10();
        self.stored += 10f32.powf(level / 10.0);
        dsp::db::db_to_gain(room_db)
    }

    /// Where the next hit goes, fading out the oldest if all may sound.
    fn free_voice(&mut self) -> usize {
        let sounding = |v: &&Voice| v.on && !v.is_fading();
        if self.voices.iter().filter(sounding).count() >= SOUNDING {
            let choke = self.frames(CHOKE_S);
            let oldest = self.voices.iter_mut().filter(|v| v.on && !v.is_fading());
            if let Some(oldest) = oldest.max_by_key(|v| v.pos) {
                oldest.fade_out(choke);
            }
        }
        self.voices.iter().position(|v| !v.on).unwrap_or_else(|| {
            let fading = self
                .voices
                .iter()
                .enumerate()
                .filter(|(_, v)| v.is_fading());
            fading
                .min_by(|(_, a), (_, b)| a.loudness().total_cmp(&b.loudness()))
                .map_or(0, |(i, _)| i)
        })
    }

    /// Cut off by another pad of the choke group.
    pub(crate) fn choke(&mut self) {
        self.fade_all(CHOKE_S);
        self.stored = 0.0;
    }

    /// Stop, pause, seek and panic.
    pub(crate) fn stop(&mut self) {
        self.fade_all(PANIC_RELEASE_S);
        self.restart_variations();
    }

    /// The next hits are chosen as on a new cymbal, so that playing a song
    /// again, or exporting it, gives the same sound.
    pub(crate) fn restart_variations(&mut self) {
        self.taken = [0; Strength::ALL.len()];
        self.stored = 0.0;
        self.since_hit = u32::MAX;
    }

    fn fade_all(&mut self, time_s: f32) {
        let frames = self.frames(time_s);
        for v in self.voices.iter_mut().filter(|v| v.on) {
            v.fade_out(frames);
        }
    }

    /// Counts `frames` of rendered time; call for every range, silent or not.
    #[inline]
    pub(crate) fn pass(&mut self, frames: usize) {
        self.since_hit = self.since_hit.saturating_add(frames as u32);
    }

    /// Adds frames `range` of every voice into `out`, under the pan and trim of
    /// `bp`.
    // kept out of the callers, as the ride's
    #[inline(never)]
    pub(crate) fn mix(&mut self, bp: &BlockParams, out: &mut StereoBuf, range: Range<usize>) {
        let mut to = Target { bp, out };
        for v in self.voices.iter_mut().filter(|v| v.on) {
            v.add(&self.bank, &mut to, range.clone());
        }
    }

    fn frames(&self, time_s: f32) -> u32 {
        (time_s * self.bank.rate() as f32).round() as u32
    }
}

#[cfg(test)]
mod tests;
