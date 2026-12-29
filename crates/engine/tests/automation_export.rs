//! Exports of a song with automation: the start, the tail of a loop, and
//! points behind the song.

mod common;

use common::lanes::*;
use common::rig::{SR, kit_drums};
use common::{BAR, BEAT};
use engine::offline::{RenderOptions, RenderRange, VecSink, render_project};
use project::automation::LaneTarget;
use project::ids::{PatchId, synth};
use project::model::{EffectKind, InstrumentRef, Project};
use project::timing::{frame_of, tempo_segments};

fn export(p: &Project, range: RenderRange) -> Vec<f32> {
    let options = RenderOptions {
        sample_rate: SR,
        range,
        ..RenderOptions::default()
    };
    let mut sink = VecSink::default();
    render_project(p, &options, &mut sink, None).expect("render");
    sink.samples
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |m, x| m.max(x.abs()))
}

/// The levels of everything a sound, or a drum pad, is made of.
fn levels(pad: Option<u8>) -> [LaneTarget; 4] {
    [
        sound(pad, synth::osc(0, synth::OSC_LEVEL)),
        sound(pad, synth::osc(1, synth::OSC_LEVEL)),
        sound(pad, synth::osc(2, synth::OSC_LEVEL)),
        sound(pad, synth::NOISE_LEVEL),
    ]
}

/// Each lane silences the start of the song, so anything heard there is the
/// knob gliding to it.
#[test]
fn an_export_from_a_fade_in_starts_at_the_lane() {
    let fade = |p: &mut Project, target: &LaneTarget, from: f32| {
        set_lane(p, target, lane(&[(0, from), (BAR, 0.0)]));
    };
    let mut strip = with_return(song(), 0.0);
    fade(&mut strip, &fader(), -120.0);
    fade(&mut strip, &send_level(RETURN), -120.0);
    let mut sounds = song();
    for target in &levels(None) {
        fade(&mut sounds, target, 0.0);
    }
    let start = 2 * 480;
    assert!(peak(&export(&song(), RenderRange::Song)[..start]) > 0.01);
    for p in [strip, sounds] {
        let out = export(&p, RenderRange::Song);
        assert!(peak(&out[..start]) < 1e-4, "{}", peak(&out[..start]));
    }
}

/// `base` with a lane of one `value` exports as with the knob set there by
/// `turn`: it does not glide there from where the knob is.
fn assert_starts_as_the_knob(
    base: Project,
    target: &LaneTarget,
    value: f32,
    turn: impl FnOnce(&mut Project),
) {
    let mut knob = base.clone();
    turn(&mut knob);
    let plain = export(&base, RenderRange::Song);
    let lane = export(&with_lane(base, target, constant(value)), RenderRange::Song);
    let turned = export(&knob, RenderRange::Song);
    assert_ne!(turned, plain, "{target:?} is not heard");
    assert!(lane == turned, "{target:?} does not start at its lane");
}

#[test]
fn an_export_starts_trimmed_where_the_lane_is() {
    assert_starts_as_the_knob(song(), &trim(), -12.0, |p| {
        p.tracks[0].strip.trim_db = -12.0;
    });
}

#[test]
fn an_export_starts_with_the_send_where_the_lane_is() {
    let base = with_return(song(), 0.0);
    assert_starts_as_the_knob(base, &send_level(RETURN), -12.0, |p| {
        p.tracks[0].strip.sends[0].level_db = -12.0;
    });
}

#[test]
fn an_idle_drum_pad_starts_at_its_lanes() {
    let mut plain = playing(kit_drums());
    // The pads of the kick and the closed hi-hat: the snare's mod slots add to
    // its levels whatever their lanes say.
    let notes = [0, 2].map(|pad| plain.drum_kits[0].pads[pad].note);
    let snare = plain.drum_kits[0].pads[1].note;
    for n in &mut plain.patterns[0].notes {
        if n.pitch == snare {
            n.pitch = notes[1];
        }
    }
    let mut p = plain.clone();
    for target in notes.into_iter().flat_map(|note| levels(Some(note))) {
        set_lane(&mut p, &target, constant(0.0));
    }
    let start = 2 * 480;
    assert!(peak(&export(&plain, RenderRange::Song)[..start]) > 0.01);
    let out = export(&p, RenderRange::Song);
    assert!(peak(&out[..start]) < 1e-4, "{}", peak(&out[..start]));
}

#[test]
fn an_export_starts_panned_where_the_lane_is() {
    let left = held_at(lane(&[(0, -1.0), (BAR, 0.0)]), 0);
    let out = export(&with_lane(song(), &pan(), left), RenderRange::Song);
    let right: Vec<f32> = out[..2 * 480].iter().skip(1).step_by(2).copied().collect();
    assert!(peak(&right) < 1e-6, "{}", peak(&right));
    assert!(peak(&out[..2 * 480]) > 0.01);
}

#[test]
fn a_bypassed_insert_is_bypassed_from_the_first_frame() {
    let mut p = with_insert(song(), EffectKind::Drive);
    set_lane(&mut p, &of_insert(0, "bypass"), constant(1.0));
    let mut knob = with_insert(song(), EffectKind::Drive);
    knob.tracks[0].strip.inserts[0].bypass = true;
    assert_eq!(
        export(&p, RenderRange::Song),
        export(&knob, RenderRange::Song)
    );
}

#[test]
fn the_tail_of_a_loop_export_does_not_run_into_the_lane_behind_the_loop() {
    // A step down exactly at the loop end, under a sound that rings on.
    let ringing = playing(InstrumentRef::Synth(PatchId(3)));
    let step = held_at(lane(&[(0, 0.0), (BAR, -120.0)]), 0);
    let p = looped(with_lane(ringing.clone(), &fader(), step), (0, BAR));
    let plain = looped(ringing, (0, BAR));
    let out = export(&p, RenderRange::Loop);
    assert_eq!(out, export(&plain, RenderRange::Loop));
    let end = frame_of(BAR, &tempo_segments(&p.timing.tempo, SR));
    let tail = &out[usize::try_from(end).expect("a frame") * 2..];
    assert!(peak(tail) > 0.01, "{}", peak(tail));
}

#[test]
fn points_behind_the_song_are_followed_but_do_not_lengthen_it() {
    let end = 2 * BAR;
    let cut = held_at(lane(&[(0, 0.0), (end, -120.0)]), 0);
    let p = with_lane(song(), &fader(), cut);
    let plain = export(&song(), RenderRange::Song);
    let out = export(&p, RenderRange::Song);
    assert!(out.len() <= plain.len());
    let far = with_lane(
        song(),
        &fader(),
        lane(&[(0, 0.0), (end + BEAT, 0.0), (64 * BAR, 6.0)]),
    );
    assert_eq!(export(&far, RenderRange::Song), plain);
}
