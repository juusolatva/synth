//! Automation lanes played by the engine: the same output for any callback
//! size, the value at the playhead, and what a lane drives (PLAN.md 4.3).

mod common;

use std::sync::Arc;
use std::sync::atomic::AtomicUsize;

use common::lanes::*;
use common::rig::{SR, bare, dc_cmd, dc_insert, kit_drums, send_batch};
use common::{BAR, BEAT, compile};
use engine::mixer::StripRef;
use engine::offline::{RenderOptions, VecSink, render_project};
use engine::{Command, TransportCmd};
use project::automation::LaneTarget;
use project::ids::{ParamId, PatchId, Slot, TrackId, synth};
use project::model::{EffectKind, InstrumentRef, PanLaw, Project};
use project::timing::{frame_of, tempo_segments};

/// Frames of one bar at [`BPM`], rounded.
fn frame(tick: i64) -> i64 {
    frame_of(tick, &tempo_segments(&song().timing.tempo, SR))
}

/// Renders `frames` of `p` playing from the start, in callbacks of `sizes`.
fn play(p: &Project, sizes: &[usize], frames: usize) -> Vec<f32> {
    let (mut engine, mut handle) = bare();
    let mut cmds = setup(p);
    cmds.push(Command::Transport(TransportCmd::Play));
    send_batch(&mut handle, cmds);
    let mut out = vec![0.0f32; 2 * frames];
    let mut at = 0;
    for &size in sizes.iter().cycle() {
        let n = size.min(frames - at);
        engine.process(&mut out[2 * at..2 * (at + n)]);
        handle.collect_garbage();
        at += n;
        if at == frames {
            break;
        }
    }
    out
}

fn first_difference(a: &[f32], b: &[f32]) -> Option<usize> {
    a.iter()
        .zip(b)
        .position(|(x, y)| x.to_bits() != y.to_bits())
}

/// Ramps, a hold step, and a ramp from 3000 to 5000 that the loop end at one
/// bar cuts.
fn swept() -> Project {
    let points = [
        (0, 200.0),
        (BEAT, 6000.0),
        (2 * BEAT, 800.0),
        (2400, 8000.0),
        (3000, 300.0),
        (5000, 9000.0),
    ];
    let sweep = held_at(lane(&points), 2 * BEAT);
    looped(with_lane(song(), &cutoff(), sweep), (0, BAR))
}

#[test]
fn a_cutoff_lane_plays_the_same_for_any_callback_size() {
    let p = swept();
    let frames = 2 * frame(BAR) as usize + 20_000;
    let reference = play(&p, &[64], frames);
    let sizes: [&[usize]; 5] = [
        &[1],
        &[17],
        &[512],
        &[1021],
        &[1, 300, 17, 64, 999, 5, 128, 2, 4096],
    ];
    for sizes in sizes {
        let out = play(&p, sizes, frames);
        assert_eq!(first_difference(&reference, &out), None, "{sizes:?}");
    }
    let mut plain = p.clone();
    plain.tracks[0].automation.clear();
    let without = play(&plain, &[64], frames);
    assert!(first_difference(&reference, &without).is_some());
}

#[test]
fn an_export_is_what_the_engine_plays_in_any_callback_size() {
    let mut p = swept();
    p.loop_region = None;
    let options = RenderOptions {
        sample_rate: SR,
        ..RenderOptions::default()
    };
    let mut sink = VecSink::default();
    render_project(&p, &options, &mut sink, None).expect("render");
    let range = frame(2 * BAR) as usize;
    let latency = bare().0.latency_frames();
    let played = play(&p, &[17, 1021], latency + range);
    let exported = &sink.samples[..2 * range];
    assert_eq!(first_difference(exported, &played[2 * latency..]), None);
}

/// One lane of every kind of address.
fn many_lanes() -> (Project, [LaneTarget; 5]) {
    let mut p = with_return(with_insert(song(), EffectKind::Filter), -12.0);
    let targets = [
        cutoff(),
        sound(None, synth::GLIDE_S),
        fader(),
        send_level(RETURN),
        of_insert(0, "cutoff_hz"),
    ];
    let values = [
        (200.0, 8000.0),
        (0.0, 500.0),
        (-120.0, 0.0),
        (-60.0, 6.0),
        (100.0, 5000.0),
    ];
    for (target, (from, to)) in targets.iter().zip(values) {
        let points = [(0, from), (240, to), (BAR, from)];
        set_lane(&mut p, target, held_at(lane(&points), 0));
    }
    (p, targets)
}

fn assert_values_at(song: &Song, targets: &[LaneTarget], frame: i64) {
    for target in targets {
        let expected = value_at_frame(&song.project, target, frame);
        let driven = song.value(target).map(f32::to_bits);
        assert_eq!(
            driven,
            Some(expected.to_bits()),
            "{target:?} at frame {frame}"
        );
    }
}

#[test]
fn the_lanes_drive_their_value_at_the_last_frame_of_a_playing_block() {
    let (p, targets) = many_lanes();
    let mut song = Song::new(looped(p, (0, BAR)));
    song.transport(TransportCmd::Play);
    let loop_frames = frame(BAR);
    // Past the loop end and into the second pass.
    for block in 1..=loop_frames / 64 + 200 {
        song.blocks(1);
        assert_values_at(&song, &targets, (block * 64 - 1) % loop_frames);
    }
}

#[test]
fn stopped_seeked_and_counted_in_the_lanes_follow_the_playhead() {
    let (p, targets) = many_lanes();
    let mut song = Song::new(p);
    song.blocks(1);
    assert_values_at(&song, &targets, 0);
    // The held step at 240 is in force at its own frame, which is rounded
    // down from the exact time.
    for tick in [239, 240, 2000] {
        song.transport(TransportCmd::Seek(tick));
        song.blocks(2);
        assert_values_at(&song, &targets, frame(tick));
    }
    song.transport(TransportCmd::PlayAfter(BAR));
    song.blocks(3);
    assert_values_at(&song, &targets, frame(2000));
    song.transport(TransportCmd::Seek(BEAT));
    song.blocks(1);
    assert_values_at(&song, &targets, frame(BEAT) + 63);
    song.transport(TransportCmd::Pause);
    song.blocks(3);
    assert_values_at(&song, &targets, frame(BEAT) + 64);
    song.transport(TransportCmd::Stop);
    song.blocks(1);
    assert_values_at(&song, &targets, 0);
}

/// A DC source in place of the synth, so that the output is the strip's gain.
fn dc_song(p: Project) -> Song {
    let mut song = Song::new(p);
    song.send(dc_cmd(0, 0.25));
    song
}

#[test]
fn a_removed_or_muted_lane_gives_the_knob_back() {
    let mut song = dc_song(song());
    let knob = song.level();
    assert!(knob > 0.1);
    let silent = with_lane(song.project.clone(), &fader(), constant(-120.0));
    song.edit(|p| *p = silent.clone());
    assert!(song.level() < 1e-6);
    assert_eq!(song.value(&fader()), Some(-120.0));
    let knobs = song.engine.mixer_state();
    song.edit(|p| p.tracks[0].automation.clear());
    assert_eq!(song.level(), knob);
    assert_eq!(song.value(&fader()), None);
    assert_eq!(
        song.engine.mixer_state(),
        knobs,
        "the lane was only a layer"
    );
    // Undo, then mute.
    song.edit(|p| *p = silent.clone());
    assert!(song.level() < 1e-6);
    song.edit(|p| {
        let lanes = p.tracks[0].automation.values_mut();
        lanes.for_each(|l| l.muted = true);
    });
    assert_eq!(song.level(), knob);
}

#[test]
fn a_pan_lane_and_a_send_lane_are_heard() {
    let mut p = with_return(song(), -120.0);
    p.mixer.pan_law = PanLaw::Zero;
    let mut song = dc_song(p);
    let dry = song.level();
    let send_up = |p: &mut Project| set_lane(p, &send_level(RETURN), constant(0.0));
    song.edit(send_up);
    assert!((song.level() - 2.0 * dry).abs() < 1e-3, "dry and the send");
    song.edit(|p| set_lane(p, &pan(), constant(-1.0)));
    let out = song.blocks(200);
    let last = &out[out.len() - 2..];
    assert!(last[0] > 0.1 && last[1].abs() < 1e-6, "{last:?}");
}

#[test]
fn a_bypass_lane_switches_the_insert_and_leaves_its_knob() {
    let calls = Arc::new(AtomicUsize::new(0));
    let mut song = dc_song(song());
    song.send(dc_insert(StripRef::Track(0), 0, 0.25, &calls));
    let wet = song.level();
    let bypass = of_insert(0, "bypass");
    let off = with_insert(song.project.clone(), EffectKind::Drive);
    let off = with_lane(off, &bypass, constant(1.0));
    let knobs = song.engine.mixer_state();
    song.edit(|p| *p = off.clone());
    assert!((song.level() - wet / 2.0).abs() < 1e-4);
    assert_eq!(song.value(&bypass), Some(1.0));
    assert_eq!(song.engine.mixer_state(), knobs);
    song.edit(|p| p.tracks[0].strip.inserts[0].automation.clear());
    assert_eq!(song.level(), wet);
}

#[test]
fn a_pad_lane_drives_its_pad_alone_and_the_knob_patch_is_reported() {
    let mut p = playing(kit_drums());
    let note = p.drum_kits[0].pads[1].note;
    let target = sound(Some(note), synth::FILTER_CUTOFF_HZ);
    set_lane(&mut p, &target, constant(123.0));
    let mut song = Song::new(p);
    let before = {
        let mut plain = Song::new(playing(kit_drums()));
        plain.blocks(2);
        [0, 1].map(|pad| plain.engine.live_pad_patch(0, pad))
    };
    song.blocks(2);
    let id = |pad| ParamId::synth(0, synth::pad_param(pad, synth::FILTER_CUTOFF_HZ));
    assert_eq!(song.engine.lane_value(id(1)), Some(123.0));
    assert_eq!(song.engine.lane_value(id(0)), None);
    assert_eq!([0, 1].map(|pad| song.engine.live_pad_patch(0, pad)), before);
}

#[test]
fn a_shared_patch_is_automated_on_the_one_track_with_the_lane() {
    let mut p = with_lane(song(), &cutoff(), constant(300.0));
    let mut other = p.tracks[0].clone();
    other.id = TrackId(102);
    other.slot = Slot(1);
    other.automation.clear();
    p.tracks.push(other);
    assert_eq!(p.tracks[1].instrument, InstrumentRef::Synth(PatchId(1)));
    let mut song = Song::new(p);
    song.blocks(1);
    let on = |slot| ParamId::synth(slot, synth::FILTER_CUTOFF_HZ);
    assert_eq!(song.engine.lane_value(on(0)), Some(300.0));
    assert_eq!(song.engine.lane_value(on(1)), None);
    // The patch's knob reaches both; only the automated one waits for it.
    for slot in [0, 1] {
        let id = on(slot);
        song.send(Command::SetParam { id, value: 900.0 });
    }
    song.blocks(1);
    let knob = |slot| song.engine.live_patch(slot).map(|p| p.filter.cutoff_hz);
    assert_eq!((knob(0), knob(1)), (Some(900.0), Some(900.0)));
    assert_eq!(song.engine.lane_value(on(0)), None, "held");
}

/// A score swap that changes the tempo keeps the playhead's tick, and with it
/// the value.
#[test]
fn a_new_score_is_read_at_the_same_place() {
    let p = with_lane(song(), &fader(), lane(&[(0, -20.0), (BAR, 0.0)]));
    let mut song = Song::new(p);
    song.transport(TransportCmd::Seek(BEAT));
    song.blocks(1);
    let before = song.value(&fader());
    assert!(before.is_some());
    let mut slower = song.project.clone();
    slower.timing.tempo[0].bpm = BPM / 2.0;
    song.send(Command::SetScore(compile(&slower)));
    song.blocks(1);
    assert_eq!(song.value(&fader()), before);
}
