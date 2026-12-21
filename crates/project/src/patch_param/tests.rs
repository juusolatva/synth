use std::collections::BTreeSet;

use super::*;

fn id_of(d: &PatchParamDesc) -> PatchParamId {
    d.id
}

#[test]
fn patch_param_table_ids_unique() {
    let ids: BTreeSet<u16> = PATCH_PARAMS.iter().map(|d| d.id.0).collect();
    assert_eq!(ids.len(), PATCH_PARAMS.len(), "duplicate id");
    assert_eq!(PATCH_PARAMS.len(), TABLE_LEN);
    // Display order: sections never go back.
    assert!(
        PATCH_PARAMS
            .windows(2)
            .all(|w| w[0].section <= w[1].section)
    );
    for d in PATCH_PARAMS {
        assert_eq!(desc(d.id), Some(d));
        assert!(d.min < d.max, "{}", d.name);
        assert!((d.min..=d.max).contains(&d.default), "{}", d.name);
        assert!(
            d.coarse > 0.0 && d.fine > 0.0 && d.fine <= d.coarse,
            "{}",
            d.name
        );
        if d.scale == ParamScale::Log {
            assert!(
                d.min > 0.0,
                "{}: a log row needs a positive minimum",
                d.name
            );
        }
        assert_eq!(d.osc, p::split_osc(d.id.0).map(|(i, _)| i), "{}", d.name);
    }
    assert_eq!(desc(PatchParamId(0xFFFF)), None);
}

#[test]
fn table_defaults_match_the_default_patch() {
    let patch = PatchSpec::default();
    for d in PATCH_PARAMS {
        assert_eq!(patch.get_param(d.id), Some(d.default), "{}", d.name);
    }
}

#[test]
fn get_set_round_trip_every_row() {
    let mut patch = PatchSpec::default();
    for d in PATCH_PARAMS {
        let ends = [d.min, d.max, (d.min + d.max) / 2.0, d.default];
        for v in ends {
            assert!(patch.set_param(d.id, v), "{}", d.name);
            let want = d.clamp(v);
            let got = patch.get_param(d.id).unwrap();
            if d.id.0 == p::GLIDE_S {
                assert!(
                    (got - want).abs() <= want * 1e-6,
                    "{}: {got} vs {want}",
                    d.name
                );
            } else {
                assert_eq!(got, want, "{} at {v}", d.name);
            }
        }
    }
}

#[test]
fn glide_unit_conversion() {
    let mut patch = PatchSpec {
        glide_ms: 250.0,
        ..PatchSpec::default()
    };
    assert_eq!(patch.get_param(PatchParamId(p::GLIDE_S)), Some(0.25));
    assert!(patch.set_param(PatchParamId(p::GLIDE_S), 0.5));
    assert_eq!(patch.glide_ms, 500.0);
    // A value read back writes the same milliseconds, also where one multiply
    // and divide would be off by an ulp.
    for ms in [3.3_f32, 80.0, 0.1, 1234.5678, 9999.0] {
        patch.glide_ms = ms;
        let s = patch.get_param(PatchParamId(p::GLIDE_S)).unwrap();
        patch.glide_ms = 0.0;
        patch.set_param(PatchParamId(p::GLIDE_S), s);
        assert!(
            (patch.glide_ms - ms).abs() <= ms * 2e-7,
            "{ms} -> {}",
            patch.glide_ms
        );
    }
    // Past the range the row clamps (10 s).
    patch.set_param(PatchParamId(p::GLIDE_S), 99.0);
    assert_eq!(patch.glide_ms, 10_000.0);
}

#[test]
fn set_param_clamps_and_nan_takes_default() {
    let mut patch = PatchSpec::default();
    for d in PATCH_PARAMS {
        let span = d.max - d.min;
        for v in [d.min - span, d.max + span, f32::INFINITY, f32::NEG_INFINITY] {
            patch.set_param(d.id, v);
            let got = patch.get_param(d.id).unwrap();
            assert!((d.min..=d.max).contains(&got), "{} at {v}: {got}", d.name);
        }
        patch.set_param(d.id, f32::NAN);
        let got = patch.get_param(d.id).unwrap();
        assert!(
            (got - d.default).abs() <= d.default.abs() * 1e-6,
            "{}",
            d.name
        );
    }
    // Stepped rows round.
    patch.set_param(PatchParamId(p::VOICES), 3.6);
    assert_eq!(patch.voices, 4);
    patch.set_param(PatchParamId(p::osc(0, p::OSC_WAVE)), 1.4);
    assert_eq!(patch.oscs[0].wave, Wave::Triangle);
}

#[test]
fn unknown_ids_and_missing_oscillators_are_refused() {
    let mut patch = PatchSpec::default();
    patch.oscs.truncate(1);
    let missing = PatchParamId(p::osc(2, p::OSC_LEVEL));
    assert_eq!(patch.get_param(missing), None);
    assert!(!patch.set_param(missing, 0.5));
    assert!(!patch.set_param(PatchParamId(0x7777), 0.5));
    assert_eq!(patch.oscs.len(), 1);
    let rows: Vec<_> = rows_for(&patch).map(id_of).collect();
    assert!(!rows.contains(&missing));
    assert!(rows.contains(&PatchParamId(p::osc(0, p::OSC_LEVEL))));
    assert_eq!(rows_for(&PatchSpec::default()).count(), PATCH_PARAMS.len());
}

#[test]
fn coalesce_keys_do_not_collide() {
    let a = PatchParamId(p::FILTER_CUTOFF_HZ).coalesce_key(PatchId(1));
    let b = PatchParamId(p::FILTER_CUTOFF_HZ).coalesce_key(PatchId(2));
    let c = PatchParamId(p::FILTER_DRIVE).coalesce_key(PatchId(1));
    assert!(a != b && a != c && b != c);
    assert_eq!(a >> 62, 1, "disjoint from the velocity keys (bit 63)");
    assert_eq!(
        PatchParamId(0xFFFF).coalesce_key(PatchId(u32::MAX)) >> 62,
        1
    );
}

#[test]
fn clamp_params_fixes_out_of_range_and_keeps_in_range_bits() {
    let mut spec = PatchSpec {
        trim_db: 20.0,
        glide_ms: 1.5,
        ..PatchSpec::default()
    };
    spec.filter.cutoff_hz = f32::NAN;
    spec.clamp_params();
    let trim = desc(PatchParamId(p::TRIM_DB)).unwrap();
    let cutoff = desc(PatchParamId(p::FILTER_CUTOFF_HZ)).unwrap();
    assert_eq!(spec.trim_db, trim.clamp(20.0));
    assert_eq!(spec.filter.cutoff_hz, cutoff.clamp(f32::NAN));
    assert_eq!(spec.glide_ms.to_bits(), 1.5f32.to_bits());
}

#[test]
fn edit_and_undo_restore_a_loaded_out_of_range_value() {
    use crate::edit::Edit;
    let mut project = crate::model::Project::default();
    project.patches.push(PatchSpec {
        trim_db: 20.0,
        ..PatchSpec::default()
    });
    crate::validate::validate_and_normalize(&mut project).unwrap();
    let loaded = project.clone();
    assert!(loaded.patches[0].trim_db <= 12.0, "load clamps");
    let (inverse, _) = project
        .apply(Edit::SetPatchParam {
            patch: loaded.patches[0].id,
            id: PatchParamId(p::TRIM_DB),
            value: -3.0,
        })
        .unwrap();
    project.apply(inverse).unwrap();
    assert_eq!(project, loaded);
}
