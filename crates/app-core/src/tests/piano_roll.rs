//! The piano roll's editing: snap, zoom, note length and move, Visual
//! selection, yank and paste, follow.

use project::timing::Tick;

use super::{app_with_notes, note, note_pitches, press, status, type_command};
use crate::action::ActionKind;
use crate::{Action, App, ClipNote, Mode, Scope, Screen, default_song};

/// `(start, length)` of every note of the edited pattern, in pattern order.
fn spans(app: &App) -> Vec<(Tick, Tick)> {
    app.edited_pattern()
        .unwrap()
        .notes
        .iter()
        .map(|n| (n.start, n.length))
        .collect()
}

/// Three 1/16 notes on C4 (60), D4 (62) and E4 (64), a step apart; the cursor
/// starts on the highest (E4, tick 0).
fn three_notes() -> App {
    app_with_notes(
        vec![
            note(1, 0, 240, 64),
            note(2, 240, 240, 62),
            note(3, 480, 240, 60),
        ],
        80,
    )
}

/// Selects the rectangle of `three_notes` that holds all of them.
fn select_all(app: &mut App) {
    press(app, "v");
    press(app, "l");
    press(app, "l");
    press(app, "j");
    press(app, "j");
    press(app, "j");
    press(app, "j");
}

#[test]
fn snap_change_refloors_cursor() {
    let mut app = App::recording(default_song());
    press(&mut app, "l");
    assert_eq!(app.ui.roll.cursor_tick, 240);
    press(&mut app, ","); // 1/16T = 160
    assert_eq!(
        (app.ui.roll.snap_ticks(), app.ui.roll.cursor_tick),
        (160, 160)
    );
    press(&mut app, ".");
    press(&mut app, ".");
    assert_eq!(app.view().roll.snap_label, "1/8T");
    assert_eq!(app.ui.roll.cursor_tick, 0, "160 floors to 0 on a 1/8T grid");
    for _ in 0..20 {
        press(&mut app, ",");
    }
    assert_eq!(app.view().roll.snap_label, "1/64", "stops at the finest");
    for _ in 0..20 {
        press(&mut app, ".");
    }
    assert_eq!(app.view().roll.snap_label, "1/4", "stops at the coarsest");
}

#[test]
fn toggle_adds_note_with_snap_length() {
    let mut app = App::recording(default_song());
    press(&mut app, ".");
    press(&mut app, ".");
    assert_eq!(app.view().roll.snap_label, "1/8");
    press(&mut app, "enter");
    assert_eq!(spans(&app), [(0, 480)]);
}

#[test]
fn toggle_removes_note_under_cursor_even_mid_note() {
    let mut app = app_with_notes(vec![note(1, 0, 960, 60)], 80);
    press(&mut app, "l");
    press(&mut app, "l");
    assert_eq!(app.ui.roll.cursor_tick, 480);
    press(&mut app, "enter");
    assert!(spans(&app).is_empty());
}

#[test]
fn toggle_and_longer_stop_at_next_same_pitch_note() {
    let mut app = app_with_notes(vec![note(1, 0, 240, 60), note(2, 720, 240, 60)], 80);
    // Longer: 240 -> 480 -> 720 (the next note), then blocked.
    for _ in 0..3 {
        press(&mut app, ">");
    }
    assert_eq!(spans(&app)[0], (0, 720));
    assert!(status(&app).contains("Note blocked"), "{}", status(&app));
    // A new note at 480 would be a 1/8 long and cannot fit before 720.
    let mut app = app_with_notes(vec![note(1, 720, 240, 60)], 80);
    app.ui.roll.cursor_tick = 480;
    press(&mut app, ".");
    press(&mut app, ".");
    app.ui.roll.cursor_tick = 480;
    press(&mut app, "enter");
    assert_eq!(spans(&app), [(720, 240)], "refused: only 240 of 480 fit");
    assert!(status(&app).contains("Note blocked"));
}

#[test]
fn note_longer_shorter_is_one_undo_step_when_held() {
    let mut app = App::recording(default_song());
    press(&mut app, "enter");
    app.set_now_ms(1000);
    for _ in 0..3 {
        press(&mut app, ">");
        app.set_now_ms(app.now_ms + 50);
    }
    assert_eq!(spans(&app), [(0, 960)]);
    press(&mut app, "<");
    assert_eq!(spans(&app), [(0, 720)]);
    press(&mut app, "u");
    assert_eq!(spans(&app), [(0, 240)], "all four presses are one step");
    press(&mut app, "<");
    assert_eq!(spans(&app), [(0, 240)], "never below one snap");
}

#[test]
fn note_move_blocked_at_pattern_start_and_pitch_limits() {
    let mut app = app_with_notes(vec![note(1, 0, 240, 127)], 80);
    assert_eq!(app.ui.roll.cursor_pitch, 127);
    for key in ["shift-left", "shift-up"] {
        press(&mut app, key);
        assert_eq!(note_pitches(&app), [(0, 127, 90)], "{key} is blocked");
        assert!(status(&app).contains("Note blocked"), "{key}");
    }
    press(&mut app, "shift-right");
    press(&mut app, "shift-down");
    assert_eq!(note_pitches(&app), [(240, 126, 90)]);
    assert_eq!(
        (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch),
        (240, 126),
        "the cursor follows the note"
    );
    let mut low = app_with_notes(vec![note(1, 0, 240, 0)], 80);
    press(&mut low, "shift-down");
    assert_eq!(note_pitches(&low), [(0, 0, 90)]);
    let last = 15_360 - 240;
    let mut end = app_with_notes(vec![note(1, last, 240, 60)], 80);
    end.ui.roll.cursor_tick = last;
    press(&mut end, "shift-right");
    assert_eq!(spans(&end), [(last, 240)], "the pattern end blocks it");
}

#[test]
fn selection_rect_move_is_one_group() {
    let mut app = three_notes();
    select_all(&mut app);
    app.set_now_ms(1000);
    press(&mut app, "shift-right");
    app.set_now_ms(1050);
    press(&mut app, "shift-up");
    assert_eq!(
        note_pitches(&app),
        [(240, 65, 90), (480, 63, 90), (720, 61, 90)]
    );
    assert_eq!(app.ui.mode, Mode::Visual, "still selecting");
    press(&mut app, "u");
    assert_eq!(
        note_pitches(&app),
        [(0, 64, 90), (240, 62, 90), (480, 60, 90)],
        "both presses were one undo step"
    );
}

#[test]
fn selection_delete_undo_restores_all() {
    let mut app = three_notes();
    select_all(&mut app);
    press(&mut app, "x");
    assert!(spans(&app).is_empty());
    assert_eq!(app.ui.mode, Mode::Normal);
    press(&mut app, "u");
    assert_eq!(spans(&app).len(), 3);
}

#[test]
fn selection_velocity_and_length_apply_to_all_selected_notes() {
    let mut app = three_notes();
    select_all(&mut app);
    press(&mut app, "]");
    press(&mut app, ">");
    let vels: Vec<u8> = note_pitches(&app).iter().map(|n| n.2).collect();
    assert_eq!(vels, [98, 98, 98]);
    assert_eq!(spans(&app), [(0, 480), (240, 480), (480, 480)]);
}

#[test]
fn yank_in_visual_esc_paste_in_normal_at_cursor() {
    let mut app = three_notes();
    select_all(&mut app);
    press(&mut app, "y");
    assert_eq!(app.ui.mode, Mode::Normal, "yank returns to normal");
    assert_eq!(app.ui.roll.clipboard.len(), 3);
    assert_eq!(
        app.ui.roll.clipboard[0],
        ClipNote {
            dt_ticks: 0,
            dpitch: 0,
            length_ticks: 240,
            velocity: 90,
            pitch: 64,
        }
    );
    press(&mut app, "esc"); // a no-op in Normal mode
    app.ui.roll.cursor_tick = 960;
    app.ui.roll.cursor_pitch = 70;
    press(&mut app, "ctrl-p");
    let pasted: Vec<_> = note_pitches(&app).into_iter().skip(3).collect();
    assert_eq!(
        pasted,
        [(960, 70, 90), (1200, 68, 90), (1440, 66, 90)],
        "the top-left corner lands on the cursor"
    );
    assert!(
        status(&app).contains("Pasted 3, dropped 0"),
        "{}",
        status(&app)
    );
    press(&mut app, "u");
    assert_eq!(spans(&app).len(), 3, "one undo step");
}

#[test]
fn paste_past_pattern_end_drops_and_reports() {
    let mut app = three_notes();
    app.ui.roll.clipboard = vec![
        ClipNote {
            dt_ticks: 0,
            dpitch: 0,
            length_ticks: 240,
            velocity: 100,
            pitch: 0,
        },
        ClipNote {
            dt_ticks: 480,
            dpitch: 0,
            length_ticks: 240,
            velocity: 100,
            pitch: 0,
        },
    ];
    app.ui.roll.cursor_tick = 15_360 - 240;
    press(&mut app, "ctrl-p");
    assert_eq!(app.edited_pattern().unwrap().notes.len(), 4);
    assert!(
        status(&app).contains("Pasted 1, dropped 1"),
        "{}",
        status(&app)
    );
}

#[test]
fn paste_drops_out_of_range_pitches() {
    let mut app = three_notes();
    app.ui.roll.clipboard = vec![
        ClipNote {
            dt_ticks: 0,
            dpitch: -10,
            length_ticks: 240,
            velocity: 100,
            pitch: 0,
        },
        ClipNote {
            dt_ticks: 0,
            dpitch: 5,
            length_ticks: 240,
            velocity: 100,
            pitch: 0,
        },
    ];
    app.ui.roll.cursor_pitch = 125;
    app.ui.roll.cursor_tick = 960;
    press(&mut app, "ctrl-p");
    assert_eq!(note_pitches(&app).len(), 4, "only pitch 115 was kept");
    assert!(
        status(&app).contains("Pasted 1, dropped 1"),
        "{}",
        status(&app)
    );
    // An empty paste says so and changes nothing.
    app.ui.roll.clipboard.clear();
    press(&mut app, "ctrl-p");
    assert!(status(&app).contains("Nothing to paste"));
}

#[test]
fn enter_and_ctrl_p_are_inert_in_visual() {
    let mut app = three_notes();
    app.ui.roll.clipboard = vec![ClipNote {
        dt_ticks: 0,
        dpitch: 0,
        length_ticks: 240,
        velocity: 100,
        pitch: 0,
    }];
    press(&mut app, "v");
    for key in ["enter", "ctrl-p", "p"] {
        press(&mut app, key);
        assert_eq!(spans(&app).len(), 3, "{key} changed the notes");
        assert_eq!(app.ui.mode, Mode::Visual, "{key} left visual");
        assert!(app.ui.picker.is_none(), "{key} opened the picker");
    }
}

#[test]
fn visual_falls_back_to_normal_movement() {
    let mut app = three_notes();
    press(&mut app, "v");
    assert_eq!(app.ui.mode, Mode::Visual);
    press(&mut app, "l");
    press(&mut app, "j");
    assert_eq!(
        (app.ui.roll.cursor_tick, app.ui.roll.cursor_pitch),
        (240, 63)
    );
    assert_eq!(app.ui.roll.anchor, Some((0, 64)), "the anchor stays");
    assert!(
        app.view().status.starts_with("VISUAL"),
        "{}",
        app.view().status
    );
    // The same chord is a normal-mode binding that Visual does not override.
    press(&mut app, "F");
    assert!(!app.ui.follow);
}

#[test]
fn esc_leaves_visual() {
    let mut app = three_notes();
    press(&mut app, "v");
    press(&mut app, "esc");
    assert_eq!((app.ui.mode, app.ui.roll.anchor), (Mode::Normal, None));
    press(&mut app, "v");
    press(&mut app, "v");
    assert_eq!((app.ui.mode, app.ui.roll.anchor), (Mode::Normal, None));
    press(&mut app, "esc");
    assert_eq!(app.ui.mode, Mode::Normal, "esc in normal mode does nothing");
}

#[test]
fn screen_change_leaves_visual() {
    for key in ["1", "3", "tab"] {
        let mut app = three_notes();
        press(&mut app, "v");
        press(&mut app, key);
        assert_eq!(
            (app.ui.mode, app.ui.roll.anchor),
            (Mode::Normal, None),
            "{key}"
        );
        assert_ne!(app.ui.screen, Screen::Pattern, "{key}");
    }
}

#[test]
fn undo_in_visual_drops_selection() {
    let mut app = three_notes();
    press(&mut app, "x");
    press(&mut app, "v");
    press(&mut app, "u");
    assert_eq!((app.ui.mode, app.ui.roll.anchor), (Mode::Normal, None));
    press(&mut app, "v");
    press(&mut app, "ctrl-r");
    assert_eq!((app.ui.mode, app.ui.roll.anchor), (Mode::Normal, None));
}

#[test]
fn command_line_leaves_visual() {
    let mut app = three_notes();
    press(&mut app, "v");
    press(&mut app, ":");
    assert_eq!((app.ui.mode, app.ui.roll.anchor), (Mode::Command, None));
    press(&mut app, "esc");
    assert_eq!(app.ui.mode, Mode::Normal);
    press(&mut app, "v");
    type_command(&mut app, "bars 4");
    assert_eq!((app.ui.mode, app.ui.roll.anchor), (Mode::Normal, None));
}

#[test]
fn pattern_change_leaves_visual() {
    let mut p = default_song();
    let mut second = p.patterns[0].clone();
    second.id = project::ids::PatternId(9);
    p.patterns.push(second);
    let mut app = App::recording(p);
    press(&mut app, "v");
    press(&mut app, "}");
    assert_eq!((app.ui.mode, app.ui.roll.anchor), (Mode::Normal, None));
}

#[test]
fn zoom_keeps_cursor_column() {
    let mut app = App::recording(default_song());
    app.set_viewport(crate::Viewport {
        roll_cols: 80,
        ..crate::Viewport::default()
    });
    press(&mut app, "L");
    let before = app.view().roll;
    assert_eq!((before.cursor.col, before.ticks_per_col), (Some(32), 120));
    press(&mut app, "z");
    let zoomed = app.view().roll;
    assert_eq!((zoomed.ticks_per_col, zoomed.cursor.col), (60, Some(32)));
    assert_eq!(zoomed.scroll_tick % 60, 0);
    assert_eq!(zoomed.cursor.width_cols, 4, "a 1/16 is 240 ticks");
    press(&mut app, "Z");
    let back = app.view().roll;
    assert_eq!(
        (back.ticks_per_col, back.cursor.col, back.scroll_tick),
        (120, Some(32), 0)
    );
    // Out at the far end stops at the widest zoom.
    for _ in 0..10 {
        press(&mut app, "Z");
    }
    assert_eq!(app.view().roll.ticks_per_col, 960);
}

#[test]
fn every_new_pattern_action_is_bound() {
    let km = crate::Keymap::default_keymap();
    let pattern = [
        Action::RollSnapNext,
        Action::RollSnapPrev,
        Action::RollZoomIn,
        Action::RollZoomOut,
        Action::NoteLonger,
        Action::NoteShorter,
        Action::NoteMoveLeft,
        Action::NoteMoveRight,
        Action::NoteMoveUp,
        Action::NoteMoveDown,
        Action::SelectToggle,
        Action::SelectCancel,
        Action::SelectDelete,
        Action::Yank,
        Action::Paste,
    ];
    for action in pattern {
        assert!(km.is_bound(action), "{action}");
        assert_eq!(action.scope_kind(), ActionKind::Pattern, "{action}");
    }
    for action in [Action::Noop, Action::NormalMode, Action::FollowToggle] {
        assert!(km.is_bound(action), "{action}");
        assert_eq!(action.scope_kind(), ActionKind::Global, "{action}");
    }
    assert_eq!(Action::ParamNext.scope_kind(), ActionKind::Instrument);
    // Visual-only bindings are listed in the help for the Pattern screen.
    let visual = km.bindings(Mode::Visual, Scope::Pattern);
    assert!(
        visual
            .iter()
            .any(|(c, a)| c.to_string() == "y" && *a == Action::Yank)
    );
}

#[test]
fn follow_toggle_works_on_pattern_screen() {
    let mut app = App::recording(default_song());
    assert_eq!(app.ui.screen, Screen::Pattern);
    let view = app.view();
    assert!(view.roll.follow && view.transport.follow);
    press(&mut app, "F");
    let view = app.view();
    assert!(!view.roll.follow && !view.transport.follow);
    assert!(status(&app).contains("Follow off"));
    press(&mut app, "F");
    assert!(app.view().roll.follow);
}

#[test]
fn bars_command_reports_notes_past_new_end() {
    let mut app = App::recording(default_song());
    for _ in 0..3 {
        press(&mut app, "L"); // bar 4
    }
    press(&mut app, "enter");
    type_command(&mut app, "bars 2");
    assert!(
        status(&app).contains("1 notes are past the new end"),
        "{}",
        status(&app)
    );
    assert_eq!(
        app.edited_pattern().unwrap().notes.len(),
        1,
        "the note is kept"
    );
    app.set_now_ms(60_000); // the old message has expired
    type_command(&mut app, "bars 4");
    assert!(!status(&app).contains("past the new end"));
}

#[test]
fn the_view_marks_cursor_selection_and_selected_notes() {
    let mut app = three_notes();
    let view = app.view().roll;
    assert_eq!(
        (view.cursor.col, view.cursor.width_cols, view.cursor.pitch),
        (Some(0), 2, 64)
    );
    assert_eq!(view.cursor.note_velocity, Some(90));
    assert!(view.selection.is_none());
    select_all(&mut app);
    let view = app.view().roll;
    let sel = view.selection.expect("a selection");
    // Ticks 0..480 are columns 0..4, pitches 60..=64.
    assert_eq!(
        (sel.col_start, sel.col_end, sel.pitch_lo, sel.pitch_hi),
        (0, 6, 60, 64)
    );
    assert_eq!(view.notes.iter().filter(|n| n.selected).count(), 3);
    assert!(
        app.view().status.contains("3 notes"),
        "{}",
        app.view().status
    );
    press(&mut app, "esc");
    assert!(app.view().roll.notes.iter().all(|n| !n.selected));
}

#[test]
fn the_ruler_marks_bars_and_beats_before_the_pattern_end() {
    let mut app = App::recording(default_song());
    app.set_viewport(crate::Viewport {
        roll_cols: 200,
        ..crate::Viewport::default()
    });
    let roll = app.view().roll;
    let bars: Vec<(u16, &str)> = roll
        .ruler
        .iter()
        .filter(|m| m.kind == crate::RulerKind::Bar)
        .map(|m| (m.col, m.label.as_str()))
        .collect();
    assert_eq!(bars, [(0, "1"), (32, "2"), (64, "3"), (96, "4")]);
    let beats = roll
        .ruler
        .iter()
        .filter(|m| m.kind == crate::RulerKind::Beat)
        .count();
    assert_eq!(beats, 12, "three beats in each of four bars");
    assert_eq!(
        roll.end_col,
        Some(128),
        "the pattern ends inside the window"
    );
}
