//! The automation panel's view model: the lane names, the title and the graph
//! in the clips' columns. No glyphs.

use project::automation::{AutoParam, LaneTarget, TrackParam, compile_lane, drives_a_parameter};
use project::compile::ScoreLane;
use project::model::Track;
use project::timing::Tick;

use crate::app::App;
use crate::auto_names::{cut, long_name, short_name};
use crate::auto_value::value_text;
use crate::geom_arr::HEADER_WIDTH;
use crate::view_roll::Columns;

/// Cells of a lane name: the header column less its marker and a blank.
const NAME_CELLS: usize = HEADER_WIDTH as usize - 2;
/// Dots of one graph cell, across and down.
const DOT_COLS: i64 = 2;
const DOT_ROWS: u16 = 4;
/// What stands in place of the graph of a track without lanes.
const EMPTY: &str = "No automation on this track.";

/// One line of the lane list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoLaneView {
    pub name: String,
    pub selected: bool,
    /// Muted, or it drives nothing now.
    pub dim: bool,
}

/// A point of the shown lane.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoPointView {
    pub col: u16,
    pub row: u16,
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
    pub empty: Option<&'static str>,
    /// The line, one dot row for each of the two dot columns of every graph
    /// column, counted from the top (four to a cell row).
    pub line: Vec<u16>,
    pub points: Vec<AutoPointView>,
    /// The graph of a lane that is muted or drives nothing.
    pub dim: bool,
}

/// The vertical axis of one lane's graph.
#[derive(Debug, Clone, Copy)]
struct Axis {
    param: AutoParam,
    /// Cell rows of the graph.
    rows: u16,
}

impl Axis {
    /// How far down from the top a stored value lies, 0..=1.
    fn depth(self, value: f32) -> f32 {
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

/// The points of `lane` in the window.
fn points(lane: &ScoreLane, axis: Axis, columns: Columns) -> Vec<AutoPointView> {
    let shown = columns.shown();
    let first = lane.points.partition_point(|p| p.tick < shown.start);
    lane.points[first..]
        .iter()
        .take_while(|p| p.tick < shown.end)
        .map(|p| AutoPointView {
            col: columns.col(p.tick),
            row: axis.row(p.value),
            held: p.hold,
        })
        .collect()
}

/// Why the lane of `target` does nothing.
fn inert_reason(target: &LaneTarget) -> &'static str {
    match target {
        LaneTarget::Track(TrackParam::Send(_)) => "no such send",
        LaneTarget::Track(TrackParam::Sound { .. }) => "not in this sound",
        LaneTarget::Track(TrackParam::Strip(_)) | LaneTarget::Insert { .. } => "no such parameter",
    }
}

impl App {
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
            empty: Some(EMPTY),
            line: Vec::new(),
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
            view.points = points(&curve, axis, columns);
        }
        Some(view)
    }

    /// The names of the lanes in `rows` rows, scrolled the least that shows
    /// the selected one.
    fn lane_list(&self, track: &Track, rows: u16) -> Vec<AutoLaneView> {
        let selected = self.selected_lane(track);
        let rows = usize::from(rows);
        track
            .lanes()
            .enumerate()
            .skip((selected + 1).saturating_sub(rows))
            .take(rows)
            .map(|(at, (target, lane))| AutoLaneView {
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
            rest.push_str(inert_reason(target));
        }
        let taken = "Automation  ".len() + rest.chars().count() + 4;
        let name = long_name(&self.project, track, target);
        let name = cut(&name, width.saturating_sub(taken));
        format!("Automation  {name}{rest}")
    }
}
