//! The Instrument screen: row navigation, stepping, typed entry, the view and
//! how edits interact with the picker, undo and saving (PLAN.md 6.4).

use engine::Command;
use project::ids::{ParamId, PatchId, synth};
use project::patch::PatchSpec;
use project::patch_param::{PATCH_PARAMS, PatchParamId, desc};

use super::{cleanup, press, sent, temp_path, type_command};
use crate::instrument_view::prompt;
use crate::param_list::{
    ParamRow, StepSize, UnitKind, format_value, parse_choice, parse_entry, parse_number,
    stepped_value,
};
use crate::{Action, App, Keymap, Mode, Scope, default_song};

const CUTOFF: u16 = synth::FILTER_CUTOFF_HZ;

/// A recording app on the Instrument screen.
pub(super) fn on_instrument() -> App {
    let mut app = App::recording(default_song());
    press(&mut app, "3");
    app
}

/// Moves the selection to the row labelled `label`.
pub(super) fn select_row(app: &mut App, label: &str) {
    app.ui.instrument.row = 0;
    for _ in 0..PATCH_PARAMS.len() {
        let v = app.view().instrument.expect("the Instrument screen");
        if v.rows[v.selected].label == label {
            return;
        }
        press(app, "j");
    }
    panic!("no row {label}");
}

/// The `SetParam` commands sent since `before` commands were sent.
fn params_since(app: &App, before: usize) -> Vec<(ParamId, f32)> {
    sent(app)[before..]
        .iter()
        .filter_map(|c| match c {
            Command::SetParam { id, value } => Some((*id, *value)),
            _ => None,
        })
        .collect()
}

/// The value of parameter `id` in the (only) patch.
fn value(app: &App, id: u16) -> f32 {
    app.project.patches[0].get_param(PatchParamId(id)).unwrap()
}

/// Presses `chord` and returns what it sent as `SetParam`.
fn press_params(app: &mut App, chord: &str) -> Vec<(ParamId, f32)> {
    let before = sent(app).len();
    press(app, chord);
    params_since(app, before)
}

pub(super) fn type_text(app: &mut App, text: &str) {
    for c in text.chars() {
        app.dispatch_key(crate::KeyChord::char(c));
    }
}

#[test]
fn param_navigation_skips_headers_and_clamps() {
    let mut app = on_instrument();
    let v = app.view().instrument.unwrap();
    assert!(v.rows[0].header, "the list starts with a header");
    assert_eq!(v.selected, 1);
    press(&mut app, "k");
    assert_eq!(
        app.view().instrument.unwrap().selected,
        1,
        "clamps at the top"
    );
    let mut jumps = Vec::new();
    let mut last = 1;
    for _ in 0..200 {
        press(&mut app, "j");
        let v = app.view().instrument.unwrap();
        assert!(!v.rows[v.selected].header);
        jumps.push(v.selected - last);
        last = v.selected;
    }
    assert!(jumps.contains(&2), "a header is skipped between sections");
    assert!(jumps.iter().all(|j| *j <= 2));
    let v = app.view().instrument.unwrap();
    assert_eq!(v.selected, v.rows.len() - 1, "clamps at the end");
    press(&mut app, "up");
    assert!(app.view().instrument.unwrap().selected < v.rows.len() - 1);
}

#[test]
fn coarse_fine_default_actions() {
    let mut app = on_instrument();
    select_row(&mut app, "Cutoff");
    let id = ParamId::synth(0, CUTOFF);
    let up = press_params(&mut app, "l");
    let want = 2000.0 * (1.0f32 / 3.0).exp2();
    assert_eq!(up.len(), 1, "one SetParam per press");
    assert_eq!(up[0].0, id);
    assert!((up[0].1 - want).abs() < 0.5, "{} vs {want}", up[0].1);
    assert_eq!(up[0].1, value(&app, CUTOFF));
    let down = press_params(&mut app, "H");
    assert_eq!(down.len(), 1);
    assert!((down[0].1 - up[0].1 * (-1.0f32 / 12.0).exp2()).abs() < 0.5);
}

#[test]
fn default_key_resets_and_is_idempotent() {
    let mut app = on_instrument();
    select_row(&mut app, "Cutoff");
    press(&mut app, "L");
    press(&mut app, "h");
    let reset = press_params(&mut app, "0");
    assert_eq!(reset, [(ParamId::synth(0, CUTOFF), 2000.0)]);
    assert!(
        press_params(&mut app, "0").is_empty(),
        "already at the default"
    );
}

#[test]
fn stepping_clamps_at_the_ends_and_steps_whole_numbers() {
    let mut app = on_instrument();
    select_row(&mut app, "Voices");
    assert!(press_params(&mut app, "l").is_empty(), "16 is the maximum");
    let down = press_params(&mut app, "H");
    assert_eq!(down, [(ParamId::synth(0, synth::VOICES), 15.0)]);
    select_row(&mut app, "Osc 1 Wave");
    let up = press_params(&mut app, "l");
    assert_eq!(up[0].1, 3.0, "Saw to Square");
    assert!(press_params(&mut app, "right").is_empty(), "Square is last");
}

fn log_desc() -> &'static project::patch_param::PatchParamDesc {
    desc(PatchParamId(CUTOFF)).unwrap()
}

#[test]
fn stepped_value_follows_the_scale() {
    let linear = desc(PatchParamId(synth::FILTER_RESONANCE)).unwrap();
    let (lin, log_row) = (
        ParamRow::from_patch(linear),
        ParamRow::from_patch(log_desc()),
    );
    let up = stepped_value(&lin, 0.5, StepSize::Coarse, 1.0);
    assert!((up - (0.5 + linear.coarse)).abs() < 1e-6);
    assert_eq!(stepped_value(&lin, 0.0, StepSize::Fine, -1.0), linear.min);
    let log = log_desc();
    assert_eq!(
        stepped_value(&log_row, log.max, StepSize::Coarse, 1.0),
        log.max
    );
    let down = stepped_value(&log_row, 1000.0, StepSize::Fine, -1.0);
    assert!((down - 1000.0 * (-1.0f32 / 12.0).exp2()).abs() < 0.01);
}

#[test]
fn typed_entry_commits_and_cancels() {
    let mut app = on_instrument();
    select_row(&mut app, "Cutoff");
    press(&mut app, "enter");
    assert_eq!(app.ui.mode, Mode::Text);
    assert_eq!(
        app.view().instrument.unwrap().entry.as_deref(),
        Some("Cutoff (Hz)> ")
    );
    type_text(&mut app, "15x00");
    assert_eq!(
        app.view().instrument.unwrap().entry.as_deref(),
        Some("Cutoff (Hz)> 1500"),
        "letters are not typed into a number"
    );
    press(&mut app, "backspace");
    type_text(&mut app, "0");
    let sent_params = press_params(&mut app, "enter");
    assert_eq!(sent_params, [(ParamId::synth(0, CUTOFF), 1500.0)]);
    assert_eq!(
        (app.ui.mode, app.view().instrument.unwrap().entry),
        (Mode::Normal, None)
    );
    // Esc cancels, ctrl-c too, and an empty backspace closes.
    for cancel in ["esc", "ctrl-c"] {
        press(&mut app, "enter");
        type_text(&mut app, "99");
        assert!(press_params(&mut app, cancel).is_empty());
        assert_eq!(app.ui.mode, Mode::Normal);
    }
    press(&mut app, "enter");
    press(&mut app, "backspace");
    assert_eq!(app.ui.mode, Mode::Normal);
    assert_eq!(value(&app, CUTOFF), 1500.0);
    assert!(!app.should_quit(), "ctrl-c in entry does not quit");
}

#[test]
fn typed_entry_plain_number_and_choice_prefix() {
    let mut app = on_instrument();
    let enter = |app: &mut App, label: &str, text: &str| {
        select_row(app, label);
        press(app, "enter");
        type_text(app, text);
        press(app, "enter");
    };
    enter(&mut app, "Amp attack", "250");
    assert_eq!(value(&app, synth::AMP_ATTACK_S), 0.25, "ms are stored as s");
    enter(&mut app, "Mode", "hp");
    assert_eq!(value(&app, synth::FILTER_MODE), 1.0);
    enter(&mut app, "Osc 1 Wave", "TRI");
    assert_eq!(value(&app, synth::osc(0, synth::OSC_WAVE)), 1.0);
    enter(&mut app, "Legato", "on");
    assert_eq!(value(&app, synth::LEGATO), 1.0);
    enter(&mut app, "Wave", "4");
    assert_eq!(value(&app, synth::LFO_WAVE), 4.0, "an index");
    enter(&mut app, "Cutoff", "-5");
    assert_eq!(value(&app, CUTOFF), desc(PatchParamId(CUTOFF)).unwrap().min);
}

#[test]
fn entry_error_goes_to_status() {
    let mut app = on_instrument();
    select_row(&mut app, "Cutoff");
    for text in ["-", "1e39", "1.2.3"] {
        press(&mut app, "enter");
        type_text(&mut app, text);
        assert!(press_params(&mut app, "enter").is_empty(), "{text}");
        assert_eq!(app.ui.mode, Mode::Normal);
        let status = app.view().status_message.unwrap();
        assert!(status.starts_with("Cutoff (Hz): Not a number"), "{status}");
    }
    assert_eq!(value(&app, CUTOFF), 2000.0);
    select_row(&mut app, "Wave");
    press(&mut app, "enter");
    type_text(&mut app, "s"); // Sine, Saw, Square, S&H
    press(&mut app, "enter");
    assert!(app.view().status_message.unwrap().contains("ambiguous"));
    assert_eq!(value(&app, synth::LFO_WAVE), 0.0);
}

#[test]
fn typed_entry_accepts_punctuation_in_choice_names() {
    let mut app = on_instrument();
    select_row(&mut app, "Wave");
    press(&mut app, "enter");
    type_text(&mut app, "S&H");
    assert_eq!(app.ui.entry.as_ref().map(|e| e.text.as_str()), Some("S&H"));
    press(&mut app, "enter");
    assert_eq!(value(&app, synth::LFO_WAVE), 4.0);
    let names = ["Sine", "Triangle", "Saw", "Square", "S&H"];
    assert_eq!(parse_choice(&names, "S&"), Ok(4.0));
    assert_eq!(parse_choice(&names, "s&h"), Ok(4.0));
}

#[test]
fn parse_helpers_accept_and_reject() {
    assert_eq!(parse_number(" 12.5 "), Ok(12.5));
    for bad in ["", "nan", "inf"] {
        assert!(parse_number(bad).is_err(), "{bad}");
    }
    let names = ["Sine", "Triangle", "Saw", "Square", "S&H"];
    assert_eq!(parse_choice(&names, "2"), Ok(2.0));
    assert_eq!(parse_choice(&names, "tr"), Ok(1.0));
    for bad in ["5", "s", "x", " "] {
        assert!(parse_choice(&names, bad).is_err(), "{bad:?}");
    }
    for text in ["x", "0", ""] {
        assert!(parse_choice(&[], text).is_err(), "{text:?}");
    }
    let attack = desc(PatchParamId(synth::AMP_ATTACK_S)).unwrap();
    assert_eq!(parse_entry(&ParamRow::from_patch(attack), "10"), Ok(0.01));
}

#[test]
fn revalidate_after_undo_clamps_row() {
    let mut app = on_instrument();
    app.set_viewport(crate::Viewport {
        inst_rows: 5,
        ..app.ui.viewport
    });
    let last = app.view().instrument.unwrap().rows.len() - 1;
    let full = app.view().instrument.unwrap().rows.len();
    for _ in 0..200 {
        press(&mut app, "j");
    }
    let one_osc = PatchSpec {
        oscs: vec![PatchSpec::default().oscs[0].clone()],
        ..PatchSpec::default()
    };
    let one = crate::Action::PickerOpen;
    app.dispatch(one);
    app.ui.picker.as_mut().unwrap().purpose =
        crate::ui_model::PickerPurpose::Patch(vec![crate::ui_model::PickChoice::Patch(Box::new(
            project::patch::Preset {
                patch: PatchSpec {
                    name: "One".into(),
                    ..one_osc
                },
                effects: Vec::new(),
            },
        ))]);
    press(&mut app, "enter");
    let v = app.view().instrument.unwrap();
    assert!(v.rows.len() < full, "hidden oscillator rows");
    assert_eq!(v.selected, v.rows.len() - 1, "the row is clamped");
    assert!(
        (v.first..v.first + 5).contains(&v.selected),
        "the clamped row is visible: first {} selected {}",
        v.first,
        v.selected
    );
    press(&mut app, "u");
    let v = app.view().instrument.unwrap();
    assert_eq!(v.rows.len(), full);
    assert!(v.selected <= last);
    for _ in 0..200 {
        press(&mut app, "j");
    }
    press(&mut app, "ctrl-r");
    let v = app.view().instrument.unwrap();
    assert_eq!(v.selected, v.rows.len() - 1, "redo clamps too");
}

#[test]
fn instrument_view_only_built_on_instrument_screen() {
    let mut app = App::recording(default_song());
    for key in ["1", "2", "4"] {
        press(&mut app, key);
        assert!(app.view().instrument.is_none(), "screen {key}");
    }
    press(&mut app, "3");
    let v = app.view().instrument.unwrap();
    assert_eq!(
        (v.patch_name.as_str(), v.track_name.as_str()),
        ("Init", "Track 1")
    );
    assert_eq!(v.shared_by_tracks, 1);
    for curve in [&v.env_amp, &v.env_filter, &v.filter] {
        assert_eq!(curve.points.len(), 120);
        assert!(curve.points.iter().all(|p| (0.0..=1.0).contains(p)));
    }
    assert_eq!(v.wave.points.len(), 64);
    assert_eq!(v.env_amp.marks.len(), 2);
    assert_eq!(v.filter.marks.len(), 1);
}

#[test]
fn view_value_text_formats() {
    let app = on_instrument();
    let v = app.view().instrument.unwrap();
    let text = |label: &str| {
        let row = v.rows.iter().find(|r| r.label == label).unwrap();
        (row.value_text.clone(), row.is_default)
    };
    let cases = [
        ("Cutoff", "2000 Hz"),
        ("Amp attack", "5.0 ms"),
        ("Amp release", "250 ms"),
        ("Osc 1 Cents", "-7 ct"),
        ("Osc 1 Wave", "Saw"),
        ("Legato", "Off"),
        ("Voices", "16"),
        ("Trim", "-3.0 dB"),
        ("Env to cutoff", "2.00 oct"),
    ];
    for (label, want) in cases {
        assert_eq!(text(label).0, want, "{label}");
    }
    assert!(text("Cutoff").1, "the default is marked");
    let sections: Vec<_> = v
        .rows
        .iter()
        .filter(|r| r.header)
        .map(|r| r.label.as_str())
        .collect();
    assert_eq!(
        sections,
        ["GLOBAL", "OSC", "FILTER", "ENV", "LFO", "LFO 2", "MOD"]
    );
    let cutoff = v.rows.iter().find(|r| r.label == "Cutoff").unwrap();
    assert!(cutoff.fill > 0.0 && cutoff.fill < 1.0);
}

#[test]
fn display_units_convert_and_round_trip() {
    assert_eq!(UnitKind::Ms.to_display(0.25), 250.0);
    assert_eq!(UnitKind::Ms.to_stored(250.0), 0.25);
    assert_eq!(UnitKind::Hz.to_display(440.0), 440.0);
    let glide = desc(PatchParamId(synth::GLIDE_S)).unwrap();
    assert_eq!(
        format_value(&ParamRow::from_patch(glide), 1500.0),
        "1500 ms"
    );
    assert_eq!(prompt(glide), "Glide (ms)> ");
    let wave = desc(PatchParamId(synth::osc(1, synth::OSC_WAVE))).unwrap();
    assert_eq!(prompt(wave), "Osc 2 Wave (0-3 or name)> ");
}

#[test]
fn the_filter_curve_follows_the_cutoff_and_the_wave_the_selected_oscillator() {
    let mut app = on_instrument();
    select_row(&mut app, "Cutoff");
    let before = app.view().instrument.unwrap();
    press(&mut app, "l");
    press(&mut app, "l");
    let after = app.view().instrument.unwrap();
    assert_ne!(before.filter, after.filter);
    assert!(after.filter.marks[0] > before.filter.marks[0]);
    select_row(&mut app, "Osc 3 Wave"); // a square
    let square = app.view().instrument.unwrap().wave;
    select_row(&mut app, "Osc 1 Wave"); // a saw
    assert_ne!(square, app.view().instrument.unwrap().wave);
}

#[test]
fn help_lists_instrument_bindings() {
    let mut app = on_instrument();
    press(&mut app, "?");
    let help = app.view().help.unwrap().groups;
    assert_eq!(help[0].scope, Scope::Instrument);
    for action in Action::ALL.into_iter().filter(|a| a.is_instrument()) {
        assert!(
            help[0].entries.iter().any(|e| e.action == action),
            "{action} is not in the help"
        );
    }
    let chords = |a| {
        help[0]
            .entries
            .iter()
            .find(|e| e.action == a)
            .unwrap()
            .chords
            .clone()
    };
    assert_eq!(chords(Action::ParamCoarseUp), "l/right");
    assert_eq!(chords(Action::PickerOpen), "p");
}

#[test]
fn keymap_default_has_no_duplicates_or_unknown_actions() {
    // `from_toml` rejects duplicate chords and unknown actions per table.
    let km = Keymap::from_toml(crate::DEFAULT_KEYMAP_TOML).unwrap();
    let bound: Vec<_> = km
        .bindings(Mode::Normal, Scope::Instrument)
        .into_iter()
        .map(|(_, a)| a)
        .collect();
    for action in Action::ALL.into_iter().filter(|a| a.is_instrument()) {
        assert!(bound.contains(&action), "{action} is unbound");
    }
    assert_eq!(Keymap::from_toml(&km.to_toml()).unwrap(), km);
}

#[test]
fn picker_switch_after_param_edit_undo_restores_value() {
    let mut app = on_instrument();
    select_row(&mut app, "Cutoff");
    press(&mut app, "l");
    let edited = app.project.patches[0].clone();
    assert_ne!(
        edited,
        PatchSpec {
            id: PatchId(1),
            ..PatchSpec::default()
        }
    );
    press(&mut app, "p");
    press(&mut app, "j");
    press(&mut app, "enter");
    assert_ne!(app.project.patches[0].name, "Init", "a preset was loaded");
    press(&mut app, "u");
    assert_eq!(
        app.project.patches[0], edited,
        "undo restores the edited value"
    );
}

#[test]
fn edited_patch_survives_save_and_load() {
    let mut app = on_instrument();
    select_row(&mut app, "Cutoff");
    press(&mut app, "l");
    select_row(&mut app, "Amp release");
    press(&mut app, "H");
    select_row(&mut app, "Glide");
    press(&mut app, "l");
    select_row(&mut app, "Legato");
    press(&mut app, "l");
    let edited = app.project.patches[0].clone();
    let path = temp_path("instrument-save");
    type_command(&mut app, &format!("w {}", path.display()));
    assert!(!app.is_dirty(), "saved");
    let loaded = crate::load_song(&path).unwrap();
    cleanup(&path);
    assert_eq!(loaded.patches[0], edited);
}

#[test]
fn status_line_shows_text_mode() {
    let mut app = on_instrument();
    assert!(app.view().status.starts_with("NORMAL  Inst"));
    press(&mut app, "enter");
    assert!(
        app.view().status.starts_with("TEXT  Inst"),
        "{}",
        app.view().status
    );
    press(&mut app, "esc");
    assert!(app.view().status.starts_with("NORMAL"));
}

#[test]
fn held_key_is_one_undo_step_and_one_final_set_param() {
    let mut app = on_instrument();
    select_row(&mut app, "Osc 1 Semis");
    let semis = synth::osc(0, synth::OSC_SEMIS);
    let baseline = value(&app, semis);
    let before = sent(&app).len();
    for i in 0..200 {
        app.set_now_ms(i * 2); // repeats well inside the 500 ms window
        press(&mut app, "L");
    }
    assert_eq!(params_since(&app, before).len(), 200, "one per press");
    let before = sent(&app).len();
    press(&mut app, "u");
    assert_eq!(
        params_since(&app, before),
        [(ParamId::synth(0, semis), baseline)],
        "one SetParam with the exact baseline"
    );
    assert_eq!(value(&app, semis), baseline);
    press(&mut app, "u");
    assert_eq!(
        app.view().status_message.as_deref(),
        Some("Nothing to undo")
    );
}

#[test]
fn a_pause_starts_a_new_undo_step() {
    let mut app = on_instrument();
    select_row(&mut app, "Cutoff");
    let baseline = value(&app, CUTOFF);
    press(&mut app, "l");
    let first = value(&app, CUTOFF);
    app.set_now_ms(5000);
    press(&mut app, "l");
    press(&mut app, "u");
    assert_eq!(value(&app, CUTOFF), first);
    press(&mut app, "u");
    assert_eq!(value(&app, CUTOFF), baseline);
}

#[test]
fn command_stays_32_bytes() {
    assert!(std::mem::size_of::<Command>() <= 32);
}

#[test]
fn edits_mark_the_song_dirty_and_a_failed_step_does_not() {
    let mut app = on_instrument();
    select_row(&mut app, "Voices");
    press(&mut app, "l"); // already 16
    assert!(!app.is_dirty());
    press(&mut app, "h");
    assert!(app.is_dirty());
}
