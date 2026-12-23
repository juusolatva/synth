//! Offline rendering through the same [`Engine::process`] as live playback
//! (PLAN.md 7.3).
//!
//! * [`render`] is the small harness the tests use: it fills a buffer of a
//!   given length with callbacks of a chosen size.
//! * [`render_project`] exports a whole [`Project`]: it compiles the song,
//!   builds a fresh engine, renders the song (or its loop region) plus a tail,
//!   and streams the audio into an [`AudioSink`].
//! * [`VecSink`] and [`WavSink`] are the sinks. WAV output is 32-bit float or
//!   16/24-bit integer with seeded TPDF dither, so repeated exports on one
//!   machine are bit-identical.
//!
//! Only the [`Engine::process`] calls run in the audio scope. Garbage
//! collection, event polling and sink writes happen between them, on the
//! "UI" side, so a sink may allocate and do I/O freely.
//!
//! An export builds the same mixer as live playback ([`crate::build::mixer_commands`]),
//! so every track, return and master insert is in the file.

use std::fmt;
use std::fs::File;
use std::io::{self, BufWriter, Seek, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use hound::{SampleFormat, WavSpec, WavWriter};
use project::compile::{Score, ScoreEvent, TrackScore, compile_all};
use project::ids::Slot;
use project::model::{InstrumentRef, Project};
use project::timing::{Tick, frame_of};

use crate::synth::{SynthPatch, compile_patch};
use crate::{Command, Engine, EngineConfig, TransportCmd};

/// Renders `frames` frames of interleaved stereo by calling
/// [`Engine::process`] with buffers of `callback_frames` frames (the last call
/// may be shorter). Allocates the output up front, outside the audio scope.
///
/// # Panics
/// If `callback_frames` is zero.
pub fn render(engine: &mut Engine, frames: usize, callback_frames: usize) -> Vec<f32> {
    assert!(callback_frames > 0, "callback_frames must be at least 1");
    let mut out = vec![0.0; frames * 2];
    for chunk in out.chunks_mut(callback_frames * 2) {
        engine.process(chunk);
    }
    out
}

/// Where rendered audio goes (PLAN.md 7.3). WAV is the first implementation;
/// FLAC or Opus sinks can follow without touching the renderer.
pub trait AudioSink {
    /// Appends interleaved stereo frames (`L R L R ...`, even length).
    fn write(&mut self, interleaved: &[f32]) -> io::Result<()>;

    /// Completes the output (for a file: writes the header and flushes) and
    /// reports any error. Calling it again is a no-op that returns `Ok`.
    fn finish(&mut self) -> io::Result<()>;
}

/// A sink that keeps the samples in memory (tests, previews).
#[derive(Debug, Default, Clone, PartialEq)]
pub struct VecSink {
    /// Everything written so far, interleaved.
    pub samples: Vec<f32>,
    /// Whether [`AudioSink::finish`] was called.
    pub finished: bool,
}

impl AudioSink for VecSink {
    fn write(&mut self, interleaved: &[f32]) -> io::Result<()> {
        self.samples.extend_from_slice(interleaved);
        Ok(())
    }

    fn finish(&mut self) -> io::Result<()> {
        self.finished = true;
        Ok(())
    }
}

/// Sample format of a WAV export.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum BitDepth {
    /// 32-bit IEEE float, written as is.
    #[default]
    F32,
    /// 16-bit integer with TPDF dither.
    I16,
    /// 24-bit integer with TPDF dither.
    I24,
}

impl BitDepth {
    fn bits(self) -> u16 {
        match self {
            Self::F32 => 32,
            Self::I16 => 16,
            Self::I24 => 24,
        }
    }
}

/// Seed of the dither generator. Fixed, so exports repeat exactly.
const DITHER_SEED: u64 = 0x9E37_79B9_7F4A_7C15;

/// A seeded xorshift64* generator for dither (never `rand`: PLAN.md 7.3).
#[derive(Debug, Clone)]
struct Dither(u64);

impl Dither {
    fn new() -> Self {
        Self(DITHER_SEED)
    }

    /// A uniform value in `[0, 1)` with 24 random bits.
    fn uniform(&mut self) -> f64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        let r = x.wrapping_mul(0x2545_F491_4F6C_DD1D);
        (r >> 40) as f64 / (1u64 << 24) as f64
    }

    /// Quantizes `x` (full scale is 1.0) to a signed integer with `bits` bits:
    /// `x * 2^(bits-1)` plus TPDF dither of one LSB peak (`r1 - r2`, both
    /// uniform), rounded and clamped to the integer range.
    fn quantize(&mut self, x: f32, bits: u16) -> i32 {
        let scale = f64::from(1u32 << (bits - 1));
        let dither = self.uniform() - self.uniform();
        let v = (f64::from(x) * scale + dither).round();
        // NaN clamps to NaN and then casts to 0.
        v.clamp(-scale, scale - 1.0) as i32
    }
}

fn to_io_error(e: hound::Error) -> io::Error {
    match e {
        hound::Error::IoError(e) => e,
        other => io::Error::other(other),
    }
}

/// Writes interleaved stereo as a WAV file (hound 3.5).
///
/// hound updates the header when its writer is dropped, so a sink dropped
/// without [`AudioSink::finish`] (an error path, a panic elsewhere) still
/// leaves a valid file; only the error report is lost. `finish` calls
/// `finalize()` and returns its error, and a second call does nothing.
///
/// The dither generator is created per sink with a fixed seed.
pub struct WavSink<W: Write + Seek> {
    writer: Option<WavWriter<W>>,
    depth: BitDepth,
    dither: Dither,
}

impl<W: Write + Seek> fmt::Debug for WavSink<W> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("WavSink")
            .field("open", &self.writer.is_some())
            .field("depth", &self.depth)
            .finish_non_exhaustive()
    }
}

impl<W: Write + Seek> WavSink<W> {
    /// A sink writing a stereo WAV at `sample_rate` into `writer`.
    pub fn new(writer: W, sample_rate: u32, depth: BitDepth) -> io::Result<Self> {
        if sample_rate == 0 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "the sample rate is 0",
            ));
        }
        let spec = WavSpec {
            channels: 2,
            sample_rate,
            bits_per_sample: depth.bits(),
            sample_format: match depth {
                BitDepth::F32 => SampleFormat::Float,
                BitDepth::I16 | BitDepth::I24 => SampleFormat::Int,
            },
        };
        Ok(Self {
            writer: Some(WavWriter::new(writer, spec).map_err(to_io_error)?),
            depth,
            dither: Dither::new(),
        })
    }
}

impl WavSink<BufWriter<File>> {
    /// A sink writing a stereo WAV file at `path` (created or truncated).
    pub fn create(path: &Path, sample_rate: u32, depth: BitDepth) -> io::Result<Self> {
        Self::new(BufWriter::new(File::create(path)?), sample_rate, depth)
    }
}

impl<W: Write + Seek> AudioSink for WavSink<W> {
    fn write(&mut self, interleaved: &[f32]) -> io::Result<()> {
        let Some(w) = self.writer.as_mut() else {
            return Err(io::Error::other("the WAV sink is already finished"));
        };
        match self.depth {
            BitDepth::F32 => {
                for &x in interleaved {
                    w.write_sample(x).map_err(to_io_error)?;
                }
            }
            BitDepth::I16 => {
                for &x in interleaved {
                    // The value is clamped to the 16-bit range.
                    let v = self.dither.quantize(x, 16) as i16;
                    w.write_sample(v).map_err(to_io_error)?;
                }
            }
            BitDepth::I24 => {
                for &x in interleaved {
                    let v = self.dither.quantize(x, 24);
                    w.write_sample(v).map_err(to_io_error)?;
                }
            }
        }
        Ok(())
    }

    fn finish(&mut self) -> io::Result<()> {
        match self.writer.take() {
            Some(w) => w.finalize().map_err(to_io_error),
            None => Ok(()),
        }
    }
}

/// Which part of the project to render.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum RenderRange {
    /// From tick 0 to the song end.
    #[default]
    Song,
    /// The loop region once (an error if the project has none).
    Loop,
}

/// Settings of an export.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderOptions {
    /// Output sample rate in Hz.
    pub sample_rate: u32,
    /// Song or loop region.
    pub range: RenderRange,
    /// Longest tail after the range, in seconds.
    pub max_tail_s: f32,
    /// Sample format, used by [`render_project_to_wav`].
    pub depth: BitDepth,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            range: RenderRange::Song,
            max_tail_s: 10.0,
            depth: BitDepth::F32,
        }
    }
}

/// What a render produced.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RenderStats {
    /// Frames written to the sink (range plus tail).
    pub frames: u64,
    /// Of those, frames after the range end.
    pub tail_frames: u64,
    /// Largest absolute sample written (linear).
    pub peak: f32,
    /// Non-finite samples the master guard replaced.
    pub non_finite_samples: u32,
    /// Limiter ceiling overshoots (should be 0).
    pub limiter_overshoots: u32,
    /// Notes the sequencer had to drop (overflow).
    pub dropped_notes: u32,
}

impl RenderStats {
    /// The peak in dBFS (`-inf` for silence).
    #[must_use]
    pub fn peak_dbfs(&self) -> f32 {
        dsp::db::gain_to_db(self.peak)
    }
}

/// Why a render failed.
#[derive(Debug)]
pub enum RenderError {
    /// The sink failed (disk full, bad path, ...).
    Io(io::Error),
    /// [`RenderRange::Loop`] on a project without a loop region.
    NoLoop,
    /// The options cannot be rendered (for example a sample rate of 0).
    BadOptions(&'static str),
}

impl fmt::Display for RenderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "writing the audio failed: {e}"),
            Self::NoLoop => f.write_str("the project has no loop region to render"),
            Self::BadOptions(why) => write!(f, "invalid render options: {why}"),
        }
    }
}

impl std::error::Error for RenderError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

impl From<io::Error> for RenderError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

/// Frames per `process` call of an export (eight internal blocks).
const RENDER_CHUNK_FRAMES: usize = 512;

/// A tail ends when the output stays below this (-80 dBFS) ...
const TAIL_SILENCE_PEAK: f32 = 1e-4;

/// ... for this many seconds.
const TAIL_SILENCE_S: f32 = 0.5;

/// The compiled patch of the track in slot 0, or the default patch when there
/// is no such track or patch or it plays a drum kit (a fallback for tools that use `Engine::new`).
pub fn slot0_patch(project: &Project) -> SynthPatch {
    project
        .tracks
        .iter()
        .find(|t| t.slot == Slot(0))
        .and_then(|t| match t.instrument {
            InstrumentRef::Synth(id) => project.patch(id),
            InstrumentRef::DrumKit(_) => None,
        })
        .map_or_else(SynthPatch::default, compile_patch)
}

/// Cuts every track of `score` at `end`: events starting at or after it are
/// removed and longer notes end there, so a loop render releases its notes at
/// the loop end instead of playing on into the song after the loop.
fn cut_score_at(score: &mut Score, end: Tick) {
    for slot in score.tracks.iter_mut().flatten() {
        let events: Box<[ScoreEvent]> = slot
            .events
            .iter()
            .filter(|e| e.tick < end)
            .map(|e| {
                let room = u32::try_from(end - e.tick).unwrap_or(u32::MAX);
                ScoreEvent {
                    len_ticks: e.len_ticks.min(room),
                    ..*e
                }
            })
            .collect();
        *slot = Arc::new(TrackScore { events });
    }
}

/// Tracks the tail: where it starts, how long it is and how long the output
/// has been quiet.
#[derive(Debug)]
struct Tail {
    quiet_frames: u64,
    quiet_needed: u64,
    max_frames: u64,
    frames: u64,
}

impl Tail {
    fn new(sample_rate: u32, max_tail_s: f32) -> Self {
        let rate = f64::from(sample_rate);
        Self {
            quiet_frames: 0,
            quiet_needed: (rate * f64::from(TAIL_SILENCE_S)).ceil() as u64,
            // A NaN or negative length means no tail.
            max_frames: (rate * f64::from(max_tail_s.max(0.0))) as u64,
            frames: 0,
        }
    }

    fn is_over(&self) -> bool {
        self.frames >= self.max_frames || self.quiet_frames >= self.quiet_needed
    }

    fn accept(&mut self, frame: [f32; 2]) {
        self.frames += 1;
        if frame[0].abs() < TAIL_SILENCE_PEAK && frame[1].abs() < TAIL_SILENCE_PEAK {
            self.quiet_frames += 1;
        } else {
            self.quiet_frames = 0;
        }
    }
}

/// Frames written and the output peak so far, for a range of `range_frames`.
struct Totals {
    range_frames: u64,
    written: u64,
    peak: f32,
}

/// Takes the frames of `buf` from `skip` on into `totals`, feeding the tail
/// detector once the range is done. Returns the end frame index of the part
/// to write and whether the render is over.
fn scan_chunk(buf: &[f32], skip: usize, tail: &mut Tail, totals: &mut Totals) -> (usize, bool) {
    let mut end = skip;
    for frame in buf.as_chunks::<2>().0.iter().skip(skip) {
        let past_range = totals.written >= totals.range_frames;
        if past_range && tail.is_over() {
            return (end, true);
        }
        if past_range {
            tail.accept(*frame);
        }
        totals.peak = totals.peak.max(frame[0].abs()).max(frame[1].abs());
        totals.written += 1;
        end += 1;
    }
    (end, false)
}

/// The loop start to seek to (loop render) and the frames of the range. A loop
/// render cuts the score at the loop end.
fn plan_range(score: &mut Score, range: RenderRange) -> Result<(Option<Tick>, u64), RenderError> {
    let loop_region = score.loop_region.take();
    let (seek_to, range_frames) = match range {
        RenderRange::Song => (None, frame_of(score.song_end, &score.tempo)),
        RenderRange::Loop => {
            let (start, end) = loop_region.ok_or(RenderError::NoLoop)?;
            let frames = frame_of(end, &score.tempo) - frame_of(start, &score.tempo);
            cut_score_at(score, end);
            (Some(start), frames)
        }
    };
    Ok((seek_to, u64::try_from(range_frames).unwrap_or(0)))
}

/// The one batch that sets up a bare engine: mixer, routing, score, transport.
fn setup_batch(
    project: &Project,
    options: &RenderOptions,
    score: Score,
    seek_to: Option<Tick>,
) -> Result<Vec<Command>, RenderError> {
    let routing = crate::build::routing_command(project)
        .map_err(|_| RenderError::BadOptions("invalid routing"))?;
    let mut setup = vec![Command::BatchBegin];
    setup.extend(crate::build::mixer_commands_from(
        &project.mixer_snapshot(),
        options.sample_rate,
    ));
    setup.push(routing);
    setup.push(Command::SettleMixer);
    setup.push(Command::SetScore(Arc::new(score)));
    if let Some(tick) = seek_to {
        setup.push(Command::Transport(TransportCmd::Seek(tick)));
    }
    setup.push(Command::Transport(TransportCmd::Play));
    setup.push(Command::BatchEnd);
    Ok(setup)
}

/// Renders `project` into `sink` (PLAN.md 7.3).
///
/// Compiles the project at `options.sample_rate`, builds a fresh [`Engine::bare`]
/// with the mixer of the project (`build::mixer_commands`), removes the loop from the score so
/// the render never wraps, and queues `SetScore`, `Play` (and a `Seek` to the
/// loop start for [`RenderRange::Loop`]) before the first `process` call. It
/// then calls `process` with 512 frames at a time until the range end, and
/// goes on until the output has stayed below -80 dBFS for 0.5 s or
/// `max_tail_s` is reached. For a loop render the score is cut at the loop
/// end: later notes are removed and sounding ones end there. The first [`Engine::latency_frames`] frames (the
/// limiter lookahead) are discarded, so the audio lines up with the song and
/// the delayed end of the last notes lands in the tail.
///
/// Garbage collection, event polling and `sink` writes happen between
/// `process` calls, outside the audio scope. `sink.finish()` is called on
/// success only; on an error the sink is left as is (a [`WavSink`] still
/// finalizes its header when dropped).
///
/// `progress` receives the per-mille (`0..=1000`) of the range part rendered
/// (1000 throughout for an empty range), and 1000 when done. Repeated renders are bit-identical.
///
/// A song that ends at tick 0 renders only a short silent tail.
pub fn render_project(
    project: &Project,
    options: &RenderOptions,
    sink: &mut dyn AudioSink,
    progress: Option<&AtomicU32>,
) -> Result<RenderStats, RenderError> {
    if options.sample_rate == 0 {
        return Err(RenderError::BadOptions("the sample rate is 0"));
    }
    let report = |per_mille: u32| {
        if let Some(p) = progress {
            p.store(per_mille, Ordering::Relaxed);
        }
    };
    report(0);

    let mut score = compile_all(project, options.sample_rate);
    let (seek_to, range_frames) = plan_range(&mut score, options.range)?;

    let setup = setup_batch(project, options, score, seek_to)?;
    let (mut engine, mut handle) = Engine::bare(EngineConfig {
        sample_rate: options.sample_rate,
    });
    if handle.send_batch(setup).is_err() {
        return Err(RenderError::BadOptions("the command queue is full"));
    }

    let mut buf = vec![0.0f32; RENDER_CHUNK_FRAMES * 2];
    let mut to_discard = engine.latency_frames();
    let mut tail = Tail::new(options.sample_rate, options.max_tail_s);
    let mut totals = Totals {
        range_frames,
        written: 0,
        peak: 0.0,
    };
    loop {
        engine.process(&mut buf);
        handle.collect_garbage();
        while handle.poll_event().is_some() {}

        let skip = to_discard.min(RENDER_CHUNK_FRAMES);
        to_discard -= skip;
        let (end, finished) = scan_chunk(&buf, skip, &mut tail, &mut totals);
        if end > skip {
            sink.write(&buf[skip * 2..end * 2])?;
        }
        // An empty range counts as fully rendered (the rest is tail).
        let done = (totals.written.min(range_frames) * 1000)
            .checked_div(range_frames)
            .unwrap_or(1000);
        report(u32::try_from(done).unwrap_or(1000));
        if finished {
            break;
        }
    }
    sink.finish()?;
    report(1000);
    let (written, peak) = (totals.written, totals.peak);

    let shared = &handle.shared;
    Ok(RenderStats {
        frames: written,
        tail_frames: tail.frames,
        peak,
        non_finite_samples: shared.non_finite_samples(),
        limiter_overshoots: shared.limiter_overshoots(),
        dropped_notes: shared.dropped_notes(),
    })
}

/// Renders `project` to a WAV file at `path` with `options.depth`.
///
/// A failed render leaves the (partial) file in place; delete it if needed.
pub fn render_project_to_wav(
    project: &Project,
    options: &RenderOptions,
    path: &Path,
    progress: Option<&AtomicU32>,
) -> Result<RenderStats, RenderError> {
    if options.sample_rate == 0 {
        return Err(RenderError::BadOptions("the sample rate is 0"));
    }
    let mut sink = WavSink::create(path, options.sample_rate, options.depth)?;
    render_project(project, options, &mut sink, progress)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tail_threshold_is_minus_80_dbfs_on_either_channel() {
        let mut t = Tail::new(48_000, 10.0);
        assert_eq!(t.quiet_needed, 24_000);
        t.accept([5e-5, 5e-5]);
        t.accept([5e-5, -5e-5]);
        assert_eq!(t.quiet_frames, 2, "half the threshold is quiet");
        t.accept([2e-4, 0.0]);
        assert_eq!(t.quiet_frames, 0, "a loud left channel resets");
        t.accept([5e-5, 5e-5]);
        t.accept([0.0, 2e-4]);
        assert_eq!(t.quiet_frames, 0, "a loud right channel resets");
        t.accept([5e-5, 5e-5]);
        t.accept([TAIL_SILENCE_PEAK, 0.0]);
        assert_eq!(t.quiet_frames, 0, "exactly the threshold is loud");
        assert_eq!(t.frames, 7);
        assert!(!t.is_over());
    }

    #[test]
    fn the_tail_ends_after_enough_quiet_or_at_the_cap() {
        let mut t = Tail::new(1000, 10.0);
        for _ in 0..499 {
            t.accept([0.0, 0.0]);
        }
        assert!(!t.is_over());
        t.accept([0.0, 0.0]);
        assert!(t.is_over(), "0.5 s of quiet");
        let mut t = Tail::new(1000, 0.05);
        for _ in 0..49 {
            t.accept([1.0, 1.0]);
        }
        assert!(!t.is_over());
        t.accept([1.0, 1.0]);
        assert!(t.is_over(), "the cap");
    }
}
