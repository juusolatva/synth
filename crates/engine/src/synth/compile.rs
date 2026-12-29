//! `PatchSpec` (the serde model in `project`) to `SynthPatch` (PLAN.md 3.7).

use dsp::adsr::AdsrParams;
use dsp::lfo::LfoWave;
use dsp::osc::Waveform;
use dsp::string::StringSettings;
use dsp::svf::FilterMode;
use project::patch as spec;

use super::patch::{
    FilterSettings, FixedRouting, LfoSettings, OSCS, OscSettings, StringPatch, SynthPatch,
};

fn wave(w: spec::Wave) -> Waveform {
    match w {
        spec::Wave::Sine => Waveform::Sine,
        spec::Wave::Triangle => Waveform::Triangle,
        spec::Wave::Saw => Waveform::Saw,
        spec::Wave::Square => Waveform::Square,
    }
}

fn filter_mode(m: spec::FilterMode) -> FilterMode {
    match m {
        spec::FilterMode::LowPass => FilterMode::LowPass,
        spec::FilterMode::HighPass => FilterMode::HighPass,
        spec::FilterMode::BandPass => FilterMode::BandPass,
        spec::FilterMode::Notch => FilterMode::Notch,
    }
}

fn lfo_wave(w: spec::LfoWave) -> LfoWave {
    match w {
        spec::LfoWave::Sine => LfoWave::Sine,
        spec::LfoWave::Triangle => LfoWave::Triangle,
        spec::LfoWave::Saw => LfoWave::Saw,
        spec::LfoWave::Square => LfoWave::Square,
        spec::LfoWave::SampleAndHold => LfoWave::SampleAndHold,
    }
}

fn osc(o: &spec::OscSpec) -> OscSettings {
    OscSettings {
        wave: wave(o.wave),
        level: o.level,
        semis: o.semis,
        cents: o.cents,
        pulse_width: o.pulse_width,
        fixed_freq_hz: o.fixed_freq_hz,
        env_decay_s: o.level_env.decay_s,
        unison_voices: o.unison.voices,
        uni_detune_cents: o.unison.detune_cents,
    }
}

fn lfo(l: &spec::LfoSpec) -> LfoSettings {
    LfoSettings {
        wave: lfo_wave(l.wave),
        rate_hz: l.rate_hz,
        retrigger: l.retrigger,
        fade_s: l.fade_s,
        sync: l.sync,
    }
}

fn adsr(a: &spec::AdsrSpec) -> AdsrParams {
    AdsrParams {
        attack_s: a.attack_s,
        decay_s: a.decay_s,
        sustain: a.sustain,
        release_s: a.release_s,
    }
}

fn string(s: &spec::StringSpec) -> StringPatch {
    StringPatch {
        voice: StringSettings {
            decay_s: s.decay_s,
            brightness: s.brightness,
            pick_pos: s.pick_pos,
            pickup_pos: s.pickup_pos,
            hardness: s.hardness,
            mute: s.mute,
            beat_cents: s.beat_cents,
            unevenness: s.unevenness,
            feedback: s.feedback,
        },
        ring: s.ring,
    }
}

/// Turns a patch from the project model into the synth's runtime patch. Only
/// the first [`OSCS`] oscillators are used and missing ones are silent (level
/// 0). Every value is clamped and NaN takes its default, so the result is
/// always safe to hand to the engine. The result does not depend on the sample
/// rate: the instrument derives its coefficients from the device rate.
///
/// `SynthPatch` plays the role of the `CompiledPatch` in PLAN.md 2.5.
#[must_use]
pub fn compile_patch(spec: &spec::PatchSpec) -> SynthPatch {
    let mut oscs = [OscSettings::default(); OSCS];
    for (slot, o) in oscs.iter_mut().zip(&spec.oscs) {
        *slot = osc(o);
    }
    let f = &spec.filter;
    let r = &spec.routing;
    SynthPatch {
        model: spec.model,
        voices: spec.voices,
        legato: spec.legato,
        glide_s: spec.glide_ms / 1000.0,
        oscs,
        osc_count: spec.oscs.len().min(OSCS) as u8,
        noise_level: spec.noise.level,
        noise_env_decay_s: spec.noise.level_env.decay_s,
        noise_env_hold_s: spec.noise.level_env.hold_s,
        noise_env_attack_s: spec.noise.level_env.attack_s,
        noise_fm_depth: spec.noise.fm_depth,
        noise_fm_rate_hz: spec.noise.fm_rate_hz,
        pitch_env_semis: spec.pitch_env.amount_semis,
        pitch_env_decay_s: spec.pitch_env.decay_s,
        filter: FilterSettings {
            mode: filter_mode(f.mode),
            cutoff_hz: f.cutoff_hz,
            resonance: f.resonance,
            keytrack: f.keytrack,
            drive: f.drive,
        },
        amp_env: adsr(&spec.amp_env),
        filter_env: adsr(&spec.filter_env),
        lfo: lfo(&spec.lfo),
        routing: FixedRouting {
            filter_env_oct: r.filter_env_oct,
            lfo_to_pitch_semis: r.lfo_to_pitch_semis,
            lfo_to_cutoff_oct: r.lfo_to_cutoff_oct,
            lfo_to_amp: r.lfo_to_amp,
            lfo_to_pw: r.lfo_to_pw,
            vel_to_cutoff_oct: r.vel_to_cutoff_oct,
        },
        vel_sens: spec.vel_sens,
        pan: spec.pan,
        trim_db: spec.trim_db,
        noise_kind: spec.noise.kind,
        unison_spread: spec.unison_spread,
        lfo2: lfo(&spec.lfo2),
        mod_env: adsr(&spec.mod_env),
        mods: spec.mods,
        string: string(&spec.string),
    }
    .sanitized()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Command, Engine, EngineConfig, PatchSwap};
    use project::patch::{PatchSpec, presets};

    #[test]
    fn default_spec_is_the_default_patch() {
        assert_eq!(compile_patch(&PatchSpec::default()), SynthPatch::default());
    }

    #[test]
    fn every_enum_value_maps() {
        use spec::{FilterMode as F, LfoWave as L, Wave as W};
        let waves = [
            (W::Sine, Waveform::Sine),
            (W::Triangle, Waveform::Triangle),
            (W::Saw, Waveform::Saw),
            (W::Square, Waveform::Square),
        ];
        for (w, expect) in waves {
            let mut p = PatchSpec::default();
            p.oscs[0].wave = w;
            assert_eq!(compile_patch(&p).oscs[0].wave, expect);
        }
        let modes = [
            (F::LowPass, FilterMode::LowPass),
            (F::HighPass, FilterMode::HighPass),
            (F::BandPass, FilterMode::BandPass),
            (F::Notch, FilterMode::Notch),
        ];
        for (m, expect) in modes {
            let mut p = PatchSpec::default();
            p.filter.mode = m;
            assert_eq!(compile_patch(&p).filter.mode, expect);
        }
        let lfos = [
            (L::Sine, LfoWave::Sine),
            (L::Triangle, LfoWave::Triangle),
            (L::Saw, LfoWave::Saw),
            (L::Square, LfoWave::Square),
            (L::SampleAndHold, LfoWave::SampleAndHold),
        ];
        for (w, expect) in lfos {
            let mut p = PatchSpec::default();
            p.lfo.wave = w;
            assert_eq!(compile_patch(&p).lfo.wave, expect);
        }
    }

    #[test]
    fn oscillators_are_padded_with_silence_and_truncated() {
        for n in [0usize, 1, 5] {
            let p = PatchSpec {
                oscs: (0..n)
                    .map(|k| spec::OscSpec {
                        level: 0.1 * (k + 1) as f32,
                        semis: k as f32,
                        ..spec::OscSpec::default()
                    })
                    .collect(),
                ..PatchSpec::default()
            };
            let c = compile_patch(&p);
            for (k, o) in c.oscs.iter().enumerate() {
                if k < n {
                    assert_eq!(o.semis, k as f32, "{n} oscs, slot {k}");
                    assert!((o.level - 0.1 * (k + 1) as f32).abs() < 1e-6);
                } else {
                    assert_eq!(*o, OscSettings::default(), "{n} oscs, slot {k}");
                    assert_eq!(o.level, 0.0);
                }
            }
        }
    }

    #[test]
    fn values_are_clamped_and_nan_takes_the_default() {
        let mut p = PatchSpec {
            voices: 0,
            trim_db: 100.0,
            glide_ms: 1.0e9,
            ..PatchSpec::default()
        };
        p.filter.cutoff_hz = 1.0e9;
        p.filter.resonance = f32::NAN;
        p.oscs[0].level = 7.0;
        p.oscs[1].cents = f32::NEG_INFINITY;
        p.amp_env.attack_s = -1.0;
        p.routing.filter_env_oct = f32::NAN;
        let c = compile_patch(&p);
        assert_eq!(c, c.sanitized());
        assert_eq!(c.voices, 1);
        assert_eq!(c.filter.cutoff_hz, super::super::patch::MAX_CUTOFF_HZ);
        assert_eq!(c.filter.resonance, SynthPatch::default().filter.resonance);
        assert_eq!(c.oscs[0].level, 1.0);
        assert_eq!(c.oscs[1].cents, -super::super::patch::MAX_CENTS);
        assert_eq!(c.trim_db, super::super::patch::MAX_TRIM_DB);
        assert_eq!(
            c.routing.filter_env_oct,
            SynthPatch::default().routing.filter_env_oct
        );
        assert_eq!(c.glide_s, super::super::patch::MAX_GLIDE_S);
    }

    /// A project oscillator with every field set, offset by `k`.
    fn spec_osc(wave: spec::Wave, k: f32) -> spec::OscSpec {
        spec::OscSpec {
            wave,
            level: 0.1 + k,
            semis: 7.0 + k,
            cents: -3.3 - k,
            pulse_width: 0.15 + k / 10.0,
            fixed_freq_hz: 100.0 + k,
            level_env: spec::LevelEnvSpec { decay_s: 0.4 + k },
            unison: spec::UnisonSpec {
                voices: 3,
                detune_cents: 20.0 + k,
            },
        }
    }

    /// What `from`, whose wave is `wave`, compiles to.
    fn compiled(wave: Waveform, from: spec::OscSpec) -> OscSettings {
        OscSettings {
            wave,
            level: from.level,
            semis: from.semis,
            cents: from.cents,
            pulse_width: from.pulse_width,
            fixed_freq_hz: from.fixed_freq_hz,
            env_decay_s: from.level_env.decay_s,
            unison_voices: from.unison.voices,
            uni_detune_cents: from.unison.detune_cents,
        }
    }

    /// A project noise source with every field set.
    fn spec_noise() -> spec::NoiseSpec {
        spec::NoiseSpec {
            kind: spec::NoiseKind::Pink,
            level: 0.13,
            level_env: spec::NoiseEnvSpec {
                decay_s: 0.6,
                hold_s: 0.04,
                attack_s: 0.05,
            },
            fm_depth: 0.21,
            fm_rate_hz: 640.0,
        }
    }

    fn params(attack_s: f32, decay_s: f32, sustain: f32, release_s: f32) -> AdsrParams {
        AdsrParams {
            attack_s,
            decay_s,
            sustain,
            release_s,
        }
    }

    /// A project patch with every field set.
    fn full_spec() -> PatchSpec {
        PatchSpec {
            model: spec::SoundModel::Ride,
            voices: 5,
            legato: true,
            glide_ms: 123.0,
            oscs: vec![
                spec_osc(spec::Wave::Sine, 0.0),
                spec_osc(spec::Wave::Triangle, 0.1),
                spec_osc(spec::Wave::Square, 0.2),
            ],
            noise: spec_noise(),
            filter: spec::FilterSpec {
                mode: spec::FilterMode::Notch,
                cutoff_hz: 1234.5,
                resonance: 0.71,
                keytrack: 0.91,
                drive: 0.33,
            },
            amp_env: spec::AdsrSpec {
                attack_s: 0.11,
                decay_s: 0.72,
                sustain: 0.23,
                release_s: 1.3,
            },
            filter_env: spec::AdsrSpec {
                attack_s: 0.31,
                decay_s: 0.92,
                sustain: 0.14,
                release_s: 2.1,
            },
            lfo: spec::LfoSpec {
                wave: spec::LfoWave::Saw,
                rate_hz: 7.7,
                retrigger: true,
                fade_s: 0.6,
                sync: spec::LfoSync::N1_8T,
            },
            routing: spec::FixedRouting {
                filter_env_oct: -1.1,
                lfo_to_pitch_semis: 0.3,
                lfo_to_cutoff_oct: 0.7,
                lfo_to_amp: 0.2,
                lfo_to_pw: 0.1,
                vel_to_cutoff_oct: -0.4,
            },
            pan: -0.3,
            vel_sens: 0.15,
            trim_db: -7.7,
            pitch_env: spec::PitchEnvSpec {
                amount_semis: -9.0,
                decay_s: 0.3,
            },
            ..full_depth()
        }
    }

    /// The patch-wide fields of unison and the mod slots, all off default.
    fn full_depth() -> PatchSpec {
        PatchSpec {
            unison_spread: 0.8,
            lfo2: spec::LfoSpec {
                wave: spec::LfoWave::Square,
                rate_hz: 0.4,
                retrigger: true,
                fade_s: 1.5,
                sync: spec::LfoSync::N2_1,
            },
            mod_env: spec::AdsrSpec {
                attack_s: 0.41,
                decay_s: 0.52,
                sustain: 0.63,
                release_s: 0.74,
            },
            mods: full_mods(),
            ..PatchSpec::default()
        }
    }

    /// The first and the last slot set, the last only in part.
    fn full_mods() -> spec::ModSlots {
        let mut mods = spec::ModSlots::default();
        mods.0[0] = spec::ModSlot {
            from: spec::ModSource::ModEnv,
            to: spec::ModDest::Lfo2Rate,
            amount: -0.75,
            via: spec::ModSource::Key,
        };
        mods.0[7].amount = 0.25;
        mods
    }

    /// What [`full_spec`] compiles to.
    fn full_patch() -> SynthPatch {
        SynthPatch {
            model: spec::SoundModel::Ride,
            voices: 5,
            legato: true,
            glide_s: 0.123,
            oscs: [
                compiled(Waveform::Sine, spec_osc(spec::Wave::Sine, 0.0)),
                compiled(Waveform::Triangle, spec_osc(spec::Wave::Triangle, 0.1)),
                compiled(Waveform::Square, spec_osc(spec::Wave::Square, 0.2)),
            ],
            osc_count: 3,
            noise_level: 0.13,
            noise_env_decay_s: 0.6,
            noise_env_hold_s: 0.04,
            noise_env_attack_s: 0.05,
            noise_fm_depth: 0.21,
            noise_fm_rate_hz: 640.0,
            pitch_env_semis: -9.0,
            pitch_env_decay_s: 0.3,
            filter: FilterSettings {
                mode: FilterMode::Notch,
                cutoff_hz: 1234.5,
                resonance: 0.71,
                keytrack: 0.91,
                drive: 0.33,
            },
            amp_env: params(0.11, 0.72, 0.23, 1.3),
            filter_env: params(0.31, 0.92, 0.14, 2.1),
            lfo: LfoSettings {
                wave: LfoWave::Saw,
                rate_hz: 7.7,
                retrigger: true,
                fade_s: 0.6,
                sync: spec::LfoSync::N1_8T,
            },
            routing: FixedRouting {
                filter_env_oct: -1.1,
                lfo_to_pitch_semis: 0.3,
                lfo_to_cutoff_oct: 0.7,
                lfo_to_amp: 0.2,
                lfo_to_pw: 0.1,
                vel_to_cutoff_oct: -0.4,
            },
            vel_sens: 0.15,
            pan: -0.3,
            trim_db: -7.7,
            noise_kind: spec::NoiseKind::Pink,
            unison_spread: 0.8,
            lfo2: LfoSettings {
                wave: LfoWave::Square,
                rate_hz: 0.4,
                retrigger: true,
                fade_s: 1.5,
                sync: spec::LfoSync::N2_1,
            },
            mod_env: params(0.41, 0.52, 0.63, 0.74),
            mods: full_mods(),
            // The string has a test of its own, in `patch::string`.
            string: StringPatch::default(),
        }
    }

    #[test]
    fn every_field_maps_to_its_counterpart() {
        let expect = full_patch();
        let got = compile_patch(&full_spec());
        // glide_ms / 1000 is not exact in f32.
        assert!((got.glide_s - expect.glide_s).abs() < 1e-6);
        assert_eq!(
            SynthPatch {
                glide_s: expect.glide_s,
                ..got
            },
            expect
        );
    }

    #[test]
    fn glide_converts_milliseconds_to_seconds() {
        let p = PatchSpec {
            glide_ms: 40.0,
            ..PatchSpec::default()
        };
        assert!((compile_patch(&p).glide_s - 0.04).abs() < 1e-7);
    }

    #[test]
    fn factory_presets_compile_to_sane_audible_patches() {
        // The Crash is silent until its buffers are there.
        let _crash = crate::crash::prepare_blocking(48_000);
        for spec in presets::factory() {
            let name = spec.name.clone();
            let patch = compile_patch(&spec);
            assert_eq!(patch, patch.sanitized(), "{name} is already sanitized");
            let (mut e, mut h) = Engine::with_patch(
                EngineConfig {
                    sample_rate: 48_000,
                },
                SynthPatch::default(),
            );
            h.send(Command::SetPatch(Box::new(PatchSwap { track: 0, patch })))
                .unwrap();
            // Let the gain settle: it glides from the default patch's.
            e.process(&mut vec![0.0f32; 2 * 4_800]);
            // A 4-note chord (C minor 7, two octaves up for the bass).
            for pitch in [48u8, 51, 55, 58] {
                h.send(Command::NoteOn {
                    track: 0,
                    pitch,
                    vel: 127,
                })
                .unwrap();
            }
            let mut out = vec![0.0f32; 2 * 48_000 * 3];
            e.process(&mut out);
            let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
            assert!(out.iter().all(|x| x.is_finite()), "{name}: finite");
            assert!(peak > 0.01, "{name}: audible, peak {peak}");
            // Well under the limiter ceiling (-1 dB), so the limiter is not what
            // keeps it below 0 dBFS.
            assert!(peak < 0.5, "{name}: below -6 dBFS, peak {peak}");
            assert_eq!(h.shared.non_finite_samples(), 0);
        }
    }
}
