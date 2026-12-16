//! Transport, instruments and engine construction with the mixer.

mod common;

use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};

use common::mixer_util::*;
use common::rig::*;
use engine::mixer::StripRef;
use engine::synth::SynthPatch;
use engine::{Command, EngineHandle, NoteEvent, TransportCmd};
use project::ids::{ParamId, strip};
use project::model::PanLaw;

fn recording(track: u8) -> (Command, Arc<Mutex<Vec<NoteEvent>>>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let cmd = instrument_cmd(
        track,
        RecordingInstrument {
            log: Arc::clone(&log),
        },
    );
    (cmd, log)
}

fn count_all_off(log: &Arc<Mutex<Vec<NoteEvent>>>) -> usize {
    log.lock()
        .unwrap()
        .iter()
        .filter(|e| **e == NoteEvent::AllOff)
        .count()
}

fn transport(cmd: TransportCmd) -> Command {
    Command::Transport(cmd)
}

#[test]
fn halt_and_seek_release_every_track() {
    let (mut e, mut h) = bare();
    let (r0, log0) = recording(0);
    let (r1, log1) = recording(1);
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(0), &neutral()),
            r0,
            strip_cmd(StripRef::Track(1), &neutral()),
            r1,
        ],
    );
    let notes = |h: &mut EngineHandle| {
        for t in 0..2 {
            h.send(Command::NoteOn {
                track: t,
                pitch: 60,
                vel: 100,
            })
            .unwrap();
        }
    };
    let steps = [
        vec![transport(TransportCmd::Stop)],
        vec![transport(TransportCmd::Pause)],
        vec![transport(TransportCmd::Seek(960))],
    ];
    for (i, step) in steps.into_iter().enumerate() {
        send(&mut h, vec![transport(TransportCmd::Play)]);
        notes(&mut h);
        render_blocks(&mut e, 2);
        send(&mut h, step);
        render_blocks(&mut e, 2);
        let want = i + 1;
        assert_eq!(
            (count_all_off(&log0), count_all_off(&log1)),
            (want, want),
            "step {i}"
        );
    }
}

#[test]
fn set_instrument_keeps_all_events_for_other_tracks() {
    let (mut e, mut h) = bare();
    let (r1, log1) = recording(1);
    let (r0, log0) = recording(0);
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Track(0), &neutral()),
            dc_cmd(0, 0.0),
            strip_cmd(StripRef::Track(1), &neutral()),
            r1,
        ],
    );
    render_blocks(&mut e, 1);
    send(
        &mut h,
        vec![
            Command::Panic,
            Command::NoteOn {
                track: 0,
                pitch: 60,
                vel: 100,
            },
            Command::NoteOn {
                track: 1,
                pitch: 62,
                vel: 100,
            },
            r0,
        ],
    );
    render_blocks(&mut e, 1);
    let seen1 = log1.lock().unwrap().clone();
    assert_eq!(
        seen1,
        [
            NoteEvent::AllOff,
            NoteEvent::On {
                pitch: 62,
                vel: 100
            }
        ]
    );
    assert!(
        log0.lock().unwrap().is_empty(),
        "the new instrument starts clean"
    );
}

#[test]
fn strip_without_instrument_does_not_replay_stale_input() {
    let calls = Arc::new(AtomicUsize::new(0));
    let (mut e, mut h) = bare();
    send_batch(&mut h, vec![strip_cmd(StripRef::Track(0), &neutral())]);
    send(&mut h, vec![dc_insert(StripRef::Track(0), 0, 0.1, &calls)]);
    let peak = measure(&mut e, &h).peak_l;
    assert!(
        (peak - 0.1).abs() < 1e-5,
        "the insert does not accumulate: {peak}"
    );
}

#[test]
fn repeated_renders_are_bit_identical() {
    let run = || {
        let (mut e, mut h) = bare();
        send_batch(
            &mut h,
            synth_track(
                SynthPatch::default(),
                &with_send(SendSpec {
                    slot: 0,
                    level_db: -6.0,
                    pre: true,
                }),
            ),
        );
        send_batch(&mut h, vec![strip_cmd(StripRef::Return(0), &neutral())]);
        send(
            &mut h,
            vec![
                note_on(60),
                note_on(67),
                Command::SetPanLaw(PanLaw::Minus3dB),
            ],
        );
        let mut out = render_blocks(&mut e, 100);
        send(
            &mut h,
            vec![
                track_param(ParamId::track_strip(0, strip::PAN), -0.7),
                mute(Slot(0)),
            ],
        );
        out.extend(render_blocks(&mut e, 100));
        out
    };
    assert_eq!(run(), run());
}

#[test]
fn engine_new_equals_a_bare_engine_with_the_same_strip_and_synth() {
    let play = |e: &mut engine::Engine, h: &mut EngineHandle| {
        send(h, vec![note_on(57), note_on(64)]);
        let mut out = render_blocks(e, 200);
        send(
            h,
            vec![Command::NoteOff {
                track: 0,
                pitch: 57,
            }],
        );
        out.extend(render_blocks(e, 200));
        out
    };
    let (mut a, mut ha) = engine::Engine::with_patch(
        engine::EngineConfig { sample_rate: SR },
        SynthPatch::default(),
    );
    let (mut b, mut hb) = bare();
    send_batch(&mut hb, synth_track(SynthPatch::default(), &neutral()));
    assert_eq!(play(&mut a, &mut ha), play(&mut b, &mut hb));
}

#[test]
fn engine_new_has_one_track_and_bare_has_none() {
    let (e, _h) = engine::Engine::new(engine::EngineConfig { sample_rate: SR });
    let s = e.mixer_state();
    assert_eq!(
        (
            s.tracks.iter().filter(|t| t.is_some()).count(),
            s.instruments.iter().filter(|t| t.is_some()).count()
        ),
        (1, 1)
    );
    let (e, _h) = bare();
    let s = e.mixer_state();
    assert!(s.tracks.iter().chain(&s.returns).all(Option::is_none));
    assert!(s.instruments.iter().all(Option::is_none));
}
