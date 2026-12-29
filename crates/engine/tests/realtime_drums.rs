//! Drum kits on the audio thread: swapping a track between synth and kit with
//! notes sounding, pad patches and knobs, and chokes never allocate or free
//! (PLAN.md 10). Every instrument is built from a project snapshot with
//! `engine::build::instrument_swap`, as the UI builds it.

mod common;

use common::rig::{
    Pad, crash_patch, instrument_cmd, kit_cmd, pad_param_cmd, pad_patch_cmd, pad_preset,
    preset_synth,
};
use engine::{Command, Engine, EngineConfig, EngineHandle, TransportCmd};
use project::ids::synth;

#[path = "common/alloc_guard.rs"]
mod alloc_guard;

use alloc_guard::{AudioThreadGuard, violations};

#[global_allocator]
static GUARD: AudioThreadGuard = AudioThreadGuard;

const SIZES: [usize; 4] = [1, 17, 64, 1021];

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
    let kick = pad_preset(Pad(0));
    // Built outside the audio scope, as on the UI thread.
    let (synth_cmd, synth_patch) = preset_synth(1);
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
    rig.step(vec![synth_cmd, note(52)], size);
    // And a pad patch for a synth.
    rig.step(vec![pad_patch_cmd(Pad(0), kick)], size);
    assert_eq!(rig.engine.live_patch(0), Some(synth_patch));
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

/// Choke groups changed while pads and cymbals ring, and for no pad.
#[test]
fn choke_changes_never_allocate() {
    let mut rig = Rig::new();
    let before = violations();
    rig.step(vec![kit_cmd(), pad_patch_cmd(Pad(4), crash_patch())], 64);
    for round in 0..24u8 {
        let group = |pad| Command::SetPadChoke {
            track: 0,
            pad,
            group: round % 3,
        };
        let mut cmds = vec![note(67), note(65)];
        cmds.extend([4, 3, 2, 9].map(group));
        cmds.push(note(64));
        rig.step(cmds, SIZES[usize::from(round) % 4]);
    }
    assert_eq!(violations() - before, 0, "allocated or freed in process");
    assert_eq!(rig.handle.shared.leaked_garbage(), 0);
}

/// Pads with unison of every count, mod slots, LFO 2 and pink noise, turned
/// while they sound.
#[test]
fn pads_with_unison_and_mod_slots_never_allocate() {
    use project::ids::synth::{ModField, mod_slot};
    use project::patch::{ModDest, ModSource};
    let mut rig = Rig::new();
    let before = violations();
    rig.step(vec![kit_cmd()], 64);
    for round in 0..24u32 {
        let pad = Pad((round % 4) as u8);
        let values = [
            (synth::osc(0, synth::OSC_UNISON), (1 + round % 8) as f32),
            (synth::osc(0, synth::OSC_UNI_DETUNE), (round % 60) as f32),
            (synth::UNISON_SPREAD, (round / 5 % 2) as f32),
            (synth::NOISE_KIND, 1.0),
            (synth::LFO2_SYNC, (round % 16) as f32),
            (mod_slot(0, ModField::From), ModSource::Lfo2 as u8 as f32),
            (mod_slot(0, ModField::To), ModDest::Pan as u8 as f32),
            (mod_slot(0, ModField::Amount), 0.5),
        ];
        let mut cmds: Vec<_> = [60, 62, 64, 65].map(note).into();
        cmds.extend(values.map(|value| pad_param_cmd(pad, value)));
        let peak = rig.step(cmds, SIZES[round as usize % 4]);
        assert!(peak > 0.01, "{peak}");
    }
    assert_eq!(violations() - before, 0, "allocated or freed in process");
}

/// Kit with a crash on the closed hi-hat's pad, so that the open one chokes
/// it, at `sample_rate`.
fn crash_round(sample_rate: u32) -> f32 {
    let (engine, handle) = Engine::new(EngineConfig { sample_rate });
    let mut rig = Rig {
        engine,
        handle,
        buf: vec![0.0; 2 * 1021],
        freed: 0,
    };
    let before = violations();
    let project = common::rig::drum_project(common::rig::kit_drums());
    let snapshot = project.strip_snapshot(project::ids::StripId::Track(project.tracks[0].id));
    let snapshot = snapshot.expect("the track");
    let kit = engine::build::instrument_swap(&snapshot, sample_rate).expect("a kit");
    rig.step(vec![Command::SetInstrument(kit)], 64);
    let (crash, kick) = (crash_patch(), pad_preset(Pad(0)));
    rig.step(vec![pad_patch_cmd(Pad(2), crash)], 64);
    let mut peak = 0.0f32;
    for round in 0..24 {
        let size = SIZES[round % 4];
        // more hits than can ring, then a choke
        for _ in 0..12 {
            peak = peak.max(rig.step(vec![note(64)], size));
        }
        rig.step(vec![note(65)], size);
        rig.step(vec![note(64), Command::Panic, note(64)], size);
        rig.step(vec![pad_patch_cmd(Pad(2), kick)], size);
        rig.step(vec![pad_patch_cmd(Pad(2), crash)], size);
        rig.step(vec![Command::Transport(TransportCmd::Play)], size);
        rig.step(vec![Command::Transport(TransportCmd::Stop)], size);
    }
    // A synth track playing it, and away from it again.
    let (synth_cmd, patch) = preset_synth(1);
    rig.step(vec![synth_cmd], 64);
    for swap in [crash, patch] {
        let swap = Box::new(engine::PatchSwap {
            track: 0,
            patch: swap,
        });
        rig.step(vec![Command::SetPatch(swap), note(48)], 17);
    }
    rig.step(vec![kit_cmd()], 64);
    assert_eq!(violations() - before, 0, "allocated or freed in process");
    assert_eq!(rig.handle.shared.leaked_garbage(), 0);
    peak
}

#[test]
fn a_crash_never_allocates_with_its_bank_full_or_empty() {
    let _bank = engine::crash::prepare_blocking(common::SR);
    assert!(crash_round(common::SR) > 0.01);
    // nobody prepares this rate: every crash hit is silent
    let empty = engine::crash::bank(44_100);
    crash_round(44_100);
    assert_eq!(empty.ready(), 0);
}

/// The ride hit, faded by its choke group and by a panic, hit while fading,
/// swapped off its pad and back while it rings, and left until it goes idle.
#[test]
fn a_ride_never_allocates() {
    let mut rig = Rig::new();
    let before = violations();
    rig.step(vec![kit_cmd()], 64);
    let (ride, kick) = (pad_preset(Pad(5)), pad_preset(Pad(0)));
    // The closed hi-hat's pad, so that the open one chokes it.
    rig.step(vec![pad_patch_cmd(Pad(2), ride)], 64);
    for round in 0..24 {
        let size = SIZES[round % 4];
        assert!(rig.step(vec![note(64)], size) > 0.01);
        rig.step(vec![note(65)], size);
        rig.step(vec![note(64), Command::Panic, note(64)], size);
        rig.step(vec![pad_patch_cmd(Pad(2), kick)], size);
        rig.step(vec![pad_patch_cmd(Pad(2), ride)], size);
    }
    // 10 s and more without a hit
    for _ in 0..250 {
        rig.step(Vec::new(), 1021);
    }
    assert_eq!(rig.step(Vec::new(), 64), 0.0, "idle");
    assert!(rig.step(vec![note(64)], 64) > 0.01);
    // A synth track playing it, and away from it again.
    let (synth_cmd, patch) = preset_synth(1);
    rig.step(vec![synth_cmd], 64);
    for swap in [ride, patch] {
        let swap = Box::new(engine::PatchSwap {
            track: 0,
            patch: swap,
        });
        assert!(rig.step(vec![Command::SetPatch(swap), note(48)], 17) > 0.01);
    }
    assert_eq!(violations() - before, 0, "allocated or freed in process");
    assert_eq!(rig.handle.shared.leaked_garbage(), 0);
}
