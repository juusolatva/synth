//! Property tests: edits and their inverses, failed edits, file round trips,
//! incremental compilation and undo history (PLAN.md section 10).
//!
//! Random edit sequences are built from `Op` seeds: each seed picks its
//! targets from the *current* project, so most edits are valid, and some are
//! deliberately not (missing ids, overlaps, ids in use, out-of-range numbers).

use std::collections::BTreeMap;

use proptest::prelude::*;

use project::compile::{Compiler, Score, compile_all};
use project::ids::{ClipId, MAX_TRACKS, NoteId, PatchId, PatternId, ReturnId, Slot, TrackId};
use project::model::{
    Clip, EffectKind, InsertModel, InstrumentRef, LoopRegion, Meta, MixerModel, Note, Output,
    PanLaw, Pattern, Project, ReturnModel, SendModel, SidechainModel, StripModel, Tap, TempoPoint,
    Track,
};
use project::patch::PatchSpec;
use project::{Dirty, Edit, History, project_from_ron, project_to_ron};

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

const KINDS: u8 = 23;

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

/// Builds one edit from a seed. `kind` is separate so groups can mix kinds.
fn make_edit(p: &mut Project, kind: u8, op: &Op) -> Edit {
    let pat_id = pick(&p.patterns, op.a).map_or(PatternId(9999), |x| x.id);
    let trk_id = pick(&p.tracks, op.b).map_or(TrackId(9999), |x| x.id);
    match kind % KINDS {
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
                instrument: InstrumentRef::Synth(
                    pick(&p.patches, op.b).map_or(PatchId(9999), |x| x.id),
                ),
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
            instrument: InstrumentRef::Synth(if op.e.is_multiple_of(7) {
                PatchId(9999)
            } else {
                pick(&p.patches, op.e).map_or(PatchId(9999), |x| x.id)
            }),
            armed: op.a & 1 == 1,
        },
        13 => Edit::SetStrip {
            track: trk_id,
            strip: strip_from(p, op),
        },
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
        _ => {
            let n = 2 + op.e % 2;
            let kinds = [op.c, op.d, op.a >> 5];
            Edit::Group(
                (0..n as usize)
                    .map(|i| make_edit(p, (kinds[i] % u32::from(KINDS - 1)) as u8, op))
                    .collect(),
            )
        }
    }
}

/// A small valid starting project.
fn scaffold() -> Project {
    let mut p = Project::default();
    let patch_id = PatchId(p.alloc_id());
    let pattern_id = PatternId(p.alloc_id());
    let track_id = TrackId(p.alloc_id());
    p.apply(Edit::AddPatch {
        patch: PatchSpec {
            id: patch_id,
            name: "Lead".into(),
            ..PatchSpec::default()
        },
    })
    .unwrap();
    p.apply(Edit::AddPattern {
        pattern: Pattern {
            id: pattern_id,
            name: "Hook".into(),
            length: 3840,
            ..Pattern::default()
        },
    })
    .unwrap();
    let slot = p.free_slot().unwrap();
    p.apply(Edit::AddTrack {
        index: 0,
        track: Track {
            id: track_id,
            name: "Lead".into(),
            instrument: InstrumentRef::Synth(patch_id),
            slot,
            ..Track::default()
        },
    })
    .unwrap();
    p
}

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
    // Everything the edits accept must also load.
    let loaded = project_from_ron(&project_to_ron(p));
    assert!(loaded.is_ok(), "saved project fails to load: {loaded:?}");
}

fn slots(p: &Project) -> Vec<(TrackId, Slot)> {
    p.tracks.iter().map(|t| (t.id, t.slot)).collect()
}

fn same_score(a: &Score, b: &Score) -> bool {
    a.tracks == b.tracks
        && a.tempo == b.tempo
        && a.loop_region == b.loop_region
        && a.song_end == b.song_end
}

/// Builds a random project by applying a random edit sequence to the scaffold.
fn build(seeds: &[Op]) -> Project {
    let mut p = scaffold();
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
        let mut p = scaffold();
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
        let mut p = scaffold();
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
        let mut p = scaffold();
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
        let mut p = scaffold();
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
    let mut p = scaffold();
    for i in 0..6000 {
        if i % 600 == 0 {
            p = scaffold();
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
        // SetMeta, SetStrip-free kinds that cannot fail are allowed to never fail.
        if ![20].contains(&k) {
            assert!(err[k] > 0, "kind {k} never failed");
        }
    }
}
