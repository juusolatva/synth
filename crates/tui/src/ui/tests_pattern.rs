//! The piano roll rendered into a `TestBackend`.

use super::tests::{
    app_with_steps, assert_named_colours, assert_shows, render_buffer, render_view, rows,
};
use super::{MIN_HEIGHT, MIN_WIDTH, viewport};
use app_core::{Action, App, ViewSnapshot};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

const FULL: &str = "\u{2588}";
const BODY: &str = "\u{2592}";

/// Where the roll's column `col` starts: border, then the five-cell key column.
fn x_of(col: u16) -> u16 {
    1 + 5 + col
}

/// The screen row of the pitch `pitch` in `view`: transport (3), tabs (1),
/// border (1) and ruler (1) come first.
fn y_of(view: &ViewSnapshot, pitch: u8) -> u16 {
    6 + u16::from(view.roll.pitch_top - pitch)
}

fn symbol(buffer: &Buffer, view: &ViewSnapshot, col: u16, pitch: u8) -> String {
    buffer[(x_of(col), y_of(view, pitch))].symbol().to_owned()
}

/// `app_with_steps` rendered at 120x36: notes at ticks 0 and 960 on C4 (the
/// second under the cursor).
fn rendered() -> (ViewSnapshot, Buffer) {
    let view = app_with_steps().view();
    let buffer = render_buffer(&view, 120, 36);
    (view, buffer)
}

#[test]
fn roll_draws_note_blocks_at_snap_columns() {
    let (view, buffer) = rendered();
    let at = |col| symbol(&buffer, &view, col, 60);
    // Zoom 120: a 1/16 note is two columns, the second one a continuation.
    assert_eq!((at(0), at(1)), (FULL.to_owned(), BODY.to_owned()));
    assert_eq!(at(2), "\u{b7}", "an empty cell on the snap lattice");
    assert_eq!(at(3), " ", "between lattice points");
    assert_eq!(at(8), BODY, "the cursor on the second note");
    // Black-key rows have no dots; bars and beats have lines.
    assert_eq!(symbol(&buffer, &view, 2, 61), " ");
    assert_eq!(symbol(&buffer, &view, 0, 62), "\u{2503}", "bar line");
    assert_eq!(symbol(&buffer, &view, 8, 62), "\u{2502}", "beat line");
    let rows = rows(&buffer);
    assert_shows(
        &rows.join("\n"),
        &[
            "Pattern 1  15360 ticks  snap 1/16",
            "C#4",
            "C4 step 5/64 vel 100",
        ],
    );
}

#[test]
fn roll_cursor_is_reversed_cell() {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, 120, 36)));
    let view = app.view();
    let buffer = render_buffer(&view, 120, 36);
    for col in [0, 1] {
        let cell = &buffer[(x_of(col), y_of(&view, 60))];
        assert!(cell.modifier.contains(Modifier::REVERSED), "col {col}");
    }
    let outside = &buffer[(x_of(2), y_of(&view, 60))];
    assert!(!outside.modifier.contains(Modifier::REVERSED));
    // On a note the cursor keeps the note's colour.
    let (view, buffer) = rendered();
    let on_note = &buffer[(x_of(8), y_of(&view, 60))];
    assert!(on_note.modifier.contains(Modifier::REVERSED));
    assert_eq!(on_note.fg, Color::LightCyan);
}

#[test]
fn roll_selection_is_highlighted() {
    let mut app = app_with_steps();
    for action in [Action::SelectToggle, Action::CursorUp, Action::CursorRight] {
        app.dispatch(action);
    }
    let view = app.view();
    let buffer = render_buffer(&view, 120, 36);
    let bg = |col, pitch| buffer[(x_of(col), y_of(&view, pitch))].bg;
    let sel = view.roll.selection.expect("a selection");
    assert!(sel.col_end > sel.col_start + 2, "{sel:?}");
    assert_eq!(bg(sel.col_start, 60), Color::Blue, "inside, lower row");
    assert_eq!(bg(sel.col_start, 61), Color::Blue, "inside, upper row");
    assert_ne!(bg(sel.col_start, 59), Color::Blue, "below the rectangle");
    assert_ne!(bg(sel.col_end, 60), Color::Blue, "right of the rectangle");
    let selected: Vec<_> = view.roll.notes.iter().filter(|n| n.selected).collect();
    assert_eq!(selected.len(), 1);
    assert_eq!(
        buffer[(x_of(selected[0].col), y_of(&view, 60))].fg,
        Color::Yellow
    );
}

#[test]
fn roll_playhead_column() {
    let (mut view, _) = rendered();
    view.transport.playing = true;
    view.roll.playhead_col = Some(5);
    let buffer = render_buffer(&view, 120, 36);
    let bg = |col| buffer[(x_of(col), y_of(&view, 62))].bg;
    assert_eq!(bg(5), Color::DarkGray);
    assert_ne!(bg(4), bg(5));
    assert_eq!(bg(4), bg(6));
}

#[test]
fn piano_keys_black_white_styles() {
    let (view, buffer) = rendered();
    let key = |pitch| &buffer[(1, y_of(&view, pitch))];
    let (black, white) = (key(61), key(62));
    assert_eq!((black.fg, black.bg), (Color::White, Color::Black));
    assert_eq!((white.fg, white.bg), (Color::Black, Color::Gray));
    assert!(key(60).modifier.contains(Modifier::REVERSED), "cursor row");
    let text = rows(&buffer)[usize::from(y_of(&view, 61))].clone();
    assert!(text.contains("C#4"), "{text}");
}

#[test]
fn roll_uses_named_colours_only() {
    let mut app = app_with_steps();
    for action in [Action::SelectToggle, Action::CursorLeft, Action::CursorUp] {
        app.dispatch(action);
    }
    let mut view = app.view();
    view.roll.playhead_col = Some(3);
    assert_named_colours(&render_buffer(&view, 120, 36));
    assert_named_colours(&render_buffer(
        &super::tests::running_view(-3.0, 0.0),
        120,
        36,
    ));
}

#[test]
fn roll_fits_100x30() {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT)));
    assert_eq!(
        viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT)).roll_cols,
        93
    );
    app.dispatch(Action::NoteToggle);
    let out = render_view(&app.view(), MIN_WIDTH, MIN_HEIGHT);
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines.len(), usize::from(MIN_HEIGHT));
    assert!(lines.last().is_some_and(|l| l.contains("q:quit")), "{out}");
    assert_shows(&out, &["C4 ", "snap 1/16", "SNAP 1/16", "FOLLOW"]);
    // The 25 body rows hold 3 rows of chrome (ruler and borders), 18 pitch
    // rows, the lane's separator, 3 bar rows and the bottom border (PLAN.md
    // 6.4 says 18, not the 15 an early draft assumed).
    let view = app.view();
    let reported = viewport(Rect::new(0, 0, MIN_WIDTH, MIN_HEIGHT));
    assert_eq!((reported.roll_rows, reported.lane_rows), (18, 3));
    assert_eq!((view.roll.rows, view.roll.lane.rows), (18, 3));
    let last = u16::from(view.roll.rows);
    assert_eq!(
        6 + last + 1 + 3 + 1,
        MIN_HEIGHT - 1,
        "border then status line"
    );
    assert_shows(&out, &[" vel"]);
}

#[test]
fn lane_draws_eighth_blocks() {
    let mut app = app_with_steps();
    app.set_viewport(viewport(Rect::new(0, 0, 120, 36)));
    let view = app.view();
    let lane = &view.roll.lane;
    assert_eq!(lane.rows, 3);
    let buffer = render_buffer(&view, 120, 36);
    // The lane's rows sit under the last pitch row, after the separator.
    let top = 6 + u16::from(view.roll.rows) + 1;
    let at = |col, row_from_top: u16| buffer[(x_of(col), top + row_from_top)].symbol().to_owned();
    // The note at tick 0 has velocity 100: 19 of 24 eighths, so two full
    // rows below a row of three eighths.
    assert_eq!(lane.bars[0], 19);
    assert_eq!((at(0, 2), at(0, 1)), (FULL.to_owned(), FULL.to_owned()));
    assert_eq!(at(0, 0), "\u{2583}");
    assert_eq!(at(1, 2), " ", "no note starts in column 1");
    // The note under the cursor (tick 960, column 8) is marked in yellow.
    assert_eq!(lane.selected_col, Some(8));
    assert_eq!(buffer[(x_of(8), top + 2)].fg, Color::Yellow);
    assert_eq!(buffer[(x_of(0), top + 2)].fg, Color::Cyan);
    let rows = rows(&buffer);
    assert!(rows[usize::from(top) - 1].contains(" vel"), "separator");
}

#[test]
fn lane_label_shows_the_focus() {
    let mut app = app_with_steps();
    app.set_viewport(viewport(Rect::new(0, 0, 120, 36)));
    let top = 6 + u16::from(app.view().roll.rows);
    let unfocused = render_buffer(&app.view(), 120, 36);
    app.dispatch(Action::LaneFocusToggle);
    let view = app.view();
    assert!(view.roll.lane.focused);
    let focused = render_buffer(&view, 120, 36);
    assert!(!unfocused[(1, top)].modifier.contains(Modifier::REVERSED));
    assert!(focused[(1, top)].modifier.contains(Modifier::REVERSED));
    assert_named_colours(&focused);
}

#[test]
fn roll_scrolls_with_the_cursor() {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, 120, 36)));
    for _ in 0..40 {
        app.dispatch(Action::CursorRight);
    }
    assert!(render_view(&app.view(), 120, 36).contains("step 41/64"));
    assert_eq!(app.view().roll.scroll_tick, 0, "still on the first page");
    for _ in 0..23 {
        app.dispatch(Action::CursorRight);
    }
    let view = app.view();
    assert!(view.roll.scroll_tick > 0, "the window moved");
    let buffer = render_buffer(&view, 120, 36);
    let on_screen = (0..view.roll.cols)
        .filter(|c| {
            buffer[(x_of(*c), y_of(&view, 60))]
                .modifier
                .contains(Modifier::REVERSED)
        })
        .count();
    assert_eq!(on_screen, 2, "the two-column cursor is drawn");
    assert!(render_view(&view, 120, 36).contains("step 64/64"));
}

#[test]
fn the_roll_scrolls_to_the_cursor_row() {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, 120, 36)));
    for _ in 0..4 {
        app.dispatch(Action::CursorOctaveUp);
    }
    let out = render_view(&app.view(), 120, 36);
    assert!(out.contains("C8 "), "cursor at C8 is visible\n{out}");
    assert!(!out.contains("C3 "), "C3 scrolled away\n{out}");
}

/// The help text of a chord list: arrows with shift are drawn short.
fn drawn(chords: &str) -> String {
    chords
        .replace("shift-left", "S-\u{2190}")
        .replace("shift-right", "S-\u{2192}")
        .replace("shift-up", "S-\u{2191}")
        .replace("shift-down", "S-\u{2193}")
        .replace("backspace", "bksp")
        .replace("delete", "del")
}

#[test]
fn help_lists_every_visual_and_lane_binding_at_100x30() {
    let mut app = App::new();
    app.dispatch(Action::HelpToggle);
    let view = app.view();
    let out = render_view(&view, MIN_WIDTH, MIN_HEIGHT);
    let help = view.help.as_ref().expect("help is open");
    assert!(help.total <= help.rows, "{} rows", help.total);
    let groups = &help.groups;
    let titles: Vec<String> = groups.iter().map(app_core::HelpGroup::title).collect();
    assert_eq!(
        titles,
        ["pattern", "pattern (visual)", "lane", "global", "mouse"]
    );
    for group in groups {
        assert_shows(&out, &[&group.title()]);
        for entry in &group.entries {
            // A chord over 14 chars is cut to 13 and an ellipsis.
            let all = drawn(&entry.chords);
            let chords: String = all
                .chars()
                .take(if all.chars().count() > 14 { 13 } else { 14 })
                .collect();
            // A cut description keeps whole words: only its first word is certain.
            let first_word = entry.description.split_whitespace().next().unwrap_or("");
            let start: String = first_word.chars().take(7).collect();
            assert_shows(&out, &[&chords, &start]);
        }
    }
    assert_shows(&out, &["S-\u{2190}", "Copy the", "Leave"]);
}

#[test]
fn roll_draws_no_cursor_or_selection_when_scrolled_away() {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, 120, 36)));
    app.dispatch(Action::SelectToggle);
    let mut view = app.view();
    // The model reports a window the cursor and the selection left.
    view.roll.cursor.col = None;
    view.roll.selection = None;
    let buffer = render_buffer(&view, 120, 36);
    let cols = view.roll.cols;
    for col in [0, cols - 1] {
        let cell = &buffer[(x_of(col), y_of(&view, 60))];
        assert!(
            !cell.modifier.contains(Modifier::REVERSED),
            "cursor at {col}"
        );
        assert_ne!(cell.bg, Color::Blue, "selection at {col}");
    }
}
