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

/// `frame` of the tempo map `from`, as the frame of the same musical position
/// in `to`. A frame inside a tick keeps its fraction of that tick (rounded to
/// the nearest frame), so the position is neither pushed to the next tick nor
/// dropped back: it stays at or after every event already played.
fn retime(frame: i64, from: &[TempoSeg], to: &[TempoSeg]) -> i64 {
    let tick = tick_of(frame, from);
    let (start, end) = (frame_of(tick, from), frame_of(tick.saturating_add(1), from));
    let (new_start, new_end) = (frame_of(tick, to), frame_of(tick.saturating_add(1), to));
    if frame <= start || end <= start {
        return new_start;
    }
    let fraction = (frame - start) as f64 / (end - start) as f64;
    new_start.saturating_add((fraction * (new_end - new_start) as f64).round() as i64)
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
        // Positions are frame counts of one tempo map: carry them across a
        // changed map by musical position, or the playhead and the Stop target
        // jump. An equal map leaves them alone.
        if self.tempo() != score.tempo.as_slice() {
            let position = retime(self.sequencer.position(), self.tempo(), &score.tempo);
            self.play_start = retime(self.play_start, self.tempo(), &score.tempo);
            self.sequencer.set_position_keep_armed(position);
        }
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

#[cfg(test)]
mod tests {
    use super::*;
    use project::model::TempoPoint;
    use project::timing::tempo_segments;

    fn map(bpm: f32) -> Vec<TempoSeg> {
        tempo_segments(&[TempoPoint { tick: 0, bpm }], 48_000)
    }

    #[test]
    fn a_tempo_change_mid_tick_keeps_the_musical_position_within_a_frame() {
        let (from, to) = (map(120.0), map(240.0));
        // 25 frames per tick at 120 bpm: frame 1012 is 12/25 into tick 40.
        let frame = 40 * 25 + 12;
        let new = retime(frame, &from, &to);
        let exact = (40.0 + 12.0 / 25.0) * 12.5;
        assert!((new as f64 - exact).abs() <= 1.0, "{new} vs {exact}");
        // Never earlier than the tick start, never past the next tick.
        assert!((frame_of(40, &to)..=frame_of(41, &to)).contains(&new));
    }

    #[test]
    fn retime_keeps_whole_tick_frames_exact_and_round_trips() {
        let (a, b) = (map(120.0), map(90.0));
        for tick in [0, 1, 960, 12_345] {
            assert_eq!(retime(frame_of(tick, &a), &a, &b), frame_of(tick, &b));
        }
        assert_eq!(retime(1012, &a, &a), 1012);
    }
}
