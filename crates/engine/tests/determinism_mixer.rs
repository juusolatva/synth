//! The mixer and the effects must not depend on the device callback size
//! either (PLAN.md 2.2, 10).

mod common;

use common::SR;
use common::callbacks::{assert_size_invariant, render_on};
use engine::synth::compile_patch;
use engine::{Command, Engine, EngineConfig};
use project::ids::{ParamId, strip};
use project::patch::presets;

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
/// the bass also has an EQ, a delay, a drive and a cabinet; two pads send to a reverb
/// return. All real effects.
fn effects_upfront() -> Vec<Command> {
    use common::rig::*;
    use engine::mixer::{
        StripInit,
        StripRef::{Return, Track},
    };
    use project::model::EffectKind::{Cabinet, Compressor, Delay, Drive, Eq, Reverb};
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
        real_insert(Track(0), 4, Cabinet, &[]),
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

/// Changes of the Drive's mode on track 0, to and from pedals, some of them
/// while the crossfade of the change before still runs (it takes about four
/// blocks).
fn pedal_script() -> Vec<(usize, Command)> {
    let mode = |block, value| {
        let id = ParamId::track_insert(0, 3, 0);
        (block, Command::SetParam { id, value })
    };
    let drive = |block, value| {
        let id = ParamId::track_insert(0, 3, 1);
        (block, Command::SetParam { id, value })
    };
    vec![
        mode(50, 2.0),
        mode(120, 3.0),
        mode(121, 4.0),
        mode(122, 1.0),
        mode(200, 0.0),
        mode(280, 4.0),
        mode(360, 2.0),
        mode(362, 4.0),
        mode(440, 1.0),
        mode(520, 3.0),
        drive(560, 36.0),
        mode(600, 5.0),
        drive(640, 3.0),
        drive(641, 30.0),
    ]
}

#[test]
fn callback_size_invariance_with_pedal_modes() {
    let render = |sizes: &[usize]| {
        let pair = Engine::bare(EngineConfig { sample_rate: SR });
        render_on(pair, sizes, effects_upfront(), pedal_script())
    };
    assert_size_invariant(0.05, render);
}

/// Changes of the Cabinet's type and knobs on track 0, some types asked for
/// while the crossfade of the one before still runs (it takes about 15
/// blocks).
const CABINET_SCRIPT: [(usize, u16, f32); 9] = [
    (50, 0, 3.0),
    (120, 0, 0.0),
    (123, 0, 2.0),
    (126, 0, 1.0),
    (200, 1, 1.0),
    (201, 0, 0.0),
    (280, 2, 6.0),
    (360, 3, 0.5),
    (440, 4, -12.0),
];

/// The render of `changes` of the Cabinet on track 0, the same in callbacks of
/// every size.
fn assert_cabinet_script_invariant(changes: &[(usize, u16, f32)]) {
    let render = |sizes: &[usize]| {
        let pair = Engine::bare(EngineConfig { sample_rate: SR });
        render_on(pair, sizes, effects_upfront(), on_the_cabinet(changes))
    };
    assert_size_invariant(0.05, render);
}

/// `(block, parameter, value)` changes of the Cabinet on track 0.
fn on_the_cabinet(changes: &[(usize, u16, f32)]) -> Vec<(usize, Command)> {
    changes
        .iter()
        .map(|&(block, param, value)| {
            let id = ParamId::track_insert(0, 4, param);
            (block, Command::SetParam { id, value })
        })
        .collect()
}

#[test]
fn callback_size_invariance_with_cabinet_changes() {
    assert_cabinet_script_invariant(&CABINET_SCRIPT);
}

/// Changes of the Cabinet's amp on track 0, some with a change of type and
/// some while a crossfade still runs.
const AMP_SCRIPT: [(usize, u16, f32); 9] = [
    (50, 5, 1.0),
    (120, 5, 2.0),
    (123, 5, 3.0),
    (126, 0, 3.0),
    (200, 5, 0.0),
    (280, 5, 3.0),
    (281, 0, 2.0),
    (360, 3, 0.5),
    (440, 5, 2.0),
];

#[test]
fn callback_size_invariance_with_amp_changes() {
    assert_cabinet_script_invariant(&AMP_SCRIPT);
}
