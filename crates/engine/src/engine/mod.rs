use std::sync::Arc;

use dsp::denormal::FtzGuard;
use dsp::{BLOCK, StereoBuf};
use project::compile::Score;
use project::timing::{TempoSeg, tick_of};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::garbage::{GARBAGE_QUEUE_CAPACITY, Garbage, GarbageSink};
use crate::instrument::{Instrument, NoteEvent, TimedEvent};
use crate::master::MasterChain;
use crate::meter::MeterAcc;
use crate::rt::AudioScope;
use crate::sequencer::Sequencer;
use crate::synth::{SynthInstrument, SynthPatch};
use crate::{
    COMMAND_QUEUE_CAPACITY, Command, EVENT_QUEUE_CAPACITY, EngineConfig, EngineShared, Event,
    MAX_COMMANDS_PER_BLOCK,
};

mod apply;

/// Tempo used for seeks while no score is installed.
const FALLBACK_BPM: f32 = 120.0;

/// Room in the per-block event list: live events (one per command at most)
/// plus one track's sequencer events.
const EVENT_LIST_LEN: usize = MAX_COMMANDS_PER_BLOCK + crate::sequencer::EVENTS_PER_TRACK;

/// The track whose notes and synth parameters reach the one instrument. M8
/// adds a strip per track; until then commands for other tracks are ignored.
pub const INSTRUMENT_TRACK: u8 = 0;

/// The audio-thread half. Moved into the device callback (or the offline
/// renderer) and never shared.
#[derive(Debug)]
pub struct Engine {
    commands: Consumer<Command>,
    garbage: GarbageSink,
    shared: Arc<EngineShared>,
    instrument: Box<dyn Instrument>,
    /// This block's events for the instrument: live events first, all at
    /// frame 0 (PLAN.md 2.2), one per command drained at most, then the
    /// sequencer events of `INSTRUMENT_TRACK` in frame order.
    events: Box<[TimedEvent]>,
    event_count: usize,
    event_tx: Producer<Event>,
    sample_rate: u32,
    /// The installed score and its sequencer. Only the events of slot
    /// `INSTRUMENT_TRACK` reach the instrument until M8 gives every track a
    /// strip; the other slots are tracked (active notes) but discarded.
    score: Option<Arc<Score>>,
    /// 120 bpm at the engine rate, for seeks while there is no score.
    fallback_tempo: [TempoSeg; 1],
    sequencer: Sequencer,
    playing: bool,
    /// Position where the last `Play` started (where `Stop` returns to).
    play_start: i64,
    master: MasterChain,
    /// Master levels accumulated since the last publish (once per callback).
    master_meter: MeterAcc,
    /// The current internal block and how much of it was already handed out.
    block: StereoBuf,
    block_pos: usize,
}

/// The UI-thread half: sends commands, reads published state.
#[derive(Debug)]
pub struct EngineHandle {
    commands: Producer<Command>,
    garbage: Consumer<Garbage>,
    events: Consumer<Event>,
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

    /// Like [`Engine::new`], with a chosen starting patch. Later patches arrive
    /// live with [`Command::SetPatch`].
    #[must_use]
    pub fn with_patch(config: EngineConfig, patch: SynthPatch) -> (Self, EngineHandle) {
        let sr = config.sample_rate as f32;
        let (tx, rx) = RingBuffer::new(COMMAND_QUEUE_CAPACITY);
        let (garbage_tx, garbage_rx) = RingBuffer::new(GARBAGE_QUEUE_CAPACITY);
        let (event_tx, event_rx) = RingBuffer::new(EVENT_QUEUE_CAPACITY);
        let shared = Arc::new(EngineShared::default());
        let engine = Self {
            commands: rx,
            garbage: GarbageSink::new(garbage_tx),
            shared: Arc::clone(&shared),
            instrument: Box::new(SynthInstrument::new(sr, patch)),
            events: vec![
                TimedEvent {
                    frame: 0,
                    event: NoteEvent::AllOff,
                };
                EVENT_LIST_LEN
            ]
            .into_boxed_slice(),
            event_count: 0,
            event_tx,
            sample_rate: config.sample_rate,
            score: None,
            fallback_tempo: [TempoSeg {
                tick: 0,
                start_frame: 0,
                bpm: FALLBACK_BPM,
                sample_rate: config.sample_rate,
            }],
            sequencer: Sequencer::new(),
            playing: false,
            play_start: 0,
            master: MasterChain::new(sr),
            master_meter: MeterAcc::default(),
            block: StereoBuf::SILENT,
            block_pos: BLOCK, // empty: the first call renders block 0
        };
        (
            engine,
            EngineHandle {
                commands: tx,
                garbage: garbage_rx,
                events: event_rx,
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

        let (frames, _) = out.as_chunks_mut::<2>();
        let total = frames.len();
        let mut frames = frames.iter_mut();
        while frames.len() > 0 {
            if self.block_pos == BLOCK {
                self.render_block();
                self.block_pos = 0;
            }
            for frame in frames.by_ref().take(BLOCK - self.block_pos) {
                *frame = [self.block.l[self.block_pos], self.block.r[self.block_pos]];
                self.block_pos += 1;
            }
        }
        self.shared.meters.master().publish(&mut self.master_meter);
        self.shared.add_frames(total as u64);
    }

    /// Frames of delay the master chain adds (the limiter lookahead). Offline
    /// export discards this many frames from the start.
    #[must_use]
    pub fn latency_frames(&self) -> usize {
        self.master.latency()
    }

    fn render_block(&mut self) {
        debug_assert!(
            dsp::denormal::is_enabled()
                || !cfg!(any(target_arch = "x86_64", target_arch = "aarch64")),
            "render_block must run inside the FtzGuard entered by process()"
        );
        self.event_count = 0;
        self.garbage.retry_pending();
        self.drain_commands();
        if self.playing {
            self.advance_sequencer();
        }
        self.publish_transport();
        self.block.clear();
        self.instrument
            .render(&self.events[..self.event_count], &mut self.block);
        let stats = self.master.process(&mut self.block);
        self.shared.add_non_finite(stats.non_finite);
        self.shared.add_limiter_overshoots(stats.limiter_overshoots);
        self.master_meter.add_master(&stats);
    }

    /// Applies queued commands: at most `MAX_COMMANDS_PER_BLOCK`, except that
    /// a batch that has begun is finished first, so it is never split across
    /// blocks (PLAN.md 2.5). The extra drain is capped at the queue capacity
    /// and ends at an empty queue, so a `BatchEnd` that never arrives cannot
    /// stall the block.
    fn drain_commands(&mut self) {
        let mut popped = 0;
        let mut in_batch = false;
        loop {
            let limit = if in_batch {
                MAX_COMMANDS_PER_BLOCK + COMMAND_QUEUE_CAPACITY
            } else {
                MAX_COMMANDS_PER_BLOCK
            };
            if popped >= limit {
                break;
            }
            let Ok(cmd) = self.commands.pop() else { break };
            popped += 1;
            match cmd {
                Command::BatchBegin => in_batch = true,
                Command::BatchEnd => in_batch = false,
                cmd => self.apply(cmd),
            }
        }
    }

    /// Live events go to frame 0 of this block, in arrival order, so a
    /// parameter change and the notes around it keep their order.
    fn push_event(&mut self, event: NoteEvent) {
        if self.event_count >= MAX_COMMANDS_PER_BLOCK {
            return;
        }
        if let Some(slot) = self.events.get_mut(self.event_count) {
            *slot = TimedEvent { frame: 0, event };
            self.event_count += 1;
        }
    }

    /// Tempo map for position conversions: the score's, else the fallback.
    fn tempo(&self) -> &[TempoSeg] {
        self.score
            .as_ref()
            .map_or(&self.fallback_tempo[..], |s| &s.tempo[..])
    }

    fn emit(&mut self, event: Event) {
        if self.event_tx.push(event).is_err() {
            self.shared.note_dropped_event();
        }
    }

    /// Advances the sequencer by one block and appends slot 0's events after
    /// the live ones.
    fn advance_sequencer(&mut self) {
        let wraps = match &self.score {
            Some(score) => self.sequencer.advance(score, BLOCK),
            None => {
                self.sequencer.advance_idle(BLOCK);
                0
            }
        };
        for _ in 0..wraps {
            self.emit(Event::LoopWrapped);
        }
        self.shared
            .add_dropped_notes(self.sequencer.take_dropped_notes());
        let room = self.events.len() - self.event_count;
        let from_score = self.sequencer.events(usize::from(INSTRUMENT_TRACK));
        let n = from_score.len().min(room);
        self.events[self.event_count..self.event_count + n].copy_from_slice(&from_score[..n]);
        self.event_count += n;
    }

    fn publish_transport(&self) {
        let ticks = tick_of(self.sequencer.position(), self.tempo());
        self.shared.publish_transport(ticks, self.playing);
    }

    /// Puts the sequencer at `frame`, with its cursors re-derived.
    fn set_position(&mut self, frame: i64) {
        self.sequencer.set_position(frame);
        if let Some(score) = &self.score {
            self.sequencer.rederive(score);
        }
    }

    /// Stops advancing: releases the instrument (at frame 0, in order with
    /// the live events) and forgets the active notes.
    fn halt(&mut self) {
        self.playing = false;
        self.push_event(NoteEvent::AllOff);
        self.sequencer.release_all();
        self.emit(Event::TransportStopped);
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

    /// Queues several commands so that the engine sees all of them or none:
    /// they are published with one store, so a block can never start between
    /// them. Used for `BatchBegin .. BatchEnd` (PLAN.md 2.5). If they do not
    /// all fit, nothing is queued, the drop is counted and they are handed
    /// back.
    pub fn send_batch(&mut self, cmds: Vec<Command>) -> Result<(), Vec<Command>> {
        if cmds.is_empty() {
            return Ok(());
        }
        match self.commands.write_chunk_uninit(cmds.len()) {
            Ok(chunk) => {
                chunk.fill_from_iter(cmds);
                Ok(())
            }
            Err(_) => {
                self.shared.note_dropped_command();
                Err(cmds)
            }
        }
    }

    /// Frees what the audio thread retired (replaced patches and so on) and
    /// returns how many values it freed. Call it regularly from the UI thread
    /// (every tick): if the queue fills up the audio thread leaks values
    /// instead of freeing them (see `EngineShared::leaked_garbage`).
    pub fn collect_garbage(&mut self) -> usize {
        let mut freed = 0;
        while let Ok(item) = self.garbage.pop() {
            drop(item);
            freed += 1;
        }
        freed
    }

    /// The next engine-to-UI event, if any. Call it until it returns `None`
    /// every UI tick: events are dropped (and counted) if the queue fills up.
    pub fn poll_event(&mut self) -> Option<Event> {
        self.events.pop().ok()
    }

    #[must_use]
    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    /// Free places in the command queue: a batch of at most this many commands
    /// can be sent without any of it being refused.
    #[must_use]
    pub fn free_slots(&self) -> usize {
        self.commands.slots()
    }

    /// Commands sent but not yet applied by the engine.
    #[must_use]
    pub fn queued(&self) -> usize {
        self.commands.buffer().capacity() - self.commands.slots()
    }
}

#[cfg(test)]
mod tests;
