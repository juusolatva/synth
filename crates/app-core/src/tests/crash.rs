//! The screens of a crash sound: it offers what a ride offers.

use project::edit::Edit;
use project::patch::{PatchSpec, SoundModel};

use super::drum_grid::drum_app;
use super::instrument::on_instrument;
use super::press;
use super::ride::{
    assert_dims_a_cutoff_lane, assert_mod_page_says_slots_do_nothing, assert_offers_the_ride_rows,
    assert_picker_offers_the_ride_lanes, drawn, rows, screen,
};
use crate::App;

/// Makes the edited sound a crash, as loading a crash preset would.
fn make_crash(app: &mut App) {
    let spec = app.edited_patch_spec().expect("a sound").clone();
    let patch = PatchSpec {
        model: SoundModel::Crash,
        ..spec
    };
    assert!(app.edit("Sound", Edit::SetPatch { patch }, None));
}

/// The synth track of a new song, with a crash sound.
fn on_crash() -> App {
    let mut app = on_instrument();
    make_crash(&mut app);
    app
}

#[test]
fn a_crash_lists_its_three_settings_and_draws_no_plots() {
    let mut app = on_crash();
    assert_offers_the_ride_rows(&app);
    let view = screen(&app);
    assert!(!view.rows[view.selected].header, "the cursor is on a row");
    assert_eq!(drawn(&view), [false; 5]);
    press(&mut app, "u");
    assert!(rows(&app).len() > 20, "the synth's rows are back");
}

#[test]
fn a_crash_pad_lists_the_same() {
    let mut app = drum_app(Vec::new());
    press(&mut app, "3");
    for _ in 0..4 {
        press(&mut app, "K");
    }
    assert_eq!(screen(&app).patch_name, "Crash");
    make_crash(&mut app);
    assert_offers_the_ride_rows(&app);
    assert_eq!(drawn(&screen(&app)), [false; 5]);
}

#[test]
fn the_lane_picker_offers_only_what_acts_on_a_crash() {
    assert_picker_offers_the_ride_lanes(on_crash());
}

#[test]
fn a_lane_that_a_crash_ignores_is_dimmed_and_says_why() {
    assert_dims_a_cutoff_lane(make_crash);
}

#[test]
fn the_mod_page_says_that_slots_do_nothing_on_a_crash() {
    assert_mod_page_says_slots_do_nothing(on_crash());
}
