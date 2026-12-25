//! The rows of unison, the noise colour and LFO sync on the Sound page, and
//! those the page does not offer yet.

use project::ids::synth;
use project::patch::{LfoSync, ModDest, ModSlot, ModSlots, ModSource, NoiseKind};
use project::patch_param::{PATCH_PARAMS, PatchParamId, Section, desc};

use super::instrument::{on_instrument, select_row, type_text};
use super::press;
use crate::App;
use crate::instrument_view::{prompt, row_label};
use crate::param_list::{ParamRow, format_value, parse_entry};

fn row(id: u16) -> ParamRow {
    ParamRow::from_patch(desc(PatchParamId(id)).expect("a row"))
}

fn typed(app: &mut App, label: &str, text: &str) {
    select_row(app, label);
    press(app, "enter");
    type_text(app, text);
    press(app, "enter");
}

#[test]
fn every_choice_name_types_to_itself() {
    for d in PATCH_PARAMS {
        let row = ParamRow::from_patch(d);
        for (i, name) in row.choices.iter().enumerate() {
            assert_eq!(parse_entry(&row, name), Ok(i as f32), "{} {name}", d.name);
        }
    }
    let sync = row(synth::LFO_SYNC);
    assert_eq!(parse_entry(&sync, "1/4"), Ok(6.0));
    assert_eq!(parse_entry(&sync, "1/4d"), Ok(5.0));
    assert!(parse_entry(&sync, "1/").is_err(), "a start of many names");
}

#[test]
fn each_source_destination_and_colour_has_its_own_name() {
    use ModDest as D;
    use ModSource as S;
    let choices = |id| row(id).choices.to_vec();
    let slot = |field| choices(synth::mod_slot(0, field));
    let sources = [
        (S::Off, "-"),
        (S::Lfo1, "LFO 1"),
        (S::Lfo2, "LFO 2"),
        (S::AmpEnv, "Amp env"),
        (S::FilterEnv, "Filter env"),
        (S::ModEnv, "Mod env"),
        (S::Velocity, "Velocity"),
        (S::Key, "Key"),
    ];
    assert_eq!(sources.map(|(source, _)| source), S::ALL);
    assert_eq!(slot(synth::ModField::From), sources.map(|(_, name)| name));
    assert_eq!(slot(synth::ModField::Via), sources.map(|(_, name)| name));
    let destinations = [
        (D::Off, "-"),
        (D::Pitch, "Pitch"),
        (D::Osc1Pitch, "Osc 1 pitch"),
        (D::Osc2Pitch, "Osc 2 pitch"),
        (D::Osc3Pitch, "Osc 3 pitch"),
        (D::Cutoff, "Cutoff"),
        (D::Resonance, "Resonance"),
        (D::PulseWidth, "Pulse width"),
        (D::Osc1Level, "Osc 1 level"),
        (D::Osc2Level, "Osc 2 level"),
        (D::Osc3Level, "Osc 3 level"),
        (D::NoiseLevel, "Noise level"),
        (D::Volume, "Volume"),
        (D::Pan, "Pan"),
        (D::Lfo1Rate, "LFO 1 rate"),
        (D::Lfo2Rate, "LFO 2 rate"),
    ];
    assert_eq!(destinations.map(|(to, _)| to), D::ALL);
    let shown = destinations.map(|(_, name)| name);
    assert_eq!(slot(synth::ModField::To), shown);
    assert_eq!(choices(synth::NOISE_KIND), ["White", "Pink"]);
}

#[test]
fn an_amount_is_shown_and_typed_in_percent() {
    let amount = row(synth::mod_slot(0, synth::ModField::Amount));
    assert_eq!(format_value(&amount, -0.25), "-25.0 %");
    assert_eq!(parse_entry(&amount, "12.5"), Ok(0.125));
}

#[test]
fn unison_noise_colour_and_sync_are_set_from_the_list() {
    let mut app = on_instrument();
    typed(&mut app, "Osc 2 Unison", "7");
    typed(&mut app, "Osc 2 Uni detune", "25");
    typed(&mut app, "Uni spread", "0.8");
    typed(&mut app, "Noise colour", "pink");
    typed(&mut app, "Sync", "1/8");
    let patch = &app.project.patches[0];
    assert_eq!(patch.oscs[1].unison.voices, 7);
    assert_eq!(patch.oscs[1].unison.detune_cents, 25.0);
    assert_eq!(patch.unison_spread, 0.8);
    assert_eq!(patch.noise.kind, NoiseKind::Pink);
    assert_eq!(patch.lfo.sync, LfoSync::N1_8);
    assert_eq!(patch.mods, ModSlots::default());
}

#[test]
fn what_only_the_mod_slots_use_is_not_offered_yet() {
    let app = on_instrument();
    let offered: Vec<_> = app.edited_rows().collect();
    assert!(
        offered
            .iter()
            .all(|d| !matches!(d.section, Section::Lfo2 | Section::Matrix))
    );
    assert!(offered.iter().all(|d| !d.name.starts_with("Mod ")));
    // All the rest is: LFO 2, the mod envelope and eight slots are missing.
    assert_eq!(offered.len(), PATCH_PARAMS.len() - 5 - 4 - 32);
}

#[test]
fn a_row_of_the_second_lfo_is_named_with_it_outside_the_list() {
    let rate = desc(PatchParamId(synth::LFO2_RATE_HZ)).unwrap();
    assert_eq!(row_label(rate), "LFO 2 rate");
    assert_eq!(prompt(rate), "LFO 2 rate (Hz)> ");
    let fade = desc(PatchParamId(synth::LFO2_FADE_S)).unwrap();
    assert_eq!(row_label(fade), "LFO 2 fade in");
}

/// The selected row's value as the list shows it.
fn shown_value(app: &App) -> String {
    let inst = app.view().instrument.expect("the Instrument screen");
    inst.rows[inst.selected].value_text.clone()
}

#[test]
fn a_synced_lfo_says_so_on_its_rate_row_and_keeps_the_rate() {
    let mut app = on_instrument();
    typed(&mut app, "Sync", "1/8");
    select_row(&mut app, "Rate");
    assert_eq!(shown_value(&app), "synced");
    let before = app.project.patches[0].lfo.rate_hz;
    press(&mut app, "l");
    assert!(app.project.patches[0].lfo.rate_hz > before);
    assert_eq!(shown_value(&app), "synced");
    typed(&mut app, "Sync", "off");
    select_row(&mut app, "Rate");
    assert!(shown_value(&app).ends_with("Hz"));
}

#[test]
fn the_mod_envelope_is_drawn_while_a_slot_reads_it() {
    let mut app = on_instrument();
    let curves = |app: &App| {
        let inst = app.view().instrument.expect("the Instrument screen");
        (inst.env_amp, inst.env_mod)
    };
    let (amp, none) = curves(&app);
    assert!(none.points.is_empty());
    let patch = &mut app.project.patches[0];
    patch.mod_env.release_s = 30.0;
    // Scaled by the envelope, but it moves nothing yet.
    patch.mods.0[3] = ModSlot {
        from: ModSource::Lfo1,
        to: ModDest::Off,
        amount: 0.5,
        via: ModSource::ModEnv,
    };
    assert_eq!(curves(&app), (amp.clone(), none));
    app.project.patches[0].mods.0[3].to = ModDest::Cutoff;
    let (shorter, drawn) = curves(&app);
    assert_eq!(drawn.points.len(), shorter.points.len());
    assert!(
        shorter.marks[1] < amp.marks[1],
        "one time axis, which now ends with the longer mod envelope"
    );
}
