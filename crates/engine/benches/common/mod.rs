//! The M9 reference load (PLAN.md section 10): a project with sustained notes
//! and active Eq and Filter inserts on every track, and a rig that plays it.
//!
//! Shared by `tests/cpu_budget.rs` (which includes it with `#[path]`) and the
//! criterion bench.
#![allow(dead_code)]

use std::sync::{Arc, Mutex, PoisonError};

use engine::crash::CrashBank;
use engine::{Command, Engine, EngineConfig, EngineHandle, TransportCmd};
use project::automation::{AutoLane, AutoPoint, TrackParam};
use project::compile::compile_all;
use project::dirty::StripParam;
use project::ids::{KitId, PatchId, PatternId, ReturnId, Slot, TrackId, synth};
use project::model::{
    Clip, EffectKind, InsertModel, InstrumentRef, KitSpec, Note, PadSource, PadSpec, Pattern,
    Project, ReturnModel, SendModel, SidechainModel, StripModel, Tap, Track,
};
use project::patch::{ModDest, ModSlot, ModSource, PatchSpec, SoundModel, presets};
use project::patch_param::PatchParamId;
use project::timing::{PPQ, bar_ticks};

/// Bars in the one long pattern; at 120 bpm this is 128 s, far longer than a run.
const PATTERN_BARS: i64 = 64;

/// Sizes of a load: tracks, simultaneous notes per track and inserts per track.
#[derive(Debug, Clone, Copy)]
pub struct Load {
    pub tracks: usize,
    pub voices: usize,
    pub inserts: usize,
}

/// 16 tracks, 4 sustained notes each, 4 inserts each.
pub const REFERENCE: Load = Load {
    tracks: 16,
    voices: 4,
    inserts: 4,
};

fn insert(kind: EffectKind, params: &[(&str, f32)]) -> InsertModel {
    InsertModel {
        kind,
        params: params.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
        ..InsertModel::default()
    }
}

/// An Eq with non-identity settings (a default Eq is an exact identity).
fn reference_eq() -> InsertModel {
    insert(
        EffectKind::Eq,
        &[
            ("hp_hz", 120.0),
            ("lp_hz", 12_000.0),
            ("b1_gain_db", 3.0),
            ("b2_gain_db", -3.0),
            ("b3_gain_db", 2.0),
            ("b4_gain_db", -2.0),
        ],
    )
}

fn reference_filter() -> InsertModel {
    insert(
        EffectKind::Filter,
        &[("cutoff_hz", 2000.0), ("resonance", 0.3)],
    )
}

/// `n` inserts, alternating Eq and Filter, starting with Eq.
fn reference_inserts(n: usize) -> Vec<InsertModel> {
    (0..n)
        .map(|i| {
            if i % 2 == 0 {
                reference_eq()
            } else {
                reference_filter()
            }
        })
        .collect()
}

fn default_inserts(n: usize) -> Vec<InsertModel> {
    (0..n)
        .map(|i| InsertModel {
            kind: if i % 2 == 0 {
                EffectKind::Eq
            } else {
                EffectKind::Filter
            },
            ..InsertModel::default()
        })
        .collect()
}

fn long_pattern(voices: usize) -> Pattern {
    let length = bar_ticks(4, 4) * PATTERN_BARS;
    let notes = (0..voices)
        .map(|v| Note {
            start: 0,
            length,
            pitch: u8::try_from(36 + 4 * v).unwrap_or(120).min(120),
            velocity: 100,
            ..Note::default()
        })
        .collect();
    Pattern {
        id: PatternId(1),
        name: "Sustain".to_owned(),
        length,
        notes,
        ..Pattern::default()
    }
}

/// The notes of [`long_pattern`], struck again every second bar: often enough
/// that no string dies away and costs nothing, and seldom enough that the
/// feedback, which starts 0.6 s after a pick, sounds most of the time.
fn struck_pattern(voices: usize) -> Pattern {
    let held = long_pattern(voices);
    let step = bar_ticks(4, 4) * 2;
    let notes = (0..PATTERN_BARS / 2)
        .flat_map(|i| {
            held.notes.iter().map(move |note| Note {
                start: i * step,
                length: step,
                ..note.clone()
            })
        })
        .collect();
    Pattern { notes, ..held }
}

fn build_project(load: Load, inserts: &[InsertModel]) -> Project {
    let pattern = long_pattern(load.voices);
    let clip = Clip {
        pattern: pattern.id,
        length: pattern.length,
        ..Clip::default()
    };
    let mut project = Project::default();
    project.patches.push(PatchSpec {
        id: PatchId(1),
        name: "Init".to_owned(),
        ..PatchSpec::default()
    });
    project.patterns.push(pattern);
    for t in 0..load.tracks {
        project.tracks.push(Track {
            id: TrackId(u32::try_from(t).unwrap_or(0) + 1),
            name: format!("Track {t}"),
            instrument: InstrumentRef::Synth(PatchId(1)),
            clips: vec![clip.clone()],
            strip: StripModel {
                inserts: inserts.to_vec(),
                ..StripModel::default()
            },
            slot: Slot(u8::try_from(t).unwrap_or(0)),
            ..Track::default()
        });
    }
    project.recompute_next_id();
    project
}

/// The project of `load`: one long pattern of `voices` notes held for the
/// whole run, one clip per track, no loop, `inserts` non-identity inserts.
#[must_use]
pub fn reference_project(load: Load) -> Project {
    build_project(load, &reference_inserts(load.inserts))
}

/// The same project with every insert at its default parameters.
#[must_use]
pub fn default_insert_project(load: Load) -> Project {
    build_project(load, &default_inserts(load.inserts))
}

/// Tracks that send to every reverb return in [`reference_plus_fx_project`].
const SENDING_TRACKS: usize = 8;

/// The reference project plus the M12 effects: `returns` Reverb returns, each
/// fed by 8 tracks; a Compressor keyed by track 0 on tracks 1 to 4; a Delay on
/// track 5; a Drive on track 6; an Eq and a Compressor on the master.
///
/// # Panics
/// If `load` has fewer than 8 tracks or `returns` exceeds 8.
#[must_use]
pub fn reference_plus_fx_project(load: Load, returns: usize) -> Project {
    assert!(load.tracks >= SENDING_TRACKS && returns <= 8);
    let mut project = reference_project(load);
    let source = project.tracks[0].id;
    let keyed = InsertModel {
        sidechain: Some(SidechainModel {
            track: source,
            tap: Tap::PreFader,
        }),
        ..insert(
            EffectKind::Compressor,
            &[("threshold_db", -30.0), ("ratio", 6.0)],
        )
    };
    for track in &mut project.tracks[1..=4] {
        track.strip.inserts.push(keyed.clone());
    }
    let delay = insert(EffectKind::Delay, &[("time_ms", 300.0), ("feedback", 0.5)]);
    project.tracks[5].strip.inserts.push(delay);
    let drive = insert(EffectKind::Drive, &[("drive_db", 12.0)]);
    project.tracks[6].strip.inserts.push(drive);
    for r in 0..returns {
        let id = ReturnId(u32::try_from(r).unwrap_or(0) + 1);
        let reverb = insert(EffectKind::Reverb, &[("wet", 1.0), ("dry", 0.0)]);
        project.mixer.returns.push(ReturnModel {
            id,
            name: format!("Return {r}"),
            strip: StripModel {
                inserts: vec![reverb],
                ..StripModel::default()
            },
            slot: Slot(u8::try_from(r).unwrap_or(0)),
        });
        for track in &mut project.tracks[..SENDING_TRACKS] {
            track.strip.sends.push(SendModel {
                to: id,
                level_db: -9.0,
                pre_fader: false,
            });
        }
    }
    project.mixer.master.inserts = vec![
        reference_eq(),
        insert(
            EffectKind::Compressor,
            &[("threshold_db", -12.0), ("ratio", 2.0)],
        ),
    ];
    project.recompute_next_id();
    project
}

/// Tracks that play through the amp in [`reference_plus_amp_project`].
pub const AMP_TRACKS: usize = 4;

/// The reference project with a distortion pedal and a cabinet with the Modern
/// amp after the inserts of the first [`AMP_TRACKS`] tracks (M17b). The tone is
/// turned down so that its filter runs too.
///
/// # Panics
/// If `load` has fewer than [`AMP_TRACKS`] tracks.
#[must_use]
pub fn reference_plus_amp_project(load: Load) -> Project {
    assert!(load.tracks >= AMP_TRACKS);
    let mut project = reference_project(load);
    let amp = [
        insert(
            EffectKind::Drive,
            &[("mode", 3.0), ("drive_db", 24.0), ("tone_hz", 6000.0)],
        ),
        insert(EffectKind::Cabinet, &[("amp", 3.0)]),
    ];
    for track in &mut project.tracks[..AMP_TRACKS] {
        track.strip.inserts.extend(amp.clone());
    }
    project
}

/// The reference project with a whole pedalboard in the instrument channels of
/// the first [`AMP_TRACKS`] tracks (M17b): a distortion pedal, the Modern amp
/// and a cabinet, a chorus with all its voices and a phaser with all its
/// stages. Each of those tracks gets a sound of its own to have a channel.
///
/// # Panics
/// If `load` has fewer than [`AMP_TRACKS`] tracks.
#[must_use]
pub fn reference_plus_board_project(load: Load) -> Project {
    assert!(load.tracks >= AMP_TRACKS);
    let mut project = reference_project(load);
    let board = vec![
        insert(
            EffectKind::Drive,
            &[("mode", 3.0), ("drive_db", 24.0), ("tone_hz", 6000.0)],
        ),
        insert(EffectKind::Cabinet, &[("type", 3.0), ("amp", 3.0)]),
        insert(EffectKind::Chorus, &[("voices", 4.0)]),
        insert(EffectKind::Phaser, &[("stages", 2.0)]),
    ];
    let sound = project.patches[0].clone();
    for (i, id) in (2..).map(PatchId).take(AMP_TRACKS).enumerate() {
        project.patches.push(PatchSpec {
            id,
            ..sound.clone()
        });
        project.tracks[i].instrument = InstrumentRef::Synth(id);
        let channel = StripModel {
            inserts: board.clone(),
            ..StripModel::default()
        };
        project.channels.insert(id, channel);
    }
    project.recompute_next_id();
    project
}

/// The reference project plus one insert of `kind`, at its defaults, on every
/// track: the measure of one modulation effect (M17b).
#[must_use]
pub fn reference_plus_insert_project(load: Load, kind: EffectKind) -> Project {
    let mut project = reference_project(load);
    for track in &mut project.tracks {
        track.strip.inserts.push(insert(kind, &[]));
    }
    project
}

/// Ids of the kit, its pattern and its track in [`reference_plus_kit_project`],
/// clear of the reference's; the pads' patches follow [`FIRST_PAD_PATCH`].
const KIT_ID: u32 = 100;
const FIRST_PAD_PATCH: u32 = 101;

/// The notes of the factory kit's cymbal pads.
const CRASH_NOTE: u8 = 49;
const RIDE_NOTE: u8 = 51;

/// A pattern that hits every one of `pads` on every 1/16.
fn sixteenths(pads: &[PadSpec]) -> Pattern {
    let length = bar_ticks(4, 4) * PATTERN_BARS;
    let step = bar_ticks(4, 4) / 16;
    let notes = (0..PATTERN_BARS * 16)
        .flat_map(|i| {
            pads.iter().map(move |pad| Note {
                start: i * step,
                length: step,
                pitch: pad.note,
                velocity: 100,
                ..Note::default()
            })
        })
        .collect();
    Pattern {
        id: PatternId(KIT_ID),
        name: "Sixteenths".to_owned(),
        length,
        notes,
        ..Pattern::default()
    }
}

/// The reference project plus one more track that plays the factory drum kit,
/// every pad on every 1/16 (M13).
#[must_use]
pub fn reference_plus_kit_project(load: Load) -> Project {
    kit_on_reference(load, sixteenths)
}

/// [`reference_plus_kit_project`] with the ride silent, or hit on every 1/8.
#[must_use]
pub fn reference_plus_ride_project(load: Load, ride_hits: bool) -> Project {
    kit_with_one_on_eighths(load, (RIDE_NOTE, 100), ride_hits)
}

/// [`reference_plus_kit_project`] with the crash silent, or hit on every 1/8.
#[must_use]
pub fn reference_plus_crash_project(load: Load, crash_hits: bool) -> Project {
    // velocity 64 is about -6 dB: every voice blends two buffers
    kit_with_one_on_eighths(load, (CRASH_NOTE, 64), crash_hits)
}

/// The reference project plus the kit, every pad on every 1/16 but the one of
/// `note`, which is silent or, with `hits`, hit on every 1/8 at `velocity`.
fn kit_with_one_on_eighths(load: Load, (note, velocity): (u8, u8), hits: bool) -> Project {
    kit_on_reference(load, |pads| {
        let one = pads
            .iter()
            .position(|p| p.note == note)
            .expect("the kit has the pad");
        let mut others = pads.to_vec();
        others.remove(one);
        let mut pattern = sixteenths(&others);
        if hits {
            let step = bar_ticks(4, 4) / 8;
            let eighths = (0..PATTERN_BARS * 8).map(|i| Note {
                start: i * step,
                length: step,
                pitch: note,
                velocity,
                ..Note::default()
            });
            pattern.notes.extend(eighths);
            pattern.notes.sort_by_key(|n| n.start);
        }
        pattern
    })
}

/// The reference project plus a track of the factory drum kit that plays what
/// `pattern_of` its pads gives.
fn kit_on_reference(load: Load, pattern_of: impl Fn(&[PadSpec]) -> Pattern) -> Project {
    let mut project = reference_project(load);
    let mut pads = Vec::new();
    for (id, (pad, preset)) in (FIRST_PAD_PATCH..).zip(presets::basic_kit()) {
        let id = PatchId(id);
        project.patches.push(PatchSpec { id, ..preset });
        pads.push(PadSpec {
            source: PadSource::Patch(id),
            ..pad
        });
    }
    let pattern = pattern_of(&pads);
    project.drum_kits.push(KitSpec {
        id: KitId(KIT_ID),
        name: presets::BASIC_KIT_NAME.to_owned(),
        pads,
    });
    project.tracks.push(Track {
        id: TrackId(KIT_ID),
        name: "Drums".to_owned(),
        instrument: InstrumentRef::DrumKit(KitId(KIT_ID)),
        clips: vec![Clip {
            pattern: pattern.id,
            length: pattern.length,
            ..Clip::default()
        }],
        slot: Slot(u8::try_from(load.tracks).unwrap_or(0)),
        ..Track::default()
    });
    project.patterns.push(pattern);
    project.recompute_next_id();
    project
}

/// A lane that moves for the whole run: from `low` to `high` and back, a
/// beat each way.
fn swinging((low, high): (f32, f32)) -> AutoLane {
    let beats = bar_ticks(4, 4) * PATTERN_BARS / PPQ;
    let points = (0..=beats).map(|beat| AutoPoint {
        tick: beat * PPQ,
        value: if beat % 2 == 0 { low } else { high },
        hold: false,
    });
    AutoLane {
        muted: false,
        points: points.collect(),
    }
}

/// The reference project plus four lanes on every track (M16): the synth's
/// cutoff and resonance, the fader and the cutoff of the first Filter insert.
///
/// # Panics
/// If `load` has fewer than 2 inserts.
#[must_use]
pub fn reference_plus_lanes_project(load: Load) -> Project {
    let mut project = reference_project(load);
    let sound = |param| TrackParam::Sound {
        pad: None,
        param: PatchParamId(param),
    };
    let lanes = [
        (sound(synth::FILTER_CUTOFF_HZ), swinging((300.0, 8000.0))),
        (sound(synth::FILTER_RESONANCE), swinging((0.1, 0.8))),
        (
            TrackParam::Strip(StripParam::FaderDb),
            swinging((-9.0, 0.0)),
        ),
    ];
    for track in &mut project.tracks {
        track.automation = lanes.clone().into();
        let filter = &mut track.strip.inserts[1];
        assert_eq!(filter.kind, EffectKind::Filter);
        let lane = swinging((400.0, 6000.0));
        filter.automation.insert("cutoff_hz".to_owned(), lane);
    }
    project
}

/// The reference project with every mod slot in use on every track, fed by
/// an LFO 2 and a mod envelope that move for the whole run.
#[must_use]
pub fn reference_plus_matrix_project(load: Load) -> Project {
    use ModDest::{Cutoff, Lfo1Rate, Osc1Level, Pan, Pitch, PulseWidth, Resonance, Volume};
    use ModSource::{Key, Lfo1, Lfo2, ModEnv, Velocity};
    let mut project = reference_project(load);
    let patch = &mut project.patches[0];
    patch.lfo2.rate_hz = 3.0;
    patch.mod_env.attack_s = 20.0;
    patch.mods.0 = [
        (Lfo2, Pitch, 0.02),
        (ModEnv, Cutoff, 0.3),
        (Lfo2, Resonance, 0.1),
        (Lfo1, PulseWidth, 0.5),
        (ModEnv, Osc1Level, -0.3),
        (Lfo2, Volume, 0.2),
        (Key, Pan, 0.5),
        (Velocity, Lfo1Rate, 0.1),
    ]
    .map(|(from, to, amount)| ModSlot {
        from,
        to,
        amount,
        via: ModEnv,
    });
    project
}

/// The reference project with `oscs` of every track stacked seven high and
/// spread all the way.
#[must_use]
pub fn reference_plus_unison_project(load: Load, oscs: usize) -> Project {
    let mut project = reference_project(load);
    let patch = &mut project.patches[0];
    patch.unison_spread = 1.0;
    for osc in &mut patch.oscs[..oscs] {
        osc.unison.voices = 7;
    }
    project
}

/// The reference project with a string in place of the oscillators of every
/// track, its notes struck again every second bar, and the open strings ringing
/// along at `ring` (M17c).
#[must_use]
pub fn reference_plus_string_project(load: Load, ring: f32) -> Project {
    let mut project = reference_project(load);
    let patch = &mut project.patches[0];
    patch.model = SoundModel::String;
    patch.string.ring = ring;
    patch.string.feedback = 1.0;
    project.patterns[0] = struck_pattern(load.voices);
    project
}

/// Where the reverb of [`reference_plus_channels_project`]'s pads is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PadReverb {
    /// One return that every pad sends to.
    Shared,
    /// A reverb on each pad's own channel.
    Own,
}

/// [`reference_plus_kit_project`] with a Compressor and an Eq on the channel
/// of every pad, and a reverb (M13b).
#[must_use]
pub fn reference_plus_channels_project(load: Load, reverb: PadReverb) -> Project {
    let mut project = reference_plus_kit_project(load);
    let compressor = insert(
        EffectKind::Compressor,
        &[("threshold_db", -30.0), ("ratio", 6.0)],
    );
    let mut channel = StripModel {
        inserts: vec![compressor, reference_eq()],
        ..StripModel::default()
    };
    let id = ReturnId(KIT_ID);
    match reverb {
        PadReverb::Own => channel.inserts.push(insert(EffectKind::Reverb, &[])),
        PadReverb::Shared => {
            channel.sends.push(SendModel {
                to: id,
                level_db: -9.0,
                pre_fader: false,
            });
            let wet = insert(EffectKind::Reverb, &[("wet", 1.0), ("dry", 0.0)]);
            project.mixer.returns.push(ReturnModel {
                id,
                name: "Room".to_owned(),
                strip: StripModel {
                    inserts: vec![wet],
                    ..StripModel::default()
                },
                slot: Slot(0),
            });
        }
    }
    for pad in &project.drum_kits[0].pads {
        project.channels.insert(pad.patch(), channel.clone());
    }
    project.recompute_next_id();
    project
}

/// A bare engine with `project` installed and playing from tick 0.
///
/// The crash buffers are calculated here if the project has a crash, so that
/// none of it is timed.
///
/// # Panics
/// If the setup batch does not fit the command queue.
#[must_use]
pub fn rig(project: &Project, sample_rate: u32) -> (Engine, EngineHandle) {
    if engine::crash::needed(project) {
        hold_crash_bank(sample_rate);
    }
    let (engine, mut handle) = Engine::bare(EngineConfig { sample_rate });
    let mut batch = vec![Command::BatchBegin];
    batch.extend(engine::build::mixer_commands_from(
        &project.mixer_snapshot(),
        sample_rate,
    ));
    batch.push(engine::build::routing_command(project).expect("valid routing"));
    batch.push(Command::SettleMixer);
    batch.push(Command::SetScore(Arc::new(compile_all(
        project,
        sample_rate,
    ))));
    batch.push(Command::Transport(TransportCmd::Play));
    batch.push(Command::BatchEnd);
    assert!(handle.send_batch(batch).is_ok(), "the queue has room");
    (engine, handle)
}

/// Fills the crash bank of `sample_rate` and keeps it for the whole run, so
/// that it is calculated once.
fn hold_crash_bank(sample_rate: u32) {
    static HELD: Mutex<Vec<Arc<CrashBank>>> = Mutex::new(Vec::new());
    let mut held = HELD.lock().unwrap_or_else(PoisonError::into_inner);
    if held.iter().all(|bank| bank.rate() != sample_rate) {
        held.push(engine::crash::prepare_blocking(sample_rate));
    }
}
