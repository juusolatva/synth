//! `project::patch_param::PATCH_PARAMS` against the engine's `SynthPatch`
//! (PLAN.md 3.7): every row's default is the engine default, its range
//! survives `sanitized()` unchanged, and values past it are clamped to the
//! bounds. `project` cannot depend on `engine`, so the ranges are literal
//! there and this test is what keeps them honest.

use engine::synth::{SynthPatch, compile_patch};
use project::patch::PatchSpec;
use project::patch_param::{PATCH_PARAMS, ParamScale, ParamUnit, PatchParamDesc};

/// `SynthPatch::default()` with row `d` set to `v` (not sanitized).
fn with(d: &PatchParamDesc, v: f32) -> (SynthPatch, bool) {
    let mut patch = SynthPatch::default();
    let accepted = patch.set(d.id.0, d.engine_value(v));
    (patch, accepted)
}

fn is_choice(d: &PatchParamDesc) -> bool {
    matches!(d.unit, ParamUnit::Choice(_) | ParamUnit::Toggle)
}

fn check_row(d: &PatchParamDesc) -> Result<(), String> {
    check_default(d)?;
    check_bounds_survive(d)?;
    check_ends_are_steps(d)?;
    if is_choice(d) {
        return Ok(());
    }
    check_outside_is_clamped(d)
}

fn check_default(d: &PatchParamDesc) -> Result<(), String> {
    let (at_default, accepted) = with(d, d.default);
    if !accepted {
        return Err(format!(
            "{}: SynthPatch::set refuses id {:#06x}",
            d.name, d.id.0
        ));
    }
    if at_default != SynthPatch::default() {
        return Err(format!(
            "{}: default {} is not the engine default",
            d.name, d.default
        ));
    }
    Ok(())
}

fn check_bounds_survive(d: &PatchParamDesc) -> Result<(), String> {
    for bound in [d.min, d.max] {
        let (patch, _) = with(d, bound);
        if patch.sanitized() != patch {
            return Err(format!(
                "{}: bound {bound} is changed by sanitized()",
                d.name
            ));
        }
    }
    if with(d, d.min).0 == with(d, d.max).0 {
        return Err(format!("{}: min and max set the same engine value", d.name));
    }
    Ok(())
}

/// On a stepped row the top and bottom values are real steps (the engine
/// clamps a voice count itself, so a too-wide bound would pass otherwise).
fn check_ends_are_steps(d: &PatchParamDesc) -> Result<(), String> {
    let top_is_step = with(d, d.max).0 != with(d, d.max - 1.0).0;
    let bottom_is_step = with(d, d.min).0 != with(d, d.min + 1.0).0;
    let both_steps = top_is_step && bottom_is_step;
    if d.scale == ParamScale::Stepped && !both_steps {
        return Err(format!(
            "{}: the end of the range is not a distinct step",
            d.name
        ));
    }
    Ok(())
}

fn check_outside_is_clamped(d: &PatchParamDesc) -> Result<(), String> {
    let span = d.max - d.min;
    for (outside, bound) in [(d.min - span, d.min), (d.max + span, d.max)] {
        if with(d, outside).0.sanitized() != with(d, bound).0.sanitized() {
            return Err(format!("{}: {outside} is not clamped to {bound}", d.name));
        }
    }
    Ok(())
}

/// The first error found in `table`.
fn check_table(table: &[PatchParamDesc]) -> Result<(), String> {
    table.iter().try_for_each(check_row)
}

#[test]
fn table_matches_synth_patch_defaults_and_bounds() {
    check_table(PATCH_PARAMS).unwrap();
    // The model default compiles to the engine default, so the two agree.
    assert_eq!(compile_patch(&PatchSpec::default()), SynthPatch::default());
}

#[test]
fn table_ids_accepted_by_synth_patch_set() {
    let mut patch = SynthPatch::default();
    for d in PATCH_PARAMS {
        assert!(patch.set(d.id.0, d.default), "{}", d.name);
    }
    assert!(!patch.set(0x7777, 0.0), "an unknown id is refused");
}

#[test]
fn table_consistency_detects_a_changed_bound() {
    for (name, change) in [
        (
            "Cutoff",
            (|d: &mut PatchParamDesc| d.max = 30_000.0) as fn(&mut PatchParamDesc),
        ),
        ("Resonance", |d| d.max = 0.99),
        ("Trim", |d| d.min = -90.0),
        ("Glide", |d| d.default = 0.5),
        ("Voices", |d| d.max = 17.0),
    ] {
        let mut table = PATCH_PARAMS.to_vec();
        let row = table.iter_mut().find(|d| d.name == name).expect(name);
        change(row);
        assert!(
            check_table(&table).is_err(),
            "{name}: a changed bound went unnoticed"
        );
    }
}
