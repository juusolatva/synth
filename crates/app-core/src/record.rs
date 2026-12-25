//! Recording, the app's half: `r` and what ends a take, the engine's events,
//! committing the finished notes, the metronome and the session settings.
//! What becomes of the keys is `take`, where a note goes is `take_place`.
//!
//! A take is `Running` until something ends it. It then tells the engine and
//! is `Ending` until the engine's `RecordingEnded` arrives, so that the last
//! keys are still recorded. Whatever cannot wait for that calls
//! [`App::finish_take`].

use engine::{Command, Event, TransportCmd};
use project::edit::Edit;
use project::ids::TrackId;
use project::model::{InstrumentRef, Track};
use project::timing::{Tick, tempo_segments};

use crate::app::{App, AudioState};
use crate::coalesce::take_key;
use crate::piano::PlayMode;
use crate::record_settings::{Click, Settings};
use crate::take::{KeyEvent, Moment, Take, TakeNote, TakeRules};
use crate::take_place::Placer;

/// Frames without anything on its way to the engine after which its events
/// have arrived, or never will.
const SETTLED_FRAMES: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Running,
    Ending,
}

/// One take, from `r` until its last note is in the project.
#[derive(Debug)]
struct RecordState {
    phase: Phase,
    /// Recording is over in the engine too: every note is closed.
    ended: bool,
    take: Take,
    placer: Placer,
    slot: u8,
    instrument: InstrumentRef,
    /// The loop pass the engine is in.
    pass: u32,
    /// The pass being written and the number of its undo step.
    step: Option<(u32, u64)>,
    /// Pitches whose next note has no release of its own.
    gated: u128,
    /// Notes put into the project.
    written: u32,
    /// The engine's count of lost events when the take started.
    lost_before: u32,
}

impl RecordState {
    fn key(&mut self, project: &project::Project, mut event: KeyEvent) {
        let bit = 1u128 << event.pitch.min(127);
        if event.vel > 0 && event.track == self.slot {
            event.gated = self.gated & bit != 0;
            self.gated &= !bit;
        }
        self.pass = self.pass.max(event.at.pass);
        let placer = &self.placer;
        self.take.key(event, &|t| placer.on_grid(project, t));
    }

    fn wrapped(&mut self, project: &project::Project, pass: u32) {
        self.pass = self.pass.max(pass);
        let placer = &self.placer;
        self.take.wrapped(pass, &|t| placer.on_grid(project, t));
    }

    fn end(&mut self, project: &project::Project, at: Moment) {
        self.phase = Phase::Ending;
        self.ended = true;
        let placer = &self.placer;
        self.take.ended(at, &|t| placer.on_grid(project, t));
    }

    /// The finished notes the playhead at `tick` has passed.
    fn due(&mut self, project: &project::Project, tick: Tick) -> Vec<TakeNote> {
        let now = Moment {
            pass: self.pass,
            tick,
        };
        let placer = &self.placer;
        self.take.due(now, |note| placer.heard(project, note))
    }

    /// The coalesce key of the pass `pass`: a new one for each pass, counted
    /// by `steps`.
    fn step_key(&mut self, pass: u32, steps: &mut u64) -> u64 {
        let step = match self.step {
            Some((written, step)) if written == pass => step,
            _ => {
                *steps += 1;
                *steps
            }
        };
        self.step = Some((pass, step));
        take_key(step)
    }
}

/// The app's side of recording.
#[derive(Debug, Default)]
pub(crate) struct Recording {
    state: Option<Box<RecordState>>,
    pub(crate) settings: Settings,
    /// Undo steps recorded this session; never reset.
    steps: u64,
    /// `RecordingEnded` events still to come from takes that did not wait for
    /// them. What arrives before them is of those takes.
    stale_ends: u32,
    /// Frames in a row with nothing on its way to the engine.
    settled: u8,
    /// The metronome as the engine was last told.
    pub(crate) sent: Option<Click>,
}

impl App {
    /// Whether `r` was pressed and the take is not over.
    pub(crate) fn recording_now(&self) -> bool {
        self.rec
            .state
            .as_ref()
            .is_some_and(|s| s.phase == Phase::Running)
    }

    /// The track keys and MIDI play: the take's while there is one, else the
    /// edited one.
    pub(crate) fn play_track(&self) -> Option<&Track> {
        let take = self
            .rec
            .state
            .as_ref()
            .and_then(|s| self.project.tracks.iter().find(|t| t.id == s.placer.track));
        take.or_else(|| self.edited_track())
    }

    /// The next note of `pitch` is played without a release, by a gate.
    pub(crate) fn note_is_gated(&mut self, pitch: u8) {
        if let Some(state) = &mut self.rec.state {
            state.gated |= 1u128 << pitch.min(127);
        }
    }

    // ---- start and end ----------------------------------------------------

    /// `r`.
    pub(crate) fn toggle_record(&mut self) {
        match self.take_phase() {
            Some(Phase::Running) => self.end_take(),
            Some(Phase::Ending) => {
                self.finish_take();
                self.start_take();
            }
            None => self.start_take(),
        }
    }

    fn start_take(&mut self) {
        let Some(rate) = self.engine_rate() else {
            self.set_error("No audio");
            return;
        };
        let Some(track) = self.edited_track() else {
            self.set_error("No track to record");
            return;
        };
        let (id, slot, instrument) = (track.id, track.slot.0, track.instrument);
        let start = self.transport_tick();
        let message = self.start_message(id, start);
        let mut rules = TakeRules {
            record_start: start,
            loop_region: None,
            half_beat: self.beat_ticks() / 2,
            latency_frames: 0,
            tempo: tempo_segments(&self.project.timing.tempo, rate),
            snap: 0,
            quantize: false,
        };
        self.fill_rules(&mut rules);
        let mut placer = Placer::new(id);
        placer.follow(&rules);
        self.rec.state = Some(Box::new(RecordState {
            phase: Phase::Running,
            ended: false,
            take: Take::new(slot, rules),
            placer,
            slot,
            instrument,
            pass: 0,
            step: None,
            gated: 0,
            written: 0,
            lost_before: self.lost_events(),
        }));
        self.roll_for_take();
        self.set_status(message);
    }

    /// Tells the engine to click and to report keys, starting the transport
    /// with a count-in if it is stopped.
    fn roll_for_take(&mut self) {
        let mut cmds: Vec<Command> = self.metronome_change().into_iter().collect();
        if !self.playing {
            let bars = Tick::from(self.rec.settings.count_in_bars);
            let count_in = bars * self.bar_ticks();
            self.start_playing();
            cmds.push(
                self.lane_hold
                    .transport_command(TransportCmd::PlayAfter(count_in)),
            );
        }
        cmds.push(Command::SetRecording(true));
        self.rec.settled = 0;
        self.outbox.push_batch(cmds);
    }

    /// What to say as a take of `track` starts at `tick`.
    fn start_message(&self, track: TrackId, tick: Tick) -> String {
        let mut remarks = Vec::new();
        if self.ui.play_mode != PlayMode::Piano && !self.midi_connected() {
            remarks.push("Ctrl-k to play with the keyboard".to_owned());
        }
        let clips = self.project.tracks.iter().filter(|t| t.id == track);
        let under = clips
            .flat_map(|t| &t.clips)
            .find(|c| (c.start..c.start.saturating_add(c.length)).contains(&tick));
        if let Some(clip) = under {
            if clip.muted {
                remarks.push("into a muted clip".to_owned());
            }
            let all = self.project.tracks.iter().flat_map(|t| &t.clips);
            let users = all.filter(|c| c.pattern == clip.pattern).count();
            if users > 1 {
                remarks.push(format!("Pattern used by {users} clips"));
            }
        }
        if remarks.is_empty() {
            "Recording".to_owned()
        } else {
            format!("Recording: {}", remarks.join("; "))
        }
    }

    /// Punches out: the transport goes on, and the take finishes when the
    /// engine says recording is over.
    pub(crate) fn end_take(&mut self) {
        let Some(state) = &mut self.rec.state else {
            return;
        };
        if state.phase == Phase::Running {
            state.phase = Phase::Ending;
            self.rec.settled = 0;
            self.outbox.push(Command::SetRecording(false));
        }
    }

    /// Ends the take and puts all of it into the project now, without waiting
    /// for the engine: for a save, a quit, a seek, or what is about to take
    /// the track or the engine away.
    pub(crate) fn finish_take(&mut self) {
        if self.rec.state.is_none() {
            return;
        }
        self.apply_pending_drag();
        self.drag_end();
        self.drain_events();
        let tick = self.take_tick();
        if let Some(state) = &mut self.rec.state
            && !state.ended
        {
            let pass = state.pass;
            state.end(&self.project, Moment { pass, tick });
            self.rec.stale_ends += 1;
            self.rec.settled = 0;
            self.outbox.push(Command::SetRecording(false));
        }
        self.close_take();
    }

    /// Forgets the take without writing it, for a project that is replaced.
    pub(crate) fn drop_take(&mut self) {
        if self.rec.state.take().is_some_and(|s| !s.ended) {
            self.rec.stale_ends += 1;
            self.rec.settled = 0;
        }
    }

    /// A new engine reports nothing of the old one and clicks by default not
    /// at all.
    pub(crate) fn recording_on_new_engine(&mut self) {
        self.rec.stale_ends = 0;
        self.rec.sent = None;
    }

    /// Writes the rest of a take that has ended and says what it wrote.
    fn close_take(&mut self) {
        let Some(mut state) = self.rec.state.take() else {
            return;
        };
        let rest = state.take.drain();
        let track_is_there = self.commit(&mut state, &rest);
        if !track_is_there {
            self.set_status("Recording stopped: the track is gone");
            return;
        }
        let mut message = format!("Recorded {}", counted(state.written));
        if state.placer.outside_kit > 0 {
            message.push_str(&format!(", {} outside the kit", state.placer.outside_kit));
        }
        if self.lost_events() == state.lost_before {
            self.set_status(message);
        } else {
            self.set_error(message + "; some keys may be missing");
        }
    }

    /// Puts `notes` into the project, each pass of the take as one undo step.
    /// The view stays where it is. False if the track is gone.
    fn commit(&mut self, state: &mut RecordState, notes: &[TakeNote]) -> bool {
        let id = state.placer.track;
        let Some(track) = self.project.tracks.iter().find(|t| t.id == id) else {
            return false;
        };
        let label = format!("Record {}", track.name);
        let pinned = std::mem::replace(&mut self.ui.view_pinned, true);
        for note in notes {
            let Some(edits) = state.placer.place(&mut self.project, note) else {
                break;
            };
            if edits.is_empty() {
                continue;
            }
            let key = state.step_key(note.closed_in, &mut self.rec.steps);
            let applied = self.edit(&label, Edit::Group(edits), Some(key));
            state.written += u32::from(applied);
        }
        self.ui.view_pinned = pinned;
        true
    }

    // ---- each frame -------------------------------------------------------

    /// The engine's events, and what the take does with them.
    pub(crate) fn follow_engine(&mut self) {
        self.rec.settled = if self.engine_has_everything() {
            self.rec.settled.saturating_add(1)
        } else {
            0
        };
        self.refresh_rules();
        let wrapped = self.drain_events();
        if self.rec.settled >= SETTLED_FRAMES {
            self.rec.stale_ends = 0;
        }
        self.advance_take(wrapped);
        self.tell_metronome();
    }

    /// Whether nothing is waiting to be applied by the engine.
    fn engine_has_everything(&self) -> bool {
        match &self.audio {
            AudioState::Running(a) => self.outbox.is_empty() && a.handle.queued() == 0,
            _ => true,
        }
    }

    /// Takes the engine's events. Returns whether the loop wrapped.
    fn drain_events(&mut self) -> bool {
        let mut wrapped = false;
        loop {
            let AudioState::Running(a) = &mut self.audio else {
                return wrapped;
            };
            let Some(event) = a.handle.poll_event() else {
                return wrapped;
            };
            if matches!(event, Event::LoopWrapped { .. }) {
                self.loops_wrapped = self.loops_wrapped.saturating_add(1);
                wrapped = true;
            }
            self.take_event(event);
        }
    }

    /// What an engine event means to the take.
    fn take_event(&mut self, event: Event) {
        if self.rec.stale_ends > 0 {
            if matches!(event, Event::RecordingEnded { .. }) {
                self.rec.stale_ends -= 1;
            }
            return;
        }
        let Some(state) = &mut self.rec.state else {
            return;
        };
        if state.ended {
            return;
        }
        match event {
            Event::LiveNote {
                tick,
                pass,
                track,
                pitch,
                vel,
            } => {
                let at = Moment { pass, tick };
                let key = KeyEvent {
                    at,
                    track,
                    pitch,
                    vel,
                    gated: false,
                };
                state.key(&self.project, key);
            }
            Event::LoopWrapped { pass } => state.wrapped(&self.project, pass),
            Event::RecordingEnded { tick, pass } => {
                state.end(&self.project, Moment { pass, tick });
            }
            Event::ScoreAck(_) | Event::TransportStopped => {}
        }
    }

    /// Commits what is due, or all of a take that is over. Nothing is written
    /// during a mouse drag, whose undo step it would join.
    fn advance_take(&mut self, wrapped: bool) {
        if self.take_lost_its_track() {
            self.finish_take();
        }
        if self.ui.drag.is_some() {
            return;
        }
        match self.take_phase() {
            Some(Phase::Ending) if self.take_is_over() => self.finish_take(),
            // Just after a wrap the playhead may still be the old pass's.
            Some(Phase::Running) if !wrapped => self.commit_due(),
            _ => {}
        }
    }

    fn take_phase(&self) -> Option<Phase> {
        self.rec.state.as_ref().map(|s| s.phase)
    }

    /// Whether an ending take has heard all it will: the engine said so, or
    /// has nothing left to say (the event can get lost in a full queue).
    fn take_is_over(&self) -> bool {
        let ended = self.rec.state.as_ref().is_some_and(|s| s.ended);
        ended || self.rec.settled >= SETTLED_FRAMES
    }

    /// Whether the take's track is gone or has another instrument.
    fn take_lost_its_track(&self) -> bool {
        self.rec.state.as_ref().is_some_and(|state| {
            let id = state.placer.track;
            let now_on = self.project.tracks.iter().find(|t| t.id == id);
            now_on.is_none_or(|t| t.instrument != state.instrument)
        })
    }

    fn commit_due(&mut self) {
        let tick = self.playhead_tick();
        let Some(mut state) = self.rec.state.take() else {
            return;
        };
        let due = state.due(&self.project, tick);
        self.commit(&mut state, &due);
        self.rec.state = Some(state);
    }

    /// The loop, the tempo, the latency and the snap may change under a take.
    fn refresh_rules(&mut self) {
        let Some(rate) = self.engine_rate() else {
            return;
        };
        let Some(mut state) = self.rec.state.take() else {
            return;
        };
        let before = state.take.rules.loop_region;
        state.take.rules.tempo = tempo_segments(&self.project.timing.tempo, rate);
        self.fill_rules(&mut state.take.rules);
        state.placer.follow(&state.take.rules);
        if state.take.rules.loop_region != before {
            // Another loop, another undo step.
            state.step = None;
        }
        self.rec.state = Some(state);
    }

    fn fill_rules(&self, rules: &mut TakeRules) {
        rules.loop_region = self.project.loop_region.map(|l| (l.start, l.end));
        rules.latency_frames = self.latency_frames();
        rules.snap = self.ui.roll.snap_ticks();
        rules.quantize = self.rec.settings.quantize;
    }

    /// Where the transport is, or is about to be.
    fn transport_tick(&self) -> Tick {
        match &self.audio {
            AudioState::Running(a) => a.resume_point(self.playing).tick,
            _ => 0,
        }
    }

    /// The playhead as the engine stamps events: during a count-in, the
    /// position minus what is left.
    fn take_tick(&self) -> Tick {
        self.playhead_tick() - self.count_in_ticks()
    }

    /// Events the engine could not report because its queue was full.
    fn lost_events(&self) -> u32 {
        match &self.audio {
            AudioState::Running(a) => a.handle.shared.dropped_events(),
            _ => 0,
        }
    }

    pub(crate) fn count_in_ticks(&self) -> Tick {
        match &self.audio {
            AudioState::Running(a) => a.handle.shared.count_in_ticks(),
            _ => 0,
        }
    }
}

/// `1 note`, `24 notes`.
fn counted(notes: u32) -> String {
    let s = if notes == 1 { "" } else { "s" };
    format!("{notes} note{s}")
}
