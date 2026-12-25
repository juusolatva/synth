//! The pedal modes of the Drive insert in a whole song: a lane that sweeps the
//! mode, and a song saved and loaded again, at several sample rates.

mod common;

use common::lanes::{lane, looped};
use common::rig::drum_project;
use common::{BAR, BEAT, clip, note, pattern};
use engine::offline::{RenderOptions, RenderRange, VecSink, render_project};
use project::ids::PatchId;
use project::model::{EffectKind, InsertModel, InstrumentRef, Project};
use project::{project_from_ron, project_to_ron};

/// One bar of a held note through a Drive at 24 dB with `params` on top.
fn held(params: &[(&str, f32)]) -> Project {
    let mut p = drum_project(InstrumentRef::Synth(PatchId(2)));
    p.patterns = vec![pattern(1, BAR, 0.0, vec![note(0, BAR - BEAT / 4, 45, 110)])];
    p.tracks[0].clips = vec![clip(1, 0, BAR, 0)];
    let mut drive = InsertModel {
        kind: EffectKind::Drive,
        params: [("drive_db".to_owned(), 24.0)].into(),
        ..InsertModel::default()
    };
    for &(key, value) in params {
        drive.params.insert(key.to_owned(), value);
    }
    p.tracks[0].strip.inserts = vec![drive];
    looped(p, (0, BAR))
}

/// [`held`] with a lane that runs the mode from tanh up to the octave fuzz and back.
fn swept() -> Project {
    let mut p = held(&[("mix", 0.8)]);
    let moves = lane(&[(0, 0.0), (BAR / 2, 5.0), (BAR - BEAT, 0.0)]);
    p.tracks[0].strip.inserts[0].automation = [("mode".to_owned(), moves)].into();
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
        let text = project_to_ron(&project);
        assert!(text.contains("version: 7,"), "{text}");
        let loaded = project_from_ron(&text).expect("loads");
        for sample_rate in [44_100, 48_000, 96_000, 192_000] {
            assert_eq!(render(&loaded, sample_rate), render(&project, sample_rate));
        }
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
