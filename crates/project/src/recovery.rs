//! Recovery files: copies of a song with unsaved changes, written while it is
//! edited. A recovery file is an ordinary project file, next to the song or,
//! for a song without a name, in a directory the frontend gives.
//!
//! The session that writes one holds an exclusive advisory lock on it, which
//! the kernel releases when the process ends, however it ends. A name is never
//! used twice. So a session removes only a file it has locked, and another
//! looks at one only through [`lock_current`].

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::ffi::{OsStr, OsString};
use std::fs::{DirEntry, File, Metadata, Permissions, TryLockError};
use std::io::{self, Seek, Write};
use std::ops::Deref;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::file::{
    ProjectError, TempTarget, dir_of, loadable_text, not_regular, open_without_waiting,
    read_project, resolve_save_target,
};
use crate::model::Project;

/// What the recovery files of a never saved song are named after.
const UNTITLED: &str = "untitled.song.ron";
/// Between the song's file name and the id.
const MARK: &str = ".autosave-";
/// The longest song file name kept whole: with the mark and an id it must stay
/// within the 255 bytes a file name may have.
const NAME_BYTES: usize = 200;
/// The most files [`Place::files`] lists.
const MAX_LISTED: usize = 256;
/// How often [`lock_current`] looks again when the file is replaced under it.
const TRIES: usize = 5;

/// Counts the names of this process.
static COUNTER: AtomicU32 = AtomicU32::new(0);

/// Where the recovery files of one song are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Place {
    dir: PathBuf,
    /// What every file name starts with.
    prefix: OsString,
    /// The song file, whose permissions a recovery file gets. `None` for a
    /// never saved song, whose files stay private.
    song: Option<PathBuf>,
}

/// What [`Place::list`] found.
#[derive(Debug, Default)]
pub struct Listing {
    /// The newest first.
    pub files: Vec<PathBuf>,
    /// Whether older ones were left out.
    pub more: bool,
}

impl Place {
    /// Next to the song at `path`, symlinks followed.
    pub fn beside(path: &Path) -> io::Result<Self> {
        let song = resolve_save_target(path)?;
        let name = song
            .file_name()
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "not a file name"))?;
        Ok(Self {
            dir: dir_of(&song).to_path_buf(),
            prefix: prefix(name),
            song: Some(song),
        })
    }

    /// For a song that was never saved: in `state_dir`, which the first write
    /// creates.
    #[must_use]
    pub fn untitled(state_dir: &Path) -> Self {
        Self {
            dir: state_dir.to_path_buf(),
            prefix: prefix(OsStr::new(UNTITLED)),
            song: None,
        }
    }

    /// A path no recovery file has had: `<prefix><seconds>-<pid>-<counter>`.
    #[must_use]
    pub fn new_file(&self) -> PathBuf {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let mut name = self.prefix.clone();
        name.push(format!("{seconds}-{}-{n}", std::process::id()));
        self.dir.join(name)
    }

    /// Whether `path` is the name of one of these recovery files.
    #[must_use]
    pub fn holds(&self, path: &Path) -> bool {
        path.parent().map(|d| d.join("")) == Some(self.dir.join(""))
            && path.file_name().is_some_and(|name| self.matches(name))
    }

    fn matches(&self, name: &OsStr) -> bool {
        name.as_bytes()
            .strip_prefix(self.prefix.as_bytes())
            .is_some_and(is_id)
    }

    /// The recovery files there are, the newest first and at most
    /// [`MAX_LISTED`]. A directory that does not exist has none.
    pub fn files(&self) -> io::Result<Vec<PathBuf>> {
        Ok(self.list()?.files)
    }

    /// [`Place::files`], and whether there are more.
    pub fn list(&self) -> io::Result<Listing> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Listing::default()),
            Err(e) => return Err(e),
        };
        // The oldest is on top, to go when there are too many.
        let mut files = BinaryHeap::new();
        let mut more = false;
        for entry in entries {
            // One that cannot be read must not hide the others.
            let Some(file) = entry.ok().and_then(|entry| self.listed(&entry)) else {
                continue;
            };
            files.push(Reverse(file));
            if files.len() > MAX_LISTED {
                files.pop();
                more = true;
            }
        }
        let newest_first = files.into_sorted_vec().into_iter();
        Ok(Listing {
            files: newest_first.map(|Reverse((_, path))| path).collect(),
            more,
        })
    }

    /// When `entry` was written and its path, if it is one of these files. It
    /// can go between the listing and here.
    fn listed(&self, entry: &DirEntry) -> Option<(SystemTime, PathBuf)> {
        if !self.matches(&entry.file_name()) {
            return None;
        }
        let meta = entry.metadata().ok().filter(Metadata::is_file)?;
        Some((meta.modified().unwrap_or(UNIX_EPOCH), entry.path()))
    }

    /// Writes `project` to `path`, a name from [`Place::new_file`] or the one
    /// this session holds, and returns it locked. It is locked before it gets
    /// its name, so nobody sees it unlocked while the caller lives. `check`
    /// runs just before the rename: an error leaves `path` as it was.
    ///
    /// Where the file system has no locks the file is written all the same:
    /// others then see it as [`LockState::Unknown`] and leave it alone.
    pub fn write(
        &self,
        path: &Path,
        project: &Project,
        check: impl FnOnce() -> io::Result<()>,
    ) -> io::Result<Owned> {
        let text = loadable_text(project)?;
        if self.song.is_none() {
            std::fs::DirBuilder::new()
                .recursive(true)
                .mode(0o700)
                .create(&self.dir)?;
        }
        let tmp = TempTarget::create_private(path)?;
        if let Err(TryLockError::WouldBlock) = tmp.file().try_lock() {
            return Err(io::ErrorKind::WouldBlock.into());
        }
        tmp.file().write_all(text.as_bytes())?;
        let file = tmp.file().try_clone()?;
        tmp.commit_as(self.permissions(), check)?;
        Ok(Owned(Held {
            path: path.to_path_buf(),
            file,
        }))
    }

    /// The song file's permissions; private without one.
    fn permissions(&self) -> Permissions {
        self.song
            .as_ref()
            .and_then(|song| std::fs::metadata(song).ok())
            .map_or_else(|| Permissions::from_mode(0o600), |meta| meta.permissions())
    }
}

/// `<file name>.autosave-`. A name too long for that is cut, and told apart
/// from others that start alike by a hash of the whole.
fn prefix(name: &OsStr) -> OsString {
    let bytes = name.as_bytes();
    let mut out = if bytes.len() <= NAME_BYTES {
        bytes.to_vec()
    } else {
        // Room for the `~` and 16 digits.
        let mut cut = bytes[..NAME_BYTES - 17].to_vec();
        cut.extend(format!("~{:016x}", fnv1a(bytes)).into_bytes());
        cut
    };
    out.extend_from_slice(MARK.as_bytes());
    OsString::from_vec(out)
}

/// FNV-1a: the same in every build, unlike the hashers of std.
fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// `<digits>-<digits>-<digits>`.
fn is_id(id: &[u8]) -> bool {
    let number = |part: &[u8]| !part.is_empty() && part.iter().all(u8::is_ascii_digit);
    id.split(|&b| b == b'-').count() == 3 && id.split(|&b| b == b'-').all(number)
}

/// A recovery file that is open: what is read is that file, whatever the path
/// names by now.
#[derive(Debug)]
pub struct Held {
    path: PathBuf,
    file: File,
}

impl Held {
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The project in the file, as [`crate::load_project`] reads one.
    pub fn read(&self) -> Result<Project, ProjectError> {
        let mut file = &self.file;
        file.rewind().map_err(ProjectError::Io)?;
        read_project(file)
    }

    /// Whether the path still names this file.
    fn is_named(&self) -> io::Result<bool> {
        let (held, named) = (
            self.file.metadata()?,
            std::fs::symlink_metadata(&self.path)?,
        );
        Ok((held.dev(), held.ino()) == (named.dev(), named.ino()))
    }

    /// When the file was written.
    pub fn modified(&self) -> io::Result<SystemTime> {
        self.file.metadata()?.modified()
    }
}

/// A recovery file of this session: it holds the lock, until this is dropped.
#[derive(Debug)]
pub struct Owned(Held);

impl Deref for Owned {
    type Target = Held;

    fn deref(&self) -> &Held {
        &self.0
    }
}

impl Owned {
    /// Removes the file, then releases the lock. One that is already gone is
    /// no error, and another file that was put in its place stays.
    pub fn remove(self) -> io::Result<()> {
        let removed = self.0.is_named().and_then(|named| match named {
            true => std::fs::remove_file(&self.0.path),
            false => Ok(()),
        });
        match removed {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        }
    }
}

/// What [`lock_current`] found.
#[derive(Debug)]
pub enum LockState {
    /// A living session holds it.
    InUse,
    /// Nobody held it; the caller does now.
    Free(Owned),
    /// The file system cannot say. The file must not be removed or taken over.
    Unknown(Held),
}

/// Whether `path` is a recovery file of a living session, this one included:
/// it would replace or remove what is saved there.
#[must_use]
pub fn is_in_use(path: &Path) -> bool {
    let name = path.file_name().map_or(&[][..], OsStr::as_bytes);
    let mark = MARK.as_bytes();
    let named_like_one = name
        .windows(mark.len())
        .rposition(|part| part == mark)
        .is_some_and(|at| is_id(&name[at + mark.len()..]));
    named_like_one && matches!(lock_current(path), Ok(LockState::InUse))
}

/// Locks the file that `path` names now. This is the only way to open a
/// recovery file another session may own: its owner replaces it by renaming a
/// new one over it, so a lock can succeed on a file the path no longer names.
pub fn lock_current(path: &Path) -> io::Result<LockState> {
    lock_current_with(path, File::try_lock)
}

/// What [`lock_current`] gives on a file system without locks, for the tests
/// of its callers.
#[doc(hidden)]
pub fn lock_current_unsupported(path: &Path) -> io::Result<LockState> {
    lock_current_with(path, |_| {
        Err(TryLockError::Error(io::ErrorKind::Unsupported.into()))
    })
}

fn lock_current_with(
    path: &Path,
    mut try_lock: impl FnMut(&File) -> Result<(), TryLockError>,
) -> io::Result<LockState> {
    for _ in 0..TRIES {
        // Opening a pipe would wait for a writer.
        if !std::fs::symlink_metadata(path)?.is_file() {
            return Err(not_regular());
        }
        // For writing where the mode allows it: over NFS an exclusive lock
        // needs that.
        let file = open_without_waiting(path, File::options().read(true).write(true))
            .or_else(|_| open_without_waiting(path, File::options().read(true)))?;
        let locked = match try_lock(&file) {
            Ok(()) => true,
            Err(TryLockError::WouldBlock) => return Ok(LockState::InUse),
            Err(TryLockError::Error(_)) => false,
        };
        let held = Held {
            path: path.to_path_buf(),
            file,
        };
        if !held.is_named()? {
            continue;
        }
        return Ok(if locked {
            LockState::Free(Owned(held))
        } else {
            LockState::Unknown(held)
        });
    }
    // Replaced every time: somebody is writing it.
    Ok(LockState::InUse)
}

#[cfg(test)]
mod tests;
