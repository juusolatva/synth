//! The Cabinet insert in a whole song: lanes on its knobs, and a song saved
//! and loaded again, at several sample rates.

mod common;

use common::held::{assert_survives_a_file, peak, render};
use common::lanes::lane;
use common::{BAR, BEAT};
use project::model::{EffectKind, Project};

fn held(params: &[(&str, f32)]) -> Project {
    common::held::held(EffectKind::Cabinet, params)
}

/// [`held`] with a lane on every knob.
fn swept() -> Project {
    let mut p = held(&[]);
    let across = |lo, hi| lane(&[(0, lo), (BAR / 2, hi), (BAR - BEAT, lo)]);
    p.tracks[0].strip.inserts[0].automation = [
        ("type".to_owned(), across(0.0, 3.0)),
        ("tone".to_owned(), across(0.0, 1.0)),
        ("low_res_db".to_owned(), across(-6.0, 6.0)),
        ("mix".to_owned(), across(0.5, 1.0)),
        ("output_db".to_owned(), across(-6.0, 3.0)),
        ("amp".to_owned(), across(0.0, 3.0)),
    ]
    .into();
    p
}

#[test]
fn swept_cabinet_lanes_render_finite_and_bounded() {
    let got = render(&swept(), 48_000);
    assert!(got.iter().all(|y| y.is_finite()));
    assert!(peak(&got) > 0.05 && peak(&got) < 1.0, "{}", peak(&got));
    assert_ne!(got, render(&held(&[]), 48_000));
}

/// A lane holding one value sounds as the knob set to it.
#[test]
fn a_still_lane_sounds_like_the_knob() {
    let mut by_lane = held(&[]);
    let still = lane(&[(0, 3.0)]);
    by_lane.tracks[0].strip.inserts[0].automation = [("type".to_owned(), still)].into();
    let knob = render(&held(&[("type", 3.0)]), 48_000);
    assert_eq!(render(&by_lane, 48_000), knob);
}

#[test]
fn a_saved_and_loaded_cabinet_sounds_the_same() {
    let amped = held(&[("type", 2.0), ("amp", 2.0)]);
    for project in [held(&[("type", 0.0), ("tone", 0.9)]), amped, swept()] {
        assert_survives_a_file(&project);
    }
}
