use std::sync::Arc;

use dsp::denormal::FtzGuard;
use dsp::{BLOCK, StereoBuf};
use project::ids::{NO_INSERT, ParamKind, strip};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::instrument::{Instrument, NoteEvent, TimedEvent};
use crate::master::MasterChain;
use crate::rt::AudioScope;
use crate::synth::{SynthInstrument, SynthPatch};
use crate::{COMMAND_QUEUE_CAPACITY, Command, EngineConfig, EngineShared, MAX_COMMANDS_PER_BLOCK};

/// The track whose notes and synth parameters reach the one instrument. M8
/// adds a strip per track; until then commands for other tracks are ignored.
pub const INSTRUMENT_TRACK: u8 = 0;

/// The audio-thread half. Moved into the device callback (or the offline
/// renderer) and never shared.
#[derive(Debug)]
pub struct Engine {
    commands: Consumer<Command>,
    shared: Arc<EngineShared>,
    instrument: Box<dyn Instrument>,
    /// This block's live events, all at frame 0 (PLAN.md 2.2). One slot per
    /// command drained, so it never overflows.
    events: [TimedEvent; MAX_COMMANDS_PER_BLOCK],
    event_count: usize,
    master: MasterChain,
    /// The current internal block and how much of it was already handed out.
    block: StereoBuf,
    block_pos: usize,
}

/// The UI-thread half: sends commands, reads published state.
#[derive(Debug)]
pub struct EngineHandle {
    commands: Producer<Command>,
    pub shared: Arc<EngineShared>,
    sample_rate: u32,
}

impl Engine {
    /// Builds an engine with the default synth patch, and its handle.
    /// Allocates; call off the audio thread.
    #[must_use]
    pub fn new(config: EngineConfig) -> (Self, EngineHandle) {
        Self::with_patch(config, SynthPatch::default())
    }

    /// Like [`Engine::new`], with a chosen starting patch. (M4 adds live patch
    /// swaps with `SetPatch`.)
    #[must_use]
    pub fn with_patch(config: EngineConfig, patch: SynthPatch) -> (Self, EngineHandle) {
        let sr = config.sample_rate as f32;
        let (tx, rx) = RingBuffer::new(COMMAND_QUEUE_CAPACITY);
        let shared = Arc::new(EngineShared::default());
        let engine = Self {
            commands: rx,
            shared: Arc::clone(&shared),
            instrument: Box::new(SynthInstrument::new(sr, patch)),
            events: [TimedEvent {
                frame: 0,
                event: NoteEvent::AllOff,
            }; MAX_COMMANDS_PER_BLOCK],
            event_count: 0,
            master: MasterChain::new(sr),
            block: StereoBuf::SILENT,
            block_pos: BLOCK, // empty: the first call renders block 0
        };
        (
            engine,
            EngineHandle {
                commands: tx,
                shared,
                sample_rate: config.sample_rate,
            },
        )
    }

    /// Fills `out` (interleaved stereo, any even length) with audio.
    ///
    /// Audio is rendered in fixed 64-frame blocks and handed out through a
    /// carry, and commands are drained only when a new block starts. So the
    /// output depends only on which block a command was available for, never on
    /// how the caller sizes its buffers. Real-time safe: no allocation, locks or
    /// blocking.
    pub fn process(&mut self, out: &mut [f32]) {
        let _rt = AudioScope::enter();
        let _ftz = FtzGuard::new();
        debug_assert!(
            out.len().is_multiple_of(2),
            "interleaved stereo needs an even length"
        );

        let mut peak = 0.0f32;
        let (frames, _) = out.as_chunks_mut::<2>();
        let total = frames.len();
        let mut frames = frames.iter_mut();
        while frames.len() > 0 {
            if self.block_pos == BLOCK {
                peak = peak.max(self.render_block());
                self.block_pos = 0;
            }
            for frame in frames.by_ref().take(BLOCK - self.block_pos) {
                *frame = [self.block.l[self.block_pos], self.block.r[self.block_pos]];
                self.block_pos += 1;
            }
        }
        self.shared.publish_master_peak(peak);
        self.shared.add_frames(total as u64);
    }

    /// Frames of delay the master chain adds (the limiter lookahead). Offline
    /// export discards this many frames from the start.
    #[must_use]
    pub fn latency_frames(&self) -> usize {
        self.master.latency()
    }

    fn render_block(&mut self) -> f32 {
        debug_assert!(
            dsp::denormal::is_enabled()
                || !cfg!(any(target_arch = "x86_64", target_arch = "aarch64")),
            "render_block must run inside the FtzGuard entered by process()"
        );
        self.event_count = 0;
        for _ in 0..MAX_COMMANDS_PER_BLOCK {
            match self.commands.pop() {
                Ok(cmd) => self.apply(cmd),
                Err(_) => break,
            }
        }
        self.block.clear();
        self.instrument
            .render(&self.events[..self.event_count], &mut self.block);
        let stats = self.master.process(&mut self.block);
        self.shared.add_non_finite(stats.non_finite);
        self.shared.add_limiter_overshoots(stats.limiter_overshoots);
        stats.peak
    }

    /// Live events go to frame 0 of this block, in arrival order, so a
    /// parameter change and the notes around it keep their order.
    fn push_event(&mut self, event: NoteEvent) {
        if let Some(slot) = self.events.get_mut(self.event_count) {
            *slot = TimedEvent { frame: 0, event };
            self.event_count += 1;
        }
    }

    fn apply(&mut self, cmd: Command) {
        match cmd {
            Command::NoteOn { track, pitch, vel } if track == INSTRUMENT_TRACK => {
                self.push_event(NoteEvent::On { pitch, vel });
            }
            Command::NoteOff { track, pitch } if track == INSTRUMENT_TRACK => {
                self.push_event(NoteEvent::Off { pitch });
            }
            Command::NoteOn { .. } | Command::NoteOff { .. } => {}
            Command::Panic => self.push_event(NoteEvent::AllOff),
            Command::SetParam { id, value } => match id.kind() {
                Some(ParamKind::Synth) if id.slot() == INSTRUMENT_TRACK => {
                    self.push_event(NoteEvent::Param { id, value });
                }
                Some(ParamKind::Master)
                    if id.insert() == NO_INSERT && id.param() == strip::FADER_DB =>
                {
                    self.master.set_fader_db(value);
                }
                _ => {}
            },
        }
    }
}

impl EngineHandle {
    /// Queues a command. Returns it back if the queue is full (and counts the drop).
    pub fn send(&mut self, cmd: Command) -> Result<(), Command> {
        self.commands
            .push(cmd)
            .map_err(|rtrb::PushError::Full(cmd)| {
                self.shared.note_dropped_command();
                cmd
            })
    }

    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Commands sent but not yet applied by the engine.
    #[must_use]
    pub fn queued(&self) -> usize {
        self.commands.buffer().capacity() - self.commands.slots()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use project::ids::ParamId;

    const SR: u32 = 48_000;

    /// A pure sine patch (10 ms attack, 50 ms release), so pitch, level and
    /// click checks are exact.
    fn engine() -> (Engine, EngineHandle) {
        Engine::with_patch(EngineConfig { sample_rate: SR }, SynthPatch::sine())
    }

    fn left(out: &[f32]) -> Vec<f32> {
        out.iter().step_by(2).copied().collect()
    }

    #[test]
    fn silent_until_a_note() {
        let (mut e, _h) = engine();
        let mut out = vec![1.0; 2 * 1000];
        e.process(&mut out);
        assert!(out.iter().all(|&x| x == 0.0));
    }

    #[test]
    fn plays_the_commanded_pitch() {
        let (mut e, mut h) = engine();
        h.send(Command::NoteOn {
            track: 0,
            pitch: 69,
            vel: 127,
        })
        .unwrap();
        // Skip 0.1 s (limiter latency and fade-in), then count 2 s of cycles.
        let skip = SR as usize / 10;
        let mut out = vec![0.0; 2 * (skip + 2 * SR as usize)];
        e.process(&mut out);
        let l = left(&out)[skip..].to_vec();
        let rising = l.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
        assert!(
            (879..=881).contains(&rising),
            "{rising} cycles in 2 s, expected 880"
        );
        assert_eq!(out[0], out[1], "centred voice on both channels");
        let peak = l.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!((peak - 0.25).abs() < 0.01, "about -12 dBFS, got {peak}");
    }

    /// Largest sample-to-sample step a sine of this pitch and peak can make.
    fn sine_slope(pitch: u8, peak: f32) -> f32 {
        std::f32::consts::TAU * dsp::pitch::midi_to_hz(f32::from(pitch)) / SR as f32 * peak
    }

    fn max_step(x: &[f32]) -> f32 {
        x.windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn gain_changes_do_not_click() {
        let (mut e, mut h) = engine();
        let pitch = 81; // 880 Hz
        let mut all = Vec::new();
        h.send(Command::NoteOn {
            track: 0,
            pitch,
            vel: 127,
        })
        .unwrap();
        for (frames, db) in [
            (4_800, 6.0),
            (3_331, -40.0),
            (2_917, 0.0),
            (5_003, 6.0),
            (1_234, -60.0),
        ] {
            let mut out = vec![0.0; 2 * frames];
            e.process(&mut out);
            all.extend(left(&out));
            h.send(Command::SetParam {
                id: ParamId::master(strip::FADER_DB),
                value: db,
            })
            .unwrap();
        }
        let bound = sine_slope(pitch, 0.25 * dsp::db::db_to_gain(6.0));
        assert!(
            max_step(&all) < bound * 1.05,
            "max step {} vs sine slope {bound}",
            max_step(&all)
        );
    }

    #[test]
    fn note_edges_do_not_click_at_any_phase() {
        // Note-off and note-on land on many different sine phases.
        for pitch in [57u8, 69, 81, 93] {
            for k in 0..12 {
                let (mut e, mut h) = engine();
                let mut all = Vec::new();
                let mut run = |e: &mut Engine, frames: usize| {
                    let mut out = vec![0.0; 2 * frames];
                    e.process(&mut out);
                    all.extend(left(&out));
                };
                h.send(Command::NoteOn {
                    track: 0,
                    pitch,
                    vel: 127,
                })
                .unwrap();
                run(&mut e, 2_000 + 37 * k);
                h.send(Command::NoteOff { track: 0, pitch }).unwrap();
                run(&mut e, 1_000 + 53 * k);
                h.send(Command::NoteOn {
                    track: 0,
                    pitch,
                    vel: 127,
                })
                .unwrap();
                run(&mut e, 777 + 11 * k);
                h.send(Command::Panic).unwrap();
                run(&mut e, 4_000); // ~12 fade time constants plus the limiter delay
                let bound = sine_slope(pitch, 0.25);
                assert!(
                    max_step(&all) < bound * 1.05,
                    "pitch {pitch}, offset {k}: step {} vs {bound}",
                    max_step(&all)
                );
                assert!(
                    all[all.len() - 500..].iter().all(|&x| x == 0.0),
                    "silent after panic"
                );
            }
        }
    }

    #[test]
    fn a_command_sent_mid_block_takes_effect_at_the_next_block() {
        // Sent after 32 frames: block 0 is already rendered, so the note starts
        // at frame 64, exactly as if it had been sent at the boundary.
        let render = |split: usize| {
            let (mut e, mut h) = engine();
            let mut out = vec![0.0; 2 * 1024];
            e.process(&mut out[..2 * split]);
            h.send(Command::NoteOn {
                track: 0,
                pitch: 69,
                vel: 127,
            })
            .unwrap();
            e.process(&mut out[2 * split..]);
            out
        };
        let at_boundary = render(64);
        for split in [1, 32, 63] {
            assert!(render(split) == at_boundary, "sent after {split} frames");
        }
        let latency = 143;
        let first = left(&at_boundary).iter().position(|&x| x != 0.0).unwrap();
        assert_eq!(
            first,
            64 + latency + 1,
            "block 1, delayed by the limiter (its first sample is sin(0) = 0)"
        );
    }

    #[test]
    fn drains_at_most_max_commands_per_block() {
        let (mut e, mut h) = engine();
        for _ in 0..600 {
            h.send(Command::NoteOn {
                track: 0,
                pitch: 60,
                vel: 1,
            })
            .unwrap();
        }
        assert_eq!(h.queued(), 600);
        let mut out = vec![0.0; 2 * BLOCK];
        e.process(&mut out);
        assert_eq!(h.queued(), 600 - crate::MAX_COMMANDS_PER_BLOCK);
        e.process(&mut out);
        assert_eq!(h.queued(), 0);
    }

    #[test]
    fn latency_is_the_limiter_lookahead() {
        let (e, _) = engine();
        assert_eq!(e.latency_frames(), 143);
    }

    #[test]
    fn zero_velocity_is_a_note_off_for_that_pitch_only() {
        let (mut e, mut h) = engine();
        let mut out = vec![0.0; 2 * 4800];
        h.send(Command::NoteOn {
            track: 0,
            pitch: 60,
            vel: 100,
        })
        .unwrap();
        e.process(&mut out);
        h.send(Command::NoteOn {
            track: 0,
            pitch: 62,
            vel: 0,
        })
        .unwrap(); // a different pitch
        e.process(&mut out);
        e.process(&mut out);
        assert!(out.iter().any(|&x| x != 0.0), "note 60 keeps sounding");
    }

    #[test]
    fn panic_and_zero_velocity_release() {
        let (mut e, mut h) = engine();
        let mut out = vec![0.0; 2 * 4800];
        h.send(Command::NoteOn {
            track: 0,
            pitch: 60,
            vel: 100,
        })
        .unwrap();
        h.send(Command::NoteOn {
            track: 0,
            pitch: 60,
            vel: 0,
        })
        .unwrap();
        e.process(&mut out);
        e.process(&mut out);
        assert!(out.iter().all(|&x| x == 0.0), "vel 0 is a note-off");

        h.send(Command::NoteOn {
            track: 0,
            pitch: 60,
            vel: 100,
        })
        .unwrap();
        e.process(&mut out);
        h.send(Command::Panic).unwrap();
        e.process(&mut out);
        e.process(&mut out);
        assert!(out.iter().all(|&x| x == 0.0));
    }

    #[test]
    fn notes_for_other_tracks_are_ignored_until_the_mixer() {
        let (mut e, mut h) = engine();
        for track in [1u8, 7, 255] {
            h.send(Command::NoteOn {
                track,
                pitch: 60,
                vel: 127,
            })
            .unwrap();
        }
        let mut out = vec![0.0; 2 * 4800];
        e.process(&mut out);
        assert!(out.iter().all(|&x| x == 0.0));
        h.send(Command::NoteOn {
            track: INSTRUMENT_TRACK,
            pitch: 60,
            vel: 127,
        })
        .unwrap();
        e.process(&mut out);
        assert!(out.iter().any(|&x| x != 0.0));
    }

    #[test]
    fn full_queue_returns_the_command_and_counts_it() {
        let (_e, mut h) = engine();
        for _ in 0..crate::COMMAND_QUEUE_CAPACITY {
            h.send(Command::Panic).unwrap();
        }
        assert_eq!(h.send(Command::Panic), Err(Command::Panic));
        assert_eq!(h.shared.dropped_commands(), 1);
    }

    #[test]
    fn publishes_peak_and_frames() {
        let (mut e, mut h) = engine();
        h.send(Command::NoteOn {
            track: 0,
            pitch: 60,
            vel: 127,
        })
        .unwrap();
        let mut out = vec![0.0; 2 * 4800];
        e.process(&mut out);
        assert_eq!(h.shared.frames_rendered(), 4800);
        let p = h.shared.take_master_peak();
        assert!(p > 0.2 && p <= 0.26, "{p}");
    }
}
