//! Where the song is in each block, for what follows the tempo in an
//! instrument.

use project::timing::{PPQ, tick_at};

use super::Engine;
use crate::instrument::BeatClock;

impl Engine {
    /// The clock of the block that the transport has just rolled.
    /// `count_in_left` is what was left of the count-in before that.
    pub(super) fn beat_clock(&self, count_in_left: i64) -> BeatClock {
        let position = self.sequencer.position();
        // The sequencer already stands at the next block: this one's start is
        // that of the first stretch it played. A loop wrap starts a second.
        let mut played = self
            .sequencer
            .segments()
            .iter()
            .filter(|s| self.sequencing && s.start < s.end);
        let start = played.next().map_or(position, |s| s.start);
        let tempo = self.tempo();
        let segment = self.tempo_at(start);
        let ticks_per_frame =
            f64::from(segment.bpm) * PPQ as f64 / (60.0 * f64::from(self.sample_rate));
        // A count-in leads up to the position at the position's tempo.
        let lead = count_in_left as f64 * ticks_per_frame;
        BeatClock {
            bpm: segment.bpm,
            running: self.playing,
            tick: tick_at(start, tempo) - lead,
            ticks_per_frame,
            wrap: played
                .next()
                .map(|s| (s.rel(s.start), tick_at(s.start, tempo))),
        }
    }
}
