//! How loud the factory guitars are beside the other pitched presets, each
//! through its own effects (PLAN.md 3.7).

mod common;

use std::collections::BTreeMap;

use common::{BAR, SR, clip, note, pattern, project, track};
use engine::offline::{RenderOptions, VecSink, render_project};
use project::ids::PatchId;
use project::model::{InstrumentRef, StripModel};
use project::patch::{PatchSpec, Preset, presets};

/// The presets before the drums.
const PITCHED: usize = 9;
const BEAT: i64 = BAR / 4;

/// A chord for two beats, then single notes for two.
fn phrase(preset: &Preset) -> Vec<f32> {
    let notes = vec![
        note(0, 2 * BEAT, 48, 100),
        note(0, 2 * BEAT, 55, 100),
        note(0, 2 * BEAT, 60, 100),
        note(2 * BEAT, BEAT, 52, 100),
        note(3 * BEAT, BEAT, 60, 100),
    ];
    let mut song = project(
        &[(0, 120.0)],
        vec![pattern(1, BAR, 0.0, notes)],
        vec![track(1, 0, vec![clip(1, 0, BAR, 0)])],
        None,
    );
    let id = PatchId(1);
    song.patches = vec![PatchSpec {
        id,
        ..preset.patch.clone()
    }];
    song.tracks[0].instrument = InstrumentRef::Synth(id);
    if !preset.effects.is_empty() {
        let channel = StripModel {
            inserts: preset.effects.clone(),
            ..StripModel::default()
        };
        song.channels = BTreeMap::from([(id, channel)]);
    }
    let options = RenderOptions {
        sample_rate: SR,
        ..RenderOptions::default()
    };
    let mut sink = VecSink::default();
    render_project(&song, &options, &mut sink, None).expect("renders");
    sink.samples.truncate(4 * SR as usize);
    sink.samples
}

fn rms_db(x: &[f32]) -> f32 {
    let mean = x.iter().map(|v| v * v).sum::<f32>() / x.len() as f32;
    10.0 * mean.log10()
}

#[test]
fn the_guitars_are_as_loud_as_the_other_pitched_presets() {
    let all = presets::with_effects();
    let mut others: Vec<f32> = all[..PITCHED].iter().map(|p| rms_db(&phrase(p))).collect();
    others.sort_by(f32::total_cmp);
    let median = others[PITCHED / 2];
    for guitar in all.iter().filter(|p| !p.effects.is_empty()) {
        let name = &guitar.patch.name;
        let out = phrase(guitar);
        let off = rms_db(&out) - median;
        assert!(off.abs() < 3.0, "{name}: {off:.1} dB from the median");
        let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak < 0.6, "{name}: peak {peak}, into the limiter");
    }
}
