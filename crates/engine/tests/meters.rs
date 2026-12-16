//! Meter publication (PLAN.md 5.5, Done-when item 3 for the master slot): a
//! UI-rate reader sees the peak of every callback since its last read.

mod common;

use std::sync::mpsc::channel;

use common::*;
use engine::synth::SynthPatch;
use engine::{Command, Engine, EngineConfig, EngineHandle, MeterReading, TransportCmd};

fn engine() -> (Engine, EngineHandle) {
    Engine::with_patch(EngineConfig { sample_rate: SR }, SynthPatch::sine())
}

fn run(e: &mut Engine, frames: usize) -> Vec<f32> {
    let mut out = vec![0.0; 2 * frames];
    e.process(&mut out);
    out
}

fn left_peak(out: &[f32]) -> f32 {
    out.iter().step_by(2).fold(0.0, |m, x| m.max(x.abs()))
}

/// A 60 ms note at tick 0 (120 bpm), played from the start.
fn start_burst(h: &mut EngineHandle) {
    let score = raw_score(vec![(0, vec![ev(0, 69, 127, 120)])], None, 1);
    h.send(Command::SetScore(score)).unwrap();
    h.send(Command::Transport(TransportCmd::Play)).unwrap();
}

/// One callback of 0.5 s that holds the whole burst and ends in silence.
const BURST_CALLBACK: usize = 24_000;

fn tail_is_silent(out: &[f32]) -> bool {
    out[out.len() - 2 * 2000..].iter().all(|&x| x == 0.0)
}

#[test]
fn a_one_callback_peak_is_seen_by_a_ui_rate_reader() {
    let (mut e, mut h) = engine();
    start_burst(&mut h);
    let out = run(&mut e, BURST_CALLBACK);
    assert!(
        tail_is_silent(&out),
        "the burst has ended by the callback's end"
    );
    let burst = left_peak(&out);
    assert!(burst > 0.2, "{burst}");
    let first = h.shared.meters.master().take();
    assert_eq!(first.peak_l, burst, "the burst peak, not the final value");
    assert_eq!(h.shared.meters.master().take().peak_l, 0.0, "take resets");

    // Two callbacks between reads: the maximum of both.
    h.send(Command::NoteOn {
        track: 0,
        pitch: 69,
        vel: 127,
    })
    .unwrap();
    let loud = run(&mut e, 4096);
    h.send(Command::Panic).unwrap();
    let quiet = run(&mut e, 4096);
    let expected = left_peak(&loud).max(left_peak(&quiet));
    assert_eq!(h.shared.meters.master().take().peak_l, expected);
}

#[test]
fn a_callback_that_completes_no_block_publishes_nothing() {
    let (mut e, h) = engine();
    run(&mut e, 1); // renders block 0 and hands out its first frame
    let before = h.shared.meters.master().take();
    run(&mut e, 1); // served from the carry: no block finished
    let after = h.shared.meters.master().take();
    assert_eq!(
        (after.peak_l, after.rms_l, after.rms_r, after.clip_count),
        (0.0, before.rms_l, before.rms_r, before.clip_count)
    );
    assert!(after.rms_l.is_finite() && after.rms_r.is_finite());
    assert_eq!(
        after,
        MeterReading {
            rms_l: before.rms_l,
            rms_r: before.rms_r,
            ..MeterReading::default()
        }
    );
}

/// The engine thread runs a fixed callback sequence; the reader takes only
/// when told to.
#[test]
fn a_ui_rate_reader_thread_misses_no_peak() {
    let (mut e, mut h) = engine();
    start_burst(&mut h);
    let shared = h.shared.clone();
    let (done_tx, done_rx) = channel::<()>();
    let (go_tx, go_rx) = channel::<()>();
    let reader = std::thread::spawn(move || {
        let mut readings = Vec::new();
        for _ in 0..2 {
            done_rx.recv().unwrap();
            readings.push(shared.meters.master().take().peak_l);
            go_tx.send(()).unwrap();
        }
        readings
    });
    let burst = left_peak(&run(&mut e, BURST_CALLBACK));
    done_tx.send(()).unwrap(); // the reader takes after the loud callback
    go_rx.recv().unwrap();
    for _ in 0..10 {
        run(&mut e, 480); // ten quiet callbacks run before the next take
    }
    done_tx.send(()).unwrap();
    go_rx.recv().unwrap();
    let readings = reader.join().unwrap();
    let seen = readings.iter().copied().fold(0.0, f32::max);
    assert_eq!((seen, readings[0]), (burst, burst));
    assert_eq!(readings[1], 0.0);
}

#[test]
fn quiet_callbacks_before_the_next_take_do_not_hide_the_loud_one() {
    let (mut e, mut h) = engine();
    start_burst(&mut h);
    let burst = left_peak(&run(&mut e, BURST_CALLBACK));
    for _ in 0..10 {
        run(&mut e, 480); // the reader has not taken yet
    }
    assert_eq!(h.shared.meters.master().take().peak_l, burst);
    assert_eq!(h.shared.take_master_peak(), 0.0);
}

#[test]
fn master_clips_and_reduction_publish_with_the_peak() {
    let (mut e, mut h) = engine();
    h.send(Command::NoteOn {
        track: 0,
        pitch: 69,
        vel: 127,
    })
    .unwrap();
    run(&mut e, 4800);
    let r = h.shared.meters.master().take();
    assert_eq!(
        r.clip_count, 0,
        "the limiter keeps the output under full scale"
    );
    assert!(r.rms_l > 0.1 && r.rms_l <= r.peak_l, "{r:?}");
    assert_eq!(r.peak_l, r.peak_r, "a centred voice");
}

#[test]
fn track_and_return_meters_publish_once_per_callback() {
    use common::rig::{bare, dc_cmd, neutral, send_batch, strip_cmd};
    use engine::mixer::{StripInit, StripRef};

    let (mut e, mut h) = bare();
    let track = StripInit {
        fader_db: -6.0206,
        sends: vec![(0, 0.0, false)],
        ..neutral()
    };
    send_batch(
        &mut h,
        vec![
            strip_cmd(StripRef::Return(0), &neutral()),
            strip_cmd(StripRef::Track(0), &track),
            dc_cmd(0, 0.2),
        ],
    );
    run(&mut e, 4096);
    let read = |h: &EngineHandle| {
        (
            h.shared.meters.track(0).take(),
            h.shared.meters.return_(0).take(),
        )
    };
    let (t, r) = read(&h);
    for m in [t, r] {
        assert!(
            (m.peak_l - 0.1).abs() < 1e-4 && (m.rms_l - 0.1).abs() < 1e-4,
            "{m:?}"
        );
    }
    let (t, r) = read(&h);
    assert_eq!((t.peak_l, r.peak_l), (0.0, 0.0), "peaks are swapped out");
    assert!((t.rms_l - 0.1).abs() < 1e-4, "rms is the latest value");
    run(&mut e, 1); // renders one block (a new one starts here)
    read(&h);
    run(&mut e, 1); // served from the carry: renders nothing, touches nothing
    let (t, _) = read(&h);
    assert!((t.rms_l - 0.1).abs() < 1e-4 && t.peak_l == 0.0, "{t:?}");
}

#[test]
fn a_strip_over_full_scale_counts_clips() {
    use common::rig::{bare, dc_cmd, neutral, send_batch, strip_cmd};
    use engine::mixer::StripRef;

    let (mut e, mut h) = bare();
    send_batch(
        &mut h,
        vec![strip_cmd(StripRef::Track(0), &neutral()), dc_cmd(0, 1.5)],
    );
    run(&mut e, 64);
    let m = h.shared.meters.track(0).take();
    assert_eq!(
        m.clip_count,
        2 * 64,
        "every sample of both channels is over 1.0"
    );
    assert!(m.peak_l >= 1.5 && m.rms_l.is_finite());
}
