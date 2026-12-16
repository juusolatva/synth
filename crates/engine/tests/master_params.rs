//! Master `SetParam` handling and `SetRouting` retirement (stage 3a plumbing).

use engine::synth::SynthPatch;
use engine::{Command, Engine, EngineConfig, EngineHandle};
use project::ids::{ParamId, strip};

fn engine() -> (Engine, EngineHandle) {
    Engine::with_patch(
        EngineConfig {
            sample_rate: 48_000,
        },
        SynthPatch::sine(),
    )
}

fn master(h: &mut EngineHandle, param: u16, value: f32) {
    h.send(Command::SetParam {
        id: ParamId::master(param),
        value,
    })
    .unwrap();
}

/// Peak of the master after the note has settled, with `setup` applied first.
fn settled_peak(setup: impl FnOnce(&mut EngineHandle)) -> f32 {
    let (mut e, mut h) = engine();
    setup(&mut h);
    h.send(Command::NoteOn {
        track: 0,
        pitch: 69,
        vel: 127,
    })
    .unwrap();
    e.process(&mut vec![0.0; 2 * 24_000]);
    h.shared.take_master_peak();
    e.process(&mut vec![0.0; 2 * 4800]);
    h.shared.take_master_peak()
}

#[test]
fn a_nan_master_param_is_ignored() {
    let plain = settled_peak(|_| {});
    let nan = settled_peak(|h| {
        master(h, strip::FADER_DB, f32::NAN);
        master(h, strip::LIMITER_CEILING_DB, f32::NAN);
        master(h, strip::LIMITER_RELEASE_MS, f32::NAN);
    });
    assert_eq!(nan, plain);
}

#[test]
fn the_limiter_ceiling_param_lowers_the_ceiling() {
    let peak = settled_peak(|h| {
        master(h, strip::FADER_DB, 6.0);
        master(h, strip::LIMITER_CEILING_DB, -12.0);
    });
    let ceiling = dsp::db::db_to_gain(-12.0);
    assert!(
        peak <= ceiling && peak > ceiling * 0.9,
        "{peak} vs {ceiling}"
    );
}

#[test]
fn a_routing_table_is_retired_through_the_garbage_queue() {
    let (mut e, mut h) = engine();
    h.send(Command::SetRouting(Box::default())).unwrap();
    h.send(Command::SetRouting(Box::default())).unwrap();
    e.process(&mut vec![0.0; 2 * 64]);
    assert_eq!((h.collect_garbage(), h.shared.leaked_garbage()), (2, 0));
}
