//! Hit-test of the Arrangement's automation panel: a pure function of the
//! geometry, the view model the screen draws from and one absolute cell.

use project::timing::Tick;

use crate::geom_arr::ArrGeom;
use crate::hit::Target;
use crate::view_arr::ArrangementView;

/// How many columns beside a point still count as on it.
const POINT_REACH: u16 = 1;

/// What the absolute cell `(col, row)` is over, or `None` outside the lane
/// names and the graph of an open panel.
#[must_use]
pub fn hit_auto(geom: &ArrGeom, view: &ArrangementView, cell: (u16, u16)) -> Option<Target> {
    let (col, row) = cell;
    let panel = geom.automation()?;
    let auto = view.automation.as_ref()?;
    if let Some((_, line)) = panel.lanes().rel(col, row) {
        let lane = auto.lanes.get(usize::from(line))?;
        return Some(Target::AutoLane { index: lane.index });
    }
    let graph = panel.graph().rel(col, row);
    let (col, row) = graph.filter(|(col, _)| *col < view.cols)?;
    // Of the points in one cell the last is the one that is drawn.
    let point = auto
        .points
        .iter()
        .rev()
        .filter(|p| p.row == row && p.col.abs_diff(col) <= POINT_REACH)
        .min_by_key(|p| (p.col.abs_diff(col), p.col));
    Some(match point {
        Some(point) => Target::AutoPoint { tick: point.tick },
        None => Target::AutoGraph {
            tick: view.scroll_tick + Tick::from(col) * view.ticks_per_col,
            row,
        },
    })
}
