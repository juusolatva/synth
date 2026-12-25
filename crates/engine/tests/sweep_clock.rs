//! The sweep of the modulation effects against the transport (PLAN.md 5.3): a
//! synced one stands where the song does, whatever led there.

mod common;

use std::sync::{Arc, Mutex};

use common::callbacks::{SIZES, render_on};
use common::rig::stub_insert;
use common::{BAR, BEAT, SR, compile, pattern, project};
use dsp::{BLOCK, StereoBuf};
use engine::effects::sweep::{Sweep, cycles};
use engine::mixer::StripRef;
use engine::{Command, Effect, Engine, EngineConfig, EngineHandle, ProcessCtx, TransportCmd};
use project::compile::Score;
use project::timing::Tick;

/// `NOTE_LENGTHS` 1/4 (960 ticks), one past its index.
const QUARTER: usize = 6;

/// What the probe saw in one block.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    running: bool,
    tick: f64,
    ticks_per_frame: f64,
    wrap: Option<(u16, f64)>,
    /// The phase at the end of each control segment.
    ends: Vec<(usize, u64)>,
}

type Log = Arc<Mutex<Vec<Seen>>>;

/// An effect that only runs a quarter-note sweep and records it.
#[derive(Debug)]
struct Probe {
    sweep: Sweep,
    log: Log,
}

impl Effect for Probe {
    fn prepare(&mut self, _sr: f32, _max_block: usize) {}
    fn reset(&mut self) {}
    fn set_param(&mut self, _id: u16, _v: f32) {}
    fn process(&mut self, _buf: &mut StereoBuf, ctx: &ProcessCtx, n: usize) {
        let clock = ctx.clock;
        let ends = self
            .sweep
            .block(&clock, n)
            .map(|p| (p.frames.end, p.phase))
            .collect();
        self.log.lock().unwrap().push(Seen {
            running: clock.running,
            tick: clock.tick,
            ticks_per_frame: clock.ticks_per_frame,
            wrap: clock.wrap,
            ends,
        });
    }
}

/// An engine with the probe on the master strip and `score` loaded.
fn probed(score: Arc<Score>) -> ((Engine, EngineHandle), Log) {
    let log = Log::default();
    let mut sweep = Sweep::new(SR as f32, 1.0);
    sweep.set_sync(QUARTER);
    let probe = Probe {
        sweep,
        log: Arc::clone(&log),
    };
    let (engine, mut handle) = Engine::new(EngineConfig { sample_rate: SR });
    handle.send(Command::SetScore(score)).unwrap();
    handle
        .send(stub_insert(StripRef::Master, 0, probe))
        .unwrap();
    ((engine, handle), log)
}

fn empty_song(bpm: f32, loop_region: Option<(Tick, Tick)>) -> Arc<Score> {
    let pattern = pattern(1, 4 * BAR, 0.0, vec![]);
    compile(&project(&[(0, bpm)], vec![pattern], vec![], loop_region))
}

/// What the probe sees in `blocks` blocks after `commands`.
fn run(score: Arc<Score>, commands: Vec<TransportCmd>, blocks: usize) -> Vec<Seen> {
    let ((mut engine, mut handle), log) = probed(score);
    for cmd in commands {
        handle.send(Command::Transport(cmd)).unwrap();
    }
    engine.process(&mut vec![0.0f32; blocks * BLOCK * 2]);
    handle.collect_garbage();
    let seen = log.lock().unwrap().clone();
    assert_eq!(seen.len(), blocks);
    seen
}

/// The distance from `phase` to the phase at `tick`, in cycles.
fn off_the_tick(phase: u64, tick: f64) -> f64 {
    (cycles(phase) - tick / 960.0 + 0.5).rem_euclid(1.0) - 0.5
}

#[test]
fn the_phase_at_a_tick_is_the_same_after_a_seek() {
    // Two beats at 120 bpm: 750 whole blocks.
    let skipped = 750;
    let score = empty_song(120.0, None);
    let whole = run(Arc::clone(&score), vec![TransportCmd::Play], skipped + 100);
    let seek = vec![TransportCmd::Seek(2 * BEAT), TransportCmd::Play];
    let sought = run(score, seek, 100);
    assert_eq!(whole[skipped..], sought[..]);
}

#[test]
fn a_loop_wrap_inside_a_block_is_followed() {
    // Three beats at 97 bpm are no whole number of blocks.
    let score = empty_song(97.0, Some((0, 3 * BEAT)));
    let seen = run(score, vec![TransportCmd::Play], 3000);
    let mut wraps = 0;
    for block in &seen {
        let Some((at, _)) = block.wrap else { continue };
        let at = usize::from(at);
        wraps += 1;
        for &(end, phase) in &block.ends {
            // Before the wrap the song runs up to the loop's end; after it,
            // it has started again at tick 0.
            let tick = if end < at {
                block.tick + end as f64 * block.ticks_per_frame
            } else {
                (end - at) as f64 * block.ticks_per_frame
            };
            let off = off_the_tick(phase, tick);
            assert!(off.abs() < 1e-4, "{off} at {end}, wrap at {at}");
        }
    }
    assert!(wraps >= 2, "{wraps}");
}

#[test]
fn a_count_in_leads_into_the_song_without_a_jump() {
    let score = empty_song(120.0, None);
    let play = TransportCmd::PlayAfter(BAR);
    let seen = run(score, vec![play], 1600);
    assert!(seen[0].running && seen[0].tick < -3000.0, "{:?}", seen[0]);
    // A bar at 120 bpm is 1500 blocks.
    assert!(seen[1499].tick < 0.0 && seen[1500].tick >= 0.0);
    for block in &seen {
        for &(end, phase) in &block.ends {
            let tick = block.tick + end as f64 * block.ticks_per_frame;
            let off = off_the_tick(phase, tick);
            assert!(off.abs() < 1e-9, "{off} at tick {tick}");
        }
    }
}

#[test]
fn the_phase_does_not_depend_on_the_callback_sizes() {
    let render = |sizes: &[usize]| {
        let score = empty_song(233.0, Some((0, BEAT)));
        let (pair, log) = probed(score);
        let play = Command::Transport(TransportCmd::PlayAfter(BEAT));
        let stop = Command::Transport(TransportCmd::Stop);
        render_on(pair, sizes, vec![play], vec![(700, stop)]);
        log.lock().unwrap().clone()
    };
    let reference = render(SIZES[0]);
    assert!(reference.iter().any(|b| b.wrap.is_some()));
    assert!(reference.iter().any(|b| !b.running));
    for sizes in &SIZES[1..] {
        let seen = render(sizes);
        // The last callback may leave a partly heard block behind.
        let n = reference.len().min(seen.len());
        assert!(n > 800, "{n}");
        assert_eq!(seen[..n], reference[..n], "{sizes:?}");
    }
}
