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
//! | `001` | arrangement keys: `1 << 61 \| kind << 56 \| id` with `kind < 8` ([`clip_move_key`], [`clip_len_key`], [`loop_start_key`], [`loop_end_key`]) |
//!
//! Note and clip ids are session counters and fit in [`NOTE_ID_BITS`] bits.

use project::ids::{ClipId, NoteId};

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

/// Family bit of the arrangement keys (bits 63 and 62 stay clear).
const ARRANGEMENT_FAMILY: u64 = 1 << 61;

/// Kinds of arrangement key, at most 8 so `kind << 56` stays below bit 59.
const CLIP_MOVE: u64 = 0;
const CLIP_LEN: u64 = 1;
const LOOP_START: u64 = 2;
const LOOP_END: u64 = 3;

fn arrangement_key(kind: u64, id: u64) -> u64 {
    debug_assert!(
        kind < 8 && id < 1 << NOTE_ID_BITS,
        "key kind {kind}, id {id}"
    );
    ARRANGEMENT_FAMILY | (kind << NOTE_ID_BITS) | (id & ((1 << NOTE_ID_BITS) - 1))
}

/// Held clip move keys: one undo step per clip.
pub(crate) fn clip_move_key(id: ClipId) -> u64 {
    arrangement_key(CLIP_MOVE, id.0)
}

/// Held clip resize keys: one undo step per clip.
pub(crate) fn clip_len_key(id: ClipId) -> u64 {
    arrangement_key(CLIP_LEN, id.0)
}

/// Repeated loop start edits: one undo step.
pub(crate) fn loop_start_key() -> u64 {
    arrangement_key(LOOP_START, 0)
}

/// Repeated loop end edits: one undo step.
pub(crate) fn loop_end_key() -> u64 {
    arrangement_key(LOOP_END, 0)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use project::ids::PatchId;
    use project::patch_param::PATCH_PARAMS;

    use super::*;

    fn boundary_ids() -> impl Iterator<Item = u64> {
        (0..1000).chain([0, 1, (1 << NOTE_ID_BITS) - 1])
    }

    fn note_keys(id: u64) -> [u64; 5] {
        let (note, clip) = (NoteId(id), ClipId(id));
        [
            velocity_key(note),
            note_move_key(note),
            note_len_key(note),
            clip_move_key(clip),
            clip_len_key(clip),
        ]
    }

    #[test]
    fn loop_keys_are_distinct_arrangement_keys() {
        let keys = [loop_start_key(), loop_end_key()];
        assert_ne!(keys[0], keys[1]);
        for key in keys {
            assert_eq!(key >> 61, 0b001, "arrangement family");
        }
    }

    #[test]
    fn coalesce_keys_are_disjoint() {
        let mut seen = HashSet::new();
        for id in boundary_ids().collect::<HashSet<_>>() {
            for (n, key) in note_keys(id).into_iter().enumerate() {
                let family = if n < 3 { 0b10 } else { 0b00 };
                assert_eq!(key >> 62, family, "family of kind {n}, id {id}");
                assert!(seen.insert(key), "one key per kind and id, id {id}");
            }
        }
        seen.extend([loop_start_key(), loop_end_key()]);
        assert_eq!(
            seen.len(),
            5 * boundary_ids().collect::<HashSet<_>>().len() + 2
        );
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
