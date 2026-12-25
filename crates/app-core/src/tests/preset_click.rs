//! Loading a preset while a note is held (M17b): the chain of the channel
//! changes without a large step in the output.

use engine::Engine;
use project::edit::Edit;
use project::model::{EffectKind, InsertModel, Note};
use project::patch::{OscSpec, PatchSpec, Preset, Wave};

use super::{note, press, render, running};
use crate::ui_model::PickChoice;
use crate::{App, default_song};

/// One sine, so that the sound itself has no steps.
fn sine(name: &str, effects: &[(EffectKind, &str, f32)]) -> Preset {
    let patch = PatchSpec {
        name: name.to_string(),
        oscs: vec![OscSpec {
            wave: Wave::Sine,
            level: 1.0,
            ..OscSpec::default()
        }],
        ..PatchSpec::default()
    };
    let effects = effects
        .iter()
        .map(|&(kind, key, value)| InsertModel {
            kind,
            params: [(key.to_string(), value)].into(),
            ..InsertModel::default()
        })
        .collect();
    Preset { patch, effects }
}

fn guitar() -> Preset {
    sine(
        "Guitar",
        &[
            (EffectKind::Drive, "drive_db", 24.0),
            (EffectKind::Eq, "lp_hz", 5000.0),
            (EffectKind::Reverb, "wet", 0.2),
        ],
    )
}

fn load(app: &mut App, preset: Preset) {
    let choices = [preset, guitar()]
        .into_iter()
        .map(|p| PickChoice::Patch(Box::new(p)))
        .collect();
    app.patch_picked(choices, 0);
    // Sent at once, as the next tick of the app would.
    app.flush();
}

/// The guitar playing one long low note.
fn holding() -> (App, Engine) {
    let (mut app, mut engine) = running(default_song());
    load(&mut app, guitar());
    let pattern = app.project.patterns[0].id;
    let held: Note = note(1000, 0, 3840, 45);
    assert!(app.edit(
        "Setup",
        Edit::AddNote {
            pattern,
            note: held
        },
        None
    ));
    press(&mut app, "space");
    render(&mut engine, 24_000);
    (app, engine)
}

/// The largest step from one frame to the next, either side.
fn largest_step(samples: &[f32]) -> f32 {
    samples
        .windows(3)
        .map(|w| (w[2] - w[0]).abs())
        .fold(0.0, f32::max)
}

/// The largest step while `preset` loads at `after` frames, and the largest of
/// the settled signal before and after it.
fn steps(preset: Preset, after: usize) -> (f32, f32) {
    let (mut app, mut engine) = holding();
    let before = render(&mut engine, after);
    load(&mut app, preset);
    let mut around = before[before.len() - 2..].to_vec();
    around.extend(render(&mut engine, 4_800));
    let settled = render(&mut engine, 4_800);
    assert!(around.iter().chain(&settled).all(|x| x.is_finite()));
    let usual = largest_step(&before).max(largest_step(&settled));
    (largest_step(&around), usual)
}

#[test]
fn loading_a_preset_during_a_held_note_makes_no_large_step() {
    let presets = [
        sine("Delay only", &[(EffectKind::Delay, "mix", 0.3)]),
        sine("Drive only", &[(EffectKind::Drive, "drive_db", 6.0)]),
        sine("Plain", &[]),
    ];
    for preset in presets {
        // Several moments of the wave: at some the two chains happen to agree.
        for after in [4_800, 4_928, 5_056, 5_184] {
            let (step, usual) = steps(preset.clone(), after);
            assert!(
                step <= usual + 0.01,
                "{} after {after}: step {step}, usually {usual}",
                preset.patch.name
            );
        }
    }
}
