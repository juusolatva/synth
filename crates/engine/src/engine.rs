use std::sync::Arc;

use dsp::denormal::FtzGuard;
use dsp::{BLOCK, StereoBuf};
use project::compile::Score;
use project::ids::{NO_INSERT, ParamKind, strip};
use project::timing::{TempoSeg, frame_of, tick_of};
use project::validate::MAX_TICK;
use rtrb::{Consumer, Producer, RingBuffer};

use crate::garbage::{GARBAGE_QUEUE_CAPACITY, Garbage, GarbageSink, Retire};
use crate::instrument::{Instrument, NoteEvent, TimedEvent};
use crate::master::MasterChain;
use crate::rt::AudioScope;
use crate::sequencer::Sequencer;
use crate::synth::{SynthInstrument, SynthPatch};
use crate::{
    COMMAND_QUEUE_CAPACITY, Command, EVENT_QUEUE_CAPACITY, EngineConfig, EngineShared, Event,
    MAX_COMMANDS_PER_BLOCK, TransportCmd,
};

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
        stats.peak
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

    fn transport(&mut self, cmd: TransportCmd) {
        match cmd {
            TransportCmd::Play => {
                if !self.playing {
                    self.playing = true;
                    self.play_start = self.sequencer.position();
                }
            }
            TransportCmd::Pause => {
                if self.playing {
                    self.halt();
                }
            }
            TransportCmd::Stop => {
                if self.playing {
                    self.halt();
                    self.set_position(self.play_start);
                } else {
                    self.set_position(0);
                    self.play_start = 0;
                }
            }
            TransportCmd::Seek(tick) => {
                // Bounded like every tick in a project, so the frame math
                // cannot overflow whatever a caller sends.
                let tick = tick.clamp(-MAX_TICK, MAX_TICK);
                let frame = frame_of(tick, self.tempo());
                self.play_start = frame;
                if self.playing {
                    self.push_event(NoteEvent::AllOff);
                }
                self.set_position(frame);
            }
        }
    }

    fn set_score(&mut self, score: Arc<Score>) {
        let valid = score
            .tempo
            .first()
            .is_some_and(|t| t.sample_rate == self.sample_rate);
        if !valid {
            self.shared.note_rejected_score();
            self.garbage
                .retire(Garbage::Score(Retire::new(score)), &self.shared);
            return;
        }
        let version = score.version;
        let old = self.score.replace(score);
        if let Some(score) = &self.score {
            self.sequencer.rederive(score);
        }
        if let Some(old) = old {
            self.garbage
                .retire(Garbage::Score(Retire::new(old)), &self.shared);
        }
        self.emit(Event::ScoreAck(version));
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
            Command::SetPatch(swap) => {
                if swap.track == INSTRUMENT_TRACK {
                    // Events queued before the swap apply first, in order, so
                    // "note-on, patch, note-on" behaves as sent.
                    for e in &self.events[..self.event_count] {
                        self.instrument.handle(e.event);
                    }
                    self.event_count = 0;
                    self.instrument.set_patch(&swap.patch);
                }
                self.garbage
                    .retire(Garbage::Patch(Retire::new(swap)), &self.shared);
            }
            Command::Panic => self.push_event(NoteEvent::AllOff),
            Command::SetScore(score) => self.set_score(score),
            Command::Transport(cmd) => self.transport(cmd),
            // Handled by `drain_commands`.
            Command::BatchBegin | Command::BatchEnd => {}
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
mod tests {
    use super::*;
    use crate::PatchSwap;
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

    fn batch_note() -> Command {
        Command::NoteOn {
            track: 0,
            pitch: 60,
            vel: 1,
        }
    }

    #[test]
    fn a_batch_straddling_the_block_limit_lands_in_one_block() {
        let (mut e, mut h) = engine();
        let max = crate::MAX_COMMANDS_PER_BLOCK;
        for _ in 0..max - 3 {
            h.send(batch_note()).unwrap();
        }
        h.send(Command::BatchBegin).unwrap();
        for _ in 0..10 {
            h.send(batch_note()).unwrap();
        }
        h.send(Command::BatchEnd).unwrap();
        for _ in 0..20 {
            h.send(batch_note()).unwrap();
        }
        let mut out = vec![0.0; 2 * BLOCK];
        e.process(&mut out);
        assert_eq!(h.queued(), 20, "the batch finished, then draining stopped");
        e.process(&mut out);
        assert_eq!(h.queued(), 0);
    }

    #[test]
    fn free_slots_counts_the_room_exactly() {
        let (mut e, mut h) = engine();
        let cap = crate::COMMAND_QUEUE_CAPACITY;
        assert_eq!(h.free_slots(), cap);
        for n in 1..=5 {
            h.send(batch_note()).unwrap();
            assert_eq!(h.free_slots(), cap - n);
            assert_eq!(h.free_slots() + h.queued(), cap);
        }
        while h.send(batch_note()).is_ok() {}
        assert_eq!(h.free_slots(), 0);
        let mut out = vec![0.0; 2 * BLOCK];
        e.process(&mut out);
        assert_eq!(h.free_slots(), cap - h.queued());
        assert!(h.free_slots() >= crate::MAX_COMMANDS_PER_BLOCK);
        for _ in 0..8 {
            e.process(&mut out);
        }
        assert_eq!(h.free_slots(), cap);
    }

    #[test]
    fn send_batch_queues_all_or_nothing() {
        let (mut e, mut h) = engine();
        let cap = crate::COMMAND_QUEUE_CAPACITY;
        let batch = |n: usize| -> Vec<Command> {
            let mut v = vec![Command::BatchBegin];
            v.extend((0..n).map(|_| batch_note()));
            v.push(Command::BatchEnd);
            v
        };
        for _ in 0..cap - 4 {
            h.send(batch_note()).unwrap();
        }
        // Four places left: a batch of 5 does not fit, and none of it is queued.
        let back = h.send_batch(batch(3)).unwrap_err();
        assert_eq!(back.len(), 5);
        assert_eq!(h.free_slots(), 4);
        // A batch of exactly the free room goes in whole.
        h.send_batch(batch(2)).unwrap();
        assert_eq!(h.free_slots(), 0);
        assert_eq!(h.queued(), cap);
        let mut out = vec![0.0; 2 * BLOCK];
        for _ in 0..9 {
            e.process(&mut out);
        }
        assert_eq!(h.queued(), 0);
        assert!(h.send_batch(Vec::new()).is_ok());
    }

    #[test]
    fn a_batch_that_starts_after_the_limit_waits_whole() {
        let (mut e, mut h) = engine();
        let max = crate::MAX_COMMANDS_PER_BLOCK;
        for _ in 0..max {
            h.send(batch_note()).unwrap();
        }
        h.send(Command::BatchBegin).unwrap();
        h.send(batch_note()).unwrap();
        h.send(Command::BatchEnd).unwrap();
        let mut out = vec![0.0; 2 * BLOCK];
        e.process(&mut out);
        assert_eq!(h.queued(), 3);
    }

    #[test]
    fn a_batch_without_an_end_drains_to_the_empty_queue() {
        let (mut e, mut h) = engine();
        h.send(Command::BatchBegin).unwrap();
        for _ in 0..1000 {
            h.send(batch_note()).unwrap();
        }
        h.send(Command::BatchBegin).unwrap(); // nested: no-op
        let mut out = vec![0.0; 2 * BLOCK];
        e.process(&mut out);
        assert_eq!(h.queued(), 0);
        // A stray end changes nothing and the normal limit applies again.
        h.send(Command::BatchEnd).unwrap();
        for _ in 0..600 {
            h.send(batch_note()).unwrap();
        }
        e.process(&mut out);
        assert_eq!(
            h.queued(),
            601 - crate::MAX_COMMANDS_PER_BLOCK,
            "the stray end counts as one"
        );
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

    fn swap(track: u8, patch: SynthPatch) -> Command {
        Command::SetPatch(Box::new(PatchSwap { track, patch }))
    }

    #[test]
    fn notes_queued_before_a_patch_swap_apply_before_it() {
        // Note 60 sounds on 16 voices, then the patch goes to 1 voice, which
        // releases held keys, then note 64 starts. If the swap were applied
        // first, 60 and 64 would form a mono note stack and 60 would sound on
        // after 64 is released.
        let mono = SynthPatch {
            voices: 1,
            ..SynthPatch::sine()
        };
        let (mut e, mut h) = engine();
        h.send(Command::NoteOn {
            track: 0,
            pitch: 60,
            vel: 127,
        })
        .unwrap();
        h.send(swap(0, mono)).unwrap();
        h.send(Command::NoteOn {
            track: 0,
            pitch: 64,
            vel: 127,
        })
        .unwrap();
        let mut out = vec![0.0; 2 * 4800];
        e.process(&mut out);
        assert!(out.iter().any(|&x| x != 0.0));
        h.send(Command::NoteOff {
            track: 0,
            pitch: 64,
        })
        .unwrap();
        e.process(&mut out);
        e.process(&mut out);
        assert!(
            out.iter().all(|&x| x == 0.0),
            "note 60 was released by the swap, so nothing sounds after 64 ends"
        );
    }

    #[test]
    fn a_level_only_patch_swap_keeps_the_note_playing_without_a_click() {
        let pitch = 81;
        let (mut e, mut h) = engine();
        h.send(Command::NoteOn {
            track: 0,
            pitch,
            vel: 127,
        })
        .unwrap();
        let mut out = vec![0.0; 2 * 4800];
        e.process(&mut out);
        let mut all = left(&out);
        let mut quieter = SynthPatch::sine();
        quieter.oscs[0].level = 0.5;
        h.send(swap(0, quieter)).unwrap();
        for _ in 0..3 {
            e.process(&mut out);
            all.extend(left(&out));
        }
        let bound = sine_slope(pitch, 0.25);
        assert!(
            max_step(&all) < bound * 1.05,
            "max step {} vs {bound}",
            max_step(&all)
        );
        let tail = &all[all.len() - 2000..];
        let peak = tail.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        assert!((peak - 0.125).abs() < 0.01, "half the level, got {peak}");
    }

    /// Renders `blocks` blocks of 4800 frames and returns the peak of the
    /// last 2000 left-channel frames.
    fn tail_peak(e: &mut Engine, blocks: usize) -> f32 {
        let mut out = vec![0.0; 2 * 4800];
        for _ in 0..blocks {
            e.process(&mut out);
        }
        let l = left(&out);
        l[l.len() - 2000..]
            .iter()
            .fold(0.0f32, |m, x| m.max(x.abs()))
    }

    fn note_on(pitch: u8) -> Command {
        Command::NoteOn {
            track: 0,
            pitch,
            vel: 127,
        }
    }

    #[test]
    fn a_patch_swap_for_another_track_is_ignored_but_still_retired() {
        let (mut e, mut h) = engine();
        let mut quiet = SynthPatch::sine();
        quiet.oscs[0].level = 0.5;
        h.send(swap(3, quiet)).unwrap();
        h.send(note_on(69)).unwrap();
        // The sine at full level peaks at 0.25 after the master chain (half
        // the level gives 0.125, see the level-only swap test).
        let peak = tail_peak(&mut e, 3);
        assert!((peak - 0.25).abs() < 0.01, "patch was applied: {peak}");
        assert_eq!(h.collect_garbage(), 1);
        assert_eq!(h.collect_garbage(), 0);
    }

    #[test]
    fn a_note_queued_before_a_patch_swap_is_not_dropped() {
        let (mut e, mut h) = engine();
        h.send(note_on(69)).unwrap();
        h.send(swap(0, SynthPatch::sine())).unwrap();
        let peak = tail_peak(&mut e, 2);
        assert!((peak - 0.25).abs() < 0.01, "note 69 sounds: {peak}");
    }

    #[test]
    fn a_swap_keeps_earlier_notes_sounding_on_a_polyphonic_patch() {
        let (mut e, mut h) = engine();
        h.send(note_on(60)).unwrap();
        h.send(swap(0, SynthPatch::sine())).unwrap();
        h.send(note_on(64)).unwrap();
        tail_peak(&mut e, 1);
        h.send(Command::NoteOff {
            track: 0,
            pitch: 64,
        })
        .unwrap();
        let peak = tail_peak(&mut e, 3);
        assert!((peak - 0.25).abs() < 0.01, "note 60 still sounds: {peak}");
    }

    #[test]
    fn a_hand_built_unsanitized_patch_cannot_reach_the_voices() {
        let mut bad = SynthPatch::sine();
        bad.voices = 0;
        bad.filter.cutoff_hz = f32::NAN;
        bad.filter.resonance = 50.0;
        bad.noise_level = f32::NAN;
        bad.routing.filter_env_oct = f32::NAN;
        bad.amp_env.attack_s = f32::NAN;
        bad.oscs[0].level = 4.0;
        let (mut e, mut h) = engine();
        h.send(swap(0, bad)).unwrap();
        for pitch in [48u8, 52, 55, 59] {
            h.send(note_on(pitch)).unwrap();
        }
        let mut out = vec![0.0; 2 * 48_000];
        e.process(&mut out);
        assert!(out.iter().all(|x| x.is_finite()));
        assert_eq!(h.shared.non_finite_samples(), 0);
        // Clamped to one voice, the chord leaves only its last note, and the
        // oscillator level is clamped to 1 (a sine peaks at 0.25 after the
        // master chain). Unclamped, it would be about four times louder.
        let l = left(&out);
        let peak = l[l.len() - 2000..]
            .iter()
            .fold(0.0f32, |m, x| m.max(x.abs()));
        assert!((peak - 0.25).abs() < 0.02, "sanitized level: {peak}");
    }

    #[test]
    fn retired_patches_come_back_once_each() {
        let (mut e, mut h) = engine();
        for _ in 0..5 {
            h.send(swap(0, SynthPatch::sine())).unwrap();
        }
        let mut out = vec![0.0; 2 * 64];
        e.process(&mut out);
        assert_eq!(h.collect_garbage(), 5);
        assert_eq!(h.shared.leaked_garbage(), 0);
    }
}
