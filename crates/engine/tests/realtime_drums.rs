//! Drum kits on the audio thread: swapping a track between synth and kit with
//! notes sounding, pad patches and knobs, and chokes never allocate or free
//! (PLAN.md 10).

mod common;

use common::rig::{Pad, drum_pads, instrument_cmd, kit_cmd, pad_param_cmd, pad_patch_cmd};
use engine::mixer::{InstrumentBox, InstrumentSwap};
use engine::synth::{SynthInstrument, SynthPatch};
use engine::{Command, Engine, EngineConfig, EngineHandle, TransportCmd};
use project::ids::synth;

#[path = "common/alloc_guard.rs"]
mod alloc_guard;

use alloc_guard::{AudioThreadGuard, violations};

#[global_allocator]
static GUARD: AudioThreadGuard = AudioThreadGuard;

const SIZES: [usize; 4] = [1, 17, 64, 1021];

/// A synth swap as the UI builds it, with the patch for introspection.
fn synth_cmd(patch: SynthPatch) -> Command {
    Command::SetInstrument(Box::new(InstrumentSwap {
        track: 0,
        patch: Some(patch),
        instrument: Some(InstrumentBox(Box::new(SynthInstrument::new(
            common::SR as f32,
            patch,
        )))),
    }))
}

/// Engine, handle and buffer, processing under the guard.
struct Rig {
    engine: Engine,
    handle: EngineHandle,
    buf: Vec<f32>,
    freed: usize,
}

impl Rig {
    fn new() -> Self {
        let (engine, handle) = Engine::new(EngineConfig {
            sample_rate: common::SR,
        });
        Self {
            engine,
            handle,
            buf: vec![0.0; 2 * 1021],
            freed: 0,
        }
    }

    /// Sends `cmds`, renders a few callbacks of `size` frames and returns the
    /// peak. Commands are built and garbage freed outside the audio scope.
    fn step(&mut self, cmds: Vec<Command>, size: usize) -> f32 {
        for cmd in cmds {
            self.handle.send(cmd).unwrap();
        }
        let mut peak = 0.0f32;
        for _ in 0..(2048usize.div_ceil(size)) {
            let out = &mut self.buf[..2 * size];
            self.engine.process(out);
            peak = out.iter().fold(peak, |m, x| m.max(x.abs()));
        }
        self.freed += self.handle.collect_garbage();
        peak
    }
}

fn note(pitch: u8) -> Command {
    Command::NoteOn {
        track: 0,
        pitch,
        vel: 100,
    }
}

/// Synth with held notes to kit; pads changed, hit and choked; back to synth
/// with pads sounding.
fn swap_round(rig: &mut Rig, size: usize) {
    let kick = drum_pads()[0].patch;
    let synth_peak = rig.step(vec![note(48), note(55)], size);
    rig.step(vec![kit_cmd()], size);
    let kit_peak = rig.step(vec![note(60), note(65)], size);
    assert!(
        synth_peak > 0.01 && kit_peak > 0.01,
        "{synth_peak} {kit_peak}"
    );
    rig.step(
        vec![
            note(65), // the open hi-hat again, then choked
            pad_patch_cmd(Pad(1), kick),
            note(62),
            note(64),
            pad_param_cmd(Pad(0), (synth::AMP_DECAY_S, 1.0)),
            pad_param_cmd(Pad(3), (synth::AMP_SUSTAIN, 0.5)),
            pad_param_cmd(Pad(2), (synth::osc(0, synth::OSC_ENV_DECAY_S), 0.1)),
        ],
        size,
    );
    assert_eq!(rig.engine.live_pad_patch(0, 1), Some(kick));
    assert_eq!(rig.engine.live_patch(0), None, "a kit has no patch");
    // A whole-patch swap and a pad patch for no pad do nothing on a kit.
    rig.step(
        vec![
            Command::SetPatch(Box::new(engine::PatchSwap {
                track: 0,
                patch: kick,
            })),
            pad_patch_cmd(Pad(9), kick),
            note(60),
        ],
        size,
    );
    let kit = rig.engine.mixer_state().instruments[0].clone();
    assert_eq!(
        kit.expect("installed").patch,
        None,
        "not recorded for a kit"
    );
    rig.step(vec![synth_cmd(SynthPatch::default()), note(52)], size);
    // And a pad patch for a synth.
    rig.step(vec![pad_patch_cmd(Pad(0), kick)], size);
    assert_eq!(rig.engine.live_patch(0), Some(SynthPatch::default()));
}

#[test]
fn swapping_synth_and_kit_with_sounding_notes_never_allocates() {
    let mut rig = Rig::new();
    let before = violations();
    rig.step(
        vec![
            Command::SetScore(common::song_a()),
            Command::Transport(TransportCmd::Play),
        ],
        64,
    );
    for size in SIZES.iter().cycle().take(12) {
        swap_round(&mut rig, *size);
    }
    assert_eq!(violations() - before, 0, "allocated or freed in process");
    // Per round: two instrument swaps with their old instruments, three pad
    // patches and one patch.
    assert_eq!(rig.freed, 12 * 8);
    assert_eq!(rig.handle.shared.leaked_garbage(), 0);
}

#[test]
fn a_replaced_kit_comes_back_through_the_garbage_queue() {
    let mut rig = Rig::new();
    let before = violations();
    rig.step(vec![kit_cmd(), note(60)], 64);
    rig.step(vec![kit_cmd()], 64);
    rig.step(
        vec![instrument_cmd(
            0,
            common::rig::ConstInstrument { level: 0.0 },
        )],
        64,
    );
    assert_eq!(violations() - before, 0);
    assert_eq!(rig.freed, 6, "three swaps and three old instruments");
}
