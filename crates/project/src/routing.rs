//! The routing table: where tracks send their output, which inserts listen to
//! which track (sidechain keys) and in which order tracks must be processed.
//!
//! It lives in `project` (pure data, no dependencies) because edit validation
//! needs the same cycle check the engine relies on. PLAN.md 5.8.

use std::fmt;

use crate::ids::{MAX_INSERTS, MAX_RETURNS, MAX_TRACKS, TrackId};
use crate::model::{EffectKind, InsertModel, Output, Project, Tap};

/// Strip index of track slot 0; track slot `s` is `TRACK_BASE + s`.
pub const TRACK_BASE: usize = 0;
/// Strip index of return slot 0.
pub const RETURN_BASE: usize = 64;
/// Strip index of the master strip.
pub const MASTER_INDEX: usize = 72;
/// Number of strips (64 tracks, 8 returns, master).
pub const STRIP_COUNT: usize = 73;
/// Number of key entries: one per strip and insert position.
pub const KEY_ENTRIES: usize = STRIP_COUNT * MAX_INSERTS;

/// A sidechain key source: the track in slot `src`, read at `tap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyRoute {
    pub src: u8,
    pub tap: Tap,
}

/// Everything the engine needs to route and order tracks. One fixed-size
/// struct (about 1.3 KB, see the size assert below), built on the UI thread and boxed to ship.
#[derive(Debug, Clone, PartialEq)]
pub struct RoutingTable {
    /// Per track slot; unused slots are `Master`.
    pub outputs: [Output; MAX_TRACKS],
    /// Index = `strip_index * MAX_INSERTS + insert position`.
    pub keys: [Option<KeyRoute>; KEY_ENTRIES],
    /// Bit `s`: track `s` must write its pre-fader tap.
    pub tapped_pre: u64,
    /// Bit `s`: track `s` must write its post-fader tap.
    pub tapped_post: u64,
    /// Live track slots, sources before destinations.
    pub order: [u8; MAX_TRACKS],
    pub order_len: u8,
}

// The table is boxed to ship, but keep it small enough that copying it stays cheap.
const _: () = assert!(std::mem::size_of::<RoutingTable>() <= 1536);

impl Default for RoutingTable {
    fn default() -> Self {
        Self {
            outputs: [Output::Master; MAX_TRACKS],
            keys: [None; KEY_ENTRIES],
            tapped_pre: 0,
            tapped_post: 0,
            order: [0; MAX_TRACKS],
            order_len: 0,
        }
    }
}

impl RoutingTable {
    /// The key route of insert `insert` on strip `strip_index`, if any.
    #[must_use]
    pub fn key(&self, strip_index: usize, insert: usize) -> Option<KeyRoute> {
        if strip_index >= STRIP_COUNT || insert >= MAX_INSERTS {
            return None;
        }
        self.keys[strip_index * MAX_INSERTS + insert]
    }

    /// The track slots in processing order.
    #[must_use]
    pub fn order(&self) -> &[u8] {
        &self.order[..usize::from(self.order_len).min(MAX_TRACKS)]
    }

    /// Debug check: no duplicates, all slots below 64, every key source
    /// precedes its destination track.
    #[must_use]
    pub fn order_is_valid(&self) -> bool {
        if usize::from(self.order_len) > MAX_TRACKS {
            return false;
        }
        let mut position = [usize::MAX; MAX_TRACKS];
        for (i, &slot) in self.order().iter().enumerate() {
            let Some(p) = position.get_mut(usize::from(slot)) else {
                return false;
            };
            if *p != usize::MAX {
                return false;
            }
            *p = i;
        }
        self.keys_follow_order(&position)
    }

    fn keys_follow_order(&self, position: &[usize; MAX_TRACKS]) -> bool {
        (0..MAX_TRACKS).all(|dst| {
            let dst_pos = position[dst];
            (0..MAX_INSERTS)
                .filter_map(|i| self.key(TRACK_BASE + dst, i))
                .all(|k| dst_pos == usize::MAX || position[usize::from(k.src)] < dst_pos)
        })
    }
}

/// Why a project's sidechain routing cannot be built.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoutingError {
    /// An insert on `track` keys from `track` itself.
    SelfKey { track: TrackId },
    /// These tracks key each other in a loop (or from one that does).
    Cycle { tracks: Vec<TrackId> },
    /// A key names a track that does not exist.
    MissingSource { owner: String, track: TrackId },
    /// A sidechain on an effect that has no key input.
    NotAccepted { owner: String, kind: EffectKind },
}

impl fmt::Display for RoutingError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SelfKey { track } => write!(f, "sidechain cycle: track {} keys itself", track.0),
            Self::Cycle { tracks } => {
                let ids: Vec<String> = tracks.iter().map(|t| t.0.to_string()).collect();
                write!(f, "sidechain cycle: tracks {}", ids.join(", "))
            }
            Self::MissingSource { owner, track } => {
                write!(f, "{owner}: sidechain names missing track {}", track.0)
            }
            Self::NotAccepted { owner, kind } => {
                write!(f, "{owner}: {kind:?} has no sidechain input")
            }
        }
    }
}

impl std::error::Error for RoutingError {}

/// Builds the routing table: outputs, key routes, tap masks and a
/// deterministic processing order (Kahn's algorithm over track slots; the
/// lowest ready slot goes first).
///
/// Only edges between tracks order anything: returns and master always run
/// after every track.
///
/// # Errors
/// A [`RoutingError`] for a key on a missing track, on itself, on an effect
/// without a key input, or for a cycle.
pub fn build_routing(project: &Project) -> Result<Box<RoutingTable>, RoutingError> {
    let mut table = Box::<RoutingTable>::default();
    let mut preds = [0u64; MAX_TRACKS];
    let mut live = 0u64;
    for t in project.tracks.iter().filter(|t| in_range(t.slot.0)) {
        let s = usize::from(t.slot.0);
        live |= 1 << s;
        table.outputs[s] = t.strip.output;
        let owner = format!("track \"{}\"", t.name);
        let strip = KeyedStrip {
            index: TRACK_BASE + s,
            owner: &owner,
            inserts: &t.strip.inserts,
        };
        let edges = add_keys(project, &mut table, &strip)?;
        if edges & (1 << s) != 0 {
            return Err(RoutingError::SelfKey { track: t.id });
        }
        preds[s] = edges;
    }
    for r in project
        .mixer
        .returns
        .iter()
        .filter(|r| usize::from(r.slot.0) < MAX_RETURNS)
    {
        let owner = format!("return \"{}\"", r.name);
        let strip = KeyedStrip {
            index: RETURN_BASE + usize::from(r.slot.0),
            owner: &owner,
            inserts: &r.strip.inserts,
        };
        add_keys(project, &mut table, &strip)?;
    }
    let master = KeyedStrip {
        index: MASTER_INDEX,
        owner: "master",
        inserts: &project.mixer.master.inserts,
    };
    add_keys(project, &mut table, &master)?;
    order_tracks(project, &mut table, &preds, live)?;
    Ok(table)
}

fn in_range(slot: u8) -> bool {
    usize::from(slot) < MAX_TRACKS
}

/// One strip whose insert keys are recorded: its table index, a name for
/// errors and its inserts.
struct KeyedStrip<'a> {
    index: usize,
    owner: &'a str,
    inserts: &'a [InsertModel],
}

/// Records the keys of one strip's inserts; returns the mask of source slots.
fn add_keys(
    project: &Project,
    table: &mut RoutingTable,
    strip: &KeyedStrip,
) -> Result<u64, RoutingError> {
    let KeyedStrip {
        index: strip_index,
        owner,
        inserts,
    } = *strip;
    let mut sources = 0u64;
    for (pos, ins) in inserts.iter().enumerate().take(MAX_INSERTS) {
        let Some(sc) = ins.sidechain else { continue };
        if !ins.kind.accepts_sidechain() {
            let owner = owner.to_string();
            return Err(RoutingError::NotAccepted {
                owner,
                kind: ins.kind,
            });
        }
        let src = project
            .tracks
            .iter()
            .find(|t| t.id == sc.track && in_range(t.slot.0))
            .ok_or_else(|| RoutingError::MissingSource {
                owner: owner.to_string(),
                track: sc.track,
            })?;
        table.keys[strip_index * MAX_INSERTS + pos] = Some(KeyRoute {
            src: src.slot.0,
            tap: sc.tap,
        });
        let bit = 1u64 << src.slot.0;
        match sc.tap {
            Tap::PreFader => table.tapped_pre |= bit,
            Tap::PostFader => table.tapped_post |= bit,
        }
        sources |= bit;
    }
    Ok(sources)
}

fn order_tracks(
    project: &Project,
    table: &mut RoutingTable,
    preds: &[u64; MAX_TRACKS],
    live: u64,
) -> Result<(), RoutingError> {
    let mut done = 0u64;
    let mut len = 0usize;
    while let Some(slot) = lowest_ready(preds, live, done) {
        table.order[len] = slot;
        len += 1;
        done |= 1 << slot;
    }
    table.order_len = u8::try_from(len).unwrap_or(u8::MAX);
    if done == live {
        return Ok(());
    }
    let tracks = project
        .tracks
        .iter()
        .filter(|t| in_range(t.slot.0) && (live & !done) & (1 << t.slot.0) != 0)
        .map(|t| t.id)
        .collect();
    Err(RoutingError::Cycle { tracks })
}

/// The lowest live, unprocessed slot whose key sources are all done.
fn lowest_ready(preds: &[u64; MAX_TRACKS], live: u64, done: u64) -> Option<u8> {
    let mut pending = live & !done;
    while pending != 0 {
        let slot = pending.trailing_zeros();
        pending &= pending - 1;
        if preds[slot as usize] & !done == 0 {
            return u8::try_from(slot).ok();
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ids::{ReturnId, Slot};
    use crate::model::{ReturnModel, SidechainModel, Track};

    fn track(id: u32, slot: u8) -> Track {
        Track {
            id: TrackId(id),
            name: format!("t{id}"),
            slot: Slot(slot),
            ..Track::default()
        }
    }

    fn keyed(source: u32, tap: Tap) -> InsertModel {
        InsertModel {
            kind: EffectKind::Compressor,
            sidechain: Some(SidechainModel {
                track: TrackId(source),
                tap,
            }),
            ..InsertModel::default()
        }
    }

    /// Track ids equal slots; `keys` lists `(destination, source)` pairs.
    fn project_with(slots: &[u8], keys: &[(u8, u8)]) -> Project {
        let mut p = Project {
            tracks: slots.iter().map(|&s| track(u32::from(s), s)).collect(),
            ..Project::default()
        };
        for &(dst, src) in keys {
            let t = p.tracks.iter_mut().find(|t| t.slot.0 == dst).unwrap();
            t.strip.inserts.push(keyed(u32::from(src), Tap::PostFader));
        }
        p
    }

    #[test]
    fn order_is_deterministic() {
        // Diamond: 5 keys from 2 and 9, and 2 and 9 both key from 7. Slot 1 is independent.
        let p = project_with(&[5, 2, 9, 7, 1], &[(5, 2), (5, 9), (2, 7), (9, 7)]);
        let first = build_routing(&p).unwrap();
        assert_eq!(first.order(), [1, 7, 2, 9, 5]);
        for _ in 0..100 {
            assert_eq!(*build_routing(&p).unwrap(), *first);
        }
    }

    #[test]
    fn order_puts_sources_before_destinations() {
        let p = project_with(&[40, 3], &[(3, 40)]);
        let t = build_routing(&p).unwrap();
        assert_eq!(t.order(), [40, 3]);
        assert!(t.order_is_valid());
    }

    #[test]
    fn order_is_valid_rejects_bad_tables() {
        let p = project_with(&[40, 3], &[(3, 40)]);
        let mut t = build_routing(&p).unwrap();
        t.order[..2].copy_from_slice(&[3, 40]);
        assert!(!t.order_is_valid(), "destination before source");
        t.order[..2].copy_from_slice(&[40, 40]);
        assert!(!t.order_is_valid(), "duplicate");
        t.order[..2].copy_from_slice(&[40, 64]);
        assert!(!t.order_is_valid(), "slot out of range");
    }

    #[test]
    fn self_key_rejected() {
        let p = project_with(&[0], &[(0, 0)]);
        assert_eq!(
            build_routing(&p).unwrap_err(),
            RoutingError::SelfKey { track: TrackId(0) }
        );
    }

    #[test]
    fn two_track_cycle_rejected() {
        let p = project_with(&[0, 1], &[(0, 1), (1, 0)]);
        let err = build_routing(&p).unwrap_err();
        assert_eq!(
            err,
            RoutingError::Cycle {
                tracks: vec![TrackId(0), TrackId(1)]
            }
        );
        assert!(err.to_string().starts_with("sidechain cycle"));
    }

    #[test]
    fn three_track_cycle_rejected() {
        let p = project_with(&[0, 1, 2, 3], &[(0, 1), (1, 2), (2, 0), (3, 0)]);
        let err = build_routing(&p).unwrap_err();
        let RoutingError::Cycle { tracks } = err else {
            panic!("{err:?}")
        };
        assert_eq!(tracks, [TrackId(0), TrackId(1), TrackId(2), TrackId(3)]);
    }

    #[test]
    fn returns_and_master_never_create_cycles() {
        let mut p = project_with(&[0, 1], &[]);
        p.mixer.returns.push(ReturnModel {
            id: ReturnId(10),
            strip: crate::model::StripModel {
                inserts: vec![keyed(0, Tap::PostFader)],
                ..Default::default()
            },
            ..ReturnModel::default()
        });
        p.mixer.master.inserts.push(keyed(1, Tap::PreFader));
        p.tracks[0].strip.inserts.push(keyed(1, Tap::PostFader));
        let t = build_routing(&p).unwrap();
        assert_eq!(t.order(), [1, 0]);
        assert_eq!(
            t.key(RETURN_BASE, 0),
            Some(KeyRoute {
                src: 0,
                tap: Tap::PostFader
            })
        );
        assert_eq!(
            t.key(MASTER_INDEX, 0),
            Some(KeyRoute {
                src: 1,
                tap: Tap::PreFader
            })
        );
    }

    #[test]
    fn missing_source_reported() {
        let mut p = project_with(&[0], &[]);
        p.tracks[0].strip.inserts.push(keyed(99, Tap::PostFader));
        assert_eq!(
            build_routing(&p).unwrap_err(),
            RoutingError::MissingSource {
                owner: "track \"t0\"".into(),
                track: TrackId(99)
            }
        );
    }

    #[test]
    fn non_accepting_kind_rejected() {
        let mut p = project_with(&[0, 1], &[]);
        let mut ins = keyed(1, Tap::PostFader);
        ins.kind = EffectKind::Eq;
        p.tracks[0].strip.inserts.push(ins);
        assert_eq!(
            build_routing(&p).unwrap_err(),
            RoutingError::NotAccepted {
                owner: "track \"t0\"".into(),
                kind: EffectKind::Eq
            }
        );
    }

    #[test]
    fn key_map_follows_insert_position() {
        let mut p = project_with(&[0, 1, 2], &[]);
        p.tracks[0].strip.inserts = vec![
            InsertModel::default(),
            keyed(2, Tap::PostFader),
            InsertModel::default(),
            keyed(1, Tap::PreFader),
        ];
        let t = build_routing(&p).unwrap();
        let found: Vec<Option<KeyRoute>> = (0..4).map(|i| t.key(0, i)).collect();
        assert_eq!(
            found,
            [
                None,
                Some(KeyRoute {
                    src: 2,
                    tap: Tap::PostFader
                }),
                None,
                Some(KeyRoute {
                    src: 1,
                    tap: Tap::PreFader
                }),
            ]
        );
        assert_eq!(t.key(0, MAX_INSERTS), None);
        assert_eq!(t.key(STRIP_COUNT, 0), None);
    }

    #[test]
    fn tapped_masks_follow_taps() {
        let mut p = project_with(&[0, 1, 2], &[]);
        p.tracks[0].strip.inserts.push(keyed(1, Tap::PreFader));
        p.tracks[0].strip.inserts.push(keyed(2, Tap::PostFader));
        p.tracks[2].strip.inserts.push(keyed(1, Tap::PostFader));
        let t = build_routing(&p).unwrap();
        assert_eq!((t.tapped_pre, t.tapped_post), (0b010, 0b110));
    }

    #[test]
    fn outputs_copied() {
        let mut p = project_with(&[0, 3], &[]);
        p.tracks[1].strip.output = Output::None;
        let t = build_routing(&p).unwrap();
        assert_eq!(
            (t.outputs[0], t.outputs[3], t.outputs[4]),
            (Output::Master, Output::None, Output::Master)
        );
    }

    #[test]
    fn key_only_track_in_order() {
        let mut p = project_with(&[0, 1], &[(0, 1)]);
        p.tracks[1].strip.output = Output::None;
        let t = build_routing(&p).unwrap();
        assert_eq!(t.order(), [1, 0]);
    }

    #[test]
    fn empty_project_has_an_empty_order() {
        let t = build_routing(&Project::default()).unwrap();
        assert_eq!((t.order(), t.order_is_valid()), (&[][..], true));
    }
}
