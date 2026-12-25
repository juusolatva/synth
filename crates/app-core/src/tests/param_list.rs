//! The shared parameter list: the row adapters for patch and effect
//! parameters, the stepping over both, and the typed entry target.

use engine::effects::param_descs;
use project::effect_param::ParamUnit;
use project::ids::synth;
use project::model::EffectKind;
use project::patch_param::{PatchParamId, desc};

use super::instrument::type_text;
use super::press;
use crate::param_list::{
    EntryTarget, ParamRow, ScaleKind, StepSize, UnitKind, format_value, parse_entry, stepped_value,
};
use crate::{App, VALUE_CHARS, default_song};

fn effect_row(kind: EffectKind, key: &str) -> ParamRow {
    let d = param_descs(kind)
        .iter()
        .find(|d| d.key == key)
        .expect("a parameter of the kind");
    ParamRow::from_effect(d)
}

#[test]
fn param_row_from_patch_matches_old_formatting() {
    let cutoff = ParamRow::from_patch(desc(PatchParamId(synth::FILTER_CUTOFF_HZ)).unwrap());
    assert_eq!(cutoff.unit, UnitKind::Hz);
    assert_eq!(cutoff.scale, ScaleKind::Log);
    assert_eq!(format_value(&cutoff, 1500.0), "1500 Hz");
    let attack = ParamRow::from_patch(desc(PatchParamId(synth::AMP_ATTACK_S)).unwrap());
    assert_eq!(format_value(&attack, 0.0125), "12.5 ms");
    assert_eq!(parse_entry(&attack, "10"), Ok(0.01));
    let wave = ParamRow::from_patch(desc(PatchParamId(synth::osc(0, synth::OSC_WAVE))).unwrap());
    assert_eq!(wave.unit, UnitKind::Choice);
    assert_eq!(format_value(&wave, 2.0), wave.choices[2]);
    assert_eq!(parse_entry(&wave, "sq"), Ok(3.0));
}

#[test]
fn param_row_from_effect_percent_and_choice() {
    let mix = effect_row(EffectKind::Delay, "mix");
    assert_eq!(mix.unit, UnitKind::Percent);
    assert_eq!(format_value(&mix, 0.3), "30.0 %");
    assert_eq!(
        parse_entry(&mix, "50"),
        Ok(0.5),
        "typed x100, stored fraction"
    );
    let mode = effect_row(EffectKind::Drive, "mode");
    assert_eq!(mode.unit, UnitKind::Choice);
    assert_eq!(format_value(&mode, 1.0), "HardClip");
    assert_eq!(parse_entry(&mode, "hard"), Ok(1.0));
    let names = [2.0, 3.0, 4.0, 5.0].map(|v| format_value(&mode, v));
    assert_eq!(names, ["Overdrive", "Distortion", "Fuzz", "OctaveFuzz"]);
    assert_eq!(parse_entry(&mode, "fuzz"), Ok(4.0));
    assert_eq!(parse_entry(&mode, "oct"), Ok(5.0));
    let speaker = effect_row(EffectKind::Cabinet, "type");
    assert_eq!(format_value(&speaker, 1.0), "1x12");
    assert_eq!(parse_entry(&speaker, "4x12"), Ok(3.0));
    let amp = effect_row(EffectKind::Cabinet, "amp");
    let names = [0.0, 1.0, 2.0, 3.0].map(|v| format_value(&amp, v));
    assert_eq!(names, ["None", "Clean", "Crunch", "Modern"]);
    assert_eq!(parse_entry(&amp, "mod"), Ok(3.0));
    let ratio = effect_row(EffectKind::Compressor, "ratio");
    assert_eq!(format_value(&ratio, 4.0), "4.0:1");
    let attack = effect_row(EffectKind::Compressor, "attack_ms");
    assert_eq!(format_value(&attack, 10.0), "10.0 ms");
    assert_eq!(
        parse_entry(&attack, "20"),
        Ok(20.0),
        "effect ms are stored as ms"
    );
}

/// A parameter row cuts its value to `VALUE_CHARS`, so a longer name of a
/// choice would be shown cut off.
#[test]
fn effect_choice_names_fit_the_value_column() {
    for kind in crate::mixer_inserts::INSERT_KINDS {
        for d in param_descs(kind) {
            let ParamUnit::Choice(names) = d.unit else {
                continue;
            };
            for name in names {
                assert!(name.chars().count() <= VALUE_CHARS, "{kind:?}: {name}");
            }
        }
    }
}

#[test]
fn stepped_value_log_and_linear_effect_rows() {
    let threshold = effect_row(EffectKind::Compressor, "threshold_db");
    assert_eq!(
        stepped_value(&threshold, -18.0, StepSize::Coarse, 1.0),
        -17.0
    );
    let fine = stepped_value(&threshold, -18.0, StepSize::Fine, -1.0);
    assert!(
        (fine + 18.1).abs() < 1e-4,
        "fine is a tenth of coarse: {fine}"
    );
    // A log row steps by the factor of its table (0.1 is x1.1).
    let time = effect_row(EffectKind::Delay, "time_ms");
    let up = stepped_value(&time, 250.0, StepSize::Coarse, 1.0);
    assert!((up - 275.0).abs() < 0.01, "{up}");
    let fine_up = stepped_value(&time, 250.0, StepSize::Fine, 1.0);
    assert!((fine_up - 252.5).abs() < 0.01, "{fine_up}");
    assert_eq!(
        stepped_value(&time, 4000.0, StepSize::Coarse, 1.0),
        time.max
    );
    assert_eq!(stepped_value(&time, 1.0, StepSize::Coarse, -1.0), time.min);
    let mode = effect_row(EffectKind::Drive, "mode");
    assert_eq!(stepped_value(&mode, 0.0, StepSize::Fine, 1.0), 1.0);
    assert_eq!(stepped_value(&mode, 1.0, StepSize::Coarse, 1.0), 2.0);
    assert_eq!(stepped_value(&mode, 5.0, StepSize::Coarse, 1.0), 5.0);
}

#[test]
fn entry_target_patch_param_unchanged() {
    let mut app = App::recording(default_song());
    press(&mut app, "3");
    assert!(app.ui.entry.is_none());
    press(&mut app, "enter");
    let entry = app.ui.entry.as_ref().expect("entry open");
    assert_eq!(entry.target, EntryTarget::PatchParam);
    type_text(&mut app, "12");
    assert_eq!(app.ui.entry.as_ref().map(|e| e.text.as_str()), Some("12"));
    press(&mut app, "esc");
    assert!(app.ui.entry.is_none());
    assert_eq!(app.view().mode, crate::Mode::Normal);
}
