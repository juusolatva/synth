//! The drum step grid rendered into a `TestBackend`, at both sizes the layout
//! is checked at.

use super::tests::{assert_named_colours, assert_shows, render_buffer, render_view, rows};
use super::viewport;
use app_core::{Action, App};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};

const SIZES: [(u16, u16); 2] = [(100, 30), (120, 36)];
/// The screen row of the first pad: transport (3), tabs, border and ruler.
const TOP: u16 = 6;
/// The screen column of the grid: border and key column.
const LEFT: u16 = 6;
const HIT: &str = "\u{2588}";

/// The default song's track as a drum track, on a `w` x `h` terminal.
fn drum_app(w: u16, h: u16) -> App {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, w, h)));
    app.dispatch(Action::PickerOpen);
    // `Drum Kit` is the last entry; the picker stops there.
    for _ in 0..20 {
        app.dispatch(Action::PickerDown);
    }
    app.dispatch(Action::PickerConfirm);
    app
}

/// Kicks on the first two beats, the cursor left on the second.
fn with_kicks(mut app: App) -> App {
    app.dispatch(Action::NoteToggle);
    for _ in 0..4 {
        app.dispatch(Action::CursorRight);
    }
    app.dispatch(Action::NoteToggle);
    app
}

#[test]
fn the_pads_sit_at_the_top_with_hits_beats_and_bars() {
    for (w, h) in SIZES {
        let view = with_kicks(drum_app(w, h)).view();
        let buffer = render_buffer(&view, w, h);
        assert_named_colours(&buffer);
        let text = rows(&buffer);
        for (row, name) in ["Crash", "O Hat", "C Hat", "Snare", "Kick "]
            .iter()
            .enumerate()
        {
            let line = &text[usize::from(TOP) + row];
            assert!(line.starts_with(&format!("\u{2502}{name}")), "{w}: {line}");
        }
        // Nothing under the last pad but the border, down to the lane.
        let below = &text[usize::from(TOP) + 5];
        assert_eq!(below.trim_matches(['\u{2502}', ' ']), "", "{w}");
        let symbol = |col: u16, row: u16| buffer[(LEFT + col, TOP + row)].symbol().to_owned();
        assert_eq!(symbol(0, 4), HIT);
        assert_eq!(symbol(1, 4), " ", "a hit is one column, however long");
        assert_eq!(symbol(2, 4), "\u{b7}", "the next step");
        assert_eq!(symbol(0, 0), "\u{2503}", "bar line");
        assert_eq!(symbol(8, 0), "\u{2502}", "beat line");
        assert_eq!(symbol(32, 0), "\u{2503}", "the second bar");
        // Dots on every row's steps.
        for row in 0..5 {
            assert_eq!(symbol(2, row), "\u{b7}", "row {row}");
        }
        // No black-key styling on the names (C#2 would be a black key).
        let names = |row: u16| (buffer[(1, TOP + row)].fg, buffer[(1, TOP + row)].bg);
        assert!((0..4).all(|row| names(row) == (Color::Black, Color::Gray)));
        // The cursor covers the step, reversed, also over a hit.
        for col in [8, 9] {
            let cell = &buffer[(LEFT + col, TOP + 4)];
            assert!(cell.modifier.contains(Modifier::REVERSED), "col {col}");
        }
        assert!(
            !buffer[(LEFT + 10, TOP + 4)]
                .modifier
                .contains(Modifier::REVERSED)
        );
        assert_shows(
            &text.join("\n"),
            &["Pattern 1  drums  step 1/16", "Kick step 5/64 vel 100"],
        );
    }
}

#[test]
fn triplet_steps_all_get_a_dot_and_coarse_zooms_keep_the_lines() {
    for (w, h) in SIZES {
        let mut app = drum_app(w, h);
        // 1/16 to 1/8T: steps of 2 2/3 columns.
        app.dispatch(Action::RollSnapPrev);
        let buffer = render_buffer(&app.view(), w, h);
        let row: String = (0..9).map(|c| buffer[(LEFT + c, TOP)].symbol()).collect();
        // The bar line and cursor, then steps starting in columns 2 and 5.
        assert_eq!(
            &row.chars().skip(2).collect::<String>(),
            "\u{b7}  \u{b7}  \u{2502}",
            "{row}"
        );
        for _ in 0..3 {
            app.dispatch(Action::RollZoomOut);
        }
        let text = render_view(&app.view(), w, h);
        assert_shows(&text, &["Kick ", "\u{2503}", "\u{2502}"]);
    }
}

#[test]
fn the_playhead_column_and_a_scrolled_pattern_show() {
    for (w, h) in SIZES {
        let mut app = with_kicks(drum_app(w, h));
        let mut view = app.view();
        view.roll.playhead_col = Some(5);
        let buffer = render_buffer(&view, w, h);
        for row in 0..5 {
            assert_eq!(buffer[(LEFT + 5, TOP + row)].bg, Color::DarkGray);
        }
        // Zoomed in, four bars do not fit: the cursor at the end scrolls.
        app.dispatch(Action::RollZoomIn);
        for _ in 0..3 {
            app.dispatch(Action::CursorPageRight);
        }
        app.dispatch(Action::NoteToggle);
        let view = app.view();
        assert!(view.roll.scroll_tick > 0);
        let col = view.roll.cursor.col.expect("cursor in view");
        let buffer = render_buffer(&view, w, h);
        assert_eq!(buffer[(LEFT + col, TOP + 4)].symbol(), "\u{2592}");
        assert!(rows(&buffer)[usize::from(TOP) + 4].contains("Kick"));
    }
}

#[test]
fn the_title_warns_about_what_will_not_sound() {
    let app = drum_app(100, 30);
    let mut view = app.view();
    let drum = view.roll.drum.as_mut().expect("the grid");
    (drum.no_clip, drum.outside) = (true, 3);
    assert_shows(
        &render_view(&view, 100, 30),
        &["drums  step 1/16  no clip on this track  3 notes outside the kit"],
    );
    view.roll.drum.as_mut().expect("the grid").outside = 1;
    assert_shows(&render_view(&view, 100, 30), &["1 note outside the kit"]);
}
