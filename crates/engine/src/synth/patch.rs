//! The synth's runtime patch. M4 adds the serde `PatchSpec` in `project` and
//! `compile_patch`, which produces this (PLAN.md 3.7).

use dsp::adsr::AdsrParams;
use dsp::osc::{PW_MAX, PW_MIN, Waveform};
use project::ids::synth as p;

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

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OscSettings {
    pub wave: Waveform,
    /// Linear 0..1.
    pub level: f32,
    pub semis: f32,
    pub cents: f32,
    pub pulse_width: f32,
}

impl Default for OscSettings {
    fn default() -> Self {
        Self {
            wave: Waveform::Saw,
            level: 0.0,
            semis: 0.0,
            cents: 0.0,
            pulse_width: 0.5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SynthPatch {
    /// 1..=16. 1 is mono: last-note priority with a note stack.
    pub voices: u8,
    /// Mono only: overlapping notes glide without retriggering the envelope.
    pub legato: bool,
    /// Mono only: pitch glide time constant (0 = jump).
    pub glide_s: f32,
    pub oscs: [OscSettings; OSCS],
    pub noise_level: f32,
    pub amp_env: AdsrParams,
    /// 0..1: `amp = lerp(1, velocity, vel_sens)`.
    pub vel_sens: f32,
    /// -1..1, balance law (centre is unity on both sides).
    pub pan: f32,
    pub trim_db: f32,
}

impl Default for SynthPatch {
    /// A detuned two-saw lead with a square sub an octave down.
    fn default() -> Self {
        Self {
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
            noise_level: 0.0,
            amp_env: AdsrParams {
                attack_s: 0.005,
                decay_s: 0.3,
                sustain: 0.6,
                release_s: 0.25,
            },
            vel_sens: 0.6,
            pan: 0.0,
            trim_db: -3.0,
        }
    }
}

fn clamp_or(v: f32, lo: f32, hi: f32, default: f32) -> f32 {
    if v.is_nan() { default } else { v.clamp(lo, hi) }
}

impl SynthPatch {
    /// One sine oscillator at full level, no velocity sensitivity: a clean
    /// signal for tests and tuning.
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
        self.amp_env = self.amp_env.sanitized();
        self.vel_sens = clamp_or(self.vel_sens, 0.0, 1.0, d.vel_sens);
        self.pan = clamp_or(self.pan, -1.0, 1.0, 0.0);
        self.trim_db = clamp_or(self.trim_db, MIN_TRIM_DB, MAX_TRIM_DB, 0.0);
        self
    }

    /// Applies one `project::ids::synth` parameter. Returns false for an
    /// unknown index (ignored). The caller re-sanitizes.
    pub fn set(&mut self, param: u16, v: f32) -> bool {
        // Discrete values round to the nearest whole number; NaN changes nothing.
        let whole = |v: f32| (!v.is_nan()).then(|| v.round());
        match param {
            p::VOICES => {
                if let Some(n) = whole(v) {
                    self.voices = n.clamp(1.0, MAX_VOICES as f32) as u8;
                }
            }
            p::LEGATO => {
                if let Some(b) = whole(v) {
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
            _ => {
                let Some((i, field)) = p::split_osc(param) else {
                    return false;
                };
                let o = &mut self.oscs[usize::from(i)];
                match field {
                    p::OSC_WAVE => {
                        if let Some(w) = whole(v)
                            .filter(|w| *w >= 0.0)
                            .and_then(|w| Waveform::from_index(w as usize))
                        {
                            o.wave = w;
                        }
                    }
                    p::OSC_LEVEL => o.level = v,
                    p::OSC_SEMIS => o.semis = v,
                    p::OSC_CENTS => o.cents = v,
                    p::OSC_PULSE_WIDTH => o.pulse_width = v,
                    _ => return false,
                }
            }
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
                pulse_width: 0.25
            }
        );
        assert!(s.set(p::osc(0, p::OSC_WAVE), 7.0), "known param, bad value");
        assert!(s.set(p::osc(0, p::OSC_WAVE), -1.0));
        assert_eq!(s.oscs[0].wave, Waveform::Saw, "invalid waveform ignored");
        assert!(!s.set(0x0FFF, 1.0));
        assert!(!s.set(p::osc(0, 9), 1.0));
    }
}
