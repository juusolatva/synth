//! Edit semantics, `Dirty` per variant, group rollback and `History`.

use std::collections::BTreeSet;

use project::dirty::{MixerOp, StripFlag, StripParam};
use project::ids::{
    ClipId, MAX_INSERTS, MAX_RETURNS, MAX_TRACKS, NoteId, PatchId, PatternId, ReturnId, Slot,
    StripId, TrackId,
};
use project::model::{
    Clip, EffectKind, InsertModel, InstrumentRef, LimiterModel, LoopRegion, Meta, MixerModel, Note,
    Output, PanLaw, Pattern, Project, ReturnModel, SendModel, SidechainModel, StripModel,
    TempoPoint, Track,
};
use project::patch::PatchSpec;
use project::{Dirty, Edit, EditError, History};

fn note(id: u64, start: i64, pitch: u8) -> Note {
    Note {
        id: NoteId(id),
        start,
        length: 240,
        pitch,
        velocity: 100,
    }
}

fn clip(id: u64, pattern: u32, start: i64, length: i64) -> Clip {
    Clip {
        id: ClipId(id),
        pattern: PatternId(pattern),
        start,
        length,
        ..Clip::default()
    }
}

fn track(id: u32, slot: u8, patch: u32) -> Track {
    Track {
        id: TrackId(id),
        name: format!("T{id}"),
        instrument: InstrumentRef::Synth(PatchId(patch)),
        slot: Slot(slot),
        ..Track::default()
    }
}

/// Patch 1 and 2, patterns 3 and 4, tracks 5 and 6 (slots 0 and 1), return 7.
/// Pattern 3 holds two notes (ids 1, 2); track 5 has a clip (id 3) of it.
fn base() -> Project {
    let mut p = Project::default();
    for (id, name) in [(1, "A"), (2, "B")] {
        p.patches.push(PatchSpec {
            id: PatchId(id),
            name: name.into(),
            ..PatchSpec::default()
        });
    }
    p.patterns.push(Pattern {
        id: PatternId(3),
        name: "Hook".into(),
        length: 3840,
        notes: vec![note(1, 0, 60), note(2, 480, 64)],
        ..Pattern::default()
    });
    p.patterns.push(Pattern {
        id: PatternId(4),
        name: "Other".into(),
        length: 1920,
        ..Pattern::default()
    });
    let mut t5 = track(5, 0, 1);
    t5.clips.push(clip(3, 3, 0, 3840));
    p.tracks.push(t5);
    p.tracks.push(track(6, 1, 2));
    p.mixer.returns.push(ReturnModel {
        id: ReturnId(7),
        name: "Verb".into(),
        ..ReturnModel::default()
    });
    p.next_id = 8;
    p.next_session_id = 4;
    p
}

fn set(ids: &[u32]) -> BTreeSet<TrackId> {
    ids.iter().map(|i| TrackId(*i)).collect()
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

fn fails(edit: Edit) -> EditError {
    let mut p = base();
    let before = p.clone();
    let e = p.apply(edit).expect_err("must fail");
    assert_eq!(p, before, "a failed edit must change nothing");
    assert!(!e.to_string().is_empty());
    e
}

#[test]
fn note_edits_dirty_the_tracks_using_the_pattern() {
    let d = round_trip(Edit::AddNote {
        pattern: PatternId(3),
        note: note(10, 240, 62),
    });
    assert_eq!(d.tracks, set(&[5]));
    assert!(!d.all_tracks && !d.track_list);
    let d = round_trip(Edit::RemoveNote {
        pattern: PatternId(3),
        id: NoteId(1),
    });
    assert_eq!(d.tracks, set(&[5]));
    let d = round_trip(Edit::SetNote {
        pattern: PatternId(3),
        note: note(1, 1000, 70),
    });
    assert_eq!(d.tracks, set(&[5]));
    // An unused pattern dirties nothing.
    let d = round_trip(Edit::AddNote {
        pattern: PatternId(4),
        note: note(10, 0, 60),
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
        note: note(1, 900, 60),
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
            note: note(10, 0, 60)
        }),
        EditError::Missing(_)
    ));
    assert!(matches!(
        fails(Edit::AddNote {
            pattern: PatternId(3),
            note: note(1, 0, 60)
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
            note: note(99, 0, 60)
        }),
        EditError::Missing(_)
    ));
}

#[test]
fn clip_edits() {
    let d = round_trip(Edit::AddClip {
        track: TrackId(5),
        clip: clip(10, 4, 3840, 1920),
    });
    assert_eq!(d.tracks, set(&[5]));
    round_trip(Edit::RemoveClip {
        track: TrackId(5),
        id: ClipId(3),
    });
    round_trip(Edit::SetClip {
        track: TrackId(5),
        clip: clip(3, 4, 480, 960),
    });
    // Touching clips are fine.
    let mut p = base();
    p.apply(Edit::AddClip {
        track: TrackId(5),
        clip: clip(10, 4, 3840, 960),
    })
    .unwrap();
    // Clips stay sorted by start.
    p.apply(Edit::SetClip {
        track: TrackId(5),
        clip: clip(3, 3, 5000, 100),
    })
    .unwrap();
    let ids: Vec<u64> = p.tracks[0].clips.iter().map(|c| c.id.0).collect();
    assert_eq!(ids, vec![10, 3]);
}

#[test]
fn clip_errors() {
    assert!(matches!(
        fails(Edit::AddClip { track: TrackId(5), clip: clip(10, 4, 3000, 1000) }),
        EditError::Invalid(m) if m.contains("T5") && m.contains("overlap")
    ));
    assert!(matches!(
        fails(Edit::AddClip {
            track: TrackId(5),
            clip: clip(10, 99, 5000, 10)
        }),
        EditError::Missing(_)
    ));
    assert!(matches!(
        fails(Edit::AddClip {
            track: TrackId(99),
            clip: clip(10, 4, 5000, 10)
        }),
        EditError::Missing(_)
    ));
    assert!(matches!(
        fails(Edit::AddClip {
            track: TrackId(6),
            clip: clip(3, 4, 0, 10)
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
        clip: clip(3, 3, 100, 3840),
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
    assert_eq!(d.tracks, set(&[5]));
    let d = round_trip(Edit::AddPattern {
        pattern: Pattern {
            id: PatternId(20),
            notes: vec![note(10, 0, 60)],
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
                notes: vec![note(1, 0, 60)],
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
        track: track(20, 5, 1),
    });
    assert_eq!(d.tracks, set(&[20]));
    assert!(d.track_list);
    let d = round_trip(Edit::RemoveTrack { id: TrackId(5) });
    assert_eq!(d.tracks, set(&[5]));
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
    assert_eq!(d.tracks, set(&[5]));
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
            track: track(5, 9, 1)
        }),
        EditError::Duplicate(_)
    ));
    assert!(matches!(
        fails(Edit::AddTrack { index: 1, track: track(20, 1, 1) }),
        EditError::Duplicate(m) if m.contains("slot")
    ));
    assert!(matches!(
        fails(Edit::AddTrack {
            index: 1,
            track: track(20, 64, 1)
        }),
        EditError::Invalid(_)
    ));
    assert!(matches!(
        fails(Edit::AddTrack {
            index: 3,
            track: track(20, 5, 1)
        }),
        EditError::Invalid(_)
    ));
    assert!(matches!(
        fails(Edit::AddTrack {
            index: 0,
            track: track(20, 5, 99)
        }),
        EditError::Missing(_)
    ));
    let mut with_bad_clip = track(20, 5, 1);
    with_bad_clip.clips.push(clip(10, 99, 0, 10));
    assert!(matches!(
        fails(Edit::AddTrack { index: 0, track: with_bad_clip }),
        EditError::Invalid(m) if m.contains("missing pattern")
    ));
    let mut with_bad_send = track(20, 5, 1);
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
            track: track(999, 0, 1),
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
    // Bpm is clamped like on load.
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
                clip: clip(10, 20, 0, 480),
            },
            Edit::SetTempo {
                tempo: vec![TempoPoint { tick: 0, bpm: 90.0 }],
            },
        ]))
        .unwrap();
    assert_eq!(dirty.tracks, set(&[6]));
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
                note: note(10, 0, 60),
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
        note: note(900, 0, 60),
    })
    .unwrap();
    assert_eq!(p.alloc_session_id(), 901);
}

// ---- History ----

fn hist_edit(p: &mut Project, h: &mut History, label: &str, name: &str, key: Option<u64>, t: u64) {
    p.edit(
        h,
        label,
        Edit::SetTrackProps {
            id: TrackId(5),
            name: name.into(),
            color: 0,
            instrument: InstrumentRef::Synth(PatchId(1)),
            armed: false,
        },
        key,
        t,
    )
    .unwrap();
}

#[test]
fn history_undo_redo_and_labels() {
    let mut p = base();
    let mut h = History::new();
    assert!(!h.can_undo() && !h.can_redo());
    assert!(h.undo(&mut p).is_none() && h.redo(&mut p).is_none());
    hist_edit(&mut p, &mut h, "rename 1", "one", None, 0);
    hist_edit(&mut p, &mut h, "rename 2", "two", None, 10_000);
    assert_eq!(h.undo_label(), Some("rename 2"));
    let d = h.undo(&mut p).unwrap().unwrap();
    assert_eq!(d.tracks, set(&[5]));
    assert_eq!(p.tracks[0].name, "one");
    assert_eq!(
        (h.undo_label(), h.redo_label()),
        (Some("rename 1"), Some("rename 2"))
    );
    h.redo(&mut p).unwrap().unwrap();
    assert_eq!(p.tracks[0].name, "two");
    h.undo(&mut p).unwrap().unwrap();
    // A new edit clears redo.
    hist_edit(&mut p, &mut h, "rename 3", "three", None, 20_000);
    assert!(!h.can_redo());
    h.clear();
    assert!(!h.can_undo());
}

#[test]
fn failed_edit_is_not_recorded() {
    let mut p = base();
    let mut h = History::new();
    let r = p.edit(
        &mut h,
        "bad",
        Edit::RemoveTrack { id: TrackId(99) },
        None,
        0,
    );
    assert!(r.is_err());
    assert!(!h.can_undo());
}

#[test]
fn coalescing_merges_within_the_window_only() {
    let mut p = base();
    let before = p.clone();
    let mut h = History::new();
    // A drag: same key, each push 400 ms after the previous.
    for (i, n) in ["a", "b", "c", "d"].iter().enumerate() {
        hist_edit(&mut p, &mut h, "drag", n, Some(1), i as u64 * 400);
    }
    assert_eq!(h.undo_len(), 1);
    // Another key, and the same key after a pause, start new steps.
    hist_edit(&mut p, &mut h, "other", "e", Some(2), 1300);
    hist_edit(&mut p, &mut h, "drag", "f", Some(2), 1300 + 501);
    assert_eq!(h.undo_len(), 3);
    hist_edit(&mut p, &mut h, "no key", "g", None, 1900);
    hist_edit(&mut p, &mut h, "no key", "h", None, 1900);
    assert_eq!(h.undo_len(), 5);
    while h.undo(&mut p).is_some() {}
    assert_eq!(p, before);
    while h.redo(&mut p).is_some() {}
    assert_eq!(p.tracks[0].name, "h");
}

#[test]
fn coalescing_exactly_at_the_window_edge_merges() {
    let mut p = base();
    let mut h = History::new();
    hist_edit(&mut p, &mut h, "drag", "a", Some(1), 1000);
    hist_edit(&mut p, &mut h, "drag", "b", Some(1), 1500);
    assert_eq!(h.undo_len(), 1);
    hist_edit(&mut p, &mut h, "drag", "c", Some(1), 2001);
    assert_eq!(h.undo_len(), 2);
}

#[test]
fn history_is_limited_to_500_steps() {
    let mut p = base();
    let mut h = History::new();
    for i in 0..520u64 {
        hist_edit(&mut p, &mut h, "step", &format!("n{i}"), None, i);
    }
    assert_eq!(h.undo_len(), 500);
    let mut steps = 0;
    while h.undo(&mut p).is_some() {
        steps += 1;
    }
    assert_eq!(steps, 500);
    // The oldest 20 steps are gone: the name is the one before step 20.
    assert_eq!(p.tracks[0].name, "n19");
}

#[test]
fn undo_that_cannot_apply_keeps_the_history() {
    let mut p = base();
    let mut h = History::new();
    hist_edit(&mut p, &mut h, "rename", "x", None, 0);
    // Break the project behind the history's back.
    p.tracks.retain(|t| t.id != TrackId(5));
    let r = h.undo(&mut p).expect("an entry exists");
    assert!(r.is_err());
    assert!(h.can_undo() && !h.can_redo());
}

#[test]
fn load_sorts_patterns_patches_and_clips_like_edits_keep_them() {
    let mut p = base();
    p.patterns.reverse();
    p.patches.reverse();
    p.tracks[0].clips.push(clip(11, 4, 5000, 100));
    p.tracks[0].clips.push(clip(12, 4, 4000, 100));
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
    p.tracks.push(track(8, 2, 1));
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
    let mut t = track(20, 5, 1);
    t.clips = vec![clip(20, 3, 0, 100), clip(21, 3, 50, 100)];
    assert!(matches!(
        fails(Edit::AddTrack { index: 2, track: t }),
        EditError::Invalid(m) if m.contains("overlap")
    ));
    // Clip numbers are clamped.
    let mut t = track(20, 5, 1);
    t.clips = vec![Clip {
        offset: -1,
        ..clip(20, 3, -5, 0)
    }];
    let mut p = base();
    p.apply(Edit::AddTrack { index: 2, track: t }).unwrap();
    let c = &p.tracks[2].clips[0];
    assert_eq!((c.start, c.length, c.offset), (0, 1, 0));
    // A clip id used on another track, or twice in the new track, is a duplicate.
    let mut t = track(20, 5, 1);
    t.clips = vec![clip(3, 3, 0, 100)];
    assert!(matches!(
        fails(Edit::AddTrack { index: 2, track: t }),
        EditError::Duplicate(_)
    ));
    let mut t = track(20, 5, 1);
    t.clips = vec![clip(30, 3, 0, 100), clip(30, 3, 200, 100)];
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
                note(21, 500, 60),
                Note {
                    velocity: 0,
                    ..note(20, -1, 200)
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
        clip: clip(100, 3, 0, 100),
    })
    .unwrap();
    assert_eq!(p.alloc_session_id(), 101);
    // A pattern whose notes carry chosen ids (the pattern id itself is small).
    let mut p = base();
    p.apply(Edit::AddPattern {
        pattern: Pattern {
            id: PatternId(9),
            notes: vec![note(100, 0, 60)],
            ..Pattern::default()
        },
    })
    .unwrap();
    assert_eq!(p.alloc_session_id(), 101);
    // A track whose clips carry chosen ids (the track id itself is small).
    let mut p = base();
    let mut t = track(9, 5, 1);
    t.clips = vec![clip(100, 3, 0, 100)];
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
            clip: clip(3, 3, 100, 1000),
        })
        .unwrap();
    assert_eq!(d.tracks, set(&[5]));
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

#[test]
fn history_redo_of_a_coalesced_drag_lands_on_the_last_value() {
    let mut p = base();
    let mut h = History::new();
    hist_edit(&mut p, &mut h, "drag", "a", Some(1), 0);
    hist_edit(&mut p, &mut h, "drag", "b", Some(1), 100);
    hist_edit(&mut p, &mut h, "drag", "c", Some(1), 200);
    assert_eq!(h.undo_len(), 1);
    h.undo(&mut p).unwrap().unwrap();
    assert_eq!(p.tracks[0].name, "T5");
    h.redo(&mut p).unwrap().unwrap();
    assert_eq!(p.tracks[0].name, "c");
}

#[test]
fn history_clear_forgets_redo_too() {
    let mut p = base();
    let mut h = History::new();
    hist_edit(&mut p, &mut h, "one", "one", None, 0);
    hist_edit(&mut p, &mut h, "two", "two", None, 10_000);
    h.undo(&mut p).unwrap().unwrap();
    h.undo(&mut p).unwrap().unwrap();
    assert!(h.can_redo());
    h.clear();
    assert!(!h.can_redo() && !h.can_undo());
    assert_eq!(h.redo_label(), None);
}

#[test]
fn redo_label_is_the_most_recently_undone_step() {
    let mut p = base();
    let mut h = History::new();
    for (i, l) in ["s1", "s2", "s3"].iter().enumerate() {
        hist_edit(&mut p, &mut h, l, l, None, i as u64 * 10_000);
    }
    for _ in 0..3 {
        h.undo(&mut p).unwrap().unwrap();
    }
    // The oldest step was undone last, so it is redone first.
    assert_eq!(h.redo_label(), Some("s1"));
    h.redo(&mut p).unwrap().unwrap();
    assert_eq!(h.redo_label(), Some("s2"));
    h.redo(&mut p).unwrap().unwrap();
    assert_eq!(h.redo_label(), Some("s3"));
}

#[test]
fn redo_that_cannot_apply_keeps_the_entry() {
    let mut p = base();
    let mut h = History::new();
    hist_edit(&mut p, &mut h, "rename", "x", None, 0);
    h.undo(&mut p).unwrap().unwrap();
    p.tracks.retain(|t| t.id != TrackId(5));
    let r = h.redo(&mut p).expect("an entry exists");
    assert!(r.is_err());
    assert!(h.can_redo());
    assert_eq!(h.redo_label(), Some("rename"));
}

fn keyed_strip(source: u32) -> StripModel {
    StripModel {
        inserts: vec![InsertModel {
            kind: EffectKind::Compressor,
            sidechain: Some(SidechainModel {
                track: TrackId(source),
                ..SidechainModel::default()
            }),
            ..InsertModel::default()
        }],
        ..StripModel::default()
    }
}

#[test]
fn a_cycle_through_set_strip_is_rejected_and_the_project_unchanged() {
    let mut p = base();
    p.apply(Edit::SetStrip {
        track: TrackId(5),
        strip: keyed_strip(6),
    })
    .unwrap();
    let before = p.clone();
    let err = p
        .apply(Edit::SetStrip {
            track: TrackId(6),
            strip: keyed_strip(5),
        })
        .unwrap_err();
    assert!(matches!(err, EditError::Invalid(m) if m.contains("sidechain cycle")));
    assert_eq!(p, before);
}

#[test]
fn an_unkeyable_insert_through_set_mixer_is_rejected_and_the_project_unchanged() {
    let mut p = base();
    let mut mixer = p.mixer.clone();
    mixer.master.inserts.push(InsertModel {
        kind: EffectKind::Eq,
        sidechain: Some(SidechainModel::default()),
        ..InsertModel::default()
    });
    let before = p.clone();
    assert!(matches!(
        p.apply(Edit::SetMixer { mixer }),
        Err(EditError::Invalid(_))
    ));
    assert_eq!(p, before);
}

#[test]
fn set_mixer_keeps_slots_of_returns_that_stay() {
    let mut p = base();
    let mut mixer = p.mixer.clone();
    mixer.returns.insert(
        0,
        ReturnModel {
            id: ReturnId(42),
            name: "New".into(),
            ..ReturnModel::default()
        },
    );
    p.apply(Edit::SetMixer { mixer }).unwrap();
    let slots: Vec<(u32, u8)> = p.mixer.returns.iter().map(|r| (r.id.0, r.slot.0)).collect();
    assert_eq!(slots, [(42, 1), (7, 0)]);
}

// ---- mixer edits (M8) ----

const T5: StripId = StripId::Track(TrackId(5));
const T6: StripId = StripId::Track(TrackId(6));
const R7: StripId = StripId::Return(ReturnId(7));

fn insert(kind: EffectKind) -> InsertModel {
    InsertModel {
        kind,
        ..InsertModel::default()
    }
}

fn keyed(source: u32) -> InsertModel {
    InsertModel {
        kind: EffectKind::Compressor,
        sidechain: Some(SidechainModel {
            track: TrackId(source),
            ..SidechainModel::default()
        }),
        ..InsertModel::default()
    }
}

fn send_to(id: u32, level_db: f32) -> SendModel {
    SendModel {
        to: ReturnId(id),
        level_db,
        pre_fader: false,
    }
}

/// Round-trips `edit` on `base()` after `setup` and returns its ops.
fn ops_of(setup: &[Edit], edit: Edit) -> Vec<MixerOp> {
    let mut p = base();
    for e in setup {
        p.apply(e.clone()).expect("setup applies");
    }
    let before = p.clone();
    let (inverse, dirty) = p.apply(edit.clone()).expect("edit applies");
    assert!(dirty.mixer, "{edit:?} must set the mixer flag");
    assert_ne!(p, before, "{edit:?} changed nothing");
    p.apply(inverse).expect("inverse applies");
    assert_eq!(p, before);
    dirty.mixer_ops
}

fn add_insert(target: StripId, index: usize, insert: InsertModel) -> Edit {
    Edit::AddInsert {
        target,
        index,
        insert,
    }
}

#[test]
fn set_strip_param_clamps_and_reports_the_stored_value() {
    let param = |target, param, value| Edit::SetStripParam {
        target,
        param,
        value,
    };
    let fader = ops_of(&[], param(T5, StripParam::FaderDb, 40.0));
    let trim = ops_of(&[], param(R7, StripParam::TrimDb, -100.0));
    let pan = ops_of(&[], param(T6, StripParam::Pan, 0.25));
    let master = ops_of(&[], param(StripId::Master, StripParam::FaderDb, -3.0));
    let op = |target, param, value| MixerOp::Param {
        target,
        param,
        value,
    };
    assert_eq!(
        [fader, trim, pan, master],
        [
            vec![op(T5, StripParam::FaderDb, 6.0)],
            vec![op(R7, StripParam::TrimDb, -60.0)],
            vec![op(T6, StripParam::Pan, 0.25)],
            vec![op(StripId::Master, StripParam::FaderDb, -3.0)],
        ]
    );
}

#[test]
fn nan_param_takes_the_default() {
    let mut p = base();
    p.apply(Edit::SetStripParam {
        target: T5,
        param: StripParam::Pan,
        value: 0.5,
    })
    .unwrap();
    p.apply(Edit::SetStripParam {
        target: T5,
        param: StripParam::Pan,
        value: f32::NAN,
    })
    .unwrap();
    assert!(p.tracks[0].strip.pan.abs() < f32::EPSILON);
}

#[test]
fn master_rejects_trim_and_pan() {
    for param in [StripParam::TrimDb, StripParam::Pan] {
        let e = fails(Edit::SetStripParam {
            target: StripId::Master,
            param,
            value: 1.0,
        });
        assert!(matches!(e, EditError::Invalid(_)));
    }
    for flag in [StripFlag::Mute, StripFlag::Solo] {
        fails(Edit::SetStripFlag {
            target: StripId::Master,
            flag,
            value: true,
        });
    }
}

#[test]
fn missing_targets_are_reported() {
    let e = fails(Edit::SetStripParam {
        target: StripId::Track(TrackId(99)),
        param: StripParam::Pan,
        value: 0.0,
    });
    assert!(matches!(e, EditError::Missing(_)));
    let e = fails(Edit::SetStripFlag {
        target: StripId::Return(ReturnId(99)),
        flag: StripFlag::Mute,
        value: true,
    });
    assert!(matches!(e, EditError::Missing(_)));
}

#[test]
fn flags_and_solo_safe_emit_ops() {
    let flag = |target, flag| Edit::SetStripFlag {
        target,
        flag,
        value: true,
    };
    let mute = ops_of(&[], flag(T5, StripFlag::Mute));
    let solo = ops_of(&[], flag(R7, StripFlag::Solo));
    assert_eq!(
        [mute, solo],
        [
            vec![MixerOp::Flag {
                target: T5,
                flag: StripFlag::Mute,
                value: true
            }],
            vec![MixerOp::Flag {
                target: R7,
                flag: StripFlag::Solo,
                value: true
            }],
        ]
    );
}

#[test]
fn solo_safe_defaults_by_kind() {
    let solo_safe = |target, value| Edit::SetSoloSafe { target, value };
    // Clearing an unset value is no change, so start from an explicit one.
    let track_on = ops_of(&[], solo_safe(T5, Some(true)));
    let track_unset = ops_of(&[solo_safe(T5, Some(true))], solo_safe(T5, None));
    let ret_off = ops_of(&[], solo_safe(R7, Some(false)));
    let ret_unset = ops_of(&[solo_safe(R7, Some(false))], solo_safe(R7, None));
    let op = |target, value| vec![MixerOp::SoloSafe { target, value }];
    assert_eq!(
        [track_on, track_unset, ret_off, ret_unset],
        [op(T5, true), op(T5, false), op(R7, false), op(R7, true)]
    );
    fails(solo_safe(StripId::Master, Some(true)));
}

#[test]
fn set_output_changes_routing_only() {
    let ops = ops_of(
        &[],
        Edit::SetOutput {
            track: TrackId(5),
            output: Output::None,
        },
    );
    assert_eq!(ops, [MixerOp::Output { track: TrackId(5) }]);
}

#[test]
fn insert_edits_emit_ops_and_invert() {
    let added = ops_of(&[], add_insert(T5, 0, insert(EffectKind::Eq)));
    assert!(matches!(added[..], [MixerOp::InsertAdded { index: 0, .. }]));
    let setup = [
        add_insert(R7, 0, insert(EffectKind::Eq)),
        add_insert(R7, 1, insert(EffectKind::Filter)),
    ];
    let removed = ops_of(
        &setup,
        Edit::RemoveInsert {
            target: R7,
            index: 0,
        },
    );
    let moved = ops_of(
        &setup,
        Edit::MoveInsert {
            target: R7,
            from: 0,
            to: 1,
        },
    );
    assert_eq!(
        [removed, moved],
        [
            vec![MixerOp::InsertRemoved {
                target: R7,
                index: 0
            }],
            vec![MixerOp::InsertMoved {
                target: R7,
                from: 0,
                to: 1
            }],
        ]
    );
}

#[test]
fn master_takes_inserts() {
    let ops = ops_of(&[], add_insert(StripId::Master, 0, insert(EffectKind::Eq)));
    assert_eq!(ops.len(), 1);
}

#[test]
fn insert_param_bypass_and_sidechain_ops() {
    let setup = [add_insert(T5, 0, insert(EffectKind::Compressor))];
    let param = ops_of(
        &setup,
        Edit::SetInsertParam {
            target: T5,
            index: 0,
            key: "gain_db".into(),
            value: Some(3.0),
        },
    );
    let bypass = ops_of(
        &setup,
        Edit::SetInsertBypass {
            target: T5,
            index: 0,
            bypass: true,
        },
    );
    let sidechain = ops_of(
        &setup,
        Edit::SetInsertSidechain {
            target: T5,
            index: 0,
            sidechain: Some(SidechainModel {
                track: TrackId(6),
                ..SidechainModel::default()
            }),
        },
    );
    assert_eq!(
        [param, bypass, sidechain],
        [
            vec![MixerOp::InsertParam {
                target: T5,
                index: 0,
                kind: EffectKind::Compressor,
                key: "gain_db".into(),
                value: Some(3.0)
            }],
            vec![MixerOp::InsertBypass {
                target: T5,
                index: 0,
                value: true
            }],
            vec![MixerOp::InsertSidechain {
                target: T5,
                index: 0
            }],
        ]
    );
}

#[test]
fn insert_param_removal_restores_the_old_value() {
    let mut p = base();
    p.apply(add_insert(T5, 0, insert(EffectKind::Eq))).unwrap();
    let set = |value| Edit::SetInsertParam {
        target: T5,
        index: 0,
        key: "k".into(),
        value,
    };
    p.apply(set(Some(2.0))).unwrap();
    let (inverse, _) = p.apply(set(None)).unwrap();
    assert!(p.tracks[0].strip.inserts[0].params.is_empty());
    p.apply(inverse).unwrap();
    assert_eq!(p.tracks[0].strip.inserts[0].params["k"], 2.0);
    fails_on(
        &mut p,
        Edit::SetInsertParam {
            target: T5,
            index: 0,
            key: "k".into(),
            value: Some(f32::NAN),
        },
    );
}

fn fails_on(p: &mut Project, edit: Edit) -> EditError {
    let before = p.clone();
    let e = p.apply(edit).expect_err("must fail");
    assert_eq!(*p, before, "a failed edit must change nothing");
    e
}

#[test]
fn insert_index_errors() {
    let mut p = base();
    p.apply(add_insert(T5, 0, insert(EffectKind::Eq))).unwrap();
    let bad = [
        add_insert(T5, 2, insert(EffectKind::Eq)),
        Edit::RemoveInsert {
            target: T5,
            index: 1,
        },
        Edit::MoveInsert {
            target: T5,
            from: 0,
            to: 1,
        },
        Edit::SetInsertBypass {
            target: T5,
            index: 1,
            bypass: true,
        },
    ];
    for edit in bad {
        assert!(matches!(fails_on(&mut p, edit), EditError::Invalid(_)));
    }
}

#[test]
fn ninth_insert_and_ninth_return_rejected() {
    let mut p = base();
    for i in 0..MAX_INSERTS {
        p.apply(add_insert(T5, i, insert(EffectKind::Eq))).unwrap();
    }
    let e = fails_on(&mut p, add_insert(T5, MAX_INSERTS, insert(EffectKind::Eq)));
    assert!(matches!(e, EditError::Invalid(_)));
    for id in 8..8 + (MAX_RETURNS as u32 - 1) {
        let slot = p.free_return_slot().unwrap();
        p.apply(Edit::AddReturn {
            index: 0,
            ret: ReturnModel {
                id: ReturnId(id),
                slot,
                ..ReturnModel::default()
            },
        })
        .unwrap();
    }
    assert!(p.free_return_slot().is_none());
    let e = fails_on(
        &mut p,
        Edit::AddReturn {
            index: 0,
            ret: ReturnModel {
                id: ReturnId(99),
                slot: Slot(0),
                ..ReturnModel::default()
            },
        },
    );
    assert!(matches!(e, EditError::Invalid(_)));
}

#[test]
fn send_edits_emit_ops_with_the_return_slot() {
    let added = ops_of(
        &[],
        Edit::AddSend {
            track: TrackId(5),
            index: 0,
            send: send_to(7, -6.0),
        },
    );
    let setup = [Edit::AddSend {
        track: TrackId(5),
        index: 0,
        send: send_to(7, -6.0),
    }];
    let removed = ops_of(
        &setup,
        Edit::RemoveSend {
            track: TrackId(5),
            index: 0,
        },
    );
    let changed = ops_of(
        &setup,
        Edit::SetSend {
            track: TrackId(5),
            index: 0,
            send: send_to(7, 100.0),
        },
    );
    let op = |send| MixerOp::SendSet {
        track: TrackId(5),
        to: ReturnId(7),
        slot: Slot(0),
        send,
    };
    assert_eq!(
        [added, removed, changed],
        [
            vec![op(Some(send_to(7, -6.0)))],
            vec![op(None)],
            vec![op(Some(send_to(7, 6.0)))],
        ]
    );
}

#[test]
fn duplicate_send_to_same_return_rejected() {
    let mut p = base();
    let add = Edit::AddSend {
        track: TrackId(5),
        index: 0,
        send: send_to(7, 0.0),
    };
    p.apply(add.clone()).unwrap();
    assert!(matches!(fails_on(&mut p, add), EditError::Duplicate(_)));
}

#[test]
fn send_errors() {
    let mut p = base();
    p.apply(Edit::AddSend {
        track: TrackId(5),
        index: 0,
        send: send_to(7, 0.0),
    })
    .unwrap();
    let bad = [
        Edit::AddSend {
            track: TrackId(5),
            index: 0,
            send: send_to(99, 0.0),
        },
        Edit::AddSend {
            track: TrackId(6),
            index: 3,
            send: send_to(7, 0.0),
        },
        Edit::RemoveSend {
            track: TrackId(5),
            index: 1,
        },
        Edit::SetSend {
            track: TrackId(5),
            index: 0,
            send: send_to(99, 0.0),
        },
    ];
    for edit in bad {
        fails_on(&mut p, edit);
    }
}

#[test]
fn return_edits_emit_snapshots_and_slots() {
    let ret = ReturnModel {
        id: ReturnId(20),
        name: "Delay".into(),
        slot: Slot(3),
        ..ReturnModel::default()
    };
    let added = ops_of(
        &[],
        Edit::AddReturn {
            index: 0,
            ret: ret.clone(),
        },
    );
    let [MixerOp::ReturnAdded(snap)] = &added[..] else {
        panic!("expected ReturnAdded, got {added:?}");
    };
    assert_eq!(
        (snap.id, snap.slot, snap.instrument.is_none()),
        (StripId::Return(ReturnId(20)), Slot(3), true)
    );
    let removed = ops_of(&[], Edit::RemoveReturn { id: ReturnId(7) });
    assert_eq!(removed, [MixerOp::ReturnRemoved { slot: Slot(0) }]);
}

#[test]
fn return_inverse_restores_position_and_slot() {
    let mut p = base();
    let slot = p.free_return_slot().unwrap();
    p.apply(Edit::AddReturn {
        index: 0,
        ret: ReturnModel {
            id: ReturnId(30),
            slot,
            ..ReturnModel::default()
        },
    })
    .unwrap();
    let (inverse, _) = p.apply(Edit::RemoveReturn { id: ReturnId(7) }).unwrap();
    p.apply(inverse).unwrap();
    let got: Vec<(u32, u8)> = p.mixer.returns.iter().map(|r| (r.id.0, r.slot.0)).collect();
    assert_eq!(got, [(30, 1), (7, 0)]);
}

#[test]
fn remove_return_in_use_is_refused() {
    let mut p = base();
    p.apply(Edit::AddSend {
        track: TrackId(6),
        index: 0,
        send: send_to(7, 0.0),
    })
    .unwrap();
    let e = fails_on(&mut p, Edit::RemoveReturn { id: ReturnId(7) });
    assert!(matches!(e, EditError::InUse(_)));
}

#[test]
fn returns_reject_sends_and_key_only_output() {
    let mut p = base();
    let mut strip = StripModel {
        output: Output::None,
        ..StripModel::default()
    };
    let with_return = |strip: StripModel| Edit::AddReturn {
        index: 0,
        ret: ReturnModel {
            id: ReturnId(40),
            slot: Slot(1),
            strip,
            ..ReturnModel::default()
        },
    };
    p.apply(with_return(strip.clone())).unwrap();
    assert_eq!(p.mixer.returns[0].strip.output, Output::Master);
    p.apply(Edit::RemoveReturn { id: ReturnId(40) }).unwrap();
    strip.sends.push(send_to(7, 0.0));
    assert!(matches!(
        fails_on(&mut p, with_return(strip)),
        EditError::Invalid(_)
    ));
}

#[test]
fn return_slot_and_id_conflicts() {
    let mut p = base();
    let add = |id, slot| Edit::AddReturn {
        index: 0,
        ret: ReturnModel {
            id: ReturnId(id),
            slot: Slot(slot),
            ..ReturnModel::default()
        },
    };
    assert!(matches!(
        fails_on(&mut p, add(7, 1)),
        EditError::Duplicate(_)
    ));
    assert!(matches!(
        fails_on(&mut p, add(50, 0)),
        EditError::Duplicate(_)
    ));
    assert!(matches!(
        fails_on(&mut p, add(50, 8)),
        EditError::Invalid(_)
    ));
}

#[test]
fn return_name_has_no_op() {
    let mut p = base();
    let (inverse, dirty) = p
        .apply(Edit::SetReturnName {
            id: ReturnId(7),
            name: "Hall".into(),
        })
        .unwrap();
    assert!(dirty.mixer && dirty.mixer_ops.is_empty());
    assert_eq!(p.mixer.returns[0].name, "Hall");
    p.apply(inverse).unwrap();
    assert_eq!(p.mixer.returns[0].name, "Verb");
    assert!(matches!(
        fails_on(
            &mut p,
            Edit::SetReturnName {
                id: ReturnId(1),
                name: String::new()
            }
        ),
        EditError::Missing(_)
    ));
}

#[test]
fn pan_law_and_limiter() {
    let law = ops_of(
        &[],
        Edit::SetPanLaw {
            law: PanLaw::Minus6dB,
        },
    );
    let limiter = ops_of(
        &[],
        Edit::SetMasterLimiter {
            limiter: LimiterModel {
                ceiling_db: -50.0,
                release_ms: 10.0,
            },
        },
    );
    assert_eq!(
        [law, limiter],
        [
            vec![MixerOp::PanLaw(PanLaw::Minus6dB)],
            vec![MixerOp::Limiter(LimiterModel {
                ceiling_db: -24.0,
                release_ms: 10.0
            })],
        ]
    );
}

#[test]
fn set_insert_sidechain_cycle_is_rejected_and_project_unchanged() {
    let mut p = base();
    p.apply(add_insert(T5, 0, insert(EffectKind::Compressor)))
        .unwrap();
    p.apply(add_insert(T6, 0, keyed(5))).unwrap();
    let cycle = Edit::SetInsertSidechain {
        target: T5,
        index: 0,
        sidechain: Some(SidechainModel {
            track: TrackId(6),
            ..SidechainModel::default()
        }),
    };
    let e = fails_on(&mut p, cycle);
    assert!(e.to_string().contains("cycle"), "{e}");
    let own = Edit::SetInsertSidechain {
        target: T5,
        index: 0,
        sidechain: Some(SidechainModel {
            track: TrackId(5),
            ..SidechainModel::default()
        }),
    };
    assert!(matches!(fails_on(&mut p, own), EditError::Invalid(_)));
}

#[test]
fn keyed_insert_edits_need_an_accepting_kind_and_a_source() {
    let mut p = base();
    let mut eq = insert(EffectKind::Eq);
    eq.sidechain = keyed(6).sidechain;
    for bad in [eq, keyed(99)] {
        let e = fails_on(&mut p, add_insert(T5, 0, bad));
        assert!(matches!(e, EditError::Invalid(_)));
    }
    p.apply(add_insert(T5, 0, keyed(6))).unwrap();
}

#[test]
fn add_track_with_sidechain_to_missing_track_rejected() {
    let mut p = base();
    let mut t = track(9, 2, 1);
    t.strip.inserts.push(keyed(99));
    let e = fails_on(&mut p, Edit::AddTrack { index: 0, track: t });
    assert!(matches!(e, EditError::Invalid(_)));
}

#[test]
fn group_rolls_back_a_cycle() {
    let mut p = base();
    p.apply(add_insert(T5, 0, insert(EffectKind::Compressor)))
        .unwrap();
    p.apply(add_insert(T6, 0, keyed(5))).unwrap();
    let group = Edit::Group(vec![
        Edit::SetStripParam {
            target: T5,
            param: StripParam::Pan,
            value: 0.5,
        },
        Edit::SetInsertSidechain {
            target: T5,
            index: 0,
            sidechain: Some(SidechainModel {
                track: TrackId(6),
                ..SidechainModel::default()
            }),
        },
    ]);
    let e = fails_on(&mut p, group);
    assert!(e.to_string().contains("cycle"), "{e}");
}

#[test]
fn undo_of_remove_insert_restores_position_and_params() {
    let mut p = base();
    let mut eq = insert(EffectKind::Eq);
    eq.params.insert("hp_hz".into(), 150.0);
    eq.bypass = true;
    p.apply(add_insert(R7, 0, insert(EffectKind::Filter)))
        .unwrap();
    p.apply(add_insert(R7, 1, eq)).unwrap();
    p.apply(add_insert(R7, 2, insert(EffectKind::Drive)))
        .unwrap();
    let before = p.clone();
    let (inverse, _) = p
        .apply(Edit::RemoveInsert {
            target: R7,
            index: 1,
        })
        .unwrap();
    assert_eq!(p.mixer.returns[0].strip.inserts.len(), 2);
    let (_, dirty) = p.apply(inverse).unwrap();
    assert_eq!(p, before);
    assert!(matches!(
        dirty.mixer_ops[..],
        [MixerOp::InsertAdded { index: 1, .. }]
    ));
}

#[test]
fn existing_edits_emit_mixer_ops() {
    let mut p = base();
    let (inv, dirty) = p
        .apply(Edit::AddTrack {
            index: 2,
            track: track(9, 2, 1),
        })
        .unwrap();
    let [MixerOp::TrackAdded(snap)] = &dirty.mixer_ops[..] else {
        panic!("expected TrackAdded, got {:?}", dirty.mixer_ops);
    };
    assert_eq!(
        (snap.id, snap.slot, snap.return_slots.clone()),
        (T9, Slot(2), vec![(ReturnId(7), Slot(0))])
    );
    let (_, dirty) = p.apply(inv).unwrap();
    assert_eq!(dirty.mixer_ops, [MixerOp::TrackRemoved { slot: Slot(2) }]);
    let (_, dirty) = p
        .apply(Edit::SetTrackProps {
            id: TrackId(5),
            name: "A".into(),
            color: 0,
            instrument: InstrumentRef::Synth(PatchId(2)),
            armed: false,
        })
        .unwrap();
    let [MixerOp::InstrumentChanged { track, slot, patch }] = &dirty.mixer_ops[..] else {
        panic!("expected InstrumentChanged");
    };
    assert_eq!(
        (*track, *slot, patch.as_ref().map(|s| s.id)),
        (TrackId(5), Slot(0), Some(PatchId(2)))
    );
}

const T9: StripId = StripId::Track(TrackId(9));

#[test]
fn set_strip_and_set_mixer_emit_snapshots() {
    let mut p = base();
    let strip = StripModel {
        fader_db: -4.0,
        ..StripModel::default()
    };
    let (_, dirty) = p
        .apply(Edit::SetStrip {
            track: TrackId(6),
            strip,
        })
        .unwrap();
    let [MixerOp::ResyncStrip(snap)] = &dirty.mixer_ops[..] else {
        panic!("expected ResyncStrip");
    };
    assert_eq!((snap.id, snap.strip.fader_db), (T6, -4.0));
    let mut mixer = p.mixer.clone();
    mixer.pan_law = PanLaw::Zero;
    let (_, dirty) = p.apply(Edit::SetMixer { mixer }).unwrap();
    let [MixerOp::ResyncMixer(snap)] = &dirty.mixer_ops[..] else {
        panic!("expected ResyncMixer");
    };
    assert_eq!(
        (snap.pan_law, snap.tracks.len(), snap.returns.len()),
        (PanLaw::Zero, 2, 1)
    );
    assert_eq!(snap, &Box::new(p.mixer_snapshot()));
}

#[test]
fn group_ops_are_in_order() {
    let mut p = base();
    let (inverse, dirty) = p
        .apply(Edit::Group(vec![
            Edit::SetStripFlag {
                target: T5,
                flag: StripFlag::Mute,
                value: true,
            },
            Edit::SetPanLaw { law: PanLaw::Zero },
        ]))
        .unwrap();
    assert!(matches!(
        dirty.mixer_ops[..],
        [MixerOp::Flag { .. }, MixerOp::PanLaw(PanLaw::Zero)]
    ));
    let (_, undo) = p.apply(inverse).unwrap();
    assert!(matches!(
        undo.mixer_ops[..],
        [MixerOp::PanLaw(_), MixerOp::Flag { value: false, .. }]
    ));
}

#[test]
fn strips_and_mixer_respect_the_insert_limit() {
    let mut p = base();
    let strip = StripModel {
        inserts: vec![insert(EffectKind::Eq); MAX_INSERTS + 1],
        ..StripModel::default()
    };
    let e = fails_on(
        &mut p,
        Edit::SetStrip {
            track: TrackId(5),
            strip,
        },
    );
    assert!(matches!(e, EditError::Invalid(_)));
}
