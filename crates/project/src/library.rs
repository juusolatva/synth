//! The user's own presets and effect chains: named files in a folder outside
//! the songs (PLAN.md 7.1).
//!
//! The name of an item is the one inside its file; the file name is only made
//! from it. A folder is listed anew each time, so files put there by hand
//! count, and one that cannot be read is an entry with its reason. Every
//! change of a file takes the [`Entry`] it was listed as and refuses if the
//! file has other bytes by now, so nothing is lost that nobody was asked about.

use std::fmt;
use std::fs::{File, TryLockError};
use std::io::{self, ErrorKind, Write};
use std::marker::PhantomData;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::file::{TempTarget, move_new, open_regular, read_capped, resolve_save_target};
use crate::patch::{Chain, ChainError, Preset, PresetError};

/// The largest file read or written.
pub const MAX_FILE_BYTES: u64 = 256 * 1024;
/// The longest name an item can be saved under, in characters.
pub const MAX_NAME_CHARS: usize = 32;
/// The longest file name made from a name, in bytes, without number and
/// extension.
const MAX_STEM_BYTES: usize = 80;
/// The extension of the files, in any case when reading.
const EXTENSION: &str = "ron";

/// Something a [`Library`] keeps.
pub trait Item: Clone + PartialEq {
    fn name(&self) -> &str;
    fn set_name(&mut self, name: String);
    /// The value as reading its file gives it, or why no file can hold it.
    fn normalized(self) -> Result<Self, String>;
    fn to_text(&self) -> String;
    /// The value in a file's text, normalised.
    fn from_text(text: &str) -> Result<Self, Refusal>;
}

/// Why a file is not an item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    /// A newer version of the app wrote it.
    pub newer: bool,
    pub why: String,
}

impl Refusal {
    fn broken(why: impl fmt::Display) -> Self {
        Self {
            newer: false,
            why: why.to_string(),
        }
    }
}

impl Item for Preset {
    fn name(&self) -> &str {
        &self.patch.name
    }

    fn set_name(&mut self, name: String) {
        self.patch.name = name;
    }

    fn normalized(self) -> Result<Self, String> {
        Self::normalized(self).map_err(|e| e.to_string())
    }

    fn to_text(&self) -> String {
        self.to_ron()
    }

    fn from_text(text: &str) -> Result<Self, Refusal> {
        let refusal = |e: PresetError| Refusal {
            newer: matches!(e, PresetError::TooNew(_)),
            why: e.to_string(),
        };
        Self::from_ron(text)
            .and_then(Self::normalized)
            .map_err(refusal)
    }
}

impl Item for Chain {
    fn name(&self) -> &str {
        &self.name
    }

    fn set_name(&mut self, name: String) {
        self.name = name;
    }

    fn normalized(self) -> Result<Self, String> {
        Self::normalized(self).map_err(|e| e.to_string())
    }

    fn to_text(&self) -> String {
        self.to_ron()
    }

    fn from_text(text: &str) -> Result<Self, Refusal> {
        Self::from_ron(text).map_err(|e| Refusal {
            newer: matches!(e, ChainError::TooNew(_)),
            why: e.to_string(),
        })
    }
}

/// A file that holds an item, as it was when the folder was listed.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry<T> {
    pub item: T,
    path: PathBuf,
    bytes: Vec<u8>,
}

impl<T> Entry<T> {
    /// The directory entry: for a symlink the link.
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// An error unless the file still has the bytes it was listed with.
    fn check_unchanged(&self) -> io::Result<()> {
        let now = read_file(&self.path)?;
        if now.as_ref() == Some(&self.bytes) {
            Ok(())
        } else {
            Err(changed())
        }
    }
}

/// A file, or the folder itself, that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unreadable {
    pub path: PathBuf,
    pub refusal: Refusal,
}

/// What a folder holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Listing<T> {
    /// By name without regard to case, then by path.
    pub entries: Vec<Entry<T>>,
    /// By path.
    pub unreadable: Vec<Unreadable>,
}

impl<T: Item> Listing<T> {
    /// The first item with this name (see [`same_name`]).
    #[must_use]
    pub fn find(&self, name: &str) -> Option<&Entry<T>> {
        self.entries.iter().find(|e| same_name(e.item.name(), name))
    }
}

/// Why a change was not made. The files are as they were.
#[derive(Debug)]
pub enum LibraryError {
    /// The file is not the one that was listed.
    Changed,
    /// No file can hold the item (carries why).
    Unfit(String),
    Io(io::Error),
}

impl fmt::Display for LibraryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Changed => write!(f, "the file was changed meanwhile"),
            Self::Unfit(why) => write!(f, "{why}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for LibraryError {}

/// The error [`Entry::check_unchanged`] passes through a commit.
fn changed() -> io::Error {
    io::Error::other(ChangedMark)
}

/// Marks an [`io::Error`] as [`LibraryError::Changed`].
#[derive(Debug)]
struct ChangedMark;

impl fmt::Display for ChangedMark {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        LibraryError::Changed.fmt(f)
    }
}

impl std::error::Error for ChangedMark {}

impl From<io::Error> for LibraryError {
    fn from(e: io::Error) -> Self {
        if e.get_ref().is_some_and(|inner| inner.is::<ChangedMark>()) {
            Self::Changed
        } else {
            Self::Io(e)
        }
    }
}

/// `name` trimmed, or why nothing can be saved under it.
pub fn checked_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        Err("a name is needed".to_string())
    } else if name.chars().count() > MAX_NAME_CHARS {
        Err(format!("at most {MAX_NAME_CHARS} characters"))
    } else if name.chars().any(char::is_control) {
        Err("no control characters".to_string())
    } else {
        Ok(name.to_string())
    }
}

/// Whether two names are the same: without regard to case and outer spaces.
#[must_use]
pub fn same_name(a: &str, b: &str) -> bool {
    a.trim().to_lowercase() == b.trim().to_lowercase()
}

/// The file name made from `name`, without number and extension: its letters
/// and digits in lower case, with a `-` for whatever is between them.
fn file_stem(name: &str) -> String {
    let name = name.to_lowercase();
    let words: Vec<&str> = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .collect();
    let stem = words.join("-");
    let end = stem.floor_char_boundary(MAX_STEM_BYTES);
    match stem[..end].trim_end_matches('-') {
        "" => "preset".to_string(),
        stem => stem.to_string(),
    }
}

/// How often to ask for the folder's lock, and how long to wait in between.
/// Another session has it for as long as one file takes to write.
const LOCK_TRIES: u32 = 50;
const LOCK_WAIT: Duration = Duration::from_millis(20);

/// Locks the folder `dir` until the result is dropped, so that no other session
/// changes a file between the look at it and the change. `None` where a folder
/// cannot be locked: the change goes ahead, with only the look to protect it.
fn lock(dir: &Path) -> io::Result<Option<File>> {
    let Ok(folder) = File::open(dir) else {
        return Ok(None);
    };
    for attempt in 0..LOCK_TRIES {
        if attempt > 0 {
            std::thread::sleep(LOCK_WAIT);
        }
        match folder.try_lock() {
            Ok(()) => return Ok(Some(folder)),
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(_)) => return Ok(None),
        }
    }
    Err(io::Error::new(
        ErrorKind::WouldBlock,
        "another session is changing the folder",
    ))
}

/// `path` as a new file with `text`, or `false` if the name is taken.
fn write_new(path: &Path, text: &str) -> io::Result<bool> {
    if std::fs::symlink_metadata(path).is_ok() {
        return Ok(false);
    }
    let tmp = TempTarget::create(path)?;
    tmp.file().write_all(text.as_bytes())?;
    match tmp.commit_new() {
        Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
        done => done.map(|()| true),
    }
}

/// Puts `text` in the file of `old`, unless that has changed by the time the
/// text is on the disk.
fn write_over<T>(old: &Entry<T>, text: &str) -> Result<(), LibraryError> {
    let target = resolve_save_target(&old.path)?;
    let tmp = TempTarget::create(&target)?;
    tmp.file().write_all(text.as_bytes())?;
    tmp.commit_if(|| old.check_unchanged())
        .map_err(gone_is_changed)
}

/// The bytes of a regular file, or `None` if it is larger than
/// [`MAX_FILE_BYTES`].
fn read_file(path: &Path) -> io::Result<Option<Vec<u8>>> {
    read_capped(open_regular(path)?, MAX_FILE_BYTES)
}

/// The item in a file's bytes.
fn parse<T: Item>(bytes: &[u8]) -> Result<T, Refusal> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(too_large());
    }
    let text = std::str::from_utf8(bytes).map_err(|_| Refusal::broken("not a text file"))?;
    T::from_text(text)
}

fn too_large() -> Refusal {
    Refusal::broken(format!("larger than {} KiB", MAX_FILE_BYTES / 1024))
}

/// A folder of items of one kind. It need not exist: it is empty then, and the
/// first save makes it.
#[derive(Debug, Clone)]
pub struct Library<T> {
    dir: PathBuf,
    kind: PhantomData<T>,
}

impl<T: Item> Library<T> {
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            kind: PhantomData,
        }
    }

    /// Reads every `.ron` file of the folder but hidden ones.
    #[must_use]
    pub fn list(&self) -> Listing<T> {
        let mut listing = Listing {
            entries: Vec::new(),
            unreadable: Vec::new(),
        };
        let paths = match self.paths() {
            Ok(paths) => paths,
            Err(e) => {
                listing.unreadable.push(Unreadable {
                    path: self.dir.clone(),
                    refusal: Refusal::broken(e),
                });
                return listing;
            }
        };
        for path in paths {
            match read_entry(&path) {
                Ok(entry) => listing.entries.push(entry),
                Err(refusal) => listing.unreadable.push(Unreadable { path, refusal }),
            }
        }
        // The paths are sorted, and this keeps their order.
        listing
            .entries
            .sort_by_cached_key(|e| e.item.name().trim().to_lowercase());
        listing
    }

    fn paths(&self) -> io::Result<Vec<PathBuf>> {
        let entries = match std::fs::read_dir(&self.dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut paths: Vec<PathBuf> = entries
            // One that cannot be read must not hide the others.
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| is_item_file(path))
            .collect();
        paths.sort();
        Ok(paths)
    }

    /// Saves `item` as a new file and returns its path. Nothing is replaced: a
    /// file name that is taken gets a number.
    pub fn save_new(&self, item: &T) -> Result<PathBuf, LibraryError> {
        let text = checked_text(item)?;
        std::fs::create_dir_all(&self.dir)?;
        let _lock = lock(&self.dir)?;
        let stem = file_stem(item.name());
        let mut path = self.dir.join(format!("{stem}.{EXTENSION}"));
        let mut n = 1_u32;
        while !write_new(&path, &text)? {
            n += 1;
            path = self.dir.join(format!("{stem}-{n}.{EXTENSION}"));
        }
        Ok(path)
    }

    /// Puts `item` in the place of `old`.
    pub fn replace(&self, old: &Entry<T>, item: &T) -> Result<(), LibraryError> {
        let text = checked_text(item)?;
        let _lock = lock(&self.dir)?;
        old.check_unchanged().map_err(gone_is_changed)?;
        write_over(old, &text)
    }

    /// Gives an item another name and, if that is free, the file name made from
    /// it. Returns the path. Comments and unknown fields of the file are lost.
    pub fn rename(&self, old: &Entry<T>, name: &str) -> Result<PathBuf, LibraryError> {
        let mut item = old.item.clone();
        item.set_name(name.to_string());
        let text = checked_text(&item)?;
        let _lock = lock(&self.dir)?;
        old.check_unchanged().map_err(gone_is_changed)?;
        write_over(old, &text)?;
        let path = self.dir.join(format!("{}.{EXTENSION}", file_stem(name)));
        // The name inside is what counts, so a file that keeps its name is no
        // failure.
        if path != old.path && move_new(&old.path, &path).is_ok() {
            Ok(path)
        } else {
            Ok(old.path.clone())
        }
    }

    /// Removes the file of an item; of a symlink the link. One that is gone
    /// already is no error.
    pub fn delete(&self, old: &Entry<T>) -> Result<(), LibraryError> {
        let _lock = lock(&self.dir)?;
        let removed = old
            .check_unchanged()
            .and_then(|()| std::fs::remove_file(&old.path));
        match removed {
            // Of a link, only the target may be gone.
            Err(e) if e.kind() == ErrorKind::NotFound => {
                match std::fs::symlink_metadata(&old.path) {
                    Ok(_) => Err(LibraryError::Changed),
                    Err(_) => Ok(()),
                }
            }
            done => Ok(done?),
        }
    }
}

/// A listed file that no longer exists was changed, as far as the user goes.
fn gone_is_changed(e: io::Error) -> LibraryError {
    if e.kind() == ErrorKind::NotFound {
        LibraryError::Changed
    } else {
        e.into()
    }
}

fn is_item_file(path: &Path) -> bool {
    let hidden = path
        .file_name()
        .is_none_or(|name| name.as_encoded_bytes().starts_with(b"."));
    let extension = path.extension();
    !hidden && extension.is_some_and(|e| e.eq_ignore_ascii_case(EXTENSION))
}

fn read_entry<T: Item>(path: &Path) -> Result<Entry<T>, Refusal> {
    let bytes = read_file(path)
        .map_err(Refusal::broken)?
        .ok_or_else(too_large)?;
    let mut item: T = parse(&bytes)?;
    if item.name().trim().is_empty() {
        let stem = path.file_stem().unwrap_or_default();
        item.set_name(stem.to_string_lossy().into_owned());
    }
    Ok(Entry {
        item,
        path: path.to_path_buf(),
        bytes,
    })
}

/// The text of `item`'s file, refused unless it reads back as the item.
fn checked_text<T: Item>(item: &T) -> Result<String, LibraryError> {
    let item = item.clone().normalized().map_err(LibraryError::Unfit)?;
    let text = item.to_text();
    match parse::<T>(text.as_bytes()) {
        Ok(read) if read == item => Ok(text),
        Ok(_) => Err(LibraryError::Unfit(
            "it would not load as it is now".to_string(),
        )),
        Err(refusal) => Err(LibraryError::Unfit(refusal.why)),
    }
}

#[cfg(test)]
mod tests;
