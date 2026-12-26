//! The parameter keys and ranges the `project` tests copy (they cannot depend
//! on `engine`) equal the engine's parameter tables.

#[path = "../../project/tests/common/fx.rs"]
mod fx;

use engine::effects::param_descs;

#[test]
fn copied_keys_equal_param_descs() {
    for (kind, keys) in fx::KEYS {
        let descs = param_descs(kind);
        assert_eq!(keys.len(), descs.len(), "{kind:?}: parameter count");
        for (i, ((key, lo, hi), d)) in keys.iter().zip(descs).enumerate() {
            assert_eq!(*key, d.key, "{kind:?} #{i}: key");
            assert_eq!((*lo, *hi), (d.min, d.max), "{kind:?} {key}: range");
        }
    }
}

#[test]
fn every_kind_is_listed_once() {
    use project::model::EffectKind::*;
    for kind in [Eq, Filter, Compressor, Delay, Reverb, Drive, Cabinet] {
        assert_eq!(fx::KEYS.iter().filter(|(k, _)| *k == kind).count(), 1);
        assert!(!fx::keys_of(kind).is_empty());
    }
}

#[test]
fn insert_from_uses_only_real_in_range_keys() {
    for (kind, _) in fx::KEYS {
        for seed in 0..64u32 {
            let insert = fx::insert_from(kind, seed.wrapping_mul(0x9E37_79B9));
            for (key, v) in &insert.params {
                let idx = engine::effects::param_index(kind, key).expect("a real key");
                let d = &param_descs(kind)[usize::from(idx)];
                assert!((d.min..=d.max).contains(v), "{kind:?} {key} = {v}");
            }
        }
    }
}
