//! The question about unsaved changes: at start and after `:e`, the recovery
//! files of the song are looked at and offered one at a time, newest first.
//! Their locks are held while the question is open, so what is shown is what
//! is recovered or deleted.

use std::collections::VecDeque;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use project::Project;
use project::recovery::{Held, Listing, LockState, Place, lock_current};

use crate::app::App;
use crate::view::QuestionView;

/// How long after a file is first offered, or after the last `D`, another `D`
/// is ignored: a held key repeats, and must not delete files nobody has seen.
const DELETE_PAUSE_MS: u64 = 700;

/// The most files offered in one question, which stay open and parsed while it
/// is asked, and the bytes of files looked at, offered or not, after which no
/// further one is.
const MAX_OFFERS: usize = 16;
const MAX_OFFER_BYTES: u64 = 64 * 1024 * 1024;

/// The open question.
#[derive(Debug)]
pub(crate) struct Offers {
    /// Never empty; the front one is asked about.
    queue: VecDeque<Offer>,
    /// Why the front one was not deleted.
    note: Option<String>,
    /// When the front one was first shown or `D` was last pressed.
    quiet_since_ms: u64,
    /// Whether older files were left for another time.
    more: bool,
}

impl Offers {
    /// Whether the front one can be recovered or deleted.
    pub(crate) fn readable(&self) -> bool {
        matches!(self.queue.front(), Some(Offer::Song(_)))
    }

    /// Puts back a front one that was not to be deleted, saying how to if it
    /// holds a song.
    fn keep(&mut self, front: Offer) {
        if let Offer::Song(found) = &front {
            let path = found.path.display();
            self.note = Some(format!("Not deleted. To delete it by hand: {path}"));
        }
        self.queue.push_front(front);
    }

    /// Whether a `D` at `now_ms` is late enough to count. Either way the
    /// pause starts again.
    fn pause_over(&mut self, now_ms: u64) -> bool {
        let since_ms = std::mem::replace(&mut self.quiet_since_ms, now_ms);
        now_ms.saturating_sub(since_ms) >= DELETE_PAUSE_MS
    }
}

#[derive(Debug)]
enum Offer {
    Song(Box<Found>),
    Unreadable {
        why: String,
        /// Kept, so that no other session offers the file meanwhile.
        _lock: Option<LockState>,
    },
}

/// A recovery file that holds a song.
#[derive(Debug)]
struct Found {
    /// `Free`, which this session now owns, or `Unknown`.
    file: LockState,
    path: PathBuf,
    project: Project,
    /// The song's name and how old the file is.
    heading: String,
}

/// The newest recovery file next to the song at `path`, for a frontend that
/// cannot load the song.
#[must_use]
pub fn newest_recovery(path: &Path) -> Option<PathBuf> {
    Place::beside(path).ok()?.files().ok()?.into_iter().next()
}

/// What the files are compared with.
struct Loaded<'a> {
    project: &'a Project,
    song: Option<&'a Path>,
}

impl Loaded<'_> {
    /// What to ask about the files of `listing`, and whether some were left
    /// out ([`MAX_OFFERS`], [`MAX_OFFER_BYTES`]).
    fn offers(
        &self,
        listing: Listing,
        look: impl Fn(&Path) -> io::Result<LockState>,
    ) -> (VecDeque<Offer>, bool) {
        let mut files = listing.files.into_iter();
        let mut offers = VecDeque::new();
        let mut bytes = 0;
        while offers.len() < MAX_OFFERS && bytes < MAX_OFFER_BYTES {
            let Some(path) = files.next() else {
                return (offers, listing.more);
            };
            let size = std::fs::symlink_metadata(&path).map_or(0, |meta| meta.len());
            bytes += size;
            offers.extend(self.inspect(path, &look));
        }
        (offers, listing.more || files.next().is_some())
    }

    /// What to ask about the file at `path`; `None` if nothing.
    fn inspect(
        &self,
        path: PathBuf,
        look: impl Fn(&Path) -> io::Result<LockState>,
    ) -> Option<Offer> {
        let file = match look(&path) {
            Ok(file) => file,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return None,
            Err(e) => return Some(unreadable(&path, &e, None)),
        };
        let held: &Held = match &file {
            LockState::InUse => return None,
            LockState::Free(owned) => owned,
            LockState::Unknown(held) => held,
        };
        let modified = held.modified().ok();
        let project = match held.read() {
            Ok(project) => project,
            Err(e) => return Some(unreadable(&path, &e, Some(file))),
        };
        let file = match file {
            // Nothing the song does not hold: left by a crash after a save.
            LockState::Free(owned) if project == *self.project => {
                // One that stays is looked at again next time.
                let _ = owned.remove();
                return None;
            }
            file => file,
        };
        Some(Offer::Song(Box::new(Found {
            file,
            path,
            project,
            heading: self.heading(modified),
        })))
    }

    /// `my.song.ron, 12 minutes ago (newer than the song file)`.
    fn heading(&self, modified: Option<SystemTime>) -> String {
        let name = self.song.and_then(Path::file_name).map_or_else(
            || "untitled song".into(),
            |name| name.to_string_lossy().into_owned(),
        );
        let Some(modified) = modified else {
            return name;
        };
        let seconds = SystemTime::now()
            .duration_since(modified)
            .map_or(0, |d| d.as_secs());
        let song = self
            .song
            .and_then(|song| std::fs::metadata(song).ok()?.modified().ok());
        let than_song = match song {
            Some(song) if modified < song => " (older than the song file)",
            Some(_) => " (newer than the song file)",
            None => "",
        };
        format!("{name}, {}{than_song}", age(seconds))
    }
}

fn unreadable(path: &Path, why: &dyn std::fmt::Display, lock: Option<LockState>) -> Offer {
    Offer::Unreadable {
        why: format!("{} cannot be read: {why}", path.display()),
        _lock: lock,
    }
}

/// How long ago, in the largest whole unit. There are no time zones to show
/// a date in.
fn age(seconds: u64) -> String {
    let (count, unit) = match seconds {
        0..60 => return "just now".to_owned(),
        60..3600 => (seconds / 60, "minute"),
        3600..86_400 => (seconds / 3600, "hour"),
        _ => (seconds / 86_400, "day"),
    };
    format!("{} ago", counted(count, unit))
}

/// `1 note`, `2 notes`.
pub(crate) fn counted(count: u64, unit: &str) -> String {
    let s = if count == 1 { "" } else { "s" };
    format!("{count} {unit}{s}")
}

/// `3 tracks, 8 patterns, 214 notes`.
fn contents(project: &Project) -> String {
    let notes: usize = project.patterns.iter().map(|p| p.notes.len()).sum();
    [
        (project.tracks.len(), "track"),
        (project.patterns.len(), "pattern"),
        (notes, "note"),
    ]
    .map(|(count, unit)| counted(count as u64, unit))
    .join(", ")
}

impl App {
    /// Looks for recovery files of the loaded song and asks about them. A
    /// frontend calls this once at start, after `init_autosave` and the other
    /// `init_` calls; without autosave it does nothing.
    pub fn check_recovery(&mut self) {
        self.check_recovery_with(lock_current);
    }

    pub(crate) fn check_recovery_with(&mut self, look: impl Fn(&Path) -> io::Result<LockState>) {
        // A directory that cannot be listed offers nothing.
        let listing = self.recovery_place().and_then(|place| place.list().ok());
        let loaded = Loaded {
            project: &self.project,
            song: self.song_path.as_deref(),
        };
        let (queue, more) = loaded.offers(listing.unwrap_or_default(), look);
        if more && queue.is_empty() {
            self.set_status("There are more recovery files than were looked at");
        }
        self.ui.recover = (!queue.is_empty()).then_some(Offers {
            queue,
            note: None,
            quiet_since_ms: self.now_ms,
            more,
        });
    }

    /// The question, if it can be answered: not while the terminal is too
    /// small to show it.
    fn shown_offers(&mut self) -> Option<&mut Offers> {
        if self.ui.viewport.too_small {
            return None;
        }
        self.ui.recover.as_mut()
    }

    fn close_if_answered(&mut self) {
        if self.ui.recover.as_ref().is_some_and(|o| o.queue.is_empty()) {
            self.ui.recover = None;
        }
    }

    /// `Enter`: the song of the front file replaces the loaded one, unsaved.
    /// The other files are released, to be offered another time.
    pub(crate) fn recover_accept(&mut self) {
        if !self.shown_offers().is_some_and(|o| o.readable()) {
            return;
        }
        let front = self.ui.recover.take().and_then(|mut o| o.queue.pop_front());
        let Some(Offer::Song(found)) = front else {
            return;
        };
        let song = self.song_path.clone();
        self.load_project(found.project, song);
        self.dirty = true;
        match found.file {
            // The file is this session's now, until the work is saved.
            LockState::Free(owned) => self.adopt_recovery(owned),
            // Not ours: the changes need a file of their own.
            _ => self.note_change(),
        }
        self.set_status(if self.song_path.is_some() {
            "Recovered: :w to save, :e! to go back to the saved song"
        } else {
            "Recovered: :w PATH to save"
        });
    }

    /// `D`: removes the front file, unless another session may be using it.
    /// One that follows too closely does nothing.
    pub(crate) fn recover_delete(&mut self) {
        let now_ms = self.now_ms;
        let Some(offers) = self.shown_offers() else {
            return;
        };
        if !offers.pause_over(now_ms) {
            return;
        }
        let Some(front) = offers.queue.pop_front() else {
            return;
        };
        match front {
            Offer::Song(found) if matches!(found.file, LockState::Free(_)) => {
                offers.note = None;
                if let LockState::Free(owned) = found.file
                    && let Err(e) = owned.remove()
                {
                    self.set_error(format!("Cannot remove the recovery file: {e}"));
                }
                self.close_if_answered();
            }
            front => offers.keep(front),
        }
    }

    /// `Esc`: every file stays and nothing more is asked. For one that cannot
    /// be read, on to the next.
    pub(crate) fn recover_later(&mut self) {
        let now_ms = self.now_ms;
        let Some(offers) = self.shown_offers() else {
            return;
        };
        if offers.readable() {
            self.ui.recover = None;
        } else {
            offers.queue.pop_front();
            // The next one has not been seen yet.
            offers.quiet_since_ms = now_ms;
            self.close_if_answered();
        }
    }

    pub(crate) fn recovery_view(&self) -> Option<QuestionView> {
        let offers = self.ui.recover.as_ref()?;
        let mut view = match offers.queue.front()? {
            Offer::Song(found) => {
                let mut lines = vec![found.heading.clone(), contents(&found.project)];
                if matches!(found.file, LockState::Unknown(_)) {
                    lines.push("another session may be using it".to_owned());
                }
                lines.extend(offers.note.clone());
                QuestionView {
                    title: "Unsaved changes found".to_owned(),
                    lines,
                    keys: "Enter recover   D delete   Esc later",
                }
            }
            Offer::Unreadable { why, .. } => QuestionView {
                title: "Recovery file".to_owned(),
                lines: vec![why.clone()],
                keys: "Esc continue",
            },
        };
        if offers.more {
            view.lines
                .push("there are older files, for another time".to_owned());
        }
        Some(view)
    }
}

#[cfg(test)]
mod tests {
    use super::age;

    #[test]
    fn ages_are_in_the_largest_whole_unit() {
        let cases = [
            (0, "just now"),
            (59, "just now"),
            (60, "1 minute ago"),
            (3599, "59 minutes ago"),
            (3600, "1 hour ago"),
            (86_399, "23 hours ago"),
            (86_400, "1 day ago"),
            (200_000, "2 days ago"),
        ];
        for (seconds, text) in cases {
            assert_eq!(age(seconds), text, "{seconds}");
        }
    }
}
