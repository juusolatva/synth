//! Command and strip builders shared by the mixer test files.
#![allow(dead_code)] // each test binary uses a different subset

use engine::mixer::{StripInit, StripRef};
use engine::synth::{SynthInstrument, SynthPatch};
use engine::{Command, EngineHandle};
use project::ids::ParamId;
pub use project::ids::Slot;

use super::rig::*;

pub fn track_param(id: ParamId, value: f32) -> Command {
    Command::SetParam { id, value }
}

pub fn mute(slot: Slot) -> Command {
    Command::SetMute {
        strip: StripRef::Track(slot.0),
        on: true,
    }
}

pub fn unmute(slot: Slot) -> Command {
    Command::SetMute {
        strip: StripRef::Track(slot.0),
        on: false,
    }
}

pub fn solo(slot: Slot) -> Command {
    Command::SetSolo {
        strip: StripRef::Track(slot.0),
        on: true,
    }
}

pub fn unsolo(slot: Slot) -> Command {
    Command::SetSolo {
        strip: StripRef::Track(slot.0),
        on: false,
    }
}

/// A send of a track strip to a return.
pub struct SendSpec {
    pub slot: u8,
    pub level_db: f32,
    pub pre: bool,
}

pub fn with_send(send: SendSpec) -> StripInit {
    StripInit {
        sends: vec![(send.slot, send.level_db, send.pre)],
        ..neutral()
    }
}

pub fn synth_track(patch: SynthPatch, init: &StripInit) -> Vec<Command> {
    vec![
        strip_cmd(StripRef::Track(0), init),
        instrument_cmd(0, SynthInstrument::new(SRF, patch)),
    ]
}

pub fn note_on(pitch: u8) -> Command {
    Command::NoteOn {
        track: 0,
        pitch,
        vel: 127,
    }
}

pub fn dc_master(
    level: f32,
    init: &StripInit,
    cmds: Vec<Command>,
) -> (engine::Engine, EngineHandle) {
    let (e, mut h) = bare();
    send_batch(
        &mut h,
        vec![strip_cmd(StripRef::Track(0), init), dc_cmd(0, level)],
    );
    send(&mut h, cmds);
    (e, h)
}

pub fn settled_peaks(e: &mut engine::Engine, h: &EngineHandle) -> (f32, f32) {
    render_blocks(e, 300);
    h.shared.meters.master().take();
    render_blocks(e, 4);
    let r = h.shared.meters.master().take();
    (r.peak_l, r.peak_r)
}

pub fn close(got: (f32, f32), want: (f32, f32)) {
    assert!(
        (got.0 - want.0).abs() < 2e-4 && (got.1 - want.1).abs() < 2e-4,
        "got {got:?}, want {want:?}"
    );
}
