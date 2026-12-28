//! The sound model of a patch: left out of a file for a synth sound, and file
//! version 6 once a patch is a ride (PLAN.md 7.1).

use project::model::Project;
use project::patch::{PatchSpec, SoundModel, preset_from_ron, preset_to_ron, presets};
use project::{PROJECT_VERSION, project_from_ron, project_to_ron};

mod common;

fn ride() -> PatchSpec {
    presets::factory()
        .into_iter()
        .find(|p| p.name == "Ride")
        .expect("Ride")
}

fn with_patch(patch: PatchSpec) -> Project {
    let mut project = common::base();
    project.patches[0] = PatchSpec {
        id: project.patches[0].id,
        ..patch
    };
    project
}

#[test]
fn a_synth_sound_is_not_written_and_keeps_the_version() {
    let text = project_to_ron(&with_patch(PatchSpec::default()));
    assert!(text.contains("version: 1,"), "{text}");
    assert!(!text.contains("model"), "{text}");
    assert!(!preset_to_ron(&PatchSpec::default()).contains("model"));
}

#[test]
fn a_ride_round_trips_in_a_version_six_file() {
    assert_eq!(PROJECT_VERSION, 10);
    let project = with_patch(ride());
    let text = project_to_ron(&project);
    assert!(text.contains("version: 6,"), "{text}");
    assert!(text.contains("model: Ride,"), "{text}");
    let loaded = project_from_ron(&text).expect("loads");
    assert_eq!(loaded.patches[0].model, SoundModel::Ride);
    assert_eq!(project_to_ron(&loaded), text);
    assert_eq!(preset_from_ron(&preset_to_ron(&ride())), Ok(ride()));
}

/// Any patch of the pool counts, played by a track or not.
#[test]
fn a_ride_nothing_plays_still_needs_version_six() {
    let mut project = common::base();
    let mut patch = ride();
    patch.id = project::ids::PatchId(900);
    project.patches.push(patch);
    project.recompute_next_id();
    assert!(project_to_ron(&project).contains("version: 6,"));
}
