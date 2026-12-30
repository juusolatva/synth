//! The automation panel's view model: the lane names, the title and the graph
//! in the clips' columns. No glyphs.

use project::automation::{
    AutoParam, LaneTarget, TrackParam, compile_lane, drives_a_parameter, rate_is_synced,
};
use project::compile::ScoreLane;
use project::model::Track;
use project::timing::Tick;

use crate::app::App;
use crate::auto_edit::NO_LANE;
use crate::auto_names::{cut, long_name, short_name};
use crate::auto_value::{as_stored, value_text};
use crate::geom_arr::HEADER_WIDTH;
use crate::spot::UNITS;
use crate::view_roll::Columns;

/// Cells of a lane name: the header column less its marker and a blank.
const NAME_CELLS: usize = HEADER_WIDTH as usize - 2;
/// Dots of one graph cell, across and down.
const DOT_COLS: i64 = 2;
const DOT_ROWS: u16 = 4;

/// Heights of [`AutomationView::fine_line`] in one graph column.
pub const LINE_STEPS: u16 = 8;

/// One line of the lane list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoLaneView {
    /// Where the lane is among the lanes of the track.
    pub index: usize,
    pub name: String,
    pub selected: bool,
    /// Muted, or it drives nothing now.
    pub dim: bool,
}

/// A point of the shown lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoPointView {
    pub tick: Tick,
    pub col: u16,
    pub row: u16,
    /// How far below the top of the graph it is, in 1/256 of a row, for a
    /// frontend finer than a cell.
    pub down: u16,
    /// Its value stays until the next point.
    pub held: bool,
}

/// The automation panel of the cursor's track.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutomationView {
    pub focused: bool,
    /// The lane names in view, the selected one among them.
    pub lanes: Vec<AutoLaneView>,
    /// `Automation  <name>  <value>  <min> .. <max>  snap 1/16`, cut to the
    /// panel's width.
    pub title: String,
    /// The text in place of a graph.
    pub empty: Option<String>,
    /// The line, one dot row for each of the two dot columns of every graph
    /// column, counted from the top (four to a cell row).
    pub line: Vec<u16>,
    /// The same line for a frontend finer than a cell: [`LINE_STEPS`] heights
    /// for each graph column, at its left edge and on, in 1/256 of a row from
    /// the top.
    pub fine_line: Vec<u16>,
    pub points: Vec<AutoPointView>,
    /// The graph of a lane that is muted or drives nothing.
    pub dim: bool,
}

/// The vertical axis of one lane's graph.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Axis {
    param: AutoParam,
    /// Cell rows of the graph.
    rows: u16,
}

impl Axis {
    /// The value a cell row stands for, in the lane of `target`: the top row
    /// is the maximum, the bottom one the minimum and the one nearest to the
    /// default the default itself. [`Axis::row`] gives the row back.
    pub(crate) fn value_at(self, row: u16, target: &LaneTarget) -> f32 {
        let last = self.rows.saturating_sub(1);
        if row == 0 {
            return self.param.max;
        }
        if row >= last {
            return self.param.min;
        }
        if row == self.row(self.param.default) {
            return self.param.default;
        }
        let low = self.param.to_pos(self.param.min);
        let high = self.param.to_pos(self.param.max);
        let pos = high - f32::from(row) / f32::from(last) * (high - low);
        as_stored(target, self.param.from_pos(pos))
    }

    /// The value a share of the way down from the top stands for: the ends
    /// exactly.
    pub(crate) fn value_at_depth(self, depth: f32, target: &LaneTarget) -> f32 {
        if depth <= 0.0 {
            return self.param.max;
        }
        if depth >= 1.0 {
            return self.param.min;
        }
        let low = self.param.to_pos(self.param.min);
        let high = self.param.to_pos(self.param.max);
        as_stored(target, self.param.from_pos(high - depth * (high - low)))
    }

    /// The heights of the top and of the bottom of the scale, the middles of
    /// the first and the last row, in units from the top of the graph.
    pub(crate) fn ends(self) -> (i64, i64) {
        let rows = i64::from(self.rows.saturating_sub(1));
        (UNITS / 2, UNITS / 2 + rows * UNITS)
    }

    /// The height of a value in units from the top of the graph.
    fn down(self, value: f32) -> u16 {
        let (top, bottom) = self.ends();
        (top as f32 + self.depth(value) * (bottom - top) as f32).round() as u16
    }

    /// How far down from the top a stored value lies, 0..=1.
    pub(crate) fn depth(self, value: f32) -> f32 {
        let low = self.param.to_pos(self.param.min);
        let high = self.param.to_pos(self.param.max);
        let span = (high - low).max(f32::MIN_POSITIVE);
        ((high - self.param.to_pos(value)) / span).clamp(0.0, 1.0)
    }

    /// The cell row of a value: the top one is the maximum, the bottom one the
    /// minimum.
    fn row(self, value: f32) -> u16 {
        (self.depth(value) * f32::from(self.rows.saturating_sub(1))).round() as u16
    }

    /// The dot row of a value, through the middle of its cell row.
    fn dot(self, value: f32) -> u16 {
        let dots = self.rows.saturating_sub(1) * DOT_ROWS;
        (self.depth(value) * f32::from(dots) + 1.5).round() as u16
    }
}

/// The dot rows of `lane` over the columns.
fn line(lane: &ScoreLane, axis: Axis, columns: Columns) -> Vec<u16> {
    (0..i64::from(columns.cols) * DOT_COLS)
        .map(|dot| {
            let tick = columns.scroll_tick + dot * columns.ticks_per_col / DOT_COLS;
            axis.dot(lane.stored_at(tick as f64))
        })
        .collect()
}

/// The heights of `lane` over the columns, [`LINE_STEPS`] to a column.
fn fine_line(lane: &ScoreLane, axis: Axis, columns: Columns) -> Vec<u16> {
    let steps = i64::from(LINE_STEPS);
    (0..i64::from(columns.cols) * steps)
        .map(|step| {
            let ticks = step as f64 * columns.ticks_per_col as f64 / steps as f64;
            axis.down(lane.stored_at(columns.scroll_tick as f64 + ticks))
        })
        .collect()
}

/// The points of `lane` in the window.
fn points(lane: &ScoreLane, axis: Axis, columns: Columns) -> Vec<AutoPointView> {
    let shown = columns.shown();
    let first = lane.points.partition_point(|p| p.tick < shown.start);
    lane.points[first..]
        .iter()
        .take_while(|p| p.tick < shown.end)
        .map(|p| AutoPointView {
            tick: p.tick,
            col: columns.col(p.tick),
            row: axis.row(p.value),
            down: axis.down(p.value),
            held: p.hold,
        })
        .collect()
}

/// Why the lane of `target` on `track` does nothing.
fn inert_reason(track: &Track, target: &LaneTarget) -> &'static str {
    match target {
        LaneTarget::Insert { index, key }
            if key == "rate_hz" && track.strip.inserts.get(*index).is_some_and(rate_is_synced) =>
        {
            "synced, rate unused"
        }
        LaneTarget::Track(TrackParam::Send(_)) => "no such send",
        LaneTarget::Track(TrackParam::Sound { .. }) => "not in this sound",
        LaneTarget::Track(TrackParam::Strip(_)) | LaneTarget::Insert { .. } => "no such parameter",
    }
}

impl App {
    /// The axis of the shown lane, if it has a range to draw it in.
    pub(crate) fn auto_axis(&self) -> Option<Axis> {
        let track = self.auto_track()?;
        let (target, _) = self.shown_lane(track)?;
        let param = compile_lane(&self.project, track, &target)?.param;
        let rows = self.arr_geom().automation()?.rows();
        Some(Axis { param, rows })
    }

    /// The open panel over `columns`, the clips' own.
    pub(crate) fn automation_view(&self, columns: Columns) -> Option<AutomationView> {
        if !self.auto_open() {
            return None;
        }
        let geom = self.arr_geom();
        let panel = geom.automation()?;
        let width = usize::from(geom.inner().w);
        let mut view = AutomationView {
            focused: self.auto_focused(),
            lanes: Vec::new(),
            title: self.auto_title(None, width),
            // Only the keys' owner says which key makes a lane.
            empty: Some(if self.auto_focused() {
                self.no_lane_text()
            } else {
                NO_LANE.to_owned()
            }),
            line: Vec::new(),
            fine_line: Vec::new(),
            points: Vec::new(),
            dim: false,
        };
        let Some(track) = self.auto_track() else {
            return Some(view);
        };
        let Some((target, lane)) = self.shown_lane(track) else {
            return Some(view);
        };
        view.empty = None;
        view.lanes = self.lane_list(track, panel.rows());
        view.title = match self.auto_entry_text() {
            // Typed entry takes the title's place.
            Some(text) => cut(&format!("Automation  {text}_"), width.saturating_sub(4)),
            None => self.auto_title(Some((track, &target)), width),
        };
        view.dim = lane.muted || !drives_a_parameter(&self.project, track, &target);
        // A lane of an unknown effect parameter has no range to draw it in.
        if let Some(curve) = compile_lane(&self.project, track, &target) {
            let axis = Axis {
                param: curve.param,
                rows: panel.rows(),
            };
            view.line = line(&curve, axis, columns);
            view.fine_line = fine_line(&curve, axis, columns);
            view.points = points(&curve, axis, columns);
        }
        Some(view)
    }

    /// The lane in the top row of a list of `rows` rows: the one kept from
    /// the last pick, moved as little as shows the selected lane and leaves no
    /// row empty.
    pub(crate) fn lane_list_top(&self, track: &Track, rows: u16) -> usize {
        let selected = self.selected_lane(track);
        let rows = usize::from(rows);
        let kept = self.ui.auto.list_top.filter(|(id, _)| *id == track.id);
        let full = track.lane_count().saturating_sub(rows);
        let top = kept.map_or(0, |(_, top)| top).min(full);
        top.max((selected + 1).saturating_sub(rows)).min(selected)
    }

    /// The names of the lanes in `rows` rows, the selected one among them.
    fn lane_list(&self, track: &Track, rows: u16) -> Vec<AutoLaneView> {
        let selected = self.selected_lane(track);
        track
            .lanes()
            .enumerate()
            .skip(self.lane_list_top(track, rows))
            .take(usize::from(rows))
            .map(|(at, (target, lane))| AutoLaneView {
                index: at,
                name: short_name(&self.project, track, (&target, NAME_CELLS)),
                selected: at == selected,
                dim: lane.muted || !drives_a_parameter(&self.project, track, &target),
            })
            .collect()
    }

    /// The title over the panel; only the name is cut when it is too long for
    /// `width` cells with a blank and a line cell at each side.
    fn auto_title(&self, shown: Option<(&Track, &LaneTarget)>, width: usize) -> String {
        let snap = format!("  snap {}", self.auto_snap().label);
        let Some((track, target)) = shown else {
            return format!("Automation{snap}");
        };
        let mut rest = String::new();
        let curve = compile_lane(&self.project, track, target);
        if let Some(curve) = &curve {
            let text = |value| value_text(track, target, value);
            let cursor: Tick = self.ui.arr.cursor_tick;
            rest = format!(
                "  {}  {} .. {}",
                text(curve.stored_at(cursor as f64)),
                text(curve.param.min),
                text(curve.param.max)
            );
        }
        rest.push_str(&snap);
        if track.lane(target).is_some_and(|lane| lane.muted) {
            rest.push_str("  off");
        }
        if !drives_a_parameter(&self.project, track, target) {
            rest.push_str("  ");
            rest.push_str(inert_reason(track, target));
        }
        let taken = "Automation  ".len() + rest.chars().count() + 4;
        let name = long_name(&self.project, track, target);
        let name = cut(&name, width.saturating_sub(taken));
        format!("Automation  {name}{rest}")
    }
}

#[cfg(test)]
mod tests {
    use project::automation::Curve;
    use project::automation::{BYPASS_KEY, param_info};
    use project::dirty::StripParam;
    use project::effect_param::param_descs;
    use project::patch_param::PATCH_PARAMS;

    use super::*;
    use crate::mixer_inserts::INSERT_KINDS;

    /// The graph's rows at the fewest and the most.
    const MIN_ROWS: u16 = 6;
    const MAX_ROWS: u16 = 12;

    /// Every parameter that can be automated, with its range.
    fn parameters() -> Vec<(LaneTarget, AutoParam)> {
        let strip = [StripParam::TrimDb, StripParam::FaderDb, StripParam::Pan]
            .map(|p| LaneTarget::Track(TrackParam::Strip(p)));
        let sound = PATCH_PARAMS.iter().map(|d| {
            let (pad, param) = (None, d.id);
            LaneTarget::Track(TrackParam::Sound { pad, param })
        });
        let own = strip
            .into_iter()
            .chain(sound)
            .filter_map(|target| param_info(&target, None).map(|info| (target, info)));
        let effects = INSERT_KINDS.into_iter().flat_map(|kind| {
            let keys = param_descs(kind).iter().map(|d| d.key);
            keys.chain([BYPASS_KEY]).filter_map(move |key| {
                let key = key.to_owned();
                let target = LaneTarget::Insert { index: 0, key };
                param_info(&target, Some(kind)).map(|info| (target, info))
            })
        });
        own.chain(effects).collect()
    }

    /// The ends of the graph and the row of the default give those exactly.
    fn check_marked_rows(axis: Axis, target: &LaneTarget) {
        let (param, rows) = (axis.param, axis.rows);
        assert_eq!(axis.value_at(0, target), param.max, "{target:?}");
        let bottom = axis.value_at(rows - 1, target);
        assert_eq!(bottom, param.min, "{target:?}");
        let at = axis.row(param.default);
        if at > 0 && at < rows - 1 {
            let value = axis.value_at(at, target);
            assert_eq!(value, param.default, "{target:?} {rows}");
        }
    }

    /// The value of `row` is drawn in a row that gives it again.
    fn check_round_trip(axis: Axis, target: &LaneTarget, row: u16) {
        let value = axis.value_at(row, target);
        let drawn = axis.row(value);
        let back = axis.value_at(drawn, target);
        assert_eq!(back, value, "{target:?} row {row} of {}", axis.rows);
        // Off and the floor above it share the lowest rows.
        let low = matches!(axis.param.curve, Curve::LogOrOff { .. });
        let free = low || axis.param.stepped;
        assert!(free || drawn == row, "{target:?} {row} {drawn}");
    }

    #[test]
    fn a_row_gives_a_value_that_is_drawn_back_in_it() {
        let parameters = parameters();
        assert!(parameters.len() > 60, "{}", parameters.len());
        for (target, param) in parameters {
            for rows in MIN_ROWS..=MAX_ROWS {
                let axis = Axis { param, rows };
                check_marked_rows(axis, &target);
                for row in 0..rows {
                    check_round_trip(axis, &target, row);
                }
            }
        }
    }
}
