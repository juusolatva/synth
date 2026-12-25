//! The screens of a ride sound: it offers only what acts on it.

use project::patch::{PatchSpec, SoundModel};
use project::patch_param::PatchParamId;

use super::drum_grid::drum_app;
use super::instrument::on_instrument;
use super::kit_ops::choose;
use super::press;
use crate::{App, InstrumentView};

/// The synth track of a new song, given the ride preset.
fn on_ride() -> App {
    let mut app = on_instrument();
    choose(&mut app, "Ride");
    app
}

fn screen(app: &App) -> InstrumentView {
    app.view().instrument.expect("the Instrument screen")
}

/// The labels of the list, headers left out.
fn rows(app: &App) -> Vec<String> {
    let view = screen(app);
    let rows = view.rows.into_iter().filter(|r| !r.header);
    rows.map(|r| r.label).collect()
}

const OFFERED: [&str; 3] = ["Velocity sens", "Pan", "Trim"];

fn assert_offers_the_ride_rows(app: &App) {
    let mut got = rows(app);
    got.sort_unstable();
    let mut want = OFFERED.map(String::from).to_vec();
    want.sort_unstable();
    assert_eq!(got, want);
}

fn drawn(view: &InstrumentView) -> [bool; 5] {
    [
        &view.env_amp,
        &view.env_filter,
        &view.env_mod,
        &view.filter,
        &view.wave,
    ]
    .map(|curve| !curve.points.is_empty())
}

#[test]
fn a_ride_lists_its_three_settings_and_draws_no_plots() {
    let mut app = on_instrument();
    press(&mut app, "ctrl-e");
    for _ in 0..30 {
        press(&mut app, "j");
    }
    choose(&mut app, "Ride");
    assert_eq!(app.project.patches[0].model, SoundModel::Ride);
    assert_offers_the_ride_rows(&app);
    let view = screen(&app);
    assert!(!view.rows[view.selected].header, "the cursor is on a row");
    assert_eq!(view.first, 0);
    assert_eq!(drawn(&view), [false; 5]);
    press(&mut app, "u");
    assert!(rows(&app).len() > 20, "the synth's rows are back");
    assert_eq!(drawn(&screen(&app)), [true, true, false, true, true]);
}

#[test]
fn a_ride_pad_lists_the_same() {
    let mut app = drum_app(Vec::new());
    press(&mut app, "3");
    for _ in 0..5 {
        press(&mut app, "K");
    }
    assert_eq!(screen(&app).patch_name, "Ride");
    assert_offers_the_ride_rows(&app);
}

#[test]
fn the_lane_picker_offers_only_what_acts_on_a_ride() {
    let mut app = on_ride();
    for key in ["1", "A", "a"] {
        press(&mut app, key);
    }
    let items = app.view().picker.expect("the picker").items;
    // the track's own, then the three of the sound
    let want = [
        "Fader",
        "Pan",
        "Trim",
        "Velocity sens",
        "Sound pan",
        "Sound trim",
    ];
    let got: Vec<&str> = items.iter().map(|i| i.trim()).collect();
    assert_eq!(got, want);
}

#[test]
fn the_mod_page_says_that_slots_do_nothing_on_a_ride() {
    let mut app = on_ride();
    press(&mut app, "m");
    let page = screen(&app).matrix.expect("the Mod page");
    assert_eq!(
        page.reason.as_deref(),
        Some("Mod slots do nothing on this sound")
    );
    assert!(page.always_on.is_empty());
}

#[test]
fn a_ride_sound_is_the_preset_and_nothing_else() {
    let app = on_ride();
    let patch = &app.project.patches[0];
    let preset = project::patch::presets::factory().pop().expect("presets");
    assert_eq!(
        *patch,
        PatchSpec {
            id: patch.id,
            ..preset
        }
    );
    assert_eq!(patch.get_param(PatchParamId(0x0003)), Some(1.0));
}
