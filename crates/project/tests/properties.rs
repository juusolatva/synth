//! Property tests: edits and their inverses, failed edits, file round trips,
//! incremental compilation and undo history (PLAN.md section 10).
//!
//! Random edit sequences are built from `Op` seeds: each seed picks its
//! targets from the *current* project, so most edits are valid, and some are
//! deliberately not (missing ids, overlaps, ids in use, out-of-range numbers).

use std::collections::BTreeMap;

use proptest::prelude::*;

use project::compile::{Compiler, compile_all};
use project::dirty::{
    InstrumentSnapshot, MixerOp, MixerSnapshot, StripFlag, StripParam, StripSnapshot,
};
use project::ids::{
    ClipId, KitId, MAX_TRACKS, NoteId, PatchId, PatternId, ReturnId, Slot, StripId, TrackId,
};
use project::model::{
    Clip, EffectKind, InsertModel, InstrumentRef, KitSpec, LimiterModel, LoopRegion, MasterModel,
    Meta, MixerModel, Note, Output, PadSource, PadSpec, PanLaw, Pattern, Project, ReturnModel,
    SendModel, SidechainModel, StripModel, Tap, TempoPoint, Track,
};
use project::patch::PatchSpec;
use project::routing::build_routing;
use project::{Dirty, Edit, History, project_from_ron, project_to_ron};

mod common;

use common::{same_score, scaffold, slots};

const SR: u32 = 48_000;

#[derive(Debug, Clone)]
struct Op {
    kind: u8,
    a: u32,
    b: u32,
    c: u32,
    d: u32,
    e: u32,
    fsel: u8,
    fv: f32,
}

/// 22 older kinds, 18 mixer kinds, 2 drum kit kinds, then `Group`.
const KINDS: u8 = 43;
const FIRST_MIXER_KIND: u8 = 22;
const FIRST_KIT_KIND: u8 = 40;
const GROUP_KIND: u8 = KINDS - 1;

fn op_strategy() -> impl Strategy<Value = Op> {
    (
        0..KINDS,
        any::<u32>(),
        any::<u32>(),
        any::<u32>(),
        any::<u32>(),
        any::<u32>(),
        any::<u8>(),
        -150.0f32..150.0,
    )
        .prop_map(|(kind, a, b, c, d, e, fsel, fv)| Op {
            kind,
            a,
            b,
            c,
            d,
            e,
            fsel,
            fv,
        })
}

fn ops(max: usize) -> impl Strategy<Value = Vec<Op>> {
    prop::collection::vec(op_strategy(), 0..max)
}

/// A float that is sometimes NaN or infinite, to exercise clamping.
fn fval(op: &Op) -> f32 {
    match op.fsel % 8 {
        0 => f32::NAN,
        1 => f32::INFINITY,
        2 => f32::NEG_INFINITY,
        _ => op.fv,
    }
}

fn pick<T>(v: &[T], x: u32) -> Option<&T> {
    if v.is_empty() {
        None
    } else {
        v.get(x as usize % v.len())
    }
}

fn tick(x: u32, span: i64) -> i64 {
    i64::from(x) % span - span / 16
}

fn strip_from(p: &Project, op: &Op) -> StripModel {
    let mut s = StripModel {
        trim_db: fval(op),
        fader_db: op.fv * 0.5,
        pan: (op.b % 300) as f32 / 100.0 - 1.5,
        mute: op.c & 1 == 1,
        solo: op.c & 2 == 2,
        output: if op.c & 4 == 4 {
            Output::None
        } else {
            Output::Master
        },
        ..StripModel::default()
    };
    if op.d.is_multiple_of(3) {
        let to = pick(&p.mixer.returns, op.e).map_or(ReturnId(777), |r| r.id);
        s.sends.push(SendModel {
            to,
            level_db: fval(op),
            pre_fader: op.a & 1 == 1,
        });
    }
    if op.e.is_multiple_of(3) {
        let mut params = BTreeMap::new();
        params.insert("gain_db".to_string(), op.fv);
        params.insert("odd".to_string(), fval(op));
        let sidechain = pick(&p.tracks, op.a).map(|t| SidechainModel {
            track: t.id,
            tap: if op.b & 1 == 1 {
                Tap::PreFader
            } else {
                Tap::PostFader
            },
        });
        s.inserts.push(InsertModel {
            kind: EffectKind::Compressor,
            bypass: op.c & 8 == 8,
            params,
            sidechain,
            ..InsertModel::default()
        });
    }
    s
}

fn mixer_from(p: &Project, op: &Op) -> MixerModel {
    let mut m = MixerModel {
        pan_law: [
            PanLaw::Zero,
            PanLaw::Minus3dB,
            PanLaw::Minus4_5dB,
            PanLaw::Minus6dB,
        ][op.a as usize % 4],
        ..MixerModel::default()
    };
    // Keep the returns that exist (so tracks keep valid sends) most of the time.
    if !op.b.is_multiple_of(4) {
        m.returns.clone_from(&p.mixer.returns);
    }
    if op.c.is_multiple_of(3) {
        m.returns.push(ReturnModel {
            id: ReturnId(100 + op.d % 3),
            name: "Fx".into(),
            strip: strip_from(p, op),
            ..ReturnModel::default()
        });
    }
    m.master.fader_db = fval(op);
    m.master.limiter.ceiling_db = op.fv / 10.0;
    m
}

fn tempo_from(op: &Op) -> Vec<TempoPoint> {
    let bpm = |x: f32| TempoPoint {
        tick: 0,
        bpm: x.abs() * 5.0 + 1.0,
    };
    let mut v = vec![bpm(op.fv)];
    if op.a.is_multiple_of(3) {
        v.push(TempoPoint {
            tick: i64::from(op.b % 20_000) + 1,
            bpm: fval(op),
        });
    }
    if op.a.is_multiple_of(7) {
        v[0].tick = 5; // invalid: must start at 0
    }
    if op.a.is_multiple_of(11) {
        v.clear();
    }
    v
}

/// Builds the note edits (kinds 0..3).
fn make_note_edit(p: &mut Project, kind: u8, op: &Op) -> Edit {
    let pat_id = pick(&p.patterns, op.a).map_or(PatternId(9999), |x| x.id);
    match kind {
        0 => Edit::AddNote {
            pattern: pat_id,
            note: Note {
                id: NoteId(p.alloc_session_id()),
                start: tick(op.c, 8000),
                length: tick(op.d, 2000),
                pitch: (op.e % 140) as u8,
                velocity: (op.a >> 8) as u8,
            },
        },
        1 => {
            let id = p
                .patterns
                .iter()
                .find(|x| x.id == pat_id)
                .and_then(|x| pick(&x.notes, op.c))
                .map_or(NoteId(9999), |n| n.id);
            Edit::RemoveNote {
                pattern: pat_id,
                id,
            }
        }
        2 => {
            let mut note = p
                .patterns
                .iter()
                .find(|x| x.id == pat_id)
                .and_then(|x| pick(&x.notes, op.c))
                .cloned()
                .unwrap_or_default();
            note.start = tick(op.d, 8000);
            note.pitch = (op.e % 130) as u8;
            note.velocity = (op.a >> 4) as u8;
            Edit::SetNote {
                pattern: pat_id,
                note,
            }
        }
        _ => unreachable!("not a note edit: {kind}"),
    }
}

/// Builds the clip edits (kinds 3..6).
fn make_clip_edit(p: &mut Project, kind: u8, op: &Op) -> Edit {
    let trk_id = pick(&p.tracks, op.b).map_or(TrackId(9999), |x| x.id);
    match kind {
        3 => Edit::AddClip {
            track: trk_id,
            clip: Clip {
                id: ClipId(p.alloc_session_id()),
                pattern: if op.e.is_multiple_of(9) {
                    PatternId(9999)
                } else {
                    pick(&p.patterns, op.c).map_or(PatternId(9999), |x| x.id)
                },
                start: i64::from(op.d % 16) * 960,
                length: i64::from(op.e % 9) * 480,
                offset: i64::from(op.a % 5000),
                muted: op.b & 1 == 1,
            },
        },
        4 => {
            let id = p
                .tracks
                .iter()
                .find(|x| x.id == trk_id)
                .and_then(|x| pick(&x.clips, op.c))
                .map_or(ClipId(9999), |c| c.id);
            Edit::RemoveClip { track: trk_id, id }
        }
        5 => {
            let mut clip = p
                .tracks
                .iter()
                .find(|x| x.id == trk_id)
                .and_then(|x| pick(&x.clips, op.c))
                .cloned()
                .unwrap_or_default();
            clip.start = i64::from(op.d % 16) * 960;
            clip.length = i64::from(op.e % 9) * 480;
            clip.pattern = pick(&p.patterns, op.a >> 3).map_or(clip.pattern, |x| x.id);
            clip.muted = op.a & 1 == 1;
            Edit::SetClip {
                track: trk_id,
                clip,
            }
        }
        _ => unreachable!("not a clip edit: {kind}"),
    }
}

/// Builds the pattern edits (kinds 6..9).
fn make_pattern_edit(p: &mut Project, kind: u8, op: &Op) -> Edit {
    let pat_id = pick(&p.patterns, op.a).map_or(PatternId(9999), |x| x.id);
    match kind {
        6 => {
            let mut pattern = Pattern {
                id: PatternId(if op.c.is_multiple_of(6) {
                    pat_id.0
                } else {
                    p.alloc_id()
                }),
                name: format!("P{}", op.d % 100),
                length: tick(op.e, 8000) + 960,
                swing: fval(op),
                notes: Vec::new(),
            };
            for i in 0..op.a % 4 {
                pattern.notes.push(Note {
                    id: NoteId(p.alloc_session_id()),
                    start: i64::from(i) * 240,
                    length: 120,
                    pitch: 40 + (op.b % 40) as u8 + i as u8,
                    velocity: 100,
                });
            }
            Edit::AddPattern { pattern }
        }
        7 => Edit::RemovePattern { id: pat_id },
        8 => Edit::SetPatternProps {
            id: pat_id,
            name: "Renamed \"x\"".into(),
            length: tick(op.c, 8000) + 960,
            swing: fval(op),
        },
        _ => unreachable!("not a pattern edit: {kind}"),
    }
}

/// Builds the track edits (kinds 9..14).
fn make_track_edit(p: &mut Project, kind: u8, op: &Op) -> Edit {
    let trk_id = pick(&p.tracks, op.b).map_or(TrackId(9999), |x| x.id);
    match kind {
        9 => {
            let id = TrackId(if op.c.is_multiple_of(8) {
                trk_id.0
            } else {
                p.alloc_id()
            });
            let slot = if op.d.is_multiple_of(5) {
                Slot((op.e % 70) as u8)
            } else {
                p.free_slot().unwrap_or(Slot(0))
            };
            let mut track = Track {
                id,
                name: format!("T{}", op.e % 100),
                color: (op.a % 12) as u8,
                instrument: instrument_from(p, op.b),
                strip: strip_from(p, op),
                armed: op.a & 1 == 1,
                slot,
                ..Track::default()
            };
            if let Some(pat) = pick(&p.patterns, op.c).map(|x| x.id) {
                track.clips.push(Clip {
                    id: ClipId(p.alloc_session_id()),
                    pattern: pat,
                    start: 0,
                    length: 1920,
                    ..Clip::default()
                });
            }
            Edit::AddTrack {
                index: op.d as usize % (p.tracks.len() + 2),
                track,
            }
        }
        10 => Edit::RemoveTrack { id: trk_id },
        11 => Edit::MoveTrack {
            from: op.c as usize % (p.tracks.len() + 1),
            to: op.d as usize % (p.tracks.len() + 1),
        },
        12 => Edit::SetTrackProps {
            id: trk_id,
            name: format!("Renamed {}", op.c % 10),
            color: (op.d % 12) as u8,
            instrument: instrument_from(p, op.e),
            armed: op.a & 1 == 1,
        },
        13 => Edit::SetStrip {
            track: trk_id,
            strip: strip_from(p, op),
        },
        _ => unreachable!("not a track edit: {kind}"),
    }
}

/// An instrument for a track: mostly the synth of a random patch, sometimes a
/// random kit, and rarely a missing one.
fn instrument_from(p: &Project, x: u32) -> InstrumentRef {
    if x.is_multiple_of(3) {
        InstrumentRef::DrumKit(pick(&p.drum_kits, x / 3).map_or(KitId(9999), |k| k.id))
    } else if x.is_multiple_of(7) {
        InstrumentRef::Synth(PatchId(9999))
    } else {
        InstrumentRef::Synth(pick(&p.patches, x).map_or(PatchId(9999), |x| x.id))
    }
}

/// Builds the drum kit edits: `AddKit` and `RemoveKit`. Some have no pads, two
/// pads on a note, a missing patch or a used id.
fn make_kit_edit(p: &mut Project, kind: u8, op: &Op) -> Edit {
    if kind != FIRST_KIT_KIND {
        return Edit::RemoveKit {
            id: pick(&p.drum_kits, op.b).map_or(KitId(9999), |k| k.id),
        };
    }
    let id = match pick(&p.drum_kits, op.d) {
        Some(kit) if op.c.is_multiple_of(6) => kit.id,
        _ => KitId(p.alloc_id()),
    };
    let patch = |i: u32| match pick(&p.patches, op.a.wrapping_add(i)) {
        Some(x) if !op.e.is_multiple_of(11) => x.id,
        _ => PatchId(9999),
    };
    let pads = (0..op.e % 5)
        .map(|i| PadSpec {
            note: (30 + (op.a >> (3 * i)) % 140) as u8,
            source: PadSource::Patch(patch(i)),
            tune: (op.b % 200) as u8,
            choke: (op.d % 12) as u8,
        })
        .collect();
    Edit::AddKit {
        kit: KitSpec {
            id,
            name: format!("Kit {}", op.d % 10),
            pads,
        },
    }
}

/// Builds the patch, tempo, loop, meta and mixer edits (kinds 14..22).
fn make_patch_edit(p: &mut Project, kind: u8, op: &Op) -> Edit {
    match kind {
        14 => Edit::AddPatch {
            patch: PatchSpec {
                id: PatchId(if op.c.is_multiple_of(6) {
                    pick(&p.patches, op.d).map_or(1, |x| x.id.0)
                } else {
                    p.alloc_id()
                }),
                name: format!("Patch {}", op.d % 10),
                voices: (op.e % 16) as u8 + 1,
                ..PatchSpec::default()
            },
        },
        15 => Edit::RemovePatch {
            id: pick(&p.patches, op.a).map_or(PatchId(9999), |x| x.id),
        },
        16 => {
            let mut patch = pick(&p.patches, op.a).cloned().unwrap_or_default();
            patch.name = format!("Tweaked {}", op.c % 10);
            patch.glide_ms = op.fv.abs();
            Edit::SetPatch { patch }
        }
        17 => Edit::SetTempo {
            tempo: tempo_from(op),
        },
        18 => Edit::SetTimeSignature {
            sig: ((op.a % 40) as u8, 1u8 << (op.b % 7)),
        },
        19 => Edit::SetLoop {
            region: (!op.a.is_multiple_of(4)).then(|| LoopRegion {
                start: tick(op.b, 8000),
                end: tick(op.c, 16000),
            }),
        },
        20 => Edit::SetMeta {
            meta: Meta {
                title: format!("Song {}", op.a % 10),
                author: "a \"b\" \\ é".into(),
                notes: "line\nbreak".into(),
            },
        },
        21 => Edit::SetMixer {
            mixer: mixer_from(p, op),
        },
        _ => unreachable!("not a patch, tempo, loop, meta and mixer edit: {kind}"),
    }
}

/// Builds one edit from a seed. `kind` is separate so groups can mix kinds.
fn make_edit(p: &mut Project, kind: u8, op: &Op) -> Edit {
    let kind = kind % KINDS;
    match kind {
        0..=2 => make_note_edit(p, kind, op),
        3..=5 => make_clip_edit(p, kind, op),
        6..=8 => make_pattern_edit(p, kind, op),
        9..=13 => make_track_edit(p, kind, op),
        14..=21 => make_patch_edit(p, kind, op),
        k if k == GROUP_KIND => {
            let n = 2 + op.e % 2;
            let kinds = [op.c, op.d, op.a >> 5];
            Edit::Group(
                (0..n as usize)
                    .map(|i| make_edit(p, (kinds[i] % u32::from(KINDS - 1)) as u8, op))
                    .collect(),
            )
        }
        k if k >= FIRST_KIT_KIND => make_kit_edit(p, k, op),
        k => make_mixer_edit(p, k - FIRST_MIXER_KIND, op),
    }
}

fn strip_target(p: &Project, op: &Op) -> StripId {
    match op.a % 5 {
        0 | 1 => StripId::Track(pick(&p.tracks, op.b).map_or(TrackId(9999), |t| t.id)),
        2 | 3 => StripId::Return(pick(&p.mixer.returns, op.b).map_or(ReturnId(9999), |r| r.id)),
        _ => StripId::Master,
    }
}

fn insert_count(p: &Project, target: StripId) -> usize {
    match target {
        StripId::Track(t) => p
            .tracks
            .iter()
            .find(|x| x.id == t)
            .map(|x| x.strip.inserts.len()),
        StripId::Return(r) => p
            .mixer
            .returns
            .iter()
            .find(|x| x.id == r)
            .map(|x| x.strip.inserts.len()),
        StripId::Master => Some(p.mixer.master.inserts.len()),
        StripId::Channel(c) => p.channels.get(&c).map(|x| x.inserts.len()),
    }
    .unwrap_or(0)
}

fn sidechain_from(p: &Project, op: &Op) -> Option<SidechainModel> {
    if op.e.is_multiple_of(3) {
        return None;
    }
    pick(&p.tracks, op.d).map(|t| SidechainModel {
        track: t.id,
        tap: if op.c & 1 == 1 {
            Tap::PreFader
        } else {
            Tap::PostFader
        },
    })
}

fn insert_from(p: &Project, op: &Op) -> InsertModel {
    let kinds = [
        EffectKind::Eq,
        EffectKind::Filter,
        EffectKind::Compressor,
        EffectKind::Compressor,
        EffectKind::Delay,
        EffectKind::Cabinet,
        EffectKind::Chorus,
        EffectKind::Phaser,
    ];
    let mut params = BTreeMap::new();
    params.insert("k".to_string(), op.fv);
    InsertModel {
        kind: kinds[op.c as usize % kinds.len()],
        bypass: op.d & 1 == 1,
        params,
        sidechain: sidechain_from(p, op),
        ..InsertModel::default()
    }
}

fn param_key(op: &Op) -> String {
    ["a", "b", "k"][op.d as usize % 3].to_string()
}

fn send_edit(p: &Project, kind: u8, op: &Op) -> Edit {
    let track = pick(&p.tracks, op.b).map_or(TrackId(9999), |t| t.id);
    let existing = p
        .tracks
        .iter()
        .find(|t| t.id == track)
        .map(|t| &t.strip.sends);
    let index = existing.map_or(0, |s| op.c as usize % (s.len() + 1));
    let known = existing.and_then(|s| pick(s, op.e)).map(|s| s.to);
    let any_return = pick(&p.mixer.returns, op.a).map_or(ReturnId(777), |r| r.id);
    let to = if kind == 0 {
        any_return
    } else {
        known.unwrap_or(any_return)
    };
    let send = SendModel {
        to,
        level_db: fval(op),
        pre_fader: op.a & 1 == 1,
    };
    common::send_edit_on(kind, StripId::Track(track), index, send)
}

fn add_return_edit(p: &mut Project, op: &Op) -> Edit {
    let id = if op.c.is_multiple_of(8) {
        pick(&p.mixer.returns, op.d).map_or(ReturnId(9999), |r| r.id)
    } else {
        ReturnId(p.alloc_id())
    };
    let slot = if op.d.is_multiple_of(6) {
        Slot((op.e % 9) as u8)
    } else {
        p.free_return_slot().unwrap_or(Slot(0))
    };
    let mut strip = strip_from(p, op);
    if !op.e.is_multiple_of(7) {
        strip.sends.clear();
    }
    Edit::AddReturn {
        index: op.b as usize % (p.mixer.returns.len() + 2),
        ret: ReturnModel {
            id,
            name: format!("R{}", op.a % 10),
            strip,
            slot,
        },
    }
}

/// The insert edits among the mixer edits (mixer kinds 4..10).
fn make_insert_edit(p: &mut Project, kind: u8, op: &Op) -> Edit {
    let target = strip_target(p, op);
    let index = op.c as usize % (insert_count(p, target) + 1);
    match kind {
        4 => Edit::AddInsert {
            target,
            index,
            insert: insert_from(p, op),
        },
        5 => Edit::RemoveInsert { target, index },
        6 => Edit::MoveInsert {
            target,
            from: index,
            to: op.d as usize % 4,
        },
        7 => Edit::SetInsertParam {
            target,
            index,
            key: param_key(op),
            value: if op.e.is_multiple_of(4) {
                None
            } else {
                Some(fval(op))
            },
        },
        8 => Edit::SetInsertBypass {
            target,
            index,
            bypass: op.d & 1 == 1,
        },
        9 => Edit::SetInsertSidechain {
            target,
            index,
            sidechain: sidechain_from(p, op),
        },
        _ => unreachable!("not an insert edit: {kind}"),
    }
}

/// The 18 mixer edits; `kind` is 0-based among them.
fn make_mixer_edit(p: &mut Project, kind: u8, op: &Op) -> Edit {
    let target = strip_target(p, op);
    let params = [StripParam::TrimDb, StripParam::FaderDb, StripParam::Pan];
    match kind {
        0 => Edit::SetStripParam {
            target,
            param: params[op.e as usize % 3],
            value: fval(op),
        },
        1 => Edit::SetStripFlag {
            target,
            flag: if op.d & 1 == 1 {
                StripFlag::Mute
            } else {
                StripFlag::Solo
            },
            value: op.e & 1 == 1,
        },
        2 => Edit::SetSoloSafe {
            target,
            value: [None, Some(true), Some(false)][op.e as usize % 3],
        },
        3 => Edit::SetOutput {
            track: pick(&p.tracks, op.b).map_or(TrackId(9999), |t| t.id),
            output: if op.d & 1 == 1 {
                Output::None
            } else {
                Output::Master
            },
        },
        4..=9 => make_insert_edit(p, kind, op),
        10..=12 => send_edit(p, kind - 10, op),
        13 => add_return_edit(p, op),
        14 => Edit::RemoveReturn {
            id: pick(&p.mixer.returns, op.b).map_or(ReturnId(9999), |r| r.id),
        },
        15 => Edit::SetReturnName {
            id: pick(&p.mixer.returns, op.b).map_or(ReturnId(9999), |r| r.id),
            name: format!("Renamed {}", op.d % 10),
        },
        16 => Edit::SetPanLaw {
            law: PAN_LAWS[op.a as usize % 4],
        },
        _ => Edit::SetMasterLimiter {
            limiter: LimiterModel {
                ceiling_db: op.fv / 5.0,
                release_ms: fval(op),
            },
        },
    }
}

const PAN_LAWS: [PanLaw; 4] = [
    PanLaw::Zero,
    PanLaw::Minus3dB,
    PanLaw::Minus4_5dB,
    PanLaw::Minus6dB,
];

/// Structural invariants every reachable project must satisfy.
fn check_invariants(p: &Project) {
    assert!(p.tracks.len() <= MAX_TRACKS);
    let mut slots: Vec<u8> = p.tracks.iter().map(|t| t.slot.0).collect();
    slots.sort_unstable();
    slots.dedup();
    assert_eq!(slots.len(), p.tracks.len(), "slots must be unique");
    assert!(slots.iter().all(|s| usize::from(*s) < MAX_TRACKS));
    assert!(p.patterns.windows(2).all(|w| w[0].id < w[1].id));
    assert!(p.patches.windows(2).all(|w| w[0].id < w[1].id));
    for pat in &p.patterns {
        assert!(
            pat.notes
                .windows(2)
                .all(|w| w[0].sort_key() <= w[1].sort_key())
        );
    }
    for t in &p.tracks {
        assert!(
            t.clips
                .windows(2)
                .all(|w| w[0].start + w[0].length <= w[1].start)
        );
    }
    check_kit_invariants(p);
    // Everything the edits accept must also load.
    let loaded = project_from_ron(&project_to_ron(p));
    assert!(loaded.is_ok(), "saved project fails to load: {loaded:?}");
}

/// Kits sorted by id and pads by note (one per note), ids below `next_id`, and
/// every reference to a patch or kit resolves.
fn check_kit_invariants(p: &Project) {
    assert!(p.drum_kits.windows(2).all(|w| w[0].id < w[1].id));
    for kit in &p.drum_kits {
        assert!(kit.id.0 < p.next_id, "kit id {} not passed", kit.id.0);
        assert!((1..=16).contains(&kit.pads.len()));
        assert!(kit.pads.windows(2).all(|w| w[0].note < w[1].note));
        assert!(kit.pads.iter().all(|pad| p.patch(pad.patch()).is_some()));
    }
    for t in &p.tracks {
        match t.instrument {
            InstrumentRef::Synth(id) => assert!(p.patch(id).is_some()),
            InstrumentRef::DrumKit(id) => assert!(p.kit(id).is_some()),
        }
    }
}

/// The scaffold plus a one-pad kit and a track that plays it, so that random
/// edits reach kit tracks and instrument kind changes often.
fn kit_scaffold() -> Project {
    let mut p = scaffold();
    let id = KitId(p.alloc_id());
    let pad = PadSpec {
        source: PadSource::Patch(p.patches[0].id),
        ..PadSpec::default()
    };
    let kit = KitSpec {
        id,
        name: "Kit".into(),
        pads: vec![pad],
    };
    p.apply(Edit::AddKit { kit }).unwrap();
    let track = Track {
        id: TrackId(p.alloc_id()),
        name: "Drums".into(),
        instrument: InstrumentRef::DrumKit(id),
        slot: p.free_slot().unwrap(),
        ..Track::default()
    };
    p.apply(Edit::AddTrack { index: 1, track }).unwrap();
    p
}

/// Builds a random project by applying a random edit sequence to the scaffold.
fn build(seeds: &[Op]) -> Project {
    let mut p = kit_scaffold();
    for op in seeds {
        let e = make_edit(&mut p, op.kind, op);
        let _ = p.apply(e);
    }
    p
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 96,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// Property 1 and 2: apply then the inverse restores the project; a failed
    /// edit changes nothing; replaying the edit gives the same state again.
    #[test]
    fn apply_inverse_round_trip(seeds in ops(40)) {
        let mut p = kit_scaffold();
        for op in &seeds {
            let edit = make_edit(&mut p, op.kind, op);
            let before = p.clone();
            let before_slots = slots(&p);
            match p.apply(edit.clone()) {
                Ok((inverse, _dirty)) => {
                    let after = p.clone();
                    let after_slots = slots(&p);
                    p.apply(inverse).expect("an inverse always applies");
                    prop_assert_eq!(&p, &before);
                    prop_assert_eq!(slots(&p), before_slots);
                    p.apply(edit).expect("replaying an edit works");
                    prop_assert_eq!(&p, &after);
                    prop_assert_eq!(slots(&p), after_slots);
                }
                Err(_) => {
                    prop_assert_eq!(&p, &before);
                    prop_assert_eq!(slots(&p), before_slots);
                }
            }
            check_invariants(&p);
        }
    }

    /// Property 3: load(save(p)) == p, floats exactly.
    #[test]
    fn save_load_round_trip(seeds in ops(40)) {
        let p = build(&seeds);
        let text = project_to_ron(&p);
        let loaded = project_from_ron(&text).expect("a built project loads");
        prop_assert_eq!(&loaded, &p);
        // Saving the loaded copy gives the same bytes.
        prop_assert_eq!(project_to_ron(&loaded), text);
    }

    /// Property 4: feeding each edit's Dirty to the incremental compiler
    /// gives the same score as compiling from scratch.
    #[test]
    fn incremental_compile_matches_full(seeds in ops(40)) {
        let mut p = kit_scaffold();
        let mut compiler = Compiler::new();
        let _ = compiler.compile(&p, &Dirty::default(), SR);
        for op in &seeds {
            let edit = make_edit(&mut p, op.kind, op);
            let dirty = match p.apply(edit) {
                Ok((_, d)) => d,
                Err(_) => Dirty::default(),
            };
            let incremental = compiler.compile(&p, &dirty, SR);
            prop_assert!(same_score(&incremental, &compile_all(&p, SR)));
        }
    }

    /// Property 5a: random apply/undo/redo, checked against snapshots; undoing
    /// everything returns to the original and redoing everything to the end.
    #[test]
    fn history_matches_snapshots(seeds in ops(40), moves in prop::collection::vec(0u8..4, 40)) {
        let mut p = kit_scaffold();
        let mut h = History::new();
        // States to return to on undo (oldest first) and on redo (newest last).
        let mut undo_snaps: Vec<Project> = Vec::new();
        let mut redo_snaps: Vec<Project> = Vec::new();
        for (i, op) in seeds.iter().enumerate() {
            match moves[i % moves.len()] {
                0 => {
                    let current = p.clone();
                    match h.undo(&mut p) {
                        Some(r) => {
                            r.expect("undo works");
                            let snap = undo_snaps.pop().expect("snapshot");
                            prop_assert_eq!(&p, &snap);
                            redo_snaps.push(current);
                        }
                        None => prop_assert!(undo_snaps.is_empty()),
                    }
                }
                1 => {
                    let current = p.clone();
                    match h.redo(&mut p) {
                        Some(r) => {
                            r.expect("redo works");
                            let snap = redo_snaps.pop().expect("snapshot");
                            prop_assert_eq!(&p, &snap);
                            undo_snaps.push(current);
                        }
                        None => prop_assert!(redo_snaps.is_empty()),
                    }
                }
                _ => {
                    let edit = make_edit(&mut p, op.kind, op);
                    let before = p.clone();
                    if p.edit(&mut h, "op", edit, None, i as u64 * 1000).is_ok() {
                        undo_snaps.push(before);
                        redo_snaps.clear();
                    }
                }
            }
            prop_assert_eq!(h.can_undo(), !undo_snaps.is_empty());
            prop_assert_eq!(h.can_redo(), !redo_snaps.is_empty());
        }
        let final_state = p.clone();
        let mut steps = 0;
        while let Some(r) = h.undo(&mut p) {
            r.expect("undo works");
            steps += 1;
        }
        prop_assert_eq!(steps, undo_snaps.len());
        if let Some(first) = undo_snaps.first() {
            prop_assert_eq!(&p, first);
        }
        while let Some(r) = h.redo(&mut p) {
            r.expect("redo works");
        }
        // Redoing everything reaches the furthest state: the oldest redo snapshot
        // if some steps were already undone, else where we were.
        prop_assert_eq!(&p, redo_snaps.first().unwrap_or(&final_state));
    }

    /// Property 5b: pushes with one key inside the window are one undo step.
    #[test]
    fn coalesced_pushes_undo_as_one_step(seeds in ops(30)) {
        let mut p = kit_scaffold();
        let original = p.clone();
        let mut h = History::new();
        let mut applied = 0u64;
        for op in &seeds {
            let edit = make_edit(&mut p, op.kind, op);
            // Failed edits push nothing, so time advances only for applied ones.
            if p.edit(&mut h, "drag", edit, Some(7), applied * 400).is_ok() {
                applied += 1;
            }
        }
        let after = p.clone();
        prop_assert_eq!(h.undo_len(), usize::from(applied > 0));
        if applied > 0 {
            h.undo(&mut p).expect("a step").expect("undo works");
            prop_assert_eq!(&p, &original);
            prop_assert!(!h.can_undo());
            h.redo(&mut p).expect("a step").expect("redo works");
            prop_assert_eq!(&p, &after);
        }
    }
}

/// The generators are not vacuous: every edit kind succeeds sometimes, and
/// fails sometimes (so the error paths are exercised too).
#[test]
fn every_edit_kind_is_exercised_both_ways() {
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        (state >> 16) as u32
    };
    let mut ok = [0u32; KINDS as usize];
    let mut err = [0u32; KINDS as usize];
    let mut p = kit_scaffold();
    for i in 0..6000 {
        if i % 600 == 0 {
            p = kit_scaffold();
        }
        let op = Op {
            kind: (next() % u32::from(KINDS)) as u8,
            a: next(),
            b: next(),
            c: next(),
            d: next(),
            e: next(),
            fsel: next() as u8,
            fv: (next() % 3000) as f32 / 10.0 - 150.0,
        };
        let edit = make_edit(&mut p, op.kind, &op);
        match p.apply(edit) {
            Ok(_) => ok[op.kind as usize] += 1,
            Err(_) => err[op.kind as usize] += 1,
        }
    }
    for k in 0..KINDS as usize {
        assert!(ok[k] > 0, "kind {k} never succeeded");
        // Kinds that cannot fail are allowed to never fail: SetMeta, SetPanLaw,
        // SetMasterLimiter.
        if ![20, 22 + 16, 22 + 17].contains(&k) {
            assert!(err[k] > 0, "kind {k} never failed");
        }
    }
}

// ---- MixerShadow: the ops are complete ----

/// A track or return as the ops describe it: the strip plus the instrument
/// reference. Routing-only data (outputs, sidechains) is not in any op and is
/// normalised away; `routing_ops_cover_routing_changes` checks it instead.
#[derive(Debug, Clone, PartialEq)]
struct ShadowStrip {
    id: StripId,
    strip: StripModel,
    instrument: Option<InstrumentRef>,
}

/// A model-level interpreter of `MixerOp`s with the same field set as the
/// engine's mixer state, keyed by slot like the engine.
#[derive(Debug, Clone, PartialEq)]
struct MixerShadow {
    pan_law: PanLaw,
    master: MasterModel,
    returns: BTreeMap<u8, ShadowStrip>,
    tracks: BTreeMap<u8, ShadowStrip>,
}

impl ShadowStrip {
    fn from_snapshot(s: &StripSnapshot) -> Self {
        Self {
            id: s.id,
            strip: s.strip.clone(),
            instrument: s.instrument.as_ref().map(InstrumentSnapshot::instrument),
        }
    }

    fn normalized(&self) -> Self {
        let mut out = self.clone();
        let is_return = matches!(out.id, StripId::Return(_));
        out.strip.solo_safe = Some(out.strip.effective_solo_safe(is_return));
        out.strip.output = Output::Master;
        out.strip
            .inserts
            .iter_mut()
            .for_each(|i| i.sidechain = None);
        out.strip.sends.sort_by_key(|s| s.to);
        out
    }
}

impl MixerShadow {
    fn of(p: &Project) -> Self {
        Self {
            pan_law: p.mixer.pan_law,
            master: p.mixer.master.clone(),
            returns: p
                .mixer
                .returns
                .iter()
                .map(|r| {
                    let id = StripId::Return(r.id);
                    (
                        r.slot.0,
                        ShadowStrip {
                            id,
                            strip: r.strip.clone(),
                            instrument: None,
                        },
                    )
                })
                .collect(),
            tracks: p
                .tracks
                .iter()
                .map(|t| {
                    let id = StripId::Track(t.id);
                    let strip = ShadowStrip {
                        id,
                        strip: t.strip.clone(),
                        instrument: Some(t.instrument),
                    };
                    (t.slot.0, strip)
                })
                .collect(),
        }
    }

    fn normalized(&self) -> Self {
        let mut out = self.clone();
        out.master
            .inserts
            .iter_mut()
            .for_each(|i| i.sidechain = None);
        for s in out.returns.values_mut().chain(out.tracks.values_mut()) {
            *s = s.normalized();
        }
        out
    }

    fn strip_mut(&mut self, id: StripId) -> &mut ShadowStrip {
        self.returns
            .values_mut()
            .chain(self.tracks.values_mut())
            .find(|s| s.id == id)
            .unwrap_or_else(|| panic!("op names {id:?}, which the shadow does not have"))
    }

    fn inserts_mut(&mut self, id: StripId) -> &mut Vec<InsertModel> {
        if id == StripId::Master {
            return &mut self.master.inserts;
        }
        &mut self.strip_mut(id).strip.inserts
    }

    fn apply_param(&mut self, target: StripId, param: StripParam, value: f32) {
        if target == StripId::Master {
            assert_eq!(param, StripParam::FaderDb);
            self.master.fader_db = value;
            return;
        }
        let strip = &mut self.strip_mut(target).strip;
        match param {
            StripParam::TrimDb => strip.trim_db = value,
            StripParam::FaderDb => strip.fader_db = value,
            StripParam::Pan => strip.pan = value,
        }
    }

    fn apply_send(&mut self, op: &MixerOp) {
        let &MixerOp::SendSet {
            target,
            to,
            slot,
            send,
            ..
        } = op
        else {
            unreachable!("apply_send takes SendSet");
        };
        let known = self
            .returns
            .get(&slot.0)
            .is_some_and(|r| r.id == StripId::Return(to));
        assert!(
            known,
            "SendSet names slot {slot:?} which is not return {to:?}"
        );
        let sends = &mut self.strip_mut(target).strip.sends;
        sends.retain(|s| s.to != to);
        sends.extend(send);
    }

    fn apply_insert_op(&mut self, op: &MixerOp) {
        match op {
            MixerOp::InsertAdded {
                target,
                index,
                insert,
            } => {
                self.inserts_mut(*target)
                    .insert(usize::from(*index), insert.clone());
            }
            MixerOp::InsertRemoved { target, index } => {
                self.inserts_mut(*target).remove(usize::from(*index));
            }
            MixerOp::InsertMoved { target, from, to } => {
                let list = self.inserts_mut(*target);
                let ins = list.remove(usize::from(*from));
                list.insert(usize::from(*to), ins);
            }
            MixerOp::InsertParam {
                target,
                index,
                kind,
                key,
                value,
            } => {
                let ins = &mut self.inserts_mut(*target)[usize::from(*index)];
                assert_eq!(ins.kind, *kind, "InsertParam carries the kind at the time");
                match value {
                    Some(v) => ins.params.insert(key.clone(), *v),
                    None => ins.params.remove(key),
                };
            }
            MixerOp::InsertBypass {
                target,
                index,
                value,
            } => {
                self.inserts_mut(*target)[usize::from(*index)].bypass = *value;
            }
            _ => unreachable!("not an insert op"),
        }
    }

    fn apply_snapshot_op(&mut self, op: &MixerOp) {
        match op {
            MixerOp::ReturnAdded(s) => {
                self.returns.insert(s.slot.0, ShadowStrip::from_snapshot(s));
            }
            MixerOp::ReturnRemoved { slot } => {
                self.returns.remove(&slot.0).expect("removed return exists");
            }
            MixerOp::TrackAdded(s) => {
                self.tracks.insert(s.slot.0, ShadowStrip::from_snapshot(s));
            }
            MixerOp::TrackRemoved { slot } => {
                self.tracks.remove(&slot.0).expect("removed track exists");
            }
            MixerOp::ResyncStrip(s) => {
                let map = if matches!(s.id, StripId::Track(_)) {
                    &mut self.tracks
                } else {
                    &mut self.returns
                };
                map.insert(s.slot.0, ShadowStrip::from_snapshot(s));
            }
            MixerOp::ResyncMixer(m) => self.resync(m),
            _ => unreachable!("not a snapshot op"),
        }
    }

    fn resync(&mut self, m: &MixerSnapshot) {
        let by_slot = |v: &[StripSnapshot]| {
            v.iter()
                .map(|s| (s.slot.0, ShadowStrip::from_snapshot(s)))
                .collect()
        };
        self.pan_law = m.pan_law;
        self.master = m.master.clone();
        self.returns = by_slot(&m.returns);
        self.tracks = by_slot(&m.tracks);
    }

    fn apply(&mut self, op: &MixerOp) {
        match op {
            MixerOp::Param {
                target,
                param,
                value,
            } => self.apply_param(*target, *param, *value),
            MixerOp::Flag {
                target,
                flag,
                value,
            } => {
                let strip = &mut self.strip_mut(*target).strip;
                match flag {
                    StripFlag::Mute => strip.mute = *value,
                    StripFlag::Solo => strip.solo = *value,
                }
            }
            MixerOp::SoloSafe { target, value } => {
                self.strip_mut(*target).strip.solo_safe = Some(*value);
            }
            MixerOp::Output { .. } | MixerOp::InsertSidechain { .. } => {}
            MixerOp::SendSet { .. } => self.apply_send(op),
            MixerOp::InstrumentChanged {
                track,
                slot,
                instrument,
                rebuild,
                .. // Channels: `properties_channels.rs`.
            } => {
                let t = self.tracks.get_mut(&slot.0).expect("the track exists");
                assert_eq!(t.id, StripId::Track(*track));
                let new = instrument.instrument();
                let kit = new.is_kit() || t.instrument.is_some_and(InstrumentRef::is_kit);
                assert_eq!(*rebuild, kit, "a kit on either side needs a rebuild");
                t.instrument = Some(new);
            }
            MixerOp::PanLaw(law) => self.pan_law = *law,
            MixerOp::Limiter(l) => self.master.limiter = *l,
            MixerOp::InsertAdded { .. }
            | MixerOp::InsertRemoved { .. }
            | MixerOp::InsertMoved { .. }
            | MixerOp::InsertParam { .. }
            | MixerOp::InsertBypass { .. } => self.apply_insert_op(op),
            _ => self.apply_snapshot_op(op),
        }
    }
}

fn replay(before: &Project, ops: &[MixerOp]) -> MixerShadow {
    let mut shadow = MixerShadow::of(before);
    ops.iter().for_each(|op| shadow.apply(op));
    shadow.normalized()
}

fn is_routing_op(op: &MixerOp) -> bool {
    !matches!(
        op,
        MixerOp::Param { .. }
            | MixerOp::Flag { .. }
            | MixerOp::SoloSafe { .. }
            | MixerOp::InsertParam { .. }
            | MixerOp::InsertBypass { .. }
            | MixerOp::SendSet { .. }
            | MixerOp::InstrumentChanged { .. }
            | MixerOp::PanLaw(_)
            | MixerOp::Limiter(_)
    )
}

/// Checks one applied edit: the ops replay onto the shadow of `before` to the
/// shadow of `after`, and a changed routing table comes with a routing op.
fn check_ops(before: &Project, after: &Project, ops: &[MixerOp]) -> Result<(), TestCaseError> {
    prop_assert_eq!(replay(before, ops), MixerShadow::of(after).normalized());
    let routing_changed = build_routing(before) != build_routing(after);
    prop_assert!(
        !routing_changed || ops.iter().any(is_routing_op),
        "routing changed without a routing op"
    );
    Ok(())
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 128,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    /// The mixer ops of every edit (single, group, coarse, and the inverses
    /// that undo them) replay on a model-level shadow to the mixer data of
    /// the edited project: the ops are complete.
    #[test]
    fn ops_replay_to_the_same_mixer(seeds in ops(60)) {
        let mut p = kit_scaffold();
        for op in &seeds {
            let edit = make_edit(&mut p, op.kind, op);
            let before = p.clone();
            let Ok((inverse, dirty)) = p.apply(edit) else { continue };
            let applied = p.clone();
            check_ops(&before, &applied, &dirty.mixer_ops)?;
            if op.c % 2 == 0 {
                let (_, undo) = p.apply(inverse).expect("an inverse always applies");
                check_ops(&applied, &p, &undo.mixer_ops)?;
            }
        }
    }
}
