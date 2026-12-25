//! Editing the lane the automation panel shows: its points and the lane
//! itself. Every change is one `SetLane`.

use std::hash::{DefaultHasher, Hash, Hasher};

use project::automation::{AutoLane, AutoPoint, LaneTarget, TrackParam, compile_lane};
use project::dirty::StripParam;
use project::edit::Edit;
use project::ids::TrackId;
use project::model::Track;
use project::timing::{Tick, snap_floor};
use project::validate::MAX_TICK;

use crate::action::Action;
use crate::app::App;
use crate::arrangement::MAX_CURSOR_BARS;
use crate::auto_names::long_name;
use crate::auto_state::{Moved, PointAt};
use crate::auto_value::{Knob, knob_row, value_text};
use crate::channel_page::PAN_PROMPT;
use crate::coalesce::{auto_move_key, auto_value_key};
use crate::param_list::{EntryTarget, ParamRow, StepSize, prompt};

/// What the panel and the status line say of a track without lanes.
pub(crate) const NO_LANE: &str = "No automation on this track.";
const NO_POINT: &str = "No point here";
const POINT_HERE: &str = "There is a point here already";
const NO_PARAM: &str = "The effect has no such parameter";

/// The lane the panel shows and the cursor on it.
struct AtCursor {
    at: PointAt,
    lane: AutoLane,
    /// What the parameter is called.
    name: String,
}

impl AtCursor {
    /// The index of the point at the cursor's tick exactly.
    fn point(&self) -> Option<usize> {
        let points = &self.lane.points;
        points.binary_search_by_key(&self.at.tick, |p| p.tick).ok()
    }
}

/// One change of the shown lane.
struct Change {
    label: String,
    /// `None` removes the lane.
    lane: Option<AutoLane>,
    /// The coalesce key.
    key: Option<u64>,
}

/// Names a point for a coalesce key.
fn point_hash(at: &PointAt) -> u64 {
    let mut hasher = DefaultHasher::new();
    (at.track, &at.target, at.tick).hash(&mut hasher);
    hasher.finish()
}

impl App {
    /// The panel's actions that change something.
    pub(crate) fn auto_edit_action(&mut self, action: Action) {
        match action {
            Action::AutoUp => self.auto_step_value(StepSize::Coarse, 1.0),
            Action::AutoDown => self.auto_step_value(StepSize::Coarse, -1.0),
            Action::AutoFineUp => self.auto_step_value(StepSize::Fine, 1.0),
            Action::AutoFineDown => self.auto_step_value(StepSize::Fine, -1.0),
            Action::AutoType => self.auto_type(),
            Action::AutoAdd => self.auto_add_point(),
            Action::AutoDelete => self.auto_delete_point(),
            Action::AutoMoveEarlier => self.auto_move_point(-1),
            Action::AutoMoveLater => self.auto_move_point(1),
            Action::AutoHold => self.auto_toggle_hold(),
            Action::AutoPick => self.auto_open_picker(),
            Action::AutoMute => self.auto_toggle_mute(),
            Action::AutoRemoveLane => self.auto_remove_lane(),
            _ => {}
        }
    }

    /// The shown lane and the cursor, or why there is none.
    fn at_cursor(&mut self) -> Option<AtCursor> {
        let found = self.auto_track().and_then(|track| {
            let (target, lane) = self.shown_lane(track)?;
            let name = long_name(&self.project, track, &target);
            let at = PointAt {
                track: track.id,
                target,
                tick: self.ui.arr.cursor_tick,
            };
            Some(AtCursor {
                at,
                lane: lane.clone(),
                name,
            })
        });
        if found.is_none() {
            self.set_status(self.no_lane_text());
        }
        found
    }

    /// [`NO_LANE`], and the key that makes one now: the letters play in piano
    /// mode.
    pub(crate) fn no_lane_text(&self) -> String {
        match self.chord_of(Action::AutoPick) {
            Some(chord) => format!("{NO_LANE} {chord}: choose a parameter"),
            None => NO_LANE.to_owned(),
        }
    }

    fn track_of(&self, id: TrackId) -> Option<&Track> {
        self.project.tracks.iter().find(|t| t.id == id)
    }

    /// Puts the lane of `at` through the undo history.
    fn put_lane(&mut self, at: &PointAt, change: Change) -> bool {
        let edit = Edit::SetLane {
            track: at.track,
            target: at.target.clone(),
            lane: change.lane,
        };
        self.edit(&change.label, edit, change.key)
    }

    /// The lane of `at` with a point at its tick, and that point's index. A
    /// new point takes the lane's value there and keeps its shape. `None` if
    /// the lane's parameter is unknown.
    fn with_point(&self, at: &AtCursor) -> Option<(AutoLane, usize)> {
        let mut lane = at.lane.clone();
        if let Some(index) = at.point() {
            return Some((lane, index));
        }
        let track = self.track_of(at.at.track)?;
        let curve = compile_lane(&self.project, track, &at.at.target)?;
        let index = lane.points.partition_point(|p| p.tick < at.at.tick);
        let before = index.checked_sub(1).map(|i| lane.points[i]);
        let point = AutoPoint {
            tick: at.at.tick,
            value: curve.stored_at(at.at.tick as f64),
            hold: before.is_some_and(|p| p.hold),
        };
        lane.points.insert(index, point);
        Some((lane, index))
    }

    /// `k` / `j` and the fine keys.
    fn auto_step_value(&mut self, size: StepSize, dir: f32) {
        let Some(at) = self.at_cursor() else {
            return;
        };
        let row = self
            .track_of(at.at.track)
            .and_then(|track| knob_row(track, &at.at.target));
        let Some((row, (mut lane, index))) = row.zip(self.with_point(&at)) else {
            return self.set_status(NO_PARAM);
        };
        let knob = Knob {
            target: &at.at.target,
            row,
        };
        let value = knob.stepped(lane.points[index].value, size, dir);
        if at.point().is_some() && value == lane.points[index].value {
            return;
        }
        lane.points[index].value = value;
        let change = Change {
            label: format!("Automate {}", at.name),
            lane: Some(lane),
            key: Some(auto_value_key(point_hash(&at.at))),
        };
        self.put_lane(&at.at, change);
    }

    /// `n`: a point that changes nothing yet.
    fn auto_add_point(&mut self) {
        let Some(at) = self.at_cursor() else {
            return;
        };
        if at.point().is_some() {
            return self.set_status(POINT_HERE);
        }
        let Some((lane, _)) = self.with_point(&at) else {
            return self.set_status(NO_PARAM);
        };
        let change = Change {
            label: format!("Add {} point", at.name),
            lane: Some(lane),
            key: None,
        };
        self.put_lane(&at.at, change);
    }

    /// `x`: the last point takes the lane with it.
    pub(crate) fn auto_delete_point(&mut self) {
        let Some(mut at) = self.at_cursor() else {
            return;
        };
        let Some(index) = at.point() else {
            return self.set_status(NO_POINT);
        };
        at.lane.points.remove(index);
        let change = Change {
            label: format!("Delete {} point", at.name),
            lane: Some(at.lane).filter(|lane| !lane.points.is_empty()),
            key: None,
        };
        self.put_lane(&at.at, change);
    }

    /// `<` / `>`: the point one snap on, not past its neighbours; the cursor
    /// goes along.
    fn auto_move_point(&mut self, dir: Tick) {
        let Some(mut at) = self.at_cursor() else {
            return;
        };
        let Some(index) = at.point() else {
            return self.set_status(NO_POINT);
        };
        let tick = at.at.tick;
        let (low, high) = self.auto_point_bounds(&at.lane.points, index);
        let to = (tick + dir * self.auto_snap().ticks).clamp(low, high);
        if to == tick {
            return self.set_status("The point cannot move further");
        }
        let from = self.moved_from(&at.at);
        let key = auto_move_key(point_hash(&PointAt {
            tick: from,
            ..at.at.clone()
        }));
        at.lane.points[index].tick = to;
        let change = Change {
            label: format!("Move {} point", at.name),
            lane: Some(at.lane),
            key: Some(key),
        };
        if self.put_lane(&at.at, change) {
            let now = PointAt { tick: to, ..at.at };
            self.ui.auto.moved = Some(Moved { from, to: now });
            self.ui.arr.cursor_tick = to;
            self.ensure_arr_visible();
        }
    }

    /// The first and last tick point `index` of `points` can move to: not
    /// past its neighbours.
    pub(crate) fn auto_point_bounds(&self, points: &[AutoPoint], index: usize) -> (Tick, Tick) {
        let before = index.checked_sub(1).map(|i| points[i].tick + 1);
        let after = points.get(index + 1).map(|p| p.tick - 1);
        let snap = self.auto_snap().ticks;
        // The cursor's own end, so the point stays in reach.
        let end = snap_floor(MAX_CURSOR_BARS * self.bar_ticks(), snap).min(MAX_TICK);
        let high = after.unwrap_or(end.max(points[index].tick));
        (before.unwrap_or(0), high)
    }

    /// Puts `point` in place of point `index` of the lane at `lane` among
    /// those of `track`, for a drag. Returns whether it is there now.
    pub(crate) fn auto_replace_point(
        &mut self,
        (track, lane): (TrackId, usize),
        index: usize,
        point: AutoPoint,
    ) -> bool {
        let found = self.track_of(track).and_then(|track| {
            let (target, lane) = track.lanes().nth(lane)?;
            let name = long_name(&self.project, track, &target);
            Some((name, target, lane.clone()))
        });
        let Some((name, target, mut lane)) = found else {
            return false;
        };
        let Some(old) = lane.points.get_mut(index) else {
            return false;
        };
        if *old == point {
            return true;
        }
        let tick = std::mem::replace(old, point).tick;
        let at = PointAt {
            track,
            target,
            tick,
        };
        let change = Change {
            label: format!("Move {name} point"),
            lane: Some(lane),
            key: None,
        };
        self.put_lane(&at, change)
    }

    /// A point at the cursor with `value`, unless there is one.
    pub(crate) fn auto_add_valued(&mut self, value: f32) {
        let Some(at) = self.at_cursor() else {
            return;
        };
        if at.point().is_some() {
            return self.set_status(POINT_HERE);
        }
        self.auto_set_value(at.at, value);
    }

    /// Where the point at `at` started, if the last move ended there.
    fn moved_from(&self, at: &PointAt) -> Tick {
        let last = self.ui.auto.moved.as_ref().filter(|m| m.to == *at);
        last.map_or(at.tick, |m| m.from)
    }

    /// `c`: holds the value until the next point, or moves in a line to it.
    fn auto_toggle_hold(&mut self) {
        let Some(mut at) = self.at_cursor() else {
            return;
        };
        let Some(index) = at.point() else {
            return self.set_status(NO_POINT);
        };
        let hold = !at.lane.points[index].hold;
        at.lane.points[index].hold = hold;
        let what = if hold { "Hold" } else { "Line from" };
        let change = Change {
            label: format!("{what} {} point", at.name),
            lane: Some(at.lane),
            key: None,
        };
        self.put_lane(&at.at, change);
    }

    /// `m`: the lane off or on.
    fn auto_toggle_mute(&mut self) {
        let Some(mut at) = self.at_cursor() else {
            return;
        };
        at.lane.muted = !at.lane.muted;
        let state = if at.lane.muted { "off" } else { "on" };
        let label = format!("{} automation {state}", at.name);
        let change = Change {
            label: label.clone(),
            lane: Some(at.lane),
            key: None,
        };
        if self.put_lane(&at.at, change) {
            self.set_status(label);
        }
    }

    /// `X`: the whole lane.
    fn auto_remove_lane(&mut self) {
        let Some(at) = self.at_cursor() else {
            return;
        };
        let label = format!("Delete {} automation", at.name);
        let change = Change {
            label: label.clone(),
            lane: None,
            key: None,
        };
        if self.put_lane(&at.at, change) {
            self.set_status(label);
        }
    }

    // ---- typed entry -------------------------------------------------------

    /// `enter`: types the value at the cursor. The point is added only when
    /// the value is set.
    fn auto_type(&mut self) {
        let Some(at) = self.at_cursor() else {
            return;
        };
        self.ui.auto.typing = Some(at.at);
        if self.auto_typing_row().is_none() {
            return self.set_status(NO_PARAM);
        }
        self.entry_start(EntryTarget::AutoValue);
    }

    /// The row of the value being typed.
    pub(crate) fn auto_typing_row(&self) -> Option<ParamRow> {
        let at = self.ui.auto.typing.as_ref()?;
        knob_row(self.track_of(at.track)?, &at.target)
    }

    /// Whether `c` can go on the value being typed.
    pub(crate) fn auto_typing_takes(&self, c: char) -> bool {
        let at = self.ui.auto.typing.as_ref();
        at.zip(self.auto_typing_row()).is_some_and(|(at, row)| {
            let target = &at.target;
            Knob { target, row }.accepts(c)
        })
    }

    /// The prompt and the text so far, for the panel's title.
    pub(crate) fn auto_entry_text(&self) -> Option<String> {
        let entry = self.ui.entry.as_ref();
        let entry = entry.filter(|e| e.target == EntryTarget::AutoValue)?;
        let at = self.ui.auto.typing.as_ref()?;
        let name = long_name(&self.project, self.track_of(at.track)?, &at.target);
        let row = self.auto_typing_row()?;
        let lead = match at.target {
            LaneTarget::Track(TrackParam::Strip(StripParam::Pan)) => PAN_PROMPT.to_owned(),
            _ => prompt(&name, &row),
        };
        Some(format!("{lead}{}", entry.text))
    }

    /// Sets the typed value of the point, adding it first, or says why not.
    pub(crate) fn auto_entry_commit(&mut self, text: &str) {
        let Some(row) = self.auto_typing_row() else {
            return;
        };
        let Some(typed) = self.ui.auto.typing.take() else {
            return;
        };
        let target = &typed.target;
        match (Knob { target, row }).parse(text) {
            Ok(value) => self.auto_set_value(typed, value),
            Err(message) => self.set_status(format!("{}: {message}", row.name)),
        }
    }

    /// Gives the point at `at` the typed `value`, if its lane is still there.
    fn auto_set_value(&mut self, at: PointAt, value: f32) {
        let Some(track) = self.track_of(at.track) else {
            return;
        };
        let Some(lane) = track.lane(&at.target) else {
            return;
        };
        let name = long_name(&self.project, track, &at.target);
        let label = format!("{name} {}", value_text(track, &at.target, value));
        let at = AtCursor {
            name,
            lane: lane.clone(),
            at,
        };
        let Some((mut lane, index)) = self.with_point(&at) else {
            return;
        };
        if at.point().is_some() && lane.points[index].value == value {
            return;
        }
        lane.points[index].value = value;
        let change = Change {
            label,
            lane: Some(lane),
            key: None,
        };
        self.put_lane(&at.at, change);
    }
}
