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

use common::{Load, REFERENCE};
use criterion::{Criterion, Throughput, criterion_group, criterion_main};

const SR: u32 = 48_000;
const BLOCK_FRAMES: usize = 64;
const WARMUP_BLOCKS: usize = 500;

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
        let (mut engine, mut handle) = common::rig(&project, SR);
        let mut buf = [0.0f32; BLOCK_FRAMES * 2];
        for _ in 0..WARMUP_BLOCKS {
            engine.process(&mut buf);
            handle.collect_garbage();
        }
        group.bench_function(name, |b| b.iter(|| engine.process(black_box(&mut buf))));
    }
    group.finish();
}

criterion_group!(benches, bench_load);
criterion_main!(benches);
