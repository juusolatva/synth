//! The percussion patch fields in project files (PLAN.md 3.7, 7.1): round
//! trips, absent when off, the version 2 rule and the clamp rules.

use project::ids::synth as p;
use project::patch::{NoiseEnvSpec, PatchSpec, PitchEnvSpec, preset_from_ron, preset_to_ron};
use project::patch_param::{PatchParamId, desc, log_or_off};
use project::{PROJECT_VERSION, Project, ProjectError, project_from_ron, project_to_ron};

/// The names the new fields are written under.
const NAMES: [&str; 7] = [
    "pitch_env",
    "level_env",
    "fixed_freq_hz",
    "hold_s",
    "attack_s: 0.04",
    "fm_depth",
    "fm_rate_hz",
];

fn project_with(patch: PatchSpec) -> Project {
    let mut project = Project::default();
    project.patches.push(patch);
    project.next_id = 1;
    project
}

/// One patch per percussion field, each with only that field off default.
fn one_field_each() -> Vec<PatchSpec> {
    let changes: [fn(&mut PatchSpec); 9] = [
        |s| s.pitch_env.amount_semis = 24.0,
        |s| s.pitch_env.decay_s = 0.2,
        |s| s.oscs[1].fixed_freq_hz = 185.0,
        |s| s.oscs[2].level_env.decay_s = 0.12,
        |s| s.noise.level_env.decay_s = 0.22,
        |s| s.noise.level_env.hold_s = 0.04,
        |s| s.noise.level_env.attack_s = 0.04,
        |s| s.noise.fm_depth = 0.1,
        |s| s.noise.fm_rate_hz = 1000.0,
    ];
    changes
        .iter()
        .map(|change| {
            let mut spec = PatchSpec::default();
            change(&mut spec);
            spec
        })
        .collect()
}

fn loaded_patch(text: &str) -> PatchSpec {
    project_from_ron(text).expect("loads").patches[0].clone()
}

#[test]
fn defaults_are_off() {
    let spec = PatchSpec::default();
    assert_eq!(
        spec.pitch_env,
        PitchEnvSpec {
            amount_semis: 0.0,
            decay_s: 0.05
        }
    );
    assert_eq!(
        spec.noise.level_env,
        NoiseEnvSpec {
            decay_s: 0.0,
            hold_s: 0.0,
            attack_s: 0.0
        }
    );
    assert_eq!((spec.noise.fm_depth, spec.noise.fm_rate_hz), (0.0, 300.0));
    for o in &spec.oscs {
        assert_eq!((o.fixed_freq_hz, o.level_env.decay_s), (0.0, 0.0));
    }
    assert!(!spec.uses_percussion());
}

#[test]
fn off_values_are_not_written_and_the_version_stays_one() {
    let text = project_to_ron(&project_with(PatchSpec::default()));
    let preset = preset_to_ron(&PatchSpec::default());
    for name in NAMES {
        assert!(!text.contains(name), "{name} in the project");
        assert!(!preset.contains(name), "{name} in the preset");
    }
    assert!(text.contains("version: 1,"), "{text}");
}

#[test]
fn each_field_round_trips_and_makes_the_file_version_two() {
    // Version 3 is for instrument channels; percussion alone stays 2.
    assert_eq!(PROJECT_VERSION, 10);
    for spec in one_field_each() {
        assert!(spec.uses_percussion());
        let text = project_to_ron(&project_with(spec.clone()));
        assert!(text.contains("version: 2,"), "{text}");
        assert!(NAMES.iter().any(|n| text.contains(n)), "{text}");
        let loaded = loaded_patch(&text);
        assert_eq!(loaded, spec);
        assert_eq!(project_to_ron(&project_with(loaded)), text);
        // Preset files stay version 1.
        let preset = preset_to_ron(&spec);
        assert!(preset.contains("version: 1,"));
        assert_eq!(preset_from_ron(&preset).unwrap(), spec);
    }
}

#[test]
fn a_file_newer_than_this_build_is_too_new() {
    let text = project_to_ron(&project_with(PatchSpec::default()));
    let next = PROJECT_VERSION + 1;
    let newer = text.replacen("version: 1,", &format!("version: {next},"), 1);
    assert!(matches!(
        project_from_ron(&newer),
        Err(ProjectError::TooNew(v)) if v == next
    ));
}

#[test]
fn log_or_off_stores_off_or_a_value_from_the_floor() {
    for (value, want) in [
        (-1.0, 0.0),
        (0.0, 0.0),
        (f32::NAN, 0.0),
        (f32::NEG_INFINITY, 0.0),
        (0.0001, 10.0),
        (10.0, 10.0),
        (440.0, 440.0),
        (f32::INFINITY, 20_000.0),
    ] {
        assert_eq!(log_or_off(value, 10.0..=20_000.0), want, "{value}");
    }
}

#[test]
fn set_param_applies_the_range_of_each_new_row() {
    let rows: [(u16, f32, f32); 9] = [
        // id, floor, max
        (p::osc(0, p::OSC_FIXED_HZ), 10.0, 20_000.0),
        (p::osc(0, p::OSC_ENV_DECAY_S), 0.001, 30.0),
        (p::NOISE_ENV_DECAY_S, 0.001, 30.0),
        (p::NOISE_ENV_HOLD_S, 0.001, 4.0),
        (p::NOISE_ENV_ATTACK_S, 0.001, 1.0),
        (p::NOISE_FM_DEPTH, 0.0, 0.5),
        (p::NOISE_FM_RATE_HZ, 10.0, 5000.0),
        (p::PITCH_ENV_DECAY_S, 0.001, 4.0),
        (p::PITCH_ENV_SEMIS, -48.0, 48.0),
    ];
    let mut spec = PatchSpec::default();
    for (id, floor, max) in rows {
        let id = PatchParamId(id);
        let name = desc(id).expect("a row").name;
        assert!(spec.set_param(id, 1.0e9), "{name}");
        assert_eq!(spec.get_param(id), Some(max), "{name}");
        spec.set_param(id, floor);
        assert_eq!(spec.get_param(id), Some(floor), "{name}");
        spec.set_param(id, f32::NAN);
        assert_eq!(
            spec.get_param(id),
            Some(desc(id).unwrap().default),
            "{name}"
        );
    }
}

#[test]
fn loading_clamps_the_new_fields() {
    let mut spec = PatchSpec::default();
    spec.pitch_env.amount_semis = 99.0;
    spec.pitch_env.decay_s = 0.0;
    spec.oscs[0].fixed_freq_hz = 3.0;
    spec.oscs[1].fixed_freq_hz = -5.0;
    spec.oscs[0].level_env.decay_s = 99.0;
    spec.noise.level_env.decay_s = 0.000_1;
    spec.noise.level_env.hold_s = 99.0;
    spec.noise.level_env.attack_s = 99.0;
    spec.noise.fm_depth = 3.0;
    spec.noise.fm_rate_hz = 0.0;
    let loaded = loaded_patch(&project_to_ron(&project_with(spec)));
    assert_eq!(loaded.pitch_env.amount_semis, 48.0);
    assert_eq!(loaded.pitch_env.decay_s, 0.001);
    assert_eq!(loaded.oscs[0].fixed_freq_hz, 10.0);
    assert_eq!(loaded.oscs[1].fixed_freq_hz, 0.0);
    assert_eq!(loaded.oscs[0].level_env.decay_s, 30.0);
    assert_eq!(loaded.noise.level_env.decay_s, 0.001);
    assert_eq!(loaded.noise.level_env.hold_s, 4.0);
    assert_eq!(loaded.noise.level_env.attack_s, 1.0);
    assert_eq!(
        (loaded.noise.fm_depth, loaded.noise.fm_rate_hz),
        (0.5, 10.0)
    );
}

#[test]
fn a_noise_decay_alone_writes_no_hold_or_attack() {
    let mut spec = PatchSpec::default();
    spec.noise.level_env.decay_s = 0.22;
    let text = project_to_ron(&project_with(spec));
    assert!(text.contains("decay_s: 0.22"), "{text}");
    assert!(!text.contains("hold_s"), "{text}");
    // The amp and filter envelopes have their own `attack_s`.
    let noise = text.split("noise: (").nth(1).expect("a noise source");
    let noise = noise.split("filter:").next().unwrap();
    assert!(!noise.contains("attack_s"), "{noise}");
}
