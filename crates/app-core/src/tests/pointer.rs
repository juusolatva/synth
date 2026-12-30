//! Pointer input: dispatch order, drag coalescing, cancel, `:mouse`
//! (M12b S1). Uses the test-only `Probe` gesture (tempo = 100 + column).

use engine::Command;

use super::{press, sent, status, type_command};
use crate::{App, Button, Modifiers, Pointer, PointerKind, default_song};

fn at(kind: PointerKind, col: u16) -> Pointer {
    Pointer {
        kind,
        col,
        row: 5,
        mods: Modifiers::default(),
        within: None,
    }
}

pub(super) fn down(app: &mut App, col: u16) {
    app.dispatch_pointer(at(PointerKind::Down(Button::Left), col));
}

pub(super) fn drag(app: &mut App, col: u16) {
    app.dispatch_pointer(at(PointerKind::Drag(Button::Left), col));
}

pub(super) fn up(app: &mut App, col: u16) {
    app.dispatch_pointer(at(PointerKind::Up(Button::Left), col));
}

fn bpm(app: &App) -> f32 {
    app.project.timing.tempo[0].bpm
}

fn scores(app: &App) -> usize {
    sent(app)
        .iter()
        .filter(|c| matches!(c, Command::SetScore(_)))
        .count()
}

/// On the Instrument screen, the one without gestures of its own: a press
/// there opens the test-only `Probe` gesture.
fn app() -> App {
    let mut app = App::recording(default_song());
    press(&mut app, "3");
    app
}

#[test]
fn a_drag_is_one_undo_step_with_one_compile_per_tick() {
    let mut app = app();
    let before = scores(&app);
    down(&mut app, 10);
    for col in 11..111 {
        drag(&mut app, col);
    }
    assert_eq!(bpm(&app), 120.0, "drag events only store a position");
    app.tick(16);
    assert_eq!(bpm(&app), 210.0);
    assert_eq!(scores(&app) - before, 1);
    up(&mut app, 110);
    assert_eq!(app.history.undo_len(), 1);
    assert_eq!(app.history.undo_label(), Some("Probe"));
    press(&mut app, "u");
    assert_eq!(bpm(&app), 120.0);
}

#[test]
fn drag_events_coalesce_to_one_compile_per_tick() {
    let mut app = app();
    down(&mut app, 10);
    let before = scores(&app);
    for frame in 0..3_u16 {
        for col in 0..100 {
            drag(&mut app, 20 + frame * 100 + col);
        }
        app.tick(u64::from(frame) * 16);
    }
    assert_eq!(scores(&app) - before, 3, "one SetScore per tick");
    assert_eq!(app.history.undo_len(), 1);
}

#[test]
fn release_applies_the_pending_position() {
    let mut app = app();
    down(&mut app, 10);
    drag(&mut app, 30);
    up(&mut app, 30);
    assert_eq!(bpm(&app), 130.0);
    assert!(app.ui.drag.is_none() && app.ui.pending_drag.is_none());
}

#[test]
fn ignored_when_overlay_command_text_small_or_disabled() {
    let probe = |app: &mut App| {
        down(app, 10);
        drag(app, 40);
        up(app, 40);
        (bpm(app), app.history.undo_len())
    };
    let mut app = app();
    assert_eq!(probe(&mut app), (140.0, 1), "the probe works when active");

    let mut help = self::app();
    press(&mut help, "?");
    assert_eq!(probe(&mut help), (120.0, 0), "help overlay");

    let mut picker = self::app();
    press(&mut picker, "p");
    assert!(picker.ui.picker.is_some());
    assert_eq!(probe(&mut picker), (120.0, 0), "picker overlay");

    let mut command = self::app();
    press(&mut command, ":");
    assert_eq!(probe(&mut command), (120.0, 0), "command mode");

    let mut small = self::app();
    small.set_viewport(crate::Viewport {
        too_small: true,
        ..crate::Viewport::default()
    });
    assert_eq!(probe(&mut small), (120.0, 0), "terminal too small");

    let mut off = self::app();
    off.set_mouse(false);
    assert_eq!(probe(&mut off), (120.0, 0), "mouse off");
}

#[test]
fn text_entry_ignores_the_pointer() {
    let mut app = app();
    press(&mut app, "3");
    press(&mut app, "enter");
    assert_eq!(app.ui.mode, crate::Mode::Text);
    down(&mut app, 10);
    assert!(app.ui.drag.is_none());
    assert_eq!(bpm(&app), 120.0);
}

#[test]
fn esc_cancels_a_drag_and_keeps_redo_and_dirty_state() {
    let mut app = app();
    type_command(&mut app, "bpm 90");
    press(&mut app, "u");
    assert!(app.history.can_redo());
    let (dirty, shown) = (app.dirty, status(&app));
    down(&mut app, 10);
    drag(&mut app, 50);
    app.tick(16);
    assert_eq!(bpm(&app), 150.0);
    assert!(!app.history.can_redo(), "the redo stack is set aside");
    press(&mut app, "esc");
    assert_eq!(bpm(&app), 120.0);
    assert!(app.history.can_redo(), "redo is restored");
    assert_eq!(app.dirty, dirty);
    assert_eq!(app.history.undo_len(), 0);
    assert!(app.ui.drag.is_none() && !app.history.gesture_open());
    assert_eq!(status(&app), shown, "cancel shows no message of its own");
}

#[test]
fn a_drag_that_ends_where_it_began_leaves_no_step() {
    let mut app = app();
    let before = app.project.clone();
    down(&mut app, 20);
    drag(&mut app, 60);
    app.tick(16);
    assert_ne!(app.project, before);
    assert!(app.dirty);
    drag(&mut app, 20); // column 20 is the song's own 120 bpm
    up(&mut app, 20);
    assert_eq!(app.project, before);
    assert_eq!(app.history.undo_len(), 0);
    assert!(!app.dirty, "the dirty flag is as before the press");

    let mut app = self::app();
    let before = app.project.clone();
    down(&mut app, 20);
    up(&mut app, 20);
    assert_eq!(app.project, before);
    assert_eq!(app.history.undo_len(), 0);
    assert!(!app.dirty);
}

#[test]
fn another_key_commits_the_drag_first() {
    let mut app = app();
    down(&mut app, 10);
    drag(&mut app, 30);
    press(&mut app, "j");
    assert_eq!(bpm(&app), 130.0, "the pending position was applied");
    assert!(app.ui.drag.is_none());
    assert_eq!(app.history.undo_len(), 1);
}

#[test]
fn a_new_press_cancels_a_drag_whose_release_was_lost() {
    let mut app = app();
    down(&mut app, 10);
    drag(&mut app, 30);
    app.tick(16);
    down(&mut app, 12);
    assert_eq!(bpm(&app), 120.0);
    assert_eq!(app.history.undo_len(), 0);
    assert!(app.ui.drag.is_some(), "the new press opened its own drag");
}

#[test]
fn a_resize_cancels_the_drag() {
    let mut app = app();
    down(&mut app, 10);
    drag(&mut app, 30);
    app.tick(16);
    app.set_viewport(crate::Viewport {
        roll_cols: 77,
        ..crate::Viewport::default()
    });
    assert_eq!(bpm(&app), 120.0);
    assert!(app.ui.drag.is_none() && !app.history.gesture_open());
}

#[test]
fn startup_and_toggle_status_texts() {
    let mut app = app();
    app.init_mouse(true);
    assert_eq!(status(&app), "Mouse on: :mouse off to select text");
    assert!(app.mouse_enabled());

    type_command(&mut app, "mouse off");
    assert_eq!(
        status(&app),
        "Mouse off: terminal text selection restored (a wheel may act as arrow keys)"
    );
    assert!(!app.mouse_enabled());
    type_command(&mut app, "mouse");
    assert_eq!(status(&app), "Mouse off");
    type_command(&mut app, "mouse on");
    assert_eq!(status(&app), "Mouse on");
    assert!(app.mouse_enabled());
    type_command(&mut app, "mouse");
    assert_eq!(status(&app), "Mouse on");

    let mut quiet = self::app();
    quiet.init_mouse(false);
    assert!(!quiet.mouse_enabled());
    assert_eq!(status(&quiet), "", "--no-mouse shows no hint");
}

#[test]
fn drag_cancelled_on_mouse_off_and_load() {
    let mut app = app();
    down(&mut app, 10);
    drag(&mut app, 30);
    app.tick(16);
    app.set_mouse(false);
    assert_eq!(bpm(&app), 120.0);
    assert!(app.ui.drag.is_none() && !app.history.gesture_open());

    // Loading another song drops an open drag and keeps the mouse setting.
    let mut app = self::app();
    down(&mut app, 10);
    drag(&mut app, 30);
    assert!(app.ui.drag.is_some() && app.ui.pending_drag.is_some());
    app.load_project(default_song(), None);
    assert!(app.ui.drag.is_none() && app.ui.pending_drag.is_none());
    assert!(!app.history.gesture_open());
    assert!(app.mouse_enabled());
    app.set_mouse(false);
    app.load_project(default_song(), None);
    assert!(!app.mouse_enabled());
}

#[test]
fn a_second_press_on_the_same_cell_within_350_ms_is_a_double_click() {
    let mut app = app();
    let double = |app: &mut App, ms: u64, col: u16| {
        app.set_now_ms(ms);
        let p = at(PointerKind::Down(Button::Left), col);
        app.note_click(p)
    };
    assert!(!double(&mut app, 1000, 4));
    assert!(double(&mut app, 1350, 4), "350 ms is inside the window");
    assert!(
        !double(&mut app, 1400, 4),
        "a double click clears the record"
    );
    assert!(!double(&mut app, 1751, 4), "351 ms after 1400 is outside");
    assert!(double(&mut app, 2101, 4), "350 ms after 1751 is inside");
    assert!(!double(&mut app, 2200, 4), "the record was cleared");
    assert!(!double(&mut app, 2300, 5), "another cell");
}

#[test]
fn the_wheel_and_the_other_buttons_start_nothing_yet() {
    let mut app = app();
    app.dispatch_pointer(at(PointerKind::Wheel(crate::Wheel::Down), 3));
    app.dispatch_pointer(at(PointerKind::Down(Button::Right), 3));
    assert!(app.ui.drag.is_none());
}
