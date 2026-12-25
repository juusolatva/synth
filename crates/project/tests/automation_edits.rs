//! `Edit::SetLane` and what the other edits do with automation lanes.

mod common;

use common::lanes::*;
use common::*;
use project::automation::{AutoLane, BYPASS_KEY, LaneTarget, MAX_LANE_POINTS, MAX_LANES_PER_TRACK};
use project::dirty::{MixerOp, StripParam};
use project::history::History;
use project::ids::synth;
use project::model::{EffectKind, InsertModel, MixerModel, Project, ReturnModel, StripModel};
use project::validate::MAX_TICK;
use project::{Edit, EditError};
use project::{ProjectError, project_from_ron, project_to_ron};

/// Applies `edit`, checks that its inverse restores the project and that it
/// can be applied again.
fn round_trip(p: &mut Project, edit: Edit) -> project::Dirty {
    let before = p.clone();
    let (inverse, dirty) = p.apply(edit.clone()).expect("edit applies");
    let after = p.clone();
    p.apply(inverse).expect("inverse applies");
    assert_eq!(*p, before, "{edit:?}");
    assert_eq!(slots(p), slots(&before));
    p.apply(edit).expect("edit applies again");
    assert_eq!(*p, after);
    dirty
}

fn lane_of(p: &Project, target: &LaneTarget) -> Option<AutoLane> {
    p.tracks[0].lane(target).cloned()
}

const T: TrackId = TrackId(5);

#[test]
fn a_lane_is_set_replaced_and_removed() {
    let mut p = base();
    let dirty = round_trip(&mut p, set_lane(T, fader(), lane(&[(0, 100.0)])));
    assert!(dirty.lanes && dirty.tracks == set(&[T]) && dirty.mixer_ops.is_empty());
    assert!(!dirty.mixer && dirty.affects_score());
    assert_eq!(lane_of(&p, &fader()).unwrap(), lane(&[(0, 6.0)]), "clamped");
    round_trip(
        &mut p,
        set_lane(T, fader(), lane(&[(0, -6.0), (960, f32::NAN)])),
    );
    assert_eq!(
        lane_of(&p, &fader()).unwrap(),
        lane(&[(0, -6.0), (960, 0.0)])
    );
    let remove = Edit::SetLane {
        track: T,
        target: fader(),
        lane: None,
    };
    assert!(round_trip(&mut p, remove).lanes);
    assert!(!p.tracks[0].has_lanes());
}

fn refused(p: &mut Project, target: LaneTarget, l: AutoLane) -> EditError {
    fails_on(p, set_lane(T, target, l))
}

#[test]
fn each_error_of_setting_a_lane() {
    let mut p = base();
    assert!(matches!(
        fails(set_lane(TrackId(99), fader(), lane(&[(0, 0.0)]))),
        EditError::Missing(_)
    ));
    let missing = refused(&mut p, of_insert(0, "mix"), lane(&[(0, 0.0)]));
    assert!(matches!(missing, EditError::Missing(_)));
    let long: Vec<(i64, f32)> = (0..=MAX_LANE_POINTS as i64).map(|i| (i, 0.0)).collect();
    let bad = [
        (sound(None, synth::VOICES), lane(&[(0, 1.0)])),
        (sound(None, 0x7777), lane(&[(0, 1.0)])),
        (fader(), lane(&[])),
        (fader(), lane(&[(960, 0.0), (960, 1.0)])),
        (fader(), lane(&[(960, 0.0), (0, 1.0)])),
        (fader(), lane(&[(-1, 0.0)])),
        (fader(), lane(&[(MAX_TICK + 1, 0.0)])),
        (fader(), lane(&long)),
        (send(ReturnId(u32::MAX)), lane(&[(0, 0.0)])),
    ];
    for (target, l) in bad {
        let e = refused(&mut p, target.clone(), l);
        assert!(matches!(e, EditError::Invalid(_)), "{target:?} {e}");
    }
}

#[test]
fn a_track_has_at_most_so_many_lanes() {
    let mut p = base();
    p.apply(add_insert(T5, 0, automated_filter())).unwrap();
    for i in 0..MAX_LANES_PER_TRACK as u32 - 2 {
        p.apply(set_lane(T, send(ReturnId(100 + i)), lane(&[(0, 0.0)])))
            .unwrap();
    }
    assert_eq!(p.tracks[0].lane_count(), MAX_LANES_PER_TRACK);
    let full = refused(&mut p, fader(), lane(&[(0, 0.0)]));
    assert!(matches!(full, EditError::Invalid(_)));
    // One that is there can still be replaced.
    round_trip(&mut p, set_lane(T, send(ReturnId(100)), lane(&[(0, -3.0)])));
    let more = fails_on(&mut p, add_insert(T5, 1, automated_filter()));
    assert!(matches!(more, EditError::Invalid(_)));
    let mut strip = p.tracks[0].strip.clone();
    strip.inserts.push(automated_filter());
    fails_on(&mut p, Edit::SetStrip { track: T, strip });
}

#[test]
fn lanes_of_what_the_track_does_not_have_are_kept() {
    let mut p = with_kit();
    let pad = sound(Some(36), synth::FILTER_CUTOFF_HZ);
    for target in [send(ReturnId(99)), pad, of_insert(0, "no_such")] {
        if matches!(target, LaneTarget::Insert { .. }) {
            p.apply(add_insert(T5, 0, insert(EffectKind::Eq))).unwrap();
        }
        round_trip(&mut p, set_lane(T, target.clone(), lane(&[(0, 100.0)])));
        assert!(lane_of(&p, &target).is_some());
        let remove = Edit::SetLane {
            track: T,
            target,
            lane: None,
        };
        round_trip(&mut p, remove);
    }
    // A return id a lane names is not handed out again.
    p.apply(set_lane(T, send(ReturnId(500)), lane(&[(0, 0.0)])))
        .unwrap();
    assert_eq!(p.alloc_id(), 501);
    let back = project_from_ron(&project_to_ron(&p)).unwrap();
    assert_eq!(back.next_id, 501);
}

#[test]
fn an_added_track_reserves_the_returns_its_lanes_name() {
    let mut p = base();
    let mut track = p.tracks[0].clone();
    p.apply(Edit::RemoveTrack { id: T }).unwrap();
    if let LaneTarget::Track(param) = send(ReturnId(900)) {
        track.automation.insert(param, lane(&[(0, 0.0)]));
    }
    p.apply(Edit::AddTrack { index: 0, track }).unwrap();
    assert_eq!(p.alloc_id(), 901);
}

#[test]
fn a_changed_instrument_keeps_the_sound_lanes() {
    let mut p = with_kit();
    p.apply(set_lane(T, cutoff(), lane(&[(0, 500.0)]))).unwrap();
    let change = to_kit(&p, 0);
    round_trip(&mut p, change);
    assert!(lane_of(&p, &cutoff()).is_some());
}

#[test]
fn inserts_take_their_lanes_along() {
    let mut p = base();
    p.apply(add_insert(T5, 0, insert(EffectKind::Eq))).unwrap();
    round_trip(&mut p, add_insert(T5, 1, automated_filter()));
    let cut = of_insert(1, "cutoff_hz");
    let moved = of_insert(0, "cutoff_hz");
    let kept = lane_of(&p, &cut).unwrap();
    let dirty = round_trip(
        &mut p,
        Edit::MoveInsert {
            target: T5,
            from: 1,
            to: 0,
        },
    );
    assert!(dirty.tracks.contains(&T) && !dirty.lanes);
    assert_eq!(lane_of(&p, &moved).as_ref(), Some(&kept));
    assert_eq!(lane_of(&p, &cut), None);
    let remove = Edit::RemoveInsert {
        target: T5,
        index: 0,
    };
    // The only lanes go with the insert, and the track is still compiled.
    let dirty = round_trip(&mut p, remove);
    assert!(dirty.tracks.contains(&T));
    assert!(!p.tracks[0].has_lanes());
    round_trip(&mut p, Edit::RemoveTrack { id: T });
}

#[test]
fn an_added_insert_or_track_has_its_lanes_repaired() {
    let mut p = base();
    let mut filter = insert(EffectKind::Filter);
    filter
        .automation
        .insert("cutoff_hz".into(), lane(&[(960, 1.0e9), (-5, 0.0)]));
    filter.automation.insert("drive".into(), lane(&[]));
    p.apply(add_insert(T5, 0, filter)).unwrap();
    let cut = lane_of(&p, &of_insert(0, "cutoff_hz")).unwrap();
    assert_eq!(cut, lane(&[(0, 20.0), (960, 20000.0)]));
    assert_eq!(p.tracks[0].lane_count(), 1);
    let mut twice = insert(EffectKind::Filter);
    twice
        .automation
        .insert("drive".into(), lane(&[(5, 0.0), (5, 1.0)]));
    fails_on(&mut p, add_insert(T5, 0, twice));

    let mut track = p.tracks[0].clone();
    p.apply(Edit::RemoveTrack { id: T }).unwrap();
    if let LaneTarget::Track(param) = fader() {
        track
            .automation
            .insert(param, lane(&[(10, 99.0), (0, 0.0)]));
    }
    round_trip(&mut p, Edit::AddTrack { index: 0, track });
    assert_eq!(lane_of(&p, &fader()).unwrap(), lane(&[(0, 0.0), (10, 6.0)]));
    let mut bad = p.tracks[0].clone();
    p.apply(Edit::RemoveTrack { id: T }).unwrap();
    if let LaneTarget::Track(param) = sound(None, synth::VOICES) {
        bad.automation.insert(param, lane(&[(0, 1.0)]));
    }
    fails_on(
        &mut p,
        Edit::AddTrack {
            index: 0,
            track: bad,
        },
    );
}

#[test]
fn only_a_track_takes_automated_inserts() {
    let mut p = base();
    let with = |insert: InsertModel| StripModel {
        inserts: vec![insert],
        ..StripModel::default()
    };
    for target in [R7, StripId::Master, StripId::Channel(PatchId(1))] {
        let e = fails_on(&mut p, add_insert(target, 0, automated_filter()));
        assert!(matches!(e, EditError::Invalid(_)), "{target:?} {e}");
    }
    let mut mixer: MixerModel = p.mixer.clone();
    mixer.master.inserts.push(automated_filter());
    fails_on(&mut p, Edit::SetMixer { mixer });
    let mut mixer = p.mixer.clone();
    mixer.returns[0].strip = with(automated_filter());
    fails_on(&mut p, Edit::SetMixer { mixer });
    let ret = ReturnModel {
        id: ReturnId(30),
        strip: with(automated_filter()),
        slot: Slot(1),
        ..ReturnModel::default()
    };
    fails_on(&mut p, Edit::AddReturn { index: 1, ret });
}

#[test]
fn a_file_with_a_lane_off_a_track_is_invalid() {
    for place in 0..3 {
        let mut p = base();
        match place {
            0 => p.mixer.master.inserts.push(automated_filter()),
            1 => p.mixer.returns[0].strip.inserts.push(automated_filter()),
            _ => {
                let strip = p.channels.entry(PatchId(1)).or_default();
                strip.inserts.push(automated_filter());
            }
        }
        let loaded = project_from_ron(&project_to_ron(&p));
        assert!(matches!(loaded, Err(ProjectError::Invalid(_))), "{place}");
    }
}

/// The project loaded from `base()` with `change` made to it by hand.
fn loaded(change: impl FnOnce(&mut Project)) -> Result<Project, ProjectError> {
    let mut p = base();
    change(&mut p);
    project_from_ron(&project_to_ron(&p))
}

fn put(p: &mut Project, target: LaneTarget, l: AutoLane) {
    let LaneTarget::Track(param) = target else {
        panic!("a track target");
    };
    p.tracks[0].automation.insert(param, l);
}

#[test]
fn a_load_repairs_numbers_and_refuses_broken_lanes() {
    let p = loaded(|p| {
        put(p, fader(), lane(&[(960, 50.0), (-7, -500.0)]));
        put(p, cutoff(), lane(&[]));
        let mut filter = insert(EffectKind::Filter);
        filter.automation.insert("gone".into(), lane(&[(0, 7.0)]));
        p.tracks[0].strip.inserts.push(filter);
    })
    .unwrap();
    assert_eq!(
        lane_of(&p, &fader()).unwrap(),
        lane(&[(0, -120.0), (960, 6.0)])
    );
    assert_eq!(lane_of(&p, &cutoff()), None, "an empty lane is dropped");
    assert_eq!(
        lane_of(&p, &of_insert(0, "gone")).unwrap(),
        lane(&[(0, 7.0)])
    );

    let long: Vec<(i64, f32)> = (0..=MAX_LANE_POINTS as i64).map(|i| (i, 0.0)).collect();
    let broken: [(LaneTarget, AutoLane); 4] = [
        (fader(), lane(&[(5, 0.0), (5, 1.0)])),
        (fader(), lane(&long)),
        (sound(None, synth::VOICES), lane(&[(0, 1.0)])),
        (sound(None, 0x7777), lane(&[(0, 1.0)])),
    ];
    for (target, l) in broken {
        let result = loaded(|p| put(p, target.clone(), l));
        assert!(
            matches!(result, Err(ProjectError::Invalid(_))),
            "{target:?}"
        );
    }
    let too_many = loaded(|p| {
        for i in 0..=MAX_LANES_PER_TRACK as u32 {
            put(p, send(ReturnId(100 + i)), lane(&[(0, 0.0)]));
        }
    });
    assert!(matches!(too_many, Err(ProjectError::Invalid(_))));
    let reserved = loaded(|p| put(p, send(ReturnId(u32::MAX)), lane(&[(0, 0.0)])));
    assert!(matches!(reserved, Err(ProjectError::Invalid(_))));
}

#[test]
fn version_4_is_written_only_with_a_lane() {
    let mut p = base();
    assert!(project_to_ron(&p).contains("version: 1,"));
    assert!(!project_to_ron(&p).contains("automation"));
    let mut both = automated_filter();
    both.automation.remove(BYPASS_KEY);
    p.apply(add_insert(T5, 0, both)).unwrap();
    assert!(project_to_ron(&p).contains("version: 4,"), "an insert lane");
    p.apply(Edit::RemoveInsert {
        target: T5,
        index: 0,
    })
    .unwrap();
    let mut held = lane(&[(0, 100.0), (960, 200.0)]);
    held.muted = true;
    held.points[0].hold = true;
    let pan = LaneTarget::Track(project::automation::TrackParam::Strip(StripParam::Pan));
    for (target, l) in [
        (sound(Some(36), synth::FILTER_CUTOFF_HZ), held.clone()),
        (send(ReturnId(7)), held.clone()),
        (pan, held),
    ] {
        p.apply(set_lane(T, target, l)).unwrap();
    }
    let text = project_to_ron(&p);
    assert!(text.contains("version: 4,"), "{text}");
    let back = project_from_ron(&text).unwrap();
    assert_eq!(back, p);
    assert_eq!(project_to_ron(&back), text);
}

#[test]
fn structural_mixer_edits_mark_the_tracks_with_lanes() {
    let edits = [
        add_insert(T6, 0, insert(EffectKind::Eq)),
        send_edit_on(0, T6, 0, send_to(ReturnId(7), 0.0)),
        Edit::SetStrip {
            track: TrackId(6),
            strip: StripModel::default(),
        },
        Edit::SetMixer {
            mixer: MixerModel::default(),
        },
        Edit::RemoveReturn { id: ReturnId(7) },
    ];
    for edit in edits {
        let without = base().apply(edit.clone()).unwrap().1;
        assert!(without.tracks.is_empty(), "{edit:?}");
        let mut p = base();
        p.apply(set_lane(T, fader(), lane(&[(0, 0.0)]))).unwrap();
        let with = p.apply(edit.clone()).unwrap().1;
        assert_eq!(with.tracks, set(&[T]), "{edit:?}");
    }
    // A knob is not structural.
    let mut p = base();
    p.apply(set_lane(T, fader(), lane(&[(0, 0.0)]))).unwrap();
    let knob = Edit::SetStripParam {
        target: T5,
        param: StripParam::FaderDb,
        value: -3.0,
    };
    assert!(p.apply(knob).unwrap().1.tracks.is_empty());
}

#[test]
fn a_send_knob_is_told_from_the_pre_post_switch() {
    let mut p = base();
    p.apply(send_edit_on(0, T5, 0, send_to(ReturnId(7), 0.0)))
        .unwrap();
    let mut level_only = |level_db, pre_fader| {
        let mut send = send_to(ReturnId(7), level_db);
        send.pre_fader = pre_fader;
        let ops = p.apply(send_edit_on(2, T5, 0, send)).unwrap().1.mixer_ops;
        matches!(
            ops[..],
            [MixerOp::SendSet {
                level_only: true,
                ..
            }]
        )
    };
    assert!(level_only(-3.0, false));
    assert!(!level_only(-3.0, true));
    assert!(level_only(-6.0, true));
}

/// Undoes the newest step and checks that it gives `before` back.
fn undone_in_one(p: &mut Project, history: &mut History, before: &Project) {
    history.undo(p).expect("a step").expect("undoes");
    assert_eq!(p, before);
}

#[test]
fn a_drag_of_a_lane_is_one_step_that_keeps_one_lane() {
    let mut p = base();
    p.apply(set_lane(T, fader(), lane(&[(0, -1.0)]))).unwrap();
    let before = p.clone();
    let mut history = History::new();
    let step = |p: &mut Project, h: &mut History, v: f32| {
        let edit = set_lane(T, fader(), lane(&[(0, v)]));
        p.edit(h, "Drag", edit, Some(9), 0).unwrap();
    };
    for gesture in [false, true] {
        if gesture {
            history.begin_gesture(1);
        }
        for i in 0..100 {
            step(&mut p, &mut history, -(i as f32) / 10.0);
        }
        // The merged step holds one forward edit and one inverse.
        let text = format!("{history:?}");
        assert_eq!(text.matches("SetLane").count(), 2, "gesture {gesture}");
        if gesture {
            history.end_gesture();
        }
        assert_eq!(history.undo_len(), 1);
        let after = p.clone();
        undone_in_one(&mut p, &mut history, &before);
        history.redo(&mut p).expect("a step").expect("redoes");
        assert_eq!(p, after);
        undone_in_one(&mut p, &mut history, &before);
        history.clear();
    }
}

#[test]
fn only_the_same_lane_replaces_the_last_one() {
    let mut p = base();
    let before = p.clone();
    let mut history = History::new();
    history.begin_gesture(1);
    for (track, target, v) in [
        (T, fader(), -1.0),
        (T, cutoff(), 100.0),
        (TrackId(6), cutoff(), 200.0),
        (TrackId(6), cutoff(), 300.0),
        (T, fader(), -2.0),
    ] {
        let edit = set_lane(track, target, lane(&[(0, v)]));
        p.edit(&mut history, "Drag", edit, None, 0).unwrap();
    }
    history.end_gesture();
    let after = p.clone();
    undone_in_one(&mut p, &mut history, &before);
    history.redo(&mut p).expect("a step").expect("redoes");
    assert_eq!(p, after);
}
