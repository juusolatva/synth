//! The percussion rows of the Instrument screen (PLAN.md 6.4): stepping a row
//! that can be off, its text, typed entry and value bar.

use project::file::project_to_ron;
use project::ids::synth;
use project::patch_param::{PatchParamId, desc};

use super::instrument::{on_instrument, select_row, type_text};
use super::pointer_instrument::{down_bar, drag_bar, inst_app, up_bar};
use super::press;
use crate::App;
use crate::geom_inst::LAST_BAR_CELL;
use crate::param_list::{
    ParamRow, StepSize, entry_accepts, fill, format_value, parse_entry, stepped_value,
    value_at_fill,
};

const FIXED: u16 = synth::osc(0, synth::OSC_FIXED_HZ);

fn row(id: u16) -> ParamRow {
    ParamRow::from_patch(desc(PatchParamId(id)).expect("a row"))
}

fn stored(app: &App, id: u16) -> f32 {
    app.project.patches[0].get_param(PatchParamId(id)).unwrap()
}

/// `(id, floor, on, max)` of the rows that can be off.
const ROWS: [(u16, f32, f32, f32); 5] = [
    (FIXED, 10.0, 100.0, 20_000.0),
    (synth::osc(0, synth::OSC_ENV_DECAY_S), 0.001, 0.1, 30.0),
    (synth::NOISE_ENV_DECAY_S, 0.001, 0.1, 30.0),
    (synth::NOISE_ENV_HOLD_S, 0.001, 0.02, 4.0),
    (synth::NOISE_ENV_ATTACK_S, 0.001, 0.005, 1.0),
];

#[test]
fn stepping_goes_from_off_to_on_and_from_the_floor_to_off() {
    for (id, floor, on, _) in ROWS {
        let row = row(id);
        for size in [StepSize::Coarse, StepSize::Fine] {
            assert_eq!(stepped_value(&row, 0.0, size, 1.0), on);
            assert_eq!(stepped_value(&row, 0.0, size, -1.0), 0.0);
            assert_eq!(stepped_value(&row, floor, size, -1.0), 0.0);
            // Down from just above the floor stops at the floor first.
            assert_eq!(stepped_value(&row, floor * 1.001, size, -1.0), floor);
            assert!(stepped_value(&row, floor, size, 1.0) > floor);
        }
        let up = stepped_value(&row, on, StepSize::Coarse, 1.0);
        assert!((up / on - 0.25f32.exp2()).abs() < 1e-4, "{up}");
    }
}

#[test]
fn off_is_shown_and_typed_as_a_word_or_zero() {
    for (id, floor, ..) in ROWS {
        let row = row(id);
        assert_eq!(format_value(&row, 0.0), "off");
        assert_ne!(format_value(&row, floor), "off");
        assert_eq!(parse_entry(&row, "off"), Ok(0.0));
        assert_eq!(parse_entry(&row, " OFF "), Ok(0.0));
        assert_eq!(parse_entry(&row, "0"), Ok(0.0));
        assert!("off0.5".chars().all(|c| entry_accepts(&row, c)));
    }
    let cutoff = self::row(synth::FILTER_CUTOFF_HZ);
    assert!(!entry_accepts(&cutoff, 'o'));
    assert!(parse_entry(&cutoff, "off").is_err());
}

#[test]
fn the_bar_is_empty_when_off_and_a_log_axis_after_its_first_cell() {
    let step = 1.0 / f32::from(LAST_BAR_CELL);
    for (id, floor, _, max) in ROWS {
        let row = row(id);
        assert_eq!(fill(&row, 0.0), 0.0);
        assert!((fill(&row, floor) - step).abs() < 1e-6);
        assert!((fill(&row, max) - 1.0).abs() < 1e-6);
        let middle = fill(&row, (floor * max).sqrt());
        assert!((middle - (1.0 + step) / 2.0).abs() < 1e-4, "{middle}");
        assert_eq!(value_at_fill(&row, 0.0), 0.0);
        assert_eq!(value_at_fill(&row, step), floor);
        assert_eq!(value_at_fill(&row, step / 2.0), floor);
        assert_eq!(value_at_fill(&row, 1.0), max);
    }
    // A kick's 50 Hz shows a visibly filled bar.
    assert!(fill(&row(FIXED), 50.0) > 0.2);
}

#[test]
fn keys_and_typed_entry_switch_a_row_on_and_off() {
    let mut app = on_instrument();
    select_row(&mut app, "Osc 1 Fixed freq");
    press(&mut app, "l");
    assert_eq!(stored(&app, FIXED), 100.0);
    press(&mut app, "enter");
    type_text(&mut app, "off");
    press(&mut app, "enter");
    assert_eq!(stored(&app, FIXED), 0.0);
    press(&mut app, "enter");
    type_text(&mut app, "55");
    press(&mut app, "enter");
    assert_eq!(stored(&app, FIXED), 55.0);
}

#[test]
fn a_bar_drag_reaches_off_and_back_on() {
    let mut app = inst_app();
    down_bar(&mut app, "Osc 1 Fixed freq", 5);
    assert!(stored(&app, FIXED) > 10.0);
    drag_bar(&mut app, "Osc 1 Fixed freq", 0);
    assert_eq!(stored(&app, FIXED), 0.0);
    drag_bar(&mut app, "Osc 1 Fixed freq", 1);
    assert_eq!(stored(&app, FIXED), 10.0);
    drag_bar(&mut app, "Osc 1 Fixed freq", u16::from(LAST_BAR_CELL));
    up_bar(&mut app, "Osc 1 Fixed freq", u16::from(LAST_BAR_CELL));
    assert_eq!(stored(&app, FIXED), 20_000.0);
    assert_eq!(app.history.undo_len(), 1);
}

#[test]
fn stepping_away_and_back_lands_on_the_default_and_keeps_version_1() {
    for (label, id, keys) in [
        ("Pitch amount", synth::PITCH_ENV_SEMIS, "L L L H H H"),
        ("Pitch amount", synth::PITCH_ENV_SEMIS, "H H H L L L"),
        ("Pitch decay", synth::PITCH_ENV_DECAY_S, "L H"),
        ("Pitch decay", synth::PITCH_ENV_DECAY_S, "l l L h h H"),
        ("Pitch noise", synth::NOISE_FM_DEPTH, "L l l H h h"),
        ("Pitch noise rate", synth::NOISE_FM_RATE_HZ, "l l L h h H"),
    ] {
        let mut app = on_instrument();
        select_row(&mut app, label);
        for key in keys.split(' ') {
            press(&mut app, key);
        }
        assert_eq!(stored(&app, id), row(id).default, "{label}: {keys}");
        let saved = project_to_ron(&app.project);
        assert!(saved.contains("version: 1,"), "{label}: {keys}");
        assert!(!saved.contains("pitch_env"), "{label}: {keys}");
        assert!(!saved.contains("fm_"), "{label}: {keys}");
    }
}

#[test]
fn a_step_that_ends_off_the_default_is_left_alone() {
    let row = row(synth::PITCH_ENV_SEMIS);
    let one = stepped_value(&row, 0.0, StepSize::Fine, 1.0);
    assert_eq!(one, row.fine);
    assert_eq!(
        stepped_value(&row, one, StepSize::Fine, 1.0),
        row.fine * 2.0
    );
}
