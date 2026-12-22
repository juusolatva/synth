//! Edit semantics and `Dirty` per variant, group rollback.

mod common;

use common::*;

use std::collections::BTreeSet;

use project::dirty::MixerOp;
use project::ids::synth;
use project::ids::{ClipId, MAX_TRACKS, NoteId, PatchId, PatternId, ReturnId, Slot, TrackId};
use project::model::{
    EffectKind, InsertModel, InstrumentRef, LoopRegion, Meta, MixerModel, Note, Pattern, Project,
    ReturnModel, SendModel, SidechainModel, StripModel, TempoPoint, Track,
};
use project::patch::PatchSpec;
use project::patch_param::{PATCH_PARAMS, PatchParamId};
use project::{Dirty, Edit, EditError};

/// The shared fixture, named here so this file's tests hang together.
fn base() -> Project {
    common::base()
}

/// The shared `fails`, named here so this file's tests hang together.
fn fails(edit: Edit) -> EditError {
    common::fails(edit)
}

/// Applies, checks the inverse restores the project, and returns the dirty.
fn round_trip(edit: Edit) -> Dirty {
    let mut p = base();
    let before = p.clone();
    let slots: Vec<_> = p.tracks.iter().map(|t| t.slot).collect();
    let (inverse, dirty) = p.apply(edit.clone()).expect("edit applies");
    assert_ne!(p, before, "{edit:?} changed nothing");
    p.apply(inverse).expect("inverse applies");
    assert_eq!(p, before);
    assert_eq!(p.tracks.iter().map(|t| t.slot).collect::<Vec<_>>(), slots);
    dirty
}

#[test]
fn note_edits_dirty_the_tracks_using_the_pattern() {
    let d = round_trip(Edit::AddNote {
        pattern: PatternId(3),
        note: note(NoteId(10), 240, 62),
    });
    assert_eq!(d.tracks, set(&[TrackId(5)]));
    assert!(!d.all_tracks && !d.track_list);
    let d = round_trip(Edit::RemoveNote {
        pattern: PatternId(3),
        id: NoteId(1),
    });
    assert_eq!(d.tracks, set(&[TrackId(5)]));
    let d = round_trip(Edit::SetNote {
        pattern: PatternId(3),
        note: note(NoteId(1), 1000, 70),
    });
    assert_eq!(d.tracks, set(&[TrackId(5)]));
    // An unused pattern dirties nothing.
    let d = round_trip(Edit::AddNote {
        pattern: PatternId(4),
        note: note(NoteId(10), 0, 60),
    });
    assert!(d.is_empty());
}

#[test]
fn notes_stay_sorted_and_are_clamped() {
    let mut p = base();
    p.apply(Edit::AddNote {
        pattern: PatternId(3),
        note: Note {
            id: NoteId(10),
            start: -50,
            length: 0,
            pitch: 200,
            velocity: 0,
        },
    })
    .unwrap();
    let notes = &p.patterns[0].notes;
    let ids: Vec<u64> = notes.iter().map(|n| n.id.0).collect();
    assert_eq!(ids, vec![1, 10, 2], "sorted by (start, pitch)");
    let n = &notes[1];
    assert_eq!((n.start, n.length, n.pitch, n.velocity), (0, 1, 127, 1));
    // Moving a note re-sorts.
    p.apply(Edit::SetNote {
        pattern: PatternId(3),
        note: note(NoteId(1), 900, 60),
    })
    .unwrap();
    let ids: Vec<u64> = p.patterns[0].notes.iter().map(|n| n.id.0).collect();
    assert_eq!(ids, vec![10, 2, 1]);
    assert!(p.next_session_id > 10);
}

#[test]
fn note_errors() {
    assert!(matches!(
        fails(Edit::AddNote {
            pattern: PatternId(99),
            note: note(NoteId(10), 0, 60)
        }),
        EditError::Missing(_)
    ));
    assert!(matches!(
        fails(Edit::AddNote {
            pattern: PatternId(3),
            note: note(NoteId(1), 0, 60)
        }),
        EditError::Duplicate(_)
    ));
    assert!(matches!(
        fails(Edit::RemoveNote {
            pattern: PatternId(3),
            id: NoteId(99)
        }),
        EditError::Missing(_)
    ));
    assert!(matches!(
        fails(Edit::SetNote {
            pattern: PatternId(3),
            note: note(NoteId(99), 0, 60)
        }),
        EditError::Missing(_)
    ));
}

#[test]
fn clip_edits() {
    let d = round_trip(Edit::AddClip {
        track: TrackId(5),
        clip: clip(ClipId(10), PatternId(4), 3840, 1920),
    });
    assert_eq!(d.tracks, set(&[TrackId(5)]));
    round_trip(Edit::RemoveClip {
        track: TrackId(5),
        id: ClipId(3),
    });
    round_trip(Edit::SetClip {
        track: TrackId(5),
        clip: clip(ClipId(3), PatternId(4), 480, 960),
    });
    // Touching clips are fine.
    let mut p = base();
    p.apply(Edit::AddClip {
        track: TrackId(5),
        clip: clip(ClipId(10), PatternId(4), 3840, 960),
    })
    .unwrap();
    // Clips stay sorted by start.
    p.apply(Edit::SetClip {
        track: TrackId(5),
        clip: clip(ClipId(3), PatternId(3), 5000, 100),
    })
    .unwrap();
    let ids: Vec<u64> = p.tracks[0].clips.iter().map(|c| c.id.0).collect();
    assert_eq!(ids, vec![10, 3]);
}

#[test]
fn clip_errors() {
    assert!(matches!(
        fails(Edit::AddClip { track: TrackId(5), clip: clip(ClipId(10), PatternId(4), 3000, 1000) }),
        EditError::Invalid(m) if m.contains("T5") && m.contains("overlap")
    ));
    assert!(matches!(
        fails(Edit::AddClip {
            track: TrackId(5),
            clip: clip(ClipId(10), PatternId(99), 5000, 10)
        }),
        EditError::Missing(_)
    ));
    assert!(matches!(
        fails(Edit::AddClip {
            track: TrackId(99),
            clip: clip(ClipId(10), PatternId(4), 5000, 10)
        }),
        EditError::Missing(_)
    ));
    assert!(matches!(
        fails(Edit::AddClip {
            track: TrackId(6),
            clip: clip(ClipId(3), PatternId(4), 0, 10)
        }),
        EditError::Duplicate(_)
    ));
    assert!(matches!(
        fails(Edit::RemoveClip {
            track: TrackId(5),
            id: ClipId(99)
        }),
        EditError::Missing(_)
    ));
    // A clip may move within its own old span.
    let mut p = base();
    p.apply(Edit::SetClip {
        track: TrackId(5),
        clip: clip(ClipId(3), PatternId(3), 100, 3840),
    })
    .unwrap();
}

#[test]
fn pattern_edits() {
    let d = round_trip(Edit::SetPatternProps {
        id: PatternId(3),
        name: "Renamed".into(),
        length: 1920,
        swing: 0.5,
    });
    assert_eq!(d.tracks, set(&[TrackId(5)]));
    let d = round_trip(Edit::AddPattern {
        pattern: Pattern {
            id: PatternId(20),
            notes: vec![note(NoteId(10), 0, 60)],
            ..Pattern::default()
        },
    });
    assert!(d.is_empty());
    round_trip(Edit::RemovePattern { id: PatternId(4) });
    assert!(matches!(
        fails(Edit::RemovePattern { id: PatternId(3) }),
        EditError::InUse(m) if m.contains("T5")
    ));
    assert!(matches!(
        fails(Edit::AddPattern {
            pattern: Pattern {
                id: PatternId(3),
                ..Pattern::default()
            }
        }),
        EditError::Duplicate(_)
    ));
    assert!(matches!(
        fails(Edit::AddPattern {
            pattern: Pattern {
                id: PatternId(21),
                notes: vec![note(NoteId(1), 0, 60)],
                ..Pattern::default()
            }
        }),
        EditError::Duplicate(_)
    ));
    let mut p = base();
    p.apply(Edit::SetPatternProps {
        id: PatternId(3),
        name: String::new(),
        length: -5,
        swing: f32::NAN,
    })
    .unwrap();
    assert_eq!((p.patterns[0].length, p.patterns[0].swing), (1, 0.0));
}

#[test]
fn patterns_stay_sorted_by_id_across_remove_and_undo() {
    let mut p = base();
    let (inverse, _) = p.apply(Edit::RemovePattern { id: PatternId(4) }).unwrap();
    p.apply(Edit::AddPattern {
        pattern: Pattern {
            id: PatternId(30),
            ..Pattern::default()
        },
    })
    .unwrap();
    p.apply(inverse).unwrap();
    let ids: Vec<u32> = p.patterns.iter().map(|x| x.id.0).collect();
    assert_eq!(ids, vec![3, 4, 30]);
}

#[test]
fn track_edits_and_dirty() {
    let d = round_trip(Edit::AddTrack {
        index: 1,
        track: track(TrackId(20), Slot(5), PatchId(1)),
    });
    assert_eq!(d.tracks, set(&[TrackId(20)]));
    assert!(d.track_list);
    let d = round_trip(Edit::RemoveTrack { id: TrackId(5) });
    assert_eq!(d.tracks, set(&[TrackId(5)]));
    assert!(d.track_list);
    let d = round_trip(Edit::MoveTrack { from: 0, to: 1 });
    assert!(d.track_list && d.tracks.is_empty());
    let d = round_trip(Edit::SetTrackProps {
        id: TrackId(5),
        name: "Lead".into(),
        color: 3,
        instrument: InstrumentRef::Synth(PatchId(1)),
        armed: true,
    });
    assert_eq!(d.tracks, set(&[TrackId(5)]));
    assert!(d.patches.is_empty() && !d.track_list);
    let d = round_trip(Edit::SetTrackProps {
        id: TrackId(5),
        name: "T5".into(),
        color: 0,
        instrument: InstrumentRef::Synth(PatchId(2)),
        armed: false,
    });
    assert_eq!(d.patches, BTreeSet::from([PatchId(2)]));
}

#[test]
fn removed_track_comes_back_with_its_slot_and_position() {
    let mut p = base();
    let before = p.clone();
    let (inverse, _) = p.apply(Edit::RemoveTrack { id: TrackId(5) }).unwrap();
    assert_eq!(p.free_slot(), Some(Slot(0)));
    p.apply(inverse).unwrap();
    assert_eq!(p, before);
    assert_eq!(p.tracks[0].slot, Slot(0));
    assert_eq!(p.tracks[1].slot, Slot(1));
    // Moving tracks never changes slots.
    p.apply(Edit::MoveTrack { from: 0, to: 1 }).unwrap();
    assert_eq!(p.tracks[0].slot, Slot(1));
    assert_eq!(p.tracks[1].slot, Slot(0));
}

#[test]
fn track_errors() {
    assert!(matches!(
        fails(Edit::AddTrack {
            index: 1,
            track: track(TrackId(5), Slot(9), PatchId(1))
        }),
        EditError::Duplicate(_)
    ));
    assert!(matches!(
        fails(Edit::AddTrack { index: 1, track: track(TrackId(20), Slot(1), PatchId(1)) }),
        EditError::Duplicate(m) if m.contains("slot")
    ));
    assert!(matches!(
        fails(Edit::AddTrack {
            index: 1,
            track: track(TrackId(20), Slot(64), PatchId(1))
        }),
        EditError::Invalid(_)
    ));
    assert!(matches!(
        fails(Edit::AddTrack {
            index: 3,
            track: track(TrackId(20), Slot(5), PatchId(1))
        }),
        EditError::Invalid(_)
    ));
    assert!(matches!(
        fails(Edit::AddTrack {
            index: 0,
            track: track(TrackId(20), Slot(5), PatchId(99))
        }),
        EditError::Missing(_)
    ));
    let mut with_bad_clip = track(TrackId(20), Slot(5), PatchId(1));
    with_bad_clip
        .clips
        .push(clip(ClipId(10), PatternId(99), 0, 10));
    assert!(matches!(
        fails(Edit::AddTrack { index: 0, track: with_bad_clip }),
        EditError::Invalid(m) if m.contains("missing pattern")
    ));
    let mut with_bad_send = track(TrackId(20), Slot(5), PatchId(1));
    with_bad_send.strip.sends.push(SendModel {
        to: ReturnId(99),
        ..SendModel::default()
    });
    assert!(matches!(
        fails(Edit::AddTrack { index: 0, track: with_bad_send }),
        EditError::Invalid(m) if m.contains("missing return")
    ));
    assert!(matches!(
        fails(Edit::RemoveTrack { id: TrackId(99) }),
        EditError::Missing(_)
    ));
    assert!(matches!(
        fails(Edit::MoveTrack { from: 0, to: 2 }),
        EditError::Invalid(_)
    ));
    assert!(matches!(
        fails(Edit::SetTrackProps {
            id: TrackId(5),
            name: String::new(),
            color: 0,
            instrument: InstrumentRef::Synth(PatchId(99)),
            armed: false,
        }),
        EditError::Missing(_)
    ));
}

#[test]
fn track_limit_and_free_slot() {
    let mut p = Project::default();
    p.patches.push(PatchSpec {
        id: PatchId(1),
        ..PatchSpec::default()
    });
    for i in 0..MAX_TRACKS {
        let slot = p.free_slot().expect("a slot is free");
        assert_eq!(usize::from(slot.0), i);
        p.apply(Edit::AddTrack {
            index: i,
            track: Track {
                id: TrackId(10 + i as u32),
                instrument: InstrumentRef::Synth(PatchId(1)),
                slot,
                ..Track::default()
            },
        })
        .unwrap();
    }
    assert_eq!(p.free_slot(), None);
    let before = p.clone();
    let err = p
        .apply(Edit::AddTrack {
            index: 0,
            track: track(TrackId(999), Slot(0), PatchId(1)),
        })
        .unwrap_err();
    assert!(matches!(err, EditError::Invalid(_)));
    assert_eq!(p, before);
}

#[test]
fn strip_and_sidechain_rules() {
    let strip_with_send = StripModel {
        fader_db: -6.0,
        sends: vec![SendModel {
            to: ReturnId(7),
            level_db: -12.0,
            pre_fader: true,
        }],
        ..StripModel::default()
    };
    let d = round_trip(Edit::SetStrip {
        track: TrackId(5),
        strip: strip_with_send,
    });
    assert!(d.mixer && d.tracks.is_empty());
    assert!(matches!(
        fails(Edit::SetStrip {
            track: TrackId(5),
            strip: StripModel {
                sends: vec![SendModel { to: ReturnId(99), ..SendModel::default() }],
                ..StripModel::default()
            },
        }),
        EditError::Invalid(m) if m.contains("missing return")
    ));
    // A sidechain source cannot be removed while another strip listens to it.
    let mut p = base();
    p.apply(Edit::SetStrip {
        track: TrackId(6),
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
    .unwrap();
    let before = p.clone();
    assert!(matches!(
        p.apply(Edit::RemoveTrack { id: TrackId(5) }),
        Err(EditError::InUse(m)) if m.contains("T6")
    ));
    assert_eq!(p, before);
    // The listener itself can go.
    p.apply(Edit::RemoveTrack { id: TrackId(6) }).unwrap();
}

#[test]
fn strip_numbers_are_clamped() {
    let mut p = base();
    p.apply(Edit::SetStrip {
        track: TrackId(5),
        strip: StripModel {
            pan: 5.0,
            fader_db: f32::NAN,
            trim_db: -999.0,
            ..StripModel::default()
        },
    })
    .unwrap();
    let s = &p.tracks[0].strip;
    assert_eq!((s.pan, s.fader_db, s.trim_db), (1.0, 0.0, -60.0));
}

#[test]
fn patch_edits() {
    let d = round_trip(Edit::AddPatch {
        patch: PatchSpec {
            id: PatchId(30),
            ..PatchSpec::default()
        },
    });
    assert_eq!(d.patches, BTreeSet::from([PatchId(30)]));
    let mut renamed = base().patches[0].clone();
    renamed.name = "Changed".into();
    let d = round_trip(Edit::SetPatch { patch: renamed });
    assert_eq!(d.patches, BTreeSet::from([PatchId(1)]));
    assert!(d.tracks.is_empty());
    // Patch 2 is used by track 6; add one nobody uses to remove.
    let mut p = base();
    p.apply(Edit::AddPatch {
        patch: PatchSpec {
            id: PatchId(30),
            ..PatchSpec::default()
        },
    })
    .unwrap();
    p.apply(Edit::RemovePatch { id: PatchId(30) }).unwrap();
    assert!(matches!(
        fails(Edit::RemovePatch { id: PatchId(1) }),
        EditError::InUse(m) if m.contains("T5")
    ));
    assert!(matches!(
        fails(Edit::AddPatch {
            patch: PatchSpec {
                id: PatchId(1),
                ..PatchSpec::default()
            }
        }),
        EditError::Duplicate(_)
    ));
    assert!(matches!(
        fails(Edit::SetPatch {
            patch: PatchSpec {
                id: PatchId(99),
                ..PatchSpec::default()
            }
        }),
        EditError::Missing(_)
    ));
}

fn wild_patch(id: PatchId) -> PatchSpec {
    let mut patch = PatchSpec {
        id,
        ..PatchSpec::default()
    };
    patch.filter.cutoff_hz = 1e9;
    patch.amp_env.sustain = 5.0;
    patch
}

fn clamped(id: PatchId) -> PatchSpec {
    let mut patch = wild_patch(id);
    patch.clamp_params();
    assert_ne!(patch, wild_patch(id), "the fixture is out of range");
    patch
}

#[test]
fn add_patch_and_set_patch_clamp_out_of_range_values() {
    let mut p = base();
    p.apply(Edit::AddPatch {
        patch: wild_patch(PatchId(30)),
    })
    .unwrap();
    let stored = p.patches.iter().find(|x| x.id == PatchId(30)).unwrap();
    assert_eq!(*stored, clamped(PatchId(30)));

    let before = p.clone();
    let (inverse, _) = p
        .apply(Edit::SetPatch {
            patch: wild_patch(PatchId(1)),
        })
        .unwrap();
    assert_eq!(p.patches[0], clamped(PatchId(1)));
    p.apply(inverse).unwrap();
    assert_eq!(p, before, "undo restores the earlier patch exactly");
}

#[test]
fn clamp_params_is_a_bit_identical_no_op_on_every_factory_preset() {
    for preset in project::patch::presets::factory() {
        let mut clamped = preset.clone();
        clamped.clamp_params();
        for row in PATCH_PARAMS {
            assert_eq!(
                preset.get_param(row.id).map(f32::to_bits),
                clamped.get_param(row.id).map(f32::to_bits),
                "{} / {}",
                preset.name,
                row.name
            );
        }
        assert_eq!(preset, clamped, "{}", preset.name);
    }
}

#[test]
fn timing_loop_meta_and_mixer() {
    let tempo = vec![
        TempoPoint {
            tick: 0,
            bpm: 100.0,
        },
        TempoPoint {
            tick: 3840,
            bpm: 140.0,
        },
    ];
    assert!(round_trip(Edit::SetTempo { tempo }).all_tracks);
    assert!(round_trip(Edit::SetTimeSignature { sig: (3, 4) }).all_tracks);
    let d = round_trip(Edit::SetLoop {
        region: Some(LoopRegion {
            start: 0,
            end: 3840,
        }),
    });
    assert!(d.loop_region && !d.all_tracks);
    let d = round_trip(Edit::SetMeta {
        meta: Meta {
            title: "x".into(),
            ..Meta::default()
        },
    });
    assert!(d.is_empty());
    let mixer = MixerModel {
        returns: vec![ReturnModel {
            id: ReturnId(7),
            name: "Verb".into(),
            ..ReturnModel::default()
        }],
        ..MixerModel::default()
    };
    // Same content is a no-op, so change the pan law instead.
    let mixer = MixerModel {
        pan_law: project::model::PanLaw::Zero,
        ..mixer
    };
    assert!(round_trip(Edit::SetMixer { mixer }).mixer);
}

#[test]
fn timing_and_loop_errors() {
    for tempo in [
        vec![],
        vec![TempoPoint {
            tick: 5,
            bpm: 120.0,
        }],
        vec![
            TempoPoint {
                tick: 0,
                bpm: 120.0,
            },
            TempoPoint { tick: 0, bpm: 90.0 },
        ],
    ] {
        assert!(matches!(
            fails(Edit::SetTempo { tempo }),
            EditError::Invalid(_)
        ));
    }
    for sig in [(0, 4), (4, 3), (33, 4), (4, 64)] {
        assert!(matches!(
            fails(Edit::SetTimeSignature { sig }),
            EditError::Invalid(_)
        ));
    }
    assert!(matches!(
        fails(Edit::SetLoop {
            region: Some(LoopRegion {
                start: 100,
                end: 100
            })
        }),
        EditError::Invalid(_)
    ));
}

#[test]
fn set_tempo_clamps_bpm_like_load() {
    let mut p = base();
    p.apply(Edit::SetTempo {
        tempo: vec![TempoPoint {
            tick: 0,
            bpm: 5000.0,
        }],
    })
    .unwrap();
    assert_eq!(p.timing.tempo[0].bpm, 999.0);
}

#[test]
fn mixer_edit_cannot_orphan_sends_or_duplicate_returns() {
    let mut p = base();
    p.apply(Edit::SetStrip {
        track: TrackId(5),
        strip: StripModel {
            sends: vec![SendModel {
                to: ReturnId(7),
                ..SendModel::default()
            }],
            ..StripModel::default()
        },
    })
    .unwrap();
    let before = p.clone();
    assert!(matches!(
        p.apply(Edit::SetMixer { mixer: MixerModel::default() }),
        Err(EditError::Invalid(m)) if m.contains("missing return")
    ));
    let dup = ReturnModel {
        id: ReturnId(7),
        name: "Verb".into(),
        ..ReturnModel::default()
    };
    assert!(matches!(
        p.apply(Edit::SetMixer {
            mixer: MixerModel { returns: vec![dup.clone(), dup], ..MixerModel::default() }
        }),
        Err(EditError::Invalid(m)) if m.contains("duplicate return")
    ));
    assert_eq!(p, before);
}

#[test]
fn group_applies_in_order_and_inverts_in_reverse() {
    let mut p = base();
    let before = p.clone();
    let (inverse, dirty) = p
        .apply(Edit::Group(vec![
            Edit::AddPattern {
                pattern: Pattern {
                    id: PatternId(20),
                    ..Pattern::default()
                },
            },
            // Depends on the previous one.
            Edit::AddClip {
                track: TrackId(6),
                clip: clip(ClipId(10), PatternId(20), 0, 480),
            },
            Edit::SetTempo {
                tempo: vec![TempoPoint { tick: 0, bpm: 90.0 }],
            },
        ]))
        .unwrap();
    assert_eq!(dirty.tracks, set(&[TrackId(6)]));
    assert!(dirty.all_tracks);
    let Edit::Group(inv) = &inverse else {
        panic!("inverse of a group is a group")
    };
    assert!(matches!(inv[0], Edit::SetTempo { .. }));
    assert!(matches!(inv[2], Edit::RemovePattern { .. }));
    p.apply(inverse).unwrap();
    assert_eq!(p, before);
}

#[test]
fn failed_group_rolls_back() {
    let mut p = base();
    let before = p.clone();
    let err = p
        .apply(Edit::Group(vec![
            Edit::AddNote {
                pattern: PatternId(3),
                note: note(NoteId(10), 0, 60),
            },
            Edit::RemoveTrack { id: TrackId(5) },
            Edit::SetTempo {
                tempo: vec![TempoPoint { tick: 0, bpm: 90.0 }],
            },
            Edit::RemoveTrack { id: TrackId(5) }, // already gone
        ]))
        .unwrap_err();
    assert!(matches!(err, EditError::Missing(_)));
    assert_eq!(p, before);
    assert_eq!(p.tracks[0].slot, Slot(0));
    // The empty group is a valid no-op.
    let (inv, d) = p.apply(Edit::Group(vec![])).unwrap();
    assert_eq!(inv, Edit::Group(vec![]));
    assert!(d.is_empty());
}

#[test]
fn explicit_ids_move_the_counters() {
    let mut p = base();
    p.apply(Edit::AddPattern {
        pattern: Pattern {
            id: PatternId(500),
            ..Pattern::default()
        },
    })
    .unwrap();
    assert_eq!(p.alloc_id(), 501);
    p.apply(Edit::AddNote {
        pattern: PatternId(500),
        note: note(NoteId(900), 0, 60),
    })
    .unwrap();
    assert_eq!(p.alloc_session_id(), 901);
}

fn cutoff() -> PatchParamId {
    PatchParamId(synth::FILTER_CUTOFF_HZ)
}

#[test]
fn glide_edit_and_undo_restore_the_exact_bits() {
    let mut p = base();
    p.patches[0].glide_ms = 1_000.000_06;
    let before = p.clone();
    let glide = PatchParamId(synth::GLIDE_S);
    for value in [0.0, 80.0, 1234.5, 10_000.0] {
        let (inverse, _) = p
            .apply(Edit::SetPatchParam {
                patch: PatchId(1),
                id: glide,
                value,
            })
            .unwrap();
        assert_eq!(p.patches[0].glide_ms, value);
        p.apply(inverse).unwrap();
        assert_eq!(
            p.patches[0].glide_ms.to_bits(),
            before.patches[0].glide_ms.to_bits()
        );
        assert_eq!(p, before);
    }
}

#[test]
fn set_patch_param_inverse_restores_exact_value() {
    for d in PATCH_PARAMS {
        for value in [d.min, d.max, d.default, (d.min + d.max) / 3.0] {
            let mut p = base();
            let before = p.clone();
            let (inverse, _) = p
                .apply(Edit::SetPatchParam {
                    patch: PatchId(1),
                    id: d.id,
                    value,
                })
                .unwrap_or_else(|e| panic!("{}: {e}", d.name));
            assert_eq!(
                inverse,
                Edit::SetPatchParam {
                    patch: PatchId(1),
                    id: d.id,
                    value: before.patches[0].get_param(d.id).unwrap(),
                }
            );
            p.apply(inverse).unwrap();
            assert_eq!(p, before, "{} -> {value}", d.name);
        }
    }
    // The value is clamped; the inverse is the old one, also when nothing moves.
    let mut p = base();
    let (inverse, _) = p
        .apply(Edit::SetPatchParam {
            patch: PatchId(1),
            id: cutoff(),
            value: 1.0e9,
        })
        .unwrap();
    assert_eq!(p.patches[0].filter.cutoff_hz, 20_000.0);
    let (same, _) = p
        .apply(Edit::SetPatchParam {
            patch: PatchId(1),
            id: cutoff(),
            value: 2.0e9,
        })
        .unwrap();
    assert_eq!(
        same,
        Edit::SetPatchParam {
            patch: PatchId(1),
            id: cutoff(),
            value: 20_000.0
        }
    );
    p.apply(inverse).unwrap();
    assert_eq!(p.patches[0].filter.cutoff_hz, 2000.0);
}

#[test]
fn set_patch_param_marks_op_not_patches() {
    let d = round_trip(Edit::SetPatchParam {
        patch: PatchId(1),
        id: cutoff(),
        value: 500.0,
    });
    assert!(d.patches.is_empty() && d.tracks.is_empty() && !d.track_list && !d.all_tracks);
    assert!(d.mixer);
    assert_eq!(
        d.mixer_ops,
        vec![MixerOp::PatchParam {
            patch: PatchId(1),
            id: cutoff(),
            value: 500.0
        }]
    );
    // The op carries the stored (clamped) value.
    let mut p = base();
    let (_, d) = p
        .apply(Edit::SetPatchParam {
            patch: PatchId(2),
            id: cutoff(),
            value: 5.0,
        })
        .unwrap();
    assert!(matches!(d.mixer_ops[..], [MixerOp::PatchParam { value, .. }] if value == 20.0));
    // In a group the op sits next to the structural patch mark, in order.
    let mut renamed = base().patches[0].clone();
    renamed.name = "Changed".into();
    let d = round_trip(Edit::Group(vec![
        Edit::SetPatchParam {
            patch: PatchId(1),
            id: cutoff(),
            value: 500.0,
        },
        Edit::SetPatch { patch: renamed },
    ]));
    assert_eq!(d.patches, BTreeSet::from([PatchId(1)]));
    assert_eq!(d.mixer_ops.len(), 1);
}

#[test]
fn missing_oscillator_row_is_invalid() {
    let osc2_level = PatchParamId(synth::osc(2, synth::OSC_LEVEL));
    let mut p = base();
    p.patches[0].oscs.truncate(1);
    let before = p.clone();
    let err = p.apply(set_patch_param(1, osc2_level)).unwrap_err();
    assert!(matches!(err, EditError::Invalid(_)), "{err}");
    assert_eq!(p, before);
}

#[test]
fn unknown_patch_param_or_patch_is_rejected() {
    let unknown = fails(set_patch_param(1, PatchParamId(0x7777)));
    assert!(matches!(unknown, EditError::Invalid(_)), "{unknown}");
    let missing = fails(set_patch_param(99, cutoff()));
    assert!(matches!(missing, EditError::Missing(_)), "{missing}");
}

fn set_patch_param(patch: u32, id: PatchParamId) -> Edit {
    Edit::SetPatchParam {
        patch: PatchId(patch),
        id,
        value: 0.5,
    }
}
