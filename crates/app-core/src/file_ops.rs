//! Saving, loading and replacing the song: `:w`, `:e`, `:new`, `:wq`, `Ctrl-s`.

use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use engine::{Command, TransportCmd};
use project::Project;

use crate::app::App;
use crate::song::default_song;
use crate::ui_model::UiModel;

/// `:w PATH` on another file than the song's own.
const FILE_EXISTS: &str = "File exists (use :w! PATH to overwrite)";

impl App {
    /// Replaces the whole session with `project`: ends auditions, drops the
    /// queued commands of the old project, clears the meters (clip latch,
    /// hold, RMS), and sends one batch of `Stop`, `Seek(0)`, `Panic`, a mixer
    /// resync and the score. History, compiler, ui state (pattern, track,
    /// cursors, selection, mode, overlays) start over; the song is clean. The
    /// screen, follow and the reported viewport stay.
    pub fn load_project(&mut self, project: Project, path: Option<PathBuf>) {
        self.drop_take();
        self.end_auditions_where(|_| true);
        self.forget_keys();
        self.outbox.discard();
        self.playing = false;
        self.forget_resume();
        self.loops_wrapped = 0;
        self.meters.reset();
        self.project = project;
        self.history = project::history::History::new();
        self.compiler = project::compile::Compiler::new();
        self.ui = UiModel {
            screen: self.ui.screen,
            follow: self.ui.follow,
            viewport: self.ui.viewport,
            mouse: self.ui.mouse,
            ..UiModel::new()
        };
        self.ui.pattern = self.default_pattern();
        self.reset_cursor();
        self.song_path = path;
        self.dirty = false;
        self.reset_autosave();
        self.sync_track_to_row();
        // Stop alone returns to the old play start; Seek(0) resets both.
        self.sync_engine_after(vec![
            Command::Transport(TransportCmd::Stop),
            Command::Transport(TransportCmd::Seek(0)),
            Command::Panic,
        ]);
        self.flush();
    }

    /// `:w [PATH]`, `:w! PATH` and `Ctrl-s`. Returns whether the song was saved.
    pub(crate) fn write(&mut self, path: Option<PathBuf>, force: bool) -> bool {
        self.finish_take();
        let Some(target) = path.clone().or_else(|| self.song_path.clone()) else {
            self.set_error("No file name (use :w PATH)");
            return false;
        };
        // Resolve once: the overwrite check and the save use the same file,
        // so a symlink swapped in between cannot redirect the save.
        let resolved = match project::resolve_save_target(&target) {
            Ok(resolved) => resolved,
            Err(e) => {
                self.set_error(format!("Save failed: {e}"));
                return false;
            }
        };
        let careful = path.is_some() && !force;
        // Looked at before the check, so a file that appears at any time after
        // is either refused there or kept by the save.
        let only_new = careful && !resolved.exists();
        if let Some(why) = self.save_refused(&resolved, careful) {
            self.set_error(why);
            return false;
        }
        self.save_to(&resolved, target, only_new)
    }

    /// Why `target` may not be saved to. With `careful`, an existing file that
    /// is not the song's own is one reason.
    fn save_refused(&self, target: &Path, careful: bool) -> Option<&'static str> {
        // The session that owns it would replace or remove what is saved.
        if self.is_own_recovery(target) || project::recovery::is_in_use(target) {
            Some("That is a recovery file in use (choose another path)")
        } else if careful && self.would_overwrite_other(target) {
            Some(FILE_EXISTS)
        } else if self.export_will_replace(target) {
            Some("That file is being exported (:export-cancel, or another path)")
        } else {
            None
        }
    }

    /// Whether `target` is an existing file that is not the song's own.
    fn would_overwrite_other(&self, target: &Path) -> bool {
        target.exists()
            && !self
                .song_path
                .as_deref()
                .is_some_and(|own| same_file(own, target))
    }

    /// Synchronous: song files are small. Writes `resolved`; the song keeps
    /// the name the user gave (`named`), so a symlink stays the song's path.
    /// With `only_new`, a file that is there by now is kept.
    fn save_to(&mut self, resolved: &Path, named: PathBuf, only_new: bool) -> bool {
        let saved = if only_new {
            project::save_project_new(resolved, &self.project)
        } else {
            project::save_project_resolved(resolved, &self.project)
        };
        match saved {
            Ok(()) => {
                self.set_status(format!("Saved {}", named.display()));
                self.song_path = Some(named);
                self.dirty = false;
                // Only now: the song file is complete.
                self.discard_recovery();
                true
            }
            Err(e) if only_new && e.kind() == ErrorKind::AlreadyExists => {
                self.set_error(FILE_EXISTS);
                false
            }
            Err(e) => {
                self.set_error(format!("Save failed: {e}"));
                false
            }
        }
    }

    /// `:wq` and `:x`: quits only when the save worked.
    pub(crate) fn write_quit(&mut self) {
        if self.write(None, false) {
            self.dispatch(crate::Action::Quit);
        }
    }

    /// `:e [PATH]`: loads a song file over the session and asks about its
    /// recovery files. A bad file leaves the project and the terminal
    /// untouched.
    pub(crate) fn edit_file(&mut self, path: Option<PathBuf>, force: bool) {
        self.finish_take();
        if self.dirty && !force {
            self.set_error("Unsaved changes: :w to save, :e! PATH to discard");
            return;
        }
        let Some(path) = path.or_else(|| self.song_path.clone()) else {
            self.set_error("No file name");
            return;
        };
        // It goes with the song it belongs to, which is the one loaded.
        if self.is_own_recovery(&path) {
            self.set_error("That is this song's recovery file (:w PATH to keep the changes)");
            return;
        }
        match project::load_project(&path) {
            Ok(project) => {
                self.discard_recovery();
                self.load_project(project, Some(path.clone()));
                self.set_status(format!("Loaded {}", show(&path)));
                self.check_recovery();
            }
            Err(e) => self.set_error(format!("Load failed: {e}")),
        }
    }

    /// `:new`: the default song without a file name.
    pub(crate) fn new_song_command(&mut self, force: bool) {
        self.finish_take();
        if self.dirty && !force {
            self.set_error("Unsaved changes: :w to save, :new! to discard");
            return;
        }
        self.discard_recovery();
        self.load_project(default_song(), None);
        self.set_status("New song");
    }
}

fn show(path: &Path) -> String {
    path.display().to_string()
}

/// Whether two paths name the same file, whatever their spelling (`./a`,
/// symlinks), also when it does not exist yet. Falls back to comparing the
/// paths when either cannot be resolved.
pub(crate) fn same_file(a: &Path, b: &Path) -> bool {
    match (full_path(a), full_path(b)) {
        (Some(a), Some(b)) => a == b,
        _ => a == b,
    }
}

/// `path` from the root without symlinks; of a missing file, its directory's
/// with the name added.
fn full_path(path: &Path) -> Option<PathBuf> {
    if let Ok(full) = path.canonicalize() {
        return Some(full);
    }
    let dir = path.parent().filter(|d| !d.as_os_str().is_empty());
    let dir = dir.unwrap_or(Path::new(".")).canonicalize().ok()?;
    Some(dir.join(path.file_name()?))
}
