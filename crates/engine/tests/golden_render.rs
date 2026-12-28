//! Pins the audio the engine renders today (M13 "Bit identity"): existing
//! patches must keep sounding the same while percussion is added.
//!
//! The render calls the platform libm (`exp2`, `powf`, `log2`, `log10`, `tan`,
//! `tanh`, `sin`), whose last bits differ between systems. So there are two
//! tests over the same scenes:
//!
//! * [`decimated_dump_is_within_tolerance`] always runs, CI included. It
//!   compares every [`STRIDE`]th frame with `fixtures/golden_render.f32le`.
//! * [`sample_bits_match_the_pinned_hashes`] is ignored by default. It hashes
//!   every sample and holds only on the libm it was pinned on (x86-64,
//!   glibc 2.43; glibc 2.39 gave the same bits). Run it on that machine before
//!   and after a change that must not alter the audio (debug and release
//!   builds agree):
//!   `cargo test -p engine --test golden_render -- --ignored`
//!
//! To pin an intended change of the sound, run both with
//! `SYNTH_BLESS_GOLDEN=1` and `--include-ignored --nocapture`: the dump is
//! rewritten and the new hashes are printed, to be pasted into [`HASHES`].

mod common;

use std::fmt::Write as _;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock};

use common::golden;
use common::rig::{drum_project, kit_drums};
use engine::build::SampleRate;
use engine::crash::CrashBank;
use engine::offline::{RenderOptions, RenderRange, VecSink, render_project};
use engine::synth::compile_patch;
use engine::{BLOCK_FRAMES, Command, Engine, EngineConfig};
use project::compile::compile_all;
use project::demo::demo_song;
use project::ids::{ClipId, NoteId, ParamId, PatternId, ReturnId, synth};
use project::model::{
    Clip, EffectKind, InsertModel, LoopRegion, Note, PadSource, Pattern, Project, ReturnModel,
    SendModel, StripModel,
};
use project::patch::{PatchSpec, preset_from_ron, presets};
use project::project_from_ron;
use project::timing::{PPQ, frame_of};

const SAMPLE_RATES: [SampleRate; 2] = [SampleRate(44_100), SampleRate(48_000)];

/// The presets that existed before M13, by name: later presets may be added.
const PRESETS: [&str; 3] = ["Sub Pluck Bass", "Saw Lead", "Warm Pad"];

/// Hash of every sample's bits, in the order of [`scenes`].
const HASHES: [(&str, u64); 84] = [
    ("Sub Pluck Bass @ 44100", 0xe3cb_856c_31e6_f449),
    ("Sub Pluck Bass @ 48000", 0x3524_697f_b2ea_0ad5),
    ("Saw Lead @ 44100", 0xc3d1_f5b0_7be0_ce95),
    ("Saw Lead @ 48000", 0xf5c9_ded5_3d65_d4f5),
    ("Warm Pad @ 44100", 0x1c84_9839_24c0_fbc5),
    ("Warm Pad @ 48000", 0x1d99_5ebe_d3b6_fe5d),
    ("demo song @ 44100", 0x5c9e_1c44_d133_ccdd),
    ("demo song @ 48000", 0x62be_964b_d84d_becd),
    ("kit with channel and return @ 44100", 0x4170_77b0_6eb3_acc8),
    ("kit with channel and return @ 48000", 0x3076_420e_4625_bdde),
    ("song v2 @ 44100", 0x8095_8b5b_5a2d_3fed),
    ("song v2 @ 48000", 0x2643_6cde_699f_fb61),
    ("song v3 @ 44100", 0x10b4_76d3_b892_84d5),
    ("song v3 @ 48000", 0x5a65_3a22_c041_515c),
    ("song v4 @ 44100", 0xbb24_6a3c_2c74_1620),
    ("song v4 @ 48000", 0xf079_0dcb_a93f_c7b9),
    ("tremolo @ 44100", 0xddec_56cc_3c36_c345),
    ("tremolo @ 48000", 0x77ef_6471_76af_39d1),
    ("sample and hold @ 44100", 0x2b68_50a7_0170_d4c5),
    ("sample and hold @ 48000", 0xfdb2_4069_e178_1515),
    ("mono legato @ 44100", 0x4a33_4a5b_f5f0_b165),
    ("mono legato @ 48000", 0xc435_a260_9cbf_4d85),
    ("pitch envelope @ 44100", 0xc9d0_5361_df50_4985),
    ("pitch envelope @ 48000", 0x4bd7_0a8d_b550_a201),
    ("pitch noise @ 44100", 0xecfc_d86a_11e7_faf5),
    ("pitch noise @ 48000", 0x83d4_666a_058e_cbbd),
    ("events inside blocks @ 44100", 0x545a_b778_c615_7d25),
    ("events inside blocks @ 48000", 0x88dd_493c_4c09_6a89),
    ("tremolo on one voice @ 44100", 0xcd37_6c13_8b72_bfb9),
    ("tremolo on one voice @ 48000", 0xc119_66eb_05a3_c8e5),
    ("mod slots @ 44100", 0x9bfe_d9a5_638d_35e6),
    ("mod slots @ 48000", 0x6ae8_b1bb_bc62_8bfa),
    ("synced LFOs @ 44100", 0xd285_dc5c_23bb_6c91),
    ("synced LFOs @ 48000", 0x5c0e_7942_66a2_7721),
    ("unison @ 44100", 0xd99f_2944_0405_4c18),
    ("unison @ 48000", 0xef4c_580e_402c_5d24),
    ("ride @ 44100", 0x8f46_b8ce_b90e_4f09),
    ("ride @ 48000", 0xa9c9_21ff_aee1_6c3a),
    ("drive clip @ 44100", 0xc0c3_79c3_2471_38e1),
    ("drive clip @ 48000", 0xb2a6_f2f0_9d5d_7c79),
    ("drive switch @ 44100", 0xe978_6dc5_552c_dedd),
    ("drive switch @ 48000", 0x9191_a185_b95f_3769),
    ("drive open @ 44100", 0x739c_ced3_c31a_a1c9),
    ("drive open @ 48000", 0x68fa_34eb_02b2_d851),
    ("overdrive @ 44100", 0x8856_ac05_5f78_d805),
    ("overdrive @ 48000", 0xda2c_b6da_09d5_5ae9),
    ("distortion @ 44100", 0xc812_c871_98a3_8469),
    ("distortion @ 48000", 0x17de_8699_b90d_fddd),
    ("fuzz @ 44100", 0xe00a_0513_8313_95ad),
    ("fuzz @ 48000", 0x885f_92c6_ce78_9ef1),
    ("octave fuzz @ 44100", 0xce4a_f25d_728d_1dbd),
    ("octave fuzz @ 48000", 0xec45_4566_91c5_4241),
    ("clean amp @ 44100", 0x2f17_e928_7e3c_e3e9),
    ("clean amp @ 48000", 0x2b96_aaa6_6ac0_0065),
    ("crunch amp @ 44100", 0xf263_258f_7178_fa59),
    ("crunch amp @ 48000", 0xb1f6_8cc6_db7b_fa11),
    ("modern amp @ 44100", 0xa8cc_42dd_f550_4a49),
    ("modern amp @ 48000", 0x523e_3426_b0ab_f5f9),
    ("amp switch @ 44100", 0x3732_559e_2a0f_5aa1),
    ("amp switch @ 48000", 0x9ee9_1679_559b_65a5),
    ("clean guitar @ 44100", 0x3932_be4c_3e86_088c),
    ("clean guitar @ 48000", 0x51de_7afb_08ad_5883),
    ("crunch guitar @ 44100", 0x5a6e_30a2_07d0_8c45),
    ("crunch guitar @ 48000", 0x7db6_77f5_a18f_7d89),
    ("heavy guitar @ 44100", 0xf535_7d97_58d7_761d),
    ("heavy guitar @ 48000", 0x4779_4ed1_f5c1_5fcd),
    ("lead guitar @ 44100", 0x78fe_67f7_dd7f_8735),
    ("lead guitar @ 48000", 0x4877_db3a_837e_ac51),
    ("chorus @ 44100", 0xaff9_0a0d_9152_4217),
    ("chorus @ 48000", 0x0486_6c65_e942_45d6),
    ("phaser @ 44100", 0x6359_f85c_c83b_daf7),
    ("phaser @ 48000", 0x6de0_037c_2454_ee32),
    ("tremolo effect @ 44100", 0x0935_6165_96e5_b959),
    ("tremolo effect @ 48000", 0x28b3_5aad_fff1_d6d9),
    ("clean string @ 44100", 0xb2e0_d69b_b19e_188d),
    ("clean string @ 48000", 0x6bba_ed54_5ad6_abbc),
    ("crunch string @ 44100", 0x463d_4dd8_ee40_db4d),
    ("crunch string @ 48000", 0xa740_6409_156a_ee2d),
    ("lead string @ 44100", 0x7b37_7a25_1526_dab5),
    ("lead string @ 48000", 0x1fc0_fc3d_5b8a_b711),
    ("snare @ 44100", 0xed57_88f0_0efe_e071),
    ("snare @ 48000", 0x5c01_7fff_183b_918d),
    ("crash @ 44100", 0xbd4a_1b3b_ba77_e6d4),
    ("crash @ 48000", 0x7818_62c2_e3aa_07ef),
];

/// Saved songs of the file versions after the first, each looping its first
/// bar. `project/tests/project_file_versions.rs` checks that they still save
/// byte for byte.
const OLD_SONGS: [(&str, &str); 3] = [
    (
        "song v2",
        include_str!("../../project/tests/fixtures/v2.song.ron"),
    ),
    (
        "song v3",
        include_str!("../../project/tests/fixtures/v3.song.ron"),
    ),
    (
        "song v4",
        include_str!("../../project/tests/fixtures/v4.song.ron"),
    ),
];

/// A patch of [`golden`] under its scene's name.
type PatchScene = (&'static str, fn() -> PatchSpec);

/// Patches for what the factory presets do not reach, played by the script.
const EXTRA_PATCHES: [PatchScene; 5] = [
    ("tremolo", golden::tremolo),
    ("sample and hold", golden::sample_and_hold),
    ("mono legato", golden::mono_legato),
    ("pitch envelope", golden::pitch_envelope),
    ("pitch noise", golden::pitch_noise),
];

/// A song of [`golden`] under its scene's name.
type SongScene = (&'static str, fn() -> Project);

/// Songs with a Drive insert, for what no other scene reaches: hard clip, the
/// tone filter open and closing, a mix below 1 and mode changes under a held
/// note.
const DRIVE_SONGS: [SongScene; 3] = [
    ("drive clip", golden::drive_clip),
    ("drive switch", golden::drive_switch),
    ("drive open", golden::drive_open),
];

/// A song per pedal mode of the Drive insert, its Drive moved by a lane.
const PEDAL_SONGS: [SongScene; 4] = [
    ("overdrive", golden::overdrive),
    ("distortion", golden::distortion),
    ("fuzz", golden::fuzz),
    ("octave fuzz", golden::octave_fuzz),
];

/// Songs with an amp in a Cabinet.
const AMP_SONGS: [SongScene; 4] = [
    ("clean amp", golden::clean_amp),
    ("crunch amp", golden::crunch_amp),
    ("modern amp", golden::modern_amp),
    ("amp switch", golden::amp_switch),
];

/// The factory guitars through the effects they bring.
const GUITAR_SONGS: [SongScene; 4] = [
    ("clean guitar", || golden::guitar("Clean Guitar")),
    ("crunch guitar", || golden::guitar("Crunch Guitar")),
    ("heavy guitar", || golden::guitar("Heavy Guitar")),
    ("lead guitar", || golden::guitar("Lead Guitar")),
];

/// The factory strings through the effects they bring.
const STRING_SONGS: [SongScene; 3] = [
    ("clean string", || golden::guitar("Clean String")),
    ("crunch string", || golden::guitar("Crunch String")),
    ("lead string", golden::lead_string),
];

/// Songs with a modulation effect as a new one comes.
const MODULATION_SONGS: [SongScene; 3] = [
    ("chorus", || golden::as_it_comes(EffectKind::Chorus)),
    ("phaser", || golden::as_it_comes(EffectKind::Phaser)),
    ("tremolo effect", || {
        golden::as_it_comes(EffectKind::Tremolo)
    }),
];

/// Frames between two dumped frames. A prime, so the dump does not stay in
/// step with a waveform or with the 64-frame block.
const STRIDE: usize = 251;

/// Largest accepted difference of a dumped sample (full scale is 1.0): about
/// eight `f32` steps just below 1.0 and -120 dBFS, room for libm rounding and
/// far below any audible or intended change.
const TOLERANCE: f32 = 1e-6;

/// Length of a preset scene, in engine blocks (about 1.5 s).
const PRESET_BLOCKS: usize = 1100;

/// Interleaved stereo samples.
struct Audio(Vec<f32>);

impl Audio {
    fn peak(&self) -> f32 {
        self.0.iter().fold(0.0f32, |m, x| m.max(x.abs()))
    }

    /// 64-bit FNV-1a over the little-endian bytes of every sample.
    fn hash(&self) -> u64 {
        self.0
            .iter()
            .flat_map(|x| x.to_bits().to_le_bytes())
            .fold(0xcbf2_9ce4_8422_2325, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            })
    }

    /// Every [`STRIDE`]th frame.
    fn decimate(&self) -> Self {
        let frames = self.0.as_chunks::<2>().0;
        Self(frames.iter().step_by(STRIDE).flatten().copied().collect())
    }
}

struct Scene {
    name: String,
    audio: Audio,
}

impl Scene {
    /// A line about the samples of this (decimated) scene that are outside
    /// the tolerance of `want`, if any.
    fn mismatch(&self, want: &Audio) -> Option<String> {
        // Written so that a NaN counts as a difference.
        let differs = |(a, b): (&f32, &f32)| !matches!((a - b).abs(), d if d <= TOLERANCE);
        let (got, want) = (&self.audio.0, &want.0);
        let count = got.iter().zip(want).filter(|&p| differs(p)).count();
        let first = got.iter().zip(want).position(differs)?;
        let worst = got
            .iter()
            .zip(want)
            .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()));
        Some(format!(
            "{}: {count} of {} dumped samples differ, first at frame {} ({} != {}), worst {worst:e}",
            self.name,
            want.len(),
            first / 2 * STRIDE,
            got[first],
            want[first],
        ))
    }
}

/// One step of a preset script.
#[derive(Clone, Copy)]
enum Step {
    /// Pitch and velocity.
    On(u8, u8),
    Off(u8),
    /// A synth parameter and its new value.
    Knob(u16, f32),
}

impl Step {
    fn command(self) -> Command {
        match self {
            Self::On(pitch, vel) => Command::NoteOn {
                track: 0,
                pitch,
                vel,
            },
            Self::Off(pitch) => Command::NoteOff { track: 0, pitch },
            Self::Knob(param, value) => Command::SetParam {
                id: ParamId::synth(0, param),
                value,
            },
        }
    }
}

/// `(block, step)` in block order: overlapping notes at several velocities and
/// knob turns (filter, noise, drive) while they sound.
const PRESET_SCRIPT: [(usize, Step); 14] = [
    (0, Step::On(36, 127)),
    (100, Step::On(64, 40)),
    (200, Step::On(55, 90)),
    (300, Step::Knob(synth::FILTER_CUTOFF_HZ, 900.0)),
    (300, Step::Knob(synth::NOISE_LEVEL, 0.2)),
    (300, Step::Knob(synth::FILTER_DRIVE, 0.6)),
    (400, Step::Knob(synth::FILTER_RESONANCE, 0.7)),
    (450, Step::Off(64)),
    (450, Step::Off(55)),
    (500, Step::Off(36)),
    (550, Step::On(72, 1)),
    (600, Step::On(43, 100)),
    (700, Step::Off(72)),
    (700, Step::Off(43)),
];

fn render_preset(patch: &PatchSpec, rate: SampleRate) -> Audio {
    let config = EngineConfig {
        sample_rate: rate.0,
    };
    let (mut engine, mut handle) = Engine::with_patch(config, compile_patch(patch));
    let mut script = PRESET_SCRIPT.into_iter().peekable();
    let mut audio = vec![0.0f32; PRESET_BLOCKS * BLOCK_FRAMES * 2];
    for (block, out) in audio.chunks_mut(BLOCK_FRAMES * 2).enumerate() {
        while let Some((_, step)) = script.next_if(|(at, _)| *at == block) {
            handle.send(step.command()).expect("the queue has room");
        }
        engine.process(out);
        handle.collect_garbage();
    }
    assert!(script.next().is_none(), "every command was sent");
    Audio(audio)
}

/// The first two bars of the demo song.
fn render_demo(rate: SampleRate) -> Audio {
    let mut project = demo_song();
    project.loop_region = Some(LoopRegion {
        start: 0,
        end: 2 * 4 * PPQ,
    });
    render_loop(&project, rate)
}

fn insert(kind: EffectKind, params: &[(&str, f32)]) -> InsertModel {
    InsertModel {
        kind,
        params: params.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
        ..InsertModel::default()
    }
}

/// The factory snare as it was when [`kit_song`] was pinned: the preset has
/// changed since, the scene has not.
const OLD_SNARE: &str = include_str!("fixtures/snare_old.ron");

/// One bar of the factory drum kit, with the [`OLD_SNARE`]: the snare's channel has a compressor and
/// sends to a return with a reverb.
fn kit_song() -> Project {
    let mut project = drum_project(kit_drums());
    // Kick and snare on the beats, closed hi-hats between them.
    let hits = [
        (0, 60),
        (1, 64),
        (2, 62),
        (3, 64),
        (4, 60),
        (5, 64),
        (6, 62),
        (7, 62),
    ];
    let notes = (1..)
        .zip(hits)
        .map(|(id, (eighth, pitch))| Note {
            id: NoteId(id),
            start: eighth * PPQ / 2,
            length: PPQ / 4,
            pitch,
            velocity: 110,
        })
        .collect();
    project.patterns.push(Pattern {
        id: PatternId(200),
        notes,
        ..Pattern::default()
    });
    project.tracks[0].clips.push(Clip {
        id: ClipId(9),
        pattern: PatternId(200),
        length: 4 * PPQ,
        ..Clip::default()
    });
    project.loop_region = Some(LoopRegion {
        start: 0,
        end: 4 * PPQ,
    });
    let PadSource::Patch(snare) = project.drum_kits[0].pads[1].source;
    let patch = project.patches.iter_mut().find(|p| p.id == snare);
    *patch.expect("the snare pad's patch") = PatchSpec {
        id: snare,
        ..preset_from_ron(OLD_SNARE).expect("the old snare loads")
    };
    let compressor = insert(
        EffectKind::Compressor,
        &[("threshold_db", -30.0), ("ratio", 6.0)],
    );
    let channel = StripModel {
        inserts: vec![compressor],
        sends: vec![SendModel {
            to: ReturnId(300),
            level_db: -6.0,
            pre_fader: false,
        }],
        ..StripModel::default()
    };
    project.channels.insert(snare, channel);
    project.mixer.returns.push(ReturnModel {
        id: ReturnId(300),
        strip: StripModel {
            inserts: vec![insert(EffectKind::Reverb, &[("mix", 1.0)])],
            ..StripModel::default()
        },
        ..ReturnModel::default()
    });
    project
}

/// Calculates the crash buffers of both rates once and keeps them for the whole
/// test binary: every kit render has a crash.
fn hold_crash_banks() {
    static BANKS: LazyLock<[Arc<CrashBank>; 2]> =
        LazyLock::new(|| SAMPLE_RATES.map(|sr| engine::crash::prepare_blocking(sr.0)));
    LazyLock::force(&BANKS);
}

/// The loop of `project` without a tail, through the export path.
fn render_loop(project: &Project, rate: SampleRate) -> Audio {
    hold_crash_banks();
    let options = RenderOptions {
        sample_rate: rate.0,
        range: RenderRange::Loop,
        max_tail_s: 0.0,
        ..RenderOptions::default()
    };
    let mut sink = VecSink::default();
    render_project(project, &options, &mut sink, None).expect("the loop renders");
    Audio(sink.samples)
}

/// `render` at both sample rates.
fn at_both_rates(name: &str, render: impl Fn(SampleRate) -> Audio) -> [Scene; 2] {
    SAMPLE_RATES.map(|sr| Scene {
        name: format!("{name} @ {}", sr.0),
        audio: render(sr),
    })
}

fn old_song(text: &str) -> Project {
    project_from_ron(text).expect("an old file loads")
}

fn factory_preset<'a>(factory: &'a [PatchSpec], name: &str) -> &'a PatchSpec {
    let preset = factory.iter().find(|p| p.name == name);
    preset.expect("a factory preset")
}

fn scenes() -> Vec<Scene> {
    let factory = presets::factory();
    let mut scenes = Vec::new();
    for name in PRESETS {
        let patch = factory_preset(&factory, name);
        scenes.extend(SAMPLE_RATES.map(|sr| Scene {
            name: format!("{name} @ {}", sr.0),
            audio: render_preset(patch, sr),
        }));
    }
    scenes.extend(SAMPLE_RATES.map(|sr| Scene {
        name: format!("demo song @ {}", sr.0),
        audio: render_demo(sr),
    }));
    // Scenes are only ever appended: the dump holds them in this order.
    scenes.extend(SAMPLE_RATES.map(|sr| Scene {
        name: format!("kit with channel and return @ {}", sr.0),
        audio: render_loop(&kit_song(), sr),
    }));
    for (name, text) in OLD_SONGS {
        let song = old_song(text);
        scenes.extend(at_both_rates(name, |sr| render_loop(&song, sr)));
    }
    for (name, patch) in EXTRA_PATCHES {
        let patch = patch();
        scenes.extend(at_both_rates(name, |sr| render_preset(&patch, sr)));
    }
    let split = golden::events_inside_blocks();
    scenes.extend(at_both_rates("events inside blocks", |sr| {
        render_loop(&split, sr)
    }));
    let one_voice = golden::tremolo_on_one_voice();
    scenes.extend(at_both_rates("tremolo on one voice", |sr| {
        render_preset(&one_voice, sr)
    }));
    let slots = golden::mod_slots();
    scenes.extend(at_both_rates("mod slots", |sr| render_preset(&slots, sr)));
    let synced = golden::synced_lfos();
    scenes.extend(at_both_rates("synced LFOs", |sr| render_loop(&synced, sr)));
    let unison = golden::unison();
    scenes.extend(at_both_rates("unison", |sr| render_preset(&unison, sr)));
    let ride = factory_preset(&factory, "Ride");
    scenes.extend(at_both_rates("ride", |sr| render_preset(ride, sr)));
    let songs = DRIVE_SONGS.into_iter().chain(PEDAL_SONGS).chain(AMP_SONGS);
    for (name, song) in songs
        .chain(GUITAR_SONGS)
        .chain(MODULATION_SONGS)
        .chain(STRING_SONGS)
    {
        let song = song();
        scenes.extend(at_both_rates(name, |sr| render_loop(&song, sr)));
    }
    let snare = factory_preset(&factory, "Snare");
    scenes.extend(at_both_rates("snare", |sr| render_preset(snare, sr)));
    let crash = golden::crash_hits();
    scenes.extend(at_both_rates("crash", |sr| render_loop(&crash, sr)));
    for scene in &scenes {
        let peak = scene.audio.peak();
        assert!(peak > 0.05, "{} is silent: peak {peak}", scene.name);
    }
    scenes
}

fn bless() -> bool {
    std::env::var_os("SYNTH_BLESS_GOLDEN").is_some()
}

fn dump_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/golden_render.f32le")
}

fn read_dump() -> Audio {
    let bytes = std::fs::read(dump_path()).expect("the golden dump is checked in");
    let (samples, rest) = bytes.as_chunks::<4>();
    assert!(rest.is_empty(), "the golden dump is truncated");
    Audio(samples.iter().map(|b| f32::from_le_bytes(*b)).collect())
}

#[test]
fn the_kit_scene_reaches_the_channel_and_the_return() {
    let rate = SAMPLE_RATES[1];
    let whole = render_loop(&kit_song(), rate).0;
    let mut dry_channel = kit_song();
    dry_channel
        .channels
        .values_mut()
        .for_each(|c| c.inserts.clear());
    assert!(whole != render_loop(&dry_channel, rate).0, "the compressor");
    let mut no_return = kit_song();
    no_return.mixer.returns[0].strip.inserts.clear();
    assert!(whole != render_loop(&no_return, rate).0, "the reverb");
    let mut no_send = kit_song();
    no_send.channels.values_mut().for_each(|c| c.sends.clear());
    assert!(whole != render_loop(&no_send, rate).0, "the send");
}

#[test]
fn the_split_scene_has_its_notes_inside_blocks() {
    let project = golden::events_inside_blocks();
    for rate in SAMPLE_RATES {
        let score = compile_all(&project, rate.0);
        let track = score.tracks[0].as_ref().expect("the track has a score");
        let inside = |tick| frame_of(tick, &score.tempo) % BLOCK_FRAMES as i64 != 0;
        assert!(track.events.iter().all(|e| inside(e.tick)));
    }
}

#[test]
fn the_drive_scene_turns_back_inside_a_fade() {
    let project = golden::drive_switch();
    let (there, back) = golden::DRIVE_TURN_BACK;
    for SampleRate(sr) in SAMPLE_RATES {
        let tempo = compile_all(&project, sr).tempo;
        let apart = frame_of(back, &tempo) - frame_of(there, &tempo);
        // The lane is read once a block, so the change back may come a block
        // late and must still be inside the 5 ms.
        let (block, fade) = (BLOCK_FRAMES as i64, i64::from(sr / 200));
        assert!((block..fade - block).contains(&apart), "{sr}: {apart}");
    }
}

#[test]
fn decimated_dump_is_within_tolerance() {
    let dumps: Vec<Scene> = scenes()
        .into_iter()
        .map(|s| Scene {
            audio: s.audio.decimate(),
            ..s
        })
        .collect();
    if bless() {
        let bytes: Vec<u8> = dumps
            .iter()
            .flat_map(|s| &s.audio.0)
            .flat_map(|x| x.to_le_bytes())
            .collect();
        std::fs::write(dump_path(), bytes).expect("the golden dump is writable");
        return;
    }
    let pinned = read_dump();
    let total: usize = dumps.iter().map(|s| s.audio.0.len()).sum();
    assert_eq!(total, pinned.0.len(), "the scenes changed length");
    let mut rest = pinned.0.as_slice();
    let mut report = String::new();
    for scene in &dumps {
        let (want, tail) = rest.split_at(scene.audio.0.len());
        rest = tail;
        if let Some(line) = scene.mismatch(&Audio(want.to_vec())) {
            writeln!(report, "{line}").expect("writing to a String");
        }
    }
    assert!(report.is_empty(), "the audio changed:\n{report}");
}

#[test]
#[ignore = "exact bits depend on the platform libm: cargo test -p engine --test golden_render -- --ignored"]
fn sample_bits_match_the_pinned_hashes() {
    let got: Vec<(String, u64)> = scenes()
        .into_iter()
        .map(|s| (s.name, s.audio.hash()))
        .collect();
    if bless() {
        for (name, h) in &got {
            println!("    (\"{name}\", {h:#018x}),");
        }
        return;
    }
    let show = |name: &str, h: u64| format!("{name}: {h:#018x}");
    let got: Vec<String> = got.iter().map(|(name, h)| show(name, *h)).collect();
    let want: Vec<String> = HASHES.iter().map(|&(name, h)| show(name, h)).collect();
    assert_eq!(got, want, "the sample bits changed");
}
