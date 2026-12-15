//! One synth voice: three oscillators, white noise, an amp envelope, glide and
//! velocity (PLAN.md 3.2). The filter and LFO arrive in M3.

use std::ops::Range;

use dsp::adsr::{Adsr, AdsrParams};
use dsp::noise::WhiteNoise;
use dsp::osc::{Osc, Waveform};
use dsp::pitch::midi_to_hz;
use dsp::smoothed::Smoothed;
use dsp::{BLOCK, StereoBuf};

use super::patch::OSCS;

/// Oscillator frequencies (and the glide) update every this many frames.
pub(crate) const CONTROL_FRAMES: usize = 16;
/// Velocity changes on a sounding voice (steal, retrigger) glide over this.
const VEL_SMOOTH_S: f32 = 0.005;
/// Full-range release time of panic and all-notes-off.
pub(crate) const PANIC_RELEASE_S: f32 = 0.03;

/// A per-block linear ramp: the value at frame `i` is `start + step * i`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Ramp {
    pub(crate) start: f32,
    pub(crate) step: f32,
}

impl Ramp {
    pub(crate) fn new(start: f32, end: f32) -> Self {
        Self {
            start,
            step: (end - start) / BLOCK as f32,
        }
    }

    #[inline]
    pub(crate) fn at(self, i: usize) -> f32 {
        self.start + self.step * i as f32
    }

    /// Exactly zero over the whole block, so the source can be skipped.
    fn is_silent(self) -> bool {
        self.start == 0.0 && self.step == 0.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ramp_ends_exactly_on_the_next_block_start() {
        let r = Ramp::new(0.25, 1.0);
        assert_eq!(r.at(0), 0.25);
        assert!((r.at(BLOCK / 2) - 0.625).abs() < 1e-6);
        assert!((r.at(BLOCK) - 1.0).abs() < 1e-6);
        assert!(Ramp::new(0.0, 0.0).is_silent() && !Ramp::new(0.0, 0.1).is_silent());
    }
}

/// Everything a voice needs from the instrument for one block (or the part of
/// it after a parameter event).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BlockParams {
    pub(crate) waves: [Waveform; OSCS],
    /// Smoothed like the levels: the DC-free pulse moves both its levels and
    /// an edge when the width changes, so a jump would click.
    pub(crate) pulse_widths: [Ramp; OSCS],
    /// `semis + cents / 100` per oscillator.
    pub(crate) detune: [f32; OSCS],
    /// Oscillator levels, then the noise level.
    pub(crate) levels: [Ramp; OSCS + 1],
    pub(crate) out_l: Ramp,
    pub(crate) out_r: Ramp,
}

#[derive(Debug)]
pub(crate) struct Voice {
    oscs: [Osc; OSCS],
    noise: WhiteNoise,
    env: Adsr,
    /// The MIDI note this voice plays (or last played).
    note: u8,
    /// The key is held (note-on seen, note-off not yet).
    gate: bool,
    /// Note-on order, for stealing the oldest voice.
    age: u64,
    /// Current pitch as a fractional MIDI note, stepped once per control tick.
    pitch: Smoothed,
    vel_gain: Smoothed,
}

impl Voice {
    pub(crate) fn new(index: u32, env: AdsrParams, glide_s: f32, sample_rate: f32) -> Self {
        Self {
            oscs: std::array::from_fn(|_| Osc::new(sample_rate)),
            noise: WhiteNoise::new(index),
            env: Adsr::new(env, sample_rate),
            note: 0,
            gate: false,
            age: 0,
            pitch: Smoothed::new(60.0, glide_s, sample_rate / CONTROL_FRAMES as f32),
            vel_gain: Smoothed::new(0.0, VEL_SMOOTH_S, sample_rate),
        }
    }

    pub(crate) fn note(&self) -> u8 {
        self.note
    }

    pub(crate) fn gate(&self) -> bool {
        self.gate
    }

    pub(crate) fn age(&self) -> u64 {
        self.age
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.env.is_idle()
    }

    pub(crate) fn is_releasing(&self) -> bool {
        self.env.is_releasing()
    }

    pub(crate) fn level(&self) -> f32 {
        self.env.level()
    }

    #[cfg(test)]
    pub(crate) fn stage(&self) -> dsp::adsr::Stage {
        self.env.stage()
    }

    #[cfg(test)]
    pub(crate) fn pitch(&self) -> f32 {
        self.pitch.value()
    }

    #[cfg(test)]
    pub(crate) fn pitch_target(&self) -> f32 {
        self.pitch.target()
    }

    #[cfg(test)]
    pub(crate) fn osc_freq(&self, k: usize) -> f32 {
        self.oscs[k].freq()
    }

    pub(crate) fn set_env(&mut self, params: AdsrParams) {
        self.env.set_params(params);
    }

    pub(crate) fn set_glide(&mut self, glide_s: f32, sample_rate: f32) {
        self.pitch
            .set_time(glide_s, sample_rate / CONTROL_FRAMES as f32);
    }

    /// Starts a note. The envelope attacks from its current level, so a steal
    /// or retrigger never jumps. A voice that was silent starts its
    /// oscillators at phase 0 (a zero crossing) and takes the pitch directly.
    pub(crate) fn start(
        &mut self,
        note: u8,
        vel_gain: f32,
        age: u64,
        glide: bool,
        bp: &BlockParams,
    ) {
        if self.env.is_idle() {
            for o in &mut self.oscs {
                o.reset_phase();
            }
            self.vel_gain.snap(vel_gain);
            self.pitch.snap(f32::from(note));
        } else {
            self.vel_gain.set_target(vel_gain);
            self.set_pitch(note, glide);
        }
        self.note = note;
        self.gate = true;
        self.age = age;
        self.env.note_on();
        self.update_freqs(bp);
    }

    /// Mono: moves to another note while the key gate stays on. With `retrigger`
    /// the envelope attacks again (from its current level).
    pub(crate) fn change_note(&mut self, note: u8, glide: bool, retrigger: bool, bp: &BlockParams) {
        self.note = note;
        self.gate = true;
        self.set_pitch(note, glide);
        if retrigger {
            self.env.note_on();
        }
        self.update_freqs(bp);
    }

    fn set_pitch(&mut self, note: u8, glide: bool) {
        if glide {
            self.pitch.set_target(f32::from(note));
        } else {
            self.pitch.snap(f32::from(note));
        }
    }

    pub(crate) fn release(&mut self) {
        self.gate = false;
        self.env.note_off();
    }

    /// Quick release for panic and all-notes-off.
    pub(crate) fn kill(&mut self) {
        self.gate = false;
        self.env.fast_release(PANIC_RELEASE_S);
    }

    /// Recomputes oscillator frequencies from the current pitch.
    pub(crate) fn update_freqs(&mut self, bp: &BlockParams) {
        let pitch = self.pitch.value();
        for (o, d) in self.oscs.iter_mut().zip(bp.detune) {
            o.set_freq(midi_to_hz(pitch + d));
        }
    }

    /// Adds frames `range` of this voice into `out`.
    pub(crate) fn render(&mut self, bp: &BlockParams, out: &mut StereoBuf, range: Range<usize>) {
        if self.env.is_idle() {
            return;
        }
        for (k, o) in self.oscs.iter_mut().enumerate() {
            o.set_wave(bp.waves[k]);
            o.set_pulse_width(bp.pulse_widths[k].at(range.start));
        }
        let active: [bool; OSCS + 1] = std::array::from_fn(|k| !bp.levels[k].is_silent());
        for i in range {
            if i % CONTROL_FRAMES == 0 {
                if !self.pitch.is_settled() {
                    self.pitch.next_value();
                }
                self.update_freqs(bp);
                for (o, pw) in self.oscs.iter_mut().zip(bp.pulse_widths) {
                    o.set_pulse_width(pw.at(i));
                }
            }
            let mut s = 0.0;
            for ((o, level), on) in self.oscs.iter_mut().zip(bp.levels).zip(active) {
                if on {
                    s += o.next_sample() * level.at(i);
                }
            }
            if active[OSCS] {
                s += self.noise.next_sample() * bp.levels[OSCS].at(i);
            }
            let v = s * self.env.next_value() * self.vel_gain.next_value();
            out.l[i] += v * bp.out_l.at(i);
            out.r[i] += v * bp.out_r.at(i);
            if self.env.is_idle() {
                self.gate = false;
                return;
            }
        }
    }
}
