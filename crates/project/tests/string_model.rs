//! The plucked string of a patch: left out of a file while it is the default,
//! file version 9 and preset version 3 once it is used (PLAN.md 7.1), and
//! which parameters act on each sound model.

mod common;

use common::lanes::*;
use common::*;
use project::automation::{LaneTarget, drives_a_parameter};
use project::ids::synth as p;
use project::model::{EffectKind, Project};
use project::patch::{
    PatchSpec, Preset, SoundModel, StringSpec, preset_from_ron, preset_to_ron, presets,
};
use project::patch_param::{PATCH_PARAMS, ParamScale, PatchParamId, Section, acts_on};
use project::{Edit, PROJECT_VERSION, ProjectError, project_from_ron, project_to_ron};

fn string_patch() -> PatchSpec {
    PatchSpec {
        model: SoundModel::String,
        ..PatchSpec::default()
    }
}

/// A synth sound that keeps a string nobody hears.
fn synth_with_a_string() -> PatchSpec {
    PatchSpec {
        string: StringSpec {
            mute: 0.5,
            ..StringSpec::default()
        },
        ..PatchSpec::default()
    }
}

/// `text` saves as `version` and loads to what writes the same text.
fn assert_saves_as(project: &Project, version: u32) -> Project {
    let text = project_to_ron(project);
    assert!(text.contains(&format!("version: {version},")), "{text}");
    let loaded = project_from_ron(&text).expect("loads");
    assert_eq!(project_to_ron(&loaded), text);
    loaded
}

#[test]
fn a_default_string_is_not_written() {
    let project = base();
    let text = project_to_ron(&project);
    assert!(text.contains("version: 1,"), "{text}");
    assert!(!text.contains("string"), "{text}");
    let preset = preset_to_ron(&PatchSpec::default());
    assert!(!preset.contains("string"), "{preset}");
    assert!(preset.contains("version: 1,"), "{preset}");
}

#[test]
fn a_string_or_a_kept_string_round_trips_in_a_version_nine_file() {
    assert_eq!(PROJECT_VERSION, 9);
    for patch in [string_patch(), synth_with_a_string()] {
        let mut project = base();
        project.patches[0] = PatchSpec {
            id: PatchId(1),
            ..patch.clone()
        };
        let loaded = assert_saves_as(&project, 9);
        assert_eq!(loaded.patches[0].model, patch.model);
        assert_eq!(loaded.patches[0].string, patch.string);
    }
}

/// Any patch of the pool counts, played by a track or not.
#[test]
fn a_string_nothing_plays_still_needs_version_nine() {
    let mut project = base();
    project.patches.push(PatchSpec {
        id: PatchId(900),
        ..string_patch()
    });
    project.recompute_next_id();
    assert_saves_as(&project, 9);
}

/// An older build would call the lane invalid, so it counts on a synth sound,
/// where it does nothing, too.
#[test]
fn a_lane_on_a_string_parameter_needs_version_nine() {
    let mut on_track = base();
    let mut on_pad = with_kit();
    let change = to_kit(&on_pad, 1);
    on_pad.apply(change).expect("kit on the track");
    for (project, pad) in [(&mut on_track, None), (&mut on_pad, Some(36))] {
        let target = sound(pad, p::STRING_MUTE);
        let edit = set_lane(TrackId(6), target.clone(), lane(&[(0, 0.5)]));
        project.apply(edit).expect("lane set");
        let loaded = assert_saves_as(project, 9);
        assert!(loaded.tracks[1].lanes().any(|(t, _)| t == target));
    }
}

#[test]
fn a_string_comes_before_the_versions_of_the_effects() {
    for (kind, without) in [(EffectKind::Cabinet, 7), (EffectKind::Chorus, 8)] {
        let mut project = base();
        project.mixer.master.inserts.push(insert(kind));
        assert_saves_as(&project, without);
        project.patches[1].model = SoundModel::String;
        assert_saves_as(&project, 9);
    }
}

#[test]
fn a_version_past_nine_is_too_new() {
    let mut project = base();
    project.patches[0].model = SoundModel::String;
    let newer = project_to_ron(&project).replace("version: 9,", "version: 10,");
    assert!(matches!(
        project_from_ron(&newer),
        Err(ProjectError::TooNew(10))
    ));
}

#[test]
fn a_string_preset_is_version_three_with_and_without_effects() {
    let effects = presets::with_effects()
        .into_iter()
        .find(|preset| !preset.effects.is_empty())
        .expect("a factory preset with effects")
        .effects;
    for patch in [string_patch(), synth_with_a_string()] {
        for effects in [Vec::new(), effects.clone()] {
            let preset = Preset {
                patch: patch.clone(),
                effects,
            };
            let text = preset.to_ron();
            assert!(text.contains("version: 3,"), "{text}");
            assert_eq!(Preset::from_ron(&text), Ok(preset));
        }
    }
}

#[test]
fn a_field_left_out_takes_its_default_and_one_past_its_range_is_clamped() {
    let text = r#"(format: "synth-patch", version: 3,
        patch: (model: String, string: (mute: 0.5, decay_s: 99.0)))"#;
    let patch = preset_from_ron(text).expect("loads");
    assert_eq!(patch.string.pick_pos, StringSpec::default().pick_pos);
    let preset = Preset {
        patch,
        effects: Vec::new(),
    };
    let string = preset.normalized().expect("normalizes").patch.string;
    assert_eq!((string.mute, string.decay_s), (0.5, 20.0));
}

/// Several rows share a default and a range, so only a different value through
/// each id shows that none writes another's field.
#[test]
fn each_string_id_names_its_own_field() {
    let values = [
        (p::STRING_DECAY_S, 2.0),
        (p::STRING_BRIGHTNESS, 0.11),
        (p::STRING_PICK_POS, 0.22),
        (p::STRING_PICKUP_POS, 0.33),
        (p::STRING_HARDNESS, 0.44),
        (p::STRING_MUTE, 0.55),
        (p::STRING_BEAT_CENTS, 6.0),
        (p::STRING_UNEVENNESS, 0.77),
        (p::STRING_RING, 0.88),
        (p::STRING_FEEDBACK, 0.99),
    ];
    let mut patch = string_patch();
    for (id, value) in values {
        assert!(patch.set_param(PatchParamId(id), value));
    }
    let expected = StringSpec {
        decay_s: 2.0,
        brightness: 0.11,
        pick_pos: 0.22,
        pickup_pos: 0.33,
        hardness: 0.44,
        mute: 0.55,
        beat_cents: 6.0,
        unevenness: 0.77,
        ring: 0.88,
        feedback: 0.99,
    };
    assert_eq!(patch.string, expected);
    for (id, value) in values {
        assert_eq!(patch.get_param(PatchParamId(id)), Some(value));
    }
}

fn ids_that_act(model: SoundModel, of: impl Fn(PatchParamId) -> bool) -> (usize, usize) {
    let picked: Vec<_> = PATCH_PARAMS.iter().filter(|d| of(d.id)).collect();
    let acting = picked.iter().filter(|d| acts_on(model, d.id)).count();
    (acting, picked.len())
}

#[test]
fn the_string_rows_act_on_a_string_only() {
    let rows = PATCH_PARAMS.iter().filter(|d| d.section == Section::String);
    assert_eq!(rows.clone().count(), 10);
    for d in rows {
        assert!(d.id.is_string(), "{}", d.name);
    }
    let string = PatchParamId::is_string;
    assert_eq!(ids_that_act(SoundModel::Synth, string), (0, 10));
    assert_eq!(ids_that_act(SoundModel::Ride, string), (0, 10));
    assert_eq!(ids_that_act(SoundModel::String, string), (10, 10));
}

#[test]
fn a_string_takes_everything_but_what_only_moves_the_oscillators() {
    let dead = |id: PatchParamId| {
        p::split_osc(id.0).is_some()
            || [
                p::UNISON_SPREAD,
                p::NOISE_FM_DEPTH,
                p::NOISE_FM_RATE_HZ,
                p::LFO_TO_PW,
            ]
            .contains(&id.0)
    };
    let (acting, _) = ids_that_act(SoundModel::String, dead);
    assert_eq!(acting, 0);
    let (acting, all) = ids_that_act(SoundModel::String, |id| !dead(id));
    assert_eq!(acting, all);
    let (acting, all) = ids_that_act(SoundModel::Synth, |id| !id.is_string());
    assert_eq!(acting, all);
    let (acting, _) = ids_that_act(SoundModel::Ride, |_| true);
    assert_eq!(acting, 3);
}

#[test]
fn on_a_string_the_lanes_of_the_oscillators_rest_and_those_of_the_string_drive() {
    let mut project = base();
    let targets = [p::osc(0, p::OSC_LEVEL), p::STRING_MUTE].map(|id| sound(None, id));
    let drives = |project: &Project| {
        targets
            .clone()
            .map(|t: LaneTarget| drives_a_parameter(project, &project.tracks[1], &t))
    };
    assert_eq!(drives(&project), [true, false]);
    let mut patch = project.patch(PatchId(2)).expect("patch").clone();
    patch.model = SoundModel::String;
    let (inverse, _) = project.apply(Edit::SetPatch { patch }).expect("set");
    assert_eq!(drives(&project), [false, true]);
    project.apply(inverse).expect("undone");
    assert_eq!(drives(&project), [true, false]);
}

/// A string at its defaults is not written to a file, so a changed default
/// would change how saved songs sound. These are frozen.
#[test]
fn the_ranges_and_defaults_are_part_of_the_file_format() {
    let want = [
        (0x80, 0.3, 20.0, 7.0),
        (0x81, 0.0, 1.0, 0.7),
        (0x82, 0.02, 0.5, 0.14),
        (0x83, 0.02, 0.45, 0.13),
        (0x84, 0.0, 1.0, 0.6),
        (0x85, 0.0, 1.0, 0.0),
        (0x86, 0.0, 10.0, 3.0),
        (0x87, 0.0, 1.0, 0.0),
        (0x88, 0.0, 1.0, 0.0),
        (0x89, 0.0, 1.0, 0.0),
    ];
    let rows = PATCH_PARAMS.iter().filter(|row| row.id.is_string());
    let got: Vec<_> = rows
        .clone()
        .map(|row| (row.id.0, row.min, row.max, row.default))
        .collect();
    assert_eq!(got, want);
    let log: Vec<u16> = rows
        .filter(|row| row.scale == ParamScale::Log)
        .map(|row| row.id.0)
        .collect();
    assert_eq!(log, [0x80], "only the decay is logarithmic");
}
