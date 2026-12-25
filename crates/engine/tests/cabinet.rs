//! The Cabinet insert in a whole song: lanes on its knobs, and a song saved
//! and loaded again, at several sample rates.

mod common;

use common::lanes::{lane, looped};
use common::rig::drum_project;
use common::{BAR, BEAT, clip, note, pattern};
use engine::offline::{RenderOptions, RenderRange, VecSink, render_project};
use project::ids::PatchId;
use project::model::{EffectKind, InsertModel, InstrumentRef, Project};
use project::{project_from_ron, project_to_ron};

/// One bar of a held note through a Cabinet with `params`.
fn held(params: &[(&str, f32)]) -> Project {
    let mut p = drum_project(InstrumentRef::Synth(PatchId(2)));
    p.patterns = vec![pattern(1, BAR, 0.0, vec![note(0, BAR - BEAT / 4, 45, 110)])];
    p.tracks[0].clips = vec![clip(1, 0, BAR, 0)];
    let cabinet = InsertModel {
        kind: EffectKind::Cabinet,
        params: params.iter().map(|&(k, v)| (k.to_owned(), v)).collect(),
        ..InsertModel::default()
    };
    p.tracks[0].strip.inserts = vec![cabinet];
    looped(p, (0, BAR))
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

fn render(project: &Project, sample_rate: u32) -> Vec<f32> {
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

fn peak(audio: &[f32]) -> f32 {
    audio.iter().fold(0.0f32, |m, y| m.max(y.abs()))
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
        let text = project_to_ron(&project);
        assert!(text.contains("version: 7,"), "{text}");
        let loaded = project_from_ron(&text).expect("loads");
        for sample_rate in [44_100, 48_000, 96_000, 192_000] {
            assert_eq!(render(&loaded, sample_rate), render(&project, sample_rate));
        }
    }
}
