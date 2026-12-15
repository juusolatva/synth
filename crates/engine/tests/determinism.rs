//! Output must not depend on the device callback size (PLAN.md 2.2, 10).
//!
//! Commands are either queued before frame 0, or injected by the harness
//! exactly at an internal 64-frame block boundary: the harness splits a
//! callback at that boundary, pushes the command, then continues. This mirrors
//! a live command arriving between two blocks.

use engine::{BLOCK_FRAMES, Command, Engine, EngineConfig, EngineHandle};
use project::ids::{ParamId, strip, synth};

const SR: u32 = 48_000;
const TOTAL_FRAMES: usize = 800 * BLOCK_FRAMES + 777;

fn fader(db: f32) -> Command {
    Command::SetParam {
        id: ParamId::master(strip::FADER_DB),
        value: db,
    }
}

fn synth_param(param: u16, value: f32) -> Command {
    Command::SetParam {
        id: ParamId::synth(0, param),
        value,
    }
}

fn note_on(pitch: u8, vel: u8) -> Command {
    Command::NoteOn {
        track: 0,
        pitch,
        vel,
    }
}

/// (block index, command), sorted by block. Covers the synth's stateful
/// paths: chords, stealing, noise (seeded), mono legato with glide, live
/// parameter ramps and panic.
fn script() -> Vec<(usize, Command)> {
    let mut chord: Vec<(usize, Command)> = (0..18)
        .map(|k| (520, note_on(36 + 2 * k, 70 + k)))
        .collect();
    chord.extend([
        (530, synth_param(synth::NOISE_LEVEL, 0.3)),
        (540, synth_param(synth::osc(0, synth::OSC_WAVE), 3.0)),
        (541, synth_param(synth::osc(0, synth::OSC_PULSE_WIDTH), 0.2)),
        (560, synth_param(synth::PAN, -0.4)),
        (580, synth_param(synth::VOICES, 1.0)),
        (580, synth_param(synth::LEGATO, 1.0)),
        (580, synth_param(synth::GLIDE_S, 0.03)),
        (590, note_on(48, 100)),
        (600, note_on(55, 100)),
        (640, note_on(60, 100)),
        (
            660,
            Command::NoteOff {
                track: 0,
                pitch: 60,
            },
        ),
        (
            680,
            Command::NoteOff {
                track: 0,
                pitch: 55,
            },
        ),
    ]);
    let mut v = vec![
        (
            0,
            Command::NoteOn {
                track: 0,
                pitch: 69,
                vel: 127,
            },
        ),
        (37, fader(-6.0)),
        (
            100,
            Command::NoteOn {
                track: 0,
                pitch: 76,
                vel: 90,
            },
        ), // pitch change while sounding
        (150, fader(6.0)),
        (
            151,
            Command::NoteOn {
                track: 0,
                pitch: 76,
                vel: 127,
            },
        ),
        (300, fader(30.0)), // clamped to +6 dB: drives the limiter
        (
            400,
            Command::NoteOff {
                track: 0,
                pitch: 76,
            },
        ),
        (
            450,
            Command::NoteOn {
                track: 0,
                pitch: 60,
                vel: 64,
            },
        ),
        (450, fader(0.0)),
    ];
    v.extend(chord);
    v.push((700, Command::Panic));
    v
}

/// Commands that are all queued before frame 0. They all apply in block 0, so
/// the end state must still make sound (a trailing `Panic` would make the
/// whole render silent and the comparison meaningless).
fn upfront_script() -> Vec<Command> {
    vec![
        Command::NoteOn {
            track: 0,
            pitch: 69,
            vel: 127,
        },
        fader(6.0),
        Command::NoteOn {
            track: 0,
            pitch: 71,
            vel: 127,
        },
    ]
}

/// Renders with a repeating pattern of callback sizes.
fn render(sizes: &[usize], inject_at_blocks: bool) -> Vec<f32> {
    let (mut engine, mut handle): (Engine, EngineHandle) =
        Engine::new(EngineConfig { sample_rate: SR });
    let mut pending = if inject_at_blocks {
        script()
    } else {
        Vec::new()
    }
    .into_iter()
    .peekable();
    if !inject_at_blocks {
        for cmd in upfront_script() {
            handle.send(cmd).unwrap();
        }
    }
    let mut out = vec![0.0f32; TOTAL_FRAMES * 2];
    let mut frame = 0;
    let mut size_iter = sizes.iter().cycle();
    while frame < TOTAL_FRAMES {
        // Inject every command due at this exact block boundary.
        while let Some(&(block, cmd)) = pending.peek() {
            if block * BLOCK_FRAMES == frame {
                handle.send(cmd).unwrap();
                pending.next();
            } else {
                break;
            }
        }
        let mut n = (*size_iter.next().unwrap()).min(TOTAL_FRAMES - frame);
        if let Some(&(block, _)) = pending.peek() {
            n = n.min(block * BLOCK_FRAMES - frame); // stop at the next injection point
        }
        engine.process(&mut out[frame * 2..(frame + n) * 2]);
        frame += n;
    }
    assert!(pending.next().is_none(), "every command was injected");
    out
}

const SIZES: [&[usize]; 6] = [
    &[64],
    &[1],
    &[17],
    &[512],
    &[1021],
    &[1, 300, 17, 64, 999, 5, 128, 2, 4096],
];

#[test]
fn identical_output_for_any_callback_size_with_injected_commands() {
    let reference = render(SIZES[0], true);
    assert!(
        reference.iter().any(|&x| x != 0.0),
        "the script makes sound"
    );
    for sizes in &SIZES[1..] {
        let out = render(sizes, true);
        let first_diff = reference
            .iter()
            .zip(&out)
            .position(|(a, b)| a.to_bits() != b.to_bits());
        assert_eq!(
            first_diff, None,
            "callback sizes {sizes:?} differ at sample {first_diff:?}"
        );
    }
}

#[test]
fn identical_output_for_any_callback_size_with_commands_queued_up_front() {
    let reference = render(SIZES[0], false);
    assert!(
        reference.iter().any(|&x| x != 0.0),
        "the script makes sound"
    );
    for sizes in &SIZES[1..] {
        assert!(
            render(sizes, false) == reference,
            "callback sizes {sizes:?} differ"
        );
    }
}

#[test]
fn output_never_exceeds_the_ceiling() {
    let ceiling = dsp::db::db_to_gain(-1.0);
    let out = render(SIZES[0], true);
    let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(peak <= ceiling, "peak {peak}");
}
