//! The screens of a ride sound: it offers only what acts on it.

use project::automation::{LaneTarget, TrackParam};
use project::ids::synth;
use project::patch::{PatchSpec, SoundModel};
use project::patch_param::PatchParamId;

use super::automation_panel::{add_lanes, app_of, lane, panel};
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

pub(super) fn screen(app: &App) -> InstrumentView {
    app.view().instrument.expect("the Instrument screen")
}

/// The labels of the list, headers left out.
pub(super) fn rows(app: &App) -> Vec<String> {
    let view = screen(app);
    let rows = view.rows.into_iter().filter(|r| !r.header);
    rows.map(|r| r.label).collect()
}

const OFFERED: [&str; 3] = ["Velocity sens", "Pan", "Trim"];

pub(super) fn assert_offers_the_ride_rows(app: &App) {
    let mut got = rows(app);
    got.sort_unstable();
    let mut want = OFFERED.map(String::from).to_vec();
    want.sort_unstable();
    assert_eq!(got, want);
}

pub(super) fn drawn(view: &InstrumentView) -> [bool; 5] {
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
    assert_picker_offers_the_ride_lanes(on_ride());
}

pub(super) fn assert_picker_offers_the_ride_lanes(mut app: App) {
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

/// A lane from before the ride stays, dimmed, and drives again after an undo.
#[test]
fn a_lane_that_a_ride_ignores_is_dimmed_and_says_why() {
    assert_dims_a_cutoff_lane(|app| choose(app, "Ride"));
}

/// Makes a cutoff lane on a synth sound, then turns the sound into a cymbal
/// with `to_cymbal` and undoes that.
pub(super) fn assert_dims_a_cutoff_lane(to_cymbal: fn(&mut App)) {
    let mut app = app_of((100, 30));
    let param = PatchParamId(synth::FILTER_CUTOFF_HZ);
    let cutoff = LaneTarget::Track(TrackParam::Sound { pad: None, param });
    add_lanes(&mut app, &[(cutoff, lane(&[(0, 500.0)]))]);
    press(&mut app, "3");
    to_cymbal(&mut app);
    press(&mut app, "1");
    press(&mut app, "A");
    let shown = |app: &App| {
        let panel = panel(app);
        (panel.dim, panel.title.ends_with("not in this sound"))
    };
    assert_eq!(shown(&app), (true, true));
    press(&mut app, "u");
    assert_eq!(shown(&app), (false, false));
}

#[test]
fn the_mod_page_says_that_slots_do_nothing_on_a_ride() {
    assert_mod_page_says_slots_do_nothing(on_ride());
}

pub(super) fn assert_mod_page_says_slots_do_nothing(mut app: App) {
    press(&mut app, "m");
    let page = screen(&app).matrix.expect("the Mod page");
    assert_eq!(
        page.reason.as_deref(),
        Some("Mod slots do nothing on this sound")
    );
    assert_eq!(page.always_on, None);
}

#[test]
fn a_ride_sound_is_the_preset_and_nothing_else() {
    let app = on_ride();
    let patch = &app.project.patches[0];
    let preset = project::patch::presets::factory()
        .into_iter()
        .find(|p| p.name == "Ride")
        .expect("Ride");
    assert_eq!(
        *patch,
        PatchSpec {
            id: patch.id,
            ..preset
        }
    );
    assert_eq!(patch.get_param(PatchParamId(0x0003)), Some(1.0));
}
