//! The synth's runtime patch. M4 adds the serde `PatchSpec` in `project` and
//! `compile_patch`, which produces this (PLAN.md 3.7).

mod depth;
mod string;

use std::ops::RangeInclusive;

use dsp::adsr::{AdsrParams, MAX_STAGE_S, MIN_ATTACK_S, MIN_DECAY_S};
use dsp::lfo::{LfoWave, MAX_LFO_HZ, MIN_LFO_HZ};
use dsp::osc::{PW_MAX, PW_MIN, Waveform};
use dsp::svf::{FilterMode, MAX_RESONANCE};
use project::ids::synth as p;
use project::patch::{
    DEFAULT_NOISE_FM_RATE_HZ, DEFAULT_UNISON_SPREAD, LfoSync, ModSlots, NoiseKind, SoundModel,
};
use project::patch_param::log_or_off;

use super::noise_fm::{MAX_FM_DEPTH, MAX_FM_HZ, MIN_FM_HZ};
use depth::DEFAULT_UNI_DETUNE_CENTS;
pub use depth::MAX_UNISON;
pub use string::StringPatch;

/// Voices per instrument (PLAN.md 2.2). Allocated once.
pub const MAX_VOICES: usize = 16;
/// Oscillators per voice.
pub const OSCS: usize = p::OSCS as usize;
/// Longest glide time constant.
pub const MAX_GLIDE_S: f32 = 10.0;
/// Detune ranges.
pub const MAX_SEMIS: f32 = 48.0;
pub const MAX_CENTS: f32 = 100.0;
pub const MIN_TRIM_DB: f32 = -60.0;
pub const MAX_TRIM_DB: f32 = 12.0;
/// Base cutoff range (the filter clamps further to 0.49 of the sample rate).
pub const MIN_CUTOFF_HZ: f32 = 20.0;
pub const MAX_CUTOFF_HZ: f32 = 20_000.0;
pub const MAX_LFO_FADE_S: f32 = 10.0;
/// Routing amounts, in the destination's own unit (see [`FixedRouting`]).
pub const MAX_CUTOFF_OCT: f32 = 5.0;
pub const MAX_PITCH_SEMIS: f32 = 12.0;
pub const MAX_PW_MOD: f32 = 0.4;
/// Pitch envelope amount (either sign) and its decay range.
pub const MAX_PITCH_ENV_SEMIS: f32 = 48.0;
pub const MIN_PITCH_ENV_DECAY_S: f32 = 0.001;
pub const MAX_PITCH_ENV_DECAY_S: f32 = 4.0;
/// Fixed oscillator frequency range (0 is off).
pub const MIN_FIXED_HZ: f32 = 10.0;
pub const MAX_FIXED_HZ: f32 = 20_000.0;
/// Level decay range (0 is off).
const DECAY_RANGE_S: RangeInclusive<f32> = MIN_DECAY_S..=MAX_STAGE_S;
/// Noise hold range (0 is off).
const HOLD_RANGE_S: RangeInclusive<f32> = 0.001..=4.0;
/// Noise attack range (0 is the shortest attack).
const NOISE_ATTACK_RANGE_S: RangeInclusive<f32> = MIN_ATTACK_S..=1.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OscSettings {
    pub wave: Waveform,
    /// Linear 0..1.
    pub level: f32,
    pub semis: f32,
    pub cents: f32,
    pub pulse_width: f32,
    /// 0 = follow the note, else a fixed frequency in Hz.
    pub fixed_freq_hz: f32,
    /// One-shot level decay (0 = off).
    pub env_decay_s: f32,
    /// Detuned copies, 1..=8.
    pub unison_voices: u8,
    pub uni_detune_cents: f32,
}

impl Default for OscSettings {
    fn default() -> Self {
        Self {
            wave: Waveform::Saw,
            level: 0.0,
            semis: 0.0,
            cents: 0.0,
            pulse_width: 0.5,
            fixed_freq_hz: 0.0,
            env_decay_s: 0.0,
            unison_voices: 1,
            uni_detune_cents: DEFAULT_UNI_DETUNE_CENTS,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterSettings {
    pub mode: FilterMode,
    /// Base cutoff, 20..=20000 Hz.
    pub cutoff_hz: f32,
    /// 0..=0.98.
    pub resonance: f32,
    /// 0..=1: the cutoff follows the key by `keytrack` octaves per octave.
    pub keytrack: f32,
    /// 0..=1 soft-clip drive on the filter input.
    pub drive: f32,
}

impl Default for FilterSettings {
    /// A musical low-pass.
    fn default() -> Self {
        Self {
            mode: FilterMode::LowPass,
            cutoff_hz: 2000.0,
            resonance: 0.2,
            keytrack: 0.5,
            drive: 0.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LfoSettings {
    pub wave: LfoWave,
    pub rate_hz: f32,
    /// Restart the phase on every note-on (otherwise it free-runs).
    pub retrigger: bool,
    /// The modulation fades in over this long after a note starts.
    pub fade_s: f32,
    /// Takes the rate from the tempo instead of `rate_hz`.
    pub sync: LfoSync,
}

impl Default for LfoSettings {
    fn default() -> Self {
        Self {
            wave: LfoWave::Sine,
            rate_hz: 5.0,
            retrigger: false,
            fade_s: 0.0,
            sync: LfoSync::Off,
        }
    }
}

/// The fixed modulation routings (PLAN.md 3.6). Amounts are in the
/// destination's native unit, at full modulator (envelope level 1, LFO at
/// +-1, velocity 1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FixedRouting {
    /// Filter envelope to cutoff, octaves (-5..=5).
    pub filter_env_oct: f32,
    /// LFO to pitch, semitones (-12..=12).
    pub lfo_to_pitch_semis: f32,
    /// LFO to cutoff, octaves (-5..=5).
    pub lfo_to_cutoff_oct: f32,
    /// LFO to amplitude (tremolo) depth, 0..=1.
    pub lfo_to_amp: f32,
    /// LFO to pulse width, added to the width (-0.4..=0.4).
    pub lfo_to_pw: f32,
    /// Velocity to cutoff, octaves (-5..=5).
    pub vel_to_cutoff_oct: f32,
}

impl Default for FixedRouting {
    fn default() -> Self {
        Self {
            filter_env_oct: 2.0,
            lfo_to_pitch_semis: 0.0,
            lfo_to_cutoff_oct: 0.0,
            lfo_to_amp: 0.0,
            lfo_to_pw: 0.0,
            vel_to_cutoff_oct: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SynthPatch {
    /// A ride ignores everything below but `vel_sens`, `pan` and `trim_db`.
    pub model: SoundModel,
    /// 1..=16. 1 is mono: last-note priority with a note stack.
    pub voices: u8,
    /// Mono only: overlapping notes glide without retriggering the envelope.
    pub legato: bool,
    /// Mono only: pitch glide time constant (0 = jump).
    pub glide_s: f32,
    pub oscs: [OscSettings; OSCS],
    /// Oscillators the sound has; the rest stay silent, and no mod slot can
    /// raise their level.
    pub osc_count: u8,
    pub noise_level: f32,
    /// One-shot noise level decay (0 = off).
    pub noise_env_decay_s: f32,
    /// Time the noise stays at full level before that decay (0 = none).
    pub noise_env_hold_s: f32,
    /// Attack time of the noise level envelope (0 = the shortest).
    pub noise_env_attack_s: f32,
    /// Noise modulating the oscillator pitches: relative RMS deviation (0 =
    /// off) and the low-pass corner of that noise.
    pub noise_fm_depth: f32,
    pub noise_fm_rate_hz: f32,
    /// Semitones added at note-on, decaying to 0 (0 = off).
    pub pitch_env_semis: f32,
    pub pitch_env_decay_s: f32,
    pub filter: FilterSettings,
    pub amp_env: AdsrParams,
    pub filter_env: AdsrParams,
    pub lfo: LfoSettings,
    pub routing: FixedRouting,
    /// 0..1: `amp = lerp(1, velocity, vel_sens)`.
    pub vel_sens: f32,
    /// -1..1, balance law (centre is unity on both sides).
    pub pan: f32,
    pub trim_db: f32,
    pub noise_kind: NoiseKind,
    /// Stereo spread of the unison copies, 0..=1.
    pub unison_spread: f32,
    /// Acts only through `mods`, as `mod_env` does.
    pub lfo2: LfoSettings,
    pub mod_env: AdsrParams,
    /// Every slot by position, in use or not.
    pub mods: ModSlots,
    /// Only a string plays it.
    pub string: StringPatch,
}

impl Default for SynthPatch {
    /// A detuned two-saw lead with a square sub an octave down.
    fn default() -> Self {
        Self {
            model: SoundModel::Synth,
            voices: MAX_VOICES as u8,
            legato: false,
            glide_s: 0.0,
            oscs: [
                OscSettings {
                    wave: Waveform::Saw,
                    level: 0.5,
                    cents: -7.0,
                    ..OscSettings::default()
                },
                OscSettings {
                    wave: Waveform::Saw,
                    level: 0.5,
                    cents: 7.0,
                    ..OscSettings::default()
                },
                OscSettings {
                    wave: Waveform::Square,
                    level: 0.3,
                    semis: -12.0,
                    ..OscSettings::default()
                },
            ],
            osc_count: OSCS as u8,
            noise_level: 0.0,
            noise_env_decay_s: 0.0,
            noise_env_hold_s: 0.0,
            noise_env_attack_s: 0.0,
            noise_fm_depth: 0.0,
            noise_fm_rate_hz: DEFAULT_NOISE_FM_RATE_HZ,
            pitch_env_semis: 0.0,
            pitch_env_decay_s: 0.05,
            amp_env: AdsrParams {
                attack_s: 0.005,
                decay_s: 0.3,
                sustain: 0.6,
                release_s: 0.25,
            },
            filter: FilterSettings::default(),
            filter_env: AdsrParams {
                attack_s: 0.005,
                decay_s: 0.4,
                sustain: 0.3,
                release_s: 0.3,
            },
            lfo: LfoSettings::default(),
            routing: FixedRouting::default(),
            vel_sens: 0.6,
            pan: 0.0,
            trim_db: -3.0,
            noise_kind: NoiseKind::White,
            unison_spread: DEFAULT_UNISON_SPREAD,
            lfo2: LfoSettings::default(),
            // As `AdsrSpec::default()`, the amp envelope's.
            mod_env: AdsrParams {
                attack_s: 0.005,
                decay_s: 0.3,
                sustain: 0.6,
                release_s: 0.25,
            },
            mods: ModSlots::default(),
            string: StringPatch::default(),
        }
    }
}

fn clamp_or(v: f32, lo: f32, hi: f32, default: f32) -> f32 {
    if v.is_nan() { default } else { v.clamp(lo, hi) }
}

/// A value as `SetParam` carries it, before any range applies.
#[derive(Clone, Copy)]
struct Raw(f32);

impl Raw {
    /// Discrete values round to the nearest whole number; NaN changes nothing.
    fn whole(self) -> Option<f32> {
        (!self.0.is_nan()).then(|| self.0.round())
    }

    /// The variant index a discrete value names.
    fn index(self) -> Option<usize> {
        self.whole().filter(|w| *w >= 0.0).map(|w| w as usize)
    }
}

impl SynthPatch {
    /// One sine oscillator at full level, no velocity sensitivity, filter
    /// effectively open and no modulation: a clean signal for tests and tuning.
    #[must_use]
    pub fn sine() -> Self {
        Self {
            oscs: [
                OscSettings {
                    wave: Waveform::Sine,
                    level: 1.0,
                    ..OscSettings::default()
                },
                OscSettings::default(),
                OscSettings::default(),
            ],
            amp_env: AdsrParams {
                attack_s: 0.01,
                decay_s: 0.05,
                sustain: 1.0,
                release_s: 0.05,
            },
            filter: FilterSettings {
                cutoff_hz: MAX_CUTOFF_HZ,
                resonance: 0.0,
                keytrack: 0.0,
                ..FilterSettings::default()
            },
            routing: FixedRouting {
                filter_env_oct: 0.0,
                vel_to_cutoff_oct: 0.0,
                ..FixedRouting::default()
            },
            vel_sens: 0.0,
            trim_db: 0.0,
            ..Self::default()
        }
    }

    /// Every value clamped to its range; NaN takes the default.
    #[must_use]
    pub fn sanitized(mut self) -> Self {
        let d = Self::default();
        self.voices = self.voices.clamp(1, MAX_VOICES as u8);
        self.glide_s = clamp_or(self.glide_s, 0.0, MAX_GLIDE_S, d.glide_s);
        for o in &mut self.oscs {
            o.level = clamp_or(o.level, 0.0, 1.0, 0.0);
            o.semis = clamp_or(o.semis, -MAX_SEMIS, MAX_SEMIS, 0.0);
            o.cents = clamp_or(o.cents, -MAX_CENTS, MAX_CENTS, 0.0);
            o.pulse_width = clamp_or(o.pulse_width, PW_MIN, PW_MAX, 0.5);
        }
        self.noise_level = clamp_or(self.noise_level, 0.0, 1.0, 0.0);
        self.sanitize_percussion();
        self.sanitize_depth();
        self.sanitize_string();
        self.amp_env = self.amp_env.sanitized();
        self.filter_env = self.filter_env.sanitized();
        let f = &mut self.filter;
        f.cutoff_hz = clamp_or(
            f.cutoff_hz,
            MIN_CUTOFF_HZ,
            MAX_CUTOFF_HZ,
            d.filter.cutoff_hz,
        );
        f.resonance = clamp_or(f.resonance, 0.0, MAX_RESONANCE, d.filter.resonance);
        f.keytrack = clamp_or(f.keytrack, 0.0, 1.0, d.filter.keytrack);
        f.drive = clamp_or(f.drive, 0.0, 1.0, d.filter.drive);
        let l = &mut self.lfo;
        l.rate_hz = clamp_or(l.rate_hz, MIN_LFO_HZ, MAX_LFO_HZ, d.lfo.rate_hz);
        l.fade_s = clamp_or(l.fade_s, 0.0, MAX_LFO_FADE_S, d.lfo.fade_s);
        let r = &mut self.routing;
        let dr = d.routing;
        r.filter_env_oct = clamp_or(
            r.filter_env_oct,
            -MAX_CUTOFF_OCT,
            MAX_CUTOFF_OCT,
            dr.filter_env_oct,
        );
        r.lfo_to_pitch_semis =
            clamp_or(r.lfo_to_pitch_semis, -MAX_PITCH_SEMIS, MAX_PITCH_SEMIS, 0.0);
        r.lfo_to_cutoff_oct = clamp_or(r.lfo_to_cutoff_oct, -MAX_CUTOFF_OCT, MAX_CUTOFF_OCT, 0.0);
        r.lfo_to_amp = clamp_or(r.lfo_to_amp, 0.0, 1.0, 0.0);
        r.lfo_to_pw = clamp_or(r.lfo_to_pw, -MAX_PW_MOD, MAX_PW_MOD, 0.0);
        r.vel_to_cutoff_oct = clamp_or(
            r.vel_to_cutoff_oct,
            -MAX_CUTOFF_OCT,
            MAX_CUTOFF_OCT,
            dr.vel_to_cutoff_oct,
        );
        self.vel_sens = clamp_or(self.vel_sens, 0.0, 1.0, d.vel_sens);
        self.pan = clamp_or(self.pan, -1.0, 1.0, 0.0);
        self.trim_db = clamp_or(self.trim_db, MIN_TRIM_DB, MAX_TRIM_DB, 0.0);
        self
    }

    fn sanitize_percussion(&mut self) {
        let d = Self::default();
        for o in &mut self.oscs {
            o.fixed_freq_hz = log_or_off(o.fixed_freq_hz, MIN_FIXED_HZ..=MAX_FIXED_HZ);
            o.env_decay_s = log_or_off(o.env_decay_s, DECAY_RANGE_S);
        }
        self.noise_env_decay_s = log_or_off(self.noise_env_decay_s, DECAY_RANGE_S);
        self.noise_env_hold_s = log_or_off(self.noise_env_hold_s, HOLD_RANGE_S);
        self.noise_env_attack_s = log_or_off(self.noise_env_attack_s, NOISE_ATTACK_RANGE_S);
        self.noise_fm_depth = clamp_or(self.noise_fm_depth, 0.0, MAX_FM_DEPTH, 0.0);
        self.noise_fm_rate_hz = clamp_or(
            self.noise_fm_rate_hz,
            MIN_FM_HZ,
            MAX_FM_HZ,
            d.noise_fm_rate_hz,
        );
        self.pitch_env_semis = clamp_or(
            self.pitch_env_semis,
            -MAX_PITCH_ENV_SEMIS,
            MAX_PITCH_ENV_SEMIS,
            0.0,
        );
        self.pitch_env_decay_s = clamp_or(
            self.pitch_env_decay_s,
            MIN_PITCH_ENV_DECAY_S,
            MAX_PITCH_ENV_DECAY_S,
            d.pitch_env_decay_s,
        );
    }

    /// Applies one percussion parameter other than the per-oscillator ones.
    fn set_percussion(&mut self, param: u16, raw: Raw) -> bool {
        let v = raw.0;
        match param {
            p::NOISE_ENV_DECAY_S => self.noise_env_decay_s = v,
            p::NOISE_ENV_HOLD_S => self.noise_env_hold_s = v,
            p::NOISE_ENV_ATTACK_S => self.noise_env_attack_s = v,
            p::NOISE_FM_DEPTH => self.noise_fm_depth = v,
            p::NOISE_FM_RATE_HZ => self.noise_fm_rate_hz = v,
            p::PITCH_ENV_SEMIS => self.pitch_env_semis = v,
            p::PITCH_ENV_DECAY_S => self.pitch_env_decay_s = v,
            _ => return false,
        }
        true
    }

    /// Applies one `project::ids::synth` parameter. Returns false for an
    /// unknown index (ignored). The caller re-sanitizes.
    pub fn set(&mut self, param: u16, v: f32) -> bool {
        let raw = Raw(v);
        match param {
            p::VOICES => {
                if let Some(n) = raw.whole() {
                    self.voices = n.clamp(1.0, MAX_VOICES as f32) as u8;
                }
            }
            p::LEGATO => {
                if let Some(b) = raw.whole() {
                    self.legato = b != 0.0;
                }
            }
            p::GLIDE_S => self.glide_s = v,
            p::VEL_SENS => self.vel_sens = v,
            p::PAN => self.pan = v,
            p::TRIM_DB => self.trim_db = v,
            p::NOISE_LEVEL => self.noise_level = v,
            p::AMP_ATTACK_S => self.amp_env.attack_s = v,
            p::AMP_DECAY_S => self.amp_env.decay_s = v,
            p::AMP_SUSTAIN => self.amp_env.sustain = v,
            p::AMP_RELEASE_S => self.amp_env.release_s = v,
            p::FILTER_MODE => {
                if let Some(m) = raw.index().and_then(FilterMode::from_index) {
                    self.filter.mode = m;
                }
            }
            p::FILTER_CUTOFF_HZ => self.filter.cutoff_hz = v,
            p::FILTER_RESONANCE => self.filter.resonance = v,
            p::FILTER_KEYTRACK => self.filter.keytrack = v,
            p::FILTER_DRIVE => self.filter.drive = v,
            p::FILTER_ATTACK_S => self.filter_env.attack_s = v,
            p::FILTER_DECAY_S => self.filter_env.decay_s = v,
            p::FILTER_SUSTAIN => self.filter_env.sustain = v,
            p::FILTER_RELEASE_S => self.filter_env.release_s = v,
            p::LFO_WAVE => {
                if let Some(w) = raw.index().and_then(LfoWave::from_index) {
                    self.lfo.wave = w;
                }
            }
            p::LFO_RATE_HZ => self.lfo.rate_hz = v,
            p::LFO_RETRIGGER => {
                if let Some(b) = raw.whole() {
                    self.lfo.retrigger = b != 0.0;
                }
            }
            p::LFO_FADE_S => self.lfo.fade_s = v,
            p::FILTER_ENV_OCT => self.routing.filter_env_oct = v,
            p::LFO_TO_PITCH_SEMIS => self.routing.lfo_to_pitch_semis = v,
            p::LFO_TO_CUTOFF_OCT => self.routing.lfo_to_cutoff_oct = v,
            p::LFO_TO_AMP => self.routing.lfo_to_amp = v,
            p::LFO_TO_PW => self.routing.lfo_to_pw = v,
            p::VEL_TO_CUTOFF_OCT => self.routing.vel_to_cutoff_oct = v,
            _ => return self.set_grouped(param, raw),
        }
        true
    }

    /// Applies a parameter of one of the groups that have their own setter.
    fn set_grouped(&mut self, param: u16, raw: Raw) -> bool {
        self.set_osc(param, raw)
            || self.set_percussion(param, raw)
            || self.set_depth(param, raw)
            || self.set_string(param, raw)
    }

    /// Applies one per-oscillator parameter. False for any other index.
    fn set_osc(&mut self, param: u16, raw: Raw) -> bool {
        let v = raw.0;
        let Some((i, field)) = p::split_osc(param) else {
            return false;
        };
        let o = &mut self.oscs[usize::from(i)];
        match field {
            p::OSC_WAVE => {
                if let Some(w) = raw.index().and_then(Waveform::from_index) {
                    o.wave = w;
                }
            }
            p::OSC_LEVEL => o.level = v,
            p::OSC_SEMIS => o.semis = v,
            p::OSC_CENTS => o.cents = v,
            p::OSC_PULSE_WIDTH => o.pulse_width = v,
            p::OSC_FIXED_HZ => o.fixed_freq_hz = v,
            p::OSC_ENV_DECAY_S => o.env_decay_s = v,
            p::OSC_UNISON => {
                if let Some(n) = raw.whole() {
                    o.unison_voices = n.clamp(1.0, f32::from(MAX_UNISON)) as u8;
                }
            }
            p::OSC_UNI_DETUNE => o.uni_detune_cents = v,
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_already_sane() {
        assert_eq!(SynthPatch::default().sanitized(), SynthPatch::default());
        assert_eq!(SynthPatch::sine().sanitized(), SynthPatch::sine());
    }

    #[test]
    fn sanitize_clamps_everything() {
        let mut patch = SynthPatch {
            voices: 0,
            glide_s: f32::NAN,
            noise_level: 9.0,
            vel_sens: -1.0,
            pan: f32::INFINITY,
            trim_db: 100.0,
            ..SynthPatch::default()
        };
        patch.oscs[0].level = f32::NAN;
        patch.oscs[1].semis = -1000.0;
        patch.oscs[2].pulse_width = 0.0;
        let s = patch.sanitized();
        assert_eq!(s.voices, 1);
        assert_eq!(s.glide_s, 0.0);
        assert_eq!(s.noise_level, 1.0);
        assert_eq!(s.vel_sens, 0.0);
        assert_eq!(s.pan, 1.0);
        assert_eq!(s.trim_db, MAX_TRIM_DB);
        assert_eq!(s.oscs[0].level, 0.0);
        assert_eq!(s.oscs[1].semis, -MAX_SEMIS);
        assert_eq!(s.oscs[2].pulse_width, PW_MIN);
        let mut nan_pw = SynthPatch::default();
        nan_pw.oscs[0].pulse_width = f32::NAN;
        assert_eq!(
            nan_pw.sanitized().oscs[0].pulse_width,
            0.5,
            "NaN width is a square"
        );
        let many = SynthPatch {
            voices: 200,
            ..SynthPatch::default()
        }
        .sanitized();
        assert_eq!(many.voices, 16);
    }

    #[test]
    fn set_reaches_every_field() {
        let mut s = SynthPatch::default();
        assert!(s.set(p::VOICES, 1.4));
        assert_eq!(s.voices, 1);
        assert!(s.set(p::VOICES, 99.0));
        assert_eq!(s.voices, 16);
        assert!(s.set(p::VOICES, f32::NAN));
        assert_eq!(s.voices, 16, "NaN leaves discrete values alone");
        assert!(s.set(p::LEGATO, 1.0));
        assert!(s.legato);
        assert!(s.set(p::GLIDE_S, 0.1));
        assert!(s.set(p::VEL_SENS, 0.2));
        assert!(s.set(p::PAN, -0.5));
        assert!(s.set(p::TRIM_DB, -6.0));
        assert!(s.set(p::NOISE_LEVEL, 0.3));
        assert!(s.set(p::AMP_ATTACK_S, 0.1));
        assert!(s.set(p::AMP_DECAY_S, 0.2));
        assert!(s.set(p::AMP_SUSTAIN, 0.3));
        assert!(s.set(p::AMP_RELEASE_S, 0.4));
        assert!(s.set(p::osc(2, p::OSC_WAVE), 1.0));
        assert!(s.set(p::osc(2, p::OSC_LEVEL), 0.9));
        assert!(s.set(p::osc(2, p::OSC_SEMIS), 7.0));
        assert!(s.set(p::osc(2, p::OSC_CENTS), -3.0));
        assert!(s.set(p::osc(2, p::OSC_PULSE_WIDTH), 0.25));
        assert_eq!(
            (s.glide_s, s.vel_sens, s.pan, s.trim_db, s.noise_level),
            (0.1, 0.2, -0.5, -6.0, 0.3)
        );
        assert_eq!(
            s.amp_env,
            AdsrParams {
                attack_s: 0.1,
                decay_s: 0.2,
                sustain: 0.3,
                release_s: 0.4
            }
        );
        assert_eq!(
            s.oscs[2],
            OscSettings {
                wave: Waveform::Triangle,
                level: 0.9,
                semis: 7.0,
                cents: -3.0,
                pulse_width: 0.25,
                ..OscSettings::default()
            }
        );
        assert!(s.set(p::osc(0, p::OSC_WAVE), 7.0), "known param, bad value");
        assert!(s.set(p::osc(0, p::OSC_WAVE), -1.0));
        assert_eq!(s.oscs[0].wave, Waveform::Saw, "invalid waveform ignored");
        assert!(!s.set(0x0FFF, 1.0));
        assert!(!s.set(p::osc(0, 9), 1.0));
    }

    #[test]
    fn filter_and_modulation_defaults() {
        let d = SynthPatch::default();
        assert_eq!(d.filter.mode, FilterMode::LowPass);
        assert_eq!((d.filter.cutoff_hz, d.filter.resonance), (2000.0, 0.2));
        assert_eq!(d.lfo.wave, LfoWave::Sine);
        assert_eq!(d.routing.lfo_to_cutoff_oct, 0.0);
        let c = SynthPatch::sine();
        assert_eq!(c.filter.cutoff_hz, MAX_CUTOFF_HZ);
        assert_eq!(
            (
                c.filter.resonance,
                c.filter.keytrack,
                c.routing.filter_env_oct
            ),
            (0.0, 0.0, 0.0)
        );
        assert_eq!(c.routing.vel_to_cutoff_oct, 0.0);
    }

    #[test]
    fn sanitize_clamps_the_filter_and_modulation() {
        let mut patch = SynthPatch::default();
        patch.filter.cutoff_hz = 1.0;
        patch.filter.resonance = 5.0;
        patch.filter.keytrack = -1.0;
        patch.filter.drive = f32::INFINITY;
        patch.filter_env.sustain = 4.0;
        patch.lfo.rate_hz = 1000.0;
        patch.lfo.fade_s = -3.0;
        patch.routing.filter_env_oct = 99.0;
        patch.routing.lfo_to_pitch_semis = -99.0;
        patch.routing.lfo_to_cutoff_oct = f32::NAN;
        patch.routing.lfo_to_amp = 2.0;
        patch.routing.lfo_to_pw = -2.0;
        patch.routing.vel_to_cutoff_oct = f32::NAN;
        let s = patch.sanitized();
        assert_eq!(s.filter.cutoff_hz, MIN_CUTOFF_HZ);
        assert_eq!(s.filter.resonance, MAX_RESONANCE);
        assert_eq!((s.filter.keytrack, s.filter.drive), (0.0, 1.0));
        assert_eq!(s.filter_env.sustain, 1.0);
        assert_eq!((s.lfo.rate_hz, s.lfo.fade_s), (MAX_LFO_HZ, 0.0));
        assert_eq!(s.routing.filter_env_oct, MAX_CUTOFF_OCT);
        assert_eq!(s.routing.lfo_to_pitch_semis, -MAX_PITCH_SEMIS);
        assert_eq!(s.routing.lfo_to_cutoff_oct, 0.0, "NaN takes the default");
        assert_eq!(s.routing.lfo_to_amp, 1.0);
        assert_eq!(s.routing.lfo_to_pw, -MAX_PW_MOD);
        assert_eq!(s.routing.vel_to_cutoff_oct, 1.0);
        let mut nan = SynthPatch::default();
        nan.filter.cutoff_hz = f32::NAN;
        nan.filter.resonance = f32::NAN;
        nan.lfo.rate_hz = f32::NAN;
        let n = nan.sanitized();
        assert_eq!((n.filter.cutoff_hz, n.filter.resonance), (2000.0, 0.2));
        assert_eq!(n.lfo.rate_hz, 5.0);
    }

    #[test]
    fn set_reaches_every_filter_and_modulation_field() {
        let mut s = SynthPatch::default();
        assert!(s.set(p::FILTER_MODE, 2.4));
        assert_eq!(s.filter.mode, FilterMode::BandPass);
        let bad = [9.0, f32::NAN, -1.0];
        assert!(bad.iter().all(|&v| s.set(p::FILTER_MODE, v)));
        assert_eq!(s.filter.mode, FilterMode::BandPass, "invalid ignored");
        assert!(s.set(p::FILTER_CUTOFF_HZ, 500.0));
        assert!(s.set(p::FILTER_RESONANCE, 0.7));
        assert!(s.set(p::FILTER_KEYTRACK, 0.9));
        assert!(s.set(p::FILTER_DRIVE, 0.4));
        assert_eq!(
            s.filter,
            FilterSettings {
                mode: FilterMode::BandPass,
                cutoff_hz: 500.0,
                resonance: 0.7,
                keytrack: 0.9,
                drive: 0.4
            }
        );
        assert!(s.set(p::FILTER_ATTACK_S, 0.1));
        assert!(s.set(p::FILTER_DECAY_S, 0.2));
        assert!(s.set(p::FILTER_SUSTAIN, 0.3));
        assert!(s.set(p::FILTER_RELEASE_S, 0.4));
        assert_eq!(
            s.filter_env,
            AdsrParams {
                attack_s: 0.1,
                decay_s: 0.2,
                sustain: 0.3,
                release_s: 0.4
            }
        );
        assert!(s.set(p::LFO_WAVE, 4.0));
        assert!(s.set(p::LFO_RATE_HZ, 7.0));
        assert!(s.set(p::LFO_RETRIGGER, 1.0));
        assert!(s.set(p::LFO_FADE_S, 2.0));
        assert!(s.set(p::LFO_WAVE, 5.0));
        assert_eq!(
            s.lfo,
            LfoSettings {
                wave: LfoWave::SampleAndHold,
                rate_hz: 7.0,
                retrigger: true,
                fade_s: 2.0,
                ..LfoSettings::default()
            }
        );
        assert!(s.set(p::LFO_RETRIGGER, f32::NAN));
        assert!(s.lfo.retrigger, "NaN leaves discrete values alone");
        assert!(s.set(p::FILTER_ENV_OCT, 1.0));
        assert!(s.set(p::LFO_TO_PITCH_SEMIS, 2.0));
        assert!(s.set(p::LFO_TO_CUTOFF_OCT, 3.0));
        assert!(s.set(p::LFO_TO_AMP, 0.5));
        assert!(s.set(p::LFO_TO_PW, 0.25));
        assert!(s.set(p::VEL_TO_CUTOFF_OCT, -1.0));
        assert_eq!(
            s.routing,
            FixedRouting {
                filter_env_oct: 1.0,
                lfo_to_pitch_semis: 2.0,
                lfo_to_cutoff_oct: 3.0,
                lfo_to_amp: 0.5,
                lfo_to_pw: 0.25,
                vel_to_cutoff_oct: -1.0
            }
        );
    }
}
