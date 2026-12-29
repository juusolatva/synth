//! An export to a WAV file, which replaces its target only when complete.

use std::fmt;
use std::io::{self, BufWriter};
use std::path::Path;
use std::sync::atomic::AtomicU32;

use project::TempTarget;
use project::compile::compile_all;
use project::model::Project;

use super::tail::Tail;
use super::{
    AudioSink, RenderError, RenderOptions, RenderStats, WavSink, plan_range, render_project,
};

/// Refuses an export that cannot work, before anything is created: a sample
/// rate of 0, [`RenderRange::Loop`] without a loop, or more audio (with the
/// longest tail) than a WAV file holds.
pub fn check_wav_export(project: &Project, options: &RenderOptions) -> Result<(), RenderError> {
    if options.sample_rate == 0 {
        return Err(RenderError::BadOptions("the sample rate is 0"));
    }
    let mut score = compile_all(project, options.sample_rate);
    let (_, range_frames) = plan_range(&mut score, options.range)?;
    let tail_frames = Tail::new(options.sample_rate, options.max_tail_s).max_frames;
    let frames = range_frames.saturating_add(tail_frames);
    let bytes = frames.saturating_mul(u64::from(options.depth.bits() / 8 * 2));
    if bytes > MAX_WAV_DATA_BYTES {
        return Err(RenderError::TooLong);
    }
    Ok(())
}

/// The audio a WAV file holds: its sizes are 32-bit and count the header too.
const MAX_WAV_DATA_BYTES: u64 = u32::MAX as u64 - 1024;

/// What a WAV export reports to and asks.
pub struct ExportWatch<'a> {
    /// See [`render_project`].
    pub progress: Option<&'a AtomicU32>,
    /// Whether a file at the target is replaced. Otherwise it stays, even one
    /// that appears during the export, and the error is `AlreadyExists`.
    pub replace: bool,
    /// Asked before every write, before the file is finalized and, once it is
    /// on disk, before it replaces the target. An error stops the export and
    /// is returned, so this is how to cancel one.
    pub check: &'a mut dyn FnMut() -> io::Result<()>,
}

impl fmt::Debug for ExportWatch<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ExportWatch")
            .field("progress", &self.progress)
            .field("replace", &self.replace)
            .finish_non_exhaustive()
    }
}

/// A sink that asks before each step.
struct Checked<'a, S> {
    sink: S,
    check: &'a mut dyn FnMut() -> io::Result<()>,
}

impl<S: AudioSink> AudioSink for Checked<'_, S> {
    fn write(&mut self, interleaved: &[f32]) -> io::Result<()> {
        (self.check)()?;
        self.sink.write(interleaved)
    }

    fn finish(&mut self) -> io::Result<()> {
        (self.check)()?;
        self.sink.finish()
    }
}

/// Renders `project` to a WAV file at `target` with `options.depth`, through a
/// temporary file next to it: an existing file is replaced only by a complete
/// render, and an error leaves it as it was. `target` is used as it is, so
/// resolve symlinks first ([`project::resolve_save_target`]); anything there
/// that is not a regular file is refused.
pub fn write_wav(
    project: &Project,
    options: &RenderOptions,
    target: &Path,
    watch: ExportWatch<'_>,
) -> Result<RenderStats, RenderError> {
    check_wav_export(project, options)?;
    if std::fs::metadata(target).is_ok_and(|m| !m.is_file()) {
        return Err(RenderError::BadOptions("the target is not a regular file"));
    }
    let file = TempTarget::create(target)?;
    let check = watch.check;
    // The writer borrows the file, which the commit takes.
    let stats = {
        let sink = WavSink::new(
            BufWriter::new(file.file()),
            options.sample_rate,
            options.depth,
        )?;
        let mut sink = Checked {
            sink,
            check: &mut *check,
        };
        render_project(project, options, &mut sink, watch.progress)?
    };
    if watch.replace {
        file.commit_if(check)?;
    } else {
        file.commit_new_if(check)?;
    }
    Ok(stats)
}

/// [`write_wav`] to the file `path` names, following a symlink, without a way
/// to stop it.
pub fn render_project_to_wav(
    project: &Project,
    options: &RenderOptions,
    path: &Path,
    progress: Option<&AtomicU32>,
) -> Result<RenderStats, RenderError> {
    let target = project::resolve_save_target(path)?;
    let watch = ExportWatch {
        progress,
        replace: true,
        check: &mut || Ok(()),
    };
    write_wav(project, options, &target, watch)
}
