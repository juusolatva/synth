//! Loop edges, seek and play-from-cursor (PLAN.md 6.4, 6.5).

use engine::TransportCmd;
use project::edit::Edit;
use project::ids::ClipId;
use project::model::LoopRegion;
use project::timing::{Tick, snap_floor};

use crate::app::App;
use crate::arrangement::MAX_CURSOR_BARS;
use crate::coalesce::{loop_end_key, loop_start_key};
use crate::hit::LoopEnd;
use crate::view::Screen;

impl App {
    /// `[`: the loop starts at the cursor; without a loop, or one that would
    /// end before it, the end is one bar later.
    pub(crate) fn loop_start_here(&mut self) {
        let start = self.ui.arr.cursor_tick;
        let end = match self.project.loop_region {
            Some(r) if r.end > start => r.end,
            _ => start + self.bar_ticks(),
        };
        self.set_loop_edge("Loop start", LoopRegion { start, end }, loop_start_key());
    }

    /// `]`: the loop ends at the cursor; without a loop, or one that would
    /// start after it, the start is one bar earlier (not before tick 0).
    pub(crate) fn loop_end_here(&mut self) {
        let end = self.ui.arr.cursor_tick;
        if end <= 0 {
            self.set_status("The loop must end after the song start");
            return;
        }
        let start = match self.project.loop_region {
            Some(r) if r.start < end => r.start,
            _ => (end - self.bar_ticks()).max(0),
        };
        self.set_loop_edge("Loop end", LoopRegion { start, end }, loop_end_key());
    }

    /// Sets the loop; repeated edits of one edge are one undo step.
    fn set_loop_edge(&mut self, label: &str, region: LoopRegion, key: u64) {
        let edit = Edit::SetLoop {
            region: Some(region),
        };
        self.edit(label, edit, Some(key));
    }

    /// Drags a loop edge to the snap cell holding `tick`: the start to the
    /// cell's start, the end (exclusive) to the cell's end, so the marker
    /// cell stays the one drawn under the pointer. The start stays at least
    /// one snap before the end and the end one snap after the start. Does
    /// nothing without a loop or when the edge is there already.
    pub(crate) fn loop_marker_to(&mut self, end: LoopEnd, tick: Tick) {
        let snap = self.ui.arr.snap_ticks(self.project.timing.time_signature);
        let floor = snap_floor(tick, snap);
        self.loop_edge_to(
            end,
            match end {
                LoopEnd::Start => floor,
                LoopEnd::End => floor + snap,
            },
        );
    }

    /// Moves one edge of the loop to `edge`, kept at least one snap from the
    /// other one.
    pub(crate) fn loop_edge_to(&mut self, end: LoopEnd, edge: Tick) {
        let Some(loop_region) = self.project.loop_region else {
            return;
        };
        let snap = self.ui.arr.snap_ticks(self.project.timing.time_signature);
        let edge = match end {
            LoopEnd::Start => edge.clamp(0, (loop_region.end - snap).max(0)),
            LoopEnd::End => {
                let first = loop_region.start + snap;
                let last = MAX_CURSOR_BARS * self.bar_ticks();
                edge.clamp(first, last.max(first))
            }
        };
        self.loop_edge_back(end, edge);
    }

    /// Puts one edge of the loop on `edge` as it is, when it is not there
    /// already.
    pub(crate) fn loop_edge_back(&mut self, end: LoopEnd, edge: Tick) {
        let Some(old) = self.project.loop_region else {
            return;
        };
        let (label, key, region) = match end {
            LoopEnd::Start => (
                "Loop start",
                loop_start_key(),
                LoopRegion { start: edge, ..old },
            ),
            LoopEnd::End => ("Loop end", loop_end_key(), LoopRegion { end: edge, ..old }),
        };
        if region != old {
            self.set_loop_edge(label, region, key);
        }
    }

    /// `g`: the playhead to the arrangement cursor.
    pub(crate) fn seek_to_cursor(&mut self) {
        if self.engine_rate().is_none() {
            self.set_status("Audio is not running: nothing to seek");
            return;
        }
        let tick = self.ui.arr.cursor_tick;
        self.finish_take();
        self.end_live_auditions_before_all_off();
        self.send_transport(TransportCmd::Seek(tick));
    }

    /// The first clip of the edited pattern on the edited track that plays
    /// the pattern tick under the roll cursor, with the song tick it plays at.
    /// The pattern repeats every `L` ticks from `clip.start - clip.offset`; the
    /// first repeat that lies inside the clip's length counts.
    pub(crate) fn clip_for_cursor(&self) -> Option<(ClipId, Tick)> {
        let pattern = self.edited_pattern()?;
        let length = pattern.length.max(1);
        let cursor = self.ui.roll.cursor_tick;
        let track = self.edited_track()?;
        track
            .clips
            .iter()
            .filter(|c| c.pattern == pattern.id)
            .find_map(|c| {
                let tick = c.start + (cursor - c.offset).rem_euclid(length);
                (tick < c.start + c.length).then_some((c.id, tick))
            })
    }

    /// The song tick `P` plays from: the arrangement cursor on the Arrangement
    /// screen, else where the roll cursor plays. `None` (with a status line)
    /// when the roll cursor is not inside a clip.
    pub(crate) fn play_cursor_tick(&mut self) -> Option<Tick> {
        if self.ui.screen == Screen::Arrangement {
            return Some(self.ui.arr.cursor_tick);
        }
        let tick = self.clip_for_cursor().map(|(_, tick)| tick);
        if tick.is_none() {
            self.set_status("Cursor is not inside a clip");
        }
        tick
    }
}
