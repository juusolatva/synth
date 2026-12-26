//! A knob turned under a lane holds the lane off, and what ends the hold. Also
//! lanes across the commands that move what they drive.

mod common;

use std::sync::{Arc, Mutex};

use common::lanes::*;
use common::rig::{SR, dc_cmd};
use common::{BEAT, compile};
use dsp::StereoBuf;
use engine::mixer::{EffectBox, InsertSwap, Strip, StripKind, StripRef, StripSwap};
use engine::{Command, Effect, ProcessCtx, TransportCmd};
use project::automation::LaneTarget;
use project::model::{EffectKind, Project};

/// The value of every lane of [`automated`], and another for its knob.
const LANE_DB: f32 = -120.0;
const KNOB_DB: f32 = 0.0;

/// A DC source under a fader lane that silences it.
fn automated() -> Song {
    let p = with_lane(song(), &fader(), constant(LANE_DB));
    let mut song = Song::new(p);
    song.send(dc_cmd(0, 0.25));
    song.blocks(1);
    song
}

#[test]
fn a_turned_knob_is_heard_until_the_lanes_are_followed_again() {
    let mut song = automated();
    assert!(song.level() < 1e-6);
    song.param(&fader(), -6.0);
    let knob = song.level();
    assert!(knob > 0.05, "{knob}");
    assert_eq!(song.value(&fader()), None);
    song.param(&fader(), KNOB_DB);
    assert!(song.level() > knob, "the held knob still turns");
    song.send(Command::FollowLanes);
    assert!(song.level() < 1e-6);
    assert_eq!(song.value(&fader()), Some(LANE_DB));
}

#[test]
fn a_value_sent_again_holds_nothing() {
    let mut song = automated();
    song.param(&fader(), KNOB_DB);
    assert!(song.level() < 1e-6);
    assert_eq!(song.value(&fader()), Some(LANE_DB));
}

/// A knob can hold the Sync lane off, and then the rate is heard.
#[test]
fn the_rate_lane_under_a_sync_lane_is_followed() {
    let (sync, rate) = (of_insert(0, "sync"), of_insert(0, "rate_hz"));
    let p = with_insert(song(), EffectKind::Chorus);
    let p = with_lane(p, &sync, constant(6.0));
    let mut song = Song::new(with_lane(p, &rate, constant(2.0)));
    song.blocks(1);
    // The knob is at 0 already, so it has to turn away first.
    song.param(&sync, 3.0);
    song.param(&sync, 0.0);
    song.blocks(1);
    assert_eq!(song.value(&sync), None, "held off");
    assert_eq!(song.value(&rate), Some(2.0));
}

#[test]
fn a_bypass_sent_again_holds_nothing() {
    let target = of_insert(0, "bypass");
    let p = with_insert(song(), EffectKind::Drive);
    let mut song = Song::new(with_lane(p, &target, constant(1.0)));
    song.blocks(1);
    song.param(&target, 0.0);
    song.blocks(1);
    assert_eq!(song.value(&target), Some(1.0));
    song.param(&target, 1.0);
    song.blocks(1);
    assert_eq!(song.value(&target), None, "a turned switch is held");
}

#[test]
fn an_automated_sound_parameter_is_held_whatever_is_sent() {
    let p = with_lane(song(), &cutoff(), constant(300.0));
    let mut song = Song::new(p);
    song.blocks(1);
    let knob = song.engine.live_patch(0).expect("a synth").filter.cutoff_hz;
    song.param(&cutoff(), knob);
    song.blocks(1);
    assert_eq!(song.value(&cutoff()), None);
}

/// What happens to the hold of the fader lane when `commands` run.
fn held_after(playing: bool, commands: impl FnOnce(&Song) -> Vec<Command>) -> bool {
    let mut song = automated();
    if playing {
        song.transport(TransportCmd::Play);
    }
    song.param(&fader(), -6.0);
    song.blocks(1);
    assert_eq!(song.value(&fader()), None, "held to start with");
    for cmd in commands(&song) {
        song.send(cmd);
    }
    song.blocks(1);
    // A replaced strip takes the lane again in the same block.
    song.value(&fader()).is_none()
}

fn transport(cmd: TransportCmd) -> impl FnOnce(&Song) -> Vec<Command> {
    move |_| vec![Command::Transport(cmd)]
}

fn insert_swap() -> Box<InsertSwap> {
    let model = project::model::InsertModel {
        kind: EffectKind::Eq,
        ..Default::default()
    };
    engine::build::insert_swap(SR, StripRef::Track(0), 0, &model)
}

#[test]
fn transport_commands_that_start_or_move_the_song_end_a_hold() {
    for cmd in [
        TransportCmd::Play,
        TransportCmd::PlayAfter(BEAT),
        TransportCmd::Seek(BEAT),
        TransportCmd::Stop,
    ] {
        assert!(!held_after(false, transport(cmd)), "stopped, {cmd:?}");
    }
    for cmd in [TransportCmd::Seek(BEAT), TransportCmd::Stop] {
        assert!(!held_after(true, transport(cmd)), "playing, {cmd:?}");
    }
    // These leave the playhead to go on as it did.
    assert!(held_after(true, transport(TransportCmd::Play)));
    assert!(held_after(true, transport(TransportCmd::Pause)));
    assert!(held_after(false, transport(TransportCmd::Pause)));
}

#[test]
fn commands_that_move_what_an_id_names_end_a_hold() {
    let strip = StripRef::Track(0);
    assert!(!held_after(false, |_| vec![Command::FollowLanes]));
    assert!(!held_after(false, |_| vec![Command::InsertEffect(
        insert_swap()
    )]));
    assert!(!held_after(false, |_| vec![Command::RemoveInsert {
        strip,
        slot: 0
    }]));
    assert!(!held_after(false, |_| vec![Command::MoveInsert {
        strip,
        from: 0,
        to: 1
    }]));
    assert!(!held_after(false, |song| vec![song.instrument_cmd()]));
    assert!(!held_after(false, |_| vec![Command::AddStrip(Box::new(
        StripSwap {
            target: strip,
            strip: Some(Strip::new(StripKind::Track, SR as f32)),
        }
    ))]));
    // The removed strip has nothing to drive: a new one is driven at once.
    assert!(!held_after(false, |_| vec![
        Command::RemoveStrip(strip),
        Command::AddStrip(Box::new(StripSwap {
            target: strip,
            strip: Some(Strip::new(StripKind::Track, SR as f32)),
        })),
    ]));
    assert!(held_after(false, |_| vec![Command::SetMute {
        strip,
        on: false
    }]));
}

#[test]
fn a_new_score_drops_only_the_holds_it_does_not_drive() {
    let p = with_lane(with_return(song(), -12.0), &fader(), constant(-20.0));
    let p = with_lane(p, &send_level(RETURN), constant(-30.0));
    let mut song = Song::new(p);
    song.blocks(1);
    let with_send = song.project.clone();
    let id = song.id(&send_level(RETURN));
    // Removing a send turns it down before the new score arrives.
    song.send(Command::SetParam { id, value: -120.0 });
    song.param(&fader(), -6.0);
    song.blocks(1);
    assert_eq!(song.engine.lane_value(id), None);
    song.edit(|p| p.tracks[0].strip.sends.clear());
    song.blocks(1);
    assert_eq!(song.value(&fader()), None, "still held");
    // Undo: the send is back and its lane drives.
    song.send(Command::SetParam { id, value: -12.0 });
    song.send(Command::SetScore(compile(&with_send)));
    song.blocks(1);
    assert_eq!(song.engine.lane_value(id), Some(-30.0));
    assert_eq!(song.value(&fader()), None);
}

/// The last value each parameter of an effect was given: what it plays.
#[derive(Debug, Clone, Default)]
struct Given(Arc<Mutex<[Option<f32>; 16]>>);

impl Given {
    fn param(&self, id: u16) -> Option<f32> {
        self.0.lock().unwrap()[usize::from(id)]
    }
}

impl Effect for Given {
    fn prepare(&mut self, _sr: f32, _max_block: usize) {}
    fn reset(&mut self) {}
    fn set_param(&mut self, id: u16, v: f32) {
        self.0.lock().unwrap()[usize::from(id)] = Some(v);
    }
    fn process(&mut self, _buf: &mut StereoBuf, _ctx: &ProcessCtx, _n: usize) {}
}

/// The Filter's cutoff is its parameter 1.
const CUTOFF: u16 = 1;
const KNOB_HZ: f32 = 1000.0;

/// Puts a Filter that records what it is given at `slot`, its knobs at
/// [`KNOB_HZ`].
fn given_filter(song: &mut Song, slot: u8) -> Given {
    let given = Given::default();
    let mut params = [0.0; 16];
    params[usize::from(CUTOFF)] = KNOB_HZ;
    song.send(Command::InsertEffect(Box::new(InsertSwap {
        strip: StripRef::Track(0),
        slot,
        kind: EffectKind::Filter,
        bypass: false,
        params,
        effect: Some(EffectBox(Box::new(given.clone()))),
    })));
    given
}

/// Two Filters, a lane on the cutoff of the first. Returns what each is given.
fn two_filters() -> (Song, [Given; 2]) {
    let p = with_insert(with_insert(song(), EffectKind::Filter), EffectKind::Filter);
    let p = with_lane(p, &of_insert(0, "cutoff_hz"), constant(200.0));
    let mut song = Song::new(p);
    for _ in 0..2 {
        song.send(Command::RemoveInsert {
            strip: StripRef::Track(0),
            slot: 0,
        });
    }
    let first = given_filter(&mut song, 0);
    let second = given_filter(&mut song, 1);
    song.blocks(1);
    (song, [first, second])
}

#[test]
fn a_lane_plays_over_an_insert_knob_which_waits_below_it() {
    let (mut song, [first, second]) = two_filters();
    let target = of_insert(0, "cutoff_hz");
    assert_eq!(
        (first.param(CUTOFF), second.param(CUTOFF)),
        (Some(200.0), None)
    );
    let knob = |song: &Song| song.engine.mixer_state().tracks[0].clone();
    let before = knob(&song);
    // The knob's own value again: the lane stays over it.
    song.param(&target, KNOB_HZ);
    song.blocks(1);
    assert_eq!(first.param(CUTOFF), Some(200.0));
    // Held: the knob reaches the effect.
    song.param(&target, 3000.0);
    song.blocks(1);
    assert_eq!(first.param(CUTOFF), Some(3000.0));
    assert_ne!(knob(&song), before);
    song.send(Command::FollowLanes);
    song.blocks(1);
    assert_eq!(first.param(CUTOFF), Some(200.0));
    song.edit(|p| p.tracks[0].strip.inserts[0].automation.clear());
    song.blocks(1);
    assert_eq!(first.param(CUTOFF), Some(3000.0));
}

/// The project after the two inserts changed places.
fn swapped(p: &Project) -> Project {
    let mut p = p.clone();
    p.tracks[0].strip.inserts.swap(0, 1);
    p
}

#[test]
fn a_moved_insert_takes_its_lane_along_whenever_the_score_comes() {
    let (mut song, [first, second]) = two_filters();
    let target: LaneTarget = of_insert(0, "cutoff_hz");
    // Held while stopped, then moved: the hold names a position and ends.
    song.param(&target, 3000.0);
    song.blocks(1);
    song.send(Command::MoveInsert {
        strip: StripRef::Track(0),
        from: 0,
        to: 1,
    });
    song.blocks(1);
    // The old score drives the position, whichever effect is there now; the
    // moved one is back at its knob.
    assert_eq!(first.param(CUTOFF), Some(3000.0));
    assert_eq!(second.param(CUTOFF), Some(200.0));
    let moved = swapped(&song.project);
    song.edit(|p| *p = moved);
    song.blocks(1);
    assert_eq!(first.param(CUTOFF), Some(200.0));
    assert_eq!(second.param(CUTOFF), Some(KNOB_HZ));
    // Removed: the other takes its place and is driven by nothing.
    song.send(Command::RemoveInsert {
        strip: StripRef::Track(0),
        slot: 1,
    });
    song.edit(|p| {
        p.tracks[0].strip.inserts.remove(1);
    });
    song.blocks(1);
    assert_eq!(second.param(CUTOFF), Some(KNOB_HZ));
    assert_eq!(first.param(CUTOFF), Some(200.0), "retired with its lane");
}

#[test]
fn a_replaced_patch_or_strip_is_driven_in_the_same_block() {
    let p = with_lane(song(), &cutoff(), constant(300.0));
    let p = with_lane(p, &fader(), constant(LANE_DB));
    let mut song = Song::new(p);
    song.send(dc_cmd(0, 0.25));
    song.blocks(1);
    let mut patch = engine::synth::SynthPatch::sine();
    patch.filter.cutoff_hz = 5000.0;
    song.send(song.instrument_cmd());
    song.blocks(1);
    song.send(Command::SetPatch(Box::new(engine::PatchSwap {
        track: 0,
        patch,
    })));
    song.blocks(1);
    assert_eq!(song.value(&cutoff()), Some(300.0));
    assert_eq!(song.engine.live_patch(0), Some(patch));
    song.send(dc_cmd(0, 0.25));
    song.send(Command::AddStrip(Box::new(StripSwap {
        target: StripRef::Track(0),
        strip: Some(Strip::new(StripKind::Track, SR as f32)),
    })));
    assert!(song.level() < 1e-6, "the new strip is under the lane");
    assert_eq!(song.value(&fader()), Some(LANE_DB));
}
