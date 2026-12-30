//! A voice that plays a string in place of its oscillators, and what a voice
//! needs when it changes from one to the other. All of it is out of line: the
//! plain oscillator path must not get slower.

use std::ops::Range;

use dsp::pitch::midi_to_hz;
use dsp::string::StringVoice;
use dsp::{BLOCK, StereoBuf};

use super::super::patch::OSCS;
use super::super::sources::SOURCES;
use super::{BlockParams, CONTROL_FRAMES, Voice};

/// Gain on the string's output. With it a fresh pluck peaks about as high as a
/// full-level saw.
const STRING_GAIN: f32 = 0.5;
/// The old source's last output fades to 0 over this.
const FADE_S: f32 = 0.002;

/// The last output of a source the voice left, on its way to 0. It is added as
/// it was, past the filter and the envelope, which belong to the new source.
#[derive(Debug, Default)]
struct Tail {
    step: [f32; 2],
    left: u32,
}

impl Tail {
    /// Fades `last`, and what is left of an earlier fade, over `frames`.
    fn start(&mut self, last: [f32; 2], frames: u32) {
        let left = self.left as f32;
        let each = (frames + 1) as f32;
        self.step = std::array::from_fn(|k| (last[k] + self.step[k] * left) / each);
        self.left = frames;
    }

    fn add(&mut self, bp: &BlockParams, out: &mut StereoBuf, range: Range<usize>) {
        for i in range {
            if self.left == 0 {
                return;
            }
            let left = self.left as f32;
            out.l[i] += self.step[0] * left * bp.out_l.at(i);
            out.r[i] += self.step[1] * left * bp.out_r.at(i);
            self.left -= 1;
        }
    }
}

/// The string of a voice. Every voice has one, so that a live change to a
/// string allocates nothing.
#[derive(Debug)]
pub(super) struct Strung {
    string: StringVoice,
    /// The voice plays the string. Taken at every start, kept until the next.
    on: bool,
    /// The pick waits for the next frame, where the pitch is known.
    pick: bool,
    tail: Tail,
    fade_frames: u32,
    /// What this voice gave the ringing strings in the frames last rendered.
    feed: [f32; BLOCK],
    fed: bool,
    /// Panic: the note no longer reaches the ringing strings, so that they can
    /// stop.
    muted: bool,
}

impl Strung {
    /// Allocates the string's lines. `index` seeds it, as it does the noise.
    pub(super) fn new(index: u32, sample_rate: f32) -> Self {
        Self {
            string: StringVoice::new(index, sample_rate),
            on: false,
            pick: false,
            tail: Tail::default(),
            fade_frames: (FADE_S * sample_rate) as u32,
            feed: [0.0; BLOCK],
            fed: false,
            muted: false,
        }
    }

    /// A note from silence, on a string if `on`. Returns `on`.
    pub(super) fn start_from_silence(&mut self, on: bool) -> bool {
        self.take(on);
        if on {
            self.string.reset();
        }
        self.tail = Tail::default();
        on
    }

    fn take(&mut self, on: bool) {
        self.on = on;
        self.pick = on;
        self.muted = false;
    }

    /// Mono: the key moves from note `from` to `note`, picked again or not.
    pub(super) fn change_note(&mut self, note: u8, from: u8, retrigger: bool) {
        if !self.on {
            return;
        }
        if retrigger {
            self.pick_again(note != from);
        } else {
            self.string.legato(note);
        }
    }

    /// The same note rings on under the new pick; another one starts clean.
    fn pick_again(&mut self, other_note: bool) {
        if other_note {
            self.string.hush();
        }
        self.pick = true;
        self.muted = false;
    }

    pub(super) fn release(&mut self) {
        if self.on {
            self.string.release();
        }
    }

    pub(super) fn mute_feed(&mut self) {
        self.muted = true;
    }

    fn next_sample(&mut self) -> f32 {
        let mut out = [0.0];
        self.next_samples(&mut out);
        out[0]
    }

    fn next_samples(&mut self, out: &mut [f32]) {
        if self.string.is_asleep() {
            out.fill(0.0);
            return;
        }
        self.string.next_samples(out);
        for v in out {
            *v *= STRING_GAIN;
        }
    }
}

impl Voice {
    /// A new pick on a sounding voice.
    pub(super) fn restrike(&mut self, note: u8, bp: &BlockParams) {
        match (self.strung.on, bp.strung) {
            (false, false) => {}
            (true, true) => self.strung.pick_again(note != self.note),
            _ => self.change_source(bp),
        }
    }

    /// From oscillators to a string or back: the old output fades beside the
    /// new source, which starts clean under the envelope as it stands.
    #[inline(never)]
    fn change_source(&mut self, bp: &BlockParams) {
        let [left, right] = self.old_frame(bp);
        let left = self.filter.process(left);
        let right = if self.stereo {
            self.right.process(right)
        } else {
            left
        };
        let gain = self.env.level() * self.vel_gain.value() * self.modulation.trem();
        let [pan_left, pan_right] = self.modulation.gains();
        let last = [left * gain * pan_left, right * gain * pan_right];
        self.strung.tail.start(last, self.strung.fade_frames);
        self.filter.reset();
        self.right.reset();
        self.stereo = false;
        self.strung.take(bp.strung);
        if bp.strung {
            self.strung.string.reset();
        } else {
            self.sources.reset();
        }
        self.aside = true;
    }

    /// The next frame the old source would have given the filter.
    fn old_frame(&mut self, bp: &BlockParams) -> [f32; 2] {
        if self.strung.on {
            let on = self.noise_is_on(bp);
            let level = self.source_level(bp, OSCS, 0);
            let noise = self.sources.next_noise_alone(bp, on, level);
            [self.strung.next_sample() + noise; 2]
        } else {
            let active = self.active_sources(bp);
            let levels: [f32; SOURCES] = std::array::from_fn(|k| self.source_level(bp, k, 0));
            self.sources.next_stacked(bp, &active, |k| levels[k])
        }
    }

    /// The level of source `k` at frame `i`, with the mod slots if they act.
    #[inline]
    fn source_level(&self, bp: &BlockParams, k: usize, i: usize) -> f32 {
        if self.modulation.is_routed(bp) {
            self.modulation.level(bp, k, i)
        } else {
            bp.levels[k].at(i)
        }
    }

    fn noise_is_on(&self, bp: &BlockParams) -> bool {
        self.active_sources(bp)[SOURCES - 1]
    }

    /// [`Voice::render`] for anything but the plain oscillators.
    #[inline(never)]
    pub(super) fn render_aside(
        &mut self,
        bp: &BlockParams,
        out: &mut StereoBuf,
        range: Range<usize>,
    ) {
        if self.strung.on {
            self.render_string(bp, out, range.clone());
        } else {
            self.render_stacked(bp, out, range.clone());
        }
        self.strung.tail.add(bp, out, range);
        self.aside = self.strung.on || self.stereo || self.strung.tail.left > 0;
    }

    /// The frames of a string voice: as [`Voice::render_frames`], with the
    /// string in place of the oscillators. It is in the middle.
    #[inline(never)]
    fn render_string(&mut self, bp: &BlockParams, out: &mut StereoBuf, range: Range<usize>) {
        let noise_on = self.noise_is_on(bp);
        self.strung.feed[range.clone()].fill(0.0);
        self.strung.fed = !self.strung.muted;
        let mut string = [0.0; CONTROL_FRAMES];
        for i in range.clone() {
            let phase = i % CONTROL_FRAMES;
            self.control(bp, i);
            if phase == 0 || i == range.start {
                // The string up to the next tick. If the envelope ends before
                // that, it has run too far, but no note goes on from there.
                let frames = (CONTROL_FRAMES - phase).min(range.end - i);
                self.strung.next_samples(&mut string[phase..phase + frames]);
            }
            let level = self.source_level(bp, OSCS, i);
            let noise = self.sources.next_noise_alone(bp, noise_on, level);
            let v = self.string_frame(string[phase] + noise);
            // The ramps of the mod slots rest at 1 while none is in use. The
            // larger side is the volume without the pan.
            let [pan_left, pan_right] = self.modulation.gains();
            self.strung.feed[i] = v * pan_left.max(pan_right);
            out.l[i] += v * bp.out_l.at(i) * pan_left;
            out.r[i] += v * bp.out_r.at(i) * pan_right;
            if self.env.is_idle() {
                self.gate = false;
                return;
            }
        }
    }

    /// The voice's next sample before the output gains, from its source's.
    #[inline]
    fn string_frame(&mut self, source: f32) -> f32 {
        self.modulation.next_envs();
        let s = self.filter.process(source);
        s * self.env.next_value() * self.vel_gain.next_value() * self.modulation.trem()
    }

    /// The control tick when frame `i` is due one, and a waiting pick.
    #[inline]
    fn control(&mut self, bp: &BlockParams, i: usize) {
        let phase = i % CONTROL_FRAMES;
        let span = CONTROL_FRAMES - phase;
        if phase == 0 || self.fresh {
            self.tick(bp, i, span);
            self.tune_string(bp, span);
        } else {
            self.modulation.step_trem();
            self.modulation.step_ramps();
            if self.strung.pick {
                // A pick between two ticks must not wait for the next one.
                self.tune_string(bp, span);
            }
        }
    }

    /// Tunes the string for the next `span` frames, picking it first if a
    /// pick waits.
    #[inline(never)]
    fn tune_string(&mut self, bp: &BlockParams, span: usize) {
        let hz = midi_to_hz(self.modulation.string_pitch(bp, self.pitch.value()));
        let strung = &mut *self.strung;
        strung.string.set(&bp.string);
        if std::mem::take(&mut strung.pick) {
            strung.string.pluck(hz, self.note, self.vel_norm);
            // The key may have gone up before the string was picked.
            if self.env.is_releasing() {
                strung.string.release();
            }
        }
        strung.string.tick(hz, span);
    }

    /// Adds what this voice last gave the ringing strings in `range` to `sum`.
    pub(crate) fn take_feed(&mut self, sum: &mut [f32; BLOCK], range: Range<usize>) {
        if std::mem::take(&mut self.strung.fed) {
            for (s, x) in sum[range.clone()].iter_mut().zip(&self.strung.feed[range]) {
                *s += x;
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn is_string_asleep(&self) -> bool {
        self.strung.on && self.strung.string.is_asleep()
    }

    /// Forgets a feed that nothing took.
    pub(crate) fn drop_feed(&mut self) {
        self.strung.fed = false;
    }
}
