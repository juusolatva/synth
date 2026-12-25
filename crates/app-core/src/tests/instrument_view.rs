//! The Instrument screen's display: envelope time axis and value formatting.

use project::ids::synth;
use project::patch_param::{PatchParamId, desc};

use super::instrument::{on_instrument, select_row};
use super::press;
use crate::App;
use crate::instrument_view::env_curves;
use crate::param_list::{ParamRow, format_value};

fn env(release_s: f32) -> project::patch::AdsrSpec {
    project::patch::AdsrSpec {
        attack_s: 0.01,
        decay_s: 0.1,
        sustain: 0.5,
        release_s,
    }
}

/// The first column after the release mark where the curve is near zero.
fn silent_from(curve: &crate::view::Curve) -> usize {
    let from = (curve.marks[1] * (curve.points.len() - 1) as f32) as usize;
    (from..curve.points.len())
        .find(|&i| curve.points[i] < 0.01)
        .expect("the curve dies out")
}

#[test]
fn envelopes_share_one_time_axis() {
    let (amp, filter, _) = env_curves(&env(0.05), &env(5.0), None);
    assert!(
        silent_from(&amp) < silent_from(&filter),
        "the short release dies out in an earlier column"
    );
    assert_eq!(
        amp.marks[0], filter.marks[0],
        "same hold start, same column"
    );
    assert_eq!(amp.marks[1], filter.marks[1], "same release start");
    assert_eq!(*filter.points.last().unwrap(), 0.0);
    let (a, b, _) = env_curves(&env(0.3), &env(0.3), None);
    assert_eq!(a, b, "identical envelopes give identical curves");
}

#[test]
fn low_values_keep_enough_digits() {
    let hz = desc(PatchParamId(synth::LFO_RATE_HZ)).unwrap();
    for (stored, text) in [
        (0.01, "0.010 Hz"),
        (0.05, "0.050 Hz"),
        (0.123, "0.123 Hz"),
        (5.0, "5.00 Hz"),
        (440.0, "440 Hz"),
        (12000.0, "12000 Hz"),
    ] {
        let shown = format_value(&ParamRow::from_patch(hz), stored);
        assert_eq!(shown, text);
        assert!(shown.len() <= 10, "{shown} fits the value column");
    }
}

#[test]
fn a_fine_step_on_the_lowest_lfo_rate_changes_the_text() {
    let mut app = on_instrument();
    select_row(&mut app, "Rate");
    let text = |app: &App| {
        let v = app.view().instrument.unwrap();
        v.rows[v.selected].value_text.clone()
    };
    let hz = desc(PatchParamId(synth::LFO_RATE_HZ)).unwrap();
    assert!(app.project.patches[0].set_param(PatchParamId(synth::LFO_RATE_HZ), hz.min));
    let low = text(&app);
    assert_eq!(low, "0.010 Hz");
    press(&mut app, "L");
    assert_ne!(text(&app), low);
}
