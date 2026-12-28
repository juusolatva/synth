//! One synth voice: its sources, a filter, its modulation, an amp envelope,
//! glide and velocity (PLAN.md 3.2, 3.5, 3.6).

use std::ops::Range;

use dsp::adsr::{Adsr, AdsrParams};
use dsp::osc::Waveform;
use dsp::smoothed::Smoothed;
use dsp::string::StringSettings;
use dsp::svf::{FilterMode, Svf};
use dsp::unison::Stack;
use dsp::{BLOCK, StereoBuf};

use super::matrix::Matrix;
use super::modulation::{Modulation, Played, Tick};
use super::noise_fm::NoiseFm;
use super::patch::{FixedRouting, LfoSettings, OSCS};
use super::sources::{LevelSettings, SOURCES, Sources};
use crate::instrument::BeatClock;
use string::Strung;

mod stacked;
mod string;

/// Oscillator frequencies, the glide, the LFO, the filter coefficients and the
/// tremolo ramp update every this many frames.
pub(crate) const CONTROL_FRAMES: usize = 16;
/// Velocity changes on a sounding voice (steal, retrigger) glide over this.
const VEL_SMOOTH_S: f32 = 0.005;
/// Full-range release time of panic and all-notes-off.
pub(crate) const PANIC_RELEASE_S: f32 = 0.03;
/// Full-range release time of a choked drum voice.
pub(crate) const CHOKE_S: f32 = 0.005;

/// What every voice of an instrument is built with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VoiceConfig {
    /// Amp, filter and mod envelope.
    pub(crate) envs: [AdsrParams; 3],
    pub(crate) levels: LevelSettings,
    pub(crate) glide_s: f32,
    pub(crate) sample_rate: f32,
}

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
    /// Fixed frequency per oscillator (0 = follow the note).
    pub(crate) fixed_hz: [f32; OSCS],
    /// Whether each source (oscillators, then noise) has a level envelope.
    pub(crate) env_on: [bool; SOURCES],
    pub(crate) noise_fm: NoiseFm,
    pub(crate) pitch_env_semis: f32,
    pub(crate) pitch_env_decay_s: f32,
    /// Oscillator levels, then the noise level.
    pub(crate) levels: [Ramp; OSCS + 1],
    pub(crate) out_l: Ramp,
    pub(crate) out_r: Ramp,
    /// Base cutoff as `log2(cutoff_hz)` (smoothed in octaves), and resonance.
    pub(crate) cutoff_oct: Ramp,
    pub(crate) resonance: Ramp,
    pub(crate) filter_mode: FilterMode,
    pub(crate) keytrack: f32,
    pub(crate) drive: f32,
    pub(crate) lfo: LfoSettings,
    pub(crate) routing: FixedRouting,
    pub(crate) lfo2: LfoSettings,
    pub(super) matrix: Matrix,
    /// The noise source is pink, not white.
    pub(crate) pink: bool,
    /// Where the song is, for the synced LFOs.
    pub(crate) clock: BeatClock,
    /// The unison of each oscillator, and whether any of them is stacked.
    pub(crate) unison: [Stack; OSCS],
    pub(crate) stacked: bool,
    /// Notes started now play a string, with `string`'s settings.
    pub(crate) strung: bool,
    pub(crate) string: StringSettings,
}

#[derive(Debug)]
pub(crate) struct Voice {
    sources: Sources,
    env: Adsr,
    filter: Svf,
    /// The right channel of a stereo voice: `filter`'s coefficients and a
    /// state of its own.
    right: Svf,
    /// Unison has spread the voice; it stays so until a note from silence.
    stereo: bool,
    /// Not the plain oscillators: a string, spread, or fading an old source
    /// out. It is one flag so that the plain path keeps its one test.
    aside: bool,
    strung: Box<Strung>,
    modulation: Modulation,
    /// The voice started from idle and has not had its first control tick.
    fresh: bool,
    /// Note velocity 0..1, kept by legato note changes.
    vel_norm: f32,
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
    pub(crate) fn new(index: u32, config: &VoiceConfig) -> Self {
        let VoiceConfig {
            envs,
            levels,
            glide_s,
            sample_rate,
        } = *config;
        Self {
            sources: Sources::new(index, levels, sample_rate),
            env: Adsr::new(envs[0], sample_rate),
            filter: Svf::new(sample_rate),
            right: Svf::new(sample_rate),
            stereo: false,
            aside: false,
            strung: Box::new(Strung::new(index, sample_rate)),
            modulation: Modulation::new(index, [envs[1], envs[2]], sample_rate),
            fresh: false,
            vel_norm: 0.0,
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
    pub(crate) fn filter_env_params(&self) -> AdsrParams {
        self.modulation.filter_env.params()
    }

    #[cfg(test)]
    pub(crate) fn filter_env_level(&self) -> f32 {
        self.modulation.filter_env.level()
    }

    #[cfg(test)]
    pub(crate) fn filter_env_stage(&self) -> dsp::adsr::Stage {
        self.modulation.filter_env.stage()
    }

    #[cfg(test)]
    pub(crate) fn mod_env_level(&self) -> f32 {
        self.modulation.mod_env.level()
    }

    /// The tremolo gain applied to the last rendered frame.
    #[cfg(test)]
    pub(crate) fn trem(&self) -> f32 {
        self.modulation.trem()
    }

    #[cfg(test)]
    pub(crate) fn fade_elapsed_s(&self) -> f32 {
        self.modulation.fade_elapsed_s()
    }

    #[cfg(test)]
    pub(crate) fn osc_freq(&self, k: usize) -> f32 {
        self.sources.freq(k)
    }

    pub(crate) fn set_env(&mut self, params: AdsrParams) {
        self.env.set_params(params);
    }

    pub(crate) fn set_filter_env(&mut self, params: AdsrParams) {
        self.modulation.filter_env.set_params(params);
    }

    pub(crate) fn set_mod_env(&mut self, params: AdsrParams) {
        self.modulation.mod_env.set_params(params);
    }

    /// Switches the level envelopes from the settings `old` to `levels`.
    pub(crate) fn set_level_envs(&mut self, old: LevelSettings, levels: LevelSettings) {
        let sounding = !self.is_idle() && self.modulation.fade_elapsed_s() > 0.0;
        self.sources.set_level_envs(old, levels, sounding);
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
        vel_norm: f32,
        age: u64,
        glide: bool,
        bp: &BlockParams,
    ) {
        let sounding = !self.env.is_idle();
        if sounding {
            self.restrike(note, bp);
        }
        if !sounding {
            // Everything that carries state from the last note starts clean.
            self.sources.reset();
            self.filter.reset();
            self.stereo = false;
            self.aside = self.strung.start_from_silence(bp.strung);
            self.modulation.reset();
            self.fresh = true;
            self.vel_gain.snap(vel_gain);
            self.pitch.snap(f32::from(note));
        } else {
            self.vel_gain.set_target(vel_gain);
            self.set_pitch(note, glide);
        }
        self.note = note;
        self.gate = true;
        self.age = age;
        self.vel_norm = vel_norm;
        self.retrigger(bp);
        self.update_freqs(bp);
    }

    /// A new attack: the envelopes, the LFO fade and (if set) the LFO phase.
    fn retrigger(&mut self, bp: &BlockParams) {
        self.env.note_on();
        self.sources.retrigger();
        self.modulation.retrigger(bp);
    }

    /// Mono: moves to another note while the key gate stays on. With `retrigger`
    /// the envelope attacks again (from its current level).
    pub(crate) fn change_note(&mut self, note: u8, glide: bool, retrigger: bool, bp: &BlockParams) {
        self.strung.change_note(note, self.note, retrigger);
        self.note = note;
        self.gate = true;
        self.set_pitch(note, glide);
        if retrigger {
            self.retrigger(bp);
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
        self.modulation.release();
        self.strung.release();
    }

    /// Quick release for panic and all-notes-off.
    pub(crate) fn kill(&mut self) {
        self.strung.mute_feed();
        self.fade_out(PANIC_RELEASE_S);
    }

    /// Cut off by another drum hit.
    pub(crate) fn choke(&mut self) {
        self.fade_out(CHOKE_S);
    }

    fn fade_out(&mut self, time_s: f32) {
        self.gate = false;
        self.env.fast_release(time_s);
        self.modulation.fast_release(time_s);
    }

    /// Takes the key off a one-shot: the envelopes run on as they are.
    pub(crate) fn lift_gate(&mut self) {
        self.gate = false;
    }

    /// Recomputes oscillator frequencies from the current pitch and what
    /// modulates it.
    pub(crate) fn update_freqs(&mut self, bp: &BlockParams) {
        let tuning = self.modulation.tuning(bp, self.pitch.value());
        self.sources.set_freqs(bp, tuning);
    }

    fn set_pulse_widths(&mut self, bp: &BlockParams, i: usize) {
        for k in 0..OSCS {
            let pw = self.modulation.pulse_width(bp, k, i);
            self.sources.set_pulse_width(k, pw);
        }
    }

    /// The control tick at frame `i`: glide, modulation, pitch, pulse width
    /// and filter coefficients. Ramps span `span` frames, up to the next tick
    /// on the 16-frame grid, and the LFOs and fade clock advance by the same
    /// span (a voice started mid-grid gets a short first tick).
    fn tick(&mut self, bp: &BlockParams, i: usize, span: usize) {
        if !self.pitch.is_settled() {
            self.pitch.next_value();
        }
        self.modulation.tick(bp, i, span);
        let played = Played {
            pitch: self.pitch.value(),
            velocity: self.vel_norm,
            amp_env: self.env.level(),
        };
        let fresh = self.fresh;
        self.modulation.route(bp, played, Tick { span, fresh });
        self.fresh = false;
        self.update_freqs(bp);
        self.set_pulse_widths(bp, i);
        let cutoff_oct = self.modulation.cutoff_oct(bp, i, played);
        self.filter
            .set(cutoff_oct.exp2(), self.modulation.resonance(bp, i));
    }

    /// The sources that make sound, and those that a mod slot can turn up.
    fn active_sources(&self, bp: &BlockParams) -> [bool; SOURCES] {
        std::array::from_fn(|k| !bp.levels[k].is_silent() || self.modulation.moves_level(bp, k))
    }

    /// Adds frames `range` of this voice into `out`.
    pub(crate) fn render(&mut self, bp: &BlockParams, out: &mut StereoBuf, range: Range<usize>) {
        if self.env.is_idle() {
            return;
        }
        self.filter.set_mode(bp.filter_mode);
        self.filter.set_drive(bp.drive);
        self.modulation.set_waves(bp);
        self.sources.set_waves(bp);
        self.set_pulse_widths(bp, range.start);
        if bp.stacked || self.aside {
            self.render_aside(bp, out, range);
        } else if self.modulation.is_routed(bp) {
            self.render_frames::<true>(bp, out, range);
        } else {
            self.render_frames::<false>(bp, out, range);
        }
    }

    /// The frames of [`Voice::render`]. `ROUTED` also applies what the mod
    /// slots ramp: the levels, the volume and the pan. Without it the
    /// arithmetic has no term or factor for them.
    fn render_frames<const ROUTED: bool>(
        &mut self,
        bp: &BlockParams,
        out: &mut StereoBuf,
        range: Range<usize>,
    ) {
        let active = self.active_sources(bp);
        for i in range {
            let phase = i % CONTROL_FRAMES;
            if phase == 0 || self.fresh {
                // A voice that started mid-grid gets its first tick right
                // away, so no frame uses coefficients from an earlier note.
                self.tick(bp, i, CONTROL_FRAMES - phase);
            } else {
                self.modulation.step_trem();
                if ROUTED {
                    self.modulation.step_ramps();
                }
            }
            let modulation = &self.modulation;
            let s = self.sources.next_sample(bp, &active, |k| {
                if ROUTED {
                    modulation.level(bp, k, i)
                } else {
                    bp.levels[k].at(i)
                }
            });
            self.modulation.next_envs();
            let s = self.filter.process(s);
            let v = s * self.env.next_value() * self.vel_gain.next_value() * self.modulation.trem();
            if ROUTED {
                let [left, right] = self.modulation.gains();
                out.l[i] += v * bp.out_l.at(i) * left;
                out.r[i] += v * bp.out_r.at(i) * right;
            } else {
                out.l[i] += v * bp.out_l.at(i);
                out.r[i] += v * bp.out_r.at(i);
            }
            if self.env.is_idle() {
                self.gate = false;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::patch::SynthPatch;
    use super::super::runtime::PatchRuntime;
    use super::*;

    #[test]
    fn a_note_from_idle_starts_with_clean_pitch_noise() {
        let patch = SynthPatch {
            noise_fm_depth: 0.2,
            ..SynthPatch::sine()
        };
        let mut runtime = PatchRuntime::new(48_000.0, patch);
        runtime.start_ramps();
        let mut voice = runtime.voice(0);
        let mut out = StereoBuf::default();
        voice.start(60, 1.0, 1.0, 0, false, &runtime.bp);
        voice.render(&runtime.bp, &mut out, 0..BLOCK);
        assert!(!voice.sources.fm_is_clean());
        voice.kill();
        while !voice.is_idle() {
            voice.render(&runtime.bp, &mut out, 0..BLOCK);
        }
        voice.start(60, 1.0, 1.0, 1, false, &runtime.bp);
        assert!(voice.sources.fm_is_clean());
    }

    #[test]
    fn a_note_from_idle_starts_with_a_clean_pink_filter() {
        let patch = SynthPatch {
            noise_level: 0.5,
            noise_kind: project::patch::NoiseKind::Pink,
            ..SynthPatch::sine()
        };
        let mut runtime = PatchRuntime::new(48_000.0, patch);
        runtime.start_ramps();
        let mut voice = runtime.voice(0);
        let mut out = StereoBuf::default();
        voice.start(60, 1.0, 1.0, 0, false, &runtime.bp);
        voice.render(&runtime.bp, &mut out, 0..BLOCK);
        assert!(!voice.sources.pink_is_clean());
        voice.kill();
        while !voice.is_idle() {
            voice.render(&runtime.bp, &mut out, 0..BLOCK);
        }
        voice.start(60, 1.0, 1.0, 1, false, &runtime.bp);
        assert!(voice.sources.pink_is_clean());
    }

    #[test]
    fn ramp_ends_exactly_on_the_next_block_start() {
        let r = Ramp::new(0.25, 1.0);
        assert_eq!(r.at(0), 0.25);
        assert!((r.at(BLOCK / 2) - 0.625).abs() < 1e-6);
        assert!((r.at(BLOCK) - 1.0).abs() < 1e-6);
        assert!(Ramp::new(0.0, 0.0).is_silent() && !Ramp::new(0.0, 0.1).is_silent());
    }
}
