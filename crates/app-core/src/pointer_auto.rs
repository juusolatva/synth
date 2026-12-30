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
use crate::spot::{Slide, Spot, TimeCols, UNITS};

/// A point drag, frozen at the press.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PointDrag {
    press: Pointer,
    /// The graph, in absolute cells.
    graph: CellRect,
    time: TimeCols,
    axis: Axis,
    /// The value, for a pointer finer than a cell.
    slide: Option<Slide>,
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
    /// The tick of the dragged point for the pointer, clamped to the graph.
    fn tick_at(&self, pointer: Pointer) -> Tick {
        let dt = self.time.moved(self.press.into(), pointer.into());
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
        let target = hit_auto(&self.arr_geom(), &view, pointer)?;
        match (button, target) {
            (Button::Left, Target::AutoLane { index }) => self.auto_select_lane(index),
            (Button::Left, Target::AutoPoint { tick }) => {
                self.auto_focus_at(tick);
                return self.auto_point_drag(pointer).map(DragKind::AutoPoint);
            }
            (Button::Left, Target::AutoGraph { tick, row }) => {
                self.auto_focus_at(snap_floor(tick, self.auto_snap().ticks));
                if double {
                    self.auto_add_in_row(row, pointer);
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
        self.auto_pick_lane(found);
    }

    /// The double click: a point at the cursor with the value of the pointer's
    /// height, or of graph row `row` if that is all there is.
    fn auto_add_in_row(&mut self, row: u16, pointer: Pointer) {
        let graph = self.arr_geom().automation().map(|panel| panel.graph());
        let height = graph.zip(Spot::from(pointer).y());
        let down = height.map(|(graph, y)| y - i64::from(graph.y) * UNITS);
        let lane = self
            .auto_track()
            .and_then(|track| self.shown_lane(track))
            .map(|(target, _)| target);
        let value = lane.zip(self.auto_axis()).map(|(target, axis)| match down {
            Some(down) => {
                let (top, bottom) = axis.ends();
                let depth = (down - top) as f32 / (bottom - top).max(1) as f32;
                axis.value_at_depth(depth, &target)
            }
            None => axis.value_at(row, &target),
        });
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
        let graph = self.arr_geom().automation()?.graph();
        let axis = self.auto_axis()?;
        let slide = Spot::from(press).y().map(|y| {
            let y0 = i64::from(graph.y) * UNITS;
            let (top, bottom) = axis.ends();
            let fill = 1.0 - axis.depth(lane.points[index].value);
            Slide::holding((y0 + bottom, y0 + top), y, fill)
        });
        Some(PointDrag {
            press,
            graph,
            time: TimeCols {
                cells: graph,
                ticks_per_col: self.ui.arr.ticks_per_col(),
            },
            axis,
            slide,
            snap: self.auto_snap().ticks,
            lane: (track.id, self.selected_lane(track)),
            index,
            point: lane.points[index],
            bounds: self.auto_point_bounds(&lane.points, index),
        })
    }

    /// The point follows the pointer: the time snaps to the panel's grid and
    /// stays between its neighbours, the value is that of the pointer's row.
    /// In the column or row of the press it keeps its own, exactly. For a
    /// pointer finer than a cell the value slides with it instead.
    pub(crate) fn auto_point_update(&mut self, drag: PointDrag, pointer: Pointer) {
        let point = AutoPoint {
            tick: drag.tick_at(pointer),
            value: self.dragged_value(&drag, pointer),
            hold: drag.point.hold,
        };
        if self.auto_replace_point(drag.lane, drag.index, point) {
            self.ui.arr.cursor_tick = point.tick;
        }
    }

    /// The value of the dragged point for the pointer, clamped to the graph.
    fn dragged_value(&self, drag: &PointDrag, pointer: Pointer) -> f32 {
        let shown = self.auto_track().and_then(|track| self.shown_lane(track));
        let Some((target, _)) = shown else {
            return drag.point.value;
        };
        if let (Some(slide), Some(y)) = (drag.slide, Spot::from(pointer).y()) {
            let depth = slide.fill_at(y).map(|fill| 1.0 - fill);
            return depth.map_or(drag.point.value, |d| drag.axis.value_at_depth(d, &target));
        }
        let row = pointer.row;
        if row == drag.press.row {
            return drag.point.value;
        }
        let graph = drag.graph;
        let last = graph.y + graph.h.saturating_sub(1);
        drag.axis
            .value_at(row.clamp(graph.y, last) - graph.y, &target)
    }
}
