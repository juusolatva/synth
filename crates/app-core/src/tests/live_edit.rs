//! "Edit a patch and hear it": the Instrument screen's knobs change what a
//! real engine renders, with a note held or not (PLAN.md 6.4, M10 test plan).

use engine::Engine;

use super::instrument::select_row;
use super::{press, render, running};
use crate::{App, default_song};

const BLOCK: usize = 4096;

fn rms(x: &[f32]) -> f32 {
    (x.iter().map(|s| s * s).sum::<f32>() / x.len() as f32).sqrt()
}

/// Energy of the first difference: grows with high-frequency content.
fn high_energy(x: &[f32]) -> f32 {
    x.windows(2).map(|w| (w[1] - w[0]).powi(2)).sum::<f32>() / x.len() as f32
}

/// An app on the Instrument screen with a real engine.
fn instrument_rig() -> (App, Engine) {
    let (mut app, engine) = running(default_song());
    press(&mut app, "3");
    (app, engine)
}

/// Selects `label` and presses `key` `times` times.
fn turn(app: &mut App, label: &str, key: &str, times: usize) {
    select_row(app, label);
    for _ in 0..times {
        press(app, key);
    }
}

/// Renders `BLOCK` frames of a note started by `a`.
fn note_block(app: &mut App, engine: &mut Engine) -> Vec<f32> {
    press(app, "a");
    render(engine, BLOCK)
}

fn assert_finite(x: &[f32]) {
    assert!(x.iter().all(|s| s.is_finite()), "NaN or infinity in output");
}

#[test]
fn edit_before_note_changes_output() {
    let (mut app, mut engine) = instrument_rig();
    let base = note_block(&mut app, &mut engine);
    let (mut app, mut engine) = instrument_rig();
    turn(&mut app, "Cutoff", "h", 6);
    let edited = note_block(&mut app, &mut engine);
    assert_finite(&base);
    assert_finite(&edited);
    // The closed filter removes high-frequency energy; the level barely moves.
    let (a, b) = (high_energy(&base), high_energy(&edited));
    assert!(rms(&base) > 0.0 && (a - b) / a > 0.2, "energy {a} vs {b}");
}

#[test]
fn live_edit_while_held_changes_output() {
    let (mut app, mut engine) = instrument_rig();
    note_block(&mut app, &mut engine);
    let before = render(&mut engine, BLOCK);
    turn(&mut app, "Cutoff", "h", 8);
    render(&mut engine, 2048); // the 10 ms smoothing settles
    let after = render(&mut engine, BLOCK);
    assert_finite(&after);
    assert!(
        high_energy(&after) < high_energy(&before) * 0.8,
        "{} vs {}",
        high_energy(&after),
        high_energy(&before)
    );
}

#[test]
fn edit_changes_output_for_every_section() {
    for (label, key, times) in [
        ("Osc 1 Level", "h", 8),
        ("Cutoff", "h", 6),
        ("Amp release", "h", 6),
        ("LFO to cutoff", "l", 6),
    ] {
        let render_with = |edit: bool| {
            let (mut app, mut engine) = instrument_rig();
            if edit {
                turn(&mut app, label, key, times);
            }
            press(&mut app, "a");
            let mut out = render(&mut engine, BLOCK);
            // The first gate ends: the release (or its edit) shows.
            app.tick(u64::from(crate::app::HOLD_BRIDGE_MS));
            out.extend(render(&mut engine, 3 * BLOCK));
            out
        };
        let (base, edited) = (render_with(false), render_with(true));
        assert_finite(&edited);
        assert_ne!(base, edited, "{label} changed nothing");
    }
}

#[test]
fn live_edit_output_is_finite() {
    // Discrete and routing rows are not smoothed (no click-free claim), but
    // they must never produce NaN.
    for (label, keys) in [
        ("Osc 1 Wave", ["l", "l", "h", "L"]),
        ("Osc 1 Cents", ["l", "l", "L", "H"]),
        ("Osc 2 Semis", ["l", "l", "h", "l"]),
        ("Mode", ["l", "l", "l", "h"]),
        ("Drive", ["l", "l", "L", "L"]),
        ("LFO to pitch", ["l", "L", "l", "l"]),
        ("Env to cutoff", ["l", "l", "l", "l"]),
    ] {
        let (mut app, mut engine) = instrument_rig();
        press(&mut app, "a");
        assert_finite(&render(&mut engine, 512));
        select_row(&mut app, label);
        for key in keys {
            press(&mut app, key);
            assert_finite(&render(&mut engine, 256));
        }
    }
}

#[test]
fn undo_restores_the_exact_output() {
    let (mut app, mut engine) = instrument_rig();
    let base = note_block(&mut app, &mut engine);
    let (mut app, mut engine) = instrument_rig();
    turn(&mut app, "Cutoff", "h", 5);
    press(&mut app, "u");
    let restored = note_block(&mut app, &mut engine);
    assert_eq!(base, restored, "bit-identical after undo");
}
