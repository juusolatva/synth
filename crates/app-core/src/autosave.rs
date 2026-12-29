//! Autosave: while the song has unsaved changes, a recovery file
//! ([`project::recovery`]) is written on a short thread of its own. Off until
//! a frontend calls [`App::init_autosave`].

use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, TryRecvError};
use std::thread;
use std::time::Duration;

use project::Project;
use project::recovery::{Owned, Place};

use crate::app::App;
use crate::file_ops::same_file;

/// How long after a failed write the next try is.
const RETRY_MS: u64 = 60_000;

/// What a frontend says about autosave.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutosaveConfig {
    /// Where the recovery files of never saved songs go. Without it such songs
    /// have none.
    pub state_dir: Option<PathBuf>,
    /// How long after a change its recovery file is written.
    pub delay_ms: u64,
}

#[derive(Debug)]
pub(crate) struct Autosave {
    config: AutosaveConfig,
    /// The time of the first change that no write has taken a copy of.
    changed_at: Option<u64>,
    /// The newest revision that needs no write: a completed one holds it, or
    /// the song was saved or loaded at it.
    written: u64,
    /// The recovery file of this session.
    file: Option<Owned>,
    job: Option<Job>,
    /// When to try again after a failure.
    retry_at: Option<u64>,
    /// The failure last shown, until a write succeeds.
    reported: Option<String>,
    /// That a never saved song has nowhere to go was said.
    told_no_dir: bool,
    /// Test seam: handed to the next writer thread.
    #[cfg(test)]
    pub(crate) hook: Option<Hook>,
}

/// Where a test can hold the writer thread.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Step {
    /// Before anything is written.
    Start,
    /// After the rename, before the result is sent.
    Written,
}

#[cfg(test)]
type HookFn = dyn FnMut(Step, &AtomicBool) + Send;

#[cfg(test)]
pub(crate) struct Hook(pub Box<HookFn>);

#[cfg(test)]
impl std::fmt::Debug for Hook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Hook")
    }
}

/// A write that is running.
#[derive(Debug)]
struct Job {
    done: Receiver<io::Result<Owned>>,
    /// The revision it writes.
    revision: u64,
    cancel: Arc<AtomicBool>,
}

/// What the writer thread is given.
struct Work {
    project: Project,
    song: Option<PathBuf>,
    state_dir: Option<PathBuf>,
    /// The name of the file this session holds.
    held: Option<PathBuf>,
    cancel: Arc<AtomicBool>,
    #[cfg(test)]
    hook: Option<Hook>,
}

impl Work {
    fn place(&self) -> io::Result<Place> {
        match (&self.song, &self.state_dir) {
            (Some(song), _) => Place::beside(song),
            (None, Some(dir)) => Ok(Place::untitled(dir)),
            (None, None) => Err(io::Error::other("no directory for it")),
        }
    }

    /// Writes under the held name while the song is where it was, else under
    /// a new one.
    fn write(&mut self) -> io::Result<Owned> {
        #[cfg(test)]
        self.pause(Step::Start);
        let place = self.place()?;
        let path = self
            .held
            .take()
            .filter(|held| place.holds(held))
            .unwrap_or_else(|| place.new_file());
        let written = place.write(&path, &self.project, || {
            if self.cancel.load(Ordering::Relaxed) {
                Err(io::ErrorKind::Interrupted.into())
            } else {
                Ok(())
            }
        });
        #[cfg(test)]
        self.pause(Step::Written);
        written
    }

    #[cfg(test)]
    fn pause(&mut self, step: Step) {
        if let Some(hook) = &mut self.hook {
            (hook.0)(step, &self.cancel);
        }
    }

    /// The last write before the app ends: waits for the one that runs, and
    /// writes unless that one already holds `revision`.
    fn write_after(mut self, previous: Option<Job>, revision: u64) -> io::Result<Owned> {
        let previous = previous.and_then(|job| {
            let owned = job.done.recv().ok()?.ok()?;
            Some((job.revision, owned))
        });
        match previous {
            Some((done, owned)) if done == revision => Ok(owned),
            Some((_, owned)) => {
                self.held = Some(owned.path().to_path_buf());
                // `owned` keeps its lock until the new file is in place.
                let new = self.write()?;
                remove_superseded(owned, &new);
                Ok(new)
            }
            None => self.write(),
        }
    }
}

/// Removes `old` if the newer copy went elsewhere: the song's path resolves
/// to another place than before. Under the same name it was replaced already.
fn remove_superseded(old: Owned, new: &Owned) {
    if old.path() != new.path() {
        // A leftover does no harm.
        let _ = old.remove();
    }
}

impl Autosave {
    /// Runs `write` on a thread of its own.
    fn start(
        &mut self,
        revision: u64,
        cancel: Arc<AtomicBool>,
        write: impl FnOnce() -> io::Result<Owned> + Send + 'static,
    ) {
        let (send, done) = mpsc::channel();
        let from_thread = send.clone();
        let spawned = thread::Builder::new()
            .name("autosave".to_owned())
            .spawn(move || {
                // Nobody listens once the app has stopped waiting.
                let _ = from_thread.send(write());
            });
        if let Err(e) = spawned {
            // A thread that did not start is a failed write.
            let _ = send.send(Err(e));
        }
        self.job = Some(Job {
            done,
            revision,
            cancel,
        });
    }

    fn work(&mut self, project: &Project, song: Option<&Path>, cancel: &Arc<AtomicBool>) -> Work {
        Work {
            project: project.clone(),
            song: song.map(Path::to_path_buf),
            state_dir: self.config.state_dir.clone(),
            held: self.file.as_ref().map(|f| f.path().to_path_buf()),
            cancel: Arc::clone(cancel),
            #[cfg(test)]
            hook: self.hook.take(),
        }
    }

    /// Takes over what a write of `revision` came to. Returns a failure that
    /// was not shown yet.
    fn finished(
        &mut self,
        result: io::Result<Owned>,
        revision: u64,
        now_ms: u64,
    ) -> Option<String> {
        match result {
            Ok(new) => {
                if let Some(old) = self.file.take() {
                    remove_superseded(old, &new);
                }
                self.file = Some(new);
                self.written = revision;
                self.retry_at = None;
                self.reported = None;
                None
            }
            Err(e) => {
                self.retry_at = Some(now_ms + RETRY_MS);
                let message = format!("Autosave failed: {e}");
                let new = self.reported.as_ref() != Some(&message);
                self.reported = Some(message.clone());
                new.then_some(message)
            }
        }
    }

    /// Cancels a running write, waits for it and takes over the file if it was
    /// written all the same.
    fn stop_job(&mut self) {
        let Some(job) = self.job.take() else {
            return;
        };
        job.cancel.store(true, Ordering::Relaxed);
        if let Ok(Ok(new)) = job.done.recv() {
            if let Some(old) = self.file.take() {
                remove_superseded(old, &new);
            }
            self.file = Some(new);
        }
    }

    fn is_due(&self, now_ms: u64) -> bool {
        match self.retry_at {
            Some(at) => now_ms >= at,
            None => self
                .changed_at
                .is_some_and(|at| now_ms.saturating_sub(at) >= self.config.delay_ms),
        }
    }
}

fn lost_thread() -> io::Error {
    io::Error::other("the autosave thread failed")
}

impl App {
    /// Turns autosave on. Without this nothing is ever written.
    pub fn init_autosave(&mut self, config: AutosaveConfig) {
        self.autosave = Some(Box::new(Autosave {
            config,
            changed_at: self.dirty.then_some(self.now_ms),
            // Unsaved changes are in no recovery file yet.
            written: if self.dirty {
                self.revision.wrapping_sub(1)
            } else {
                self.revision
            },
            file: None,
            job: None,
            retry_at: None,
            reported: None,
            told_no_dir: false,
            #[cfg(test)]
            hook: None,
        }));
    }

    /// The project changed: its recovery file is out of date.
    pub(crate) fn note_change(&mut self) {
        self.revision += 1;
        if let Some(auto) = &mut self.autosave {
            auto.changed_at.get_or_insert(self.now_ms);
        }
    }

    /// Each frame: collects a finished write and starts a due one.
    pub(crate) fn autosave_tick(&mut self) {
        self.collect_autosave();
        let idle = self.dirty && !self.should_quit && self.ui.drag.is_none();
        let now = self.now_ms;
        let due = self
            .autosave
            .as_ref()
            .is_some_and(|a| a.job.is_none() && a.is_due(now));
        if idle && due {
            self.start_autosave();
        }
    }

    fn collect_autosave(&mut self) {
        let Some(job) = self.autosave.as_ref().and_then(|a| a.job.as_ref()) else {
            return;
        };
        let result = match job.done.try_recv() {
            Ok(result) => result,
            Err(TryRecvError::Empty) => return,
            Err(TryRecvError::Disconnected) => Err(lost_thread()),
        };
        self.autosave_finished(result);
    }

    /// The running write came to `result`.
    fn autosave_finished(&mut self, result: io::Result<Owned>) {
        let now = self.now_ms;
        let Some(auto) = &mut self.autosave else {
            return;
        };
        let Some(job) = auto.job.take() else {
            return;
        };
        if let Some(message) = auto.finished(result, job.revision, now) {
            self.set_error(message);
        }
    }

    /// Whether a recovery file of this song has somewhere to go; says so once
    /// when not.
    fn has_recovery_place(&mut self) -> bool {
        let named = self.song_path.is_some();
        let Some(auto) = &mut self.autosave else {
            return false;
        };
        if named || auto.config.state_dir.is_some() {
            return true;
        }
        auto.changed_at = None;
        if !std::mem::replace(&mut auto.told_no_dir, true) {
            self.set_status("No autosave for a song without a file name (no state directory)");
        }
        false
    }

    fn start_autosave(&mut self) {
        if !self.has_recovery_place() {
            return;
        }
        let Some(auto) = &mut self.autosave else {
            return;
        };
        let cancel = Arc::default();
        let mut work = auto.work(&self.project, self.song_path.as_deref(), &cancel);
        auto.changed_at = None;
        auto.retry_at = None;
        auto.start(self.revision, cancel, move || work.write());
    }

    /// Starts the write for leaving with unsaved changes, if no completed one
    /// holds them. It waits for a running write by itself.
    pub(crate) fn start_last_write(&mut self) {
        self.collect_autosave();
        let dirty = self.dirty;
        let revision = self.revision;
        let unwritten = self
            .autosave
            .as_ref()
            .is_some_and(|a| dirty && a.written != revision);
        if !unwritten || !self.has_recovery_place() {
            return;
        }
        let Some(auto) = &mut self.autosave else {
            return;
        };
        let previous = auto.job.take();
        let cancel = previous
            .as_ref()
            .map_or_else(Arc::default, |job| Arc::clone(&job.cancel));
        let work = auto.work(&self.project, self.song_path.as_deref(), &cancel);
        auto.changed_at = None;
        auto.start(revision, cancel, move || {
            work.write_after(previous, revision)
        });
    }

    /// Waits up to `timeout` for a running write. A frontend calls this before
    /// it ends; after the timeout the older recovery file is what remains.
    /// Returns why the newest unsaved changes may be in no recovery file, to
    /// be shown where it can still be read.
    pub fn finish_autosave(&mut self, timeout: Duration) -> Option<String> {
        if let Some(job) = self.autosave.as_ref().and_then(|a| a.job.as_ref()) {
            match job.done.recv_timeout(timeout) {
                Ok(result) => self.autosave_finished(result),
                Err(RecvTimeoutError::Disconnected) => self.autosave_finished(Err(lost_thread())),
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
        self.unrecoverable()
    }

    fn unrecoverable(&self) -> Option<String> {
        let auto = self.autosave.as_ref()?;
        if !self.dirty || auto.written == self.revision {
            return None;
        }
        let why = if auto.job.is_some() {
            "the last write did not finish in time"
        } else if self.song_path.is_none() && auto.config.state_dir.is_none() {
            "no state directory for a song without a file name"
        } else {
            auto.reported.as_deref()?
        };
        Some(format!(
            "the newest changes may not be in a recovery file: {why}"
        ))
    }

    /// The work is safe or knowingly thrown away: stops a running write and
    /// removes the recovery file.
    pub(crate) fn discard_recovery(&mut self) {
        let Some(auto) = &mut self.autosave else {
            return;
        };
        // Waited for: its rename could land after the removal.
        auto.stop_job();
        auto.changed_at = None;
        auto.retry_at = None;
        auto.written = self.revision;
        if let Some(Err(e)) = auto.file.take().map(Owned::remove) {
            self.set_error(format!("Cannot remove the recovery file: {e}"));
        }
    }

    /// Where the recovery files of the loaded song are; `None` with autosave
    /// off.
    pub(crate) fn recovery_place(&self) -> Option<Place> {
        let auto = self.autosave.as_ref()?;
        match &self.song_path {
            Some(song) => Place::beside(song).ok(),
            None => auto.config.state_dir.as_deref().map(Place::untitled),
        }
    }

    /// Whether `path` is the recovery file of this session.
    pub(crate) fn is_own_recovery(&self, path: &Path) -> bool {
        self.autosave
            .as_ref()
            .and_then(|auto| auto.file.as_ref())
            .is_some_and(|own| same_file(own.path(), path))
    }

    /// Takes over the file a song was just recovered from: it holds that
    /// song, so nothing is written until the next change.
    pub(crate) fn adopt_recovery(&mut self, owned: Owned) {
        if let Some(auto) = &mut self.autosave {
            auto.file = Some(owned);
        }
    }

    /// Another song was loaded: what was known about the one before is void.
    /// A recovery file still held stays on disk.
    pub(crate) fn reset_autosave(&mut self) {
        if let Some(auto) = &mut self.autosave {
            // Waited for: once the lock is released, the file may be another
            // session's, which a late rename would replace.
            auto.stop_job();
            auto.file = None;
            auto.changed_at = None;
            auto.retry_at = None;
            auto.reported = None;
            auto.written = self.revision;
        }
    }

    /// Waits for the running write and takes over its result.
    #[cfg(test)]
    pub(crate) fn join_autosave(&mut self) {
        let Some(job) = self.autosave.as_ref().and_then(|a| a.job.as_ref()) else {
            return;
        };
        let result = job.done.recv().unwrap_or_else(|_| Err(lost_thread()));
        self.autosave_finished(result);
    }

    #[cfg(test)]
    pub(crate) fn autosave_running(&self) -> bool {
        self.autosave.as_ref().is_some_and(|a| a.job.is_some())
    }

    #[cfg(test)]
    pub(crate) fn hold_next_autosave(&mut self, hook: Hook) {
        self.autosave.as_mut().expect("autosave is on").hook = Some(hook);
    }
}
