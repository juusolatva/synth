//! Helpers of the modulation effects' unit tests.

use dsp::{BLOCK, StereoBuf};

use super::{Effect, ProcessCtx};
use crate::instrument::BeatClock;

pub(super) const SR: f32 = 48_000.0;

/// A stopped transport at 120 bpm.
pub(super) fn ctx() -> ProcessCtx<'static> {
    ProcessCtx {
        sidechain: None,
        bpm: 120.0,
        playing: false,
        clock: BeatClock::default(),
    }
}

/// `frames` frames of `signal` through `fx`, in blocks.
pub(super) fn run(
    fx: &mut dyn Effect,
    frames: usize,
    signal: impl Fn(usize) -> (f32, f32),
) -> (Vec<f32>, Vec<f32>) {
    run_at(fx, frames, signal, |_| BeatClock::default())
}

/// As [`run`], with the song position of each block from `clock`, which is
/// given the block's first frame.
pub(super) fn run_at(
    fx: &mut dyn Effect,
    frames: usize,
    signal: impl Fn(usize) -> (f32, f32),
    clock: impl Fn(usize) -> BeatClock,
) -> (Vec<f32>, Vec<f32>) {
    let (mut left, mut right) = (Vec::new(), Vec::new());
    for start in (0..frames).step_by(BLOCK) {
        let n = BLOCK.min(frames - start);
        let mut buf = StereoBuf::SILENT;
        for i in 0..n {
            (buf.l[i], buf.r[i]) = signal(start + i);
        }
        let at = ProcessCtx {
            clock: clock(start),
            ..ctx()
        };
        fx.process(&mut buf, &at, n);
        left.extend_from_slice(&buf.l[..n]);
        right.extend_from_slice(&buf.r[..n]);
    }
    (left, right)
}

/// A sine of `hz` on both channels at `SR`.
pub(super) fn sine(hz: f32) -> impl Fn(usize) -> (f32, f32) {
    move |i| {
        let x = (std::f32::consts::TAU * hz * i as f32 / SR).sin() * 0.5;
        (x, x)
    }
}

/// The largest step from one sample to the next.
pub(super) fn max_step(x: &[f32]) -> f32 {
    x.windows(2)
        .fold(0.0, |m, pair| m.max((pair[1] - pair[0]).abs()))
}
