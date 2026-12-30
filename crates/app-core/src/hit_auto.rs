//! Hit-test of the Arrangement's automation panel: a pure function of the
//! geometry, the view model the screen draws from and one absolute cell.

use project::timing::Tick;

use crate::auto_view::{AutoPointView, AutomationView};
use crate::geom_arr::ArrGeom;
use crate::hit::Target;
use crate::spot::{Spot, UNITS};
use crate::view_arr::ArrangementView;

/// How many columns beside a point still count as on it.
const POINT_REACH: u16 = 1;
/// How far from the middle of a point a pointer finer than a cell still is on
/// it, across and down, in units.
const POINT_UNITS: (i64, i64) = (UNITS * 3 / 2, UNITS / 2);

/// The point nearest to the place `(x, y)` of the graph, if it is near.
fn point_at_place<'a>(
    auto: &'a AutomationView,
    view: &ArrangementView,
    (x, y): (i64, i64),
) -> Option<&'a AutoPointView> {
    let off = |p: &AutoPointView| {
        let at = (p.tick - view.scroll_tick) * UNITS / view.ticks_per_col.max(1);
        ((at - x).abs(), (i64::from(p.down) - y).abs())
    };
    let near = |p: &&AutoPointView| {
        let (across, down) = off(p);
        across <= POINT_UNITS.0 && down <= POINT_UNITS.1
    };
    let points = auto.points.iter().rev();
    points.filter(near).min_by_key(|p| off(p).0)
}

/// What the absolute cell or spot `at` is over, or `None` outside the lane
/// names and the graph of an open panel.
#[must_use]
pub fn hit_auto(geom: &ArrGeom, view: &ArrangementView, at: impl Into<Spot>) -> Option<Target> {
    let at = at.into();
    let (col, row) = at.cell();
    let panel = geom.automation()?;
    let auto = view.automation.as_ref()?;
    let corner = panel.graph();
    let place = at.x().zip(at.y()).map(|(x, y)| {
        let left = i64::from(corner.x) * UNITS;
        (x - left, y - i64::from(corner.y) * UNITS)
    });
    // The left half of a point at the edge of the graph is over the names.
    if let Some(place) = place.filter(|(x, _)| (-UNITS / 2..0).contains(x))
        && let Some(point) = point_at_place(auto, view, place)
    {
        return Some(Target::AutoPoint { tick: point.tick });
    }
    if let Some((_, line)) = panel.lanes().rel(col, row) {
        let lane = auto.lanes.get(usize::from(line))?;
        return Some(Target::AutoLane { index: lane.index });
    }
    let graph = panel.graph().rel(col, row);
    let (col, row) = graph.filter(|(col, _)| *col < view.cols)?;
    let point = match place {
        Some(place) => point_at_place(auto, view, place),
        // Of the points in one cell the last is the one that is drawn.
        None => auto
            .points
            .iter()
            .rev()
            .filter(|p| p.row == row && p.col.abs_diff(col) <= POINT_REACH)
            .min_by_key(|p| (p.col.abs_diff(col), p.col)),
    };
    Some(match point {
        Some(point) => Target::AutoPoint { tick: point.tick },
        None => Target::AutoGraph {
            tick: view.scroll_tick + Tick::from(col) * view.ticks_per_col,
            row,
        },
    })
}
