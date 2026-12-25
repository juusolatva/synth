//! Patches and a song for the golden render, for what the factory presets do
//! not reach: tremolo, sample and hold, mono legato, the pitch envelope, pitch
//! noise and notes that start inside a block.
#![allow(dead_code)] // each test binary uses a different subset

use project::automation::{AutoLane, AutoPoint, TrackParam};
use project::ids::{PatchId, synth};
use project::model::{InstrumentRef, Project, TempoPoint};
use project::patch::{
    FixedRouting, LfoSpec, LfoWave, NoiseSpec, OscSpec, PatchSpec, PitchEnvSpec, Wave,
};
use project::patch_param::PatchParamId;

use super::lanes::looped;
use super::rig::drum_project;
use super::{BAR, clip, note, pattern};

fn lfo_patch(lfo: LfoSpec, routing: FixedRouting) -> PatchSpec {
    PatchSpec {
        lfo,
        routing,
        ..PatchSpec::default()
    }
}

/// A tremolo that fades in and restarts with every note.
pub fn tremolo() -> PatchSpec {
    lfo_patch(
        LfoSpec {
            wave: LfoWave::Triangle,
            rate_hz: 6.3,
            retrigger: true,
            fade_s: 0.3,
            ..LfoSpec::default()
        },
        FixedRouting {
            lfo_to_amp: 0.8,
            lfo_to_pitch_semis: 0.2,
            ..FixedRouting::default()
        },
    )
}

/// The same tremolo on one voice, so every later note meets a used LFO, fade
/// and ramp. The release is short enough for a note to start from silence on it.
pub fn tremolo_on_one_voice() -> PatchSpec {
    let mut patch = tremolo();
    patch.voices = 1;
    patch.amp_env.release_s = 0.02;
    patch
}

/// A free-running sample and hold on pitch, cutoff and pulse width.
pub fn sample_and_hold() -> PatchSpec {
    let mut patch = lfo_patch(
        LfoSpec {
            wave: LfoWave::SampleAndHold,
            rate_hz: 11.0,
            ..LfoSpec::default()
        },
        FixedRouting {
            lfo_to_pitch_semis: 0.5,
            lfo_to_cutoff_oct: 1.5,
            lfo_to_pw: 0.3,
            ..FixedRouting::default()
        },
    );
    patch.oscs = vec![square(0.8, 0.0)];
    patch
}

/// One voice that slides between held notes without a new attack.
pub fn mono_legato() -> PatchSpec {
    PatchSpec {
        voices: 1,
        legato: true,
        glide_ms: 120.0,
        ..PatchSpec::default()
    }
}

pub fn pitch_envelope() -> PatchSpec {
    PatchSpec {
        pitch_env: PitchEnvSpec {
            amount_semis: 24.0,
            decay_s: 0.15,
        },
        ..PatchSpec::default()
    }
}

/// Noise on the pitches, with the noise source beside it.
pub fn pitch_noise() -> PatchSpec {
    PatchSpec {
        noise: NoiseSpec {
            level: 0.15,
            fm_depth: 0.25,
            fm_rate_hz: 700.0,
            ..NoiseSpec::default()
        },
        ..PatchSpec::default()
    }
}

fn square(level: f32, semis: f32) -> OscSpec {
    OscSpec {
        wave: Wave::Square,
        level,
        semis,
        ..OscSpec::default()
    }
}

/// Two bars of two-voice squares whose notes start and end inside blocks while
/// lanes ramp the pulse width and the cutoff, so each such event splits a
/// running ramp.
pub fn events_inside_blocks() -> Project {
    let mut p = drum_project(InstrumentRef::Synth(PatchId(1)));
    let patch = &mut p.patches[0];
    patch.voices = 2;
    patch.oscs = vec![square(0.6, 0.0), square(0.4, -12.0)];
    patch.lfo.rate_hz = 7.0;
    patch.routing.lfo_to_pw = 0.2;
    p.timing.tempo = vec![TempoPoint {
        tick: 0,
        bpm: 133.0,
    }];
    let notes = [(1, 48), (479, 55), (1003, 60), (1501, 51), (2207, 58)];
    let notes = notes.map(|(start, pitch)| note(start, 701, pitch, 100));
    p.patterns = vec![pattern(1, BAR, 0.0, notes.to_vec())];
    p.tracks[0].clips = vec![clip(1, 0, BAR, 0)];
    let lane = |from, to| AutoLane {
        muted: false,
        points: [(0, from), (BAR, to)]
            .map(|(tick, value)| AutoPoint {
                tick,
                value,
                hold: false,
            })
            .to_vec(),
    };
    let sound = |param| TrackParam::Sound {
        pad: None,
        param: PatchParamId(param),
    };
    let width = synth::osc(0, synth::OSC_PULSE_WIDTH);
    let lanes = &mut p.tracks[0].automation;
    lanes.insert(sound(width), lane(0.5, 0.05));
    lanes.insert(sound(synth::FILTER_CUTOFF_HZ), lane(400.0, 5000.0));
    looped(p, (0, BAR))
}
