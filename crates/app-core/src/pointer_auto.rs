//! Pointer gestures of the automation panel: a press on the graph places the
//! cursor, a double click adds a point, a right click deletes one, a press on
//! a lane name selects the lane and a point follows a drag.
//!
//! As on the clips, a drag's targets are absolute: computed from the press,
//! the pointer and what was on screen at the press.

use project::automation::AutoPoint;
use project::ids::TrackId;
use project::timing::{Tick, snap_floor, snap_nearest};

use crate::app::App;
use crate::arrangement::MAX_CURSOR_BARS;
use crate::auto_state::AutoPanel;
use crate::auto_view::Axis;
use crate::drag::DragKind;
use crate::geom::CellRect;
use crate::hit::Target;
use crate::hit_auto::hit_auto;
use crate::pointer::{Button, Pointer};

/// A point drag, frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PointDrag {
    press: Pointer,
    /// The graph, in absolute cells.
    graph: CellRect,
    axis: Axis,
    ticks_per_col: Tick,
    snap: Tick,
    /// The track and where the lane is among its lanes.
    lane: (TrackId, usize),
    index: usize,
    /// The point as it was.
    point: AutoPoint,
    /// The first and last tick it can move to.
    bounds: (Tick, Tick),
}

impl PointDrag {
    /// The tick of the dragged point with the pointer in screen column `col`,
    /// clamped to the graph.
    fn tick_at(&self, col: u16) -> Tick {
        let last = self.graph.x + self.graph.w.saturating_sub(1);
        let col = col.clamp(self.graph.x, last);
        let dt = (Tick::from(col) - Tick::from(self.press.col)) * self.ticks_per_col;
        if dt == 0 {
            return self.point.tick;
        }
        let (low, high) = self.bounds;
        snap_nearest(self.point.tick + dt, self.snap).clamp(low, high)
    }
}

impl App {
    /// A press on the graph or the lane names. Only a left press on a point
    /// starts a drag; the others act at once.
    pub(crate) fn auto_mouse_press(
        &mut self,
        pointer: Pointer,
        button: Button,
        double: bool,
    ) -> Option<DragKind> {
        let view = self.arrangement_view();
        let target = hit_auto(&self.arr_geom(), &view, (pointer.col, pointer.row))?;
        match (button, target) {
            (Button::Left, Target::AutoLane { index }) => self.auto_select_lane(index),
            (Button::Left, Target::AutoPoint { tick }) => {
                self.auto_focus_at(tick);
                return self.auto_point_drag(pointer).map(DragKind::AutoPoint);
            }
            (Button::Left, Target::AutoGraph { tick, row }) => {
                self.auto_focus_at(snap_floor(tick, self.auto_snap().ticks));
                if double {
                    self.auto_add_in_row(row);
                }
            }
            (Button::Right, Target::AutoPoint { tick }) => {
                self.auto_focus_at(tick);
                self.auto_delete_point();
            }
            _ => {}
        }
        None
    }

    /// Gives the panel the keys with the cursor on `tick`, without scrolling:
    /// the cell was just seen on screen.
    fn auto_focus_at(&mut self, tick: Tick) {
        self.ui.auto.panel = AutoPanel::Focused;
        let last = MAX_CURSOR_BARS * self.bar_ticks();
        self.ui.arr.cursor_tick = tick.clamp(0, last);
    }

    /// Selects the lane at `index`, as `{` and `}` do.
    fn auto_select_lane(&mut self, index: usize) {
        self.ui.auto.panel = AutoPanel::Focused;
        let found = self.auto_track().and_then(|track| {
            let (target, _) = track.lanes().nth(index)?;
            Some((track.id, target))
        });
        if found.is_some() {
            self.ui.auto.selected = found;
        }
    }

    /// The double click: a point at the cursor with the value of graph row
    /// `row`.
    fn auto_add_in_row(&mut self, row: u16) {
        let lane = self
            .auto_track()
            .and_then(|track| self.shown_lane(track))
            .map(|(target, _)| target);
        let value = lane
            .zip(self.auto_axis())
            .map(|(target, axis)| axis.value_at(row, &target));
        if let Some(value) = value {
            self.auto_add_valued(value);
        }
    }

    /// The drag of the point at the cursor.
    fn auto_point_drag(&self, press: Pointer) -> Option<PointDrag> {
        let track = self.auto_track()?;
        let (_, lane) = self.shown_lane(track)?;
        let tick = self.ui.arr.cursor_tick;
        let index = lane.points.binary_search_by_key(&tick, |p| p.tick).ok()?;
        Some(PointDrag {
            press,
            graph: self.arr_geom().automation()?.graph(),
            axis: self.auto_axis()?,
            ticks_per_col: self.ui.arr.ticks_per_col(),
            snap: self.auto_snap().ticks,
            lane: (track.id, self.selected_lane(track)),
            index,
            point: lane.points[index],
            bounds: self.auto_point_bounds(&lane.points, index),
        })
    }

    /// The point follows the pointer: the time snaps to the panel's grid and
    /// stays between its neighbours, the value is that of the pointer's row.
    /// In the column or row of the press it keeps its own, exactly.
    pub(crate) fn auto_point_update(&mut self, drag: PointDrag, pointer: Pointer) {
        let point = AutoPoint {
            tick: drag.tick_at(pointer.col),
            value: self.dragged_value(&drag, pointer.row),
            hold: drag.point.hold,
        };
        if self.auto_replace_point(drag.lane, drag.index, point) {
            self.ui.arr.cursor_tick = point.tick;
        }
    }

    /// The value of the dragged point with the pointer on screen row `row`,
    /// clamped to the graph.
    fn dragged_value(&self, drag: &PointDrag, row: u16) -> f32 {
        if row == drag.press.row {
            return drag.point.value;
        }
        let graph = drag.graph;
        let last = graph.y + graph.h.saturating_sub(1);
        let row = row.clamp(graph.y, last) - graph.y;
        let shown = self.auto_track().and_then(|track| self.shown_lane(track));
        shown.map_or(drag.point.value, |(target, _)| {
            drag.axis.value_at(row, &target)
        })
    }
}
