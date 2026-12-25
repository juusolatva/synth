//! Automation: once per block the lanes of the score are read at the playhead
//! and put over the knob values (PLAN.md 4.3). Nothing is cached between
//! blocks, so what drives what follows from the score, the position and the
//! held knobs alone.

use project::automation::MAX_LANES_PER_TRACK;
use project::compile::{Score, ScoreLane};
use project::ids::{MAX_TRACKS, NO_INSERT, ParamId, ParamKind};
use project::timing::tick_at;

use super::Engine;
use crate::mixer::{Mixer, StripRef};

/// The most parameters knobs can hold at once; more are not held.
const HELD_LEN: usize = 128;

/// Whether a lane of `score` drives `id`.
fn drives(score: &Score, id: ParamId) -> bool {
    let track = score.tracks.get(usize::from(id.slot()));
    let lanes = track.and_then(Option::as_deref).map(|t| &t.lanes);
    lanes.is_some_and(|lanes| lanes.iter().any(|l| l.id == id))
}

/// The parameters a knob took over from their lanes, and what the next block
/// has to know of the one before.
#[derive(Debug)]
pub(super) struct Automation {
    held: [ParamId; HELD_LEN],
    held_len: usize,
    /// Bit `s`: the instrument of slot `s` was last given sound lanes.
    sound: u64,
    /// The ramps of what the lanes drive next jump to it.
    settle: bool,
}

impl Automation {
    pub(super) fn new() -> Self {
        Self {
            held: [ParamId(0); HELD_LEN],
            held_len: 0,
            sound: 0,
            settle: false,
        }
    }

    fn held(&self) -> &[ParamId] {
        &self.held[..self.held_len]
    }

    fn hold(&mut self, id: ParamId) {
        if self.held().contains(&id) {
            return;
        }
        if let Some(place) = self.held.get_mut(self.held_len) {
            *place = id;
            self.held_len += 1;
        }
    }

    /// Ends every hold.
    pub(super) fn follow_all(&mut self) {
        self.held_len = 0;
    }

    /// Ends the holds of what `score` does not drive.
    pub(super) fn keep_driven(&mut self, score: &Score) {
        let mut kept = 0;
        for i in 0..self.held_len {
            let id = self.held[i];
            if drives(score, id) {
                self.held[kept] = id;
                kept += 1;
            }
        }
        self.held_len = kept;
    }

    pub(super) fn settle_next_block(&mut self) {
        self.settle = true;
    }
}

/// The parameters of one track's instrument that lanes drive in a block.
struct SoundLanes {
    entries: [(u16, f32); MAX_LANES_PER_TRACK],
    len: usize,
}

impl SoundLanes {
    fn push(&mut self, entry: (u16, f32)) {
        if let Some(place) = self.entries.get_mut(self.len) {
            *place = entry;
            self.len += 1;
        }
    }
}

/// Drives a parameter of a track strip or of one of its inserts.
fn drive_strip(mixer: &mut Mixer, id: ParamId, value: f32) {
    let Some(strip) = mixer.strip_mut(StripRef::Track(id.slot())) else {
        return;
    };
    if id.insert() == NO_INSERT {
        strip.drive(id.param(), value);
    } else if let Some(insert) = strip.insert_mut(usize::from(id.insert())) {
        insert.drive(id.param(), value);
    }
}

impl Engine {
    /// A knob was turned: its lane, if the score has one, waits.
    pub(super) fn hold(&mut self, id: ParamId) {
        if self.score.as_ref().is_some_and(|s| drives(s, id)) {
            self.automation.hold(id);
        }
    }

    /// The frame the lanes are read at: the last one this block plays, or the
    /// next one to play while the song does not advance.
    fn lane_frame(&self) -> i64 {
        let played = self.sequencer.segments().last().filter(|_| self.sequencing);
        played.map_or_else(|| self.sequencer.position(), |s| s.end - 1)
    }

    /// Drives every lane that no knob holds, and lets go of the rest.
    pub(super) fn apply_lanes(&mut self) {
        let frame = self.lane_frame();
        let tick = self.score.as_ref().map(|s| tick_at(frame, &s.tempo));
        for slot in 0..MAX_TRACKS {
            self.drive_track(slot, tick.unwrap_or(0.0));
        }
        let settle = std::mem::take(&mut self.automation.settle);
        self.mixer.sweep_lanes(settle);
    }

    /// The lanes of one track: those of its strip and inserts into the mixer,
    /// those of its sound into the instrument.
    fn drive_track(&mut self, slot: usize, tick: f64) {
        let track = self.score.as_ref().and_then(|s| s.tracks.get(slot));
        let lanes: &[ScoreLane] = track.and_then(Option::as_deref).map_or(&[], |t| &t.lanes);
        let had_sound = self.automation.sound >> slot & 1 == 1;
        if lanes.is_empty() && !had_sound {
            return;
        }
        let mut sound = SoundLanes {
            entries: [(0, 0.0); MAX_LANES_PER_TRACK],
            len: 0,
        };
        let held = self.automation.held();
        for lane in lanes.iter().filter(|l| !held.contains(&l.id)) {
            let value = lane.value_at(tick);
            match lane.id.kind() {
                Some(ParamKind::Synth) => sound.push((lane.id.param(), value)),
                Some(ParamKind::TrackStrip) => drive_strip(&mut self.mixer, lane.id, value),
                _ => {}
            }
        }
        if sound.len > 0 || had_sound {
            self.drive_sound(slot, &sound.entries[..sound.len]);
        }
    }

    /// Gives the instrument of `slot` its automated parameters.
    fn drive_sound(&mut self, slot: usize, lanes: &[(u16, f32)]) {
        let Some(instrument) = self.instruments[slot].as_mut() else {
            return;
        };
        instrument.instrument.0.set_lanes(lanes);
        self.automation.sound &= !(1 << slot);
        self.automation.sound |= u64::from(!lanes.is_empty()) << slot;
    }

    /// The value a lane holds over parameter `id` now. Not real time safe by
    /// contract: for tests and diagnostics.
    #[must_use]
    pub fn lane_value(&self, id: ParamId) -> Option<f32> {
        let slot = usize::from(id.slot());
        match id.kind()? {
            ParamKind::Synth => {
                let instrument = &self.instruments.get(slot)?.as_ref()?.instrument;
                instrument.0.lane_value(id.param())
            }
            ParamKind::TrackStrip => {
                let strip = self.mixer.track(slot)?;
                if id.insert() == NO_INSERT {
                    strip.lane_value(id.param())
                } else {
                    let insert = strip.inserts().nth(usize::from(id.insert()))?;
                    insert.lane_value(id.param())
                }
            }
            _ => None,
        }
    }
}
