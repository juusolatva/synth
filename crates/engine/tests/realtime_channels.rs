//! Instrument channels on the audio thread: adding, editing, moving and
//! removing them and their effects, and swapping or removing the instrument
//! under them, never allocates or frees (PLAN.md 10).

mod common;

use common::rig::{
    Pad, crash_patch, drum_project, kit_drums, pad_patch_cmd, preset_synth, send_batch,
};
use engine::mixer::StripRef;
use engine::{Command, Engine, EngineConfig, EngineHandle};
use project::ids::{ParamId, PatchId, ReturnId, SYNTH_SUB, Slot, strip};
use project::model::{EffectKind, InsertModel, Project, ReturnModel, SendModel, StripModel};

#[path = "common/alloc_guard.rs"]
mod alloc_guard;

use alloc_guard::{AudioThreadGuard, violations};

#[global_allocator]
static GUARD: AudioThreadGuard = AudioThreadGuard;

const SIZES: [usize; 4] = [1, 17, 64, 1021];

struct Rig {
    engine: Engine,
    handle: EngineHandle,
    buf: Vec<f32>,
    freed: usize,
}

impl Rig {
    fn new() -> Self {
        let (engine, handle) = Engine::bare(EngineConfig {
            sample_rate: common::SR,
        });
        Self {
            engine,
            handle,
            buf: vec![0.0; 2 * 1021],
            freed: 0,
        }
    }

    /// Sends `cmds` as a batch, renders a few callbacks of `size` frames and
    /// returns the peak. Commands are built and garbage freed outside the
    /// audio scope.
    fn step(&mut self, cmds: Vec<Command>, size: usize) -> f32 {
        send_batch(&mut self.handle, cmds);
        let mut peak = 0.0f32;
        for _ in 0..(2048usize.div_ceil(size)) {
            let out = &mut self.buf[..2 * size];
            self.engine.process(out);
            peak = out.iter().fold(peak, |m, x| m.max(x.abs()));
        }
        self.freed += self.handle.collect_garbage();
        peak
    }

    fn subs(&self) -> usize {
        self.engine.mixer_state().subs.len()
    }
}

fn effect(kind: EffectKind) -> InsertModel {
    InsertModel {
        kind,
        ..InsertModel::default()
    }
}

fn channel() -> StripModel {
    StripModel {
        inserts: vec![effect(EffectKind::Compressor), effect(EffectKind::Delay)],
        sends: vec![SendModel {
            to: ReturnId(7),
            level_db: -9.0,
            pre_fader: false,
        }],
        ..StripModel::default()
    }
}

/// The kit track with a channel on every pad, and one reverb return.
fn project() -> Project {
    let mut p = drum_project(kit_drums());
    p.mixer.returns.push(ReturnModel {
        id: ReturnId(7),
        slot: Slot(0),
        strip: StripModel {
            inserts: vec![effect(EffectKind::Reverb)],
            ..StripModel::default()
        },
        ..ReturnModel::default()
    });
    for pad in p.drum_kits[0].pads.clone() {
        p.channels.insert(pad.patch(), channel());
    }
    p.channels.insert(PatchId(2), channel());
    p
}

fn hits() -> Vec<Command> {
    [48, 60, 62, 64, 65, 67]
        .into_iter()
        .map(|pitch| Command::NoteOn {
            track: 0,
            pitch,
            vel: 100,
        })
        .collect()
}

fn channels(subs: &[u8]) -> Vec<Command> {
    let list: Vec<_> = subs.iter().map(|&s| (s, channel())).collect();
    engine::build::channel_commands(Slot(0), &list, &[(ReturnId(7), Slot(0))], common::SR)
}

/// Every edit of a pad's channel.
fn edits() -> Vec<Command> {
    let pad = StripRef::Sub { track: 0, sub: 1 };
    let model = effect(EffectKind::Drive);
    let value = |param, value| Command::SetParam {
        id: ParamId::track_strip(0, param).for_sub(1),
        value,
    };
    vec![
        Command::InsertEffect(engine::build::insert_swap(common::SR, pad, 1, &model)),
        Command::MoveInsert {
            strip: pad,
            from: 1,
            to: 2,
        },
        value(strip::FADER_DB, -6.0),
        value(strip::PAN, 0.5),
        value(strip::SEND_LEVEL_DB_BASE, -3.0),
        value(strip::SEND_PRE_BASE, 1.0),
        Command::SetParam {
            id: ParamId::track_insert(0, 0, project::ids::insert::BYPASS).for_sub(1),
            value: 1.0,
        },
        Command::SetMute {
            strip: pad,
            on: true,
        },
        Command::RemoveInsert {
            strip: pad,
            slot: 0,
        },
    ]
}

/// Kit with channels, edited; to a synth with a channel; synth to synth; and
/// the track gone.
fn round(rig: &mut Rig, size: usize) {
    let p = project();
    // Built outside the audio scope, as on the UI thread.
    let resync = engine::build::resync_commands(&p.mixer_snapshot(), common::SR);
    rig.step(resync, size);
    assert_eq!(rig.subs(), 5);
    assert!(rig.step(hits(), size) > 0.01);
    rig.step(edits(), size);
    let replaced = channels(&[1, 2]);
    rig.step(replaced, size);
    rig.step(
        vec![Command::RemoveStrip(StripRef::Sub { track: 0, sub: 0 })],
        size,
    );
    let mut to_synth = vec![preset_synth(1).0];
    to_synth.extend(channels(&[SYNTH_SUB]));
    to_synth.extend(hits());
    assert!(rig.step(to_synth, size) > 0.01);
    assert_eq!(rig.subs(), 1);
    let sub = StripRef::Sub {
        track: 0,
        sub: SYNTH_SUB,
    };
    let mut synth_to_synth = vec![Command::RemoveStrip(sub)];
    synth_to_synth.extend(channels(&[SYNTH_SUB]));
    rig.step(synth_to_synth, size);
    let mut back = vec![common::rig::kit_cmd()];
    back.extend(channels(&[0, 1, 2, 3, 4]));
    back.extend(hits());
    rig.step(back, size);
    rig.step(vec![Command::RemoveStrip(StripRef::Track(0))], size);
    assert_eq!(rig.subs(), 0);
}

/// A crash pad in a channel of its own: hits, stealing, a choke and swaps, and
/// the channel taken away while it rings.
fn crash_channel_round(rig: &mut Rig, size: usize) {
    let resync = engine::build::resync_commands(&project().mixer_snapshot(), common::SR);
    rig.step(resync, size);
    let crash = pad_patch_cmd(Pad(2), crash_patch());
    rig.step(vec![crash], size);
    rig.step(channels(&[2]), size);
    let note = |pitch| Command::NoteOn {
        track: 0,
        pitch,
        vel: 127,
    };
    for _ in 0..12 {
        rig.step(vec![note(64)], size);
    }
    rig.step(vec![note(65), note(64)], size);
    let channel = StripRef::Sub { track: 0, sub: 2 };
    rig.step(vec![Command::RemoveStrip(channel)], size);
    rig.step(vec![Command::Panic, note(64)], size);
    rig.step(vec![common::rig::kit_cmd()], size);
}

#[test]
fn a_crash_in_a_channel_never_allocates() {
    let mut rig = Rig::new();
    let before = violations();
    // first with nothing calculated: no other test here prepares the bank
    crash_channel_round(&mut rig, 64);
    let _bank = engine::crash::prepare_blocking(common::SR);
    for size in SIZES {
        crash_channel_round(&mut rig, size);
    }
    assert_eq!(violations() - before, 0, "allocated or freed in process");
    assert_eq!(rig.handle.shared.leaked_garbage(), 0);
}

#[test]
fn editing_and_swapping_channels_never_allocates() {
    let mut rig = Rig::new();
    let before = violations();
    // The first round finds the return slot empty, so it frees one strip
    // fewer than the rest, which all free the same.
    round(&mut rig, 64);
    let mut per_round = None;
    for size in SIZES.iter().cycle().take(8) {
        let freed = rig.freed;
        round(&mut rig, *size);
        let now = rig.freed - freed;
        assert_eq!(*per_round.get_or_insert(now), now, "size {size}");
    }
    assert_eq!(violations() - before, 0, "allocated or freed in process");
    assert_eq!(rig.handle.shared.leaked_garbage(), 0);
}
