//! The plucked string: two polarisations of one string as delay loops with a
//! loss filter, plucked by a burst of noise, heard through a pickup comb, and
//! [`StringRing`], the other open strings ringing along.
//!
//! [`StringVoice::new`] and [`StringRing::new`] allocate; nothing else does,
//! and nothing takes longer for a longer string except the pluck, which runs
//! through one period of noise. f64 is used at control rate only. Run under
//! [`crate::denormal::FtzGuard`]; the loops flush their tails without it too.
//!
//! What the caller does:
//! - [`StringVoice::pluck`] starts a note, or picks a ringing string again at
//!   the same note. For another note on a sounding string it calls
//!   [`StringVoice::hush`] first. A legato change is [`StringVoice::legato`].
//! - [`StringVoice::tick`] gives the pitch and the frames up to the next tick,
//!   and [`StringVoice::next_samples`] runs that many frames, in one call or
//!   several. The output depends
//!   on where the ticks fall, so they must fall on the same frames whatever the
//!   size of the audio callback, with the other calls in the same order
//!   between them.

mod bloom;
mod burst;
mod coeffs;
mod lines;
mod ring;

#[cfg(test)]
mod tests;

use crate::coeff::{flush, limit, time_const_coeff};
use crate::noise::WhiteNoise;
use crate::pitch::midi_to_hz;
use bloom::Bloom;
use burst::{Burst, Pick};
use coeffs::{Coeffs, Design, Hz, MIX, Rate, SIDES, Tone};
use lines::Lines;
pub use ring::StringRing;

/// RMS of the noise of a pick at any velocity. The voice applies velocity and
/// its own gain: the output of a fresh pluck peaks around 2.
const PICK_LEVEL: f32 = 0.25;
/// How hard the written sample may get. Never reached by a note; it bounds a
/// loop whose length is moving, where the gains alone prove nothing.
const LIMIT: f32 = 4.0;
/// Feedback of a ringing loop for the first period after it is picked again.
const REFEED: f32 = 0.5;
/// The longest ramp into and out of [`REFEED`].
const REFEED_RAMP_S: f32 = 0.001;
/// Time constant of the loop gain moving to a released note's.
const GAIN_S: f32 = 0.0052;
/// The old output of a hushed string fades over this.
const HUSH_S: f32 = 0.002;
/// A loop under this for a whole longest period has died away.
const SILENT: f32 = 1e-5;
/// A pitch this far from where the loop was designed redesigns it.
const SEMITONE: f32 = 1.059_463_1;
/// The open strings, highest first, as MIDI notes.
const OPEN_NOTES: [u8; 6] = [64, 59, 55, 50, 45, 40];
/// The pickup never sits past this share of the sounding string.
const PICKUP_LIMIT: f32 = 0.45;
/// How far `pickup_pos` moves in a second under a ringing note. A jump within
/// one control span sweeps the comb so fast that it clicks.
const PICKUP_SLEW: f32 = 10.0;
/// Time constant of the pickup settling on the string of a note reached by
/// legato.
const ANCHOR_S: f32 = 0.05;

/// The string's sound in natural units. Out-of-range values are limited when
/// they are set.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StringSettings {
    /// T60 of the fundamental at E2, 0.3 to 20; higher notes ring shorter.
    pub decay_s: f32,
    /// 0 to 1.
    pub brightness: f32,
    /// Where the pick strikes, as a share of the string, 0.02 to 0.5.
    pub pick_pos: f32,
    /// Where the pickup sits, as a share of the open string, 0.02 to 0.45.
    pub pickup_pos: f32,
    /// Pick hardness, 0 to 1.
    pub hardness: f32,
    /// Palm mute, 0 to 1.
    pub mute: f32,
    /// How far apart the two polarisations are, 0 to 10 cents.
    pub beat_cents: f32,
    /// How much one pluck differs from the next, 0 to 1.
    pub unevenness: f32,
    /// How much a held note turns towards its octave, 0 to 1.
    pub feedback: f32,
}

impl Default for StringSettings {
    fn default() -> Self {
        Self {
            decay_s: 7.0,
            brightness: 0.7,
            pick_pos: 0.14,
            pickup_pos: 0.13,
            hardness: 0.6,
            mute: 0.0,
            beat_cents: 3.0,
            unevenness: 0.0,
            feedback: 0.0,
        }
    }
}

impl StringSettings {
    fn limited(self) -> Self {
        Self {
            decay_s: limit(self.decay_s, 0.3, 20.0),
            brightness: limit(self.brightness, 0.0, 1.0),
            pick_pos: limit(self.pick_pos, 0.02, 0.5),
            pickup_pos: limit(self.pickup_pos, 0.02, PICKUP_LIMIT),
            hardness: limit(self.hardness, 0.0, 1.0),
            mute: limit(self.mute, 0.0, 1.0),
            beat_cents: limit(self.beat_cents, 0.0, 10.0),
            unevenness: limit(self.unevenness, 0.0, 1.0),
            feedback: limit(self.feedback, 0.0, 1.0),
        }
    }
}

/// A value moving in even steps over one control span.
#[derive(Debug, Clone, Copy, Default)]
struct Glide {
    value: f32,
    step: f32,
}

impl Glide {
    fn snap(&mut self, value: f32) {
        *self = Self { value, step: 0.0 };
    }

    fn aim(&mut self, target: f32, frames: usize) {
        self.step = (target - self.value) / frames.max(1) as f32;
    }

    #[inline]
    fn next(&mut self) -> f32 {
        let value = self.value;
        self.value += self.step;
        value
    }
}

/// The old output of a hushed string, on its way to 0.
#[derive(Debug, Clone, Copy, Default)]
struct Tail {
    step: f32,
    left: u32,
}

/// The dip in the feedback after a string is picked again: down, held for one
/// period, and back, so that fast repeats cannot pile up.
#[derive(Debug, Clone, Copy, Default)]
struct Refeed {
    n: u32,
    /// The length of the whole dip, 0 when there is none.
    end: u32,
    ramp: u32,
}

impl Refeed {
    /// Starts a dip, from the depth of one still running.
    fn start(&mut self, pick: &Pick, rate: Rate) {
        let ramp = (REFEED_RAMP_S * rate.0) as u32;
        let ramp = ramp.min(pick.period / 4).max(1);
        let depth = if self.n < self.end {
            self.n.min(self.end - self.n).min(ramp)
        } else {
            0
        };
        *self = Self {
            n: depth,
            end: pick.period + ramp,
            ramp,
        };
    }

    #[inline]
    fn next(&mut self) -> f32 {
        if self.n >= self.end {
            return 1.0;
        }
        let depth = self.n.min(self.end - self.n).min(self.ramp);
        self.n += 1;
        1.0 - (1.0 - REFEED) * depth as f32 / self.ramp as f32
    }
}

/// Everything that belongs to the notes played so far; a reset replaces it.
#[derive(Debug, Clone)]
struct State {
    /// The loops run. False before a pluck and once they have died away.
    awake: bool,
    /// Plucked and not ticked yet: the first tick jumps to its pitch.
    fresh: bool,
    /// The loops must be designed again at the next tick.
    stale: bool,
    released: bool,
    /// The nominal note, which places the pickup.
    note: u8,
    /// From a legato change to the next pluck, the pickup's share per hertz in
    /// place of the note's: its delay then stays put while the pitch glides.
    anchor: Option<f32>,
    /// The pitch asked for last.
    hz: Hz,
    /// The pitch the loops were designed at.
    design_hz: Hz,
    loops: [Coeffs; 2],
    z: [f32; 2],
    gain: [f32; 2],
    line: [Glide; 2],
    /// `pickup_pos` on its way to the setting.
    pickup_pos: f32,
    /// The pickup as a share of the sounding string.
    pickup: Glide,
    burst: Burst,
    refeed: Refeed,
    bloom: Bloom,
    peak: f32,
    peak_frames: usize,
    /// The last sample given out.
    last: f32,
    tail: Tail,
}

impl State {
    fn new(rate: Rate) -> Self {
        Self {
            awake: false,
            fresh: false,
            stale: false,
            released: false,
            note: OPEN_NOTES[5],
            anchor: None,
            hz: Hz::default(),
            design_hz: Hz::default(),
            loops: [Coeffs::default(); 2],
            z: [0.0; 2],
            gain: [0.0; 2],
            line: [Glide::default(); 2],
            pickup_pos: 0.0,
            pickup: Glide::default(),
            burst: Burst::default(),
            refeed: Refeed::default(),
            bloom: Bloom::new(rate.0),
            peak: 0.0,
            peak_frames: 0,
            last: 0.0,
            tail: Tail::default(),
        }
    }
}

/// The open string's length over the fretted one's, for `note` on the highest
/// string that reaches it.
fn fret_ratio(note: u8) -> f32 {
    let open = OPEN_NOTES.into_iter().find(|&open| note >= open);
    let fret = note.saturating_sub(open.unwrap_or(OPEN_NOTES[5]));
    (f32::from(fret) / 12.0).exp2()
}

/// One string. [`StringVoice::new`] allocates its two delay lines.
#[derive(Debug, Clone)]
pub struct StringVoice {
    sample_rate: f32,
    settings: StringSettings,
    /// Draws the noise and the unevenness of each pluck.
    rng: WhiteNoise,
    lines: Lines,
    /// How far the loop gain moves to its target per sample.
    gain_step: f32,
    state: State,
}

impl StringVoice {
    #[must_use]
    pub fn new(seed: u32, sample_rate: f32) -> Self {
        let sample_rate = limit(sample_rate, 8000.0, 768_000.0);
        Self {
            sample_rate,
            settings: StringSettings::default(),
            rng: WhiteNoise::new(seed),
            lines: Lines::new(sample_rate),
            gain_step: 1.0 - time_const_coeff(GAIN_S, sample_rate),
            state: State::new(Rate(sample_rate)),
        }
    }

    /// Silences the string at once, in constant time. It then equals a new one
    /// with the same settings, except that the random sequence runs on, as the
    /// voices' noise does: no two plucks are alike.
    pub fn reset(&mut self) {
        self.lines.clear();
        self.state = State::new(self.rate());
    }

    /// New settings, which a ringing note takes at its next tick. The pick's
    /// are used at the next pluck.
    pub fn set(&mut self, settings: &StringSettings) {
        let settings = settings.limited();
        if settings != self.settings {
            self.settings = settings;
            self.state.stale = true;
        }
    }

    /// True when [`StringVoice::next_sample`] gives 0 until the next pluck, so
    /// the caller may skip it and the ticks.
    #[must_use]
    pub fn is_asleep(&self) -> bool {
        !self.state.awake && self.state.tail.left == 0
    }

    /// Picks the string at MIDI note `note` sounding at `hz`, with velocity
    /// `vel` 0 to 1. Velocity only sets how hard the pick is, not the level.
    /// A ringing string keeps ringing under the new pick, so for another note
    /// call [`StringVoice::hush`] first.
    pub fn pluck(&mut self, hz: f32, note: u8, vel: f32) {
        let hz = Hz(hz).playable(self.rate());
        let period = (self.sample_rate / hz.0).round() as u32;
        let ringing = self.state.awake;
        let pick = self.draw_pick(period, limit(vel, 0.0, 1.0));
        self.state.burst = Burst::new(pick, self.sample_rate);
        self.state.note = note;
        self.state.anchor = None;
        self.state.released = false;
        self.state.bloom.restart();
        (self.state.peak, self.state.peak_frames) = (0.0, 0);
        self.state.hz = hz;
        self.design();
        if ringing {
            let rate = self.rate();
            self.state.refeed.start(&pick, rate);
        } else {
            self.start_loops();
        }
        self.snap();
        self.state.fresh = true;
    }

    /// The pick for one pluck. It always draws as many numbers, so the
    /// sequence does not depend on the settings.
    fn draw_pick(&mut self, period: u32, vel: f32) -> Pick {
        let seed = self.rng.next_sample().to_bits();
        let [level, hardness, pos] = std::array::from_fn(|_| self.rng.next_sample());
        let s = &self.settings;
        let uneven = |spread: f32, draw: f32| spread * s.unevenness * draw;
        let stronger = 1.0 + uneven(0.12, level);
        let hardness = s.hardness * (1.0 - 0.25 * s.mute) + uneven(0.18, hardness);
        let pos = limit(s.pick_pos + uneven(0.05, pos), 0.02, 0.5);
        let vel = vel * stronger;
        Pick {
            seed,
            cutoff_hz: 500.0 + 7000.0 * limit(hardness, 0.0, 1.0) * vel * vel,
            level: PICK_LEVEL * stronger,
            period,
            comb: ((pos * period as f32).round() as u32).max(1),
        }
    }

    /// Empties the loops of a string that was not ringing.
    fn start_loops(&mut self) {
        self.lines.clear();
        let bloom = Bloom::new(self.sample_rate);
        let st = &mut self.state;
        st.bloom = bloom;
        st.awake = true;
        st.pickup_pos = self.settings.pickup_pos;
        st.z = [0.0; 2];
        st.refeed = Refeed::default();
        st.gain = st.loops.map(|c| c.held);
    }

    fn rate(&self) -> Rate {
        Rate(self.sample_rate)
    }

    /// Designs the loops for the pitch asked for last.
    fn design(&mut self) {
        let hz = self.state.hz;
        let design = Design {
            tone: Tone::new(&self.settings, hz),
            hz,
            beat_cents: self.settings.beat_cents,
            rate: self.rate(),
        };
        self.state.loops = SIDES.map(|side| design.polarisation(&side));
        self.state.design_hz = hz;
        self.state.stale = false;
    }

    /// Where the pickup sits under the note: it stays put while the fret
    /// shortens the string.
    fn pickup_share(&self) -> f32 {
        let st = &self.state;
        let ratio = match st.anchor {
            Some(per_hz) => per_hz * st.hz.0,
            None => fret_ratio(st.note),
        };
        (st.pickup_pos * ratio).min(PICKUP_LIMIT)
    }

    /// Jumps the lines and the pickup to where they belong.
    fn snap(&mut self) {
        let (share, rate) = (self.pickup_share(), self.rate());
        let st = &mut self.state;
        for (line, coeffs) in st.line.iter_mut().zip(&st.loops) {
            line.snap(coeffs.line(st.hz, rate));
        }
        st.pickup.snap(share);
    }

    /// Moves a held string to another note without a pick. The next tick ramps
    /// there.
    pub fn legato(&mut self, note: u8) {
        let st = &mut self.state;
        if st.anchor.is_none() && st.hz.0 > 0.0 {
            st.anchor = Some(fret_ratio(st.note) / st.hz.0);
        }
        self.state.note = note;
        self.state.released = false;
        self.state.bloom.hold();
        self.state.stale = true;
    }

    /// Stops the string for a jump to another note or another sound: the loops
    /// are forgotten and the last output fades to 0 over 2 ms.
    pub fn hush(&mut self) {
        let last = self.state.last;
        let left = (HUSH_S * self.sample_rate) as u32;
        self.reset();
        self.state.last = last;
        self.state.tail = Tail {
            step: last / (left + 1) as f32,
            left,
        };
    }

    /// Damps the string as a lifted finger does.
    pub fn release(&mut self) {
        self.state.released = true;
        self.state.bloom.release();
    }

    /// The control tick: the string sounds at `hz` by the end of the next
    /// `frames` frames, when the next tick is due.
    pub fn tick(&mut self, hz: f32, frames: usize) {
        if !self.state.awake {
            return;
        }
        let hz = Hz(hz).playable(self.rate());
        self.state.hz = hz;
        let ratio = hz.0 / self.state.design_hz.0;
        if self.state.stale || !(SEMITONE.recip()..=SEMITONE).contains(&ratio) {
            self.design();
        }
        if self.state.fresh {
            self.state.fresh = false;
            self.snap();
        } else {
            self.aim(frames);
        }
        let feedback = self.settings.feedback;
        self.state.bloom.tick(feedback, hz.0, self.sample_rate);
        self.doze();
    }

    /// Ramps the lines and the pickup there over `frames`.
    fn aim(&mut self, frames: usize) {
        let most = PICKUP_SLEW * frames as f32 / self.sample_rate;
        let step = self.settings.pickup_pos - self.state.pickup_pos;
        self.state.pickup_pos += limit(step, -most, most);
        self.settle_anchor(frames);
        let (share, rate) = (self.pickup_share(), self.rate());
        let st = &mut self.state;
        for (line, coeffs) in st.line.iter_mut().zip(&st.loops) {
            line.aim(coeffs.line(st.hz, rate), frames);
        }
        st.pickup.aim(share, frames);
    }

    /// Moves the pickup of a note reached by legato to where a pluck of that
    /// note has it. On one string that is where it is already.
    fn settle_anchor(&mut self, frames: usize) {
        let note = self.state.note;
        if let Some(anchor) = &mut self.state.anchor {
            let target = fret_ratio(note) / midi_to_hz(f32::from(note));
            let kept = time_const_coeff(ANCHOR_S, self.sample_rate / frames.max(1) as f32);
            *anchor = target + (*anchor - target) * kept;
        }
    }

    /// Puts a string that has died away to sleep.
    fn doze(&mut self) {
        let longest = (f64::from(self.sample_rate) / coeffs::FLOOR_HZ) as usize;
        let feedback = self.settings.feedback;
        let st = &mut self.state;
        if st.peak_frames >= longest {
            let dead = st.peak < SILENT && st.burst.is_done();
            st.awake = !dead || st.bloom.is_active(feedback);
            (st.peak, st.peak_frames) = (0.0, 0);
        }
    }

    /// The next sample.
    pub fn next_sample(&mut self) -> f32 {
        let mut out = [0.0];
        self.next_samples(&mut out);
        out[0]
    }

    /// The next samples, the same however they are split into calls.
    pub fn next_samples(&mut self, out: &mut [f32]) {
        if self.state.awake {
            self.run(out);
        } else {
            out.fill(0.0);
        }
        let tail = &mut self.state.tail;
        for out in out.iter_mut().take(tail.left as usize) {
            *out += tail.step * tail.left as f32;
            tail.left -= 1;
        }
        if let Some(&last) = out.last() {
            self.state.last = last;
        }
    }

    /// Both loops and the pickup, one trip per sample. What changes on every
    /// trip is held in locals, as the writes to the lines would otherwise make
    /// the compiler store and load it each time.
    fn run(&mut self, out: &mut [f32]) {
        let st = &mut self.state;
        let targets = st
            .loops
            .map(|c| if st.released { c.released } else { c.held });
        let (mut z, mut gain, mut line) = (st.z, st.gain, st.line);
        let (mut pickup, mut peak) = (st.pickup, st.peak);
        for out in out.iter_mut() {
            let pick = st.burst.next_sample();
            let feed = st.refeed.next();
            let tap = self.lines.read_linear(pickup.next() * line[0].value);
            let read = self.lines.read([line[0].next(), line[1].next()]);
            let frame: [f32; 2] = std::array::from_fn(|k| {
                let b = st.loops[k].b;
                z[k] = flush((1.0 - b) * read[k] + b * z[k]);
                gain[k] += (targets[k] - gain[k]) * self.gain_step;
                flush(limit(pick + feed * gain[k] * z[k], -LIMIT, LIMIT))
            });
            self.lines.push(frame);
            peak = peak.max(frame[0].abs()).max(frame[1].abs());
            let mixed = MIX[0] * (frame[0] - tap[0]) + MIX[1] * (frame[1] - tap[1]);
            *out = st.bloom.process(mixed);
        }
        (st.z, st.gain, st.line) = (z, gain, line);
        (st.pickup, st.peak) = (pickup, peak);
        st.peak_frames += out.len();
    }
}
