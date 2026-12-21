//! Undo coalescing keys (PLAN.md 4.4).
//!
//! `App::edit` takes an optional `u64` key: consecutive edits with the same key
//! inside the coalescing window merge into one undo step. The key space is split
//! by the top bits so unrelated edit families never merge:
//!
//! | bits 63..62 | family |
//! |---|---|
//! | `10` | per-note keys: [`velocity_key`] (`1 << 63 \| note id`), [`note_move_key`] (also bit 61) and [`note_len_key`] (also bit 60) |
//! | `01` | patch parameters (`PatchParamId::coalesce_key`, `1 << 62 \| patch << 16 \| param`) |
//!
//! Note ids are session counters and fit in [`NOTE_ID_BITS`] bits.

use project::ids::NoteId;

/// Bits of a note id that a key keeps; the bits above hold the family.
pub(crate) const NOTE_ID_BITS: u32 = 56;

/// Family bit of the per-note keys.
const NOTE_FAMILY: u64 = 1 << 63;

/// Coalesce keys of velocity edits: one undo step per note while a key is held.
pub(crate) fn velocity_key(id: NoteId) -> u64 {
    NOTE_FAMILY | (id.0 & ((1 << NOTE_ID_BITS) - 1))
}

/// Held move keys: one undo step per note (or selection, by its lowest note).
pub(crate) fn note_move_key(id: NoteId) -> u64 {
    velocity_key(id) | MOVE_BIT
}

/// Held length keys: one undo step per note (or selection, by its lowest note).
pub(crate) fn note_len_key(id: NoteId) -> u64 {
    velocity_key(id) | LEN_BIT
}

const MOVE_BIT: u64 = 1 << 61;
const LEN_BIT: u64 = 1 << 60;

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use project::ids::PatchId;
    use project::patch_param::PATCH_PARAMS;

    use super::*;

    fn boundary_ids() -> impl Iterator<Item = u64> {
        (0..1000).chain([0, 1, (1 << NOTE_ID_BITS) - 1])
    }

    fn note_keys(id: u64) -> [u64; 3] {
        let id = NoteId(id);
        [velocity_key(id), note_move_key(id), note_len_key(id)]
    }

    #[test]
    fn coalesce_keys_are_disjoint() {
        let mut seen = HashSet::new();
        for id in boundary_ids().collect::<HashSet<_>>() {
            for key in note_keys(id) {
                assert_eq!(key >> 62, 0b10, "note family, id {id}");
                assert!(seen.insert(key), "one key per kind and id, id {id}");
            }
        }
        assert_eq!(velocity_key(NoteId(5)), (1 << 63) | 5, "layout is stable");
    }

    #[test]
    fn coalesce_keys_do_not_collide_with_patch_params() {
        let note_keys: HashSet<u64> = boundary_ids().flat_map(note_keys).collect();
        for patch in [PatchId(0), PatchId(1), PatchId(u32::MAX)] {
            let mut seen = HashSet::new();
            for desc in PATCH_PARAMS {
                let key = desc.id.coalesce_key(patch);
                assert_eq!(key >> 62, 0b01, "patch parameter family");
                assert!(seen.insert(key), "unique per parameter");
                assert!(!note_keys.contains(&key));
            }
        }
    }
}
