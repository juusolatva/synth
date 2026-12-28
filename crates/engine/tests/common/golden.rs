//! Patches and a song for the golden render, for what the factory presets do
//! not reach: tremolo, sample and hold, mono legato, the pitch envelope, pitch
//! noise, notes that start inside a block, the mod slots, synced LFOs, unison,
//! the Drive and Cabinet inserts, the modulation inserts and the effects a
//! preset brings.
#![allow(dead_code)] // each test binary uses a different subset

use project::automation::{AutoLane, AutoPoint, TrackParam};
use project::ids::{PatchId, synth};
use project::model::{EffectKind, InsertModel, InstrumentRef, Project, StripModel, TempoPoint};
use project::patch::{
    AdsrSpec, FixedRouting, LfoSpec, LfoSync, LfoWave, ModDest, ModSlot, ModSource, NoiseKind,
    NoiseSpec, OscSpec, PatchSpec, PitchEnvSpec, UnisonSpec, Wave, presets,
};
use project::patch_param::PatchParamId;

use super::lanes::{held_at, lane as points, looped};
use super::rig::{drum_project, kit_drums};
use super::{BAR, BEAT, clip, note, pattern};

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

fn slot(from: ModSource, to: ModDest, amount: f32) -> ModSlot {
    ModSlot {
        from,
        to,
        amount,
        via: ModSource::Off,
    }
}

/// Every mod slot in use, with LFO 2, the mod envelope and pink noise among
/// what moves and what is moved.
pub fn mod_slots() -> PatchSpec {
    let mut patch = PatchSpec {
        oscs: vec![square(0.6, 0.0), square(0.3, -12.0)],
        noise: NoiseSpec {
            kind: NoiseKind::Pink,
            level: 0.2,
            ..NoiseSpec::default()
        },
        lfo: LfoSpec {
            rate_hz: 3.7,
            ..LfoSpec::default()
        },
        lfo2: LfoSpec {
            wave: LfoWave::Triangle,
            rate_hz: 7.3,
            retrigger: true,
            fade_s: 0.2,
            ..LfoSpec::default()
        },
        mod_env: AdsrSpec {
            attack_s: 0.2,
            decay_s: 0.4,
            sustain: 0.3,
            release_s: 0.3,
        },
        ..PatchSpec::default()
    };
    patch.mods.0 = [
        slot(ModSource::Lfo2, ModDest::Pitch, 0.04),
        slot(ModSource::ModEnv, ModDest::Cutoff, 0.4),
        ModSlot {
            via: ModSource::Velocity,
            ..slot(ModSource::Lfo1, ModDest::PulseWidth, 0.6)
        },
        slot(ModSource::Key, ModDest::Resonance, 0.5),
        slot(ModSource::ModEnv, ModDest::NoiseLevel, 0.3),
        slot(ModSource::FilterEnv, ModDest::Volume, -0.3),
        slot(ModSource::Lfo1, ModDest::Pan, 0.8),
        slot(ModSource::AmpEnv, ModDest::Lfo2Rate, 0.2),
    ];
    patch
}

/// Two bars, with a tempo change between them, on a patch whose LFO 1 is a
/// sample and hold locked to the song and whose LFO 2 restarts with each note.
pub fn synced_lfos() -> Project {
    let mut p = drum_project(InstrumentRef::Synth(PatchId(1)));
    let patch = &mut p.patches[0];
    patch.lfo = LfoSpec {
        wave: LfoWave::SampleAndHold,
        sync: LfoSync::N1_16,
        ..LfoSpec::default()
    };
    patch.lfo2 = LfoSpec {
        wave: LfoWave::Triangle,
        sync: LfoSync::N1_8T,
        retrigger: true,
        ..LfoSpec::default()
    };
    patch.routing.lfo_to_cutoff_oct = 1.5;
    patch.mods.0[0] = slot(ModSource::Lfo2, ModDest::Pitch, 0.1);
    p.timing.tempo = [(0, 133.0), (BAR, 97.0)]
        .map(|(tick, bpm)| TempoPoint { tick, bpm })
        .to_vec();
    let notes = [(1, 48), (1003, 60), (2207, 55), (4111, 51), (5503, 58)];
    let notes = notes.map(|(start, pitch)| note(start, 901, pitch, 100));
    p.patterns = vec![pattern(1, 2 * BAR, 0.0, notes.to_vec())];
    p.tracks[0].clips = vec![clip(1, 0, 2 * BAR, 0)];
    looped(p, (0, 2 * BAR))
}

/// Three stacks of saws, panned apart, through a moving filter. Pins the start
/// phases and the spacing that were chosen by ear.
pub fn unison() -> PatchSpec {
    let stack = |voices, semis| OscSpec {
        wave: Wave::Saw,
        level: 0.3,
        semis,
        unison: UnisonSpec {
            voices,
            detune_cents: 20.0,
        },
        ..OscSpec::default()
    };
    PatchSpec {
        oscs: vec![stack(7, 0.0), stack(4, 12.0), stack(2, -12.0)],
        routing: FixedRouting {
            filter_env_oct: 2.0,
            ..FixedRouting::default()
        },
        ..PatchSpec::default()
    }
}

/// Ticks between the two mode changes of [`drive_switch`] that fall inside one
/// 5 ms crossfade: about two engine blocks at its tempo.
pub const DRIVE_TURN_BACK: (i64, i64) = (3 * BEAT, 3 * BEAT + 6);

/// One bar of a held saw note through `drive` as the track's insert.
fn held_into(drive: InsertModel) -> Project {
    held_into_chain(vec![drive])
}

/// One bar of a held saw note through `inserts` on the track.
fn held_into_chain(inserts: Vec<InsertModel>) -> Project {
    // Patch 2 is the Saw Lead, which sustains while its note is held.
    let mut p = drum_project(InstrumentRef::Synth(PatchId(2)));
    p.timing.tempo = vec![TempoPoint {
        tick: 0,
        bpm: 133.0,
    }];
    p.patterns = vec![pattern(1, BAR, 0.0, vec![note(0, BAR - BEAT / 4, 45, 110)])];
    p.tracks[0].clips = vec![clip(1, 0, BAR, 0)];
    p.tracks[0].strip.inserts = inserts;
    looped(p, (0, BAR))
}

/// A hard-clip Drive with a drive, tone, output and mix that are not the
/// defaults.
fn hard_clip() -> InsertModel {
    let params = [
        ("mode", 1.0),
        ("drive_db", 24.0),
        ("tone_hz", 2500.0),
        ("output_db", -3.0),
        ("mix", 0.7),
    ];
    InsertModel {
        kind: EffectKind::Drive,
        params: params.map(|(k, v)| (k.to_owned(), v)).into(),
        ..InsertModel::default()
    }
}

/// [`hard_clip`] as it is from the start to the end.
pub fn drive_clip() -> Project {
    held_into(hard_clip())
}

/// [`hard_clip`] with lanes that change the mode under the held note, both
/// ways and then back again before the crossfade has ended, and the drive.
pub fn drive_switch() -> Project {
    let mut drive = hard_clip();
    let (there, back) = DRIVE_TURN_BACK;
    let modes = [
        (0, 0.0),
        (BEAT, 1.0),
        (2 * BEAT, 0.0),
        (there, 1.0),
        (back, 0.0),
    ];
    let drives = [(0, 18.0), (2 * BEAT + BEAT / 2, 30.0)];
    drive.automation = [("mode", points(&modes)), ("drive_db", points(&drives))]
        .map(|(k, l)| (k.to_owned(), l))
        .into();
    held_into(drive)
}

/// A tanh Drive whose tone is open, at its default, until a lane closes it in
/// the middle of the note: the filter starts from the state it kept following
/// while it was skipped.
pub fn drive_open() -> Project {
    let mut drive = InsertModel {
        kind: EffectKind::Drive,
        params: [("drive_db".to_owned(), 18.0)].into(),
        ..InsertModel::default()
    };
    let open_then_closed = points(&[(0, 20_000.0), (2 * BEAT, 1500.0)]);
    drive.automation = [("tone_hz".to_owned(), held_at(open_then_closed, 0))].into();
    held_into(drive)
}

/// A pedal `mode` on the held note, with a lane that turns its Drive from the
/// low setting to the top and back to the high one.
fn pedal(mode: f32) -> Project {
    let mut drive = InsertModel {
        kind: EffectKind::Drive,
        params: [("mode".to_owned(), mode)].into(),
        ..InsertModel::default()
    };
    let knob = points(&[(0, 3.6), (2 * BEAT, 36.0), (3 * BEAT, 27.0)]);
    drive.automation = [("drive_db".to_owned(), knob)].into();
    held_into(drive)
}

pub fn overdrive() -> Project {
    pedal(2.0)
}

pub fn distortion() -> Project {
    pedal(3.0)
}

pub fn fuzz() -> Project {
    pedal(4.0)
}

pub fn octave_fuzz() -> Project {
    pedal(5.0)
}

/// A Cabinet of `ty` with `amp`.
fn cabinet(ty: f32, amp: f32) -> InsertModel {
    InsertModel {
        kind: EffectKind::Cabinet,
        params: [("type".to_owned(), ty), ("amp".to_owned(), amp)].into(),
        ..InsertModel::default()
    }
}

/// The Clean amp into the 2x12 on the held note.
pub fn clean_amp() -> Project {
    held_into(cabinet(2.0, 1.0))
}

/// The Crunch amp into the 1x12.
pub fn crunch_amp() -> Project {
    held_into(cabinet(1.0, 2.0))
}

/// The Modern amp into the 4x12, after a Distortion pedal.
pub fn modern_amp() -> Project {
    let drive = InsertModel {
        kind: EffectKind::Drive,
        params: [("mode".to_owned(), 3.0)].into(),
        ..InsertModel::default()
    };
    held_into_chain(vec![drive, cabinet(3.0, 3.0)])
}

/// A Cabinet whose lane goes through none and every amp under the held note.
pub fn amp_switch() -> Project {
    let mut insert = cabinet(1.0, 0.0);
    let amps = [(0, 0.0), (BEAT, 1.0), (2 * BEAT, 2.0), (3 * BEAT, 3.0)];
    insert.automation = [("amp".to_owned(), points(&amps))].into();
    held_into(insert)
}

/// A `kind` insert with nothing changed on it.
pub fn as_it_comes(kind: EffectKind) -> Project {
    held_into(InsertModel {
        kind,
        ..InsertModel::default()
    })
}

/// The held note on the factory preset `name`, with its effects in the
/// instrument channel as picking it puts them there.
pub fn guitar(name: &str) -> Project {
    let preset = presets::with_effects()
        .into_iter()
        .find(|p| p.patch.name == name)
        .expect("a factory preset");
    assert!(!preset.effects.is_empty(), "{name} has effects");
    let mut p = held_into_chain(Vec::new());
    let id = PatchId(300);
    p.patches.push(PatchSpec { id, ..preset.patch });
    p.tracks[0].instrument = InstrumentRef::Synth(id);
    let channel = StripModel {
        inserts: preset.effects,
        ..StripModel::default()
    };
    p.channels.insert(id, channel);
    p
}

/// The Lead String with a bend, then the note picked again and another one: the
/// glide, a pick into a ringing string and a jump.
pub fn lead_string() -> Project {
    let mut p = guitar("Lead String");
    p.patterns[0].notes = vec![
        note(0, BEAT, 57, 110),
        note(3 * BEAT / 4, 5 * BEAT / 4, 59, 110),
        note(2 * BEAT, BEAT / 2, 59, 100),
        note(5 * BEAT / 2, 5 * BEAT / 4, 52, 110),
    ];
    p
}

/// The kit's crash hit soft, between two strengths and hard, each over the ring
/// of the ones before, then choked by the closed hi-hat.
pub fn crash_hits() -> Project {
    const HAT: u8 = 64;
    const CRASH: u8 = 67;
    let mut p = drum_project(kit_drums());
    let pads = &mut p.drum_kits[0].pads;
    let group = pads.iter().find(|pad| pad.note == HAT).map(|pad| pad.choke);
    for pad in pads.iter_mut().filter(|pad| pad.note == CRASH) {
        pad.choke = group.expect("the closed hi-hat");
    }
    // the second hit starts inside a block
    let hits = [
        (0, CRASH, 20),
        (BEAT + 1, CRASH, 64),
        (2 * BEAT, CRASH, 120),
        (3 * BEAT, HAT, 90),
    ];
    let notes = hits.map(|(start, pitch, vel)| note(start, BEAT / 4, pitch, vel));
    p.patterns = vec![pattern(1, BAR, 0.0, notes.to_vec())];
    p.tracks[0].clips = vec![clip(1, 0, BAR, 0)];
    looped(p, (0, BAR))
}
