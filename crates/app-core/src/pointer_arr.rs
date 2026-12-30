//! Arrangement pointer gestures (PLAN.md 6.7, M12b S4): a press on a lane
//! cell places the cursor, on a header selects the track, on the ruler seeks;
//! a drag moves or resizes a clip or moves a loop marker.
//!
//! Every target is absolute: computed from the press, the pointer and a map
//! frozen at the press ([`ArrMap`]; nothing scrolls during a drag), never
//! accumulated. Moves and resizes are clamped to the free space, so a fast
//! drag stops at the neighbour like a slow one.

use project::ids::ClipId;
use project::timing::{Tick, snap_floor, snap_nearest};

use crate::app::App;
use crate::drag::DragKind;
use crate::geom::CellRect;
use crate::geom_arr::TRACK_ROWS;
use crate::hit::{ClipPart, LoopEnd, Target};
use crate::hit_arr::hit_arr;
use crate::pointer::Pointer;
use crate::spot::{Spot, TimeCols};

/// The Arrangement's cells and scroll, frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ArrMap {
    /// The clip area, in absolute cells.
    lanes: CellRect,
    scroll_tick: Tick,
    ticks_per_col: Tick,
    row_top: usize,
    tracks: usize,
    snap: Tick,
}

impl ArrMap {
    /// The tick where the column under `col` starts; the pointer is clamped
    /// to the clip area (no auto-scroll).
    fn tick_at(&self, col: u16) -> Tick {
        let last = self.lanes.x + self.lanes.w.saturating_sub(1);
        let dx = col.clamp(self.lanes.x, last) - self.lanes.x;
        self.scroll_tick + Tick::from(dx) * self.ticks_per_col
    }

    fn time(&self) -> TimeCols {
        TimeCols {
            cells: self.lanes,
            ticks_per_col: self.ticks_per_col,
        }
    }

    /// The track under `row`, clamped to the visible rows and the tracks.
    fn track_at(&self, row: u16) -> usize {
        let last = self.lanes.y + self.lanes.h.saturating_sub(1);
        let dy = row.clamp(self.lanes.y, last) - self.lanes.y;
        let shown = self.row_top + usize::from(dy / TRACK_ROWS);
        shown.min(self.tracks.saturating_sub(1))
    }
}

/// A clip drag (move or resize), frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct ClipDrag {
    pub map: ArrMap,
    pub id: ClipId,
    /// The track (index) the clip was pressed on.
    row0: usize,
    press: Spot,
    start0: Tick,
    length0: Tick,
    /// The cursor at the press.
    cursor0: Tick,
    /// The end of the clip before it on its track (0 for none) and the start
    /// of the clip after it (`Tick::MAX` for none).
    prev_end: Tick,
    next_start: Tick,
}

/// A loop marker drag, frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LoopDrag {
    map: ArrMap,
    pub end: LoopEnd,
    /// The tick of the pressed ruler cell, where a click without movement
    /// seeks to.
    pub tick: Tick,
    press: Spot,
    /// The edge as it was.
    edge0: Tick,
}

impl ClipDrag {
    /// Whether the pointer is back at the press column: the clip then keeps
    /// its exact original span, even when it was made at a finer snap than
    /// the current one, so dragging away and back is a net no-op.
    fn is_still(dt: Tick) -> bool {
        dt == 0
    }

    /// Clamps a move target on the clip's own track to the gap it sits in.
    fn clamp_same_track(&self, start: Tick) -> Tick {
        let latest = self.next_start.saturating_sub(self.length0);
        start.clamp(self.prev_end, latest.max(self.prev_end))
    }
}

impl App {
    fn arr_map(&self) -> ArrMap {
        let geom = self.arr_geom();
        let arr = &self.ui.arr;
        ArrMap {
            lanes: geom.lanes(),
            scroll_tick: arr.scroll_tick,
            ticks_per_col: arr.ticks_per_col(),
            row_top: arr.row_top,
            tracks: self.project.tracks.len(),
            snap: arr.snap_ticks(self.project.timing.time_signature),
        }
    }

    /// A left press on the Arrangement. A clip or a loop marker starts a
    /// drag; the other cells act at once.
    pub(crate) fn arr_press(&mut self, pointer: Pointer) -> Option<DragKind> {
        let geom = self.arr_geom();
        let view = self.arrangement_view();
        let target = hit_arr(&geom, &view, pointer)?;
        let map = self.arr_map();
        match target {
            Target::ArrCell { row, tick } => self.arr_set_cursor(row, tick),
            Target::ArrHeader { row } => self.arr_select_row(row),
            Target::ArrRuler { tick } => self.seek_to(tick),
            Target::ArrClip {
                row,
                id,
                part,
                tick,
            } => {
                self.arr_set_cursor_in_clip(row, (id, tick));
                let drag = self.clip_drag(map, (row, id), pointer)?;
                return Some(match part {
                    ClipPart::Body => DragKind::ClipMove(drag),
                    ClipPart::End => DragKind::ClipResize(drag),
                });
            }
            Target::ArrLoopMarker(end) => {
                let tick = map.tick_at(pointer.col);
                let (start, last) = view.loop_ticks?;
                return Some(DragKind::LoopMarker(LoopDrag {
                    map,
                    end,
                    tick,
                    press: pointer.into(),
                    edge0: match end {
                        LoopEnd::Start => start,
                        LoopEnd::End => last,
                    },
                }));
            }
            _ => {}
        }
        None
    }

    fn clip_drag(
        &self,
        map: ArrMap,
        (row, id): (usize, ClipId),
        pointer: Pointer,
    ) -> Option<ClipDrag> {
        let clips = &self.project.tracks.get(row)?.clips;
        let clip = clips.iter().find(|c| c.id == id)?;
        let others = || clips.iter().filter(|c| c.id != id);
        let prev_end = others()
            .filter(|c| c.start < clip.start)
            .map(|c| c.start + c.length)
            .max();
        let next_start = others()
            .filter(|c| c.start > clip.start)
            .map(|c| c.start)
            .min();
        Some(ClipDrag {
            map,
            id,
            row0: row,
            press: pointer.into(),
            start0: clip.start,
            length0: clip.length,
            cursor0: self.ui.arr.cursor_tick,
            prev_end: prev_end.unwrap_or(0),
            next_start: next_start.unwrap_or(Tick::MAX),
        })
    }

    /// The pointer's time offset from the press, in ticks.
    fn drag_dt(drag: &ClipDrag, pointer: Pointer) -> Tick {
        drag.map.time().moved(drag.press, pointer.into())
    }

    /// The clip follows the pointer: its start snaps to the grid, its track
    /// is the one under the pointer. A target that does not fit keeps the
    /// last valid position.
    pub(crate) fn clip_move_update(&mut self, drag: ClipDrag, pointer: Pointer) {
        let row = drag.map.track_at(pointer.row);
        let dt = Self::drag_dt(&drag, pointer);
        let start = if ClipDrag::is_still(dt) {
            drag.start0
        } else {
            snap_nearest(drag.start0 + dt, drag.map.snap).max(0)
        };
        let start = if row == drag.row0 {
            drag.clamp_same_track(start)
        } else {
            start
        };
        if self.clip_move_to(drag.id, row, start) {
            let cursor = drag.cursor0 + (start - drag.start0);
            self.arr_set_cursor_from(row, cursor, start);
        }
    }

    /// The clip's end follows the pointer: snapped, at least one snap, and
    /// not into the next clip.
    pub(crate) fn clip_resize_update(&mut self, drag: ClipDrag, pointer: Pointer) {
        let dt = Self::drag_dt(&drag, pointer);
        let length = if ClipDrag::is_still(dt) {
            drag.length0
        } else {
            let end = snap_nearest(drag.start0 + drag.length0 + dt, drag.map.snap);
            (end - drag.start0).max(drag.map.snap)
        };
        let gap = drag.next_start.saturating_sub(drag.start0);
        let length = length.min(gap);
        if self.clip_resize_to(drag.id, length) {
            // The cursor stays on the clip it resizes, like the keys' does.
            let last = (drag.start0 + length - drag.map.snap).max(drag.start0);
            self.arr_set_cursor_from(drag.row0, drag.cursor0.min(last), drag.start0);
        }
    }

    /// The marker follows the pointer column, as `[` and `]` at that cell
    /// would set the edge. For a pointer finer than a cell the edge moves as
    /// far as the pointer, to the nearest snap.
    pub(crate) fn loop_marker_update(&mut self, drag: LoopDrag, pointer: Pointer) {
        if pointer.within.is_some() {
            let dt = drag.map.time().moved(drag.press, pointer.into());
            if ClipDrag::is_still(dt) {
                self.loop_edge_back(drag.end, drag.edge0);
            } else {
                self.loop_edge_to(drag.end, snap_nearest(drag.edge0 + dt, drag.map.snap));
            }
            return;
        }
        let first = drag.map.tick_at(pointer.col);
        let tick = match drag.end {
            LoopEnd::Start => first,
            LoopEnd::End => first + drag.map.ticks_per_col - 1,
        };
        self.loop_marker_to(drag.end, tick);
    }

    /// A click on a loop marker without movement: seek there, like `g`.
    pub(crate) fn loop_marker_click(&mut self, drag: &LoopDrag) {
        self.seek_to(drag.tick);
    }

    // ---- absolute setters (shared with nothing else yet) -----------------

    /// Puts the cursor on `tick` (floored to the snap) of track `row`,
    /// without scrolling: the cell was just seen on screen.
    pub(crate) fn arr_set_cursor(&mut self, row: usize, tick: Tick) {
        let Some(track) = self.project.tracks.get(row) else {
            return;
        };
        let snap = self.ui.arr.snap_ticks(self.project.timing.time_signature);
        let last = snap_floor(crate::arrangement::MAX_CURSOR_BARS * self.bar_ticks(), snap);
        self.ui.track = Some(track.id);
        self.ui.arr.row = row;
        self.ui.arr.cursor_tick = snap_floor(tick, snap).clamp(0, last);
    }

    /// Like `arr_set_cursor`, but never before `clip_start`: flooring to the
    /// snap could otherwise put the cursor in the neighbouring clip (or a
    /// gap) and make the keys act on another clip.
    fn arr_set_cursor_from(&mut self, row: usize, tick: Tick, clip_start: Tick) {
        self.arr_set_cursor(row, tick);
        self.ui.arr.cursor_tick = self.ui.arr.cursor_tick.max(clip_start);
    }

    /// A press on a clip: the cursor goes to the snap floor of `tick`, kept
    /// inside that clip.
    fn arr_set_cursor_in_clip(&mut self, row: usize, (id, tick): (ClipId, Tick)) {
        let start = self
            .project
            .tracks
            .get(row)
            .and_then(|t| t.clips.iter().find(|c| c.id == id))
            .map_or(0, |c| c.start);
        self.arr_set_cursor_from(row, tick, start);
    }

    fn arr_select_row(&mut self, row: usize) {
        let tick = self.ui.arr.cursor_tick;
        self.arr_set_cursor(row, tick);
    }

    /// Seeks the playhead to `tick` floored to the snap, and puts the cursor
    /// there: a click on the ruler is `g` at that tick.
    pub(crate) fn seek_to(&mut self, tick: Tick) {
        let row = self.ui.arr.row;
        self.arr_set_cursor(row, tick);
        self.seek_to_cursor();
    }
}
