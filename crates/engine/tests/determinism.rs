//! Output must not depend on the device callback size (PLAN.md 2.2, 10).

mod common;

use common::SR;
use common::callbacks::{Input, SIZES, assert_size_invariant, render_on, render_script};
use engine::live::LiveNote;
use engine::synth::compile_patch;
use engine::{Command, Engine, EngineConfig, PatchSwap};
use project::ids::{ParamId, strip, synth};
use project::patch::{ModDest, ModSource, PatchSpec, SoundModel, presets};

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

/// Every mod slot in use, LFO 2 and the mod envelope moving, pink noise and
/// stereo unison, as `(parameter, value)`.
fn depth_values() -> Vec<(u16, f32)> {
    use project::ids::synth::{ModField, mod_slot};
    use project::patch::{LfoSync, ModDest, ModSource};
    let mut v = vec![
        (synth::NOISE_KIND, 1.0),
        (synth::NOISE_LEVEL, 0.2),
        (synth::LFO2_WAVE, 4.0),
        (synth::LFO2_RATE_HZ, 11.0),
        (synth::LFO2_RETRIGGER, 1.0),
        (synth::LFO2_FADE_S, 0.2),
        (synth::MOD_ATTACK_S, 0.3),
        (synth::MOD_DECAY_S, 0.5),
        // LFO 1 is locked while the song plays, LFO 2 restarts with its notes.
        (synth::LFO_SYNC, LfoSync::N1_8 as u8 as f32),
        (synth::LFO2_SYNC, LfoSync::N1_16T as u8 as f32),
        (synth::osc(0, synth::OSC_UNISON), 5.0),
        (synth::osc(2, synth::OSC_UNISON), 8.0),
        (synth::osc(2, synth::OSC_UNI_DETUNE), 40.0),
        (synth::UNISON_SPREAD, 0.9),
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

/// [`script`] with the mod slots on: some are switched off and on again, one
/// is changed and so are the unison copies while notes sound.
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
    let copies = synth::osc(0, synth::OSC_UNISON);
    v.push((210, synth_param(copies, 1.0)));
    v.push((270, synth_param(copies, 7.0)));
    v.sort_by_key(|(block, _)| *block);
    v
}

#[test]
fn identical_output_for_any_callback_size_with_the_mod_slots() {
    assert_size_invariant(0.05, |sizes| {
        render_script(sizes, Vec::new(), depth_script())
    });
}

/// Both LFOs locked to a song that loops, changes its tempo and is counted in.
#[test]
fn identical_output_for_any_callback_size_with_locked_lfos() {
    use common::{BEAT, song_a, song_b};
    use engine::TransportCmd::{PlayAfter, Seek, Stop};
    let render = |sizes: &[usize]| {
        let locked = [(synth::LFO_RETRIGGER, 0.0), (synth::LFO2_RETRIGGER, 0.0)];
        let upfront = depth_values()
            .into_iter()
            .chain(locked)
            .map(|(id, value)| synth_param(id, value))
            .chain([
                Command::SetScore(song_a()),
                // Just before the end of the loop.
                Command::Transport(Seek(8 * BEAT - 100)),
                Command::Transport(PlayAfter(BEAT / 4)),
            ])
            .collect();
        let swaps = vec![
            (300, Command::SetScore(song_b())),
            (500, Command::SetScore(song_a())),
            (650, Command::Transport(Stop)),
            (660, note_on(60, 100)),
        ];
        render_script(sizes, upfront, swaps)
    };
    assert_size_invariant(0.05, render);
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

fn string_patch() -> PatchSwap {
    let mut patch = compile_patch(&PatchSpec {
        model: SoundModel::String,
        ..PatchSpec::default()
    });
    patch.glide_s = 0.02;
    patch.lfo.rate_hz = 6.0;
    patch.lfo.fade_s = 0.2;
    patch.routing.lfo_to_pitch_semis = 0.4;
    patch.noise_level = 0.05;
    patch.mods.0[0] = project::patch::ModSlot {
        from: ModSource::Lfo2,
        to: ModDest::Pitch,
        amount: 0.05,
        ..project::patch::ModSlot::default()
    };
    patch.string.ring = 0.8;
    patch.string.voice.feedback = 1.0;
    patch.string.voice.unevenness = 1.0;
    PatchSwap { track: 0, patch }
}

fn set_string_patch() -> Command {
    Command::SetPatch(Box::new(string_patch()))
}

/// Repeats of one note, a change of source under held notes, steals, and mono
/// with and without legato.
fn string_script() -> Vec<(usize, Command)> {
    let mut script: Vec<(usize, Command)> = vec![
        (0, note_on(40, 110)),
        (20, note_on(52, 90)),
        (40, note_on(52, 100)),
        (41, note_on(52, 100)),
        (100, set_factory_patch(0)),
        (120, note_on(52, 100)),
        (140, set_string_patch()),
        (150, note_on(52, 80)),
        (160, synth_param(synth::STRING_MUTE, 0.5)),
    ];
    script.extend((0..18).map(|k| (200, note_on(45 + 2 * k, 70 + k))));
    script.extend([
        (500, synth_param(synth::VOICES, 1.0)),
        (501, note_on(45, 100)),
        (520, note_on(57, 100)),
        (540, synth_param(synth::LEGATO, 1.0)),
        (560, note_on(64, 100)),
        (
            600,
            Command::NoteOff {
                track: 0,
                pitch: 64,
            },
        ),
        (700, Command::Panic),
        (705, note_on(45, 100)),
    ]);
    script
}

#[test]
fn identical_output_for_any_callback_size_with_a_string() {
    assert_size_invariant(0.05, |sizes| {
        render_script(sizes, vec![set_string_patch()], string_script())
    });
}

/// Strings held through the whole rise of their feedback, which starts 0.6 s
/// after a pick and takes 1.3 s, then one released and one picked again. At
/// this sample rate the render lasts 2.3 s.
fn held_strings(sizes: &[usize], feedback: f32) -> Vec<f32> {
    let pair = Engine::new(EngineConfig {
        sample_rate: 22_050,
    });
    let mut swap = string_patch();
    swap.patch.string.voice.feedback = feedback;
    let release = Command::NoteOff {
        track: 0,
        pitch: 40,
    };
    let script = vec![
        (0, note_on(40, 110)),
        (10, note_on(52, 90)),
        (700, release),
        (740, note_on(52, 100)),
    ];
    render_on(pair, sizes, vec![Command::SetPatch(Box::new(swap))], script)
}

#[test]
fn a_string_feeding_back_is_callback_size_invariant() {
    assert_ne!(
        held_strings(SIZES[0], 1.0),
        held_strings(SIZES[0], 0.0),
        "the feedback is heard"
    );
    assert_size_invariant(0.05, |sizes| held_strings(sizes, 1.0));
}

#[test]
fn a_drum_kit_with_a_string_pad_is_callback_size_invariant() {
    let setup = || {
        use common::rig::{Pad, pad_patch_cmd};
        let mut v = vec![common::rig::kit_cmd()];
        v.extend([0, 4].map(|pad| pad_patch_cmd(Pad(pad), string_patch().patch)));
        v
    };
    assert_kit_invariant(setup, drum_script);
}
