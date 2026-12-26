//! Trend benchmarks for `Engine::process` under the M9 loads (PLAN.md section 10).
//!
//! Each benchmark times one `process` call of 64 frames (128 floats) at 48 kHz.
//! The budget for reading results is 1.333 ms x 25% = 333 us per call. The
//! pass/fail gate is `tests/cpu_budget.rs`; these numbers show trends only.
//!
//! ```text
//! cargo bench -p engine              # measure
//! cargo bench -p engine -- --test    # smoke: run each benchmark once
//! ```

mod common;

use std::hint::black_box;
use std::time::{Duration, Instant};

use common::{Load, REFERENCE};
use criterion::{Criterion, Throughput, criterion_group, criterion_main};
use project::model::EffectKind;

const SR: u32 = 48_000;
const BLOCK_FRAMES: usize = 64;
const WARMUP_BLOCKS: usize = 500;
/// Blocks timed on one engine before a fresh one is built (80 s of audio).
/// The fixture's notes end after 128 s, so the load never goes silent.
const MAX_BLOCKS_PER_ENGINE: u64 = 60_000;

fn bench_load(c: &mut Criterion) {
    let cases: [(&str, Load); 3] = [
        ("tracks16_inserts4_voices4", REFERENCE),
        (
            "tracks16_inserts0_voices16",
            Load {
                voices: 16,
                inserts: 0,
                ..REFERENCE
            },
        ),
        (
            "tracks64_inserts4_voices4",
            Load {
                tracks: 64,
                ..REFERENCE
            },
        ),
    ];
    let mut group = c.benchmark_group("process_64");
    group.throughput(Throughput::Elements(BLOCK_FRAMES as u64));
    for (name, load) in cases {
        let project = common::reference_project(load);
        group.bench_function(name, |b| {
            b.iter_custom(|iters| time_blocks(&project, iters))
        });
    }
    group.finish();
}

/// Times `iters` 64-frame `process` calls. A warmed-up engine is rebuilt,
/// outside the timed part, every [`MAX_BLOCKS_PER_ENGINE`] calls.
fn time_blocks(project: &project::Project, iters: u64) -> Duration {
    let mut total = Duration::ZERO;
    let mut left = iters;
    let mut buf = [0.0f32; BLOCK_FRAMES * 2];
    while left > 0 {
        let chunk = left.min(MAX_BLOCKS_PER_ENGINE);
        let (mut engine, mut handle) = common::rig(project, SR);
        for _ in 0..WARMUP_BLOCKS {
            engine.process(&mut buf);
            handle.collect_garbage();
        }
        let start = Instant::now();
        for _ in 0..chunk {
            engine.process(black_box(&mut buf));
        }
        total += start.elapsed();
        left -= chunk;
    }
    total
}

/// The modulation effects of M17b.
const MODULATION: [EffectKind; 3] = [EffectKind::Chorus, EffectKind::Phaser, EffectKind::Tremolo];

/// The reference load with one effect more on every track, to set against
/// `process_64/tracks16_inserts4_voices4`.
fn bench_modulation(c: &mut Criterion) {
    let mut group = c.benchmark_group("modulation_64");
    group.throughput(Throughput::Elements(BLOCK_FRAMES as u64));
    for kind in MODULATION {
        let project = common::reference_plus_insert_project(REFERENCE, kind);
        group.bench_function(format!("{kind:?}"), |b| {
            b.iter_custom(|iters| time_blocks(&project, iters))
        });
    }
    group.finish();
}

criterion_group!(benches, bench_load, bench_modulation);
criterion_main!(benches);
