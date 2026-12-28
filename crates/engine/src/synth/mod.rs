//! The polyphonic subtractive synth instrument (PLAN.md 3), and the drum kit
//! built from the same voices.

mod compile;
mod crash;
mod drum;
mod layer;
mod matrix;
mod modulation;
mod noise_fm;
mod note_stack;
mod patch;
mod ride;
mod runtime;
mod sources;
mod voice;

use dsp::string::StringRing;
use dsp::{BLOCK, StereoBuf};
use project::ids::{NO_INSERT, ParamId, ParamKind};
use project::patch::SoundModel;

use crate::instrument::{BeatClock, Instrument, NoteEvent, TimedEvent};
pub use compile::compile_patch;
use crash::CrashSound;
pub use drum::{DrumKit, PadConfig};
use layer::Layered;
use note_stack::NoteStack;
pub use patch::{
    FilterSettings, FixedRouting, LfoSettings, MAX_VOICES, OSCS, OscSettings, StringPatch,
    SynthPatch,
};
pub use project::model::MAX_PADS;
use ride::RideSound;
use runtime::{BlockRender, PatchRuntime, render_block};
use voice::Voice;

/// Peak of one full-velocity voice playing a single full-level sine: about
/// -12 dBFS, leaving headroom for chords (PLAN.md 5.6).
pub const VOICE_GAIN: f32 = 0.25;
#[derive(Debug)]
pub struct SynthInstrument {
    runtime: PatchRuntime,
    /// The knobs' patch and the automation over it; `runtime` plays both.
    layer: Layered,
    voices: Box<[Voice]>,
    next_age: u64,
    held: NoteStack,
    /// Always there, so that a live change to a ride allocates nothing.
    ride: RideSound,
    /// Always there too, for a live change to a crash.
    crash: CrashSound,
    /// The open strings ringing along with a string's voices.
    ring: StringRing,
}

/// The unit tests look at the patch and the block parameters directly.
#[cfg(test)]
impl std::ops::Deref for SynthInstrument {
    type Target = PatchRuntime;

    fn deref(&self) -> &PatchRuntime {
        &self.runtime
    }
}

#[cfg(test)]
impl std::ops::DerefMut for SynthInstrument {
    fn deref_mut(&mut self) -> &mut PatchRuntime {
        &mut self.runtime
    }
}

impl SynthInstrument {
    /// Allocates the voice pool and the cymbals. Call off the audio thread.
    #[must_use]
    pub fn new(sample_rate: f32, patch: SynthPatch) -> Self {
        let runtime = PatchRuntime::new(sample_rate, patch);
        let voices = (0..MAX_VOICES as u32).map(|i| runtime.voice(i)).collect();
        Self {
            layer: Layered::new(runtime.patch),
            runtime,
            voices,
            next_age: 0,
            held: NoteStack::default(),
            ride: RideSound::new(sample_rate),
            crash: CrashSound::new(crate::crash::bank(sample_rate.round() as u32)),
            ring: StringRing::new(sample_rate),
        }
    }

    #[must_use]
    pub fn patch(&self) -> &SynthPatch {
        &self.runtime.patch
    }

    /// Number of voices currently making sound.
    #[must_use]
    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| !v.is_idle()).count()
    }

    fn is_mono(&self) -> bool {
        self.runtime.patch.voices == 1
    }

    fn take_age(&mut self) -> u64 {
        self.next_age += 1;
        self.next_age
    }

    fn note_on(&mut self, pitch: u8, vel: u8) {
        let gain = self.runtime.vel_gain(vel);
        if matches!(
            self.runtime.patch.model,
            SoundModel::Ride | SoundModel::Crash
        ) {
            self.strike(gain);
            return;
        }
        // A note right after a stop must feed the ringing strings in full.
        self.ring.restart();
        let vel_norm = PatchRuntime::vel_norm(vel);
        let age = self.take_age();
        if self.is_mono() {
            self.mono_note_on(pitch, gain, vel_norm, age);
            return;
        }
        let limit = usize::from(self.runtime.patch.voices);
        let pool = &self.voices[..limit];
        // Same note again: reuse its voice. Then an idle voice. Then steal the
        // quietest releasing voice, then the oldest held one.
        let index = pool
            .iter()
            .position(|v| !v.is_idle() && v.note() == pitch)
            .or_else(|| pool.iter().position(Voice::is_idle))
            .or_else(|| {
                pool.iter()
                    .enumerate()
                    .filter(|(_, v)| v.is_releasing())
                    .min_by(|(_, a), (_, b)| a.level().total_cmp(&b.level()))
                    .map(|(i, _)| i)
            })
            .unwrap_or_else(|| {
                pool.iter()
                    .enumerate()
                    .min_by_key(|(_, v)| v.age())
                    .map_or(0, |(i, _)| i)
            });
        self.voices[index].start(pitch, gain, vel_norm, age, false, &self.runtime.bp);
    }

    /// Hits the ride or the crash at any pitch. Voices left from an earlier sound are cut.
    // Out of line for the same reason as `render_ride`.
    #[cold]
    #[inline(never)]
    fn strike(&mut self, gain: f32) {
        for v in self.voices.iter_mut().filter(|v| !v.is_idle()) {
            v.choke();
        }
        if self.runtime.patch.model == SoundModel::Crash {
            self.crash.hit(gain);
        } else {
            self.ride.hit(gain);
        }
    }

    fn note_off(&mut self, pitch: u8) {
        if self.is_mono() {
            self.mono_note_off(pitch);
            return;
        }
        for v in self.voices.iter_mut() {
            if v.gate() && v.note() == pitch {
                v.release();
            }
        }
    }

    fn mono_note_on(&mut self, pitch: u8, gain: f32, vel_norm: f32, age: u64) {
        self.held.push(pitch);
        let glide = self.runtime.patch.glide_s > 0.0;
        let legato = self.runtime.patch.legato;
        let v = &mut self.voices[0];
        if v.gate() {
            // Overlapping notes glide; legato keeps the envelope going.
            if legato {
                v.change_note(pitch, glide, false, &self.runtime.bp);
            } else {
                v.start(pitch, gain, vel_norm, age, glide, &self.runtime.bp);
            }
        } else {
            v.start(pitch, gain, vel_norm, age, false, &self.runtime.bp);
        }
    }

    fn mono_note_off(&mut self, pitch: u8) {
        let was_top = self.held.top() == Some(pitch);
        self.held.remove(pitch);
        let v = &mut self.voices[0];
        if !was_top || !v.gate() {
            return; // a key under the sounding one, or nothing sounding
        }
        match self.held.top() {
            Some(back) => {
                let glide = self.runtime.patch.glide_s > 0.0;
                v.change_note(back, glide, !self.runtime.patch.legato, &self.runtime.bp);
            }
            None => v.release(),
        }
    }

    /// Releases every held key with the patch release (used when the voice
    /// count changes, which changes how keys map to voices).
    fn release_all(&mut self) {
        self.held.clear();
        for v in self.voices.iter_mut() {
            if v.gate() {
                v.release();
            }
        }
    }

    fn apply_patch(&mut self, new: SynthPatch) {
        if new.voices != self.runtime.patch.voices {
            self.release_all();
        }
        // Voices rendered while the ringing was off left feeds behind.
        if self.runtime.patch.string.ring == 0.0 && new.string.ring > 0.0 {
            self.voices.iter_mut().for_each(Voice::drop_feed);
        }
        self.runtime.apply(new, &mut self.voices);
    }

    fn has_ring(&self) -> bool {
        self.runtime.patch.string.ring > 0.0 || !self.ring.is_idle()
    }
}

impl SynthInstrument {
    // Marked cold although it may run every block: with the call in the usual
    // place the voices of a synth sound render about 2 % slower.
    #[cold]
    #[inline(never)]
    fn render_ride(&mut self, out: &mut StereoBuf, from: usize, to: usize) {
        self.ride.render(&self.runtime.bp, out, from..to);
    }

    #[cold]
    #[inline(never)]
    fn render_crash(&mut self, out: &mut StereoBuf, from: usize, to: usize) {
        self.crash.mix(&self.runtime.bp, out, from..to);
    }

    /// Feeds the ringing strings with the sum of the string voices and adds
    /// what rings to both sides, at the patch's output gain without its pan.
    #[cold]
    #[inline(never)]
    fn render_ring(&mut self, out: &mut StereoBuf, from: usize, to: usize) {
        let mut feed = [0.0; BLOCK];
        for v in self.voices.iter_mut() {
            v.take_feed(&mut feed, from..to);
        }
        let level = self.runtime.patch.string.ring;
        let bp = &self.runtime.bp;
        for (i, &x) in feed.iter().enumerate().take(to).skip(from) {
            let ring = self.ring.next_sample(x, level);
            let ring = ring * bp.out_l.at(i).max(bp.out_r.at(i));
            out.l[i] += ring;
            out.r[i] += ring;
        }
    }
}

impl BlockRender for SynthInstrument {
    fn start_ramps(&mut self) {
        self.runtime.start_ramps();
        self.ride.housekeeping();
    }

    fn render_range(&mut self, out: &mut StereoBuf, from: usize, to: usize) {
        if from < to {
            for v in self.voices.iter_mut() {
                v.render(&self.runtime.bp, out, from..to);
            }
            if self.ride.is_ringing() {
                self.render_ride(out, from, to);
            }
            self.crash.pass(to - from);
            if self.crash.is_ringing() {
                self.render_crash(out, from, to);
            }
            if self.has_ring() {
                self.render_ring(out, from, to);
            }
        }
    }
}

impl Instrument for SynthInstrument {
    fn handle(&mut self, event: NoteEvent) {
        match event {
            // Out-of-range pitches are clamped the same way for on and off, so
            // the note-off finds the voice the note-on started.
            NoteEvent::On { pitch, vel: 0 } | NoteEvent::Off { pitch } => {
                self.note_off(pitch.min(127));
            }
            NoteEvent::On { pitch, vel } => self.note_on(pitch.min(127), vel),
            NoteEvent::AllOff => self.all_notes_off(),
            NoteEvent::Param { id, value } => self.set_param(id, value),
        }
    }

    fn set_param(&mut self, id: ParamId, value: f32) {
        if id.kind() != Some(ParamKind::Synth) || id.insert() != NO_INSERT {
            return;
        }
        if self.layer.set(id.param(), value) {
            self.apply_patch(self.layer.played());
        }
    }

    fn set_patch(&mut self, patch: &SynthPatch) {
        self.layer.replace(patch.sanitized());
        self.apply_patch(self.layer.played());
    }

    fn live_patch(&self) -> Option<SynthPatch> {
        Some(self.layer.base())
    }

    fn set_lanes(&mut self, lanes: &[(u16, f32)]) {
        if !self.layer.set_lanes(lanes.iter().copied()) {
            return;
        }
        self.apply_patch(self.layer.played());
        // With nothing sounding there is nothing to glide from.
        let cymbals = self.ride.is_ringing() || self.crash.is_ringing();
        let quiet = !cymbals && self.ring.is_idle();
        if quiet && self.voices.iter().all(Voice::is_idle) {
            self.runtime.snap_gains();
        }
    }

    fn lane_value(&self, param: u16) -> Option<f32> {
        self.layer.lane_value(param)
    }

    fn set_clock(&mut self, clock: &BeatClock) {
        self.runtime.bp.clock = *clock;
    }

    fn render(&mut self, events: &[TimedEvent], out: &mut StereoBuf) {
        render_block(self, events, out);
    }

    fn restart_variations(&mut self) {
        self.crash.restart_variations();
    }

    fn all_notes_off(&mut self) {
        self.held.clear();
        for v in self.voices.iter_mut() {
            v.kill();
        }
        self.ride.stop();
        self.crash.stop();
        self.ring.stop();
    }
}

#[cfg(test)]
mod tests;
