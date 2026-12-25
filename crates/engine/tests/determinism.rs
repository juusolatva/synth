//! Output must not depend on the device callback size (PLAN.md 2.2, 10).
//!
//! Commands are either queued before frame 0, or injected by the harness
//! exactly at an internal 64-frame block boundary: the harness splits a
//! callback at that boundary, pushes the command, then continues. This mirrors
//! a live command arriving between two blocks.

mod common;

use engine::live::{LiveNote, LiveProducer};
use engine::synth::compile_patch;
use engine::{BLOCK_FRAMES, Command, Engine, EngineConfig, EngineHandle, PatchSwap};
use project::ids::{ParamId, strip, synth};
use project::patch::presets;

const SR: u32 = 48_000;
const TOTAL_FRAMES: usize = 800 * BLOCK_FRAMES + 777;

fn fader(db: f32) -> Command {
    Command::SetParam {
        id: ParamId::master(strip::FADER_DB),
        value: db,
    }
}

fn synth_param(param: u16, value: f32) -> Command {
    Command::SetParam {
        id: ParamId::synth(0, param),
        value,
    }
}

/// A patch that uses the filter, filter envelope, LFO (S&H) on pitch, cutoff,
/// amp and pulse width, strong resonance and drive.
fn modulation_setup() -> Vec<Command> {
    [
        (synth::LFO_WAVE, 4.0),
        (synth::LFO_RATE_HZ, 9.0),
        (synth::LFO_RETRIGGER, 1.0),
        (synth::LFO_FADE_S, 0.15),
        (synth::LFO_TO_PITCH_SEMIS, 0.7),
        (synth::LFO_TO_CUTOFF_OCT, 2.5),
        (synth::LFO_TO_AMP, 0.4),
        (synth::LFO_TO_PW, 0.3),
        (synth::FILTER_RESONANCE, 0.9),
        (synth::FILTER_DRIVE, 0.5),
        (synth::FILTER_CUTOFF_HZ, 900.0),
        (synth::FILTER_ENV_OCT, 4.0),
        (synth::FILTER_DECAY_S, 0.6),
    ]
    .into_iter()
    .map(|(id, v)| synth_param(id, v))
    .collect()
}

/// A live swap to factory preset `index` (compiled when the script is built).
fn set_factory_patch(index: usize) -> Command {
    Command::SetPatch(Box::new(PatchSwap {
        track: 0,
        patch: compile_patch(&presets::factory()[index]),
    }))
}

fn note_on(pitch: u8, vel: u8) -> Command {
    Command::NoteOn {
        track: 0,
        pitch,
        vel,
    }
}

/// (block index, command), sorted by block. Covers the synth's stateful
/// paths: chords, stealing, noise (seeded), mono legato with glide, live
/// parameter ramps and panic.
fn script() -> Vec<(usize, Command)> {
    let mut chord: Vec<(usize, Command)> = (0..18)
        .map(|k| (520, note_on(36 + 2 * k, 70 + k)))
        .collect();
    chord.extend([
        (530, synth_param(synth::NOISE_LEVEL, 0.3)),
        (540, synth_param(synth::osc(0, synth::OSC_WAVE), 3.0)),
        (541, synth_param(synth::osc(0, synth::OSC_PULSE_WIDTH), 0.2)),
        (560, synth_param(synth::PAN, -0.4)),
        (580, synth_param(synth::VOICES, 1.0)),
        (580, synth_param(synth::LEGATO, 1.0)),
        (580, synth_param(synth::GLIDE_S, 0.03)),
        (590, note_on(48, 100)),
        (600, note_on(55, 100)),
        (640, note_on(60, 100)),
        (
            660,
            Command::NoteOff {
                track: 0,
                pitch: 60,
            },
        ),
        (
            680,
            Command::NoteOff {
                track: 0,
                pitch: 55,
            },
        ),
    ]);
    let mut v: Vec<(usize, Command)> = modulation_setup().into_iter().map(|c| (0, c)).collect();
    v.extend([
        (
            0,
            Command::NoteOn {
                track: 0,
                pitch: 69,
                vel: 127,
            },
        ),
        (37, fader(-6.0)),
        (
            100,
            Command::NoteOn {
                track: 0,
                pitch: 76,
                vel: 90,
            },
        ), // pitch change while sounding
        (150, fader(6.0)),
        (
            151,
            Command::NoteOn {
                track: 0,
                pitch: 76,
                vel: 127,
            },
        ),
        (300, fader(30.0)), // clamped to +6 dB: drives the limiter
        (
            400,
            Command::NoteOff {
                track: 0,
                pitch: 76,
            },
        ),
        (
            450,
            Command::NoteOn {
                track: 0,
                pitch: 60,
                vel: 64,
            },
        ),
        (450, fader(0.0)),
        // Live changes of the filter and LFO settings.
        (120, synth_param(synth::FILTER_CUTOFF_HZ, 300.0)),
        (180, synth_param(synth::LFO_WAVE, 0.0)),
        (210, synth_param(synth::FILTER_MODE, 2.0)),
        (240, synth_param(synth::FILTER_RESONANCE, 0.98)),
        (270, synth_param(synth::LFO_RETRIGGER, 0.0)),
        (320, synth_param(synth::FILTER_MODE, 0.0)),
        (350, synth_param(synth::LFO_WAVE, 4.0)),
        (360, synth_param(synth::FILTER_KEYTRACK, 1.0)),
        (420, synth_param(synth::FILTER_DRIVE, 1.0)),
        (440, synth_param(synth::FILTER_MODE, 3.0)),
        (460, synth_param(synth::FILTER_MODE, 0.0)),
    ]);
    v.sort_by_key(|(block, _)| *block); // stable: same-block order is kept
    v.extend(chord);
    v.push((700, Command::Panic));
    // Preset switches and back, mid-note and next to notes in the same block.
    v.extend([
        (710, set_factory_patch(2)),
        (710, note_on(57, 100)),
        (715, note_on(64, 100)),
        (730, set_factory_patch(0)),
        (730, note_on(52, 90)),
        (740, set_factory_patch(1)),
        (741, note_on(67, 100)),
        (760, set_factory_patch(2)),
        (761, set_factory_patch(1)),
        (770, Command::Panic),
        (775, set_factory_patch(0)),
        (776, note_on(60, 100)),
    ]);
    v
}

/// Commands that are all queued before frame 0. They all apply in block 0, so
/// the end state must still make sound (a trailing `Panic` would make the
/// whole render silent and the comparison meaningless).
fn upfront_script() -> Vec<Command> {
    let mut v = modulation_setup();
    v.extend([
        Command::NoteOn {
            track: 0,
            pitch: 69,
            vel: 127,
        },
        fader(6.0),
        Command::NoteOn {
            track: 0,
            pitch: 71,
            vel: 127,
        },
    ]);
    v
}

/// What the harness pushes at a block boundary.
enum Input {
    Command(Command),
    Live(LiveNote),
}

impl Input {
    fn push(self, handle: &mut EngineHandle, live: &mut LiveProducer) {
        match self {
            Self::Command(cmd) => handle.send(cmd).unwrap(),
            Self::Live(note) => live.push(note).unwrap(),
        }
    }
}

impl From<Command> for Input {
    fn from(cmd: Command) -> Self {
        Self::Command(cmd)
    }
}

/// Renders with a repeating pattern of callback sizes: `upfront` commands are
/// queued before frame 0, `injected` ones at their block boundary.
fn render_script(
    sizes: &[usize],
    upfront: Vec<Command>,
    injected: Vec<(usize, Command)>,
) -> Vec<f32> {
    let pair = Engine::new(EngineConfig { sample_rate: SR });
    render_on(pair, sizes, upfront, injected)
}

fn render_on<I: Into<Input>>(
    (mut engine, mut handle): (Engine, EngineHandle),
    sizes: &[usize],
    upfront: Vec<Command>,
    injected: Vec<(usize, I)>,
) -> Vec<f32> {
    let mut live = handle.take_live().expect("not taken yet");
    let mut pending = injected.into_iter().peekable();
    for cmd in upfront {
        handle.send(cmd).unwrap();
    }
    let mut out = vec![0.0f32; TOTAL_FRAMES * 2];
    let mut frame = 0;
    let mut size_iter = sizes.iter().cycle();
    while frame < TOTAL_FRAMES {
        // Inject every command due at this exact block boundary.
        while let Some((block, _)) = pending.peek() {
            if block * BLOCK_FRAMES == frame {
                let input: Input = pending.next().unwrap().1.into();
                input.push(&mut handle, &mut live);
            } else {
                break;
            }
        }
        let mut n = (*size_iter.next().unwrap()).min(TOTAL_FRAMES - frame);
        if let Some(&(block, _)) = pending.peek() {
            n = n.min(block * BLOCK_FRAMES - frame); // stop at the next injection point
        }
        engine.process(&mut out[frame * 2..(frame + n) * 2]);
        frame += n;
        handle.collect_garbage();
    }
    assert!(pending.next().is_none(), "every command was injected");
    out
}

fn render(sizes: &[usize], inject_at_blocks: bool) -> Vec<f32> {
    if inject_at_blocks {
        render_script(sizes, Vec::new(), script())
    } else {
        render_script(sizes, upfront_script(), Vec::new())
    }
}

/// A song playing: `SetScore` and `Play` up front, then seeks, score swaps
/// (a different song, then back) and a stop at block boundaries.
fn render_song(sizes: &[usize]) -> Vec<f32> {
    use common::{BEAT, song_a, song_b};
    use engine::TransportCmd::{Play, Seek, Stop};
    render_script(
        sizes,
        vec![Command::SetScore(song_a()), Command::Transport(Play)],
        vec![
            (150, Command::Transport(Seek(2 * BEAT))),
            (250, Command::SetScore(song_b())),
            (330, Command::Transport(Seek(BEAT / 2))),
            (400, Command::SetScore(song_a())),
            (480, Command::Transport(Seek(8 * BEAT - 100))), // just before the end of A's loop
            (700, Command::Transport(Stop)),
            (710, Command::Transport(Play)),
        ],
    )
}

const SIZES: [&[usize]; 6] = [
    &[64],
    &[1],
    &[17],
    &[512],
    &[1021],
    &[1, 300, 17, 64, 999, 5, 128, 2, 4096],
];

/// Renders with every callback-size pattern and asserts the output sounds
/// (peak above `min_peak`) and is bit-identical.
fn assert_size_invariant(min_peak: f32, render: impl Fn(&[usize]) -> Vec<f32>) {
    let reference = render(SIZES[0]);
    let peak = reference.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(peak > min_peak, "the mix makes sound, peak {peak}");
    for sizes in &SIZES[1..] {
        let out = render(sizes);
        let first_diff = reference
            .iter()
            .zip(&out)
            .position(|(a, b)| a.to_bits() != b.to_bits());
        assert_eq!(
            first_diff, None,
            "callback sizes {sizes:?} differ at sample {first_diff:?}"
        );
    }
}

#[test]
fn identical_output_for_any_callback_size_with_injected_commands() {
    assert_size_invariant(0.0, |sizes| render(sizes, true));
}

#[test]
fn identical_output_for_any_callback_size_with_commands_queued_up_front() {
    let reference = render(SIZES[0], false);
    assert!(
        reference.iter().any(|&x| x != 0.0),
        "the script makes sound"
    );
    for sizes in &SIZES[1..] {
        assert!(
            render(sizes, false) == reference,
            "callback sizes {sizes:?} differ"
        );
    }
}

#[test]
fn output_never_exceeds_the_ceiling() {
    let ceiling = dsp::db::db_to_gain(-1.0);
    let out = render(SIZES[0], true);
    let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(peak <= ceiling, "peak {peak}");
}

#[test]
fn identical_output_for_any_callback_size_with_a_score_playing() {
    assert_size_invariant(0.1, render_song);
}

/// Noise hits held for 30 ms before their decay, with a re-hit during the hold
/// and one during the decay, and a live hold change.
fn render_noise_hold(sizes: &[usize]) -> Vec<f32> {
    let upfront = [
        (synth::NOISE_LEVEL, 1.0),
        (synth::NOISE_ENV_DECAY_S, 0.05),
        (synth::NOISE_ENV_HOLD_S, 0.03),
    ]
    .map(|(id, v)| synth_param(id, v));
    render_script(
        sizes,
        upfront.into(),
        vec![
            (3, note_on(60, 127)),
            (10, note_on(60, 100)),
            (60, note_on(60, 127)),
            (70, synth_param(synth::NOISE_ENV_HOLD_S, 0.2)),
            (300, note_on(64, 127)),
        ],
    )
}

#[test]
fn identical_output_for_any_callback_size_with_a_noise_hold() {
    assert_size_invariant(0.0, render_noise_hold);
}

/// Noise hits with a 30 ms attack, with re-hits during an attack and during a
/// decay, and a live attack change while one runs.
fn render_noise_attack(sizes: &[usize]) -> Vec<f32> {
    let upfront = [
        (synth::NOISE_LEVEL, 1.0),
        (synth::NOISE_ENV_DECAY_S, 0.05),
        (synth::NOISE_ENV_ATTACK_S, 0.03),
    ]
    .map(|(id, v)| synth_param(id, v));
    render_script(
        sizes,
        upfront.into(),
        vec![
            (3, note_on(60, 127)),
            (10, note_on(60, 100)),
            (60, note_on(60, 127)),
            (65, synth_param(synth::NOISE_ENV_ATTACK_S, 0.2)),
            (300, note_on(64, 127)),
        ],
    )
}

#[test]
fn identical_output_for_any_callback_size_with_a_noise_attack() {
    assert_size_invariant(0.0, render_noise_attack);
}

/// A tone with pitch noise and no noise source, with a re-hit and live depth
/// and rate changes, off and on again.
fn render_pitch_noise(sizes: &[usize]) -> Vec<f32> {
    let upfront = [(synth::NOISE_FM_DEPTH, 0.2)].map(|(id, v)| synth_param(id, v));
    render_script(
        sizes,
        upfront.into(),
        vec![
            (3, note_on(60, 127)),
            (40, synth_param(synth::NOISE_FM_RATE_HZ, 2000.0)),
            (80, synth_param(synth::NOISE_FM_DEPTH, 0.0)),
            (120, synth_param(synth::NOISE_FM_DEPTH, 0.5)),
            (200, note_on(64, 127)),
        ],
    )
}

#[test]
fn identical_output_for_any_callback_size_with_pitch_noise() {
    assert_size_invariant(0.0, render_pitch_noise);
}

/// Four synth tracks (distinct presets), a return with an EQ and both send
/// kinds, a master EQ, a key-only track 3 that keys a `KeyedAdd` on track 0.
fn mixer_upfront() -> Vec<Command> {
    use common::rig::*;
    use engine::mixer::{
        StripInit,
        StripRef::{Master, Return, Track},
    };
    let presets = presets::factory();
    let eq = |strip, slot| {
        let model = project::model::InsertModel::default();
        Command::InsertEffect(engine::build::insert_swap(SR, strip, slot, &model))
    };
    let mut v = vec![
        Command::BatchBegin,
        strip_cmd(Return(0), &StripInit::default()),
        eq(Return(0), 0),
        eq(Master, 0),
    ];
    for t in 0..4u8 {
        let init = StripInit {
            fader_db: -3.0 * f32::from(t),
            pan: -0.6 + 0.4 * f32::from(t),
            sends: vec![(0, -9.0, t % 2 == 0)],
            ..StripInit::default()
        };
        let patch = compile_patch(&presets[usize::from(t) % presets.len()]);
        v.push(strip_cmd(Track(t), &init));
        v.push(instrument_cmd(
            t,
            engine::synth::SynthInstrument::new(SR as f32, patch),
        ));
    }
    v.push(keyed_insert(Track(0), 0));
    v.push(Command::SetRouting(mixer_table(true)));
    v.push(Command::SetPanLaw(project::model::PanLaw::Minus3dB));
    for (t, pitch) in [(0u8, 48u8), (1, 55), (2, 62), (3, 69)] {
        v.push(Command::NoteOn {
            track: t,
            pitch,
            vel: 100,
        });
    }
    v.push(Command::SetScore(common::song_a()));
    v.push(Command::Transport(engine::TransportCmd::Play));
    v.push(Command::BatchEnd);
    v
}

/// Track 3 keys track 0 (post fader); `key_only` hides track 3 from the mix.
fn mixer_table(key_only: bool) -> Box<project::routing::RoutingTable> {
    let mut t = common::rig::key_table(3, project::model::Tap::PostFader, 0, &[3, 0, 1, 2]);
    if key_only {
        t.outputs[3] = project::model::Output::None;
    }
    t
}

/// Solo, mute and insert commands of the script, up to the first routing swap.
fn mixer_script_inserts() -> Vec<(usize, Command)> {
    use common::rig::*;
    use engine::mixer::StripRef::Track;
    let solo = |t, on| Command::SetSolo {
        strip: Track(t),
        on,
    };
    let mute = |t, on| Command::SetMute {
        strip: Track(t),
        on,
    };
    let eq = |strip, slot| {
        let model = project::model::InsertModel::default();
        Command::InsertEffect(engine::build::insert_swap(SR, strip, slot, &model))
    };
    let bypass = |on: f32| Command::SetParam {
        id: ParamId::track_insert(1, 0, project::ids::insert::BYPASS),
        value: on,
    };
    vec![
        (50, solo(1, true)),
        (90, solo(1, false)),
        (100, mute(2, true)),
        (140, mute(2, false)),
        (150, eq(Track(1), 0)),
        (170, bypass(1.0)),
        (200, bypass(0.0)),
        (
            230,
            Command::MoveInsert {
                strip: Track(1),
                from: 0,
                to: 0,
            },
        ),
        (250, eq(Track(2), 0)),
        (260, eq(Track(2), 1)),
        (
            300,
            Command::MoveInsert {
                strip: Track(2),
                from: 0,
                to: 1,
            },
        ),
        (
            330,
            Command::RemoveInsert {
                strip: Track(2),
                slot: 0,
            },
        ),
        (360, Command::SetRouting(mixer_table(false))),
    ]
}

/// Pan law, strip, routing and parameter commands of the script.
fn mixer_script_strips() -> Vec<(usize, Command)> {
    use common::rig::*;
    use engine::mixer::StripRef::{Master, Return, Track};
    let solo = |t, on| Command::SetSolo {
        strip: Track(t),
        on,
    };
    let mute = |t, on| Command::SetMute {
        strip: Track(t),
        on,
    };
    let eq = |strip, slot| {
        let model = project::model::InsertModel::default();
        Command::InsertEffect(engine::build::insert_swap(SR, strip, slot, &model))
    };
    vec![
        (400, Command::SetPanLaw(project::model::PanLaw::Minus6dB)),
        (
            430,
            strip_cmd(
                Track(1),
                &engine::mixer::StripInit {
                    fader_db: -8.0,
                    ..Default::default()
                },
            ),
        ),
        (450, Command::SetRouting(mixer_table(true))),
        (480, mute(3, true)),
        (
            520,
            Command::SetParam {
                id: ParamId::return_strip(0, strip::FADER_DB),
                value: -4.0,
            },
        ),
        (540, Command::RemoveStrip(Track(2))),
        (
            560,
            Command::SetSoloSafe {
                strip: Return(0),
                on: false,
            },
        ),
        (600, solo(0, true)),
        (
            650,
            Command::SetParam {
                id: ParamId::master_insert(0, 0),
                value: 90.0,
            },
        ),
        (700, eq(Master, 1)),
    ]
}

/// Mixer commands injected at block boundaries.
fn mixer_script() -> Vec<(usize, Command)> {
    let mut script = mixer_script_inserts();
    script.extend(mixer_script_strips());
    script
}

#[test]
fn multi_track_mixer_is_callback_size_invariant() {
    let render = |sizes: &[usize]| {
        let pair = Engine::bare(EngineConfig { sample_rate: SR });
        render_on(pair, sizes, mixer_upfront(), mixer_script())
    };
    assert_size_invariant(0.05, render);
}

/// A ghost kick (key-only track 3) keys a compressor on the bass (track 0);
/// the bass also has an EQ, a delay and a drive; two pads send to a reverb
/// return. All real effects.
fn effects_upfront() -> Vec<Command> {
    use common::rig::*;
    use engine::mixer::{
        StripInit,
        StripRef::{Return, Track},
    };
    use project::model::EffectKind::{Compressor, Delay, Drive, Eq, Reverb};
    let presets = presets::factory();
    let comp = [
        ("threshold_db", -30.0),
        ("ratio", 6.0),
        ("release_ms", 80.0),
    ];
    let mut v = vec![
        Command::BatchBegin,
        strip_cmd(Return(0), &StripInit::default()),
        real_insert(Return(0), 0, Reverb, &[("wet", 1.0), ("dry", 0.0)]),
    ];
    for t in 0..4u8 {
        let init = StripInit {
            sends: vec![(0, -9.0, false)],
            ..StripInit::default()
        };
        let patch = compile_patch(&presets[usize::from(t) % presets.len()]);
        v.push(strip_cmd(Track(t), &init));
        let synth = engine::synth::SynthInstrument::new(SR as f32, patch);
        v.push(instrument_cmd(t, synth));
        v.push(Command::NoteOn {
            track: t,
            pitch: 40 + 9 * t,
            vel: 105,
        });
    }
    v.extend([
        real_insert(Track(0), 0, Compressor, &comp),
        real_insert(Track(0), 1, Eq, &[]),
        real_insert(Track(0), 2, Delay, &[("time_ms", 180.0), ("mix", 0.4)]),
        real_insert(Track(0), 3, Drive, &[("drive_db", 12.0)]),
        Command::SetRouting(mixer_table(true)),
        Command::SetScore(common::song_a()),
        Command::Transport(engine::TransportCmd::Play),
        Command::BatchEnd,
    ]);
    v
}

/// Live edits at block boundaries: delay time jumps (the slewed read), a
/// compressor key re-route (a reset), and bypass flips.
fn effects_script() -> Vec<(usize, Command)> {
    use project::ids::insert;
    let p = |insert, param, value| Command::SetParam {
        id: ParamId::track_insert(0, insert, param),
        value,
    };
    let mut table = common::rig::key_table(2, project::model::Tap::PreFader, 0, &[2, 0, 1, 3]);
    table.outputs[2] = project::model::Output::None;
    vec![
        (100, p(2, 0, 700.0)),
        (200, Command::SetRouting(table)),
        (300, p(2, 0, 25.0)),
        (400, p(3, insert::BYPASS, 1.0)),
        (500, p(3, insert::BYPASS, 0.0)),
        (600, Command::SetRouting(mixer_table(false))),
        (700, p(2, 1, 0.9)),
    ]
}

#[test]
fn callback_size_invariance_with_all_effects() {
    let render = |sizes: &[usize]| {
        let pair = Engine::bare(EngineConfig { sample_rate: SR });
        render_on(pair, sizes, effects_upfront(), effects_script())
    };
    assert_size_invariant(0.05, render);
}

/// A kit on slot 0 under the song, with live hits, chokes, pad changes and a
/// swap to a synth and back.
fn drum_script() -> Vec<(usize, Command)> {
    use common::rig::*;
    let factory = presets::factory();
    vec![
        (100, note_on(65, 110)), // open hi-hat,
        (130, note_on(64, 90)),  // choked by the closed one
        (131, note_on(64, 90)),
        (150, note_on(65, 100)), // both in one block
        (150, note_on(64, 100)),
        (200, pad_param_cmd(Pad(0), (synth::AMP_DECAY_S, 0.2))),
        (201, note_on(60, 127)),
        (220, pad_param_cmd(Pad(3), (synth::AMP_SUSTAIN, 0.5))),
        (260, pad_patch_cmd(Pad(1), compile_patch(&factory[0]))),
        (261, note_on(62, 100)),
        (400, preset_synth(1).0),
        (401, note_on(48, 100)),
        (500, kit_cmd()),
        (501, note_on(60, 100)),
        (600, note_on(65, 100)),
        (700, Command::Panic),
    ]
}

/// The song playing over what `setup` installs, with `injected` commands on
/// top: the same for any callback size.
fn assert_kit_invariant(setup: impl Fn() -> Vec<Command>, injected: fn() -> Vec<(usize, Command)>) {
    let render = |sizes: &[usize]| {
        let mut upfront = setup();
        upfront.extend([
            Command::SetScore(common::song_a()),
            Command::Transport(engine::TransportCmd::Play),
        ]);
        render_script(sizes, upfront, injected())
    };
    assert_size_invariant(0.05, render);
}

#[test]
fn a_drum_kit_is_callback_size_invariant() {
    assert_kit_invariant(|| vec![common::rig::kit_cmd()], drum_script);
}

/// The kit with a channel on every pad: a compressor, a delay, and sends to a
/// reverb return.
fn channel_project() -> project::model::Project {
    use project::ids::{ReturnId, Slot};
    use project::model::{EffectKind, InsertModel, ReturnModel, SendModel, StripModel};
    let effect = |kind| InsertModel {
        kind,
        ..InsertModel::default()
    };
    let mut p = common::rig::drum_project(common::rig::kit_drums());
    p.mixer.returns.push(ReturnModel {
        id: ReturnId(7),
        slot: Slot(0),
        strip: StripModel {
            inserts: vec![effect(EffectKind::Reverb)],
            ..StripModel::default()
        },
        ..ReturnModel::default()
    });
    let patches: Vec<_> = p.drum_kits[0].pads.iter().map(|pad| pad.patch()).collect();
    for (i, patch) in patches.into_iter().enumerate() {
        let channel = StripModel {
            pan: i as f32 * 0.4 - 0.8,
            inserts: vec![effect(EffectKind::Compressor), effect(EffectKind::Delay)],
            sends: vec![SendModel {
                to: ReturnId(7),
                level_db: -9.0,
                pre_fader: i % 2 == 0,
            }],
            ..StripModel::default()
        };
        p.channels.insert(patch, channel);
    }
    p
}

/// Pad channel edits on top of [`drum_script`]'s hits, swaps and panic.
fn channel_script() -> Vec<(usize, Command)> {
    use engine::mixer::StripRef;
    use project::ids::{Slot, strip};
    let pad = |sub| StripRef::Sub { track: 0, sub };
    let value = |sub: u8, param, value| Command::SetParam {
        id: ParamId::track_strip(0, param).for_sub(sub),
        value,
    };
    let channels = |p: &project::model::Project| {
        let snap = &p.mixer_snapshot().tracks[0];
        engine::build::channel_commands(Slot(0), &snap.channels, &snap.return_slots, SR)
    };
    let mut v = drum_script();
    v.extend([
        (140, value(1, strip::FADER_DB, -12.0)),
        (150, value(0, strip::PAN, 1.0)),
        (205, value(2, strip::SEND_LEVEL_DB_BASE, 0.0)),
        (210, value(3, strip::SEND_PRE_BASE, 1.0)),
        (
            230,
            Command::SetMute {
                strip: pad(1),
                on: true,
            },
        ),
        (
            265,
            Command::SetMute {
                strip: pad(1),
                on: false,
            },
        ),
        (
            270,
            Command::MoveInsert {
                strip: pad(1),
                from: 0,
                to: 1,
            },
        ),
        (
            300,
            Command::RemoveInsert {
                strip: pad(3),
                slot: 0,
            },
        ),
        (320, Command::RemoveStrip(pad(4))),
    ]);
    // The swaps dropped the channels.
    let again = channels(&channel_project());
    v.extend(again.into_iter().map(|c| (500, c)));
    v.sort_by_key(|(block, _)| *block);
    v
}

#[test]
fn a_drum_kit_with_channels_is_callback_size_invariant() {
    let setup = || engine::build::mixer_commands(&channel_project(), SR);
    assert_kit_invariant(setup, channel_script);
}

/// Keys from the live queue over the song of [`render_song`], mixed with
/// commands: some share pitches with the song, one is held over a loop wrap.
fn live_script() -> Vec<(usize, Input)> {
    use common::BEAT;
    use engine::TransportCmd::Seek;
    let key = |track, pitch, vel| Input::Live(LiveNote { track, pitch, vel });
    vec![
        (10, key(0, 60, 100)),
        (10, key(1, 36, 90)),
        (90, key(0, 64, 110)),
        (200, key(0, 60, 0)),
        (200, Input::from(note_on(72, 80))),
        (201, key(0, 72, 0)),
        (300, key(1, 36, 0)),
        (300, key(1, 43, 100)),
        (480, Input::from(Command::Transport(Seek(8 * BEAT - 100)))),
        (481, key(0, 60, 100)),
        (600, key(0, 60, 0)),
        (600, key(0, 64, 0)),
        (650, key(1, 43, 0)),
        (700, key(0, 67, 100)),
        (700, Input::from(Command::Panic)),
    ]
}

#[test]
fn identical_output_for_any_callback_size_with_live_notes() {
    let render = |sizes: &[usize]| {
        let upfront = vec![
            Command::SetInstrument(Box::new(engine::mixer::InstrumentSwap {
                track: 1,
                patch: None,
                instrument: Some(engine::mixer::InstrumentBox(Box::new(
                    engine::synth::SynthInstrument::new(SR as f32, Default::default()),
                ))),
            })),
            common::rig::strip_cmd(engine::mixer::StripRef::Track(1), &Default::default()),
            Command::SetScore(common::song_a()),
            Command::Transport(engine::TransportCmd::Play),
        ];
        let pair = Engine::new(EngineConfig { sample_rate: SR });
        render_on(pair, sizes, upfront, live_script())
    };
    assert_size_invariant(0.05, render);
}

/// Every mod slot in use, LFO 2 and the mod envelope moving and pink noise,
/// as `(parameter, value)`.
fn depth_values() -> Vec<(u16, f32)> {
    use project::ids::synth::{ModField, mod_slot};
    use project::patch::{ModDest, ModSource};
    let mut v = vec![
        (synth::NOISE_KIND, 1.0),
        (synth::NOISE_LEVEL, 0.2),
        (synth::LFO2_WAVE, 4.0),
        (synth::LFO2_RATE_HZ, 11.0),
        (synth::LFO2_RETRIGGER, 1.0),
        (synth::LFO2_FADE_S, 0.2),
        (synth::MOD_ATTACK_S, 0.3),
        (synth::MOD_DECAY_S, 0.5),
    ];
    let dests = [
        ModDest::Pitch,
        ModDest::Cutoff,
        ModDest::PulseWidth,
        ModDest::Osc3Level,
        ModDest::NoiseLevel,
        ModDest::Volume,
        ModDest::Pan,
        ModDest::Lfo2Rate,
    ];
    for (k, to) in (0..).zip(dests) {
        let from = ModSource::ALL[1 + usize::from(k) % 7];
        v.extend([
            (mod_slot(k, ModField::From), from as u8 as f32),
            (mod_slot(k, ModField::To), to as u8 as f32),
            (mod_slot(k, ModField::Amount), 0.3),
            (mod_slot(k, ModField::Via), f32::from(k % 2 * 5)),
        ]);
    }
    v
}

/// [`script`] with the mod slots on: some are switched off and on again and
/// one changed while notes sound.
fn depth_script() -> Vec<(usize, Command)> {
    use project::ids::synth::{ModField, mod_slot};
    let mut v: Vec<_> = depth_values()
        .into_iter()
        .map(|(id, value)| (0, synth_param(id, value)))
        .collect();
    v.extend(script());
    for k in 0..8 {
        v.push((200, synth_param(mod_slot(k, ModField::To), 0.0)));
        v.push((
            260,
            synth_param(mod_slot(k, ModField::To), 5.0 + f32::from(k)),
        ));
    }
    v.push((330, synth_param(mod_slot(0, ModField::Amount), -0.8)));
    v.sort_by_key(|(block, _)| *block);
    v
}

#[test]
fn identical_output_for_any_callback_size_with_the_mod_slots() {
    assert_size_invariant(0.05, |sizes| {
        render_script(sizes, Vec::new(), depth_script())
    });
}

#[test]
fn a_drum_kit_with_mod_slots_is_callback_size_invariant() {
    let setup = || {
        let mut v = vec![common::rig::kit_cmd()];
        for pad in 0..5 {
            v.extend(
                depth_values()
                    .into_iter()
                    .map(|p| common::rig::pad_param_cmd(common::rig::Pad(pad), p)),
            );
        }
        v
    };
    assert_kit_invariant(setup, drum_script);
}
