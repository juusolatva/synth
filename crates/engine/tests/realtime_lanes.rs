//! Automation lanes, knobs held over them and score swaps never allocate or
//! free on the audio thread (PLAN.md 10, AGENTS.md).

mod common;

#[path = "common/alloc_guard.rs"]
mod alloc_guard;

use std::sync::Arc;

use alloc_guard::{AudioThreadGuard, violations};
use common::lanes::*;
use common::rig::{bare, kit_drums, send, send_batch};
use common::{BAR, BEAT, compile};
use engine::{Command, TransportCmd};
use project::automation::LaneTarget;
use project::compile::Score;
use project::ids::{ParamId, Slot, TrackId, synth};
use project::model::{EffectKind, Project};

#[global_allocator]
static GUARD: AudioThreadGuard = AudioThreadGuard;

fn sweep(p: &mut Project, targets: &[(LaneTarget, f32, f32)]) {
    for (target, from, to) in targets {
        set_lane(p, target, lane(&[(0, *from), (BEAT, *to), (BAR, *from)]));
    }
}

/// A synth track with a lane of every kind and a kit track with a pad lane,
/// and the targets of the first.
fn automated() -> (Project, Vec<(LaneTarget, f32, f32)>) {
    let mut p = with_return(with_insert(song(), EffectKind::Filter), -12.0);
    let targets = vec![
        (cutoff(), 200.0, 8000.0),
        (fader(), -30.0, 0.0),
        (pan(), -1.0, 1.0),
        (send_level(RETURN), -40.0, 0.0),
        (of_insert(0, "cutoff_hz"), 100.0, 5000.0),
        (of_insert(0, "bypass"), 0.0, 1.0),
    ];
    sweep(&mut p, &targets);
    let kit = playing(kit_drums());
    let note = kit.drum_kits[0].pads[1].note;
    let mut drums = kit.tracks[0].clone();
    drums.id = TrackId(102);
    drums.slot = Slot(1);
    let target = sound(Some(note), synth::FILTER_CUTOFF_HZ);
    if let LaneTarget::Track(param) = target {
        drums.automation.insert(param, constant(500.0));
    }
    p.drum_kits = kit.drum_kits;
    p.tracks.push(drums);
    (looped(p, (0, BAR)), targets)
}

fn knob(id: ParamId, value: f32) -> Command {
    Command::SetParam { id, value }
}

#[test]
fn lanes_holds_and_score_swaps_never_allocate_or_free() {
    let (p, targets) = automated();
    let (mut engine, mut handle) = bare();
    send_batch(&mut handle, setup(&p));
    let mut muted = p.clone();
    let lanes = muted.tracks[0].automation.values_mut();
    lanes.for_each(|l| l.muted = true);
    muted.tracks[0].strip.inserts[0].automation.clear();
    let scores: [Arc<Score>; 2] = [compile(&p), compile(&muted)];
    let ids: Vec<ParamId> = targets.iter().map(|t| compiled(&p, &t.0).id).collect();
    let cmds: Vec<Vec<Command>> = (0..400)
        .map(|i| match i % 10 {
            1 => vec![Command::Transport(TransportCmd::Play)],
            // Every knob but the fader's, whose lane stays.
            3 => ids
                .iter()
                .enumerate()
                .filter(|&(at, _)| at != 1)
                .map(|(_, &id)| knob(id, (i % 7) as f32))
                .collect(),
            5 => vec![Command::FollowLanes],
            6 => vec![Command::SetScore(Arc::clone(&scores[i / 10 % 2]))],
            7 => vec![Command::Transport(TransportCmd::Seek(BEAT))],
            8 => vec![Command::Transport(TransportCmd::Stop)],
            9 => vec![Command::SettleMixer],
            _ => Vec::new(),
        })
        .collect();
    let mut buf = vec![0.0f32; 2 * 1021];
    let before = violations();
    let (mut driven, mut held) = (0, 0);
    for (i, step) in cmds.into_iter().enumerate() {
        send(&mut handle, step);
        engine.process(&mut buf[..2 * [64, 17, 1021, 333][i % 4]]);
        handle.collect_garbage();
        while handle.poll_event().is_some() {}
        let values = ids.iter().filter(|&&id| engine.lane_value(id).is_some());
        let n = values.count();
        driven += usize::from(n == ids.len());
        // A muted score drives none, so only holds drive some.
        held += usize::from(n > 0 && n < ids.len());
    }
    assert_eq!(violations() - before, 0, "allocated or freed in process");
    assert!(driven > 50, "every lane drove: {driven}");
    assert!(held > 20, "knobs held lanes off: {held}");
    assert_eq!(handle.shared.leaked_garbage(), 0);
}
