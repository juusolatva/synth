//! The wheel and the scroll actions (PLAN.md 6.7, M12b): one set of scroll
//! methods shared by the wheel and `view.scroll_*` keys, so both reach the
//! same state.
//!
//! A plain wheel notch scrolls three rows, an Alt-wheel notch (or a sideways
//! one) four columns, and Ctrl-wheel zooms around the pointer column. Nothing
//! here moves the cursor or edits. Scrolling pins the view until the next key,
//! so an edit or the playhead does not scroll it back (`view_pinned`).

use project::timing::Tick;

use crate::app::App;
use crate::arrangement::MAX_CURSOR_BARS;
use crate::geom_arr::ArrGeom;
use crate::geom_roll::RollGeom;
use crate::pointer::{Pointer, PointerKind, Wheel};
use crate::view::Screen;

/// Rows scrolled by one vertical notch.
pub(crate) const WHEEL_ROWS: isize = 3;
/// Columns scrolled by one horizontal notch.
pub(crate) const WHEEL_COLS: i64 = 4;

impl App {
    /// A wheel notch. Ignored during a drag (the drag's map is frozen);
    /// Ctrl-wheel and horizontal scroll act only on the screens that have a
    /// time axis.
    pub(crate) fn pointer_wheel(&mut self, pointer: Pointer, wheel: Wheel) {
        if self.ui.drag.is_some() {
            return;
        }
        let notch = match wheel {
            Wheel::Up | Wheel::Left => -1,
            Wheel::Down | Wheel::Right => 1,
        };
        let sideways = matches!(wheel, Wheel::Left | Wheel::Right);
        if pointer.mods.ctrl && !sideways {
            self.wheel_zoom(pointer, notch < 0);
        } else if sideways || pointer.mods.alt {
            self.scroll_cols(notch);
        } else {
            self.scroll_rows(notch);
        }
    }

    /// The wheel over the open help scrolls its page, as `j` and `k` do.
    /// Every other pointer event, and a modified or sideways notch, does
    /// nothing.
    pub(crate) fn help_wheel(&mut self, pointer: Pointer) {
        if pointer.mods.ctrl || pointer.mods.alt {
            return;
        }
        match pointer.kind {
            PointerKind::Wheel(Wheel::Up) => self.scroll_help(-WHEEL_ROWS),
            PointerKind::Wheel(Wheel::Down) => self.scroll_help(WHEEL_ROWS),
            _ => {}
        }
    }

    /// Scrolls the view `notches` notches vertically (negative: up).
    pub(crate) fn scroll_rows(&mut self, notches: isize) {
        match self.ui.screen {
            Screen::Arrangement => {
                let rows = usize::from(self.ui.viewport.arr_tracks.max(1));
                let tracks = self.project.tracks.len();
                let delta = notches * WHEEL_ROWS;
                self.ui.arr.scroll_rows(delta, rows, tracks);
            }
            Screen::Mixer => self.mixer_scroll_strips(notches),
            Screen::Pattern => {
                let delta = i32::try_from(notches)
                    .unwrap_or(0)
                    .saturating_mul(-(WHEEL_ROWS as i32));
                let window = self.ui.row_window(self.row_map());
                self.ui.roll.scroll_rows_of(window, delta);
            }
            // The list offset is its own state: the keys that move the
            // selection reset it, nothing else scrolls it, so nothing is
            // pinned.
            Screen::Instrument => {
                self.instrument_scroll(notches * WHEEL_ROWS);
                return;
            }
        }
        self.ui.view_pinned = true;
    }

    /// Scrolls the view `notches` notches horizontally (negative: left).
    pub(crate) fn scroll_cols(&mut self, notches: isize) {
        match self.ui.screen {
            Screen::Arrangement => self.arr_scroll_cols(i64::try_from(notches).unwrap_or(0)),
            Screen::Mixer => self.mixer_scroll_strips(notches),
            Screen::Pattern => self.roll_scroll_cols(i64::try_from(notches).unwrap_or(0)),
            Screen::Instrument => return,
        }
        self.ui.view_pinned = true;
    }

    /// The last scroll position: the song is as long as the cursor can go,
    /// and the view stops with its right edge there.
    fn arr_max_scroll(&self) -> Tick {
        let window = self.arr_window();
        let end = MAX_CURSOR_BARS * self.bar_ticks();
        let per_col = window.ticks_per_col.max(1);
        ((end - window.ticks()).max(0) / per_col) * per_col
    }

    fn arr_scroll_cols(&mut self, notches: i64) {
        let per_col = self.ui.arr.ticks_per_col();
        let target = self.ui.arr.scroll_tick + notches * WHEEL_COLS * per_col;
        self.ui.arr.scroll_tick = target.clamp(0, self.arr_max_scroll());
    }

    /// The last scroll position of the piano roll: the pattern's end at the
    /// window's right edge, in whole columns.
    fn roll_max_scroll(&self) -> Tick {
        let window = self.roll_window();
        let length = self.edited_pattern().map_or(0, |p| p.length);
        let per_col = window.ticks_per_col.max(1);
        ((length - window.ticks()).max(0) / per_col) * per_col
    }

    fn roll_scroll_cols(&mut self, notches: i64) {
        let target = self.ui.roll.scroll_tick + notches * WHEEL_COLS * self.ui.roll.ticks_per_col();
        self.ui.roll.scroll_tick = target.clamp(0, self.roll_max_scroll());
    }

    /// Ctrl-wheel on the Pattern: the tick under the pointer column stays.
    fn roll_wheel_zoom(&mut self, pointer: Pointer, zoom_in: bool) {
        let geom = RollGeom::new(self.ui.viewport.body, self.ui.viewport.lane_rows);
        let window = self.roll_window();
        let last_col = i64::from(window.cols) - 1;
        let col = i64::from(pointer.col.saturating_sub(geom.grid().x)).min(last_col);
        let pivot = self.ui.roll.scroll_tick + col * window.ticks_per_col;
        self.ui.roll.step_zoom_at(zoom_in, pivot);
        self.set_status(format!("Zoom {} ticks/col", self.ui.roll.ticks_per_col()));
    }

    /// Ctrl-wheel: zoom in or out keeping the tick under the pointer column
    /// in place. Same zoom steps and status as `z` / `Z`.
    fn wheel_zoom(&mut self, pointer: Pointer, zoom_in: bool) {
        match self.ui.screen {
            Screen::Arrangement => self.arr_wheel_zoom(pointer, zoom_in),
            Screen::Pattern => self.roll_wheel_zoom(pointer, zoom_in),
            Screen::Mixer | Screen::Instrument => return,
        }
        self.ui.view_pinned = true;
    }

    fn arr_wheel_zoom(&mut self, pointer: Pointer, zoom_in: bool) {
        let geom = ArrGeom::new(self.ui.viewport.body);
        let window = self.arr_window();
        let last_col = i64::from(window.cols) - 1;
        let col = i64::from(pointer.col.saturating_sub(geom.lanes().x)).min(last_col);
        let pivot = self.ui.arr.scroll_tick + col * window.ticks_per_col;
        self.ui.arr.step_zoom_at(zoom_in, pivot);
        self.set_status(format!("Zoom {} ticks/col", self.ui.arr.ticks_per_col()));
    }
}
