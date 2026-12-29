//! The song model: tracks, clips, patterns, notes, patches and the mixer model,
//! plus timing, undo history and compilation to a `Score` for the engine.
//!
//! No audio and no threads live here. See PLAN.md section 4.

pub mod automation;
pub mod compile;
pub mod demo;
pub mod dirty;
pub mod edit;
mod edit_automation;
mod edit_channel;
mod edit_kit;
mod edit_mixer;
mod edit_patch;
pub mod effect_param;
pub mod file;
pub mod history;
pub mod ids;
pub mod library;
pub mod model;
pub mod note_len;
pub mod patch;
pub mod patch_param;
pub mod recovery;
pub mod routing;
mod sidechain;
pub mod timing;
pub mod validate;

pub use dirty::Dirty;
pub use edit::{Edit, EditError};
pub use file::{
    MAX_PROJECT_FILE_BYTES, PROJECT_FORMAT, PROJECT_VERSION, ProjectError, TempTarget,
    load_project, project_from_ron, project_to_ron, resolve_save_target, save_project,
    save_project_new, save_project_resolved,
};
pub use history::History;
pub use model::Project;
