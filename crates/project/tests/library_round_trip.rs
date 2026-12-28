//! Property test for the user's presets (PLAN.md 7.1): whatever the values of
//! a sound and its effects, saving and listing gives back the same.

use proptest::prelude::*;

use project::effect_param::param_descs;
use project::library::{Item, Library};
use project::model::{EffectKind, InsertModel};
use project::patch::{Chain, PatchSpec, Preset, presets};
use project::patch_param::PATCH_PARAMS;

const KINDS: [EffectKind; 10] = [
    EffectKind::Eq,
    EffectKind::Filter,
    EffectKind::Compressor,
    EffectKind::Delay,
    EffectKind::Reverb,
    EffectKind::Drive,
    EffectKind::Cabinet,
    EffectKind::Chorus,
    EffectKind::Phaser,
    EffectKind::Tremolo,
];

/// A value for a knob from `min` to `max`, sometimes a little out of range.
fn value((at, min, max): (f32, f32, f32)) -> f32 {
    min + at * (max - min)
}

fn at() -> impl Strategy<Value = f32> {
    -0.1f32..1.1
}

/// A factory sound with some of its parameters turned.
fn patch() -> impl Strategy<Value = PatchSpec> {
    let turn = (0..PATCH_PARAMS.len(), at());
    let turns = prop::collection::vec(turn, 0..60);
    (any::<prop::sample::Index>(), turns, ".{0,40}").prop_map(|(sound, turns, name)| {
        let mut patch = sound.get(&presets::factory()).clone();
        patch.name = name;
        for (param, at) in turns {
            let desc = &PATCH_PARAMS[param];
            patch.set_param(desc.id, value((at, desc.min, desc.max)));
        }
        patch
    })
}

fn effect() -> impl Strategy<Value = InsertModel> {
    let values = prop::collection::vec(prop::option::of(at()), 16);
    (0..KINDS.len(), any::<bool>(), values).prop_map(|(kind, bypass, values)| {
        let kind = KINDS[kind];
        let turned = param_descs(kind).iter().zip(values);
        InsertModel {
            kind,
            bypass,
            params: turned
                .filter_map(|(d, at)| Some((d.key.to_string(), value((at?, d.min, d.max)))))
                .collect(),
            ..InsertModel::default()
        }
    })
}

/// Saves `item` in a folder of its own and lists it.
fn saved_and_listed<T: Item + std::fmt::Debug>(item: &T, folder: &str) -> T {
    let name = format!("synth-round-trip-{folder}-{}", std::process::id());
    let dir = std::env::temp_dir().join(name);
    let library = Library::new(dir.clone());
    library.save_new(item).expect("saves");
    let listing = library.list();
    std::fs::remove_dir_all(dir).expect("removes");
    assert_eq!((listing.entries.len(), listing.unreadable.len()), (1, 0));
    listing.entries[0].item.clone()
}

proptest! {
    #![proptest_config(ProptestConfig {
        cases: 128,
        failure_persistence: None,
        ..ProptestConfig::default()
    })]

    #[test]
    fn a_saved_sound_is_listed_as_it_was(
        patch in patch(),
        effects in prop::collection::vec(effect(), 0..=4),
    ) {
        let sound = Preset { patch, effects };
        let mut want = sound.clone().normalized().expect("fits");
        let listed = saved_and_listed(&sound, "sound");
        if want.patch.name.trim().is_empty() {
            want.patch.name = "preset".into();
        }
        prop_assert_eq!(listed, want);
    }

    #[test]
    fn a_saved_chain_is_listed_as_it_was(
        name in "[a-z]{1,9}",
        effects in prop::collection::vec(effect(), 1..=4),
    ) {
        let chain = Chain { name, effects };
        let want = chain.clone().normalized().expect("fits");
        prop_assert_eq!(saved_and_listed(&chain, "chain"), want);
    }
}
