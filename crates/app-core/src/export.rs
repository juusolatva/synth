//! `:export`: the song as a WAV file, rendered on its own thread from a copy of
//! the project by the engine's offline renderer. It hears nothing of the live
//! engine, so no metronome and no played keys. The file replaces its target
//! only when the render is complete ([`engine::offline::write_wav`]).

use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::thread::{self, JoinHandle};

use engine::crash::CrashBank;
use engine::offline::{
    BitDepth, ExportWatch, RenderError, RenderOptions, RenderRange, RenderStats, check_wav_export,
    write_wav,
};
use project::Project;

use crate::app::App;
use crate::file_ops::same_file;

/// What `:export[!] [loop] [16|24|32] [44100|48000] [PATH]` asks for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ExportRequest {
    /// `:export!`: replace an existing file.
    pub(crate) force: bool,
    pub(crate) options: RenderOptions,
    /// `None`: the song file's name with `.wav`.
    pub(crate) path: Option<String>,
}

/// The whole song as 24-bit at 48 kHz, unless the command says otherwise.
fn default_options() -> RenderOptions {
    RenderOptions {
        depth: BitDepth::I24,
        ..RenderOptions::default()
    }
}

/// The argument of `:export`. The options come first, each at most once; the
/// rest of the line is the path.
pub(crate) fn parse_request(force: bool, arg: &str) -> ExportRequest {
    let mut options = default_options();
    let mut given = [false; 3];
    let mut rest = arg;
    loop {
        let (word, tail) = rest.split_once(char::is_whitespace).unwrap_or((rest, ""));
        let kind = match word {
            "loop" => 0,
            "16" | "24" | "32" => 1,
            "44100" | "48000" => 2,
            _ => break,
        };
        if std::mem::replace(&mut given[kind], true) {
            break;
        }
        match word {
            "loop" => options.range = RenderRange::Loop,
            "16" => options.depth = BitDepth::I16,
            "24" => options.depth = BitDepth::I24,
            "32" => options.depth = BitDepth::F32,
            "44100" => options.sample_rate = 44_100,
            _ => options.sample_rate = 48_000,
        }
        rest = tail.trim_start();
    }
    ExportRequest {
        force,
        options,
        path: (!rest.is_empty()).then(|| rest.to_owned()),
    }
}

/// `song.song.ron` gives `song.wav`, next to the song.
fn default_path(song: &Path) -> PathBuf {
    let stem = song
        .file_name()
        .and_then(OsStr::to_str)
        .and_then(|n| n.strip_suffix(".song.ron"));
    match stem {
        Some(stem) => song.with_file_name(format!("{stem}.wav")),
        None => song.with_extension("wav"),
    }
}

/// Where the export goes and under which name it is reported.
struct Destination {
    named: PathBuf,
    /// `named` with symlinks resolved: the file that is written.
    target: PathBuf,
}

/// What the render thread is given.
struct Work {
    project: Project,
    options: RenderOptions,
    target: PathBuf,
    /// `:export!`: whatever is at the target is replaced.
    force: bool,
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicU32>,
    /// Set while the crash buffers are calculated.
    preparing: Arc<AtomicBool>,
}

impl Work {
    fn run(self) -> Result<RenderStats, RenderError> {
        self.run_watched(&mut || {})
    }

    /// [`Work::run`], calling `asked` whenever the writer asks whether to go
    /// on.
    fn run_watched(self, asked: &mut dyn FnMut()) -> Result<RenderStats, RenderError> {
        // Held until the file is written, so the render finds them ready.
        let _crash = self.prepare_crash()?;
        let watch = ExportWatch {
            progress: Some(&self.progress),
            replace: self.force,
            check: &mut || {
                asked();
                if self.cancel.load(Ordering::Relaxed) {
                    Err(io::ErrorKind::Interrupted.into())
                } else if !self.force && self.target.symlink_metadata().is_ok() {
                    // It was not there when the export was asked for.
                    Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "the target appeared during the export",
                    ))
                } else {
                    Ok(())
                }
            },
        };
        write_wav(&self.project, &self.options, &self.target, watch)
    }

    /// Calculates the crash buffers a song with a crash needs, one at a time
    /// so that a cancel is heard in between.
    fn prepare_crash(&self) -> io::Result<Option<Arc<CrashBank>>> {
        if !engine::crash::needed(&self.project) {
            return Ok(None);
        }
        let bank = engine::crash::bank(self.options.sample_rate);
        for slot in 0..engine::crash::SLOTS {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(io::ErrorKind::Interrupted.into());
            }
            bank.fill(slot);
        }
        self.preparing.store(false, Ordering::Relaxed);
        Ok(Some(bank))
    }
}

/// The export that is running. Dropping it asks the thread to stop.
#[derive(Debug)]
pub(crate) struct ExportJob {
    thread: Option<JoinHandle<Result<RenderStats, RenderError>>>,
    cancel: Arc<AtomicBool>,
    progress: Arc<AtomicU32>,
    preparing: Arc<AtomicBool>,
    named: PathBuf,
    /// The file it replaces when it is done.
    target: PathBuf,
    options: RenderOptions,
    /// Something was soloed when it started.
    soloed: bool,
}

impl ExportJob {
    fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn is_finished(&self) -> bool {
        self.thread.as_ref().is_none_or(JoinHandle::is_finished)
    }

    /// Waits for the thread. A panic in it aborts the app, so a failed join
    /// is only there for completeness.
    fn join(&mut self) -> Result<RenderStats, RenderError> {
        self.thread
            .take()
            .and_then(|t| t.join().ok())
            .unwrap_or_else(|| Err(io::Error::other("the export thread failed").into()))
    }

    /// `Preparing the crash` first if the song has one, then `Exporting 42%`,
    /// then `Finishing` while the tail renders and the file is put in place.
    fn progress_text(&self) -> String {
        if self.preparing.load(Ordering::Relaxed) {
            return "Preparing the crash".to_owned();
        }
        match self.progress.load(Ordering::Relaxed) {
            done @ ..1000 => format!("Exporting {}%", done / 10),
            _ => "Finishing".to_owned(),
        }
    }

    /// `Exported song.wav (3:12, peak -1.2 dB)`. The status line is cut at the
    /// terminal width, so only the file's name is given, and what else there is
    /// to know comes first, in place of the word `peak`.
    fn report(&self, stats: &RenderStats) -> String {
        let seconds = stats.frames / u64::from(self.options.sample_rate.max(1));
        let mut notes = Vec::new();
        if self.soloed {
            notes.push("solo on".to_owned());
        }
        if stats.tail_capped {
            notes.push(format!("tail cut at {} s", self.options.max_tail_s));
        }
        let label = if notes.is_empty() { "peak " } else { "" };
        notes.push(format!("{}:{:02}", seconds / 60, seconds % 60));
        notes.push(if stats.peak > 0.0 {
            format!("{label}{:.1} dB", stats.peak_dbfs())
        } else {
            "silent".to_owned()
        });
        let name = self.named.file_name().unwrap_or(self.named.as_os_str());
        format!("Exported {} ({})", name.display(), notes.join(", "))
    }
}

impl Drop for ExportJob {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl App {
    /// `:export`: checks everything, then starts the render thread.
    pub(crate) fn export_command(&mut self, request: ExportRequest) {
        self.poll_export();
        if self.export.is_some() {
            self.set_error("An export is already running (:export-cancel)");
            return;
        }
        match self.start_export(request) {
            Ok(job) => {
                // The progress shows where a message would.
                self.ui.status = None;
                self.export = Some(job);
            }
            Err(message) => self.set_error(message),
        }
    }

    fn start_export(&self, request: ExportRequest) -> Result<ExportJob, String> {
        let destination = self.export_destination(&request)?;
        check_wav_export(&self.project, &request.options).map_err(failure)?;
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = Arc::new(AtomicU32::new(0));
        let preparing = Arc::new(AtomicBool::new(engine::crash::needed(&self.project)));
        let work = Work {
            project: self.project.clone(),
            options: request.options,
            target: destination.target.clone(),
            force: request.force,
            cancel: Arc::clone(&cancel),
            progress: Arc::clone(&progress),
            preparing: Arc::clone(&preparing),
        };
        let thread = thread::Builder::new()
            .name("export".to_owned())
            .spawn(move || work.run())
            .map_err(|e| format!("Export failed: {e}"))?;
        Ok(ExportJob {
            thread: Some(thread),
            cancel,
            progress,
            preparing,
            named: destination.named,
            target: destination.target,
            options: request.options,
            soloed: self.anything_soloed(),
        })
    }

    /// The file of `request`, refused if it is not a `.wav`, is the song or
    /// exists without `!`. The path is resolved once, as `:w` does.
    fn export_destination(&self, request: &ExportRequest) -> Result<Destination, String> {
        let named = match (&request.path, &self.song_path) {
            (Some(path), _) => PathBuf::from(path),
            (None, Some(song)) => default_path(song),
            (None, None) => return Err("No file name (use :export PATH)".to_owned()),
        };
        let target =
            project::resolve_save_target(&named).map_err(|e| format!("Export failed: {e}"))?;
        if self
            .song_path
            .as_deref()
            .is_some_and(|song| same_file(song, &target))
        {
            return Err("That is the song file (export to another path)".to_owned());
        }
        if !target
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
        {
            return Err("Export needs a path ending in .wav".to_owned());
        }
        if target.exists() && !request.force {
            return Err("File exists (use :export! PATH to overwrite)".to_owned());
        }
        Ok(Destination { named, target })
    }

    fn anything_soloed(&self) -> bool {
        let tracks = self.project.tracks.iter().map(|t| &t.strip);
        let returns = self.project.mixer.returns.iter().map(|r| &r.strip);
        tracks.chain(returns).any(|strip| strip.solo)
    }

    /// `:export-cancel`. The thread stops at its next crash buffer or write,
    /// and reports.
    pub(crate) fn cancel_export(&mut self) {
        match &self.export {
            Some(job) => job.cancel(),
            None => self.set_error("No export is running"),
        }
    }

    /// Reports an export whose thread is done.
    pub(crate) fn poll_export(&mut self) {
        if !self.export.as_ref().is_some_and(ExportJob::is_finished) {
            return;
        }
        let Some(mut job) = self.export.take() else {
            return;
        };
        // A cancel that came after the file was in place changed nothing.
        match job.join() {
            Ok(stats) => self.set_status(job.report(&stats)),
            Err(_) if job.cancel.load(Ordering::Relaxed) => self.set_status("Export cancelled"),
            Err(e) => self.set_error(failure(e)),
        }
    }

    /// Whether an export has not been reported yet.
    pub(crate) fn export_running(&self) -> bool {
        self.export.is_some()
    }

    /// Whether a running export is about to replace `target` (with symlinks
    /// resolved): what is saved there now would be lost.
    pub(crate) fn export_will_replace(&self, target: &Path) -> bool {
        self.export
            .as_ref()
            .is_some_and(|job| !job.is_finished() && same_file(&job.target, target))
    }

    /// What the status line says while an export runs.
    pub(crate) fn export_progress(&self) -> Option<String> {
        self.export.as_ref().map(ExportJob::progress_text)
    }

    /// Asks a running export to stop, without waiting.
    pub(crate) fn abandon_export(&self) {
        if let Some(job) = &self.export {
            job.cancel();
        }
    }

    /// Stops a running export and waits for its thread, so that it removes its
    /// temporary file. A frontend calls this after it has given the terminal
    /// back, before the process ends.
    pub fn join_export(&mut self) {
        if let Some(mut job) = self.export.take() {
            job.cancel();
            // The app is closing: there is nobody to tell.
            let _ = job.join();
        }
    }
}

fn failure(error: RenderError) -> String {
    format!("Export failed: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(arg: &str) -> (RenderOptions, Option<String>) {
        let parsed = parse_request(false, arg);
        (parsed.options, parsed.path)
    }

    #[test]
    fn the_options_come_first_and_the_rest_is_the_path() {
        let plain = default_options();
        assert_eq!(request(""), (plain, None));
        assert_eq!(
            (
                plain.depth,
                plain.sample_rate,
                plain.range,
                plain.max_tail_s
            ),
            (BitDepth::I24, 48_000, RenderRange::Song, 10.0)
        );
        let all = RenderOptions {
            range: RenderRange::Loop,
            depth: BitDepth::F32,
            sample_rate: 44_100,
            ..plain
        };
        for arg in ["loop 32 44100 a b.wav", "44100  32 loop   a b.wav"] {
            assert_eq!(request(arg), (all, Some("a b.wav".to_owned())), "{arg}");
        }
        assert_eq!(request("loop 32 44100"), (all, None));
        let short = RenderOptions {
            depth: BitDepth::I16,
            ..plain
        };
        assert_eq!(request("16 24.wav"), (short, Some("24.wav".to_owned())));
        assert_eq!(request("24 48000"), (plain, None));
        // A second depth is not an option any more.
        assert_eq!(request("16 24"), (short, Some("24".to_owned())));
        assert!(parse_request(true, "x.wav").force);
    }

    #[test]
    fn the_default_path_is_the_song_name_with_wav() {
        for (song, out) in [
            ("song.song.ron", "song.wav"),
            ("/a/b/My Tune.song.ron", "/a/b/My Tune.wav"),
            ("x.ron", "x.wav"),
            ("noext", "noext.wav"),
        ] {
            assert_eq!(default_path(Path::new(song)), Path::new(out), "{song}");
        }
    }

    fn job(done: u32) -> ExportJob {
        ExportJob {
            thread: None,
            cancel: Arc::default(),
            progress: Arc::new(AtomicU32::new(done)),
            preparing: Arc::default(),
            named: PathBuf::from("song.wav"),
            target: PathBuf::from("song.wav"),
            options: default_options(),
            soloed: false,
        }
    }

    #[test]
    fn progress_is_a_percentage_and_then_finishing() {
        assert_eq!(job(0).progress_text(), "Exporting 0%");
        assert_eq!(job(429).progress_text(), "Exporting 42%");
        assert_eq!(job(999).progress_text(), "Exporting 99%");
        assert_eq!(job(1000).progress_text(), "Finishing");
        let preparing = job(0);
        preparing.preparing.store(true, Ordering::Relaxed);
        assert_eq!(preparing.progress_text(), "Preparing the crash");
    }

    fn crash_work(cancelled: bool) -> Work {
        let mut project = crate::default_song();
        for patch in &mut project.patches {
            patch.model = project::patch::SoundModel::Crash;
        }
        Work {
            project,
            options: default_options(),
            target: PathBuf::from("song.wav"),
            force: false,
            cancel: Arc::new(AtomicBool::new(cancelled)),
            progress: Arc::default(),
            preparing: Arc::new(AtomicBool::new(true)),
        }
    }

    #[test]
    fn the_crash_is_prepared_before_the_render_unless_cancelled() {
        let cancelled = crash_work(true);
        let stopped = cancelled.prepare_crash().unwrap_err();
        assert_eq!(stopped.kind(), io::ErrorKind::Interrupted);
        assert!(cancelled.preparing.load(Ordering::Relaxed));
        let work = crash_work(false);
        let bank = work.prepare_crash().unwrap().expect("a crash");
        assert_eq!(bank.ready(), engine::crash::SLOTS);
        assert!(!work.preparing.load(Ordering::Relaxed));
        let plain = Work {
            project: Project::default(),
            ..crash_work(false)
        };
        assert!(plain.prepare_crash().unwrap().is_none());
    }

    #[test]
    fn a_run_holds_the_crash_until_the_file_is_in_place() {
        // A rate that no other test uses, so only this run holds its bank.
        const RATE: u32 = 8_001;
        let dir = std::env::temp_dir().join(format!("export-crash-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("a directory");
        let mut work = crash_work(false);
        work.options.sample_rate = RATE;
        work.target = dir.join("song.wav");
        let preparing = Arc::clone(&work.preparing);
        // The last question comes after the render has let go of the bank.
        let mut ready = 0;
        let run = work.run_watched(&mut || ready = engine::crash::bank(RATE).ready());
        std::fs::remove_dir_all(&dir).expect("removed");
        run.expect("the song exports");
        assert_eq!(ready, engine::crash::SLOTS);
        assert!(!preparing.load(Ordering::Relaxed));
    }

    #[test]
    fn the_report_gives_the_length_and_the_peak() {
        let stats = RenderStats {
            frames: 48_000 * 192 + 47_999,
            tail_frames: 0,
            tail_capped: false,
            peak: 0.871,
            non_finite_samples: 0,
            limiter_overshoots: 0,
            dropped_notes: 0,
        };
        assert_eq!(
            job(0).report(&stats),
            "Exported song.wav (3:12, peak -1.2 dB)"
        );
        let silent = RenderStats { peak: 0.0, ..stats };
        assert_eq!(job(0).report(&silent), "Exported song.wav (3:12, silent)");
        let mut both = job(0);
        both.soloed = true;
        both.named = PathBuf::from("/a/long/way/down/song.wav");
        let cut = RenderStats {
            tail_capped: true,
            ..stats
        };
        let line = both.report(&cut);
        assert_eq!(
            line,
            "Exported song.wav (solo on, tail cut at 10 s, 3:12, -1.2 dB)"
        );
        // It fits in 100 columns after what the pattern screen says first.
        let before = "NORMAL  Pat  C4 step 1/64 vel 100  | ";
        assert!(before.len() + line.len() <= 100);
    }
}
