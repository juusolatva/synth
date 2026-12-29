//! `SetPadChoke` through the whole engine: it acts from the next hit, a ride
//! or crash that joins a group is cut by it, and a missing pad or instrument
//! is ignored.

mod common;

use common::rig::{hold_crash_bank, kit_cmd, preset_synth};
use common::{SR, callbacks};
use engine::{Command, Engine, EngineConfig, EngineHandle, offline};
use project::ids::{KitId, PatchId, StripId, TrackId};
use project::model::{InstrumentRef, KitSpec, PadSource, PadSpec, Project, Track};
use project::patch::{PatchSpec, presets};

/// Positions in the factory kit, and the note of each.
const SNARE: (u8, u8) = (1, 38);
const CLOSED_HAT: (u8, u8) = (2, 42);
const CRASH: (u8, u8) = (4, 49);
const RIDE: (u8, u8) = (5, 51);
/// Half a second.
const HALF: usize = SR as usize / 2;

/// `SetInstrument` for the factory kit on slot 0.
fn factory_kit() -> Command {
    let mut p = Project::default();
    let mut pads = Vec::new();
    for (id, (pad, preset)) in (1..).zip(presets::basic_kit()) {
        let id = PatchId(id);
        p.patches.push(PatchSpec { id, ..preset });
        pads.push(PadSpec {
            source: PadSource::Patch(id),
            ..pad
        });
    }
    let kit = KitId(100);
    p.drum_kits.push(KitSpec {
        id: kit,
        name: presets::BASIC_KIT_NAME.to_owned(),
        pads,
    });
    p.tracks.push(Track {
        id: TrackId(101),
        instrument: InstrumentRef::DrumKit(kit),
        ..Track::default()
    });
    let snapshot = p.strip_snapshot(StripId::Track(TrackId(101)));
    let swap = engine::build::instrument_swap(&snapshot.expect("the track"), SR);
    Command::SetInstrument(swap.expect("a kit"))
}

fn start(commands: Vec<Command>) -> (Engine, EngineHandle) {
    hold_crash_bank();
    let (mut engine, mut handle) = Engine::new(EngineConfig { sample_rate: SR });
    send(&mut handle, commands);
    offline::render(&mut engine, 64, 64);
    (engine, handle)
}

fn send(handle: &mut EngineHandle, commands: Vec<Command>) {
    for command in commands {
        handle.send(command).expect("room");
    }
}

fn hit((_, pitch): (u8, u8), vel: u8) -> Command {
    Command::NoteOn {
        track: 0,
        pitch,
        vel,
    }
}

fn join((pad, _): (u8, u8), group: u8) -> Command {
    Command::SetPadChoke {
        track: 0,
        pad,
        group,
    }
}

fn peak(x: &[f32]) -> f32 {
    x.iter().fold(0.0, |m, v| m.max(v.abs()))
}

#[test]
fn a_change_cuts_nothing_until_the_next_hit() {
    let play = |change: bool| {
        let (mut engine, mut handle) = start(vec![factory_kit(), hit(CRASH, 110)]);
        offline::render(&mut engine, HALF, 64);
        if change {
            send(&mut handle, vec![join(CRASH, 3), join(SNARE, 3)]);
        }
        let ringing = offline::render(&mut engine, HALF, 64);
        send(&mut handle, vec![hit(SNARE, 100)]);
        offline::render(&mut engine, HALF, 64);
        (ringing, offline::render(&mut engine, HALF, 64), engine)
    };
    let (kept_ringing, kept_after, _) = play(false);
    let (ringing, after, engine) = play(true);
    assert_eq!(engine.pad_choke(0, CRASH.0), Some(3));
    assert!(
        ringing == kept_ringing,
        "the change itself touched the sound"
    );
    assert!(peak(&ringing) > 0.01);
    assert!(peak(&after) < peak(&kept_after) / 4.0, "the next hit cuts");
}

/// A hit at velocity 1 is enough: that is the softest the app writes.
#[test]
fn a_cymbal_that_joins_a_group_is_cut_by_the_softest_hit_in_it() {
    for cymbal in [CRASH, RIDE] {
        let tail = |group: u8| {
            let (mut engine, mut handle) = start(vec![factory_kit(), hit(cymbal, 110)]);
            offline::render(&mut engine, HALF, 64);
            // The closed hi-hat is in group 1 already.
            send(&mut handle, vec![join(cymbal, group), hit(CLOSED_HAT, 1)]);
            offline::render(&mut engine, 2 * HALF, 64);
            peak(&offline::render(&mut engine, HALF, 64))
        };
        let (apart, joined) = (tail(0), tail(1));
        assert!(apart > 0.001, "{cymbal:?} rings: {apart}");
        assert!(joined < apart / 20.0, "{cymbal:?}: {joined} of {apart}");
    }
}

/// Both commands come in one drain, so the hit is still pending when the group
/// changes: it was sent first and cuts by the groups of that moment.
#[test]
fn a_hit_sent_before_the_change_keeps_the_old_group() {
    let tail = |group: u8| {
        let (mut engine, mut handle) = start(vec![factory_kit(), hit(CRASH, 110)]);
        offline::render(&mut engine, HALF, 64);
        send(&mut handle, vec![hit(CLOSED_HAT, 1), join(CRASH, group)]);
        offline::render(&mut engine, 2 * HALF, 64)
    };
    let kept = tail(0);
    assert!(peak(&kept[kept.len() / 2..]) > 0.001, "the crash rings");
    assert!(tail(1) == kept, "the earlier hit used the new group");
}

#[test]
fn no_pad_and_no_kit_are_ignored() {
    let (mut engine, mut handle) = start(vec![kit_cmd()]);
    send(&mut handle, vec![join((15, 0), 2), join((200, 0), 2)]);
    offline::render(&mut engine, 64, 64);
    assert_eq!(engine.pad_choke(0, 15), None);
    assert_eq!(engine.pad_choke(0, 2), Some(1));

    let (synth, _) = preset_synth(1);
    send(&mut handle, vec![synth, join((0, 0), 2)]);
    offline::render(&mut engine, 64, 64);
    assert_eq!(engine.pad_choke(0, 0), None);
    // And a slot with nothing on it.
    let empty = Command::SetPadChoke {
        track: 7,
        pad: 0,
        group: 2,
    };
    send(&mut handle, vec![empty]);
    offline::render(&mut engine, 64, 64);
}

#[test]
fn choke_changes_between_hits_are_callback_size_invariant() {
    hold_crash_bank();
    callbacks::assert_size_invariant(0.05, |sizes| {
        let injected = vec![
            (10, hit(CRASH, 110)),
            (20, join(CRASH, 1)),
            (40, hit(CLOSED_HAT, 90)),
            (60, hit(RIDE, 100)),
            (61, join(RIDE, 1)),
            (90, hit(CLOSED_HAT, 1)),
            (100, join(RIDE, 0)),
            (101, hit(RIDE, 100)),
            (130, hit(CLOSED_HAT, 100)),
        ];
        callbacks::render_script(sizes, vec![factory_kit()], injected)
    });
}
