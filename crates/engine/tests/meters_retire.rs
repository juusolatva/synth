//! A strip that is replaced or removed hands the meter totals it has not
//! published yet to its slot first, so its peak is not lost.

mod common;

use common::rig::*;
use engine::mixer::{StripInit, StripRef};
use engine::{Command, Engine, EngineHandle, MAX_COMMANDS_PER_BLOCK};

const LEVEL: f32 = 0.5;

/// Track 0 plays DC at `LEVEL`; its first block has run and been published
/// and the peak taken, so the slot is empty.
fn running() -> (Engine, EngineHandle) {
    let (mut e, mut h) = bare();
    send_batch(
        &mut h,
        vec![strip_cmd(StripRef::Track(0), &neutral()), dc_cmd(0, LEVEL)],
    );
    let mut out = vec![0.0; 2 * 64];
    e.process(&mut out);
    h.shared.meters.track(0).take();
    (e, h)
}

/// One 128-frame callback in which `cmd` only takes effect at its second
/// block: `MAX_COMMANDS_PER_BLOCK` no-ops fill the first block's budget. The
/// first block runs on the old strip.
fn callback_with_late(e: &mut Engine, h: &mut EngineHandle, cmd: Command) -> f32 {
    for _ in 0..MAX_COMMANDS_PER_BLOCK {
        h.send(Command::Panic).unwrap();
    }
    h.send(cmd).unwrap();
    let mut out = vec![0.0; 2 * 128];
    e.process(&mut out);
    h.shared.meters.track(0).take().peak_l
}

#[test]
fn a_removed_strip_publishes_its_peak() {
    let (mut e, mut h) = running();
    let peak = callback_with_late(&mut e, &mut h, Command::RemoveStrip(StripRef::Track(0)));
    assert!(peak > 0.4, "{peak}");
}

#[test]
fn a_replaced_strip_publishes_its_peak() {
    let (mut e, mut h) = running();
    // The new strip is muted, so any peak comes from the old one.
    let muted = StripInit {
        mute: true,
        ..neutral()
    };
    let replace = strip_cmd(StripRef::Track(0), &muted);
    let peak = callback_with_late(&mut e, &mut h, replace);
    assert!(peak > 0.4, "{peak}");
}

#[test]
fn a_strip_installed_into_a_reused_slot_reads_no_stale_peak() {
    let (mut e, mut h) = running();
    let mut out = vec![0.0; 2 * 64];
    e.process(&mut out);
    h.send(Command::RemoveStrip(StripRef::Track(0))).unwrap();
    e.process(&mut out);
    e.process(&mut out);
    // The slot is empty and unpolled: the removed strip's peak still sits in it.
    send_batch(&mut h, vec![strip_cmd(StripRef::Track(0), &neutral())]);
    e.process(&mut out);
    let m = h.shared.meters.track(0).take();
    assert_eq!((m.peak_l, m.peak_r, m.gr_db), (0.0, 0.0, 0.0), "{m:?}");
}
