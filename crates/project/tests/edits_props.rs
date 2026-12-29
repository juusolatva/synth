//! Follow-up edit behaviours: ids, props, clamps and limits.

mod common;

use common::*;

use std::collections::BTreeSet;

use project::ids::{PatchId, PatternId, ReturnId, TrackId};
use project::model::{
    Clip, EffectKind, InsertModel, InstrumentRef, LoopRegion, Meta, MixerModel, Note, Pattern,
    Project, ReturnModel, SidechainModel, StripModel, TempoPoint,
};
use project::patch::PatchSpec;
use project::{Edit, EditError};

#[test]
fn load_sorts_patterns_patches_and_clips_like_edits_keep_them() {
    let mut p = base();
    p.patterns.reverse();
    p.patches.reverse();
    p.tracks[0]
        .clips
        .push(clip(ClipId(11), PatternId(4), 5000, 100));
    p.tracks[0]
        .clips
        .push(clip(ClipId(12), PatternId(4), 4000, 100));
    let loaded = project::project_from_ron(&project::project_to_ron(&p)).unwrap();
    let ids = |v: Vec<u32>| v;
    assert_eq!(
        ids(loaded.patterns.iter().map(|x| x.id.0).collect()),
        vec![3, 4]
    );
    assert_eq!(
        ids(loaded.patches.iter().map(|x| x.id.0).collect()),
        vec![1, 2]
    );
    let starts: Vec<i64> = loaded.tracks[0].clips.iter().map(|c| c.start).collect();
    assert_eq!(starts, vec![0, 4000, 5000]);
}

// ---- review follow-ups: each test pins a behaviour a mutation used to survive ----

fn order(p: &Project) -> Vec<u32> {
    p.tracks.iter().map(|t| t.id.0).collect()
}

#[test]
fn move_track_inverse_restores_a_non_adjacent_move() {
    let mut p = base();
    p.tracks.push(track(TrackId(8), Slot(2), PatchId(1)));
    let before = p.clone();
    let (inverse, dirty) = p.apply(Edit::MoveTrack { from: 0, to: 2 }).unwrap();
    assert_eq!(order(&p), vec![6, 8, 5]);
    assert!(dirty.track_list);
    assert_eq!(inverse, Edit::MoveTrack { from: 2, to: 0 });
    p.apply(inverse).unwrap();
    assert_eq!(order(&p), vec![5, 6, 8]);
    assert_eq!(p, before);
    // Moving a track onto itself changes nothing and marks nothing.
    let (_, dirty) = p.apply(Edit::MoveTrack { from: 1, to: 1 }).unwrap();
    assert!(!dirty.track_list && dirty.is_empty());
    assert_eq!(p, before);
}

#[test]
fn set_track_props_writes_every_field_and_the_inverse_carries_the_old_ones() {
    let mut p = base();
    let (inverse, _) = p
        .apply(Edit::SetTrackProps {
            id: TrackId(5),
            name: "Lead".into(),
            color: 3,
            instrument: InstrumentRef::Synth(PatchId(2)),
            armed: true,
        })
        .unwrap();
    let t = &p.tracks[0];
    assert_eq!(t.name, "Lead");
    assert_eq!(t.color, 3);
    assert_eq!(t.instrument, InstrumentRef::Synth(PatchId(2)));
    assert!(t.armed);
    assert_eq!(
        inverse,
        Edit::SetTrackProps {
            id: TrackId(5),
            name: "T5".into(),
            color: 0,
            instrument: InstrumentRef::Synth(PatchId(1)),
            armed: false,
        }
    );
}

#[test]
fn set_pattern_props_writes_every_field_and_the_inverse_carries_the_old_ones() {
    let mut p = base();
    let (inverse, _) = p
        .apply(Edit::SetPatternProps {
            id: PatternId(4),
            name: "Renamed".into(),
            length: 960,
            swing: 0.5,
        })
        .unwrap();
    let pat = &p.patterns[1];
    assert_eq!(pat.name, "Renamed");
    assert_eq!(pat.length, 960);
    assert_eq!(pat.swing, 0.5);
    assert_eq!(
        inverse,
        Edit::SetPatternProps {
            id: PatternId(4),
            name: "Other".into(),
            length: 1920,
            swing: 0.0,
        }
    );
}

#[test]
fn add_track_validates_and_clamps_its_clips() {
    // Overlapping clips are refused.
    let mut t = track(TrackId(20), Slot(5), PatchId(1));
    t.clips = vec![
        clip(ClipId(20), PatternId(3), 0, 100),
        clip(ClipId(21), PatternId(3), 50, 100),
    ];
    assert!(matches!(
        fails(Edit::AddTrack { index: 2, track: t }),
        EditError::Invalid(m) if m.contains("overlap")
    ));
    // Clip numbers are clamped.
    let mut t = track(TrackId(20), Slot(5), PatchId(1));
    t.clips = vec![Clip {
        offset: -1,
        ..clip(ClipId(20), PatternId(3), -5, 0)
    }];
    let mut p = base();
    p.apply(Edit::AddTrack { index: 2, track: t }).unwrap();
    let c = &p.tracks[2].clips[0];
    assert_eq!((c.start, c.length, c.offset), (0, 1, 0));
    // A clip id used on another track, or twice in the new track, is a duplicate.
    let mut t = track(TrackId(20), Slot(5), PatchId(1));
    t.clips = vec![clip(ClipId(3), PatternId(3), 0, 100)];
    assert!(matches!(
        fails(Edit::AddTrack { index: 2, track: t }),
        EditError::Duplicate(_)
    ));
    let mut t = track(TrackId(20), Slot(5), PatchId(1));
    t.clips = vec![
        clip(ClipId(30), PatternId(3), 0, 100),
        clip(ClipId(30), PatternId(3), 200, 100),
    ];
    assert!(matches!(
        fails(Edit::AddTrack { index: 2, track: t }),
        EditError::Duplicate(_)
    ));
}

#[test]
fn add_pattern_clamps_and_sorts_its_notes() {
    let mut p = base();
    p.apply(Edit::AddPattern {
        pattern: Pattern {
            id: PatternId(9),
            length: 960,
            notes: vec![
                note(NoteId(21), 500, 60),
                Note {
                    velocity: 0,
                    ..note(NoteId(20), -1, 200)
                },
            ],
            ..Pattern::default()
        },
    })
    .unwrap();
    let notes = &p
        .patterns
        .iter()
        .find(|x| x.id == PatternId(9))
        .unwrap()
        .notes;
    let got: Vec<_> = notes
        .iter()
        .map(|n| (n.id.0, n.start, n.pitch, n.velocity))
        .collect();
    assert_eq!(got, vec![(20, 0, 127, 1), (21, 500, 60, 100)]);
}

#[test]
fn alloc_ids_are_distinct_and_edits_with_chosen_ids_move_the_counters() {
    let mut p = base();
    let (a, b) = (p.alloc_id(), p.alloc_id());
    assert_ne!(a, b);
    let (a, b) = (p.alloc_session_id(), p.alloc_session_id());
    assert_ne!(a, b);

    // A clip with a chosen id.
    let mut p = base();
    p.apply(Edit::AddClip {
        track: TrackId(6),
        clip: clip(ClipId(100), PatternId(3), 0, 100),
    })
    .unwrap();
    assert_eq!(p.alloc_session_id(), 101);
    // A pattern whose notes carry chosen ids (the pattern id itself is small).
    let mut p = base();
    p.apply(Edit::AddPattern {
        pattern: Pattern {
            id: PatternId(9),
            notes: vec![note(NoteId(100), 0, 60)],
            ..Pattern::default()
        },
    })
    .unwrap();
    assert_eq!(p.alloc_session_id(), 101);
    // A track whose clips carry chosen ids (the track id itself is small).
    let mut p = base();
    let mut t = track(TrackId(9), Slot(5), PatchId(1));
    t.clips = vec![clip(ClipId(100), PatternId(3), 0, 100)];
    p.apply(Edit::AddTrack { index: 2, track: t }).unwrap();
    assert_eq!(p.alloc_session_id(), 101);
    // A patch with a chosen id.
    let mut p = base();
    p.apply(Edit::AddPatch {
        patch: PatchSpec {
            id: PatchId(100),
            ..PatchSpec::default()
        },
    })
    .unwrap();
    assert_eq!(p.alloc_id(), 101);
    // A mixer whose return has a chosen id.
    let mut p = base();
    let mut mixer = p.mixer.clone();
    mixer.returns.push(ReturnModel {
        id: ReturnId(100),
        name: "Delay".into(),
        ..ReturnModel::default()
    });
    p.apply(Edit::SetMixer { mixer }).unwrap();
    assert_eq!(p.alloc_id(), 101);
}

#[test]
fn recompute_next_id_looks_at_every_kind_of_id() {
    let mut p = Project::default();
    p.recompute_next_id();
    assert_eq!(p.next_id, 1);
    p.patches.push(PatchSpec {
        id: PatchId(9),
        ..PatchSpec::default()
    });
    p.recompute_next_id();
    assert_eq!(p.next_id, 10);
    let mut p = Project::default();
    p.patterns.push(Pattern {
        id: PatternId(12),
        ..Pattern::default()
    });
    p.recompute_next_id();
    assert_eq!(p.next_id, 13);
}

#[test]
fn set_clip_and_the_inverse_of_remove_patch_report_dirty() {
    let mut p = base();
    let (_, d) = p
        .apply(Edit::SetClip {
            track: TrackId(5),
            clip: clip(ClipId(3), PatternId(3), 100, 1000),
        })
        .unwrap();
    assert_eq!(d.tracks, set(&[TrackId(5)]));
    // RemovePatch's inverse is AddPatch, which must mark the patch.
    p.apply(Edit::AddPatch {
        patch: PatchSpec {
            id: PatchId(30),
            ..PatchSpec::default()
        },
    })
    .unwrap();
    let (inverse, d) = p.apply(Edit::RemovePatch { id: PatchId(30) }).unwrap();
    assert_eq!(d.patches, BTreeSet::from([PatchId(30)]));
    let (_, d) = p.apply(inverse).unwrap();
    assert_eq!(d.patches, BTreeSet::from([PatchId(30)]));
}

#[test]
fn remove_track_protects_master_sidechain_sources_and_self_keys_are_refused() {
    let mut p = base();
    let mut mixer = p.mixer.clone();
    mixer.master.inserts.push(InsertModel {
        kind: EffectKind::Compressor,
        sidechain: Some(SidechainModel {
            track: TrackId(5),
            ..SidechainModel::default()
        }),
        ..InsertModel::default()
    });
    p.apply(Edit::SetMixer { mixer }).unwrap();
    let before = p.clone();
    assert!(matches!(
        p.apply(Edit::RemoveTrack { id: TrackId(5) }),
        Err(EditError::InUse(m)) if m.contains("master")
    ));
    assert_eq!(p, before);

    // A track cannot key itself: the routing check refuses it and nothing changes.
    let mut p = base();
    let before = p.clone();
    let err = p
        .apply(Edit::SetStrip {
            track: TrackId(5),
            strip: StripModel {
                inserts: vec![InsertModel {
                    kind: EffectKind::Compressor,
                    sidechain: Some(SidechainModel {
                        track: TrackId(5),
                        ..SidechainModel::default()
                    }),
                    ..InsertModel::default()
                }],
                ..StripModel::default()
            },
        })
        .unwrap_err();
    assert!(matches!(err, EditError::Invalid(m) if m.contains("sidechain cycle")));
    assert_eq!(p, before);
}

#[test]
fn set_loop_clamps_both_ends() {
    let mut p = base();
    p.apply(Edit::SetLoop {
        region: Some(LoopRegion {
            start: -100,
            end: 960,
        }),
    })
    .unwrap();
    assert_eq!(p.loop_region, Some(LoopRegion { start: 0, end: 960 }));
    p.apply(Edit::SetLoop {
        region: Some(LoopRegion {
            start: 0,
            end: i64::MAX,
        }),
    })
    .unwrap();
    assert_eq!(p.loop_region.unwrap().end, 1 << 40);
}

#[test]
fn set_tempo_refuses_ticks_beyond_the_limit() {
    let tempo = vec![
        TempoPoint { tick: 0, bpm: 20.0 },
        TempoPoint {
            tick: i64::MAX / 2,
            bpm: 20.0,
        },
        TempoPoint {
            tick: i64::MAX - 1,
            bpm: 20.0,
        },
    ];
    assert!(matches!(
        fails(Edit::SetTempo { tempo }),
        EditError::Invalid(m) if m.contains("beyond")
    ));
    // One past the limit is refused too.
    let tempo = vec![
        TempoPoint {
            tick: 0,
            bpm: 120.0,
        },
        TempoPoint {
            tick: (1 << 40) + 1,
            bpm: 120.0,
        },
    ];
    assert!(matches!(
        fails(Edit::SetTempo { tempo }),
        EditError::Invalid(_)
    ));
    // The limit itself is fine.
    let mut p = base();
    p.apply(Edit::SetTempo {
        tempo: vec![
            TempoPoint { tick: 0, bpm: 20.0 },
            TempoPoint {
                tick: 1 << 40,
                bpm: 20.0,
            },
        ],
    })
    .unwrap();
}

#[test]
fn groups_keep_every_dirty_flag() {
    let set_tempo = Edit::SetTempo {
        tempo: vec![TempoPoint {
            tick: 0,
            bpm: 100.0,
        }],
    };
    let set_meta = Edit::SetMeta {
        meta: Meta {
            title: "x".into(),
            ..Meta::default()
        },
    };
    let (_, d) = base()
        .apply(Edit::Group(vec![set_tempo, set_meta.clone()]))
        .unwrap();
    assert!(d.all_tracks);
    let mixer = MixerModel {
        pan_law: project::model::PanLaw::Zero,
        ..base().mixer
    };
    let (_, d) = base()
        .apply(Edit::Group(vec![
            Edit::SetMixer { mixer },
            set_meta.clone(),
        ]))
        .unwrap();
    assert!(d.mixer);
    let (_, d) = base()
        .apply(Edit::Group(vec![
            Edit::SetLoop {
                region: Some(LoopRegion { start: 0, end: 960 }),
            },
            set_meta.clone(),
        ]))
        .unwrap();
    assert!(d.loop_region);
    let (_, d) = base()
        .apply(Edit::Group(vec![
            Edit::MoveTrack { from: 0, to: 1 },
            set_meta,
        ]))
        .unwrap();
    assert!(d.track_list);
}

#[test]
fn loaded_out_of_range_loop_and_tempo_are_fixed_points_of_the_edits() {
    let mut p = base();
    p.loop_region = Some(LoopRegion {
        start: 0,
        end: 1 << 50,
    });
    let mut p = project::project_from_ron(&project::project_to_ron(&p)).unwrap();
    assert_eq!(p.loop_region.unwrap().end, 1 << 40);
    let saved = project::project_to_ron(&p);
    let (inverse, _) = p.apply(Edit::SetLoop { region: None }).unwrap();
    p.apply(inverse).unwrap();
    assert_eq!(project::project_to_ron(&p), saved);
}

/// A file may name any id below the reserved one.
#[test]
fn an_id_near_the_end_leaves_room_for_new_ones() {
    let mut p = base();
    p.mixer.returns[0].id = ReturnId(u32::MAX - 1);
    let mut p = project::project_from_ron(&project::project_to_ron(&p)).unwrap();
    for _ in 0..3 {
        let id = PatternId(p.alloc_id());
        p.apply(Edit::AddPattern {
            pattern: Pattern {
                id,
                notes: Vec::new(),
                ..p.patterns[0].clone()
            },
        })
        .unwrap();
    }
    // Removing the high one and taking that back does not use them up either.
    let undo = p
        .apply(Edit::RemoveReturn {
            id: ReturnId(u32::MAX - 1),
        })
        .unwrap()
        .0;
    p.recompute_next_id();
    p.apply(undo).unwrap();
    let id = p.alloc_id();
    assert!(id < u32::MAX - 1, "{id}");
    assert!(p.patterns.iter().all(|x| x.id.0 != id));
}

/// The ids leave two widest gaps when the return is gone, and the later one
/// starts at its id.
#[test]
fn a_return_with_a_high_id_that_comes_back_keeps_its_id_to_itself() {
    let mut p = base();
    let high = ReturnId(u32::MAX / 2 + 1);
    let mut ret = p.mixer.returns[0].clone();
    ret.id = high;
    p.patterns.push(Pattern {
        id: PatternId(u32::MAX / 2),
        notes: Vec::new(),
        ..p.patterns[0].clone()
    });
    p.patterns.push(Pattern {
        id: PatternId(u32::MAX - 1),
        notes: Vec::new(),
        ..p.patterns[0].clone()
    });
    p.recompute_next_id();
    assert_eq!(p.next_id, high.0, "the case this is about");
    ret.slot = p.free_return_slot().unwrap();
    let index = p.mixer.returns.len();
    p.apply(Edit::AddReturn { index, ret }).unwrap();
    assert_ne!(p.alloc_id(), high.0);
}
