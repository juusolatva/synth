//! A project with a drum track through the shared builders: offline render
//! (PLAN.md 7.3) and `slot0_patch`.

mod common;

use common::rig::{drum_project, hold_crash_bank, kit_drums};
use engine::offline::{RenderOptions, VecSink, render_project, slot0_patch};
use engine::synth::SynthPatch;
use project::ids::{ClipId, NoteId, PatternId};
use project::model::{Clip, Note, Pattern, Project};

/// The test kit with one bar of hits on `pitches`, a beat apart.
fn drum_song(pitches: &[u8]) -> Project {
    let mut p = drum_project(kit_drums());
    let notes = (0..)
        .zip(pitches)
        .map(|(i, &pitch)| Note {
            id: NoteId(i + 1),
            start: i as i64 * 960,
            length: 240,
            pitch,
            velocity: 100,
        })
        .collect();
    p.patterns.push(Pattern {
        id: PatternId(200),
        notes,
        ..Pattern::default()
    });
    p.tracks[0].clips.push(Clip {
        id: ClipId(9),
        pattern: PatternId(200),
        length: 3840,
        ..Clip::default()
    });
    p
}

fn render(p: &Project) -> Vec<f32> {
    // The default options render at the rate of this bank.
    hold_crash_bank();
    let mut sink = VecSink::default();
    render_project(p, &RenderOptions::default(), &mut sink, None).expect("render");
    sink.samples
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

#[test]
fn an_offline_render_plays_the_kit_the_same_each_time() {
    let song = drum_song(&[60, 62, 64, 65]);
    let out = render(&song);
    assert!(peak(&out) > 0.05 && out.iter().all(|v| v.is_finite()));
    assert!(out == render(&song), "repeated renders are bit-identical");
    assert_eq!(
        peak(&render(&drum_song(&[30, 90]))),
        0.0,
        "no pad, no sound"
    );
}

#[test]
fn a_kit_track_has_no_slot0_patch() {
    assert_eq!(slot0_patch(&drum_song(&[60])), SynthPatch::default());
}
