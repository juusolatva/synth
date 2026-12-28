//! One bar of a held note through one insert, for the effects that are tried
//! in a whole song.

use engine::offline::{RenderOptions, RenderRange, VecSink, render_project};
use project::ids::PatchId;
use project::model::{EffectKind, InsertModel, InstrumentRef, Project};
use project::{project_from_ron, project_to_ron};

use super::lanes::looped;
use super::rig::drum_project;
use super::{BAR, BEAT, clip, note, pattern};

/// The song with an insert of `kind` on its track, and without the string
/// presets and the crash, which would raise its file version.
pub fn held(kind: EffectKind, params: &[(&str, f32)]) -> Project {
    let mut p = drum_project(InstrumentRef::Synth(PatchId(2)));
    p.patches
        .retain(|patch| !patch.uses_string() && !patch.uses_crash());
    // Its pads would miss the crash, and the track plays a synth.
    p.drum_kits.clear();
    p.patterns = vec![pattern(1, BAR, 0.0, vec![note(0, BAR - BEAT / 4, 45, 110)])];
    p.tracks[0].clips = vec![clip(1, 0, BAR, 0)];
    p.tracks[0].strip.inserts = vec![InsertModel {
        kind,
        params: params.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
        ..InsertModel::default()
    }];
    looped(p, (0, BAR))
}

/// The loop once, without a tail.
pub fn render(project: &Project, sample_rate: u32) -> Vec<f32> {
    let options = RenderOptions {
        sample_rate,
        range: RenderRange::Loop,
        max_tail_s: 0.0,
        ..RenderOptions::default()
    };
    let mut sink = VecSink::default();
    render_project(project, &options, &mut sink, None).expect("renders");
    sink.samples
}

pub fn peak(audio: &[f32]) -> f32 {
    audio.iter().fold(0.0f32, |m, y| m.max(y.abs()))
}

/// Saved as file version 7 and loaded again, `project` sounds the same at every
/// rate.
pub fn assert_survives_a_file(project: &Project) {
    let text = project_to_ron(project);
    assert!(text.contains("version: 7,"), "{text}");
    let loaded = project_from_ron(&text).expect("loads");
    for sample_rate in [44_100, 48_000, 96_000, 192_000] {
        assert_eq!(render(&loaded, sample_rate), render(project, sample_rate));
    }
}
