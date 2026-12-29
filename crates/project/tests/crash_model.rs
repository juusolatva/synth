//! The crash as a sound model: file version 10 once a patch is one, preset
//! version 4, and the settings that act on it (PLAN.md 7.1).

use project::Edit;
use project::ids::{PatchId, TrackId, synth};
use project::model::{EffectKind, Project};
use project::patch::{
    PATCH_VERSION, PatchSpec, Preset, PresetError, SoundModel, preset_from_ron, presets,
};
use project::patch_param::{PATCH_PARAMS, acts_on};
use project::{PROJECT_VERSION, ProjectError, project_from_ron, project_to_ron};

mod common;

use common::lanes::{cutoff, lane, set_lane};
fn crash() -> PatchSpec {
    PatchSpec {
        name: "Crash".to_string(),
        model: SoundModel::Crash,
        voices: 1,
        oscs: Vec::new(),
        ..PatchSpec::default()
    }
}

/// The base project with `patch` as its first sound.
fn with_patch(patch: PatchSpec) -> Project {
    let mut project = common::base();
    project.patches[0] = PatchSpec {
        id: project.patches[0].id,
        ..patch
    };
    project
}

#[test]
fn a_crash_round_trips_in_a_version_ten_file() {
    assert_eq!(PROJECT_VERSION, 10);
    let text = project_to_ron(&with_patch(crash()));
    assert!(text.contains("version: 10,"), "{text}");
    assert!(text.contains("model: Crash,"), "{text}");
    let loaded = project_from_ron(&text).expect("loads");
    assert_eq!(loaded.patches[0].model, SoundModel::Crash);
    assert_eq!(project_to_ron(&loaded), text);
}

/// Any patch of the pool counts, played by a track or not.
#[test]
fn a_crash_nothing_plays_still_needs_version_ten() {
    let mut project = common::base();
    project.patches.push(PatchSpec {
        id: PatchId(900),
        ..crash()
    });
    project.recompute_next_id();
    assert!(project_to_ron(&project).contains("version: 10,"));
}

#[test]
fn a_crash_comes_before_every_older_version() {
    let mut project = with_patch(crash());
    let cabinet = common::insert(EffectKind::Cabinet);
    project.mixer.master.inserts.push(cabinet);
    project.patches[1].model = SoundModel::String;
    assert!(project_to_ron(&project).contains("version: 10,"));
}

#[test]
fn a_version_past_ten_is_too_new() {
    let newer = project_to_ron(&with_patch(crash())).replace("version: 10,", "version: 11,");
    assert!(matches!(
        project_from_ron(&newer),
        Err(ProjectError::TooNew(11))
    ));
}

/// A kept string and effects would ask for 3 and 2: the crash wins.
#[test]
fn a_crash_preset_is_version_four_whatever_else_it_has() {
    let effects = presets::with_effects()
        .into_iter()
        .find(|preset| !preset.effects.is_empty())
        .expect("a factory preset with effects")
        .effects;
    let mut kept_string = crash();
    kept_string.string.brightness = 0.25;
    assert!(kept_string.uses_string());
    for patch in [crash(), kept_string] {
        for effects in [Vec::new(), effects.clone()] {
            let preset = Preset {
                patch: patch.clone(),
                effects,
            };
            let text = preset.to_ron();
            assert!(text.contains("version: 4,"), "{text}");
            assert!(text.contains("model: Crash,"), "{text}");
            let read = Preset::from_ron(&text).expect("reads");
            assert_eq!(read.patch.model, SoundModel::Crash);
            assert_eq!(read.to_ron(), text);
        }
    }
}

#[test]
fn a_preset_past_four_is_too_new() {
    assert_eq!(PATCH_VERSION, 4);
    let text = r#"(format: "synth-patch", version: 5)"#;
    assert_eq!(preset_from_ron(text), Err(PresetError::TooNew(5)));
}

#[test]
fn only_velocity_pan_and_trim_act_on_a_crash() {
    let acting: Vec<u16> = PATCH_PARAMS
        .iter()
        .filter(|d| acts_on(SoundModel::Crash, d.id))
        .map(|d| d.id.0)
        .collect();
    let mut want = [synth::VEL_SENS, synth::PAN, synth::TRIM_DB];
    want.sort_unstable();
    let mut got = acting;
    got.sort_unstable();
    assert_eq!(got, want);
}

/// The lane stops or starts driving, so its track is compiled again. Only the
/// model differs, so the oscillator count cannot be what marks it.
#[test]
fn a_change_to_or_from_a_crash_marks_the_tracks_with_lanes() {
    const TRACK: TrackId = TrackId(5);
    let mut project = common::base();
    let set = set_lane(TRACK, cutoff(), lane(&[(0, 500.0)]));
    project.apply(set).expect("the lane is set");
    let to_crash = Edit::SetPatch {
        patch: PatchSpec {
            model: SoundModel::Crash,
            ..project.patches[0].clone()
        },
    };
    let (back, dirty) = project.apply(to_crash).expect("to a crash");
    assert!(dirty.tracks.contains(&TRACK), "to a crash");
    let (_, dirty) = project.apply(back).expect("back to a synth");
    assert!(dirty.tracks.contains(&TRACK), "back to a synth");
}
