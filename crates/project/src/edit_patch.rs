//! The patch knob edit (PLAN.md 4.4): `SetPatchParam`.

use crate::dirty::{Dirty, MixerOp};
use crate::edit::{Applied, Edit, EditError};
use crate::ids::PatchId;
use crate::model::Project;
use crate::patch_param::PatchParamId;

impl Project {
    /// Sets parameter `id` of `patch` to `value` (clamped by its row). The
    /// patch must exist and have the parameter (a missing oscillator is
    /// `Invalid`). The inverse sets the old value; a value that clamps to the
    /// current one is allowed.
    pub(crate) fn set_patch_param(
        &mut self,
        patch: PatchId,
        id: PatchParamId,
        value: f32,
    ) -> Applied {
        let pi = self.patch_index(patch)?;
        let spec = &mut self.patches[pi];
        let old = spec.get_param(id).ok_or_else(|| {
            EditError::Invalid(format!("patch {} has no parameter {:#06x}", patch.0, id.0))
        })?;
        spec.set_param(id, value);
        let stored = spec.get_param(id).unwrap_or(old);
        Ok((
            Edit::SetPatchParam {
                patch,
                id,
                value: old,
            },
            Dirty::op(MixerOp::PatchParam {
                patch,
                id,
                value: stored,
            }),
        ))
    }
}
