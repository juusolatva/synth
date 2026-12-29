//! Drum kits in the model (PLAN.md 4.1, 4.4, 7.2): the factory kit, the kit
//! edits and their inverses, references, load checks and the file version.

mod common;

use common::base;
use project::dirty::{InstrumentSnapshot, MixerOp};
use project::edit::Edit;
use project::ids::{KitId, PatchId, TrackId};
use project::model::{InstrumentRef, KitSpec, PadSource, PadSpec, Project};
use project::patch::presets;
use project::{EditError, project_from_ron, project_to_ron};

const KIT: KitId = KitId(20);

fn pad(note: u8, patch: u32) -> PadSpec {
    PadSpec {
        note,
        source: PadSource::Patch(PatchId(patch)),
        ..PadSpec::default()
    }
}

fn kit(pads: Vec<PadSpec>) -> KitSpec {
    KitSpec {
        id: KIT,
        name: "Kit".into(),
        pads,
    }
}

/// The base project (patches 1 and 2, tracks 5 and 6) with a kit over patch 1.
fn with_kit() -> Project {
    let mut p = base();
    p.apply(Edit::AddKit {
        kit: kit(vec![pad(36, 1), pad(38, 1)]),
    })
    .expect("the kit is valid");
    p
}

fn set_instrument(p: &Project, track: TrackId, instrument: InstrumentRef) -> Edit {
    let t = p.tracks.iter().find(|t| t.id == track).expect("the track");
    Edit::SetTrackProps {
        id: track,
        name: t.name.clone(),
        color: t.color,
        instrument,
        armed: t.armed,
    }
}

fn to_kit(p: &Project) -> Edit {
    set_instrument(p, TrackId(5), InstrumentRef::DrumKit(KIT))
}

#[test]
fn the_factory_kit_has_six_pads_over_factory_presets() {
    let pads: Vec<_> = presets::basic_kit()
        .iter()
        .map(|(pad, patch)| (patch.name.clone(), pad.note, pad.tune, pad.choke))
        .collect();
    let want = [
        ("Kick", 36, 60, 0),
        ("Snare", 38, 60, 0),
        ("Closed Hi-hat", 42, 60, 1),
        ("Open Hi-hat", 46, 60, 1),
        ("Crash", 49, 60, 0),
        ("Ride", 51, 60, 0),
    ];
    assert_eq!(pads, want.map(|(n, a, b, c)| (n.to_owned(), a, b, c)));
}

#[test]
fn add_kit_clamps_sorts_orders_by_id_and_passes_the_id() {
    let mut p = with_kit();
    let messy = PadSpec {
        note: 200,
        tune: 255,
        choke: 99,
        ..pad(0, 2)
    };
    let early = KitSpec {
        id: KitId(10),
        pads: vec![messy, pad(3, 1)],
        ..kit(Vec::new())
    };
    let before = p.clone();
    let (inverse, dirty) = p.apply(Edit::AddKit { kit: early }).unwrap();
    assert!(dirty.is_empty(), "nothing plays a new kit: {dirty:?}");
    assert_eq!(inverse, Edit::RemoveKit { id: KitId(10) });
    assert_eq!(
        p.drum_kits.iter().map(|k| k.id).collect::<Vec<_>>(),
        [KitId(10), KIT]
    );
    let pads = &p.drum_kits[0].pads;
    assert_eq!((pads[0].note, pads[1].note), (3, 127));
    assert_eq!((pads[1].tune, pads[1].choke), (127, 8));
    assert!(p.next_id > KIT.0, "the counter is past every kit id");
    assert_ne!(p, before, "equality sees kits");
    assert_eq!(project_from_ron(&project_to_ron(&p)).unwrap(), p);

    let (redo, _) = p.apply(inverse).unwrap();
    assert_eq!(p, before);
    p.apply(redo).unwrap();
    assert_eq!(p.drum_kits.len(), 2);
}

fn refused(p: &mut Project, edit: Edit) -> EditError {
    let before = p.clone();
    let error = p.apply(edit).expect_err("the edit is refused");
    assert_eq!(*p, before, "a failed edit changes nothing");
    error
}

#[test]
fn add_kit_refuses_broken_kits_by_name() {
    let mut p = base();
    let many = (0..17).map(|n| pad(n, 1)).collect();
    for (pads, message) in [
        (Vec::new(), "kit \"Kit\": 0 pads, but a kit has 1 to 16"),
        (many, "kit \"Kit\": 17 pads, but a kit has 1 to 16"),
        (vec![pad(36, 1), pad(36, 2)], "two pads on note 36"),
        (vec![pad(36, 99)], "pad on note 36 names missing patch 99"),
    ] {
        let error = refused(&mut p, Edit::AddKit { kit: kit(pads) });
        assert!(error.to_string().contains(message), "{error}");
    }
    let mut p = with_kit();
    let again = Edit::AddKit {
        kit: kit(vec![pad(36, 1)]),
    };
    assert!(matches!(refused(&mut p, again), EditError::Duplicate(_)));
    let reserved = KitSpec {
        id: KitId(u32::MAX),
        ..kit(vec![pad(36, 1)])
    };
    let error = refused(&mut p, Edit::AddKit { kit: reserved });
    assert!(error.to_string().contains("reserved"), "{error}");
}

#[test]
fn a_kit_and_its_patches_stay_while_used() {
    let mut p = base();
    p.apply(Edit::AddPatch {
        patch: project::patch::PatchSpec {
            id: PatchId(30),
            ..project::patch::PatchSpec::default()
        },
    })
    .unwrap();
    p.apply(Edit::AddKit {
        kit: kit(vec![pad(36, 30)]),
    })
    .unwrap();
    // A kit no track plays still keeps its patches.
    let drop_patch = Edit::RemovePatch { id: PatchId(30) };
    assert!(matches!(
        refused(&mut p, drop_patch.clone()),
        EditError::InUse(_)
    ));
    p.apply(to_kit(&p)).unwrap();
    let drop_kit = Edit::RemoveKit { id: KIT };
    assert!(matches!(
        refused(&mut p, drop_kit.clone()),
        EditError::InUse(_)
    ));
    p.apply(set_instrument(
        &p,
        TrackId(5),
        InstrumentRef::Synth(PatchId(1)),
    ))
    .unwrap();
    p.apply(drop_kit).unwrap();
    p.apply(drop_patch).unwrap();
    let missing = Edit::RemoveKit { id: KIT };
    assert!(matches!(refused(&mut p, missing), EditError::Missing(_)));
    let no_kit = to_kit(&p);
    assert!(matches!(refused(&mut p, no_kit), EditError::Missing(_)));
}

#[test]
fn an_instrument_change_to_or_from_a_kit_rebuilds() {
    let mut p = with_kit();
    let (inverse, dirty) = p.apply(to_kit(&p)).unwrap();
    assert!(dirty.patches.is_empty(), "the snapshot carries the patches");
    assert!(dirty.tracks.contains(&TrackId(5)));
    let [
        MixerOp::InstrumentChanged {
            instrument: InstrumentSnapshot::Kit { id, pads },
            rebuild: true,
            ..
        },
    ] = &dirty.mixer_ops[..]
    else {
        panic!("{:?}", dirty.mixer_ops);
    };
    assert_eq!(*id, KIT);
    let got: Vec<_> = pads
        .iter()
        .map(|(pad, patch)| (pad.note, patch.id))
        .collect();
    assert_eq!(got, [(36, PatchId(1)), (38, PatchId(1))]);

    let (_, dirty) = p.apply(inverse).unwrap();
    assert!(matches!(
        dirty.mixer_ops[..],
        [MixerOp::InstrumentChanged {
            instrument: InstrumentSnapshot::Synth { .. },
            rebuild: true,
            ..
        }]
    ));
}

#[test]
fn a_kit_makes_the_file_version_two_and_round_trips() {
    let mut p = base();
    assert!(project_to_ron(&p).contains("version: 1,"));
    assert!(!project_to_ron(&p).contains("drum_kits"));
    p = with_kit();
    p.apply(to_kit(&p)).unwrap();
    let text = project_to_ron(&p);
    assert!(text.contains("version: 2,"), "{text}");
    assert!(text.contains("instrument: DrumKit(20)"), "{text}");
    let loaded = project_from_ron(&text).unwrap();
    assert_eq!(loaded, p);
    assert_eq!(loaded.next_id, KIT.0 + 1);
}

/// The problems of loading `p` as saved, joined.
fn load_problems(p: &Project) -> String {
    project_from_ron(&project_to_ron(p))
        .expect_err("the project is broken")
        .to_string()
}

/// A way to break a project, and what the load then says.
type Broken = (fn(&mut Project), &'static str);

#[test]
fn loading_normalizes_kits_and_reports_broken_ones() {
    let mut p = with_kit();
    p.drum_kits[0].pads.reverse();
    p.drum_kits[0].pads[0].choke = 200;
    let loaded = project_from_ron(&project_to_ron(&p)).unwrap();
    let pads = &loaded.drum_kits[0].pads;
    assert_eq!((pads[0].note, pads[1].note, pads[1].choke), (36, 38, 8));

    let broken = |change: fn(&mut Project)| {
        let mut p = with_kit();
        change(&mut p);
        load_problems(&p)
    };
    let cases: [Broken; 6] = [
        (|p| p.drum_kits[0].pads.clear(), "0 pads"),
        (|p| p.drum_kits[0].pads[1].note = 36, "two pads on note 36"),
        (
            |p| p.drum_kits[0].pads[0].source = PadSource::Patch(PatchId(77)),
            "names missing patch 77",
        ),
        (
            |p| p.tracks[0].instrument = InstrumentRef::DrumKit(KitId(88)),
            "names missing kit 88",
        ),
        (
            |p| p.drum_kits.push(p.drum_kits[0].clone()),
            "duplicate kit id 20",
        ),
        (
            |p| p.drum_kits[0].id = KitId(u32::MAX),
            "kit id 4294967295 is reserved",
        ),
    ];
    for (change, message) in cases {
        let problems = broken(change);
        assert!(problems.contains(message), "{problems}");
    }
}

fn choke(note: u8, choke: u8) -> Edit {
    Edit::SetPadChoke {
        kit: KIT,
        note,
        choke,
    }
}

#[test]
fn a_choke_group_is_set_clamped_and_restored_by_the_inverse() {
    let mut p = with_kit();
    let before = p.clone();
    let (inverse, dirty) = p.apply(choke(38, 3)).unwrap();
    assert_eq!(
        (p.drum_kits[0].pads[0].choke, p.drum_kits[0].pads[1].choke),
        (0, 3)
    );
    assert_eq!(inverse, choke(38, 0));
    let op = MixerOp::PadChoke {
        kit: KIT,
        note: 38,
        choke: 3,
    };
    assert_eq!(dirty.mixer_ops, [op]);
    assert!(!dirty.affects_score() && dirty.patches.is_empty());
    assert_eq!(project_from_ron(&project_to_ron(&p)).unwrap(), p);

    let (back, _) = p.apply(choke(38, 200)).unwrap();
    assert_eq!(p.drum_kits[0].pads[1].choke, 8, "clamped");
    p.apply(back).unwrap();
    assert_eq!(p.drum_kits[0].pads[1].choke, 3);
    p.apply(inverse).unwrap();
    assert_eq!(p, before);
}

#[test]
fn a_choke_group_needs_a_known_kit_and_pad() {
    let mut p = with_kit();
    let no_kit = Edit::SetPadChoke {
        kit: KitId(99),
        note: 36,
        choke: 1,
    };
    assert!(matches!(refused(&mut p, no_kit), EditError::Missing(_)));
    assert!(matches!(
        refused(&mut p, choke(37, 1)),
        EditError::Missing(_)
    ));
}
