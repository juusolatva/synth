use std::sync::Arc;

use dsp::denormal::FtzGuard;
use dsp::{BLOCK, StereoBuf};
use project::compile::Score;
use project::ids::MAX_TRACKS;
use project::timing::{TempoSeg, tick_of};
use rtrb::{Consumer, Producer, RingBuffer};

use crate::effects::ProcessCtx;
use crate::garbage::{GARBAGE_QUEUE_CAPACITY, Garbage, GarbageSink};
use crate::instrument::{BeatClock, NoteEvent, TimedEvent};
use crate::live::{self, LiveNote, LiveProducer, MAX_LIVE_PER_BLOCK};
use crate::master::MasterChain;
use crate::meter::MeterAcc;
use crate::metronome::Metronome;
use crate::mixer::{InstrumentBox, Mixer, Strip, StripKind};
use crate::rt::AudioScope;
use crate::sequencer::Sequencer;
use crate::state::MixerState;
use crate::synth::{SynthInstrument, SynthPatch};
use crate::{
    COMMAND_QUEUE_CAPACITY, Command, EVENT_QUEUE_CAPACITY, EngineConfig, EngineShared, Event,
    MAX_COMMANDS_PER_BLOCK,
};

mod apply;
mod clock;
mod events;
mod lanes;
mod notes;
mod strips;
mod transport;

use events::{LiveEvent, ScoreEvents, fill_track_events};
use lanes::Automation;
use transport::Recorder;

/// Tempo used for seeks while no score is installed.
const FALLBACK_BPM: f32 = 120.0;

/// Room for the live events of one block. A command or a live note makes at
/// most one live event, and a block drains at most this many commands (an open
/// batch is finished past `MAX_COMMANDS_PER_BLOCK`, up to the queue capacity)
/// and `MAX_LIVE_PER_BLOCK` live notes, so no event, `Panic` included, is ever
/// dropped.
const LIVE_LEN: usize = MAX_COMMANDS_PER_BLOCK + COMMAND_QUEUE_CAPACITY + MAX_LIVE_PER_BLOCK;

/// Room in the per-block event list: live events plus one track's sequencer
/// events.
const EVENT_LIST_LEN: usize = LIVE_LEN + crate::sequencer::EVENTS_PER_TRACK;

/// The slot [`Engine::new`] pre-populates with a strip and a synth, and the
/// track app-core auditions on. Every other slot is empty until a strip and an
/// instrument are installed with commands.
pub const INSTRUMENT_TRACK: u8 = 0;

/// An installed instrument and the patch it was last given (for
/// introspection).
#[derive(Debug)]
pub(crate) struct InstrumentSlot {
    pub(crate) instrument: InstrumentBox,
    pub(crate) patch: Option<SynthPatch>,
}

/// The audio-thread half. Moved into the device callback (or the offline
/// renderer) and never shared.
#[derive(Debug)]
pub struct Engine {
    commands: Consumer<Command>,
    live_queue: Consumer<LiveNote>,
    garbage: GarbageSink,
    shared: Arc<EngineShared>,
    mixer: Mixer,
    instruments: Box<[Option<InstrumentSlot>; MAX_TRACKS]>,
    /// Live events of this block, in arrival order, each for one track or
    /// `ALL`. They reach an instrument at frame 0, before its sequencer events
    /// (PLAN.md 2.2).
    live: Box<[LiveEvent]>,
    live_count: usize,
    /// Per track, the pitches held live (bit `pitch`).
    held: [u128; MAX_TRACKS],
    /// Scratch: one track's events for one block, refilled per track.
    track_events: Box<[TimedEvent]>,
    event_tx: Producer<Event>,
    sample_rate: u32,
    /// The installed score and its sequencer.
    score: Option<Arc<Score>>,
    /// 120 bpm at the engine rate, for seeks while there is no score.
    fallback_tempo: [TempoSeg; 1],
    sequencer: Sequencer,
    playing: bool,
    /// Position where the last `Play` started (where `Stop` returns to).
    play_start: i64,
    /// Frames left of the count-in, a multiple of the block size.
    count_in_left: i64,
    /// Whether the sequencer advanced in this block: only then are its events
    /// this block's.
    sequencing: bool,
    /// Where the song is in this block, for the instruments.
    clock: BeatClock,
    /// What the lanes of the score need kept from block to block.
    automation: Automation,
    recorder: Recorder,
    metronome: Metronome,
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
    /// `None` once taken.
    live: Option<LiveProducer>,
    garbage: Consumer<Garbage>,
    events: Consumer<Event>,
    pub shared: Arc<EngineShared>,
    sample_rate: u32,
    limiter_latency_frames: u32,
}

impl Engine {
    /// Builds an engine with one default track strip and a synth with the
    /// default patch in slot `INSTRUMENT_TRACK`, and its handle. Allocates;
    /// call off the audio thread. See [`Engine::bare`] for an empty mixer.
    #[must_use]
    pub fn new(config: EngineConfig) -> (Self, EngineHandle) {
        Self::with_patch(config, SynthPatch::default())
    }

    /// Like [`Engine::new`], with a chosen starting patch. Later patches arrive
    /// live with [`Command::SetPatch`].
    #[must_use]
    pub fn with_patch(config: EngineConfig, patch: SynthPatch) -> (Self, EngineHandle) {
        let (mut engine, handle) = Self::bare(config);
        let sr = config.sample_rate as f32;
        let slot = usize::from(INSTRUMENT_TRACK);
        let strip = Strip::new(StripKind::Track, sr);
        let installed = engine
            .mixer
            .install(crate::mixer::StripRef::Track(INSTRUMENT_TRACK), strip);
        debug_assert!(matches!(installed, Ok(None)));
        engine.instruments[slot] = Some(InstrumentSlot {
            instrument: InstrumentBox(Box::new(SynthInstrument::new(sr, patch))),
            patch: Some(patch),
        });
        (engine, handle)
    }

    /// An engine with no strips and no instruments (pan law `Zero`, the
    /// default routing table): everything arrives through commands. Allocates.
    /// This is also the stream-rebuild entry point: the UI builds a fresh
    /// engine and `EngineShared`, then resyncs it from the `Project`.
    #[must_use]
    pub fn bare(config: EngineConfig) -> (Self, EngineHandle) {
        let sr = config.sample_rate as f32;
        let (tx, rx) = RingBuffer::new(COMMAND_QUEUE_CAPACITY);
        let (live_tx, live_rx) = live::queue();
        let (garbage_tx, garbage_rx) = RingBuffer::new(GARBAGE_QUEUE_CAPACITY);
        let (event_tx, event_rx) = RingBuffer::new(EVENT_QUEUE_CAPACITY);
        let shared = Arc::new(EngineShared::default());
        let master = MasterChain::new(sr);
        let latency = master.latency();
        let engine = Self {
            commands: rx,
            live_queue: live_rx,
            garbage: GarbageSink::new(garbage_tx),
            shared: Arc::clone(&shared),
            mixer: Mixer::new(sr),
            instruments: Box::new(std::array::from_fn(|_| None)),
            live: vec![LiveEvent::EMPTY; LIVE_LEN].into_boxed_slice(),
            live_count: 0,
            held: [0; MAX_TRACKS],
            track_events: vec![
                TimedEvent {
                    frame: 0,
                    event: NoteEvent::AllOff,
                };
                EVENT_LIST_LEN
            ]
            .into_boxed_slice(),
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
            count_in_left: 0,
            sequencing: false,
            clock: BeatClock::default(),
            automation: Automation::new(),
            recorder: Recorder::default(),
            metronome: Metronome::new(sr, latency),
            master,
            master_meter: MeterAcc::default(),
            block: StereoBuf::SILENT,
            block_pos: BLOCK, // empty: the first call renders block 0
        };
        (
            engine,
            EngineHandle {
                commands: tx,
                live: Some(live_tx),
                garbage: garbage_rx,
                events: event_rx,
                shared,
                sample_rate: config.sample_rate,
                limiter_latency_frames: u32::try_from(latency).unwrap_or(u32::MAX),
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
        self.mixer.publish_meters(&self.shared.meters);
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
        self.live_count = 0;
        self.garbage.retry_pending();
        self.drain_commands();
        self.drain_live();
        // Read before the transport takes this block off the count-in.
        let count_in_left = self.count_in_left;
        self.roll();
        self.clock = self.beat_clock(count_in_left);
        self.publish_transport();
        self.apply_lanes();
        self.render_mixer();
    }

    /// Instruments, strips, returns, master inserts and the master chain.
    fn render_mixer(&mut self) {
        let ctx = ProcessCtx {
            sidechain: None,
            bpm: self.tempo_at_playhead().bpm,
            playing: self.playing,
            clock: self.clock,
        };
        self.mixer.begin_block();
        let mut bad = 0;
        let mut done = 0u64;
        while let Some(slot) = self.mixer.next_track(done) {
            bad += self.render_track(slot, &ctx);
            done |= 1 << slot;
        }
        bad += self.mixer.finish_block(&ctx, &mut self.block);
        let stats = self.master.process(&mut self.block);
        self.shared.add_non_finite(stats.non_finite + bad);
        self.shared.add_limiter_overshoots(stats.limiter_overshoots);
        self.master_meter.add_master(&stats);
        // The master inserts have no meter slot of their own: their gain
        // reduction joins the limiter's (the larger of the two shows).
        let insert_gr = self.mixer.take_master_insert_gr_db();
        self.master_meter.note_gr_db(insert_gr);
        // After the master: not metered, and the fader leaves it alone.
        self.metronome.mix(&mut self.block);
    }

    /// Renders the instrument of track `slot` into its strip and channel
    /// strips and runs them. A slot without a strip is skipped, instrument
    /// included (it has no output path). Returns the non-finite samples
    /// replaced.
    fn render_track(&mut self, slot: usize, ctx: &ProcessCtx) -> u32 {
        let Some(split_pads) = self.mixer.begin_track(slot) else {
            return 0;
        };
        if let Some(inst) = self.instruments[slot].as_mut() {
            let from_score = if self.sequencing {
                self.sequencer.events(slot)
            } else {
                &[]
            };
            let from_score = ScoreEvents {
                events: from_score,
                held: self.held[slot],
            };
            let n = fill_track_events(
                &self.live[..self.live_count],
                from_score,
                slot as u8,
                &mut self.track_events,
            );
            let instrument = &mut inst.instrument.0;
            instrument.set_split(split_pads);
            instrument.set_clock(&self.clock);
            if let Some(input) = self.mixer.instrument_input(slot) {
                instrument.render(&self.track_events[..n], input);
            }
            self.mixer.collect_pads(slot, instrument.as_ref());
        }
        self.mixer.process_subs(slot, ctx) + self.mixer.process_track(slot, ctx)
    }

    /// The tempo segment at the playhead.
    fn tempo_at_playhead(&self) -> TempoSeg {
        self.tempo_at(self.sequencer.position())
    }

    /// The tempo segment that song frame `frame` is in.
    fn tempo_at(&self, frame: i64) -> TempoSeg {
        let tempo = self.tempo();
        tempo
            .iter()
            .rev()
            .find(|seg| seg.start_frame <= frame)
            .or_else(|| tempo.first())
            .copied()
            .unwrap_or(self.fallback_tempo[0])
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
    /// parameter change and the notes around it keep their order. `track` is
    /// a slot or `ALL`.
    fn push_event(&mut self, track: u8, event: NoteEvent) {
        if let Some(slot) = self.live.get_mut(self.live_count) {
            *slot = LiveEvent::new(track, event);
            self.live_count += 1;
        }
    }

    fn has_instrument(&self, track: u8) -> bool {
        self.instruments
            .get(usize::from(track))
            .is_some_and(Option::is_some)
    }

    /// A live event for one track, only if it has an instrument.
    fn push_track_event(&mut self, track: u8, event: NoteEvent) {
        if self.has_instrument(track) {
            self.push_event(track, event);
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

    fn publish_transport(&self) {
        let ticks = tick_of(self.sequencer.position(), self.tempo());
        self.shared.publish_transport(ticks, self.playing);
        self.shared.publish_count_in(self.count_in_ticks_left());
    }

    /// Puts the sequencer at `frame`, with its cursors re-derived.
    fn set_position(&mut self, frame: i64) {
        self.sequencer.set_position(frame);
        if let Some(score) = &self.score {
            self.sequencer.rederive(score);
        }
    }
}

impl Engine {
    /// The mixer as last commanded (targets, not smoothed values). Not real
    /// time safe: for tests and diagnostics.
    #[must_use]
    pub fn mixer_state(&self) -> MixerState {
        MixerState::of(&self.mixer, &self.instruments, &self.master)
    }

    /// The patch the synth on `slot` is playing now, `SetParam` edits
    /// included (`mixer_state` holds the patch last given as a whole). Not real
    /// time safe: for tests and diagnostics.
    #[must_use]
    pub fn live_patch(&self, slot: usize) -> Option<SynthPatch> {
        self.instruments
            .get(slot)?
            .as_ref()?
            .instrument
            .0
            .live_patch()
    }

    /// Like [`Engine::live_patch`], for one pad of the drum kit on `slot`.
    #[must_use]
    pub fn live_pad_patch(&self, slot: usize, pad: u8) -> Option<SynthPatch> {
        self.instruments
            .get(slot)?
            .as_ref()?
            .instrument
            .0
            .live_pad_patch(pad)
    }

    /// The choke group of one pad of the drum kit on `slot`. For tests and
    /// diagnostics.
    #[must_use]
    pub fn pad_choke(&self, slot: usize, pad: u8) -> Option<u8> {
        self.instruments
            .get(slot)?
            .as_ref()?
            .instrument
            .0
            .pad_choke(pad)
    }

    /// The pitches held live on `slot` (bit `pitch`). Not real time safe: for
    /// tests and diagnostics.
    #[must_use]
    pub fn held_pitches(&self, slot: usize) -> u128 {
        self.held.get(slot).copied().unwrap_or(0)
    }

    /// The installed score. Not real time safe: for tests and diagnostics.
    #[must_use]
    pub fn score(&self) -> Option<&Arc<Score>> {
        self.score.as_ref()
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

    /// The sending end of the live-note queue. `None` after the first call.
    /// Its notes are applied after the commands of the same block.
    pub fn take_live(&mut self) -> Option<LiveProducer> {
        self.live.take()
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

    /// Frames of delay of the master limiter. With
    /// [`EngineShared::output_latency_frames`], how late the engine's audio is
    /// heard.
    #[must_use]
    pub fn limiter_latency_frames(&self) -> u32 {
        self.limiter_latency_frames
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
