//! The screens of a crash sound: it offers what a ride offers. And the app
//! gets the buffers of a song with a crash under way.

use std::sync::Arc;
use std::time::{Duration, Instant};

use engine::crash::CrashBank;
use engine::{Engine, EngineConfig};

use project::Project;
use project::edit::Edit;
use project::patch::{PatchSpec, SoundModel};

use super::drum_grid::drum_app;
use super::instrument::on_instrument;
use super::ride::{
    assert_dims_a_cutoff_lane, assert_mod_page_says_slots_do_nothing, assert_offers_the_ride_rows,
    assert_picker_offers_the_ride_lanes, drawn, rows, screen,
};
use super::{one_bar_song, press};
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

/// An app on a real engine at `rate`, which no other test uses.
fn running_at(rate: u32, project: Project) -> (App, Engine) {
    let (engine, handle) = Engine::new(EngineConfig { sample_rate: rate });
    let app = App::with_audio(project, None, handle, "test device".into());
    (app, engine)
}

/// The first buffer is enough to see that the app asked for them; that all of
/// them follow is tested in the engine. The limit only ends a hang: with
/// coverage counted on a busy runner, a buffer takes many seconds.
fn assert_fills(bank: &CrashBank) {
    let start = Instant::now();
    while bank.ready() == 0 {
        assert!(start.elapsed() < Duration::from_secs(300), "not prepared");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn loading_a_song_with_a_crash_prepares_its_buffers() {
    let mut song = one_bar_song();
    for patch in &mut song.patches {
        patch.model = SoundModel::Crash;
    }
    let bank = engine::crash::bank(33_001);
    let _app = running_at(33_001, song);
    assert_fills(&bank);
}

#[test]
fn a_song_without_a_crash_prepares_nothing() {
    let bank = engine::crash::bank(33_003);
    let (mut app, engine) = running_at(33_003, one_bar_song());
    let patch = PatchSpec {
        name: "Another".into(),
        ..app.edited_patch_spec().expect("a sound").clone()
    };
    assert!(app.edit("Sound", Edit::SetPatch { patch }, None));
    drop(app);
    drop(engine);
    // Preparing keeps the bank for live playing, beyond the app and engine.
    assert_eq!(Arc::strong_count(&bank), 1);
}

#[test]
fn an_edit_that_brings_the_first_crash_prepares_the_buffers() {
    let bank = engine::crash::bank(33_002);
    let (mut app, _engine) = running_at(33_002, one_bar_song());
    make_crash(&mut app);
    assert_fills(&bank);
}
