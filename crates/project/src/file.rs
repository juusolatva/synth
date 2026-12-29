//! Project files (`*.song.ron`, PLAN.md 7.1 and 7.2): reading with a header
//! probe, migration and validation, and atomic saving.

use std::fmt;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use rustix::fs::OFlags;
use serde::{Deserialize, Serialize};

use crate::automation::TrackParam;
use crate::model::{EffectKind, InsertModel, Project, Track};
use crate::patch::{PatchSpec, SoundModel};
use crate::validate::validate_and_normalize;

/// The `format` value of a project file.
pub const PROJECT_FORMAT: &str = "synth-project";
/// The newest file version this build reads. It writes this one only for a
/// project that needs it, else version 9, 8, 7, 6, 5, 4, 3, 2 or 1 (see
/// [`project_to_ron`]).
pub const PROJECT_VERSION: u32 = 10;

/// The first thing read from a file. serde skips every other field, so this
/// works even when `project` has a shape this build does not know. It is named
/// `ProjectFile` so a hand-written file that spells the outer struct name is
/// accepted (ron checks the name).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default, rename = "ProjectFile")]
pub struct Header {
    pub format: String,
    pub version: u32,
}

/// A project file: a header around the project.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProjectFile {
    pub format: String,
    pub version: u32,
    pub project: Project,
}

/// Why a project could not be loaded.
#[derive(Debug)]
pub enum ProjectError {
    /// The file could not be read.
    Io(std::io::Error),
    /// Not valid RON for a project; the message includes the position.
    Parse(String),
    /// The `format` field is missing or not [`PROJECT_FORMAT`] (carries what was found).
    WrongFormat(String),
    /// Written by a newer version of the app (carries that version).
    TooNew(u32),
    /// Parsed, but breaks a structural rule; one message per problem.
    Invalid(Vec<String>),
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "cannot read project: {e}"),
            Self::Parse(msg) => write!(f, "cannot parse project: {msg}"),
            Self::WrongFormat(found) if found.is_empty() => {
                write!(f, "not a project file (no format field)")
            }
            Self::WrongFormat(found) => write!(
                f,
                "not a project file (format \"{found}\", expected \"{PROJECT_FORMAT}\")"
            ),
            Self::TooNew(v) => write!(
                f,
                "project version {v} is newer than this app supports ({PROJECT_VERSION})"
            ),
            Self::Invalid(problems) => {
                write!(f, "invalid project: {}", problems.join("; "))
            }
        }
    }
}

impl std::error::Error for ProjectError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            _ => None,
        }
    }
}

/// Old file versions.
///
/// When the model changes incompatibly, the previous version's serde types
/// are copied here as `vN` (for example `legacy::v1`) and never deleted. The
/// loader reads such a file with the `vN` types and maps them to the current
/// model in [`migrate`], one step at a time (`v1 -> v2 -> ...`). Version 1 is
/// a subset of version 2 (every struct has `#[serde(default)]`), so there is
/// nothing here yet. Version 2 exists so that an older build reports a
/// percussion project (a drum kit or a percussion field) as too new instead of
/// dropping the new fields or failing to parse. Version 3 does the same for
/// instrument channels, version 4 for automation lanes and version 5 for
/// unison, pink noise, LFO sync, LFO 2, the mod envelope and the mod slots,
/// version 6 for a patch that is not a synth sound, version 7 for a pedal
/// mode of the Drive insert or a Cabinet, version 8 for a modulation effect,
/// version 9 for a plucked string and version 10 for a crash cymbal.
pub mod legacy {}

/// Turns the text of a file of `version` (1..=[`PROJECT_VERSION`]) into the
/// current model. Versions 1 to 10 are all read directly.
fn migrate(version: u32, text: &str) -> Result<Project, ProjectError> {
    debug_assert!((1..=PROJECT_VERSION).contains(&version));
    let file: ProjectFile = ron::from_str(text).map_err(|e| ProjectError::Parse(e.to_string()))?;
    Ok(file.project)
}

/// Reads a project from RON text (a leading UTF-8 byte order mark is ignored).
///
/// 1. Only the [`Header`] is parsed: the format must be [`PROJECT_FORMAT`], a
///    version of 0 counts as 1, and a newer one is [`ProjectError::TooNew`].
/// 2. The text is migrated to the current model (see [`legacy`]).
/// 3. Numbers are clamped, notes sorted, session ids and slots assigned
///    ([`validate_and_normalize`]); structural problems are reported as
///    [`ProjectError::Invalid`] instead of being fixed.
///
/// Never panics, whatever the input.
pub fn project_from_ron(text: &str) -> Result<Project, ProjectError> {
    // Some editors (Windows Notepad) write a byte order mark.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let header: Header = ron::from_str(text).map_err(|e| ProjectError::Parse(e.to_string()))?;
    if header.format != PROJECT_FORMAT {
        return Err(ProjectError::WrongFormat(header.format));
    }
    let version = header.version.max(1);
    if version > PROJECT_VERSION {
        return Err(ProjectError::TooNew(version));
    }
    let mut project = migrate(version, text)?;
    validate_and_normalize(&mut project).map_err(ProjectError::Invalid)?;
    Ok(project)
}

/// Whether a patch uses a field, or a lane names a parameter, that needs
/// version 5. A version 4 build would call such a lane invalid instead of too
/// new, so the lane counts even while the patch is at its defaults.
fn needs_version_five(project: &Project) -> bool {
    project.patches.iter().any(PatchSpec::uses_depth)
        || project.tracks.iter().any(|t| {
            t.automation
                .keys()
                .any(|target| matches!(target, TrackParam::Sound { param, .. } if param.is_depth()))
        })
}

/// Whether a patch is a crash, played by a track or not, which needs version
/// 10: an older build cannot parse the model.
fn needs_version_ten(project: &Project) -> bool {
    project.patches.iter().any(PatchSpec::uses_crash)
}

/// Whether a patch is or keeps a string, or a lane names one of its
/// parameters. As for version 5, an older build would call such a lane invalid
/// instead of too new, so the lane counts on any sound.
fn needs_version_nine(project: &Project) -> bool {
    project.patches.iter().any(PatchSpec::uses_string)
        || project.tracks.iter().any(|t| {
            t.automation.keys().any(
                |target| matches!(target, TrackParam::Sound { param, .. } if param.is_string()),
            )
        })
}

/// The inserts of every strip: tracks, returns, instrument channels and master.
fn inserts(project: &Project) -> impl Iterator<Item = &InsertModel> {
    let tracks = project.tracks.iter().map(|t| &t.strip);
    let returns = project.mixer.returns.iter().map(|r| &r.strip);
    tracks
        .chain(returns)
        .chain(project.channels.values())
        .flat_map(|strip| &strip.inserts)
        .chain(&project.mixer.master.inserts)
}

/// Whether `insert` needs version 7: a Cabinet, which a version 6 build cannot
/// read, or a Drive set to a pedal mode, above 1, by its knob or by any point
/// of its lane, which that build would play as a hard clip, clamp the lane and
/// save that.
fn needs_version_seven(insert: &InsertModel) -> bool {
    let knob = insert.params.get("mode").into_iter().copied();
    let lane = insert.automation.get("mode").into_iter();
    let points = lane.flat_map(|l| l.points.iter().map(|p| p.value));
    match insert.kind {
        EffectKind::Cabinet => true,
        EffectKind::Drive => knob.chain(points).any(|mode| mode > 1.0),
        _ => false,
    }
}

/// Whether `insert`, bypassed or not, needs version 8: it is a modulation
/// effect, which an older build cannot parse.
fn needs_version_eight(insert: &InsertModel) -> bool {
    matches!(
        insert.kind,
        EffectKind::Chorus | EffectKind::Phaser | EffectKind::Tremolo
    )
}

/// The version an insert of `project` needs, if any does: 8 before 7.
fn insert_version(project: &Project) -> Option<u32> {
    if inserts(project).any(needs_version_eight) {
        Some(8)
    } else if inserts(project).any(needs_version_seven) {
        Some(7)
    } else {
        None
    }
}

/// The version `project` is saved as, the newest that anything in it needs:
/// 10 if [`needs_version_ten`], else 9 if [`needs_version_nine`], else what
/// [`insert_version`] says, else 6 if a patch has another [`SoundModel`] than
/// the synth, which an older build would silently play as a synth, else 5
/// if [`needs_version_five`], else 4 if it has an automation lane, else 3 if
/// it has an instrument channel, else 2 if it has a drum kit or a patch uses a
/// percussion field, else 1, so that older builds still open it.
fn file_version(project: &Project) -> u32 {
    // Newest first: a check for a version above 10 goes before this one.
    if needs_version_ten(project) {
        10
    } else if needs_version_nine(project) {
        9
    } else if let Some(version) = insert_version(project) {
        version
    } else if project.patches.iter().any(|p| p.model != SoundModel::Synth) {
        6
    } else if needs_version_five(project) {
        5
    } else {
        version_up_to_four(project)
    }
}

/// The version of a `project` that needs nothing newer than 4.
fn version_up_to_four(project: &Project) -> u32 {
    if project.tracks.iter().any(Track::has_lanes) {
        4
    } else if !project.channels.is_empty() {
        3
    } else if !project.drum_kits.is_empty()
        || project.patches.iter().any(PatchSpec::uses_percussion)
    {
        2
    } else {
        1
    }
}

/// Writes `project` as a project file (ends with a newline). `depth_limit(5)`
/// puts each note, clip and oscillator on one line (PLAN.md 7.2).
#[must_use]
pub fn project_to_ron(project: &Project) -> String {
    let file = ProjectFile {
        format: PROJECT_FORMAT.to_string(),
        version: file_version(project),
        project: project.clone(),
    };
    let config = ron::ser::PrettyConfig::new().depth_limit(5);
    let mut text =
        ron::ser::to_string_pretty(&file, config).expect("a ProjectFile always serializes");
    text.push('\n');
    text
}

/// Counts temporary files of this process, so concurrent saves never share one.
static TMP_COUNTER: AtomicU32 = AtomicU32::new(0);

/// Creates a new, uniquely named, short temporary file next to `target` (a
/// fixed `<path>.tmp` could belong to something else and can exceed the file
/// name limit). Returns the open file and its path. `mode` is the Unix mode it
/// is created with, before the umask.
fn create_tmp(target: &Path, mode: u32) -> std::io::Result<(std::fs::File, PathBuf)> {
    let dir = dir_of(target);
    let mut last = None;
    for _ in 0..16 {
        let n = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = dir.join(format!(".synth-save-{}-{n}.tmp", std::process::id()));
        match std::fs::OpenOptions::new()
            // A recovery file is read back through the handle that wrote it.
            .read(true)
            .write(true)
            .create_new(true)
            .mode(mode)
            .open(&tmp)
        {
            Ok(f) => return Ok((f, tmp)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => last = Some(e),
            Err(e) => return Err(e),
        }
    }
    Err(last.unwrap_or_else(|| std::io::Error::other("no free temporary file name")))
}

/// A new file that replaces `target` only when [`TempTarget::commit`] is
/// called: it is written under a temporary name next to the target, which is
/// removed when the value is dropped uncommitted. `target` is used as it is,
/// so resolve symlinks first ([`resolve_save_target`]).
#[derive(Debug)]
pub struct TempTarget {
    file: std::fs::File,
    tmp: PathBuf,
    target: PathBuf,
    committed: bool,
}

impl TempTarget {
    /// Creates the empty temporary file for `target`. When it will replace a
    /// file it is private until [`TempTarget::commit`] gives it that file's
    /// permissions, so nobody can read more of it than of the target.
    pub fn create(target: &Path) -> std::io::Result<Self> {
        let replaces = std::fs::symlink_metadata(target).is_ok();
        Self::create_with_mode(target, if replaces { 0o600 } else { 0o666 })
    }

    /// [`TempTarget::create`] for a file that only its owner may read from the
    /// start.
    pub(crate) fn create_private(target: &Path) -> std::io::Result<Self> {
        Self::create_with_mode(target, 0o600)
    }

    fn create_with_mode(target: &Path, mode: u32) -> std::io::Result<Self> {
        let (file, tmp) = create_tmp(target, mode)?;
        Ok(Self {
            file,
            tmp,
            target: target.to_path_buf(),
            committed: false,
        })
    }

    /// The file to write into.
    #[must_use]
    pub fn file(&self) -> &std::fs::File {
        &self.file
    }

    /// Gives the file the permissions of the existing target (if there is
    /// one), fsyncs it, renames it over the target and fsyncs the directory
    /// (best effort). Everything written must have been flushed to the file.
    pub fn commit(self) -> std::io::Result<()> {
        self.commit_if(|| Ok(()))
    }

    /// [`TempTarget::commit`], asking `check` between the fsync and the rename:
    /// an error leaves the target as it is. The fsync can take long, so this
    /// is where to stop a save that was cancelled meanwhile.
    pub fn commit_if(self, check: impl FnOnce() -> std::io::Result<()>) -> std::io::Result<()> {
        if let Ok(meta) = std::fs::metadata(&self.target) {
            self.file.set_permissions(meta.permissions())?;
        }
        self.finish(check)
    }

    /// [`TempTarget::commit_if`] with the permissions given, whatever the
    /// target has.
    pub(crate) fn commit_as(
        self,
        permissions: std::fs::Permissions,
        check: impl FnOnce() -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.file.set_permissions(permissions)?;
        self.finish(check)
    }

    /// [`TempTarget::commit`] for a target that must not exist: whatever has
    /// its name by now stays, and the error is `AlreadyExists`.
    pub(crate) fn commit_new(self) -> std::io::Result<()> {
        self.commit_new_if(|| Ok(()))
    }

    /// [`TempTarget::commit_if`] for a target that must not exist: whatever
    /// has its name by now stays, and the error is `AlreadyExists`.
    pub fn commit_new_if(
        mut self,
        check: impl FnOnce() -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        self.file.sync_all()?;
        check()?;
        move_new(&self.tmp, &self.target)?;
        self.committed = true;
        Ok(())
    }

    fn finish(mut self, check: impl FnOnce() -> std::io::Result<()>) -> std::io::Result<()> {
        self.file.sync_all()?;
        check()?;
        std::fs::rename(&self.tmp, &self.target)?;
        self.committed = true;
        sync_dir_of(&self.target);
        Ok(())
    }
}

/// Fsyncs the directory `path` is in (best effort).
fn sync_dir_of(path: &Path) {
    if let Ok(d) = std::fs::File::open(dir_of(path)) {
        let _ = d.sync_all();
    }
}

/// Gives the directory entry `from` the name `to` in the same directory, but
/// never replaces: a name that is taken, also by a dangling symlink, is an
/// `AlreadyExists` error. Of a symlink the link is moved, not its target.
pub(crate) fn move_new(from: &Path, to: &Path) -> std::io::Result<()> {
    use std::io::ErrorKind;
    // Not every file system can do the first two, which are atomic.
    let mut done = Ok(());
    for step in [rename_no_replace, link_unless_taken, rename_unless_taken] {
        done = step(from, to);
        match &done {
            Err(e) if e.kind() != ErrorKind::AlreadyExists => {}
            _ => break,
        }
    }
    done?;
    sync_dir_of(to);
    Ok(())
}

/// [`move_new`] in one step of the kernel.
#[cfg(any(target_os = "linux", target_os = "android", target_vendor = "apple"))]
pub(crate) fn rename_no_replace(from: &Path, to: &Path) -> std::io::Result<()> {
    use rustix::fs::{CWD, RenameFlags, renameat_with};
    Ok(renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE)?)
}

#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
pub(crate) fn rename_no_replace(_: &Path, _: &Path) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// [`move_new`] with a hard link, which fails if the name is taken.
pub(crate) fn link_unless_taken(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::hard_link(from, to)?;
    std::fs::remove_file(from).inspect_err(|_| {
        // One file must not be left with two names.
        let _ = std::fs::remove_file(to);
    })
}

/// [`move_new`] with a rename, which replaces: so the name is first taken with
/// an empty file, which fails if anything has it, and that file is replaced.
/// The last resort: a file that another program puts in place of the empty one
/// between the two calls is lost.
pub(crate) fn rename_unless_taken(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::File::create_new(to)?;
    std::fs::rename(from, to).inspect_err(|_| {
        let _ = std::fs::remove_file(to);
    })
}

impl Drop for TempTarget {
    fn drop(&mut self) {
        if !self.committed {
            let _ = std::fs::remove_file(&self.tmp);
        }
    }
}

/// The directory `path` is in (`.` for a bare file name).
pub(crate) fn dir_of(path: &Path) -> &Path {
    path.parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
}

/// Replaces `target` with `bytes` through a [`TempTarget`].
fn replace_file(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let tmp = TempTarget::create(target)?;
    tmp.file().write_all(bytes)?;
    tmp.commit()
}

/// The file a save writes: `path` with symlinks resolved, also those of its
/// directory when nothing exists there yet, so that a link changed later does
/// not redirect the save. A dangling symlink is refused, because renaming
/// over it would destroy the link.
pub fn resolve_save_target(path: &Path) -> std::io::Result<PathBuf> {
    let err = match std::fs::canonicalize(path) {
        Ok(resolved) => return Ok(resolved),
        Err(e) => e,
    };
    if err.kind() != std::io::ErrorKind::NotFound {
        return Err(err);
    }
    match std::fs::symlink_metadata(path) {
        Ok(meta) if meta.is_symlink() => Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "path is a dangling symlink",
        )),
        // Another save created it since the first look.
        Ok(_) => Ok(in_real_dir(path)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(in_real_dir(path)),
        Err(e) => Err(e),
    }
}

/// `path` with the symlinks of its directory resolved. One that has no such
/// directory, or does not end in a file name (`new/`), stays as it is, for the
/// save to fail on.
fn in_real_dir(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .filter(|name| path.as_os_str().as_bytes().ends_with(name.as_bytes()));
    match (std::fs::canonicalize(dir_of(path)), name) {
        (Ok(dir), Some(name)) => dir.join(name),
        _ => path.to_path_buf(),
    }
}

/// Saves atomically: writes a uniquely named temporary file next to `path`
/// (with the permissions of the file it replaces), fsyncs it, renames it over
/// `path`, then fsyncs the directory (best effort). A crash leaves either the
/// old or the new file, never half of one. A symlink at `path` is followed, so
/// the file it points to is replaced and the link stays; a dangling symlink is
/// an error (nothing is written or replaced). A project that serializes to more
/// than [`MAX_PROJECT_FILE_BYTES`] is refused before anything is touched, since
/// [`load_project`] could not reopen it.
pub fn save_project(path: &Path, project: &Project) -> std::io::Result<()> {
    save_project_resolved(&resolve_save_target(path)?, project)
}

/// [`save_project`] for a `target` that [`resolve_save_target`] already
/// returned: it is not resolved again, so a caller that checked the target
/// (for example against overwriting another file) saves to exactly the file it
/// checked, even if a symlink is swapped in between.
pub fn save_project_resolved(target: &Path, project: &Project) -> std::io::Result<()> {
    replace_file(target, loadable_text(project)?.as_bytes())
}

/// [`save_project_resolved`] for a `target` that must not exist: a file that
/// appeared there since the caller looked stays, and the error is
/// `AlreadyExists`.
pub fn save_project_new(target: &Path, project: &Project) -> std::io::Result<()> {
    let text = loadable_text(project)?;
    let tmp = TempTarget::create(target)?;
    tmp.file().write_all(text.as_bytes())?;
    tmp.commit_new()
}

/// The file text of `project`, refused if [`load_project`] could not reopen it.
pub(crate) fn loadable_text(project: &Project) -> std::io::Result<String> {
    let text = project_to_ron(project);
    if text.len() as u64 > MAX_PROJECT_FILE_BYTES {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "project is larger than the 64 MiB load limit",
        ));
    }
    Ok(text)
}

/// Largest project file [`load_project`] reads.
pub const MAX_PROJECT_FILE_BYTES: u64 = 64 * 1024 * 1024;

fn invalid_input(msg: &str) -> ProjectError {
    ProjectError::Io(std::io::Error::new(std::io::ErrorKind::InvalidInput, msg))
}

/// Reads and parses a project file (see [`project_from_ron`]). Only regular
/// files up to [`MAX_PROJECT_FILE_BYTES`] are read, so a device or a huge
/// file cannot exhaust memory.
pub fn load_project(path: &Path) -> Result<Project, ProjectError> {
    read_project(open_regular(path).map_err(ProjectError::Io)?)
}

/// Opens a regular file (symlinks followed) for reading. Anything else is
/// refused before it is opened, since opening a pipe can wait forever.
pub(crate) fn open_regular(path: &Path) -> std::io::Result<std::fs::File> {
    if !std::fs::metadata(path)?.is_file() {
        return Err(not_regular());
    }
    open_without_waiting(path, std::fs::File::options().read(true))
}

pub(crate) fn not_regular() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::InvalidInput, "not a regular file")
}

/// Opens `path`, which was a regular file when the caller looked. If a pipe
/// took its place since, this neither waits for its other end nor returns it.
/// `O_NONBLOCK` changes nothing for a regular file.
pub(crate) fn open_without_waiting(
    path: &Path,
    options: &mut std::fs::OpenOptions,
) -> std::io::Result<std::fs::File> {
    let file = options
        .custom_flags(OFlags::NONBLOCK.bits().cast_signed())
        .open(path)?;
    if file.metadata()?.is_file() {
        Ok(file)
    } else {
        Err(not_regular())
    }
}

/// The rest of `file`, or `None` if that is more than `limit` bytes.
pub(crate) fn read_capped(file: impl Read, limit: u64) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    file.take(limit + 1).read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= limit).then_some(bytes))
}

/// [`load_project`] for an open file, read from where it stands.
pub(crate) fn read_project(file: impl Read) -> Result<Project, ProjectError> {
    let bytes = read_capped(file, MAX_PROJECT_FILE_BYTES)
        .map_err(ProjectError::Io)?
        .ok_or_else(|| invalid_input("file is larger than 64 MiB"))?;
    let text = String::from_utf8(bytes)
        .map_err(|e| ProjectError::Io(std::io::Error::new(std::io::ErrorKind::InvalidData, e)))?;
    project_from_ron(&text)
}
