//! The transport: play, stop and seek, the count-in, and the events of a
//! recording.

use dsp::BLOCK;
use project::timing::{TempoSeg, Tick, frame_of, tick_of};
use project::validate::MAX_TICK;

use super::Engine;
use crate::live::LiveNote;
use crate::sequencer::Segment;
use crate::{Event, TransportCmd};

const BLOCK_LEN: i64 = BLOCK as i64;

/// Whether live notes are being reported, and the loop pass since that began.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Recorder {
    on: bool,
    pass: u32,
}

impl Engine {
    pub(super) fn transport(&mut self, cmd: TransportCmd) {
        match cmd {
            TransportCmd::Play => self.start(0),
            TransportCmd::PlayAfter(ticks) => self.start(ticks),
            TransportCmd::Pause => {
                if self.playing {
                    self.halt();
                }
            }
            TransportCmd::Stop => {
                self.automation.follow_all();
                if self.playing {
                    self.halt();
                    self.set_position(self.play_start);
                } else {
                    self.set_position(0);
                    self.play_start = 0;
                }
            }
            TransportCmd::Seek(tick) => self.seek(tick),
        }
    }

    /// Starts playing after a count-in of `count_in` ticks, unless playing.
    fn start(&mut self, count_in: Tick) {
        if self.playing {
            return;
        }
        self.playing = true;
        self.automation.follow_all();
        for slot in self.instruments.iter_mut().flatten() {
            slot.instrument.0.restart_variations();
        }
        self.play_start = self.sequencer.position();
        let frames = frame_of(count_in.clamp(0, MAX_TICK), &[self.count_in_tempo()]);
        // Whole blocks, so the song's first event is on its exact frame.
        self.count_in_left = frames.saturating_add(BLOCK_LEN - 1) / BLOCK_LEN * BLOCK_LEN;
    }

    fn seek(&mut self, tick: Tick) {
        self.end_recording();
        self.automation.follow_all();
        self.count_in_left = 0;
        // Bounded like every tick in a project, so the frame math cannot
        // overflow whatever a caller sends.
        let tick = tick.clamp(-MAX_TICK, MAX_TICK);
        let frame = frame_of(tick, self.tempo());
        self.play_start = frame;
        if self.playing {
            self.all_off();
        }
        self.set_position(frame);
    }

    /// Stops advancing: releases every instrument (at frame 0, in order with
    /// the live events) and forgets the notes of every track.
    fn halt(&mut self) {
        self.end_recording();
        self.playing = false;
        self.count_in_left = 0;
        self.all_off();
        self.emit(Event::TransportStopped);
    }

    /// The tempo at the playhead as a map of its own, from tick 0 at frame 0:
    /// what a count-in is measured in.
    fn count_in_tempo(&self) -> TempoSeg {
        TempoSeg {
            tick: 0,
            start_frame: 0,
            ..self.tempo_at_playhead()
        }
    }

    /// What is left of the count-in in ticks, 0 only when there is none.
    pub(super) fn count_in_ticks_left(&self) -> Tick {
        if self.count_in_left == 0 {
            return 0;
        }
        tick_of(self.count_in_left, &[self.count_in_tempo()]).max(1)
    }

    /// One block of the transport: the count-in, or the song.
    pub(super) fn roll(&mut self) {
        self.sequencing = false;
        if !self.playing {
            return;
        }
        if self.count_in_left > 0 {
            self.count_in_block();
        } else {
            self.advance_sequencer();
        }
    }

    /// A block of count-in: clicks only, as if the song led up to the
    /// position at the position's tempo.
    fn count_in_block(&mut self) {
        let start = self.sequencer.position() - self.count_in_left;
        let window = Segment {
            start,
            end: start + BLOCK_LEN,
            rel0: 0,
        };
        let tempo = self.tempo_at_playhead();
        self.metronome.schedule(&window, &[tempo]);
        self.count_in_left -= BLOCK_LEN;
    }

    /// Advances the sequencer by one block. Each track's events are fetched
    /// when that track renders.
    fn advance_sequencer(&mut self) {
        self.sequencing = true;
        let wraps = match &self.score {
            Some(score) => self.sequencer.advance(score, BLOCK),
            None => {
                self.sequencer.advance_idle(BLOCK);
                0
            }
        };
        let tempo = self
            .score
            .as_ref()
            .map_or(&self.fallback_tempo[..], |s| &s.tempo[..]);
        for segment in self.sequencer.segments() {
            self.metronome.schedule(segment, tempo);
        }
        for _ in 0..wraps {
            self.wrapped();
        }
        self.shared
            .add_dropped_notes(self.sequencer.take_dropped_notes());
    }

    fn wrapped(&mut self) {
        let mut pass = 0;
        if self.recorder.on {
            self.recorder.pass = self.recorder.pass.saturating_add(1);
            pass = self.recorder.pass;
        }
        self.emit(Event::LoopWrapped { pass });
    }

    pub(super) fn set_recording(&mut self, on: bool) {
        if !on {
            self.end_recording();
        } else if !self.recorder.on {
            self.recorder = Recorder { on, pass: 0 };
        }
    }

    fn end_recording(&mut self) {
        if std::mem::take(&mut self.recorder.on) {
            let (tick, pass) = (self.playhead_now(), self.recorder.pass);
            self.emit(Event::RecordingEnded { tick, pass });
        }
    }

    /// The playhead at the start of this block; during a count-in, the
    /// position minus what is left.
    fn playhead_now(&self) -> Tick {
        tick_of(self.sequencer.position(), self.tempo()) - self.count_in_ticks_left()
    }

    /// Where a note played now lands, as tick and pass: the playhead, or the
    /// loop start of the next pass when this block begins by wrapping.
    fn note_stamp(&self) -> (Tick, u32) {
        let wrapping = self
            .score
            .as_ref()
            .filter(|score| self.count_in_left == 0 && self.sequencer.wraps_at_start(score))
            .and_then(|score| score.loop_region);
        match wrapping {
            Some((start, _)) => (start, self.recorder.pass.saturating_add(1)),
            None => (self.playhead_now(), self.recorder.pass),
        }
    }

    /// Reports a key while recording and the transport runs.
    pub(super) fn report(&mut self, LiveNote { track, pitch, vel }: LiveNote) {
        if !(self.recorder.on && self.playing) {
            return;
        }
        let (tick, pass) = self.note_stamp();
        self.emit(Event::LiveNote {
            tick,
            pass,
            track,
            pitch,
            vel,
        });
    }
}
