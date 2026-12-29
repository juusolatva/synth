//! The drum kit: one patch per pad, each with its own two voices, triggered by
//! note (PLAN.md 3.3). The voices and the patch code are the synth's.

use std::sync::Arc;

use dsp::StereoBuf;
use project::ids::synth::{INDEX_MASK, PAD_SHIFT};
use project::ids::{NO_INSERT, ParamId, ParamKind};
use project::model::MAX_PADS;
use project::patch::SoundModel;

use super::crash::CrashSound;
use super::layer::Layered;
use super::patch::SynthPatch;
use super::ride::RideSound;
use super::runtime::{BlockRender, PatchRuntime, render_block};
use super::voice::Voice;
use crate::crash::CrashBank;
use crate::instrument::{BeatClock, Instrument, NoteEvent, TimedEvent};

/// Voices per pad: a new hit, and the previous one fading out.
const PAD_VOICES: usize = 2;
/// `pad_of_note` entry of a note no pad plays.
const NO_PAD: u8 = 0xFF;

/// What a pad is built from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PadConfig {
    /// The MIDI note that triggers the pad.
    pub note: u8,
    /// The note the pad's patch plays at.
    pub tune: u8,
    /// Pads of one group cut each other off; 0 is no group.
    pub choke: u8,
    pub patch: SynthPatch,
}

#[derive(Debug)]
struct Pad {
    runtime: PatchRuntime,
    /// The knobs' patch and the automation over it; `runtime` plays both.
    layer: Layered,
    voices: [Voice; PAD_VOICES],
    /// Always there, so that a live change to a ride allocates nothing.
    ride: RideSound,
    /// Always there too, for a live change to a crash.
    crash: CrashSound,
    tune: u8,
    choke: u8,
}

impl Pad {
    /// `index` is the pad's position, which seeds its voices' noise.
    fn new(index: u32, config: &PadConfig, sound: &PadSound) -> Self {
        let sample_rate = sound.sample_rate;
        let runtime = PatchRuntime::new(sample_rate, config.patch);
        let seed = index * PAD_VOICES as u32;
        Self {
            voices: std::array::from_fn(|v| runtime.voice(seed + v as u32)),
            ride: RideSound::new(sample_rate),
            crash: CrashSound::new(Arc::clone(&sound.crash)),
            layer: Layered::new(runtime.patch),
            runtime,
            tune: config.tune.min(127),
            choke: config.choke,
        }
    }

    fn choke_voices(&mut self) {
        for v in self.voices.iter_mut().filter(|v| !v.is_idle()) {
            v.choke();
        }
    }

    /// Another pad of the group was hit.
    fn choke(&mut self) {
        self.choke_voices();
        self.ride.choke();
        self.crash.choke();
    }

    /// Starts a hit on an idle voice, else the oldest, and cuts off the other.
    /// A ride or a crash takes the hit itself, on top of what rings.
    fn hit(&mut self, vel: u8, age: u64) {
        let gain = self.runtime.vel_gain(vel);
        match self.runtime.patch.model {
            SoundModel::Ride => {
                // voices of an earlier sound
                self.choke_voices();
                self.ride.hit(gain);
                return;
            }
            SoundModel::Crash => {
                self.choke_voices();
                self.crash.hit(gain);
                return;
            }
            SoundModel::Synth | SoundModel::String => {}
        }
        let index = self
            .voices
            .iter()
            .position(Voice::is_idle)
            .or_else(|| (0..PAD_VOICES).min_by_key(|&i| self.voices[i].age()))
            .unwrap_or(0);
        self.choke_voices_except(index);
        let vel_norm = PatchRuntime::vel_norm(vel);
        self.voices[index].start(self.tune, gain, vel_norm, age, false, &self.runtime.bp);
    }

    fn choke_voices_except(&mut self, keep: usize) {
        for (i, v) in self.voices.iter_mut().enumerate() {
            if i != keep && !v.is_idle() {
                v.choke();
            }
        }
    }

    /// Whether the patch holds a note until it is let go.
    fn sustains(&self) -> bool {
        self.runtime.patch.amp_env.sustain > 0.0
    }

    /// A pad without sustain is a one-shot: it plays to its end.
    fn note_off(&mut self) {
        let sustains = self.sustains();
        for v in self.voices.iter_mut().filter(|v| v.gate()) {
            if sustains {
                v.release();
            } else {
                v.lift_gate();
            }
        }
    }

    /// Switches to `patch` (already sanitized).
    fn apply(&mut self, patch: SynthPatch) {
        self.runtime.apply(patch, &mut self.voices);
        if self.sustains() {
            self.release_lifted();
        }
    }

    /// Plays the knobs' patch with the automation over it.
    fn refresh(&mut self) {
        self.apply(self.layer.played());
    }

    /// Takes this pad's part of the kit's automated parameters.
    fn set_lanes(&mut self, lanes: impl Iterator<Item = (u16, f32)>) {
        if !self.layer.set_lanes(lanes) {
            return;
        }
        self.refresh();
        // With nothing sounding there is nothing to glide from.
        let cymbals = self.ride.is_ringing() || self.crash.is_ringing();
        if self.voices.iter().all(Voice::is_idle) && !cymbals {
            self.runtime.snap_gains();
        }
    }

    /// Releases the one-shots whose note-off already came. With a sustain they
    /// would hold until Stop, as no second note-off follows. Choked and killed
    /// voices are releasing already and keep their fast release.
    fn release_lifted(&mut self) {
        let lifted = |v: &&mut Voice| !v.gate() && !v.is_idle() && !v.is_releasing();
        self.voices
            .iter_mut()
            .filter(lifted)
            .for_each(Voice::release);
    }
}

/// What every pad of a kit is built with.
struct PadSound {
    sample_rate: f32,
    crash: Arc<CrashBank>,
}

/// `DrumKit::split` has a bit for every pad.
const _: () = assert!(MAX_PADS <= u16::BITS as usize);

#[derive(Debug)]
pub struct DrumKit {
    pads: Box<[Pad]>,
    /// The pad each MIDI note triggers, or [`NO_PAD`].
    pad_of_note: [u8; 128],
    next_age: u64,
    /// Bit `p`: pad `p` renders into `outputs[p]`, for its channel strip.
    split: u16,
    /// One buffer per pad, preallocated.
    outputs: Box<[StereoBuf]>,
}

impl DrumKit {
    /// Allocates the pads, their voices and cymbals. Call off the audio thread.
    #[must_use]
    pub fn new(sample_rate: f32, pads: &[PadConfig]) -> Self {
        let pads = &pads[..pads.len().min(MAX_PADS)];
        let mut pad_of_note = [NO_PAD; 128];
        for (i, config) in pads.iter().enumerate() {
            if let Some(slot) = pad_of_note.get_mut(usize::from(config.note)) {
                *slot = i as u8;
            }
        }
        let sound = PadSound {
            sample_rate,
            crash: crate::crash::bank(sample_rate.round() as u32),
        };
        Self {
            pads: pads
                .iter()
                .enumerate()
                .map(|(i, config)| Pad::new(i as u32, config, &sound))
                .collect(),
            pad_of_note,
            next_age: 0,
            split: 0,
            outputs: vec![StereoBuf::SILENT; pads.len()].into_boxed_slice(),
        }
    }

    /// Number of voices currently making sound.
    #[must_use]
    pub fn active_voices(&self) -> usize {
        let voices = self.pads.iter().flat_map(|p| &p.voices);
        voices.filter(|v| !v.is_idle()).count()
    }

    fn is_split(&self, pad: usize) -> bool {
        self.split >> pad & 1 == 1
    }

    fn pad_index(&self, pitch: u8) -> Option<usize> {
        let pad = *self.pad_of_note.get(usize::from(pitch))?;
        (pad != NO_PAD).then_some(usize::from(pad))
    }

    fn note_on(&mut self, pitch: u8, vel: u8) {
        let Some(hit) = self.pad_index(pitch) else {
            return;
        };
        let group = self.pads[hit].choke;
        if group != 0 {
            for (i, pad) in self.pads.iter_mut().enumerate() {
                if i != hit && pad.choke == group {
                    pad.choke();
                }
            }
        }
        self.next_age += 1;
        self.pads[hit].hit(vel, self.next_age);
    }

    fn note_off(&mut self, pitch: u8) {
        if let Some(pad) = self.pad_index(pitch) {
            self.pads[pad].note_off();
        }
    }
}

impl BlockRender for DrumKit {
    /// Every pad steps, sounding or not, so that the ramps do not depend on
    /// when a pad was last hit.
    fn start_ramps(&mut self) {
        for pad in &mut self.pads {
            pad.runtime.start_ramps();
            pad.ride.housekeeping();
        }
    }

    fn render_range(&mut self, out: &mut StereoBuf, from: usize, to: usize) {
        if from >= to {
            return;
        }
        let split = self.split;
        for (i, (pad, own)) in self.pads.iter_mut().zip(&mut self.outputs).enumerate() {
            let target = if split >> i & 1 == 1 { own } else { &mut *out };
            for v in &mut pad.voices {
                v.render(&pad.runtime.bp, target, from..to);
            }
            pad.ride.render(&pad.runtime.bp, target, from..to);
            pad.crash.pass(to - from);
            if pad.crash.is_ringing() {
                pad.crash.mix(&pad.runtime.bp, target, from..to);
            }
        }
    }
}

impl Instrument for DrumKit {
    fn handle(&mut self, event: NoteEvent) {
        match event {
            NoteEvent::On { pitch, vel: 0 } | NoteEvent::Off { pitch } => self.note_off(pitch),
            NoteEvent::On { pitch, vel } => self.note_on(pitch, vel),
            NoteEvent::AllOff => self.all_notes_off(),
            NoteEvent::Param { id, value } => self.set_param(id, value),
        }
    }

    /// The pad is in the bits above the synth parameter index.
    fn set_param(&mut self, id: ParamId, value: f32) {
        if id.kind() != Some(ParamKind::Synth) || id.insert() != NO_INSERT {
            return;
        }
        let Some(pad) = self.pads.get_mut(usize::from(id.param() >> PAD_SHIFT)) else {
            return;
        };
        if pad.layer.set(id.param() & INDEX_MASK, value) {
            pad.refresh();
        }
    }

    fn set_pad_patch(&mut self, pad: u8, patch: &SynthPatch) {
        if let Some(pad) = self.pads.get_mut(usize::from(pad)) {
            pad.layer.replace(patch.sanitized());
            pad.refresh();
        }
    }

    fn live_pad_patch(&self, pad: u8) -> Option<SynthPatch> {
        self.pads.get(usize::from(pad)).map(|p| p.layer.base())
    }

    fn set_pad_choke(&mut self, pad: u8, group: u8) {
        if let Some(pad) = self.pads.get_mut(usize::from(pad)) {
            pad.choke = group;
        }
    }

    fn pad_choke(&self, pad: u8) -> Option<u8> {
        self.pads.get(usize::from(pad)).map(|p| p.choke)
    }

    fn set_lanes(&mut self, lanes: &[(u16, f32)]) {
        for (i, pad) in self.pads.iter_mut().enumerate() {
            let own = lanes
                .iter()
                .filter(|(id, _)| usize::from(id >> PAD_SHIFT) == i);
            pad.set_lanes(own.map(|&(id, value)| (id & INDEX_MASK, value)));
        }
    }

    fn lane_value(&self, param: u16) -> Option<f32> {
        let pad = self.pads.get(usize::from(param >> PAD_SHIFT))?;
        pad.layer.lane_value(param & INDEX_MASK)
    }

    fn set_clock(&mut self, clock: &BeatClock) {
        for pad in &mut self.pads {
            pad.runtime.bp.clock = *clock;
        }
    }

    fn render(&mut self, events: &[TimedEvent], out: &mut StereoBuf) {
        for pad in 0..self.outputs.len() {
            if self.is_split(pad) {
                self.outputs[pad].clear();
            }
        }
        render_block(self, events, out);
    }

    fn set_split(&mut self, mask: u16) {
        self.split = mask;
    }

    fn pad_output(&self, pad: u8) -> Option<&StereoBuf> {
        let pad = usize::from(pad);
        self.outputs.get(pad).filter(|_| self.is_split(pad))
    }

    fn restart_variations(&mut self) {
        for pad in &mut self.pads {
            pad.crash.restart_variations();
        }
    }

    fn all_notes_off(&mut self) {
        for pad in &mut self.pads {
            pad.voices.iter_mut().for_each(Voice::kill);
            pad.ride.stop();
            pad.crash.stop();
        }
    }
}

#[cfg(test)]
mod tests;
