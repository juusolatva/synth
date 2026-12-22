//! Command handlers: everything the audio thread does with a drained
//! [`Command`](crate::Command).

use std::sync::Arc;

use project::compile::Score;
use project::ids::{MAX_TRACKS, NO_INSERT, ParamId, ParamKind, strip};
use project::routing::RoutingTable;
use project::timing::{TempoSeg, frame_of, tick_of};
use project::validate::MAX_TICK;

use super::Engine;
use super::events::ALL;
use crate::garbage::{Garbage, Retire};
use crate::instrument::NoteEvent;
use crate::mixer::StripRef;
use crate::{Command, Event, TransportCmd};

/// `frame` of the tempo map `from`, as the frame of the same tick in `to`.
/// A frame inside a tick rounds up to the next tick, so events already played
/// are not played again (events sit on whole ticks).
fn retime(frame: i64, from: &[TempoSeg], to: &[TempoSeg]) -> i64 {
    let tick = tick_of(frame, from);
    let tick = if frame_of(tick, from) < frame {
        tick.saturating_add(1)
    } else {
        tick
    };
    frame_of(tick, to)
}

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
                    self.push_event(ALL, NoteEvent::AllOff);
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
        // Positions are frame counts of one tempo map: carry them across the
        // swap by tick, or the playhead and the Stop target jump.
        let (position, play_start) = (self.sequencer.position(), self.play_start);
        let (position, play_start) = (
            retime(position, self.tempo(), &score.tempo),
            retime(play_start, self.tempo(), &score.tempo),
        );
        self.play_start = play_start;
        self.sequencer.set_position_keep_armed(position);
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
            Command::NoteOn { track, pitch, vel } => {
                self.push_track_event(track, NoteEvent::On { pitch, vel });
            }
            Command::NoteOff { track, pitch } => {
                self.push_track_event(track, NoteEvent::Off { pitch });
            }
            Command::Panic => self.push_event(ALL, NoteEvent::AllOff),
            Command::SetPatch(swap) => self.set_patch(swap),
            Command::SetScore(score) => self.set_score(score),
            Command::Transport(cmd) => self.transport(cmd),
            // Handled by `drain_commands`.
            Command::BatchBegin | Command::BatchEnd => {}
            Command::SetParam { id, value } => self.set_param(id, value),
            Command::SetRouting(table) => self.set_routing(table),
            cmd => self.apply_mixer(cmd),
        }
    }

    /// The strip, insert, instrument, solo and mute commands.
    fn apply_mixer(&mut self, cmd: Command) {
        match cmd {
            Command::SetInstrument(swap) => self.set_instrument(swap),
            Command::AddStrip(swap) => self.add_strip(swap),
            Command::RemoveStrip(target) => self.remove_strip(target),
            Command::InsertEffect(swap) => self.insert_effect(swap),
            Command::RemoveInsert { strip, slot } => self.remove_insert(strip, slot),
            Command::MoveInsert { strip, from, to } => self.move_insert(strip, from, to),
            Command::SetSolo { strip, on } => self.set_solo(strip, on),
            Command::SetMute { strip, on } => self.set_mute(strip, on),
            Command::SetSoloSafe { strip, on } => self.set_solo_safe(strip, on),
            Command::SetPanLaw(law) => self.mixer.set_pan_law(law),
            Command::SettleMixer => {
                self.mixer.settle();
                self.master.snap_fader();
            }
            _ => {}
        }
    }

    /// Strip, insert, synth and master knobs. NaN is dropped here, once,
    /// before any handler sees it (PLAN.md 5.3); infinities clamp in the
    /// setters. Unknown kinds and missing targets are ignored.
    fn set_param(&mut self, id: ParamId, value: f32) {
        if value.is_nan() {
            return;
        }
        match id.kind() {
            Some(ParamKind::Synth) if usize::from(id.slot()) < MAX_TRACKS => {
                self.push_track_event(id.slot(), NoteEvent::Param { id, value });
            }
            Some(ParamKind::TrackStrip) => {
                self.set_strip_param(StripRef::Track(id.slot()), id, value);
            }
            Some(ParamKind::ReturnStrip) => {
                self.set_strip_param(StripRef::Return(id.slot()), id, value);
            }
            Some(ParamKind::Master) if id.insert() == NO_INSERT => self.set_master_param(id, value),
            Some(ParamKind::Master) => self.set_strip_param(StripRef::Master, id, value),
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

    /// Installs the table and retires the old one.
    fn set_routing(&mut self, table: Box<RoutingTable>) {
        let old = self.mixer.replace_routing(table);
        self.garbage
            .retire(Garbage::Routing(Retire::new(old)), &self.shared);
    }
}
