//! The polyphonic subtractive synth instrument (PLAN.md 3).

mod compile;
mod note_stack;
mod patch;
mod voice;

use dsp::smoothed::Smoothed;
use dsp::{BLOCK, StereoBuf};
use project::ids::{NO_INSERT, ParamId, ParamKind};

use crate::instrument::{Instrument, NoteEvent, TimedEvent};
pub use compile::compile_patch;
use note_stack::NoteStack;
pub use patch::{
    FilterSettings, FixedRouting, LfoSettings, MAX_VOICES, OSCS, OscSettings, SynthPatch,
};
use voice::{BlockParams, Ramp, SOURCES, Voice, VoiceConfig};

/// Peak of one full-velocity voice playing a single full-level sine: about
/// -12 dBFS, leaving headroom for chords (PLAN.md 5.6).
pub const VOICE_GAIN: f32 = 0.25;
/// Time constant of level, pan and trim changes (applied per block).
const GAIN_SMOOTH_S: f32 = 0.010;

/// Values that change smoothly: oscillator levels, noise, left and right
/// output (pan, trim and [`VOICE_GAIN`] folded in), pulse widths, then the base
/// cutoff (in octaves) and resonance. Stepped once per block and ramped
/// linearly within it.
const GAINS: usize = OSCS + 3 + OSCS + 2;
const PW_INDEX: usize = OSCS + 3;
const CUTOFF_INDEX: usize = PW_INDEX + OSCS;

#[derive(Debug)]
pub struct SynthInstrument {
    sample_rate: f32,
    patch: SynthPatch,
    voices: Box<[Voice]>,
    next_age: u64,
    held: NoteStack,
    gains: [Smoothed; GAINS],
    bp: BlockParams,
}

impl SynthInstrument {
    /// Allocates the voice pool. Call off the audio thread.
    #[must_use]
    pub fn new(sample_rate: f32, patch: SynthPatch) -> Self {
        let patch = patch.sanitized();
        let block_rate = sample_rate / BLOCK as f32;
        let config = VoiceConfig {
            envs: [patch.amp_env, patch.filter_env],
            level_decays: level_decays(&patch),
            glide_s: patch.glide_s,
            sample_rate,
        };
        let voices = (0..MAX_VOICES as u32)
            .map(|i| Voice::new(i, &config))
            .collect();
        let mut synth = Self {
            sample_rate,
            patch,
            voices,
            next_age: 0,
            held: NoteStack::default(),
            gains: [Smoothed::new(0.0, GAIN_SMOOTH_S, block_rate); GAINS],
            bp: BlockParams::default(),
        };
        let targets = synth.gain_targets();
        for (g, target) in synth.gains.iter_mut().zip(targets) {
            g.snap(target);
        }
        synth.refresh_discrete();
        synth
    }

    #[must_use]
    pub fn patch(&self) -> &SynthPatch {
        &self.patch
    }

    /// Number of voices currently making sound.
    #[must_use]
    pub fn active_voices(&self) -> usize {
        self.voices.iter().filter(|v| !v.is_idle()).count()
    }

    fn gain_targets(&self) -> [f32; GAINS] {
        let p = &self.patch;
        let out = VOICE_GAIN * dsp::db::db_to_gain(p.trim_db);
        // Balance law: centre is unity on both sides, panning turns one down.
        let (l, r) = ((1.0 - p.pan).min(1.0), (1.0 + p.pan).min(1.0));
        let mut t = [0.0; GAINS];
        for (k, o) in p.oscs.iter().enumerate() {
            t[k] = o.level;
        }
        t[OSCS] = p.noise_level;
        t[OSCS + 1] = out * l;
        t[OSCS + 2] = out * r;
        for (k, o) in p.oscs.iter().enumerate() {
            t[PW_INDEX + k] = o.pulse_width;
        }
        t[CUTOFF_INDEX] = p.filter.cutoff_hz.log2();
        t[CUTOFF_INDEX + 1] = p.filter.resonance;
        t
    }

    /// Copies the settings that switch immediately into the block parameters.
    fn refresh_discrete(&mut self) {
        for (k, o) in self.patch.oscs.iter().enumerate() {
            self.bp.waves[k] = o.wave;
            self.bp.detune[k] = o.semis + o.cents / 100.0;
            self.bp.fixed_hz[k] = o.fixed_freq_hz;
        }
        self.bp.env_on = level_decays(&self.patch).map(|d| d > 0.0);
        self.bp.pitch_env_semis = self.patch.pitch_env_semis;
        self.bp.pitch_env_decay_s = self.patch.pitch_env_decay_s;
        self.bp.filter_mode = self.patch.filter.mode;
        self.bp.keytrack = self.patch.filter.keytrack;
        self.bp.drive = self.patch.filter.drive;
        self.bp.lfo = self.patch.lfo;
        self.bp.routing = self.patch.routing;
    }

    /// Steps the gain smoothers once and sets this block's ramps.
    fn start_ramps(&mut self) {
        let targets = self.gain_targets();
        let mut ramps = [Ramp::default(); GAINS];
        for ((g, t), r) in self.gains.iter_mut().zip(targets).zip(&mut ramps) {
            g.set_target(t);
            let start = g.value();
            *r = Ramp::new(start, g.next_value());
        }
        self.bp.levels.copy_from_slice(&ramps[..=OSCS]);
        self.bp.out_l = ramps[OSCS + 1];
        self.bp.out_r = ramps[OSCS + 2];
        self.bp
            .pulse_widths
            .copy_from_slice(&ramps[PW_INDEX..CUTOFF_INDEX]);
        self.bp.cutoff_oct = ramps[CUTOFF_INDEX];
        self.bp.resonance = ramps[CUTOFF_INDEX + 1];
    }

    fn is_mono(&self) -> bool {
        self.patch.voices == 1
    }

    /// Velocity as 0..1.
    fn vel_norm(vel: u8) -> f32 {
        f32::from(vel.min(127)) / 127.0
    }

    fn vel_gain(&self, vel: u8) -> f32 {
        1.0 + (Self::vel_norm(vel) - 1.0) * self.patch.vel_sens
    }

    fn take_age(&mut self) -> u64 {
        self.next_age += 1;
        self.next_age
    }

    fn note_on(&mut self, pitch: u8, vel: u8) {
        let gain = self.vel_gain(vel);
        let vel_norm = Self::vel_norm(vel);
        let age = self.take_age();
        if self.is_mono() {
            self.mono_note_on(pitch, gain, vel_norm, age);
            return;
        }
        let limit = usize::from(self.patch.voices);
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
        self.voices[index].start(pitch, gain, vel_norm, age, false, &self.bp);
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
        let glide = self.patch.glide_s > 0.0;
        let legato = self.patch.legato;
        let v = &mut self.voices[0];
        if v.gate() {
            // Overlapping notes glide; legato keeps the envelope going.
            if legato {
                v.change_note(pitch, glide, false, &self.bp);
            } else {
                v.start(pitch, gain, vel_norm, age, glide, &self.bp);
            }
        } else {
            v.start(pitch, gain, vel_norm, age, false, &self.bp);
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
                let glide = self.patch.glide_s > 0.0;
                v.change_note(back, glide, !self.patch.legato, &self.bp);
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

    /// Gives every voice the envelopes that differ from `old`'s. Idle voices
    /// too: they play with these at their next note.
    fn push_envelopes(&mut self, old: &SynthPatch) {
        let patch = self.patch;
        let decays = level_decays(&patch);
        let decays_changed = decays != level_decays(old);
        for v in self.voices.iter_mut() {
            if patch.amp_env != old.amp_env {
                v.set_env(patch.amp_env);
            }
            if patch.filter_env != old.filter_env {
                v.set_filter_env(patch.filter_env);
            }
            if decays_changed {
                v.set_level_envs(decays);
            }
        }
    }

    fn apply_patch(&mut self, new: SynthPatch) {
        let old = std::mem::replace(&mut self.patch, new);
        if new.voices != old.voices {
            self.release_all();
        }
        self.push_envelopes(&old);
        if new.glide_s != old.glide_s {
            for v in self.voices.iter_mut() {
                v.set_glide(new.glide_s, self.sample_rate);
            }
        }
        if block_params_changed(&new, &old) {
            self.refresh_discrete();
            for v in self.voices.iter_mut().filter(|v| !v.is_idle()) {
                v.update_freqs(&self.bp);
            }
        }
    }

    fn render_range(&mut self, out: &mut StereoBuf, from: usize, to: usize) {
        if from < to {
            for v in self.voices.iter_mut() {
                v.render(&self.bp, out, from..to);
            }
        }
    }
}

/// The level decay of each source: the oscillators, then the noise.
fn level_decays(patch: &SynthPatch) -> [f32; SOURCES] {
    std::array::from_fn(|k| {
        patch
            .oscs
            .get(k)
            .map_or(patch.noise_env_decay_s, |o| o.env_decay_s)
    })
}

/// Whether a setting that [`SynthInstrument::refresh_discrete`] copies, or
/// one that sets frequencies, differs.
fn block_params_changed(new: &SynthPatch, old: &SynthPatch) -> bool {
    new.oscs != old.oscs
        || new.filter != old.filter
        || new.lfo != old.lfo
        || new.routing != old.routing
        || new.noise_env_decay_s != old.noise_env_decay_s
        || new.pitch_env_semis != old.pitch_env_semis
        || new.pitch_env_decay_s != old.pitch_env_decay_s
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
        let mut next = self.patch;
        if next.set(id.param(), value) {
            self.apply_patch(next.sanitized());
        }
    }

    fn set_patch(&mut self, patch: &SynthPatch) {
        self.apply_patch(patch.sanitized());
    }

    fn live_patch(&self) -> Option<SynthPatch> {
        Some(self.patch)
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
        self.start_ramps();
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
