//! Fixtures shared by the `edits*` and `properties*` test files.
#![allow(dead_code)]

pub mod fx;
pub mod lanes;

use std::collections::BTreeSet;

use project::compile::Score;
use project::dirty::MixerOp;
pub use project::ids::{
    ClipId, KitId, NoteId, PatchId, PatternId, ReturnId, Slot, StripId, TrackId,
};
use project::model::{
    Clip, EffectKind, InsertModel, InstrumentRef, Note, Pattern, Project, ReturnModel, SendModel,
    SidechainModel, Track,
};
use project::patch::PatchSpec;
use project::{Edit, EditError};

pub fn note(id: NoteId, start: i64, pitch: u8) -> Note {
    Note {
        id,
        start,
        length: 240,
        pitch,
        velocity: 100,
    }
}

pub fn clip(id: ClipId, pattern: PatternId, start: i64, length: i64) -> Clip {
    Clip {
        id,
        pattern,
        start,
        length,
        ..Clip::default()
    }
}

pub fn track(id: TrackId, slot: Slot, patch: PatchId) -> Track {
    Track {
        id,
        name: format!("T{}", id.0),
        instrument: InstrumentRef::Synth(patch),
        slot,
        ..Track::default()
    }
}

/// Patch 1 and 2, patterns 3 and 4, tracks 5 and 6 (slots 0 and 1), return 7.
/// Pattern 3 holds two notes (ids 1, 2); track 5 has a clip (id 3) of it.
pub fn base() -> Project {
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
        notes: vec![note(NoteId(1), 0, 60), note(NoteId(2), 480, 64)],
        ..Pattern::default()
    });
    p.patterns.push(Pattern {
        id: PatternId(4),
        name: "Other".into(),
        length: 1920,
        ..Pattern::default()
    });
    let mut t5 = track(TrackId(5), Slot(0), PatchId(1));
    t5.clips.push(clip(ClipId(3), PatternId(3), 0, 3840));
    p.tracks.push(t5);
    p.tracks.push(track(TrackId(6), Slot(1), PatchId(2)));
    p.mixer.returns.push(ReturnModel {
        id: ReturnId(7),
        name: "Verb".into(),
        ..ReturnModel::default()
    });
    p.next_id = 8;
    p.next_session_id = 4;
    p
}

pub fn set(ids: &[TrackId]) -> BTreeSet<TrackId> {
    ids.iter().copied().collect()
}

pub fn fails(edit: Edit) -> EditError {
    let mut p = base();
    let before = p.clone();
    let e = p.apply(edit).expect_err("must fail");
    assert_eq!(p, before, "a failed edit must change nothing");
    assert!(!e.to_string().is_empty());
    e
}

pub const T5: StripId = StripId::Track(TrackId(5));
pub const T6: StripId = StripId::Track(TrackId(6));
pub const R7: StripId = StripId::Return(ReturnId(7));

pub fn insert(kind: EffectKind) -> InsertModel {
    InsertModel {
        kind,
        ..InsertModel::default()
    }
}

pub fn keyed(source: TrackId) -> InsertModel {
    InsertModel {
        kind: EffectKind::Compressor,
        sidechain: Some(SidechainModel {
            track: source,
            ..SidechainModel::default()
        }),
        ..InsertModel::default()
    }
}

/// `AddSend`, `RemoveSend` or (any other `kind`) `SetSend` on `target`.
pub fn send_edit_on(kind: u8, target: StripId, index: usize, send: SendModel) -> Edit {
    match kind {
        0 => Edit::AddSend {
            target,
            index,
            send,
        },
        1 => Edit::RemoveSend { target, index },
        _ => Edit::SetSend {
            target,
            index,
            send,
        },
    }
}

pub fn send_to(to: ReturnId, level_db: f32) -> SendModel {
    SendModel {
        to,
        level_db,
        pre_fader: false,
    }
}

/// Round-trips `edit` on `base()` after `setup` and returns its ops.
pub fn ops_of(setup: &[Edit], edit: Edit) -> Vec<MixerOp> {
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

pub fn add_insert(target: StripId, index: usize, insert: InsertModel) -> Edit {
    Edit::AddInsert {
        target,
        index,
        insert,
    }
}

pub fn fails_on(p: &mut Project, edit: Edit) -> EditError {
    let before = p.clone();
    let e = p.apply(edit).expect_err("must fail");
    assert_eq!(*p, before, "a failed edit must change nothing");
    e
}

/// A small valid starting project.
pub fn scaffold() -> Project {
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

pub fn slots(p: &Project) -> Vec<(TrackId, Slot)> {
    p.tracks.iter().map(|t| (t.id, t.slot)).collect()
}

pub fn same_score(a: &Score, b: &Score) -> bool {
    a.tracks == b.tracks
        && a.tempo == b.tempo
        && a.loop_region == b.loop_region
        && a.song_end == b.song_end
}

/// Patches 1 (three oscillators), 2 (one oscillator) and 3 (three), tracks
/// on patches 1 and 3.
pub fn patch_scaffold() -> Project {
    let mut p = Project::default();
    for (id, oscs) in [(1, 3), (2, 1), (3, 3)] {
        let mut patch = PatchSpec {
            id: PatchId(id),
            name: format!("P{id}"),
            ..PatchSpec::default()
        };
        patch.oscs.truncate(oscs);
        p.apply(Edit::AddPatch { patch }).expect("patch added");
    }
    for (id, slot, patch) in [(10, 0, 1), (11, 1, 3)] {
        p.apply(Edit::AddTrack {
            index: p.tracks.len(),
            track: Track {
                id: TrackId(id),
                slot: Slot(slot),
                instrument: InstrumentRef::Synth(PatchId(patch)),
                ..Track::default()
            },
        })
        .expect("track added");
    }
    p.next_id = 100;
    p
}

/// `SetPadChoke` of `group` on a pad picked by `kit` and `pad`; one `miss` in
/// seven names a note that no pad has.
pub fn choke_edit(p: &Project, (kit, pad, miss): (u32, u32, u32), group: u8) -> Edit {
    let at = |i: u32, len: usize| i as usize % len.max(1);
    let kit = p.drum_kits.get(at(kit, p.drum_kits.len()));
    let pad = kit.and_then(|k| k.pads.get(at(pad, k.pads.len())));
    Edit::SetPadChoke {
        kit: kit.map_or(KitId(9999), |k| k.id),
        note: match pad {
            Some(pad) if !miss.is_multiple_of(7) => pad.note,
            _ => 200,
        },
        choke: group,
    }
}

/// Kits sorted by id and pads by note (one per note), ids below `next_id`, and
/// every reference to a patch or kit resolves.
pub fn check_kit_invariants(p: &Project) {
    assert!(p.drum_kits.windows(2).all(|w| w[0].id < w[1].id));
    for kit in &p.drum_kits {
        assert!(kit.id.0 < p.next_id, "kit id {} not passed", kit.id.0);
        assert!((1..=16).contains(&kit.pads.len()));
        assert!(kit.pads.windows(2).all(|w| w[0].note < w[1].note));
        assert!(kit.pads.iter().all(|pad| p.patch(pad.patch()).is_some()));
        assert!(
            kit.pads
                .iter()
                .all(|pad| pad.choke <= project::model::MAX_CHOKE)
        );
    }
    for t in &p.tracks {
        match t.instrument {
            InstrumentRef::Synth(id) => assert!(p.patch(id).is_some()),
            InstrumentRef::DrumKit(id) => assert!(p.kit(id).is_some()),
        }
    }
}
