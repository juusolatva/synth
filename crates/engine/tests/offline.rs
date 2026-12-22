//! Offline export: `render_project`, the sinks and the WAV writer (PLAN.md 7.3).

mod common;

use std::io::Cursor;
use std::sync::atomic::{AtomicU32, Ordering};

use common::{BAR, SR, clip, note, pattern, project, track};
use engine::offline::{
    AudioSink, BitDepth, RenderError, RenderOptions, RenderRange, VecSink, WavSink, render,
    render_project, render_project_to_wav,
};
use std::sync::Arc;

use engine::{Command, Engine, EngineConfig, TransportCmd, build};
use project::compile::compile_all;
use project::demo::demo_song;
use project::model::Project;
use project::timing::frame_of;

fn opts() -> RenderOptions {
    RenderOptions {
        sample_rate: SR,
        ..RenderOptions::default()
    }
}

fn render_vec(p: &Project, o: &RenderOptions) -> (VecSink, engine::offline::RenderStats) {
    let mut sink = VecSink::default();
    let stats = render_project(p, o, &mut sink, None).expect("render");
    assert!(sink.finished);
    (sink, stats)
}

/// One bar-long note on the default patch (no patch in the project).
fn one_note_project(loop_region: Option<(i64, i64)>) -> Project {
    project(
        &[(0, 120.0)],
        vec![pattern(1, BAR, 0.0, vec![note(0, 1920, 69, 100)])],
        vec![track(1, 0, vec![clip(1, 0, BAR, 0)])],
        loop_region,
    )
}

fn scratch_dir(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("synth-offline-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("temp dir");
    dir
}

#[test]
fn demo_render_has_the_expected_length_and_level() {
    let p = demo_song();
    let (sink, stats) = render_vec(&p, &opts());
    let score = compile_all(&p, SR);
    let song_frames = u64::try_from(frame_of(score.song_end, &score.tempo)).unwrap();
    assert_eq!(sink.samples.len() as u64, stats.frames * 2);
    assert_eq!(stats.frames, song_frames + stats.tail_frames);
    // The tail holds at least the 0.5 s of silence that ends it plus the
    // audible part of the pad's release, and is well below the 10 s maximum.
    assert!(stats.tail_frames > u64::from(SR) / 2 + u64::from(SR) / 10);
    assert!(stats.tail_frames < 5 * u64::from(SR));
    assert!(
        stats.peak > 0.05 && stats.peak <= 1.0,
        "peak {}",
        stats.peak
    );
    assert_eq!(stats.limiter_overshoots, 0);
    assert_eq!(stats.non_finite_samples, 0);
    assert_eq!(stats.dropped_notes, 0);
    // The tail really is quiet at the end.
    let last = &sink.samples[sink.samples.len() - usize::try_from(SR / 2).unwrap() * 2..];
    assert!(last.iter().all(|x| x.abs() < 1e-4));
}

#[test]
fn repeated_renders_are_bit_identical() {
    let p = demo_song();
    let (a, _) = render_vec(&p, &opts());
    let (b, _) = render_vec(&p, &opts());
    assert!(a.samples == b.samples, "two renders differ");
}

/// A bare engine with the project's mixer and score, playing; the output is
/// the raw engine output (before the latency is cut), `frames` long.
fn live_setup(p: &Project, frames: usize) -> (Vec<f32>, usize) {
    let (mut engine, mut handle) = Engine::bare(EngineConfig { sample_rate: SR });
    let latency = engine.latency_frames();
    let mut batch = vec![Command::BatchBegin];
    batch.extend(build::mixer_commands(p, SR));
    batch.push(Command::SetScore(Arc::new(compile_all(p, SR))));
    batch.push(Command::Transport(TransportCmd::Play));
    batch.push(Command::BatchEnd);
    handle.send_batch(batch).unwrap();
    (render(&mut engine, frames, 512), latency)
}

#[test]
fn the_first_frames_are_the_engine_output_after_the_latency() {
    // The default pan law is -3 dB centre, so the comparison is against a
    // bare engine fed the same mixer, not against `Engine::new`.
    let p = one_note_project(None);
    let (sink, _) = render_vec(&p, &opts());
    let (raw, latency) = live_setup(&p, 2048);
    assert!(latency > 0);
    let n = 1024 * 2;
    assert!(raw[latency * 2..latency * 2 + n] == sink.samples[..n]);
}

/// A project with one track per `(slot, pitch)`, each playing its own pattern.
fn tracks_project(voices: &[(u8, u8)]) -> Project {
    let patterns = voices
        .iter()
        .zip(1u32..)
        .map(|(&(_, pitch), id)| pattern(id, BAR, 0.0, vec![note(0, 1920, pitch, 60)]))
        .collect();
    let tracks = voices
        .iter()
        .zip(1u32..)
        .map(|(&(slot, _), id)| track(id, slot, vec![clip(id, 0, BAR, 0)]))
        .collect();
    let mut p = project(&[(0, 120.0)], patterns, tracks, None);
    p.mixer.pan_law = project::model::PanLaw::Zero;
    p
}

#[test]
fn render_project_sounds_every_track() {
    let voices = [(0, 60), (1, 67), (2, 76)];
    let (all, _) = render_vec(&tracks_project(&voices), &opts());
    let singles: Vec<Vec<f32>> = voices
        .iter()
        .map(|&v| render_vec(&tracks_project(&[v]), &opts()).0.samples)
        .collect();
    let energy = |x: &[f32]| x.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>();
    assert!(singles.iter().all(|s| energy(s) > 0.0));
    // The limiter is idle at these levels, so the mix is the sum of the parts.
    let n = singles
        .iter()
        .map(Vec::len)
        .min()
        .unwrap()
        .min(all.samples.len());
    let worst = (0..n)
        .map(|i| {
            let sum: f32 = singles.iter().map(|s| s[i]).sum();
            (sum - all.samples[i]).abs()
        })
        .fold(0.0f32, f32::max);
    assert!(worst < 1e-4, "the mix differs from the sum by {worst}");
    assert!(energy(&all.samples) > 2.0 * energy(&singles[0]));
}

#[test]
fn render_project_matches_live_setup() {
    let mut p = tracks_project(&[(0, 60), (3, 67)]);
    add_return_with_eq(&mut p);
    let (sink, _) = render_vec(&p, &opts());
    let (raw, latency) = live_setup(&p, 12_000);
    let n = (12_000 - latency) * 2;
    assert!(raw[latency * 2..latency * 2 + n] == sink.samples[..n]);
}

/// Return 1 (slot 0) with a flat EQ, fed by a post-fader send from every track.
fn add_return_with_eq(p: &mut Project) {
    use project::ids::{ReturnId, Slot};
    use project::model::{EffectKind, InsertModel, ReturnModel, SendModel, StripModel};
    p.mixer.returns.push(ReturnModel {
        id: ReturnId(1),
        name: "Verb".into(),
        strip: StripModel {
            inserts: vec![InsertModel {
                kind: EffectKind::Eq,
                ..InsertModel::default()
            }],
            ..StripModel::default()
        },
        slot: Slot(0),
    });
    for t in &mut p.tracks {
        t.strip.sends.push(SendModel {
            to: ReturnId(1),
            level_db: -6.0,
            pre_fader: false,
        });
    }
}

#[test]
fn render_with_return_eq_and_sends_has_normal_latency_and_tail() {
    let plain = tracks_project(&[(0, 60)]);
    let mut with_return = plain.clone();
    add_return_with_eq(&mut with_return);
    let (a, sa) = render_vec(&plain, &opts());
    let (b, sb) = render_vec(&with_return, &opts());
    let first = |x: &VecSink| x.samples.iter().position(|v| v.abs() > 1e-6).unwrap();
    assert_eq!(first(&a), first(&b), "the return adds no latency");
    assert_eq!(sa.frames - sa.tail_frames, sb.frames - sb.tail_frames);
    assert!(
        sb.tail_frames < 10 * u64::from(SR),
        "the tail stays below the cap"
    );
}

#[test]
fn a_loop_in_the_project_does_not_make_the_render_wrap() {
    let looped = one_note_project(Some((0, BAR / 4)));
    let plain = one_note_project(None);
    let (a, sa) = render_vec(&looped, &opts());
    let (b, sb) = render_vec(&plain, &opts());
    assert_eq!(sa, sb);
    assert!(a.samples == b.samples);
}

#[test]
fn loop_range_renders_the_loop_once() {
    let p = demo_song();
    let l = p.loop_region.unwrap();
    let score = compile_all(&p, SR);
    let loop_frames =
        u64::try_from(frame_of(l.end, &score.tempo) - frame_of(l.start, &score.tempo)).unwrap();
    let o = RenderOptions {
        range: RenderRange::Loop,
        ..opts()
    };
    let (sink, stats) = render_vec(&p, &o);
    assert_eq!(stats.frames, loop_frames + stats.tail_frames);
    assert!(stats.peak > 0.05);
    assert!(sink.samples.iter().any(|&x| x != 0.0));
    // Notes after the loop end are cut, so the tail is just the release.
    assert!(
        stats.tail_frames < 3 * u64::from(SR),
        "tail {}",
        stats.tail_frames
    );
    assert_eq!(sink.samples.len() as u64, stats.frames * 2);
}

#[test]
fn loop_range_without_a_loop_is_an_error() {
    let mut p = demo_song();
    p.loop_region = None;
    let o = RenderOptions {
        range: RenderRange::Loop,
        ..opts()
    };
    let mut sink = VecSink::default();
    let err = render_project(&p, &o, &mut sink, None).unwrap_err();
    assert!(matches!(err, RenderError::NoLoop), "{err}");
    assert!(sink.samples.is_empty());
}

#[test]
fn an_empty_song_renders_a_short_silent_file() {
    let p = Project::default();
    let (sink, stats) = render_vec(&p, &opts());
    assert_eq!(stats.frames, u64::from(SR / 2));
    assert_eq!(stats.tail_frames, stats.frames);
    assert!(sink.samples.iter().all(|&x| x == 0.0));
    assert_eq!(stats.peak, 0.0);

    // No tail at all is allowed too.
    let none = RenderOptions {
        max_tail_s: 0.0,
        ..opts()
    };
    assert_eq!(render_vec(&p, &none).1.frames, 0);
}

#[test]
fn the_tail_is_capped_by_max_tail_s() {
    let p = one_note_project(None);
    let o = RenderOptions {
        max_tail_s: 0.1,
        ..opts()
    };
    let (_, stats) = render_vec(&p, &o);
    assert_eq!(stats.tail_frames, u64::from(SR / 10));
}

#[test]
fn progress_reaches_1000() {
    let progress = AtomicU32::new(7);
    let mut sink = VecSink::default();
    render_project(&one_note_project(None), &opts(), &mut sink, Some(&progress)).unwrap();
    assert_eq!(progress.load(Ordering::Relaxed), 1000);
    let empty = AtomicU32::new(7);
    render_project(&Project::default(), &opts(), &mut sink, Some(&empty)).unwrap();
    assert_eq!(empty.load(Ordering::Relaxed), 1000);
}

#[test]
fn other_sample_rates_work_and_zero_is_refused() {
    let p = one_note_project(None);
    let o = RenderOptions {
        sample_rate: 44_100,
        ..opts()
    };
    let (_, stats) = render_vec(&p, &o);
    assert!(stats.frames > 44_100 / 2);
    let zero = RenderOptions {
        sample_rate: 0,
        ..opts()
    };
    let mut sink = VecSink::default();
    assert!(matches!(
        render_project(&p, &zero, &mut sink, None),
        Err(RenderError::BadOptions(_))
    ));
}

/// Records the progress value at every sink write.
struct WriteProgressSink<'a> {
    progress: &'a AtomicU32,
    seen: Vec<u32>,
}

impl AudioSink for WriteProgressSink<'_> {
    fn write(&mut self, _: &[f32]) -> std::io::Result<()> {
        self.seen.push(self.progress.load(Ordering::Relaxed));
        Ok(())
    }
    fn finish(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn an_empty_range_reports_full_progress_while_the_tail_renders() {
    let progress = AtomicU32::new(0);
    let mut sink = WriteProgressSink {
        progress: &progress,
        seen: Vec::new(),
    };
    render_project(&Project::default(), &opts(), &mut sink, Some(&progress)).unwrap();
    // The first write still sees the initial 0; progress is reported after
    // each chunk's write.
    assert!(sink.seen.len() > 2, "{:?}", sink.seen);
    assert!(sink.seen[1..].iter().all(|&v| v == 1000), "{:?}", sink.seen);
    assert_eq!(progress.load(Ordering::Relaxed), 1000);
}

#[derive(Debug)]
struct FailingSink;

impl AudioSink for FailingSink {
    fn write(&mut self, _: &[f32]) -> std::io::Result<()> {
        Err(std::io::Error::other("disk full"))
    }
    fn finish(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn a_failing_sink_reports_an_io_error() {
    let err = render_project(&demo_song(), &opts(), &mut FailingSink, None).unwrap_err();
    assert!(matches!(err, RenderError::Io(_)));
    assert!(err.to_string().contains("disk full"));
}

fn read_wav(bytes: Vec<u8>) -> (hound::WavSpec, Vec<i32>, Vec<f32>) {
    let mut r = hound::WavReader::new(Cursor::new(bytes)).expect("valid wav");
    let spec = r.spec();
    match spec.sample_format {
        hound::SampleFormat::Int => (
            spec,
            r.samples::<i32>().map(Result::unwrap).collect(),
            vec![],
        ),
        hound::SampleFormat::Float => (
            spec,
            vec![],
            r.samples::<f32>().map(Result::unwrap).collect(),
        ),
    }
}

fn wav_bytes(depth: BitDepth, samples: &[f32]) -> Vec<u8> {
    let mut cursor = Cursor::new(Vec::new());
    let mut sink = WavSink::new(&mut cursor, SR, depth).unwrap();
    sink.write(samples).unwrap();
    sink.finish().unwrap();
    drop(sink);
    cursor.into_inner()
}

#[test]
fn float_wav_is_exact() {
    let samples = [0.0, 1.0, -0.5, 0.25, 1.5, -2.0];
    let (spec, _, floats) = read_wav(wav_bytes(BitDepth::F32, &samples));
    assert_eq!(
        (spec.channels, spec.sample_rate, spec.bits_per_sample),
        (2, SR, 32)
    );
    assert_eq!(floats, samples);
}

#[test]
fn int_wav_is_dithered_by_one_lsb_and_clamped() {
    for (depth, bits) in [(BitDepth::I16, 16u32), (BitDepth::I24, 24)] {
        let scale = f64::from(1u32 << (bits - 1));
        let samples: Vec<f32> = (0..4000).map(|i| (i as f32 * 0.37).sin() * 0.8).collect();
        let (spec, ints, _) = read_wav(wav_bytes(depth, &samples));
        assert_eq!(u32::from(spec.bits_per_sample), bits);
        assert_eq!(ints.len(), samples.len());
        let mut off_exact = 0;
        for (&x, &i) in samples.iter().zip(&ints) {
            let err = (f64::from(i) - f64::from(x) * scale).abs();
            assert!(err <= 1.5, "{bits} bit: error {err} LSB");
            off_exact += usize::from(err > 0.5);
        }
        assert!(off_exact > 100, "dither should move many samples");

        // Full scale and beyond clamp to the integer range, NaN to 0.
        let (_, ints, _) = read_wav(wav_bytes(depth, &[1.0, -1.0, 9.0, -9.0, f32::NAN, 0.0]));
        let max = (1i32 << (bits - 1)) - 1;
        assert!(ints[0] >= max - 1 && ints[0] <= max);
        assert!(ints[1] <= -max && ints[1] >= -max - 1);
        assert_eq!(ints[2], max);
        assert_eq!(ints[3], -max - 1);
        assert!(ints[4].abs() <= 1 && ints[5].abs() <= 1);
    }
}

#[test]
fn dither_is_seeded_per_sink() {
    let samples: Vec<f32> = (0..1000).map(|i| (i as f32 * 0.1).sin() * 0.3).collect();
    let a = wav_bytes(BitDepth::I16, &samples);
    let b = wav_bytes(BitDepth::I16, &samples);
    assert_eq!(a, b);
    // Silence still carries the dither (TPDF of one LSB: -1, 0 or 1).
    let (_, ints, _) = read_wav(wav_bytes(BitDepth::I16, &[0.0; 2000]));
    assert!(ints.iter().all(|&i| (-1..=1).contains(&i)));
    assert!(ints.iter().any(|&i| i != 0));
}

#[test]
fn finish_is_idempotent_and_write_after_finish_fails() {
    let mut cursor = Cursor::new(Vec::new());
    let mut sink = WavSink::new(&mut cursor, SR, BitDepth::F32).unwrap();
    sink.write(&[0.5, -0.5]).unwrap();
    sink.finish().unwrap();
    sink.finish().unwrap();
    assert!(sink.write(&[0.0, 0.0]).is_err());
    drop(sink);
    let (_, _, floats) = read_wav(cursor.into_inner());
    assert_eq!(floats, [0.5, -0.5]);
}

#[test]
fn a_dropped_sink_still_leaves_a_valid_header() {
    let dir = scratch_dir("drop");
    let path = dir.join("dropped.wav");
    {
        let mut sink = WavSink::create(&path, SR, BitDepth::I16).unwrap();
        sink.write(&[0.5; 4000]).unwrap();
        // No finish(): hound updates the header when the writer is dropped.
    }
    let r = hound::WavReader::open(&path).unwrap();
    assert_eq!(r.len(), 4000);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wav_exports_are_bit_identical_and_match_the_vec_render() {
    let dir = scratch_dir("files");
    let p = demo_song();
    let (vec, stats) = render_vec(&p, &opts());
    for depth in [BitDepth::F32, BitDepth::I16, BitDepth::I24] {
        let o = RenderOptions { depth, ..opts() };
        let a = dir.join("a.wav");
        let sa = render_project_to_wav(&p, &o, &a, None).unwrap();
        assert_eq!(sa, stats);
        let r = hound::WavReader::open(&a).unwrap();
        assert_eq!(u64::from(r.len()), stats.frames * 2);
        assert_eq!(r.spec().sample_rate, SR);
        if depth == BitDepth::F32 {
            let floats: Vec<f32> = r.into_samples::<f32>().map(Result::unwrap).collect();
            assert!(floats == vec.samples);
        } else {
            // Rendering again gives the same bytes (the dither restarts).
            let b = dir.join("b.wav");
            render_project_to_wav(&p, &o, &b, None).unwrap();
            let (bytes_a, bytes_b) = (std::fs::read(&a).unwrap(), std::fs::read(&b).unwrap());
            assert!(bytes_a == bytes_b, "{depth:?}: exports differ");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn zero_sample_rate_is_refused_before_a_file_is_created() {
    let dir = scratch_dir("zero-rate");
    let path = dir.join("zero.wav");
    let zero = RenderOptions {
        sample_rate: 0,
        ..opts()
    };
    let err = render_project_to_wav(&one_note_project(None), &zero, &path, None).unwrap_err();
    assert!(matches!(err, RenderError::BadOptions(_)));
    assert!(!path.exists());
    let mut cursor = Cursor::new(Vec::new());
    let err = WavSink::new(&mut cursor, 0, BitDepth::F32).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    std::fs::remove_dir_all(dir).unwrap();
}

#[derive(Debug, Default)]
struct FailingFinish;

impl AudioSink for FailingFinish {
    fn write(&mut self, _: &[f32]) -> std::io::Result<()> {
        Ok(())
    }
    fn finish(&mut self) -> std::io::Result<()> {
        Err(std::io::Error::other("cannot finalize"))
    }
}

#[test]
fn a_failing_finish_is_an_error() {
    let err =
        render_project(&one_note_project(None), &opts(), &mut FailingFinish, None).unwrap_err();
    assert!(matches!(err, RenderError::Io(_)));
    assert!(err.to_string().contains("cannot finalize"));
}

#[test]
fn slot0_patch_is_the_patch_of_the_track_in_slot_0() {
    use engine::offline::slot0_patch;
    use engine::synth::{SynthPatch, compile_patch};
    use project::ids::PatchId;
    use project::model::InstrumentRef;
    use project::patch::PatchSpec;

    let spec = |id: u32, voices: u8| {
        let mut p = PatchSpec {
            id: PatchId(id),
            voices,
            ..PatchSpec::default()
        };
        p.filter.cutoff_hz = 300.0 * f32::from(voices);
        p
    };
    let (p5, p6) = (spec(5, 3), spec(6, 7));
    let with_patch = |slot: u8, id: u32| {
        let mut t = track(u32::from(slot) + 1, slot, vec![]);
        t.instrument = InstrumentRef::Synth(PatchId(id));
        t
    };
    let mut p = project(
        &[(0, 120.0)],
        vec![],
        vec![with_patch(1, 6), with_patch(0, 5)],
        None,
    );
    p.patches = vec![p6.clone(), p5.clone()];
    assert_eq!(slot0_patch(&p), compile_patch(&p5));
    assert_ne!(slot0_patch(&p), compile_patch(&p6));
    assert_ne!(slot0_patch(&p), SynthPatch::default());

    // No track in slot 0, or a missing patch: the default patch.
    p.tracks.retain(|t| t.slot != project::ids::Slot(0));
    assert_eq!(slot0_patch(&p), SynthPatch::default());
    let q = project(&[(0, 120.0)], vec![], vec![with_patch(0, 99)], None);
    assert_eq!(slot0_patch(&q), SynthPatch::default());

    // And the render uses it: a different patch sounds different.
    let mut a = one_note_project(None);
    a.patches = vec![p5.clone()];
    a.tracks[0].instrument = InstrumentRef::Synth(PatchId(5));
    let (with, _) = render_vec(&a, &opts());
    let (without, _) = render_vec(&one_note_project(None), &opts());
    assert!(with.samples != without.samples);
}

#[test]
fn a_loop_render_cuts_notes_at_the_loop_end() {
    // Loop 0..2000 ticks: a note crossing the end (1500..2500) and a note
    // exactly at the end (2000..2500). The loop render must equal a render of
    // a project holding only what lies inside the loop.
    let make = |notes: Vec<project::model::Note>| {
        project(
            &[(0, 120.0)],
            vec![pattern(1, BAR, 0.0, notes)],
            vec![track(1, 0, vec![clip(1, 0, BAR, 0)])],
            Some((0, 2000)),
        )
    };
    let full = make(vec![
        note(0, 1000, 69, 100),
        note(1500, 1000, 64, 100),
        note(2000, 500, 72, 100),
    ]);
    let inside = make(vec![note(0, 1000, 69, 100), note(1500, 500, 64, 100)]);
    let o = RenderOptions {
        range: RenderRange::Loop,
        ..opts()
    };
    let (a, sa) = render_vec(&full, &o);
    let (b, sb) = render_vec(&inside, &o);
    assert_eq!(sa, sb);
    assert!(a.samples == b.samples, "the loop render leaked notes");
    assert!(sa.peak > 0.05);
}

/// A sink that records the progress value seen at every write.
struct ProgressSink<'a> {
    progress: &'a AtomicU32,
    seen: Vec<(u64, u32)>,
    frames: u64,
}

impl AudioSink for ProgressSink<'_> {
    fn write(&mut self, interleaved: &[f32]) -> std::io::Result<()> {
        self.seen
            .push((self.frames, self.progress.load(Ordering::Relaxed)));
        self.frames += interleaved.len() as u64 / 2;
        Ok(())
    }
    fn finish(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
fn progress_counts_the_range_per_mille_and_stays_in_bounds_during_the_tail() {
    let p = one_note_project(None);
    let score = compile_all(&p, SR);
    let range = u64::try_from(frame_of(score.song_end, &score.tempo)).unwrap();
    let progress = AtomicU32::new(500); // stale: the render resets it first
    let mut sink = ProgressSink {
        progress: &progress,
        seen: Vec::new(),
        frames: 0,
    };
    let stats = render_project(&p, &opts(), &mut sink, Some(&progress)).unwrap();
    assert!(stats.tail_frames > 0, "the test needs a tail");
    assert_eq!(sink.seen[0], (0, 0), "starts at 0");
    // Each write sees the report of the writes before it.
    let mut previous = 0;
    for &(frames_before, seen) in &sink.seen {
        let expect = u32::try_from(frames_before.min(range) * 1000 / range).unwrap();
        assert_eq!(seen, expect, "after {frames_before} frames");
        assert!(seen >= previous && seen <= 1000);
        previous = seen;
    }
    let (frames_before, seen) = *sink.seen.last().unwrap();
    assert!(frames_before > range && seen == 1000, "tail reached 1000");
    assert!(sink.seen.iter().any(|&(f, s)| f > range / 3 && s < 1000));
    assert_eq!(progress.load(Ordering::Relaxed), 1000);
}

#[test]
fn dither_runs_on_across_writes_and_has_a_fixed_seed() {
    let silence = [0.0f32; 4000];
    let one = wav_bytes(BitDepth::I16, &silence);
    let split = {
        let mut cursor = Cursor::new(Vec::new());
        let mut sink = WavSink::new(&mut cursor, SR, BitDepth::I16).unwrap();
        sink.write(&silence[..2000]).unwrap();
        sink.write(&silence[2000..]).unwrap();
        sink.finish().unwrap();
        drop(sink);
        cursor.into_inner()
    };
    assert_eq!(one, split, "chunking does not change the output");
    let (_, ints, _) = read_wav(one);
    assert!(ints[..2000] != ints[2000..], "the halves differ");
    // Golden values: a change here changes every dithered export.
    assert_eq!(ints[..16], GOLDEN_DITHER);
}

const GOLDEN_DITHER: [i32; 16] = [0, 0, 0, 0, 0, -1, -1, 0, 0, 1, 0, 0, 0, 0, 0, 0];
