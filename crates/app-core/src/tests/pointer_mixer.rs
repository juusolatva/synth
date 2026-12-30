//! Mixer pointer gestures (M12b S3): fader and pan drags, strip selection,
//! the wheel, the cancel rules and the parity with the keys.

use project::ids::StripId;

use super::hit::{SIZES, body_of, set_body};
use super::mirror::{check, start_app};
use super::mixer_inserts::editing_app;
use super::mixer_screen::mixer_app;
use super::{press, status, type_command};
use crate::{
    App, Area, Button, CellRect, MixerLayout, MixerViewport, Modifiers, PanThumb, Pointer,
    PointerKind, Screen, Viewport, Wheel, fader_cap_row, scale_fill,
};

/// Where the first strips' parts are, in absolute cells.
pub(super) struct Geo {
    x0: u16,
    y0: u16,
    layout: MixerLayout,
}

impl Geo {
    pub(super) fn of(app: &App) -> Self {
        let layout = app.view().mixer.unwrap().layout;
        let (x0, y0) = layout.absolute_origin(app.ui.viewport.body);
        Self { x0, y0, layout }
    }

    /// The cell at `(col, row)` inside a strip (`None` is the master).
    fn at(&self, strip: Option<u16>, col: u16, row: u16) -> (u16, u16) {
        let x = strip.map_or(self.layout.master_x, |i| {
            self.layout.first_strip_x + i * self.layout.strip_pitch
        });
        (self.x0 + x + col, self.y0 + row)
    }

    pub(super) fn fader(&self, strip: Option<u16>, row: u8) -> (u16, u16) {
        let rows = &self.layout.rows;
        let col = u16::from(self.layout.fader_col);
        self.at(strip, col, rows.meter_top + 1 + u16::from(row))
    }

    pub(super) fn pan(&self, strip: Option<u16>, cell: u8) -> (u16, u16) {
        let col = u16::from(self.layout.pan_cols.0) + u16::from(cell);
        self.at(strip, col, self.layout.rows.pan)
    }

    pub(super) fn name(&self, strip: Option<u16>) -> (u16, u16) {
        self.at(strip, 2, self.layout.rows.name)
    }

    /// The row of the fader cap for a stored level.
    fn cap_row(&self, db: f32) -> u8 {
        fader_cap_row(scale_fill(db), self.fader_rows())
    }

    fn fader_rows(&self) -> u8 {
        self.layout.fader_rows()
    }
}

fn mouse(app: &mut App, kind: PointerKind, (col, row): (u16, u16)) {
    let mods = Modifiers::default();
    app.dispatch_pointer(Pointer {
        kind,
        col,
        row,
        mods,
        within: None,
    });
}

pub(super) fn down(app: &mut App, cell: (u16, u16)) {
    mouse(app, PointerKind::Down(Button::Left), cell);
}

pub(super) fn drag(app: &mut App, cell: (u16, u16)) {
    mouse(app, PointerKind::Drag(Button::Left), cell);
}

pub(super) fn up(app: &mut App, cell: (u16, u16)) {
    mouse(app, PointerKind::Up(Button::Left), cell);
}

/// A Mixer with `tracks` tracks and `returns` returns, laid out in `body`.
pub(super) fn app_in(tracks: usize, returns: usize, body: CellRect) -> App {
    let mut app = mixer_app(tracks, returns, 8);
    set_body(&mut app, body);
    app
}

pub(super) fn default_app() -> App {
    app_in(1, 0, body_of(100, 30))
}

fn track0(app: &App) -> StripId {
    StripId::Track(app.project.tracks[0].id)
}

fn pan_of(app: &App, id: StripId) -> f32 {
    app.strip_model(id).unwrap().pan
}

/// Press at `from`, drag through `via`, release at the last one.
pub(super) fn gesture(app: &mut App, from: (u16, u16), via: &[(u16, u16)]) {
    down(app, from);
    for cell in via {
        drag(app, *cell);
    }
    up(app, via.last().copied().unwrap_or(from));
}

#[test]
fn mixer_fader_drag_is_one_undo_step() {
    let mut app = default_app();
    let geo = Geo::of(&app);
    let id = track0(&app);
    gesture(
        &mut app,
        geo.fader(Some(0), 2),
        &[
            geo.fader(Some(0), 4),
            geo.fader(Some(0), 6),
            geo.fader(Some(0), 8),
        ],
    );
    assert_eq!(app.history.undo_len(), 1);
    assert_ne!(app.strip_fader_db(id), 0.0);
    press(&mut app, "u");
    assert_eq!(app.strip_fader_db(id), 0.0);
    press(&mut app, "u");
    assert_eq!(status(&app), "Nothing to undo");
}

#[test]
fn mixer_fader_drag_with_600ms_pause_is_one_step() {
    let mut app = default_app();
    let geo = Geo::of(&app);
    down(&mut app, geo.fader(Some(0), 2));
    for (n, row) in [4, 6, 8].into_iter().enumerate() {
        app.set_now_ms(1_000 * (n as u64 + 1) + 600);
        drag(&mut app, geo.fader(Some(0), row));
        app.tick(16);
    }
    up(&mut app, geo.fader(Some(0), 8));
    assert_eq!(app.history.undo_len(), 1);
}

#[test]
fn mixer_fader_press_on_cap_makes_no_step_and_keeps_stored_value() {
    let mut app = default_app();
    let id = track0(&app);
    let geo = Geo::of(&app);
    // A stored value that no row centre gives.
    app.mixer_set_fader_db(id, -7.37, false);
    let steps = app.history.undo_len();
    gesture(&mut app, geo.fader(Some(0), geo.cap_row(-7.37)), &[]);
    assert_eq!(app.strip_fader_db(id), -7.37);
    assert_eq!(app.history.undo_len(), steps);
    assert!(!app.history.gesture_open());
}

#[test]
fn mixer_fader_drag_equals_key_result() {
    let mut mouse_app = default_app();
    let mut key_app = default_app();
    let geo = Geo::of(&mouse_app);
    // The top row is the scale maximum, 6 dB: six `k` from 0 dB.
    gesture(
        &mut mouse_app,
        geo.fader(Some(0), 3),
        &[geo.fader(Some(0), 0)],
    );
    for _ in 0..6 {
        press(&mut key_app, "k");
    }
    assert_eq!(mouse_app.project, key_app.project);
    assert_eq!(mouse_app.history.undo_len(), key_app.history.undo_len());
    assert_eq!(mouse_app.history.undo_label(), key_app.history.undo_label());
}

#[test]
fn mixer_fader_ends_give_scale_max_and_min() {
    let mut app = default_app();
    let id = track0(&app);
    let geo = Geo::of(&app);
    let last = geo.fader_rows() - 1;
    gesture(&mut app, geo.fader(Some(0), 3), &[geo.fader(Some(0), 0)]);
    assert_eq!(app.strip_fader_db(id), 6.0);
    gesture(&mut app, geo.fader(Some(0), 3), &[geo.fader(Some(0), last)]);
    assert_eq!(app.strip_fader_db(id), -60.0);
    // Beyond the column, the pointer is clamped to its ends.
    gesture(
        &mut app,
        geo.fader(Some(0), 3),
        &[(geo.fader(Some(0), 0).0, 0)],
    );
    assert_eq!(app.strip_fader_db(id), 6.0);
}

#[test]
fn mixer_pan_drag_one_step_and_current_thumb_press_is_noop() {
    let mut app = default_app();
    let id = track0(&app);
    let geo = Geo::of(&app);
    gesture(&mut app, geo.pan(Some(0), 5), &[]);
    assert_eq!((app.history.undo_len(), pan_of(&app, id)), (0, 0.0));
    gesture(&mut app, geo.pan(Some(0), 5), &[geo.pan(Some(0), 6)]);
    assert_eq!(pan_of(&app, id), 0.2, "one cell is 20 %");
    press(&mut app, "u");
    gesture(
        &mut app,
        geo.pan(Some(0), 5),
        &[geo.pan(Some(0), 6), geo.pan(Some(0), 10)],
    );
    assert_eq!((app.history.undo_len(), pan_of(&app, id)), (1, 1.0));
    assert_eq!(PanThumb::of(pan_of(&app, id)), PanThumb(10));
    // Pressing the thumb where it is leaves a stored in-between value alone.
    app.mixer_set_pan(id, 0.37, false);
    let steps = app.history.undo_len();
    gesture(&mut app, geo.pan(Some(0), PanThumb::of(0.37).0), &[]);
    assert_eq!((app.history.undo_len(), pan_of(&app, id)), (steps, 0.37));
}

#[test]
fn mixer_master_pan_refused_same_status() {
    let mut app = default_app();
    let geo = Geo::of(&app);
    press(&mut app, "l");
    press(&mut app, "H");
    let by_key = status(&app);
    let mut app = default_app();
    down(&mut app, geo.pan(None, 0));
    assert_eq!(status(&app), by_key);
    assert_eq!(status(&app), "master has no trim/pan");
    assert!(app.ui.drag.is_none());
    up(&mut app, geo.pan(None, 0));
    assert_eq!(app.history.undo_len(), 0);
    assert_eq!(
        app.ui.mixer.cursor,
        StripId::Master,
        "the press selected it"
    );
}

#[test]
fn mixer_select_strip_by_name_click() {
    let mut app = app_in(3, 1, body_of(100, 30));
    let geo = Geo::of(&app);
    press(&mut app, "J");
    assert_eq!(app.ui.mixer.area, Area::Inserts);
    let steps = app.history.undo_len();
    for (strip, id) in [
        (Some(2), StripId::Track(app.project.tracks[2].id)),
        (Some(3), StripId::Return(app.project.mixer.returns[0].id)),
        (None, StripId::Master),
    ] {
        press(&mut app, "J");
        down(&mut app, geo.name(strip));
        up(&mut app, geo.name(strip));
        assert_eq!((app.ui.mixer.cursor, app.ui.mixer.area), (id, Area::Level));
    }
    assert_eq!(app.history.undo_len(), steps, "selecting never edits");
}

#[test]
fn mixer_drag_cancel_with_esc_restores_keeps_redo_and_dirty() {
    let mut app = default_app();
    let id = track0(&app);
    let geo = Geo::of(&app);
    app.mixer_set_fader_db(id, -3.0, false);
    press(&mut app, "u");
    assert!(app.history.can_redo());
    app.dirty = false;
    down(&mut app, geo.fader(Some(0), 2));
    drag(&mut app, geo.fader(Some(0), 7));
    app.tick(16);
    assert_ne!(app.strip_fader_db(id), 0.0);
    press(&mut app, "esc");
    assert_eq!(app.strip_fader_db(id), 0.0);
    assert!(app.history.can_redo(), "the redo stack is kept");
    assert!(!app.dirty);
    assert!(app.ui.drag.is_none());
    up(&mut app, geo.fader(Some(0), 7));
    assert_eq!(app.strip_fader_db(id), 0.0, "the release does nothing");
}

#[test]
fn mixer_drag_to_start_leaves_no_step_and_no_undo_status() {
    let mut app = default_app();
    let id = track0(&app);
    let geo = Geo::of(&app);
    app.mixer_set_fader_db(id, -7.37, false);
    app.dirty = false;
    let (steps, cap) = (app.history.undo_len(), geo.cap_row(-7.37));
    app.set_status("before");
    gesture(
        &mut app,
        geo.fader(Some(0), cap),
        &[geo.fader(Some(0), 0), geo.fader(Some(0), cap)],
    );
    assert_eq!(app.strip_fader_db(id), -7.37, "the stored value is back");
    assert_eq!(app.history.undo_len(), steps);
    assert!(!app.dirty);
    assert_eq!(status(&app), "before");
}

#[test]
fn mixer_editor_open_ignores_clicks_and_keeps_editor() {
    let mut app = editing_app();
    set_body(&mut app, body_of(100, 30));
    let geo = Geo::of(&app);
    let steps = app.history.undo_len();
    let editor = app.ui.mixer.editor;
    for cell in [
        geo.fader(Some(0), 2),
        geo.pan(Some(0), 0),
        geo.name(Some(1)),
    ] {
        gesture(&mut app, cell, &[geo.fader(Some(0), 6)]);
    }
    assert_eq!(app.ui.mixer.editor, editor);
    assert_eq!(app.history.undo_len(), steps);
}

#[test]
fn mixer_wheel_scrolls_strip_window_never_edits() {
    let mut app = app_in(6, 0, body_of(100, 30));
    let body = app.ui.viewport.body;
    let fit = MixerViewport::fit(body);
    app.set_viewport(Viewport {
        mixer: MixerViewport {
            strips: 3,
            strips_with_editor: 3,
            ..fit
        },
        ..app.ui.viewport
    });
    let project = app.project.clone();
    let steps = app.history.undo_len();
    let cell = Geo::of(&app).fader(Some(0), 3);
    let wheel = |app: &mut App, w| mouse(app, PointerKind::Wheel(w), cell);
    wheel(&mut app, Wheel::Down);
    wheel(&mut app, Wheel::Right);
    assert_eq!(app.ui.mixer.first, 2);
    for _ in 0..9 {
        wheel(&mut app, Wheel::Down);
    }
    assert_eq!(app.ui.mixer.first, 3, "stops with the last strip shown");
    for _ in 0..9 {
        wheel(&mut app, Wheel::Up);
    }
    assert_eq!(app.ui.mixer.first, 0);
    wheel(&mut app, Wheel::Down);
    assert_eq!(app.ui.mixer.cursor, track0(&app), "the cursor stays");
    assert_eq!(
        (app.project == project, app.history.undo_len()),
        (true, steps)
    );
    // A mixer edit keeps the scrolled window; the next key reveals the cursor.
    app.mixer_set_fader_db(track0(&app), -3.0, false);
    assert_eq!(app.ui.mixer.first, 1);
    press(&mut app, "h");
    assert_eq!(app.ui.mixer.first, 0);
}

#[test]
fn mixer_pointer_mirror_matches_keys() {
    let mut app = start_app();
    type_command(&mut app, "track");
    press(&mut app, "4");
    set_body(&mut app, body_of(100, 30));
    assert_eq!(app.ui.screen, Screen::Mixer);
    let geo = Geo::of(&app);
    gesture(&mut app, geo.fader(Some(0), 3), &[geo.fader(Some(0), 8)]);
    check(&mut app);
    gesture(&mut app, geo.pan(Some(1), 5), &[geo.pan(Some(1), 0)]);
    check(&mut app);
    down(&mut app, geo.fader(Some(1), 1));
    drag(&mut app, geo.fader(Some(1), 9));
    press(&mut app, "esc");
    check(&mut app);
    for _ in 0..2 {
        press(&mut app, "u");
        check(&mut app);
    }
}

#[test]
fn every_size_gives_a_clickable_fader_column() {
    for (w, h) in SIZES {
        let mut app = app_in(1, 0, body_of(w, h));
        let geo = Geo::of(&app);
        let id = track0(&app);
        let last = geo.fader_rows() - 1;
        gesture(&mut app, geo.fader(Some(0), 1), &[geo.fader(Some(0), last)]);
        assert_eq!(app.strip_fader_db(id), -60.0, "{w}x{h}");
    }
}
