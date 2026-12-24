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

use common::rig::{drum_project, kit_drums};
use engine::build::SampleRate;
use engine::offline::{RenderOptions, RenderRange, VecSink, render_project};
use engine::synth::compile_patch;
use engine::{BLOCK_FRAMES, Command, Engine, EngineConfig};
use project::demo::demo_song;
use project::ids::{ClipId, NoteId, ParamId, PatternId, ReturnId, synth};
use project::model::{
    Clip, EffectKind, InsertModel, LoopRegion, Note, PadSource, Pattern, Project, ReturnModel,
    SendModel, StripModel,
};
use project::patch::{PatchSpec, presets};
use project::timing::PPQ;

const SAMPLE_RATES: [SampleRate; 2] = [SampleRate(44_100), SampleRate(48_000)];

/// The presets that existed before M13, by name: later presets may be added.
const PRESETS: [&str; 3] = ["Sub Pluck Bass", "Saw Lead", "Warm Pad"];

/// Hash of every sample's bits, in the order of [`scenes`].
const HASHES: [(&str, u64); 10] = [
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

/// One bar of the factory drum kit: the snare's channel has a compressor and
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

/// The loop of `project` without a tail, through the export path.
fn render_loop(project: &Project, rate: SampleRate) -> Audio {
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

fn scenes() -> Vec<Scene> {
    let factory = presets::factory();
    let mut scenes = Vec::new();
    for name in PRESETS {
        let patch = factory
            .iter()
            .find(|p| p.name == name)
            .expect("a factory preset");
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
