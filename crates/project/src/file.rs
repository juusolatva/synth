//! Project files (`*.song.ron`, PLAN.md 7.1 and 7.2): reading with a header
//! probe, migration and validation, and atomic saving.

use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::model::Project;
use crate::validate::validate_and_normalize;

/// The `format` value of a project file.
pub const PROJECT_FORMAT: &str = "synth-project";
/// The file version this build writes and the newest it reads.
pub const PROJECT_VERSION: u32 = 1;

/// The first thing read from a file. serde skips every other field, so this
/// works even when `project` has a shape this build does not know.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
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
/// the current model, so there is nothing here yet. Adding optional fields is
/// not a version change: every struct has `#[serde(default)]`.
pub mod legacy {}

/// Turns the text of a file of `version` (1..=[`PROJECT_VERSION`]) into the
/// current model. Version 1 is current, so it is read directly.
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

/// Writes `project` as a project file (ends with a newline). `depth_limit(5)`
/// puts each note, clip and oscillator on one line (PLAN.md 7.2).
#[must_use]
pub fn project_to_ron(project: &Project) -> String {
    let file = ProjectFile {
        format: PROJECT_FORMAT.to_string(),
        version: PROJECT_VERSION,
        project: project.clone(),
    };
    let config = ron::ser::PrettyConfig::new().depth_limit(5);
    let mut text =
        ron::ser::to_string_pretty(&file, config).expect("a ProjectFile always serializes");
    text.push('\n');
    text
}

fn tmp_path(path: &Path) -> PathBuf {
    let mut s = path.as_os_str().to_owned();
    s.push(".tmp");
    PathBuf::from(s)
}

fn write_synced(tmp: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut f = std::fs::File::create(tmp)?;
    f.write_all(bytes)?;
    f.sync_all()
}

/// Saves atomically: writes `<path>.tmp` next to `path`, fsyncs it, renames
/// it over `path`, then fsyncs the directory (best effort). A crash leaves
/// either the old or the new file, never half of one.
pub fn save_project(path: &Path, project: &Project) -> std::io::Result<()> {
    let tmp = tmp_path(path);
    let result = write_synced(&tmp, project_to_ron(project).as_bytes())
        .and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return result;
    }
    let dir = path
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    if let Ok(d) = std::fs::File::open(dir) {
        let _ = d.sync_all();
    }
    Ok(())
}

/// Reads and parses a project file (see [`project_from_ron`]).
pub fn load_project(path: &Path) -> Result<Project, ProjectError> {
    let text = std::fs::read_to_string(path).map_err(ProjectError::Io)?;
    project_from_ron(&text)
}
