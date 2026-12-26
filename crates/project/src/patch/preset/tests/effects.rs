//! The effects of a preset file, and comparing effect chains.

use std::collections::BTreeMap;

use super::super::*;
use crate::automation::AutoLane;
use crate::model::{EffectKind, SidechainModel};

fn effect(kind: EffectKind, params: &[(&str, f32)]) -> InsertModel {
    InsertModel {
        kind,
        params: params.iter().map(|&(k, v)| (k.to_string(), v)).collect(),
        ..InsertModel::default()
    }
}

fn guitar() -> Preset {
    Preset {
        patch: PatchSpec {
            name: "Test Guitar".to_string(),
            ..PatchSpec::default()
        },
        effects: vec![
            effect(EffectKind::Drive, &[("drive_db", 24.0), ("mode", 1.0)]),
            InsertModel {
                bypass: true,
                ..effect(EffectKind::Delay, &[("mix", 0.2)])
            },
        ],
    }
}

#[test]
fn effects_round_trip_in_a_version_two_file() {
    let preset = guitar();
    let text = preset.to_ron();
    assert!(text.contains("version: 2,"), "{text}");
    assert_eq!(Preset::from_ron(&text), Ok(preset.clone()));
    assert_eq!(preset_from_ron(&text), Ok(preset.patch));
}

#[test]
fn a_preset_without_effects_is_a_version_one_file_without_the_list() {
    let text = preset_to_ron(&PatchSpec::default());
    assert!(text.contains("version: 1,"), "{text}");
    assert!(!text.contains("effects"), "{text}");
    assert_eq!(Preset::from_ron(&text).map(|p| p.effects), Ok(Vec::new()));
}

#[test]
fn an_effect_list_is_read_whatever_older_version_the_file_names() {
    for version in ["", "version: 0,", "version: 1,"] {
        let text = format!(r#"(format: "synth-patch", {version} effects: [(kind: Reverb)])"#);
        let preset = Preset::from_ron(&text).expect("loads");
        assert_eq!(preset.effects, vec![effect(EffectKind::Reverb, &[])]);
    }
}

fn refused(change: impl FnOnce(&mut Vec<InsertModel>)) -> String {
    let mut preset = guitar();
    change(&mut preset.effects);
    let error = Preset::from_ron(&preset.to_ron()).expect_err("refused");
    assert!(matches!(error, PresetError::Effects(_)), "{error:?}");
    error.to_string()
}

#[test]
fn more_than_a_channel_takes_is_refused() {
    let four = vec![InsertModel::default(); 4];
    let mut preset = guitar();
    preset.effects = four.clone();
    assert!(Preset::from_ron(&preset.to_ron()).is_ok());
    let message = refused(|e| *e = vec![InsertModel::default(); 5]);
    assert_eq!(message, "preset effects: at most 4 are supported");
}

#[test]
fn sidechains_and_lanes_are_refused() {
    let message = refused(|e| e[0].sidechain = Some(SidechainModel::default()));
    assert!(message.contains("sidechain"), "{message}");
    let message = refused(|e| {
        e[0].automation = BTreeMap::from([("mix".to_string(), AutoLane::default())]);
    });
    assert!(message.contains("automation"), "{message}");
}

#[test]
fn values_are_clamped_and_unusable_ones_dropped() {
    let mut preset = guitar();
    preset.effects = vec![effect(
        EffectKind::Drive,
        &[
            ("drive_db", 99.0),
            ("mix", -1.0),
            ("output_db", f32::NAN),
            ("from_the_future", 7.0),
        ],
    )];
    let loaded = Preset::from_ron(&preset.to_ron()).expect("loads");
    let want = effect(
        EffectKind::Drive,
        &[("drive_db", 36.0), ("mix", 0.0), ("from_the_future", 7.0)],
    );
    assert_eq!(loaded.effects, vec![want]);
}

#[test]
fn a_value_at_its_default_is_the_same_as_one_left_out() {
    let bare = [effect(EffectKind::Drive, &[])];
    let spelled = [effect(EffectKind::Drive, &[("drive_db", 12.0)])];
    assert!(same_chain(&bare, &spelled));
    assert!(same_chain(&[], &[]));
}

#[test]
fn a_changed_chain_is_not_the_same() {
    let chain = guitar().effects;
    assert!(same_chain(&chain, &chain.clone()));
    let changes: [fn(&mut Vec<InsertModel>); 5] = [
        |c| {
            c[0].params.insert("drive_db".to_string(), 23.0);
        },
        |c| c[0].bypass = true,
        |c| c.swap(0, 1),
        |c| {
            c.pop();
        },
        |c| c[1].kind = EffectKind::Reverb,
    ];
    for (at, change) in changes.into_iter().enumerate() {
        let mut other = chain.clone();
        change(&mut other);
        assert!(!same_chain(&chain, &other), "change {at}");
    }
}
