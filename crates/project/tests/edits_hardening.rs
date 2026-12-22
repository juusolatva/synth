//! Edits and loads that must not store values or ids the rest of the app
//! cannot cope with: unclamped patches, the reserved id `u32::MAX`.

mod common;

use common::*;
use project::model::{Pattern, ReturnModel};
use project::patch::PatchSpec;
use project::{Edit, EditError, ProjectError, project_from_ron, project_to_ron};

fn hostile_patch(id: u32) -> PatchSpec {
    let mut spec = PatchSpec {
        id: PatchId(id),
        name: "Hostile".into(),
        voices: 200,
        glide_ms: f32::NAN,
        ..PatchSpec::default()
    };
    spec.filter.cutoff_hz = f32::NAN;
    spec.filter.resonance = 1.0e9;
    spec
}

fn assert_clamped(spec: &PatchSpec) {
    let mut expected = spec.clone();
    expected.clamp_params();
    assert_eq!(spec, &expected, "stored patch must already be clamped");
    assert!(spec.voices <= 16, "voices {}", spec.voices);
    assert!(spec.glide_ms.is_finite() && spec.filter.cutoff_hz.is_finite());
}

#[test]
fn add_patch_clamps_and_survives_save_and_undo() {
    let mut p = base();
    let before = p.clone();
    let (inverse, _) = p
        .apply(Edit::AddPatch {
            patch: hostile_patch(9),
        })
        .unwrap();
    let stored = p.patches.iter().find(|x| x.id == PatchId(9)).unwrap();
    assert_clamped(stored);
    assert_eq!(project_from_ron(&project_to_ron(&p)).unwrap(), p);
    p.apply(inverse).unwrap();
    assert_eq!(p, before);
}

#[test]
fn set_patch_clamps_and_its_inverse_restores_exactly() {
    let mut p = base();
    let before = p.clone();
    let (inverse, _) = p
        .apply(Edit::SetPatch {
            patch: hostile_patch(1),
        })
        .unwrap();
    assert_clamped(p.patches.iter().find(|x| x.id == PatchId(1)).unwrap());
    assert_eq!(project_from_ron(&project_to_ron(&p)).unwrap(), p);
    p.apply(inverse).unwrap();
    assert_eq!(p, before);
}

#[test]
fn the_reserved_id_is_refused_by_every_add_edit() {
    let max = u32::MAX;
    let edits = [
        Edit::AddPatch {
            patch: PatchSpec {
                id: PatchId(max),
                ..PatchSpec::default()
            },
        },
        Edit::AddPattern {
            pattern: Pattern {
                id: PatternId(max),
                ..Pattern::default()
            },
        },
        Edit::AddTrack {
            index: 2,
            track: track(TrackId(max), Slot(2), PatchId(1)),
        },
        Edit::AddReturn {
            index: 1,
            ret: ReturnModel {
                id: ReturnId(max),
                slot: Slot(1),
                ..ReturnModel::default()
            },
        },
    ];
    for edit in edits {
        let e = fails(edit);
        assert!(
            matches!(e, EditError::Invalid(_)) && e.to_string().contains("reserved"),
            "{e}"
        );
    }
}

#[test]
fn a_loaded_file_with_the_reserved_id_is_invalid() {
    let mut p = base();
    p.patterns[0].id = PatternId(u32::MAX);
    p.tracks[0].clips.clear();
    match project_from_ron(&project_to_ron(&p)) {
        Err(ProjectError::Invalid(m)) => {
            assert!(
                m.iter()
                    .any(|s| s.contains("pattern id 4294967295 is reserved")),
                "{m:?}"
            );
        }
        other => panic!("expected Invalid, got {other:?}"),
    }
}
