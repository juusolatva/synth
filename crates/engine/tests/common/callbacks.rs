//! The harness of the callback-size tests. Commands are either queued before
//! frame 0, or injected exactly at an internal 64-frame block boundary: a
//! callback is split there, the command pushed and the callback continued.
//! This mirrors a live command arriving between two blocks.
#![allow(dead_code)] // each test binary uses a different subset

use engine::live::{LiveNote, LiveProducer};
use engine::{BLOCK_FRAMES, Command, Engine, EngineConfig, EngineHandle};

use super::SR;

const TOTAL_FRAMES: usize = 800 * BLOCK_FRAMES + 777;

/// What the harness pushes at a block boundary.
pub enum Input {
    Command(Command),
    Live(LiveNote),
}

impl Input {
    fn push(self, handle: &mut EngineHandle, live: &mut LiveProducer) {
        match self {
            Self::Command(cmd) => handle.send(cmd).unwrap(),
            Self::Live(note) => live.push(note).unwrap(),
        }
    }
}

impl From<Command> for Input {
    fn from(cmd: Command) -> Self {
        Self::Command(cmd)
    }
}

/// Renders with a repeating pattern of callback sizes: `upfront` commands are
/// queued before frame 0, `injected` ones at their block boundary.
pub fn render_script(
    sizes: &[usize],
    upfront: Vec<Command>,
    injected: Vec<(usize, Command)>,
) -> Vec<f32> {
    let pair = Engine::new(EngineConfig { sample_rate: SR });
    render_on(pair, sizes, upfront, injected)
}

pub fn render_on<I: Into<Input>>(
    (mut engine, mut handle): (Engine, EngineHandle),
    sizes: &[usize],
    upfront: Vec<Command>,
    injected: Vec<(usize, I)>,
) -> Vec<f32> {
    let mut live = handle.take_live().expect("not taken yet");
    let mut pending = injected.into_iter().peekable();
    for cmd in upfront {
        handle.send(cmd).unwrap();
    }
    let mut out = vec![0.0f32; TOTAL_FRAMES * 2];
    let mut frame = 0;
    let mut size_iter = sizes.iter().cycle();
    while frame < TOTAL_FRAMES {
        // Inject every command due at this exact block boundary.
        while let Some((block, _)) = pending.peek() {
            if block * BLOCK_FRAMES == frame {
                let input: Input = pending.next().unwrap().1.into();
                input.push(&mut handle, &mut live);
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
        handle.collect_garbage();
    }
    assert!(pending.next().is_none(), "every command was injected");
    out
}

pub const SIZES: [&[usize]; 6] = [
    &[64],
    &[1],
    &[17],
    &[512],
    &[1021],
    &[1, 300, 17, 64, 999, 5, 128, 2, 4096],
];

/// Renders with every callback-size pattern and asserts the output sounds
/// (peak above `min_peak`) and is bit-identical.
pub fn assert_size_invariant(min_peak: f32, render: impl Fn(&[usize]) -> Vec<f32>) {
    let reference = render(SIZES[0]);
    let peak = reference.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    assert!(peak > min_peak, "the mix makes sound, peak {peak}");
    for sizes in &SIZES[1..] {
        let out = render(sizes);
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
