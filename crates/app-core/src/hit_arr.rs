//! Hit-test of the Arrangement screen: a pure function of the geometry, the
//! view model the screen draws from and one absolute cell.

use project::timing::Tick;

use crate::geom_arr::ArrGeom;
use crate::hit::{ClipPart, LoopEnd, Target};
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

fn ruler_target(view: &ArrangementView, col: u16) -> Target {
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

fn lane_target(view: &ArrangementView, track: u16, col: u16) -> Option<Target> {
    let row = view.tracks.get(usize::from(track))?;
    let tick = col_tick(view, col);
    Some(match clip_at(&row.clips, col) {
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

/// What the absolute cell `(col, row)` is over, or `None` outside the
/// drawn header column, ruler and track rows.
#[must_use]
pub fn hit_arr(geom: &ArrGeom, view: &ArrangementView, cell: (u16, u16)) -> Option<Target> {
    let (col, row) = cell;
    if let Some(c) = geom.ruler_col(col, row).filter(|c| *c < view.cols) {
        return Some(ruler_target(view, c));
    }
    if let Some(track) = geom.header_track(col, row) {
        let shown = view.tracks.get(usize::from(track))?;
        return Some(Target::ArrHeader { row: shown.index });
    }
    let lane = geom.lane_cell(col, row).filter(|l| l.col < view.cols)?;
    lane_target(view, lane.track, lane.col)
}
