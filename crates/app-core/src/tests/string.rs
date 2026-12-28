//! The screens of a string sound: what it offers, what it leaves out and
//! what it says about the routings that do nothing on it.

use project::automation::{LaneTarget, TrackParam};
use project::edit::Edit;
use project::ids::synth;
use project::patch::{ModDest, ModSlot, ModSource, PatchSpec, SoundModel};
use project::patch_param::PatchParamId;

use super::automation_panel::{add_lanes, app_of, lane, panel};
use super::drum_grid::drum_app;
use super::instrument::{on_instrument, select_row};
use super::kit_ops::choose;
use super::own_sounds::{Home, save_as, type_text};
use super::press;
use crate::{App, InstrumentView};

/// Gives the edited sound the string as a preset load would, with `change`.
fn make_string(app: &mut App, change: impl FnOnce(&mut PatchSpec)) {
    let mut patch = app.edited_patch_spec().expect("a sound").clone();
    patch.model = SoundModel::String;
    change(&mut patch);
    assert!(app.edit("Sound", Edit::SetPatch { patch }, None));
}

/// The synth track of a new song, with a string sound.
fn on_string() -> App {
    let mut app = on_instrument();
    make_string(&mut app, |_| {});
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

/// The names the lane picker offers on the track of the cursor.
fn offered_lanes(app: &mut App) -> Vec<String> {
    for key in ["1", "A", "a"] {
        press(app, key);
    }
    let items = app.view().picker.expect("the picker").items;
    items.iter().map(|i| i.trim().to_owned()).collect()
}

fn has(list: &[String], name: &str) -> bool {
    list.iter().any(|item| item == name)
}

const STRING_ROWS: [&str; 10] = [
    "Decay",
    "Brightness",
    "Pick position",
    "Pickup position",
    "Pick hardness",
    "Palm mute",
    "Beating",
    "Uneven picking",
    "Ringing strings",
    "Feedback",
];

#[test]
fn a_string_lists_its_section_and_no_oscillator() {
    let app = on_string();
    let view = screen(&app);
    let headers: Vec<_> = view.rows.iter().filter(|r| r.header).collect();
    let headers: Vec<_> = headers.iter().map(|r| r.label.as_str()).collect();
    // NOISE, not OSC: only the noise rows are under it.
    assert_eq!(
        headers,
        [
            "GLOBAL", "STRING", "NOISE", "FILTER", "ENV", "LFO", "LFO 2", "MOD"
        ]
    );
    let rows = rows(&app);
    for row in STRING_ROWS {
        assert!(has(&rows, row), "{row} in {rows:?}");
    }
    // The noise rows stay; nothing of an oscillator does.
    assert!(has(&rows, "Noise"), "{rows:?}");
    for row in ["Uni spread", "LFO to pulse width", "Noise FM depth"] {
        assert!(!has(&rows, row), "{row} in {rows:?}");
    }
    assert!(!rows.iter().any(|r| r.starts_with("Osc ")), "{rows:?}");
}

#[test]
fn a_string_draws_envelopes_and_filter_but_no_wave() {
    let view = screen(&on_string());
    assert!(!view.env_amp.points.is_empty());
    assert!(!view.env_filter.points.is_empty());
    assert!(!view.filter.points.is_empty());
    assert!(view.wave.points.is_empty());
}

#[test]
fn the_lane_picker_names_string_parameters_for_a_lane() {
    let mut app = on_string();
    let got = offered_lanes(&mut app);
    for name in [
        "String decay",
        "Brightness",
        "Pick position",
        "Pickup pos",
        "Pick hardness",
        "Palm mute",
        "Beating",
        "Uneven pick",
        "Ringing",
        "Feedback",
    ] {
        assert!(has(&got, name), "{name} in {got:?}");
    }
    assert!(!has(&got, "Osc 1 level"), "{got:?}");
}

#[test]
fn a_string_pad_has_no_ringing_strings() {
    let mut app = drum_app(Vec::new());
    press(&mut app, "3");
    make_string(&mut app, |_| {});
    let rows = rows(&app);
    assert!(has(&rows, "Feedback"), "{rows:?}");
    for row in ["Ringing strings", "Voices", "Glide"] {
        assert!(!has(&rows, row), "{row} in {rows:?}");
    }
    let lanes = offered_lanes(&mut app);
    assert!(lanes.iter().any(|l| l.ends_with("Feedback")), "{lanes:?}");
    assert!(!lanes.iter().any(|l| l.ends_with("Ringing")), "{lanes:?}");
}

/// A lane of the oscillators stays, dimmed, and drives again after an undo.
#[test]
fn a_lane_that_a_string_ignores_is_dimmed_and_comes_back_on_undo() {
    let mut app = app_of((100, 30));
    let param = PatchParamId(synth::osc(0, synth::OSC_LEVEL));
    let level = LaneTarget::Track(TrackParam::Sound { pad: None, param });
    add_lanes(&mut app, &[(level, lane(&[(0, 0.5)]))]);
    press(&mut app, "3");
    make_string(&mut app, |_| {});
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

/// The Mod page of a string whose first slot moves `to` from LFO 1.
fn mod_page(to: ModDest, change: impl FnOnce(&mut PatchSpec)) -> crate::MatrixView {
    let mut app = on_instrument();
    make_string(&mut app, |patch| {
        patch.mods.0[0] = ModSlot {
            from: ModSource::Lfo1,
            to,
            amount: 0.5,
            ..ModSlot::default()
        };
        change(patch);
    });
    press(&mut app, "m");
    screen(&app).matrix.expect("the Mod page")
}

#[test]
fn the_mod_page_says_what_does_nothing_on_a_string() {
    let pitch = "oscillator pitch does nothing on a string; Pitch does";
    let level = "oscillator level does nothing on a string";
    let width = "pulse width does nothing on a string";
    for (to, reason) in [
        (ModDest::Osc1Pitch, Some(pitch)),
        (ModDest::Osc3Pitch, Some(pitch)),
        (ModDest::Osc2Level, Some(level)),
        (ModDest::PulseWidth, Some(width)),
        (ModDest::Pitch, None),
        (ModDest::Cutoff, None),
        (ModDest::NoiseLevel, None),
    ] {
        assert_eq!(mod_page(to, |_| {}).reason.as_deref(), reason, "{to:?}");
    }
}

#[test]
fn a_string_without_oscillators_still_has_a_pitch_to_move() {
    let page = mod_page(ModDest::Pitch, |patch| patch.oscs.clear());
    assert_eq!(page.reason, None);
}

#[test]
fn the_fixed_lfo_to_pulse_width_is_not_on_for_a_string() {
    // Only that routing and a slot to an oscillator read LFO 1, and neither
    // is heard, so the rate of LFO 1 is not either.
    let mut app = on_instrument();
    make_string(&mut app, |patch| {
        patch.routing.lfo_to_pw = 0.5;
        patch.routing.lfo_to_pitch_semis = 0.0;
        patch.routing.lfo_to_cutoff_oct = 0.0;
        patch.routing.lfo_to_amp = 0.0;
        let slot = |from, to| ModSlot {
            from,
            to,
            amount: 0.5,
            ..ModSlot::default()
        };
        patch.mods.0[0] = slot(ModSource::Lfo2, ModDest::Lfo1Rate);
        patch.mods.0[1] = slot(ModSource::Lfo1, ModDest::Osc1Pitch);
    });
    press(&mut app, "m");
    let page = screen(&app).matrix.expect("the Mod page");
    assert_eq!(
        page.reason.as_deref(),
        Some("nothing uses LFO 1, so its rate is not heard")
    );
    let on = page.always_on.expect("the fixed routings");
    assert!(
        !on.iter().any(|line| line.contains("Pulse width")),
        "{on:?}"
    );
}

#[test]
fn an_own_string_sound_is_saved_and_loaded_with_its_model_and_settings() {
    let home = Home::new();
    let mut app = home.start();
    make_string(&mut app, |_| {});
    for (row, value) in [("Brightness", "0.25"), ("Feedback", "0.5")] {
        select_row(&mut app, row);
        press(&mut app, "enter");
        type_text(&mut app, value);
        press(&mut app, "enter");
    }
    let saved = app.edited_patch_spec().expect("a sound").string.clone();
    assert_eq!((saved.brightness, saved.feedback), (0.25, 0.5));
    save_as(&mut app, "My String");
    let mut next = home.start();
    choose(&mut next, "My String");
    let loaded = next.edited_patch_spec().expect("a sound");
    assert_eq!(loaded.model, SoundModel::String);
    assert_eq!(loaded.string, saved);
}
