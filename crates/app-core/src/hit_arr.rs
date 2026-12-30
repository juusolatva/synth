//! Hit-test of the Arrangement screen: a pure function of the geometry, the
//! view model the screen draws from and one absolute cell.

use project::timing::Tick;

use crate::geom_arr::{ArrGeom, LaneCell};
use crate::hit::{ClipPart, LoopEnd, Target};
use crate::spot::{Extent, Spot, UNITS};
use crate::view_arr::{ArrangementView, ClipView};

/// The ruler columns of the loop's two markers, when they are on screen.
/// The start marker is the cell holding `loop.start`; the end marker is the
/// cell holding the loop's last tick (`end` is exclusive). When both are the
/// same cell the start marker wins and `end` is `None`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct LoopMarkers {
    pub start: Option<u16>,
    pub end: Option<u16>,
}

/// The loop markers of `view`; none without a loop.
#[must_use]
pub fn loop_marker_cols(view: &ArrangementView) -> LoopMarkers {
    let Some((first, last)) = view.loop_cols else {
        return LoopMarkers::default();
    };
    let on_screen = |col: i32| u16::try_from(col).ok().filter(|c| *c < view.cols);
    let start = on_screen(first);
    let end = on_screen(last - 1).filter(|c| Some(*c) != start);
    LoopMarkers { start, end }
}

/// The tick where window column `col` starts.
fn col_tick(view: &ArrangementView, col: u16) -> Tick {
    view.scroll_tick + Tick::from(col) * view.ticks_per_col
}

/// The columns a clip covers, as the renderer draws them.
fn clip_cols(clip: &ClipView) -> std::ops::Range<i32> {
    clip.start_eighths / 8..(clip.end_eighths + 7) / 8
}

/// The clip drawn at `col` (the later one where two share a column) and the
/// part of it there. Only a clip that ends inside the window and spans more
/// than one cell has a resize edge.
fn clip_at(clips: &[ClipView], col: u16) -> Option<(&ClipView, ClipPart)> {
    let col = i32::from(col);
    let clip = clips.iter().rev().find(|c| clip_cols(c).contains(&col))?;
    let cols = clip_cols(clip);
    let edge = col == cols.end - 1 && cols.len() > 1 && !clip.cut_right;
    Some((clip, if edge { ClipPart::End } else { ClipPart::Body }))
}

/// Where a clip is drawn, in units from the left edge of the lanes.
fn extent(clip: &ClipView) -> Extent {
    let units = |eighths: i32| i64::from(eighths) * UNITS / 8;
    Extent {
        from: units(clip.start_eighths),
        to: units(clip.end_eighths),
        has_end: !clip.cut_right,
    }
}

/// The clip drawn at `x`, else the one too narrow to aim at just before it, and
/// its part there.
fn clip_at_place(clips: &[ClipView], x: i64) -> Option<(&ClipView, ClipPart)> {
    let last = |hit: fn(Extent, i64) -> bool| clips.iter().rev().find(|c| hit(extent(c), x));
    let clip = last(Extent::holds).or_else(|| last(Extent::is_near))?;
    let is_end = extent(clip).is_end(x);
    Some((
        clip,
        if is_end {
            ClipPart::End
        } else {
            ClipPart::Body
        },
    ))
}

/// The marker drawn at `x`, in units from the left edge of the ruler, or a
/// little beside it.
fn marker_at(view: &ArrangementView, x: i64) -> Option<LoopEnd> {
    const BESIDE: i64 = UNITS / 4;
    let markers = loop_marker_units(view);
    let near = |m: &(i64, i64)| (m.0 - BESIDE..m.1 + BESIDE).contains(&x);
    // Where the two are close the nearer one.
    let far = |m: (i64, i64)| (m.0 + m.1 - 2 * x).abs();
    let [start, end] = markers.map(|m| m.filter(near).map(far));
    match (start, end) {
        (Some(start), Some(end)) if end < start => Some(LoopEnd::End),
        (Some(_), _) => Some(LoopEnd::Start),
        (None, Some(_)) => Some(LoopEnd::End),
        (None, None) => None,
    }
}

/// The loop's start and end markers for a frontend finer than a cell, in 1/256
/// of a column from the left edge of the ruler: each one lies inside the loop,
/// at its exact edge, cut at the window's. `None` for one that is out of it.
#[must_use]
pub fn loop_marker_units(view: &ArrangementView) -> [Option<(i64, i64)>; 2] {
    const WIDTH: i64 = UNITS * 3 / 4;
    let Some((start, end)) = view.loop_ticks else {
        return [None, None];
    };
    let units = |tick: Tick| (tick - view.scroll_tick) * UNITS / view.ticks_per_col.max(1);
    let (start, end) = (units(start), units(end));
    let width = WIDTH.min((end - start) / 2).max(1);
    let shown = i64::from(view.cols) * UNITS;
    let visible = |(from, to): (i64, i64)| {
        let (from, to) = (from.max(0), to.min(shown));
        (from < to).then_some((from, to))
    };
    [(start, start + width), (end - width, end)].map(visible)
}

fn ruler_target(view: &ArrangementView, col: u16, x: Option<i64>) -> Target {
    if let Some(x) = x {
        return match marker_at(view, x) {
            Some(end) => Target::ArrLoopMarker(end),
            None => Target::ArrRuler {
                tick: col_tick(view, col),
            },
        };
    }
    let markers = loop_marker_cols(view);
    if markers.start == Some(col) {
        Target::ArrLoopMarker(LoopEnd::Start)
    } else if markers.end == Some(col) {
        Target::ArrLoopMarker(LoopEnd::End)
    } else {
        Target::ArrRuler {
            tick: col_tick(view, col),
        }
    }
}

fn lane_target(view: &ArrangementView, lane: LaneCell, x: Option<i64>) -> Option<Target> {
    let row = view.tracks.get(usize::from(lane.track))?;
    let col = lane.col;
    let tick = col_tick(view, col);
    let found = match x {
        Some(x) => clip_at_place(&row.clips, x),
        None => clip_at(&row.clips, col),
    };
    Some(match found {
        Some((clip, part)) => Target::ArrClip {
            row: row.index,
            id: clip.id,
            part,
            tick,
        },
        None => Target::ArrCell {
            row: row.index,
            tick,
        },
    })
}

/// What the absolute cell or spot `at` is over, or `None` outside the
/// drawn header column, ruler and track rows.
#[must_use]
pub fn hit_arr(geom: &ArrGeom, view: &ArrangementView, at: impl Into<Spot>) -> Option<Target> {
    let at = at.into();
    let (col, row) = at.cell();
    let x = at.x().map(|x| x - i64::from(geom.lanes().x) * UNITS);
    if let Some(c) = geom.ruler_col(col, row).filter(|c| *c < view.cols) {
        return Some(ruler_target(view, c, x));
    }
    if let Some(track) = geom.header_track(col, row) {
        let shown = view.tracks.get(usize::from(track))?;
        return Some(Target::ArrHeader { row: shown.index });
    }
    let lane = geom.lane_cell(col, row).filter(|l| l.col < view.cols)?;
    lane_target(view, lane, x)
}
