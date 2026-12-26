//! The pedal modes of the Drive insert in a whole song: a lane that sweeps the
//! mode, and a song saved and loaded again, at several sample rates.

mod common;

use common::held::{assert_survives_a_file, peak, render};
use common::lanes::lane;
use common::{BAR, BEAT};
use project::model::{EffectKind, Project};

/// A Drive at 24 dB with `params` on top.
fn held(params: &[(&str, f32)]) -> Project {
    let all = [&[("drive_db", 24.0)], params].concat();
    common::held::held(EffectKind::Drive, &all)
}

/// [`held`] with a lane that runs the mode from tanh up to the octave fuzz and back.
fn swept() -> Project {
    let mut p = held(&[("mix", 0.8)]);
    let moves = lane(&[(0, 0.0), (BAR / 2, 5.0), (BAR - BEAT, 0.0)]);
    p.tracks[0].strip.inserts[0].automation = [("mode".to_owned(), moves)].into();
    p
}

#[test]
fn a_swept_mode_lane_renders_finite_and_bounded() {
    let still = [0.0, 1.0, 2.0, 3.0, 4.0, 5.0]
        .map(|mode| peak(&render(&held(&[("mode", mode), ("mix", 0.8)]), 48_000)))
        .into_iter()
        .fold(0.0f32, f32::max);
    let got = render(&swept(), 48_000);
    assert!(got.iter().all(|y| y.is_finite()));
    assert!(peak(&got) > 0.05 && peak(&got) <= still * 1.25, "{still}");
}

#[test]
fn a_saved_and_loaded_pedal_sounds_the_same() {
    for project in [
        held(&[("mode", 4.0), ("tone_hz", 3000.0)]),
        held(&[("mode", 5.0)]),
        swept(),
    ] {
        assert_survives_a_file(&project);
    }
}

/// A lane on Drive moves the pedal's filters and gains, and the render does
/// not depend on how the engine is called.
#[test]
fn a_drive_lane_moves_a_pedal_at_every_rate() {
    for mode in [2.0, 3.0, 4.0, 5.0] {
        let mut moved = held(&[("mode", mode)]);
        let knob = lane(&[(0, 0.0), (BAR / 2, 36.0), (BAR - BEAT, 6.0)]);
        moved.tracks[0].strip.inserts[0].automation = [("drive_db".to_owned(), knob)].into();
        for sample_rate in [44_100, 48_000, 96_000, 192_000] {
            let got = render(&moved, sample_rate);
            let still = render(&held(&[("mode", mode)]), sample_rate);
            assert!(got.iter().all(|y| y.is_finite()), "{mode} at {sample_rate}");
            assert_ne!(got, still, "{mode} at {sample_rate}");
        }
    }
}
