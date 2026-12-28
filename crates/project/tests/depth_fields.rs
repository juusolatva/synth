//! Unison, pink noise, LFO sync, LFO 2, the mod envelope and the mod slots:
//! left out of a file at their defaults, and file version 5 once one is used
//! or a lane names one of their parameters (PLAN.md 7.1).

use project::automation::{AutoLane, AutoPoint, LaneTarget, TrackParam, param_info};
use project::ids::synth as p;
use project::model::Project;
use project::patch::{
    LfoSync, ModDest, ModSlot, ModSource, NoiseKind, PatchSpec, preset_from_ron, preset_to_ron,
};
use project::patch_param::{PATCH_PARAMS, PatchParamId};
use project::{ProjectError, project_from_ron, project_to_ron};

mod common;

const NAMES: [&str; 6] = ["unison", "lfo2", "mod_env", "mods", "sync", "Pink"];

fn project_with(patch: PatchSpec) -> Project {
    let mut project = common::base();
    project.patches[0] = PatchSpec {
        id: project.patches[0].id,
        ..patch
    };
    project
}

/// One patch per new field, only that field off its default.
fn one_field_each() -> Vec<PatchSpec> {
    let changes: [fn(&mut PatchSpec); 10] = [
        |s| s.oscs[1].unison.voices = 7,
        |s| s.oscs[0].unison.detune_cents = 20.0,
        |s| s.unison_spread = 0.0,
        |s| s.noise.kind = NoiseKind::Pink,
        |s| s.lfo.sync = LfoSync::N1_4,
        |s| s.lfo2.rate_hz = 0.5,
        |s| s.lfo2.sync = LfoSync::N4_1,
        |s| s.mod_env.sustain = 0.0,
        |s| s.mods.0[0].amount = 0.5,
        |s| {
            s.mods.0[5] = ModSlot {
                from: ModSource::Key,
                to: ModDest::Pan,
                amount: -1.0,
                via: ModSource::AmpEnv,
            };
        },
    ];
    changes
        .into_iter()
        .map(|change| {
            let mut spec = PatchSpec::default();
            change(&mut spec);
            spec
        })
        .collect()
}

#[test]
fn defaults_are_not_written_and_the_version_stays_one() {
    let text = project_to_ron(&project_with(PatchSpec::default()));
    let preset = preset_to_ron(&PatchSpec::default());
    for name in NAMES.into_iter().chain(["unison_spread"]) {
        assert!(!text.contains(name), "{name} in the project");
        assert!(!preset.contains(name), "{name} in the preset");
    }
    assert!(text.contains("version: 1,"), "{text}");
}

#[test]
fn each_field_round_trips_and_makes_the_file_version_five() {
    for spec in one_field_each() {
        assert!(spec.uses_depth());
        let text = project_to_ron(&project_with(spec.clone()));
        assert!(text.contains("version: 5,"), "{text}");
        let loaded = project_from_ron(&text).unwrap();
        let patch = &loaded.patches[0];
        assert_eq!(
            PatchSpec {
                id: spec.id,
                ..patch.clone()
            },
            spec
        );
        assert_eq!(project_to_ron(&loaded), text);
        // Preset files stay version 1.
        let preset = preset_to_ron(&spec);
        assert!(preset.contains("version: 1,"), "{preset}");
        assert_eq!(preset_from_ron(&preset).unwrap(), spec);
    }
}

#[test]
fn a_loaded_patch_is_clamped_and_a_ninth_slot_is_refused() {
    let mut spec = PatchSpec::default();
    spec.oscs[0].unison.voices = 40;
    spec.mods.0[2].amount = 7.0;
    let text = project_to_ron(&project_with(spec));
    let patch = &project_from_ron(&text).unwrap().patches[0];
    assert_eq!(patch.oscs[0].unison.voices, 8);
    assert_eq!(patch.mods.0[2].amount, 1.0);
    let nine = text.replacen("mods: [", &format!("mods: [{}", "(), ".repeat(6)), 1);
    assert_ne!(nine, text);
    assert!(matches!(
        project_from_ron(&nine),
        Err(ProjectError::Parse(_))
    ));
}

/// The ids this file version added, as the table has them.
fn new_ids() -> Vec<u16> {
    let old = |id: u16| match p::split_osc(id) {
        Some((_, field)) => field <= p::OSC_ENV_DECAY_S,
        None => {
            id <= p::NOISE_FM_RATE_HZ || (0x10..=0x33).contains(&id) || {
                (p::LFO_WAVE..=p::LFO_FADE_S).contains(&id)
                    || (p::FILTER_ENV_OCT..=p::PITCH_ENV_DECAY_S).contains(&id)
            }
        }
    };
    // The string's came later, with version 9.
    let ids = PATCH_PARAMS.iter().filter(|d| !d.id.is_string());
    ids.map(|d| d.id.0).filter(|&id| !old(id)).collect()
}

#[test]
fn a_lane_on_a_new_parameter_makes_the_file_version_five() {
    let new = new_ids();
    // 6 unison, spread and colour, 4 mod envelope, 6 sync and LFO 2, 32 slot rows.
    assert_eq!(new.len(), 6 + 2 + 4 + 6 + 32);
    for row in PATCH_PARAMS {
        let param = PatchParamId(row.id.0);
        let target = TrackParam::Sound { pad: None, param };
        let Some(info) = param_info(&LaneTarget::Track(target), None) else {
            continue;
        };
        let mut project = project_with(PatchSpec::default());
        let points = vec![AutoPoint {
            tick: 0,
            value: info.default,
            hold: false,
        }];
        let lane = AutoLane {
            points,
            ..AutoLane::default()
        };
        project.tracks[0].automation.insert(target, lane);
        let version = if row.id.is_string() {
            9
        } else if new.contains(&row.id.0) {
            5
        } else {
            4
        };
        let text = project_to_ron(&project);
        let header = format!("version: {version},");
        assert!(text.contains(&header), "{}: {text}", row.name);
        assert_eq!(project_from_ron(&text).unwrap(), project, "{}", row.name);
    }
}

#[test]
fn only_the_amount_of_a_mod_slot_takes_a_lane() {
    for slot in 0..p::MOD_SLOTS {
        for field in [
            p::ModField::From,
            p::ModField::To,
            p::ModField::Amount,
            p::ModField::Via,
        ] {
            let param = PatchParamId(p::mod_slot(slot, field));
            let target = LaneTarget::Track(TrackParam::Sound { pad: None, param });
            assert_eq!(
                param_info(&target, None).is_some(),
                field == p::ModField::Amount,
                "slot {slot} {field:?}"
            );
        }
    }
}
