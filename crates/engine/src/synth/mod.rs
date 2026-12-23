//! The polyphonic subtractive synth instrument (PLAN.md 3).

mod compile;
mod note_stack;
mod patch;
mod runtime;
mod voice;

use dsp::{BLOCK, StereoBuf};
use project::ids::{NO_INSERT, ParamId, ParamKind};

use crate::instrument::{Instrument, NoteEvent, TimedEvent};
pub use compile::compile_patch;
use note_stack::NoteStack;
pub use patch::{
    FilterSettings, FixedRouting, LfoSettings, MAX_VOICES, OSCS, OscSettings, SynthPatch,
};
use runtime::PatchRuntime;
use voice::Voice;

/// Peak of one full-velocity voice playing a single full-level sine: about
/// -12 dBFS, leaving headroom for chords (PLAN.md 5.6).
pub const VOICE_GAIN: f32 = 0.25;
#[derive(Debug)]
pub struct SynthInstrument {
    runtime: PatchRuntime,
    voices: Box<[Voice]>,
    next_age: u64,
    held: NoteStack,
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
    /// Allocates the voice pool. Call off the audio thread.
    #[must_use]
    pub fn new(sample_rate: f32, patch: SynthPatch) -> Self {
        let runtime = PatchRuntime::new(sample_rate, patch);
        let voices = (0..MAX_VOICES as u32).map(|i| runtime.voice(i)).collect();
        Self {
            runtime,
            voices,
            next_age: 0,
            held: NoteStack::default(),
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
        self.runtime.apply(new, &mut self.voices);
    }

    fn render_range(&mut self, out: &mut StereoBuf, from: usize, to: usize) {
        if from < to {
            for v in self.voices.iter_mut() {
                v.render(&self.runtime.bp, out, from..to);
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
        let mut next = self.runtime.patch;
        if next.set(id.param(), value) {
            self.apply_patch(next.sanitized());
        }
    }

    fn set_patch(&mut self, patch: &SynthPatch) {
        self.apply_patch(patch.sanitized());
    }

    fn live_patch(&self) -> Option<SynthPatch> {
        Some(self.runtime.patch)
    }

    fn render(&mut self, events: &[TimedEvent], out: &mut StereoBuf) {
        // Frame-0 events first, so parameter changes there shape this block's
        // ramps. Later events split the block at their frames.
        let mut rest = events;
        while let Some((e, tail)) = rest.split_first() {
            if e.frame != 0 {
                break;
            }
            self.handle(e.event);
            rest = tail;
        }
        self.runtime.start_ramps();
        let mut pos = 0;
        for e in rest {
            let at = usize::from(e.frame).clamp(pos, BLOCK);
            self.render_range(out, pos, at);
            self.handle(e.event);
            pos = at;
        }
        self.render_range(out, pos, BLOCK);
    }

    fn all_notes_off(&mut self) {
        self.held.clear();
        for v in self.voices.iter_mut() {
            v.kill();
        }
    }
}

#[cfg(test)]
mod tests;
