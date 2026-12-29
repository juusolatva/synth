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
//! | `001` | arrangement keys: `1 << 61 \| kind << 56 \| id` with `kind < 8` ([`clip_move_key`], [`clip_len_key`], [`loop_start_key`], [`loop_end_key`], [`auto_value_key`], [`auto_move_key`]) |
//! | `0001` | mixer keys: `1 << 60 \| kind << 56 \| class << 54 \| strip id << 22 \| extra` ([`fader_key`], [`pan_key`], [`trim_key`]) |
//! | `11` | recording keys: `3 << 62 \| step` ([`take_key`]); `History` merges these however far apart they are |
//!
//! Note and clip ids are session counters and fit in [`NOTE_ID_BITS`] bits.

use project::history::UNTIMED_KEYS;
use project::ids::{ClipId, NoteId, ReturnId, StripId};

use crate::channel_page::PadRef;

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
const AUTO_VALUE: u64 = 4;
const AUTO_MOVE: u64 = 5;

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

/// Held value keys of an automation point: one undo step per point. `hash`
/// names the track, the parameter and the point's tick.
pub(crate) fn auto_value_key(hash: u64) -> u64 {
    arrangement_key(AUTO_VALUE, hash & ((1 << NOTE_ID_BITS) - 1))
}

/// Held move keys of an automation point: one undo step per point. `hash`
/// names the track, the parameter and the tick the point started from.
pub(crate) fn auto_move_key(hash: u64) -> u64 {
    arrangement_key(AUTO_MOVE, hash & ((1 << NOTE_ID_BITS) - 1))
}

/// The coalesce key of one undo step of recording. The caller counts `step`
/// up whenever a new undo step is to begin, and never reuses one.
pub(crate) fn take_key(step: u64) -> u64 {
    UNTIMED_KEYS | (step & !UNTIMED_KEYS)
}

/// Family bit of the mixer keys (bits 63 to 61 stay clear).
const MIXER_FAMILY: u64 = 1 << 60;

/// Kinds of mixer key, at most 16 so `kind << 56` stays below bit 60.
const MIXER_FADER: u64 = 0;
const MIXER_PAN: u64 = 1;
const MIXER_TRIM: u64 = 2;
const MIXER_SEND_LEVEL: u64 = 3;
const MIXER_INSERT_PARAM: u64 = 4;
const MIXER_CHOKE: u64 = 5;

/// Bits of the `extra` field of a mixer key (an insert index and parameter,
/// or a send's return).
const MIXER_EXTRA_BITS: u32 = 22;

fn mixer_key(kind: u64, strip: StripId, extra: u64) -> u64 {
    debug_assert!(kind < 16 && extra < 1 << MIXER_EXTRA_BITS, "{kind} {extra}");
    let (class, id) = match strip {
        StripId::Master => (0, 0),
        StripId::Track(t) => (1, u64::from(t.0)),
        StripId::Return(r) => (2, u64::from(r.0)),
        StripId::Channel(p) => (3, u64::from(p.0)),
    };
    MIXER_FAMILY
        | (kind << 56)
        | (class << 54)
        | (id << MIXER_EXTRA_BITS)
        | (extra & ((1 << MIXER_EXTRA_BITS) - 1))
}

/// Held fader keys: one undo step per strip.
pub(crate) fn fader_key(strip: StripId) -> u64 {
    mixer_key(MIXER_FADER, strip, 0)
}

/// Held pan keys: one undo step per strip.
pub(crate) fn pan_key(strip: StripId) -> u64 {
    mixer_key(MIXER_PAN, strip, 0)
}

/// Held trim keys: one undo step per strip.
pub(crate) fn trim_key(strip: StripId) -> u64 {
    mixer_key(MIXER_TRIM, strip, 0)
}

/// Held send level keys: one undo step per send (a track's send to a return).
pub(crate) fn send_level_key(strip: StripId, to: ReturnId) -> u64 {
    let extra = u64::from(to.0) & ((1 << MIXER_EXTRA_BITS) - 1);
    mixer_key(MIXER_SEND_LEVEL, strip, extra)
}

/// Held choke group keys: one undo step per pad. The group belongs to the kit,
/// not to the patch, which another kit's pad may share: the kit takes the
/// place of the strip's id.
pub(crate) fn choke_key(pad: PadRef) -> u64 {
    let kit = u64::from(pad.kit.0) << MIXER_EXTRA_BITS;
    mixer_key(MIXER_CHOKE, StripId::Master, u64::from(pad.note)) | kit
}

/// Bits of a parameter index in an insert parameter key.
const PARAM_BITS: u32 = 16;

/// Held insert parameter keys: one undo step per parameter of one insert.
pub(crate) fn insert_param_key(strip: StripId, index: u8, param: u16) -> u64 {
    let extra = (u64::from(index) << PARAM_BITS) | u64::from(param);
    mixer_key(MIXER_INSERT_PARAM, strip, extra)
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
        // The automation keys keep any hash inside the family.
        for key in [auto_value_key(u64::MAX), auto_move_key(u64::MAX)] {
            assert_eq!(key >> 61, 0b001, "arrangement family");
            assert!(seen.insert(key), "a kind of its own");
        }
        assert_eq!(
            seen.len(),
            5 * boundary_ids().collect::<HashSet<_>>().len() + 4
        );
        assert_eq!(velocity_key(NoteId(5)), (1 << 63) | 5, "layout is stable");
    }

    #[test]
    fn mixer_coalesce_keys_disjoint() {
        use project::ids::{PatchId, ReturnId, TrackId};
        let strips = [
            StripId::Master,
            StripId::Track(TrackId(0)),
            StripId::Track(TrackId(1)),
            StripId::Track(TrackId(u32::MAX)),
            StripId::Return(ReturnId(0)),
            StripId::Return(ReturnId(1)),
            StripId::Return(ReturnId(u32::MAX)),
            StripId::Channel(PatchId(1)),
            StripId::Channel(PatchId(u32::MAX)),
        ];
        let mut seen = HashSet::new();
        for kind in 0..16 {
            for strip in strips {
                for extra in [0, 1, (1 << MIXER_EXTRA_BITS) - 1] {
                    let key = mixer_key(kind, strip, extra);
                    assert_eq!(key >> 60, 0b0001, "mixer family");
                    assert!(seen.insert(key), "kind {kind} {strip:?} {extra}");
                }
            }
        }
        assert_eq!(seen.len(), 16 * strips.len() * 3);
        assert_eq!(fader_key(StripId::Master), 1 << 60, "layout is stable");
        let track = StripId::Track(TrackId(1));
        let held = [fader_key(track), pan_key(track), trim_key(track)];
        assert!(held.iter().all(|k| seen.contains(k)));
        assert_eq!(held.iter().collect::<HashSet<_>>().len(), 3);
        // The send and parameter keys have their own kinds, one key per send
        // and per insert parameter, and stay in the mixer family.
        let to = ReturnId(2);
        let own = [
            send_level_key(track, to),
            send_level_key(track, ReturnId(3)),
            insert_param_key(track, 0, 3),
            insert_param_key(track, 1, 3),
            insert_param_key(track, 0, 4),
            insert_param_key(StripId::Master, 0, 3),
        ];
        assert_eq!(own.iter().collect::<HashSet<_>>().len(), own.len());
        for key in own {
            assert_eq!(key >> 60, 0b0001, "mixer family");
            assert!(!held.contains(&key));
        }
        assert_eq!((own[0] >> 56) & 0xf, MIXER_SEND_LEVEL);
        assert_eq!((own[2] >> 56) & 0xf, MIXER_INSERT_PARAM);
        let others: HashSet<u64> = boundary_ids().flat_map(note_keys).collect();
        assert!(seen.is_disjoint(&others));
        assert!(!seen.contains(&loop_start_key()) && !seen.contains(&loop_end_key()));
    }

    #[test]
    fn take_keys_are_alone_in_their_family() {
        let takes = [0, 1, (1 << 62) - 1].map(take_key);
        assert!(takes.iter().all(|k| k >> 62 == 0b11));
        assert_eq!(takes.iter().collect::<HashSet<_>>().len(), 3);
        let others = boundary_ids().flat_map(note_keys);
        let patch = PATCH_PARAMS
            .iter()
            .map(|d| d.id.coalesce_key(PatchId(u32::MAX)));
        let rest = [loop_start_key(), loop_end_key(), fader_key(StripId::Master)];
        for key in others.chain(patch).chain(rest) {
            assert!(key < UNTIMED_KEYS, "{key:#x} would merge without a window");
        }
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
