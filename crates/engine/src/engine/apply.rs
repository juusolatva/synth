//! Command handlers: everything the audio thread does with a drained
//! [`Command`](crate::Command).

use std::sync::Arc;

use project::compile::Score;
use project::ids::{NO_INSERT, ParamId, ParamKind, strip};
use project::routing::RoutingTable;
use project::timing::frame_of;
use project::validate::MAX_TICK;

use super::{Engine, INSTRUMENT_TRACK};
use crate::garbage::{Garbage, Retire};
use crate::instrument::NoteEvent;
use crate::{Command, Event, TransportCmd};

impl Engine {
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

    pub(super) fn apply(&mut self, cmd: Command) {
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
            Command::SetParam { id, value } => self.set_param(id, value),
            Command::SetRouting(table) => self.set_routing(table),
        }
    }

    /// Synth knobs travel in the event list; master params go to the master
    /// chain. Everything else is ignored. NaN is dropped here, once, before
    /// any handler sees it (PLAN.md 5.3); infinities clamp in the setters.
    fn set_param(&mut self, id: ParamId, value: f32) {
        if value.is_nan() {
            return;
        }
        match id.kind() {
            Some(ParamKind::Synth) if id.slot() == INSTRUMENT_TRACK => {
                self.push_event(NoteEvent::Param { id, value });
            }
            Some(ParamKind::Master) if id.insert() == NO_INSERT => self.set_master_param(id, value),
            _ => {}
        }
    }

    fn set_master_param(&mut self, id: ParamId, value: f32) {
        match id.param() {
            strip::FADER_DB => self.master.set_fader_db(value),
            strip::LIMITER_CEILING_DB => self.master.set_limiter_ceiling_db(value),
            strip::LIMITER_RELEASE_MS => self.master.set_limiter_release_ms(value),
            _ => {}
        }
    }

    /// There is no mixer to route yet (stage 3b), so the table is only retired.
    fn set_routing(&mut self, table: Box<RoutingTable>) {
        self.garbage
            .retire(Garbage::Routing(Retire::new(table)), &self.shared);
    }
}
