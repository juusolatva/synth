//! The automation panel of the Arrangement: opening it, leaving it, its cursor
//! and which lane it shows.

use project::automation::{AutoLane, LaneTarget};
use project::ids::TrackId;
use project::model::Track;
use project::timing::{Tick, snap_floor};

use crate::action::Action;
use crate::app::App;
use crate::arrangement::MAX_CURSOR_BARS;
use crate::auto_state::AutoPanel;
use crate::geom_arr::ArrGeom;
use crate::piano::PlayMode;
use crate::pointer::Pointer;
use crate::snap::{SNAPS, SnapDiv};
use crate::view::Screen;

impl App {
    /// Carries out the panel's own actions, and the one that opens it.
    pub(crate) fn dispatch_automation(&mut self, action: Action) {
        if action == Action::AutoKnob {
            return self.auto_knob();
        }
        // Only the Arrangement has the panel.
        if self.ui.screen != Screen::Arrangement {
            return;
        }
        match action {
            Action::AutoToggle => self.auto_toggle(),
            Action::AutoBack => self.auto_back(),
            _ if self.auto_focused() => self.auto_panel_action(action),
            _ => {}
        }
    }

    /// What acts only while the panel has the keys.
    fn auto_panel_action(&mut self, action: Action) {
        let bar = self.bar_ticks();
        match action {
            Action::AutoLeft => self.auto_step(-self.auto_snap().ticks),
            Action::AutoRight => self.auto_step(self.auto_snap().ticks),
            Action::AutoBarLeft => self.auto_step(-bar),
            Action::AutoBarRight => self.auto_step(bar),
            Action::AutoPrevPoint => self.auto_to_point(false),
            Action::AutoNextPoint => self.auto_to_point(true),
            Action::AutoPrevLane => self.auto_change_lane(-1),
            Action::AutoNextLane => self.auto_change_lane(1),
            Action::AutoSnapNext => self.auto_change_snap(true),
            Action::AutoSnapPrev => self.auto_change_snap(false),
            _ => self.auto_edit_action(action),
        }
    }

    pub(crate) fn auto_open(&self) -> bool {
        self.ui.auto.panel != AutoPanel::Closed
    }

    pub(crate) fn auto_focused(&self) -> bool {
        self.ui.screen == Screen::Arrangement && self.ui.auto.panel == AutoPanel::Focused
    }

    /// The Arrangement's geometry as it is shown now.
    pub(crate) fn arr_geom(&self) -> ArrGeom {
        let geom = ArrGeom::new(self.ui.viewport.body);
        if self.auto_open() {
            geom.with_automation()
        } else {
            geom
        }
    }

    /// The track rows on screen: the frontend reports them without the panel.
    pub(crate) fn arr_rows(&self) -> usize {
        let rows = if self.auto_open() {
            self.arr_geom().lane_rows()
        } else {
            self.ui.viewport.arr_tracks
        };
        usize::from(rows.max(1))
    }

    /// The grid of the arrangement cursor: the panel's snap while it has the
    /// keys, else the clips'.
    pub(crate) fn cursor_snap(&self) -> Tick {
        if self.auto_focused() {
            self.auto_snap().ticks
        } else {
            self.ui.arr.snap_ticks(self.project.timing.time_signature)
        }
    }

    pub(crate) fn auto_snap(&self) -> SnapDiv {
        SNAPS[self.ui.auto.snap_index.min(SNAPS.len() - 1)]
    }

    /// The one way the panel gives up the keys: the cursor goes back onto the
    /// clips' grid. Nothing scrolls, so a press can leave and then act on what
    /// it saw. Does nothing without the focus.
    pub(crate) fn auto_exit(&mut self) {
        if !self.auto_focused() {
            return;
        }
        self.ui.auto.panel = AutoPanel::Open;
        let grid = self.ui.arr.snap_ticks(self.project.timing.time_signature);
        self.ui.arr.cursor_tick = snap_floor(self.ui.arr.cursor_tick, grid);
    }

    /// A press anywhere but on the graph and the lane names leaves the panel.
    pub(crate) fn auto_press(&mut self, pointer: Pointer) {
        if !self.auto_holds(pointer) {
            self.auto_exit();
        }
    }

    /// Whether `pointer` is on the graph or the lane names of the panel that
    /// is shown.
    pub(crate) fn auto_holds(&self, pointer: Pointer) -> bool {
        let panel = self.arr_geom().automation();
        panel.is_some_and(|panel| panel.holds(pointer.col, pointer.row))
    }

    fn auto_toggle(&mut self) {
        if self.auto_focused() {
            self.auto_exit();
            self.ui.auto.panel = AutoPanel::Closed;
            // The rows under the panel are back: show as many tracks as fit.
            let (rows, tracks) = (self.arr_rows(), self.project.tracks.len());
            self.ui.arr.scroll_rows(0, rows, tracks);
        } else {
            self.ui.auto.panel = AutoPanel::Focused;
        }
        self.ensure_arr_visible();
    }

    /// Esc: out of piano mode first, as everywhere, then back to the clips.
    fn auto_back(&mut self) {
        if self.ui.play_mode != PlayMode::Off {
            self.normal_mode();
            return;
        }
        self.auto_exit();
        self.ensure_arr_visible();
    }

    /// Moves the cursor by `dt_ticks` onto the panel's grid. A step back from
    /// between two grid lines stops at the one just before.
    fn auto_step(&mut self, dt_ticks: Tick) {
        let snap = self.auto_snap().ticks;
        let cursor = self.ui.arr.cursor_tick;
        let mut tick = snap_floor(cursor + dt_ticks, snap);
        if dt_ticks == -snap && cursor % snap != 0 {
            tick = snap_floor(cursor, snap);
        }
        let last = snap_floor(MAX_CURSOR_BARS * self.bar_ticks(), snap).max(cursor);
        self.ui.arr.cursor_tick = tick.clamp(0, last);
        self.ensure_arr_visible();
    }

    /// The track the panel shows: that of the cursor row.
    pub(crate) fn auto_track(&self) -> Option<&Track> {
        self.project.tracks.get(self.ui.arr.row)
    }

    /// Where the selected lane is among the lanes of `track`.
    pub(crate) fn selected_lane(&self, track: &Track) -> usize {
        let Some((id, selected)) = &self.ui.auto.selected else {
            return 0;
        };
        let found = track.lanes().position(|(target, _)| target == *selected);
        found.filter(|_| *id == track.id).unwrap_or(0)
    }

    /// The lane the panel shows, if the track has any.
    pub(crate) fn shown_lane<'a>(&self, track: &'a Track) -> Option<(LaneTarget, &'a AutoLane)> {
        track.lanes().nth(self.selected_lane(track))
    }

    /// Moves the cursor to the previous or next point of the shown lane,
    /// exactly, also off the grid.
    fn auto_to_point(&mut self, forward: bool) {
        let cursor = self.ui.arr.cursor_tick;
        let found = self.auto_track().and_then(|track| {
            let (_, lane) = self.shown_lane(track)?;
            let mut ticks = lane.points.iter().map(|p| p.tick);
            if forward {
                ticks.find(|t| *t > cursor)
            } else {
                ticks.rev().find(|t| *t < cursor)
            }
        });
        match found {
            Some(tick) => {
                self.ui.arr.cursor_tick = tick;
                self.ensure_arr_visible();
            }
            None => self.set_status("No more points"),
        }
    }

    /// Selects the lane `by` places on, around the end.
    fn auto_change_lane(&mut self, by: isize) {
        let next = self.auto_track().and_then(|track| {
            let count = isize::try_from(track.lane_count()).ok()?;
            let at = isize::try_from(self.selected_lane(track)).ok()?;
            let next = usize::try_from((at + by).checked_rem_euclid(count)?).ok()?;
            let (target, _) = track.lanes().nth(next)?;
            Some((track.id, target))
        });
        self.auto_pick_lane(next);
    }

    /// Selects the lane `found`, if any, keeping the list where it is.
    pub(crate) fn auto_pick_lane(&mut self, found: Option<(TrackId, LaneTarget)>) {
        let Some((id, target)) = found else {
            return;
        };
        let rows = self.arr_geom().automation().map(|panel| panel.rows());
        let shown = self.auto_track().zip(rows);
        let top = shown.map(|(track, rows)| (track.id, self.lane_list_top(track, rows)));
        self.ui.auto.list_top = top;
        self.auto_select(id, target);
    }

    fn auto_change_snap(&mut self, finer: bool) {
        let index = self.ui.auto.snap_index.min(SNAPS.len() - 1);
        self.ui.auto.snap_index = if finer {
            (index + 1).min(SNAPS.len() - 1)
        } else {
            index.saturating_sub(1)
        };
        let snap = self.auto_snap();
        self.ui.arr.cursor_tick = snap_floor(self.ui.arr.cursor_tick, snap.ticks);
        self.set_status(format!("Automation snap {}", snap.label));
        self.ensure_arr_visible();
    }
}
