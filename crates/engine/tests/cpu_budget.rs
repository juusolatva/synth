//! The M9 CPU budget gate (PLAN.md section 10).
//!
//! `reference_load_is_not_silent` and `reference_inserts_are_applied` run
//! everywhere. The timing tests are `#[ignore]` and need `--release`:
//!
//! ```text
//! cargo test -p engine --release --test cpu_budget -- --ignored --nocapture
//! ```
//!
//! The gate is the minimum over 5 windows of the per-window median of the
//! per-call load (`elapsed / (frames / sample_rate)`). `SYNTH_CPU_BUDGET`
//! overrides the budget (default 0.25). The effects gate
//! (`reference_plus_fx_within_budget`) measures the reference and the
//! reference plus effects in the same process; its load is the same figure
//! for the latter, gated by `SYNTH_FX_CPU_BUDGET` (default 0.35) and by the
//! added load (plus effects minus reference, default 0.12, scaled by the
//! same budget ratio). `SYNTH_CPU_P99` set disables the local p99 check
//! (CI). The drum kit gate (`reference_plus_kit_within_budget`, M13) is the
//! same comparison for the reference plus one kit track: the total under
//! `SYNTH_FX_CPU_BUDGET` and the added load under 0.05, scaled like the
//! effects'. The ride gate (`reference_plus_ride_within_budget`) and the crash
//! gate (`reference_plus_crash_within_budget`, M17e) compare the reference plus
//! kit without that cymbal with the same hitting it on every 1/8: the total
//! under `SYNTH_FX_CPU_BUDGET` and the added load under 0.02 for the ride and
//! 0.01 for the crash, scaled alike.
//! The crash's buffers are calculated before anything is timed
//! (`load::rig`); the time that takes is reported, not gated. The channel gate (`reference_plus_channels_within_budget`, M13b)
//! adds a Compressor and an Eq on the channel of every pad and one reverb
//! return: the total under `SYNTH_FX_CPU_BUDGET`, and under 0.06 (scaled
//! alike) over the reference plus the plain kit. The same with a reverb on
//! every pad's channel is printed and only held to the total. Only
//! `Engine::process` is timed: the UI's CPU figure is a per-callback peak that
//! also includes `write_frames` and the clock reads. The lanes gate
//! (`reference_plus_lanes_within_budget`, M16) is the same comparison for the
//! reference with four moving automation lanes on every track: the total
//! under `SYNTH_FX_CPU_BUDGET` and the added load under 0.02, scaled alike.
//! The matrix gate (`reference_plus_matrix_within_budget`) does the same with
//! all eight mod slots in use on every track: the added load under 0.025.
//! The unison gate (`reference_plus_unison_within_budget`) stacks both saws of
//! every track seven high in stereo: the added load under 0.135. The amp gate
//! (`reference_plus_amp_within_budget`, M17b) puts a Distortion pedal and a
//! Cabinet with the Modern amp on 4 tracks: the added load under 0.18. The
//! pedalboard gate (`reference_plus_board_within_budget`) adds a Chorus and a
//! Phaser and puts all four in instrument channels: under 0.21.
//!
//! The timing tests share one process and one thread pool, so they would
//! inflate each other's wall-clock figures. Every measurement therefore holds
//! the `SERIAL` guard (`exclusive`), and `reference_plus_fx_within_budget`
//! holds it across both of its measurements so they run back to back.

#[path = "../benches/common/mod.rs"]
mod load;

use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use engine::{Engine, EngineHandle, Event};
use load::{Load, PadReverb, REFERENCE};

const SR: u32 = 48_000;
const BLOCK: usize = 64;
const WARMUP_BLOCKS: usize = 500;
/// The crash gate's longer warm-up (2.7 s). Its eighth hit comes after 1.75 s
/// and a hit rings for 6 s, so 8 voices ring in every measured window.
const CRASH_WARMUP_BLOCKS: usize = 2000;
const WINDOWS: usize = 5;
const WINDOW_BLOCKS: usize = 1000;
const DEFAULT_BUDGET: f64 = 0.25;
/// About 1.25x the effects load (reference plus effects) measured on the dev
/// machine, so a slowdown of the effects alone shows up.
const DEFAULT_FX_BUDGET: f64 = 0.35;
/// The most the effects may add to the reference load measured in the same
/// process (the effects add about 0.02 to 0.06 there, so 2x or more of headroom). It is
/// relative, so a slow machine barely moves it; it scales with
/// `SYNTH_FX_CPU_BUDGET / DEFAULT_FX_BUDGET` for the same slowdown as the
/// absolute budget.
const DEFAULT_FX_DELTA: f64 = 0.12;
/// The most one drum kit track may add to the reference load (PLAN.md section
/// 10), scaled like [`DEFAULT_FX_DELTA`].
const DEFAULT_KIT_DELTA: f64 = 0.05;
/// The most one ride may add over the rest of the kit. This limit and those of
/// the matrix, unison, amp, pedalboard and string gates are about 1.25x what
/// the dev laptop reads (PLAN.md section 10).
const DEFAULT_RIDE_DELTA: f64 = 0.02;
/// What one crash with all its voices ringing adds over the rest of the kit
/// (PLAN.md section 10), scaled like [`DEFAULT_FX_DELTA`].
const DEFAULT_CRASH_DELTA: f64 = 0.01;
/// The most the pads' channels may add to the reference plus the kit (PLAN.md
/// section 10), scaled like [`DEFAULT_FX_DELTA`].
const DEFAULT_CHANNEL_DELTA: f64 = 0.06;
/// The most four moving lanes on every track may add to the reference load
/// (PLAN.md section 10), scaled like [`DEFAULT_FX_DELTA`].
const DEFAULT_LANE_DELTA: f64 = 0.02;
/// The most eight mod slots on every track may add to the reference load
/// (PLAN.md section 10), scaled like [`DEFAULT_FX_DELTA`].
const DEFAULT_MATRIX_DELTA: f64 = 0.025;
/// The most two stereo stacks of seven on every track may add to the reference
/// load (PLAN.md section 10), scaled like [`DEFAULT_FX_DELTA`].
const DEFAULT_UNISON_DELTA: f64 = 0.135;
/// The most a distortion pedal, an amp and a cabinet on 4 tracks may add to the
/// reference load (PLAN.md section 10, which says how it was set), scaled like
/// [`DEFAULT_FX_DELTA`].
const DEFAULT_AMP_DELTA: f64 = 0.18;
/// The most a whole pedalboard in the channels of 4 tracks may add to the
/// reference load (PLAN.md section 10), scaled like [`DEFAULT_FX_DELTA`].
const DEFAULT_BOARD_DELTA: f64 = 0.21;
/// The most strings in place of the oscillators of all 64 voices, ringing along
/// and feeding back, may add to the reference load (PLAN.md section 10), scaled
/// like [`DEFAULT_FX_DELTA`].
const DEFAULT_STRING_DELTA: f64 = 0.225;
const P99_LIMIT: f64 = 0.60;
const SOUNDING_PEAK: f32 = 0.01;

/// Serializes the timing measurements (see the file's doc comment).
static SERIAL: Mutex<()> = Mutex::new(());

/// Takes the timing guard; a test that panicked while holding it does not
/// poison the others.
fn exclusive() -> MutexGuard<'static, ()> {
    SERIAL.lock().unwrap_or_else(PoisonError::into_inner)
}

fn render_all_finite(engine: &mut Engine, handle: &mut EngineHandle, blocks: usize) -> bool {
    let mut buf = [0.0f32; BLOCK * 2];
    let mut finite = true;
    for _ in 0..blocks {
        engine.process(&mut buf);
        handle.collect_garbage();
        while handle.poll_event().is_some() {}
        finite &= buf.iter().all(|x| x.is_finite());
    }
    finite
}

#[test]
fn reference_load_is_not_silent() {
    let project = load::reference_project(REFERENCE);
    let (mut engine, mut handle) = load::rig(&project, SR);
    assert!(render_all_finite(&mut engine, &mut handle, 200));
    let master = handle.shared.meters.master().take();
    assert!(
        master.peak_l.max(master.peak_r) > SOUNDING_PEAK,
        "{master:?}"
    );
    let silent: Vec<usize> = (0..REFERENCE.tracks)
        .filter(|&t| {
            let m = handle.shared.meters.track(t).take();
            m.peak_l.max(m.peak_r) <= 0.0
        })
        .collect();
    assert!(silent.is_empty(), "silent tracks: {silent:?}");
}

fn render_stereo(project: &project::Project, blocks: usize) -> Vec<f32> {
    let (mut engine, mut handle) = load::rig(project, SR);
    let out = engine::offline::render(&mut engine, blocks * BLOCK, BLOCK);
    handle.collect_garbage();
    out
}

/// The largest difference between two renders of the same length.
fn max_difference(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .fold(0.0f32, |m, (a, b)| m.max((a - b).abs()))
}

#[test]
fn reference_inserts_are_applied() {
    let small = Load {
        tracks: 2,
        ..REFERENCE
    };
    let reference = render_stereo(&load::reference_project(small), 200);
    let defaults = render_stereo(&load::default_insert_project(small), 200);
    let diff = max_difference(&reference, &defaults);
    assert!(
        diff > 0.01,
        "the reference inserts change the output: {diff}"
    );
}

/// Renders `tracks` tracks of the reference load with and without what `add`
/// puts in: the output stays finite and is heard to change.
fn assert_changes_the_output(tracks: usize, add: impl Fn(Load) -> project::Project) {
    let small = Load {
        tracks,
        ..REFERENCE
    };
    let plain = render_stereo(&load::reference_project(small), 300);
    let with = render_stereo(&add(small), 300);
    assert!(with.iter().all(|x| x.is_finite()));
    assert!(with.iter().any(|x| x.abs() > SOUNDING_PEAK));
    let diff = max_difference(&plain, &with);
    assert!(diff > 0.01, "the output changes: {diff}");
}

#[test]
fn reference_plus_fx_project_sounds_and_differs_from_the_reference() {
    assert_changes_the_output(8, |load| load::reference_plus_fx_project(load, 1));
}

#[test]
fn reference_plus_matrix_project_sounds_and_differs_from_the_reference() {
    assert_changes_the_output(2, load::reference_plus_matrix_project);
}

#[test]
fn reference_plus_unison_project_sounds_and_differs_from_the_reference() {
    assert_changes_the_output(2, |load| load::reference_plus_unison_project(load, 2));
}

#[test]
fn reference_plus_string_project_sounds_and_differs_from_the_reference() {
    assert_changes_the_output(2, |load| load::reference_plus_string_project(load, 1.0));
}

#[test]
fn reference_plus_amp_project_sounds_and_differs_from_the_reference() {
    assert_changes_the_output(load::AMP_TRACKS, load::reference_plus_amp_project);
}

#[test]
fn reference_plus_board_project_sounds_and_differs_from_the_reference() {
    assert_changes_the_output(load::AMP_TRACKS, load::reference_plus_board_project);
}

#[test]
fn reference_plus_kit_project_plays_the_kit_track() {
    let project = load::reference_plus_kit_project(REFERENCE);
    let (mut engine, mut handle) = load::rig(&project, SR);
    assert!(render_all_finite(&mut engine, &mut handle, 200));
    let m = handle.shared.meters.track(REFERENCE.tracks).take();
    assert!(m.peak_l.max(m.peak_r) > SOUNDING_PEAK, "{m:?}");
}

/// The two projects of a cymbal's gate differ by its hits on every 1/8, and
/// those are heard.
fn assert_differ_only_in_the_hits(build: fn(Load, bool) -> project::Project) {
    let [silent, ringing] = [false, true].map(|hits| build(REFERENCE, hits));
    let notes = |p: &project::Project| p.patterns.last().map_or(0, |p| p.notes.len());
    assert_eq!(notes(&ringing) - notes(&silent), 64 * 8);
    let [silent, ringing] = [silent, ringing].map(|p| render_stereo(&p, 750));
    assert!(max_difference(&silent, &ringing) > 0.01);
}

#[test]
fn reference_plus_ride_projects_differ_only_in_the_ride() {
    assert_differ_only_in_the_hits(load::reference_plus_ride_project);
}

/// Also checks that a rig leaves the crash's buffers calculated.
#[test]
fn reference_plus_crash_projects_differ_only_in_the_crash() {
    assert_differ_only_in_the_hits(load::reference_plus_crash_project);
    assert_eq!(engine::crash::bank(SR).ready(), engine::crash::SLOTS);
}

#[test]
fn reference_plus_channels_projects_differ_from_the_plain_kit() {
    let small = Load {
        tracks: 1,
        ..REFERENCE
    };
    let plain = render_stereo(&load::reference_plus_kit_project(small), 300);
    for reverb in [PadReverb::Shared, PadReverb::Own] {
        let project = load::reference_plus_channels_project(small, reverb);
        let out = render_stereo(&project, 300);
        assert!(out.iter().all(|x| x.is_finite()), "{reverb:?}");
        let diff = max_difference(&plain, &out);
        assert!(diff > 0.01, "{reverb:?}: {diff}");
    }
}

#[test]
fn reference_plus_lanes_project_drives_every_lane() {
    let project = load::reference_plus_lanes_project(REFERENCE);
    let (mut engine, mut handle) = load::rig(&project, SR);
    assert!(render_all_finite(&mut engine, &mut handle, 200));
    let score = engine.score().expect("installed").clone();
    let tracks = score.tracks.iter().flatten();
    let lanes: Vec<_> = tracks.flat_map(|t| &t.lanes).collect();
    assert_eq!(lanes.len(), 4 * REFERENCE.tracks);
    let at = |engine: &Engine| -> Vec<Option<f32>> {
        lanes.iter().map(|l| engine.lane_value(l.id)).collect()
    };
    let before = at(&engine);
    assert!(render_all_finite(&mut engine, &mut handle, 100));
    let moved = before.iter().zip(at(&engine));
    assert!(moved.into_iter().all(|(a, b)| a.is_some() && *a != b));
}

/// Per-window, per-call load figures.
struct Run {
    windows: Vec<Vec<f64>>,
    last_peak: f32,
    loop_wraps: usize,
    finite: bool,
}

/// Renders `blocks` blocks in calls of `call_frames` frames; returns each
/// call's load and whether the output stayed finite.
fn timed_calls(
    (engine, handle): (&mut Engine, &mut EngineHandle),
    call_frames: usize,
    calls: usize,
    wraps: &mut usize,
) -> (Vec<f64>, bool) {
    let mut buf = vec![0.0f32; call_frames * 2];
    let budget_s = call_frames as f64 / f64::from(SR);
    let mut loads = Vec::with_capacity(calls);
    let mut finite = true;
    for _ in 0..calls {
        let t0 = Instant::now();
        engine.process(&mut buf[..]);
        loads.push(t0.elapsed().as_secs_f64() / budget_s);
        handle.collect_garbage();
        while let Some(event) = handle.poll_event() {
            *wraps += usize::from(matches!(event, Event::LoopWrapped { .. }));
        }
        finite &= buf.iter().all(|x| x.is_finite());
    }
    (loads, finite)
}

fn measure(load: Load, call_frames: usize) -> Run {
    measure_project(&load::reference_project(load), call_frames)
}

fn measure_project(project: &project::Project, call_frames: usize) -> Run {
    let _guard = exclusive();
    measure_unguarded(project, call_frames, WARMUP_BLOCKS)
}

/// `measure_project` for a caller that already holds the `exclusive` guard.
fn measure_unguarded(project: &project::Project, call_frames: usize, warmup: usize) -> Run {
    if cfg!(debug_assertions) {
        panic!("timing tests need `cargo test --release`");
    }
    let (mut engine, mut handle) = load::rig(project, SR);
    let per_call = call_frames / BLOCK;
    let mut wraps = 0;
    let (_, mut finite) = timed_calls(
        (&mut engine, &mut handle),
        call_frames,
        warmup / per_call,
        &mut wraps,
    );
    let mut windows = Vec::new();
    for _ in 0..WINDOWS {
        let (loads, ok) = timed_calls(
            (&mut engine, &mut handle),
            call_frames,
            WINDOW_BLOCKS / per_call,
            &mut wraps,
        );
        finite &= ok;
        windows.push(loads);
    }
    handle.shared.meters.master().take();
    finite &= render_all_finite(&mut engine, &mut handle, 1);
    let m = handle.shared.meters.master().take();
    Run {
        windows,
        last_peak: m.peak_l.max(m.peak_r),
        loop_wraps: wraps,
        finite,
    }
}

#[derive(Debug, Clone, Copy)]
struct Stats {
    mean: f64,
    median: f64,
    p99: f64,
    max: f64,
}

impl std::fmt::Display for Stats {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "mean {:.4} median {:.4} p99 {:.4} max {:.4}",
            self.mean, self.median, self.p99, self.max
        )
    }
}

fn stats(values: &[f64]) -> Stats {
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let at = |q: f64| v[((v.len() - 1) as f64 * q).round() as usize];
    Stats {
        mean: v.iter().sum::<f64>() / v.len() as f64,
        median: at(0.5),
        p99: at(0.99),
        max: v[v.len() - 1],
    }
}

fn report(name: &str, run: &Run) -> (Stats, f64) {
    for (i, w) in run.windows.iter().enumerate() {
        println!("{name} window {i}: {}", stats(w));
    }
    let all: Vec<f64> = run.windows.concat();
    let overall = stats(&all);
    let best = run
        .windows
        .iter()
        .map(|w| stats(w).median)
        .fold(f64::INFINITY, f64::min);
    println!("{name} overall: {overall}; min window median {best:.4}");
    (overall, best)
}

fn budget() -> f64 {
    std::env::var("SYNTH_CPU_BUDGET").map_or(DEFAULT_BUDGET, |s| {
        s.parse()
            .unwrap_or_else(|e| panic!("SYNTH_CPU_BUDGET {s:?}: {e}"))
    })
}

fn assert_still_sounding(run: &Run) {
    assert!(run.finite, "non-finite output");
    assert!(
        run.last_peak > SOUNDING_PEAK,
        "voices died: {}",
        run.last_peak
    );
    assert_eq!(run.loop_wraps, 0, "the playhead looped");
}

#[test]
#[ignore = "timing test: run with --release"]
fn reference_load_under_budget() {
    let run = measure(REFERENCE, BLOCK);
    let (overall, best) = report("reference/64", &run);
    assert_still_sounding(&run);
    assert!(
        best < budget(),
        "min window median {best:.4} >= {}",
        budget()
    );
    if std::env::var_os("SYNTH_CPU_P99").is_none() {
        assert!(overall.p99 < P99_LIMIT, "p99 {:.4}", overall.p99);
    }
}

#[test]
#[ignore = "timing test: run with --release"]
fn reference_load_under_budget_callback_256() {
    let run = measure(REFERENCE, 256);
    let (_, best) = report("reference/256", &run);
    assert_still_sounding(&run);
    assert!(
        best < budget(),
        "min window median {best:.4} >= {}",
        budget()
    );
}

/// The gate with the M12 effects (reference plus one Reverb return fed by 8
/// sends, 4 keyed Compressors, a Delay, a Drive and a master Eq and
/// Compressor). `SYNTH_FX_CPU_BUDGET` overrides it.
fn fx_budget() -> f64 {
    std::env::var("SYNTH_FX_CPU_BUDGET").map_or(DEFAULT_FX_BUDGET, |s| {
        s.parse()
            .unwrap_or_else(|e| panic!("SYNTH_FX_CPU_BUDGET {s:?}: {e}"))
    })
}

fn best_median(run: &Run) -> f64 {
    run.windows
        .iter()
        .map(|w| stats(w).median)
        .fold(f64::INFINITY, f64::min)
}

/// [`assert_adds_little`] for what `add` puts into the reference load.
fn assert_adds_to_reference(name: &str, add: impl Fn(Load) -> project::Project, delta: f64) {
    let reference = load::reference_project(REFERENCE);
    assert_adds_little(name, &reference, &add(REFERENCE), delta);
}

/// Measures `base` and then `project`, back to back in one process, and checks
/// that `project` stays under the effects budget and adds less than
/// `default_delta` (scaled like that budget) to `base`.
fn assert_adds_little(
    name: &str,
    base: &project::Project,
    project: &project::Project,
    default_delta: f64,
) {
    assert_adds_little_after(WARMUP_BLOCKS, name, [base, project], default_delta);
}

/// [`assert_adds_little`] with a warm-up of `warmup` blocks.
fn assert_adds_little_after(
    warmup: usize,
    name: &str,
    [base, project]: [&project::Project; 2],
    default_delta: f64,
) {
    let (base, run) = {
        let _guard = exclusive();
        (
            measure_unguarded(base, BLOCK, warmup),
            measure_unguarded(project, BLOCK, warmup),
        )
    };
    report("base/64", &base);
    report(name, &run);
    assert_still_sounding(&run);
    let (base, best) = (best_median(&base), best_median(&run));
    println!("{name}: {best:.4}, adds {:.4} to {base:.4}", best - base);
    let budget = fx_budget();
    assert!(best < budget, "min window median {best:.4} >= {budget}");
    let delta = default_delta * budget / DEFAULT_FX_BUDGET;
    assert!(
        best - base < delta,
        "{name} adds {:.4} (reference {base:.4}, with it {best:.4}) >= {delta:.4}",
        best - base
    );
}

#[test]
#[ignore = "timing test: run with --release"]
fn reference_plus_fx_within_budget() {
    let add = |load| load::reference_plus_fx_project(load, 1);
    assert_adds_to_reference("reference+fx/64", add, DEFAULT_FX_DELTA);
}

/// The M13 gate: every pad of the factory kit on every 1/16.
#[test]
#[ignore = "timing test: run with --release"]
fn reference_plus_kit_within_budget() {
    let add = load::reference_plus_kit_project;
    assert_adds_to_reference("reference+kit/64", add, DEFAULT_KIT_DELTA);
}

/// The ride gate: the kit's ride hit on every 1/8, so it never stops ringing.
#[test]
#[ignore = "timing test: run with --release"]
fn reference_plus_ride_within_budget() {
    let kit = load::reference_plus_ride_project(REFERENCE, false);
    let ride = load::reference_plus_ride_project(REFERENCE, true);
    assert_adds_little("reference+kit+ride/64", &kit, &ride, DEFAULT_RIDE_DELTA);
}

/// The crash gate: the kit's crash hit on every 1/8 at velocity 64, with all
/// the voices it has ringing, each reading two buffers.
#[test]
#[ignore = "timing test: run with --release"]
fn reference_plus_crash_within_budget() {
    let [kit, crash] =
        [false, true].map(|hits| load::reference_plus_crash_project(REFERENCE, hits));
    assert_adds_little_after(
        CRASH_WARMUP_BLOCKS,
        "reference+kit+crash/64",
        [&kit, &crash],
        DEFAULT_CRASH_DELTA,
    );
}

/// What calculating a crash's buffers takes. A rate whose bank is held already
/// is passed over: run this test alone to get 48 kHz, the gates' rate, too.
#[test]
#[ignore = "reported, not gated: run with --release"]
fn crash_prepare_blocking_reported() {
    let _guard = exclusive();
    for rate in [44_100, SR, 96_000] {
        if engine::crash::bank(rate).ready() > 0 {
            println!("crash prepare_blocking at {rate} Hz: held already, not timed");
            continue;
        }
        let t0 = Instant::now();
        let bank = engine::crash::prepare_blocking(rate);
        let elapsed = t0.elapsed().as_secs_f64();
        println!("crash prepare_blocking at {rate} Hz: {elapsed:.3} s");
        assert_eq!(bank.ready(), engine::crash::SLOTS);
    }
}

/// The M13b gate: every pad of that kit through its own channel.
#[test]
#[ignore = "timing test: run with --release"]
fn reference_plus_channels_within_budget() {
    // Printed first, so that a failing gate below still reports it.
    let own = load::reference_plus_channels_project(REFERENCE, PadReverb::Own);
    let run = measure_project(&own, BLOCK);
    report("reference+kit+channels with their own reverbs/64", &run);
    assert_still_sounding(&run);
    let (best, budget) = (best_median(&run), fx_budget());
    assert!(best < budget, "min window median {best:.4} >= {budget}");
    let kit = load::reference_plus_kit_project(REFERENCE);
    let project = load::reference_plus_channels_project(REFERENCE, PadReverb::Shared);
    let name = "reference+kit+channels/64";
    assert_adds_little(name, &kit, &project, DEFAULT_CHANNEL_DELTA);
}

/// The M16 gate: automation on every track, all of it moving.
#[test]
#[ignore = "timing test: run with --release"]
fn reference_plus_lanes_within_budget() {
    let add = load::reference_plus_lanes_project;
    assert_adds_to_reference("reference+lanes/64", add, DEFAULT_LANE_DELTA);
}

/// The matrix gate: every mod slot on every track.
#[test]
#[ignore = "timing test: run with --release"]
fn reference_plus_matrix_within_budget() {
    let add = load::reference_plus_matrix_project;
    assert_adds_to_reference("reference+matrix/64", add, DEFAULT_MATRIX_DELTA);
}

/// The unison gate: both saws of every track seven high, in stereo.
#[test]
#[ignore = "timing test: run with --release"]
fn reference_plus_unison_within_budget() {
    let add = |load| load::reference_plus_unison_project(load, 2);
    assert_adds_to_reference("reference+unison/64", add, DEFAULT_UNISON_DELTA);
}

/// The amp gate: a distortion pedal, the Modern amp and a cabinet on 4 tracks.
#[test]
#[ignore = "timing test: run with --release"]
fn reference_plus_amp_within_budget() {
    let add = load::reference_plus_amp_project;
    assert_adds_to_reference("reference+amp/64", add, DEFAULT_AMP_DELTA);
}

/// The pedalboard gate: the amp gate's effects, a chorus and a phaser in the
/// instrument channels of 4 tracks.
#[test]
#[ignore = "timing test: run with --release"]
fn reference_plus_board_within_budget() {
    let add = load::reference_plus_board_project;
    assert_adds_to_reference("reference+board/64", add, DEFAULT_BOARD_DELTA);
}

#[test]
#[ignore = "reported, not gated: run with --release"]
fn stress_8_reverb_returns_reported() {
    let run = measure_project(&load::reference_plus_fx_project(REFERENCE, 8), BLOCK);
    report("stress reference + 8 reverb returns", &run);
    assert!(run.finite);
}

/// Measures and prints `load`; asserts only finite output.
fn report_only(name: &str, load: Load) {
    let run = measure(load, BLOCK);
    report(name, &run);
    assert!(run.finite);
}

#[test]
#[ignore = "reported, not gated: run with --release"]
fn stress_64_tracks_reported() {
    let load = Load {
        tracks: 64,
        ..REFERENCE
    };
    report_only("stress 64 tracks x 4 voices x 4 inserts", load);
}

#[test]
#[ignore = "reported, not gated: run with --release"]
fn tracks16_voices16_reported() {
    let load = Load {
        voices: 16,
        inserts: 0,
        ..REFERENCE
    };
    report_only("16 tracks x 16 voices, no inserts", load);
}

/// Every voice with its three oscillators stacked: what unison costs at most
/// short of eight copies.
#[test]
#[ignore = "reported, not gated: run with --release"]
fn tracks16_voices16_unison_reported() {
    let load = Load {
        voices: 16,
        inserts: 0,
        ..REFERENCE
    };
    let run = measure_project(&load::reference_plus_unison_project(load, 3), BLOCK);
    report("16 tracks x 16 voices, 3 x 7 stereo", &run);
    assert!(run.finite);
}

/// The string gate: every voice of the reference plays a string, with the
/// ringing strings and the feedback on.
#[test]
#[ignore = "timing test: run with --release"]
fn reference_plus_string_within_budget() {
    let add = |load| load::reference_plus_string_project(load, 1.0);
    assert_adds_to_reference("reference+string/64", add, DEFAULT_STRING_DELTA);
}

/// Strings without the ringing ones, and then 16 voices of them on every track.
#[test]
#[ignore = "reported, not gated: run with --release"]
fn reference_plus_string_reported() {
    let full = Load {
        voices: 16,
        inserts: 0,
        ..REFERENCE
    };
    for (name, load, ring) in [
        ("reference+string, no ring/64", REFERENCE, 0.0),
        ("16 tracks x 16 strings, no inserts", full, 0.0),
    ] {
        let run = measure_project(&load::reference_plus_string_project(load, ring), BLOCK);
        report(name, &run);
        assert!(run.finite);
    }
}
