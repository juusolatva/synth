//! The Arrangement screen: cursor, snap, zoom, scroll and follow
//! (PLAN.md 6.4, 6.5). Clip operations come with the clip commands.

use project::timing::{Tick, snap_floor};

use crate::action::Action;
use crate::app::App;
use crate::roll_math::{Window, ensure_visible, page_scroll, visible_range};
use crate::view::Screen;

/// The cursor stops at this many bars: the transport shows three digits.
pub(crate) const MAX_CURSOR_BARS: Tick = 999;

impl App {
    /// Carries out the Arrangement screen's actions.
    pub(crate) fn dispatch_arrangement(&mut self, action: Action) {
        let snap = self.ui.arr.snap_ticks(self.project.timing.time_signature);
        match action {
            Action::ArrLeft => self.arr_move_cursor(-snap),
            Action::ArrRight => self.arr_move_cursor(snap),
            Action::ArrBarLeft => self.arr_move_cursor(-self.bar_ticks()),
            Action::ArrBarRight => self.arr_move_cursor(self.bar_ticks()),
            Action::ArrUp => self.arr_move_row(-1),
            Action::ArrDown => self.arr_move_row(1),
            Action::ArrSnapNext => self.arr_change_snap(true),
            Action::ArrSnapPrev => self.arr_change_snap(false),
            Action::ArrZoomIn => self.arr_change_zoom(true),
            Action::ArrZoomOut => self.arr_change_zoom(false),
            _ => self.dispatch_clip(action),
        }
    }

    /// The arrangement's horizontal extent as the frontend reported it.
    pub(crate) fn arr_window(&self) -> Window {
        Window {
            cols: self.ui.viewport.arr_cols.max(1),
            ticks_per_col: self.ui.arr.ticks_per_col(),
        }
    }

    /// Moves the cursor by `dt_ticks`, landing on the snap grid.
    fn arr_move_cursor(&mut self, dt_ticks: Tick) {
        let snap = self.ui.arr.snap_ticks(self.project.timing.time_signature);
        let last = snap_floor(MAX_CURSOR_BARS * self.bar_ticks(), snap);
        let tick = snap_floor(self.ui.arr.cursor_tick + dt_ticks, snap);
        // A cursor a clip move carried past the limit stays; it never jumps back.
        let last = last.max(self.ui.arr.cursor_tick);
        self.ui.arr.cursor_tick = tick.clamp(0, last);
        self.ensure_arr_visible();
    }

    /// Moves the cursor to another track; the edited track follows it.
    fn arr_move_row(&mut self, delta: isize) {
        let Some(last) = self.project.tracks.len().checked_sub(1) else {
            return;
        };
        let row = self.ui.arr.row.saturating_add_signed(delta).min(last);
        self.ui.arr.row = row;
        self.ui.track = Some(self.project.tracks[row].id);
        self.clamp_instrument_row();
        self.ensure_arr_visible();
    }

    /// On the Arrangement screen the edited track is the highlighted row.
    ///
    /// On the Mixer it is the cursor strip while that is a track; on a return
    /// or the master the edited track stays as it was.
    pub(crate) fn sync_track_to_row(&mut self) {
        self.sync_track_to_row_inner();
        self.snap_cursor_to_pad();
        self.clamp_instrument_row();
    }

    /// Puts the Arrangement row on the edited track (when it is set and
    /// present), so entering the screen keeps the track edited elsewhere.
    pub(crate) fn arr_row_to_edited_track(&mut self) {
        let track = self.ui.track;
        let row = track.and_then(|id| self.project.tracks.iter().position(|t| t.id == id));
        if let Some(row) = row {
            self.ui.arr.row = row;
        }
    }

    fn sync_track_to_row_inner(&mut self) {
        match self.ui.screen {
            Screen::Arrangement => {
                self.ui.track = self.project.tracks.get(self.ui.arr.row).map(|t| t.id);
            }
            Screen::Mixer => {
                if let project::ids::StripId::Track(id) = self.ui.mixer.cursor {
                    self.ui.track = Some(id);
                }
            }
            _ => {}
        }
    }

    fn arr_change_snap(&mut self, finer: bool) {
        self.ui
            .arr
            .step_snap(finer, self.project.timing.time_signature);
        self.set_status(format!("Snap {}", self.ui.arr.snap().label()));
        self.ensure_arr_visible();
    }

    fn arr_change_zoom(&mut self, zoom_in: bool) {
        self.ui.arr.step_zoom(zoom_in);
        self.set_status(format!("Zoom {} ticks/col", self.ui.arr.ticks_per_col()));
        self.ensure_arr_visible();
    }

    /// Scrolls the least that keeps the cursor cell (one snap wide) and its
    /// track row on screen, with one column of context.
    pub(crate) fn ensure_arr_visible(&mut self) {
        if self.scroll_frozen() {
            return;
        }
        let arr = &self.ui.arr;
        let window = self.arr_window();
        let snap = arr.snap_ticks(self.project.timing.time_signature);
        let cell_cols = (snap + window.ticks_per_col - 1) / window.ticks_per_col;
        let cell_end = arr.cursor_tick + (cell_cols - 1).max(0) * window.ticks_per_col;
        let scroll = ensure_visible(arr.scroll_tick, cell_end, window, 1);
        let scroll = ensure_visible(scroll, arr.cursor_tick, window, 1);
        let rows = usize::from(self.ui.viewport.arr_tracks.max(1));
        self.ui.arr.scroll_tick = scroll;
        self.ui.arr.ensure_row_visible(rows);
    }

    /// Page-flips the arrangement to the playhead when it left the view.
    pub(crate) fn follow_arrangement(&mut self) {
        let tick = self.playhead_tick();
        let window = self.arr_window();
        if !visible_range(self.ui.arr.scroll_tick, window).contains(&tick) {
            self.ui.arr.scroll_tick = page_scroll(tick, window);
        }
    }
}
