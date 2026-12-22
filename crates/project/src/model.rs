//! The project model (PLAN.md 4.1, 5.7, 7.2): what a `*.song.ron` file holds.
//!
//! Every struct is `#[serde(default)]` and none rejects unknown fields, so a
//! hand-written file may omit fields and an older app opens a newer file.
//! Fields are declared in the order the saved file writes them.
//!
//! # Equality
//! Session ids (`NoteId`, `ClipId`), a track's `Slot` and the id counters are
//! not saved, so `==` ignores them: it means "same content". That is what
//! `load(save(p)) == p` and undo round trips need. Slots are real state in
//! memory (the engine addresses strips by them); tests check them separately.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ids::{ClipId, MAX_RETURNS, NoteId, PatchId, PatternId, ReturnId, Slot, TrackId};
use crate::patch::PatchSpec;
use crate::timing::{PPQ, Tick};

/// Title, author and free notes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Meta {
    pub title: String,
    pub author: String,
    pub notes: String,
}

/// One tempo change: from `tick` on, the song runs at `bpm`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TempoPoint {
    pub tick: Tick,
    pub bpm: f32,
}

impl Default for TempoPoint {
    fn default() -> Self {
        Self {
            tick: 0,
            bpm: 120.0,
        }
    }
}

/// The tempo map and the (single) time signature.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Timing {
    /// Always [`PPQ`]. Written so a reader sees the resolution; a file with
    /// another value is rejected on load as invalid.
    pub ppq: i64,
    /// Strictly increasing in `tick`, starting at tick 0.
    pub tempo: Vec<TempoPoint>,
    /// `(numerator, denominator)`: numerator 1..=32, denominator a power of two 1..=32.
    pub time_signature: (u8, u8),
}

impl Default for Timing {
    fn default() -> Self {
        Self {
            ppq: PPQ,
            tempo: vec![TempoPoint::default()],
            time_signature: (4, 4),
        }
    }
}

/// The looped part of the song, `start < end`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct LoopRegion {
    pub start: Tick,
    pub end: Tick,
}

/// One note in a pattern. `id` is session-only; equality ignores it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Note {
    #[serde(skip)]
    pub id: NoteId,
    /// Position inside the pattern.
    pub start: Tick,
    pub length: Tick,
    /// MIDI note number, 0..=127 (60 = C4).
    pub pitch: u8,
    /// 1..=127.
    pub velocity: u8,
}

impl PartialEq for Note {
    /// Content equality: ignores [`Note::id`].
    fn eq(&self, other: &Self) -> bool {
        (self.start, self.length, self.pitch, self.velocity)
            == (other.start, other.length, other.pitch, other.velocity)
    }
}

impl Note {
    /// The total order notes are kept in: `(start, pitch, length, velocity)`.
    #[must_use]
    pub fn sort_key(&self) -> (Tick, u8, Tick, u8) {
        (self.start, self.pitch, self.length, self.velocity)
    }
}

/// A reusable bar (or more) of notes. Edits show in every clip using it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pattern {
    pub id: PatternId,
    pub name: String,
    pub length: Tick,
    /// 0..=1, applied at compile time to odd 1/16 positions.
    pub swing: f32,
    /// Sorted by [`Note::sort_key`] (see [`Pattern::sort_notes`]).
    pub notes: Vec<Note>,
}

impl Default for Pattern {
    fn default() -> Self {
        Self {
            id: PatternId(0),
            name: String::new(),
            length: crate::timing::bar_ticks(4, 4),
            swing: 0.0,
            notes: Vec::new(),
        }
    }
}

impl Pattern {
    /// Restores the sorted-notes invariant.
    pub fn sort_notes(&mut self) {
        self.notes.sort_by_key(Note::sort_key);
    }
}

/// A placement of a pattern on a track. `id` is session-only; equality ignores it.
///
/// The clip plays the pattern from `offset` (taken modulo the pattern
/// length), looping, for `length` ticks.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Clip {
    #[serde(skip)]
    pub id: ClipId,
    pub pattern: PatternId,
    pub start: Tick,
    pub length: Tick,
    pub offset: Tick,
    pub muted: bool,
}

impl PartialEq for Clip {
    /// Content equality: ignores [`Clip::id`].
    fn eq(&self, other: &Self) -> bool {
        (
            self.pattern,
            self.start,
            self.length,
            self.offset,
            self.muted,
        ) == (
            other.pattern,
            other.start,
            other.length,
            other.offset,
            other.muted,
        )
    }
}

/// What makes the sound on a track. DrumKit (M13) and Sampler (M19) variants
/// are added with those milestones; adding variants keeps old files readable.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum InstrumentRef {
    Synth(PatchId),
}

impl Default for InstrumentRef {
    fn default() -> Self {
        Self::Synth(PatchId(0))
    }
}

/// Where a strip's signal goes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Output {
    #[default]
    Master,
    /// Key-only: the strip feeds nothing but sidechains.
    None,
}

/// Where a sidechain listens on its source strip.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tap {
    PreFader,
    #[default]
    PostFader,
}

/// How pan trades level between channels.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PanLaw {
    Zero,
    #[default]
    Minus3dB,
    Minus4_5dB,
    Minus6dB,
}

/// The insert effects (PLAN.md 5.3).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum EffectKind {
    #[default]
    Eq,
    Filter,
    Compressor,
    Delay,
    Reverb,
    Drive,
}

impl EffectKind {
    /// Whether an insert of this kind can take a sidechain key.
    #[must_use]
    pub fn accepts_sidechain(self) -> bool {
        matches!(self, Self::Compressor)
    }
}

/// A sidechain source: another track's signal at `tap`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SidechainModel {
    pub track: TrackId,
    pub tap: Tap,
}

/// An insert effect. Parameters are saved by stable name; a `BTreeMap` keeps
/// the saved order deterministic.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct InsertModel {
    pub kind: EffectKind,
    pub bypass: bool,
    pub params: BTreeMap<String, f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sidechain: Option<SidechainModel>,
}

/// A send from a strip to a return.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SendModel {
    pub to: ReturnId,
    pub level_db: f32,
    pub pre_fader: bool,
}

/// A mixer channel strip (the data of one track; the engine plays it as a mixer strip).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct StripModel {
    pub trim_db: f32,
    pub fader_db: f32,
    /// -1 (left) to 1 (right).
    pub pan: f32,
    pub mute: bool,
    pub solo: bool,
    pub output: Output,
    pub inserts: Vec<InsertModel>,
    pub sends: Vec<SendModel>,
    /// `None` = the default for the strip's kind: false for tracks, true for
    /// returns (PLAN.md 5.2). Not written when unset, so older files and the
    /// golden file are unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub solo_safe: Option<bool>,
}

impl StripModel {
    /// Whether a solo elsewhere leaves this strip audible.
    #[must_use]
    pub fn effective_solo_safe(&self, is_return: bool) -> bool {
        self.solo_safe.unwrap_or(is_return)
    }
}

impl Default for StripModel {
    fn default() -> Self {
        Self {
            trim_db: 0.0,
            fader_db: 0.0,
            pan: 0.0,
            mute: false,
            solo: false,
            output: Output::Master,
            inserts: Vec::new(),
            sends: Vec::new(),
            solo_safe: None,
        }
    }
}

/// A send bus with its own strip.
///
/// `slot` is session-only (assigned on load in file order); equality ignores it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReturnModel {
    pub id: ReturnId,
    pub name: String,
    pub strip: StripModel,
    #[serde(skip)]
    pub slot: Slot,
}

impl PartialEq for ReturnModel {
    /// Content equality: ignores [`ReturnModel::slot`].
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id && self.name == other.name && self.strip == other.strip
    }
}

/// The master limiter.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LimiterModel {
    pub ceiling_db: f32,
    pub release_ms: f32,
}

impl Default for LimiterModel {
    fn default() -> Self {
        Self {
            ceiling_db: -1.0,
            release_ms: 80.0,
        }
    }
}

/// The master bus.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MasterModel {
    pub fader_db: f32,
    pub inserts: Vec<InsertModel>,
    pub limiter: LimiterModel,
}

/// Everything in the mixer except the per-track strips.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct MixerModel {
    pub pan_law: PanLaw,
    pub returns: Vec<ReturnModel>,
    pub master: MasterModel,
}

/// A track: an instrument, its clips and its mixer strip.
///
/// `slot` is session-only (assigned on load in track order); equality ignores it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Track {
    pub id: TrackId,
    pub name: String,
    /// Palette index.
    pub color: u8,
    pub instrument: InstrumentRef,
    pub clips: Vec<Clip>,
    pub strip: StripModel,
    pub armed: bool,
    #[serde(skip)]
    pub slot: Slot,
}

impl PartialEq for Track {
    /// Content equality: ignores [`Track::slot`].
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
            && self.name == other.name
            && self.color == other.color
            && self.instrument == other.instrument
            && self.clips == other.clips
            && self.strip == other.strip
            && self.armed == other.armed
    }
}

/// A whole song.
///
/// `next_id` (the next free saved id for tracks, patterns, patches and
/// returns) and `next_session_id` (notes and clips) are never saved and never
/// trusted from a file; loading recomputes them. Equality ignores both.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub meta: Meta,
    pub timing: Timing,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loop_region: Option<LoopRegion>,
    pub patches: Vec<PatchSpec>,
    pub patterns: Vec<Pattern>,
    pub tracks: Vec<Track>,
    pub mixer: MixerModel,
    #[serde(skip)]
    pub next_id: u32,
    #[serde(skip)]
    pub next_session_id: u64,
}

impl Default for Project {
    fn default() -> Self {
        Self {
            meta: Meta::default(),
            timing: Timing::default(),
            loop_region: None,
            patches: Vec::new(),
            patterns: Vec::new(),
            tracks: Vec::new(),
            mixer: MixerModel::default(),
            next_id: 1,
            next_session_id: 1,
        }
    }
}

impl PartialEq for Project {
    /// Content equality: ignores the id counters (and, through [`Track`],
    /// slots and session ids).
    fn eq(&self, other: &Self) -> bool {
        self.meta == other.meta
            && self.timing == other.timing
            && self.loop_region == other.loop_region
            && self.patches == other.patches
            && self.patterns == other.patterns
            && self.tracks == other.tracks
            && self.mixer == other.mixer
    }
}

impl Project {
    /// Takes the next free saved id (tracks, patterns, patches and returns
    /// share one counter, so ids never collide across kinds either).
    pub fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id = id.saturating_add(1);
        id
    }

    /// Takes the next free session id (for notes and clips).
    pub fn alloc_session_id(&mut self) -> u64 {
        let id = self.next_session_id;
        self.next_session_id = id.saturating_add(1);
        id
    }

    /// The lowest return slot (`0..MAX_RETURNS`) no return uses, or `None` when all are taken.
    #[must_use]
    pub fn free_return_slot(&self) -> Option<Slot> {
        (0..MAX_RETURNS)
            .filter_map(|i| u8::try_from(i).ok())
            .find(|i| self.mixer.returns.iter().all(|r| r.slot.0 != *i))
            .map(Slot)
    }

    /// Recomputes `next_id` as one past the largest saved id in use.
    pub fn recompute_next_id(&mut self) {
        let ids = self
            .tracks
            .iter()
            .map(|t| t.id.0)
            .chain(self.patterns.iter().map(|p| p.id.0))
            .chain(self.patches.iter().map(|p| p.id.0))
            .chain(self.mixer.returns.iter().map(|r| r.id.0));
        self.next_id = ids.max().map_or(1, |m| m.saturating_add(1)).max(1);
    }
}
