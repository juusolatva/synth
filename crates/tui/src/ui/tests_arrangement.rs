//! The Arrangement screen rendered into a `TestBackend`.

use super::tests::{assert_named_colours, assert_shows, render_buffer, render_view, rows};
use super::{MIN_HEIGHT, MIN_WIDTH, viewport};
use app_core::{Action, App, KeyChord, ViewSnapshot};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use unicode_width::UnicodeWidthStr;

/// Where clip column `col` is: border and the 15-cell header come first.
fn x_of(col: u16) -> u16 {
    1 + 15 + col
}

/// The first track's clip row: transport (3), tabs (1), border (1), ruler (1).
const CLIP_ROW: u16 = 6;
const RULER_ROW: u16 = 5;

fn press(app: &mut App, keys: &str) {
    for c in keys.chars() {
        app.dispatch_key(KeyChord::char(c));
    }
}

/// An app on the Arrangement screen sized for `w` x `h`.
fn arr_app(w: u16, h: u16) -> App {
    let mut app = App::new();
    app.set_viewport(viewport(Rect::new(0, 0, w, h)));
    app.dispatch(Action::ScreenArrangement);
    app
}

fn render(app: &App) -> (ViewSnapshot, Buffer) {
    let view = app.view();
    let buffer = render_buffer(&view, 120, 36);
    (view, buffer)
}

#[test]
fn arrangement_draws_track_headers_and_ruler() {
    let (_, buffer) = render(&arr_app(120, 36));
    let rows = rows(&buffer);
    assert_shows(&rows.join("\n"), &["Arrangement", "snap bar", "1 Track 1"]);
    let ruler = &rows[usize::from(RULER_ROW)];
    assert!(ruler.contains('1') && ruler.contains('2'), "{ruler}");
    let first: Vec<char> = ruler.chars().collect();
    assert_eq!(first[usize::from(x_of(0))], '1', "bar 1 at the clip origin");
    assert_eq!(
        first[usize::from(x_of(32))],
        '2',
        "a bar is 32 columns at zoom 120"
    );
    let status = rows.last().unwrap();
    assert!(
        status.contains("clip: Pattern 1 (bar 1.1, 4 bars)"),
        "{status}"
    );
}

#[test]
fn clip_label_shows_pattern_name() {
    let (_, buffer) = render(&arr_app(120, 36));
    let row = &rows(&buffer)[usize::from(CLIP_ROW)];
    assert!(row.contains("Pattern 1"), "{row}");
    let cell = &buffer[(x_of(2), CLIP_ROW)];
    assert_eq!(cell.bg, Color::Cyan, "the first track's colour");
}

#[test]
fn clip_edges_use_eighth_blocks() {
    // Zoom 960 ticks per column: a clip of 1.5 beats ends half way into column 1.
    let mut project = app_core::default_song();
    project.tracks[0].clips[0].length = 1440;
    let mut app = App::with_project(project, None);
    app.set_viewport(viewport(Rect::new(0, 0, 120, 36)));
    app.dispatch(Action::ScreenArrangement);
    for _ in 0..3 {
        press(&mut app, "Z");
    }
    let (view, buffer) = render(&app);
    assert_eq!(view.arrangement.unwrap().ticks_per_col, 960);
    assert_eq!(
        buffer[(x_of(1), CLIP_ROW)].symbol(),
        "\u{258c}",
        "half a column"
    );
    assert_eq!(
        buffer[(x_of(0), CLIP_ROW)].bg,
        Color::Cyan,
        "full block cells keep the colour"
    );
    assert_eq!(
        buffer[(x_of(2), CLIP_ROW)].symbol(),
        " ",
        "nothing past the clip end"
    );
    assert_eq!(
        buffer[(x_of(4), CLIP_ROW)].symbol(),
        "\u{2502}",
        "the next bar line"
    );
}

#[test]
fn playhead_column_is_reverse_video() {
    let (mut view, _) = render(&arr_app(120, 36));
    view.transport.playing = true;
    view.arrangement.as_mut().unwrap().playhead_col = Some(5);
    let buffer = render_buffer(&view, 120, 36);
    for y in [CLIP_ROW, CLIP_ROW + 1] {
        assert!(
            buffer[(x_of(5), y)].modifier.contains(Modifier::REVERSED),
            "row {y}"
        );
        assert!(
            !buffer[(x_of(4), y)].modifier.contains(Modifier::REVERSED),
            "row {y}"
        );
        assert!(
            !buffer[(x_of(6), y)].modifier.contains(Modifier::REVERSED),
            "row {y}"
        );
    }
}

#[test]
fn loop_span_marked_on_ruler() {
    let mut app = arr_app(120, 36);
    app.dispatch(Action::ScreenArrangement);
    let mut view = app.view();
    view.arrangement.as_mut().unwrap().loop_cols = Some((32, 64));
    let buffer = render_buffer(&view, 120, 36);
    let reversed = |col| {
        buffer[(x_of(col), RULER_ROW)]
            .modifier
            .contains(Modifier::REVERSED)
    };
    assert!(!reversed(31) && reversed(32) && reversed(63) && !reversed(64));
    view.arrangement.as_mut().unwrap().loop_cols = Some((-10, 3));
    let buffer = render_buffer(&view, 120, 36);
    let reversed = |col| {
        buffer[(x_of(col), RULER_ROW)]
            .modifier
            .contains(Modifier::REVERSED)
    };
    assert!(
        reversed(0) && reversed(2) && !reversed(3),
        "clamped at the left edge"
    );
}

#[test]
fn cursor_is_a_reversed_cell_on_the_cursor_track() {
    let mut app = arr_app(120, 36);
    press(&mut app, "l");
    let (view, buffer) = render(&app);
    let col = view.arrangement.unwrap().cursor_col.unwrap();
    assert_eq!(col, 32);
    assert!(
        buffer[(x_of(col), CLIP_ROW)]
            .modifier
            .contains(Modifier::REVERSED)
    );
    assert!(
        !buffer[(x_of(col + 1), CLIP_ROW)]
            .modifier
            .contains(Modifier::REVERSED)
    );
}

#[test]
fn arrangement_named_colours_only() {
    let mut app = arr_app(120, 36);
    for _ in 0..3 {
        app.dispatch_key(":".parse().unwrap());
        for c in "track".chars() {
            app.dispatch_key(KeyChord::char(c));
        }
        app.dispatch_key("enter".parse().unwrap());
    }
    let mut view = app.view();
    view.arrangement.as_mut().unwrap().playhead_col = Some(3);
    view.arrangement.as_mut().unwrap().loop_cols = Some((2, 9));
    view.arrangement.as_mut().unwrap().tracks[0].muted = true;
    assert_named_colours(&render_buffer(&view, 120, 36));
}

#[test]
fn arrangement_fits_100x30() {
    let v = viewport(Rect::new(0, 0, 100, 30));
    assert_eq!(v.arr_cols, 100 - 2 - 15);
    assert_eq!(
        v.arr_tracks,
        (30 - 5 - 3) / 2,
        "body 25 rows, border and ruler 3"
    );
    assert_eq!(viewport(Rect::new(0, 0, 10, 2)).arr_tracks, 0);
    let mut app = arr_app(100, 30);
    for _ in 0..12 {
        app.dispatch_key(":".parse().unwrap());
        for c in "track".chars() {
            app.dispatch_key(KeyChord::char(c));
        }
        app.dispatch_key("enter".parse().unwrap());
    }
    let view = app.view();
    let arr = view.arrangement.as_ref().unwrap();
    assert_eq!(arr.tracks.len(), 11, "the rows that fit");
    let buffer = render_buffer(&view, MIN_WIDTH, MIN_HEIGHT);
    let text = rows(&buffer).join("\n");
    assert_shows(&text, &["3 Track 3", "13 Track 13"]);
    assert!(
        !text.contains("1 Track 1\n"),
        "scrolled past the first tracks"
    );
}

#[test]
fn arrangement_with_a_tiny_window_does_not_panic() {
    let app = arr_app(120, 36);
    render_view(&app.view(), 1, 1);
    render_view(&app.view(), 16, 6);
}

#[test]
fn wide_track_names_stay_inside_the_header() {
    let lanes_of = |name: &str| {
        let mut project = app_core::default_song();
        project.tracks[0].name = name.to_owned();
        // No clip: a spilled name would otherwise hide under the clip block.
        project.tracks[0].clips.clear();
        let mut app = App::with_project(project, None);
        app.set_viewport(viewport(Rect::new(0, 0, 120, 36)));
        app.dispatch(Action::ScreenArrangement);
        let (_, buffer) = render(&app);
        (x_of(0)..x_of(30))
            .map(|x| buffer[(x, CLIP_ROW)].clone())
            .collect::<Vec<_>>()
    };
    let wide = "\u{6f22}".repeat(12);
    assert_eq!(lanes_of(&wide), lanes_of("x"));
}

/// The clip row's cell symbols across the clip, with the first pattern named `name`.
fn clip_row_symbols(name: &str) -> Vec<String> {
    let mut project = app_core::default_song();
    project.patterns[0].name = name.to_owned();
    let mut app = App::with_project(project, None);
    app.set_viewport(viewport(Rect::new(0, 0, 120, 36)));
    app.dispatch(Action::ScreenArrangement);
    let (_, buffer) = render(&app);
    (x_of(0)..x_of(30))
        .map(|x| buffer[(x, CLIP_ROW)].symbol().to_owned())
        .collect()
}

#[test]
fn wide_clip_names_use_one_cell_per_char() {
    let symbols = clip_row_symbols("\u{6f22}\u{5b57}a\u{1f600}b");
    assert!(
        symbols.iter().all(|s| s.width() <= 1),
        "no wide symbol: {symbols:?}"
    );
    // Wide and emoji chars are replaced, the neighbours are not skipped.
    assert_eq!(symbols[..5].concat(), "??a?b");
}

#[test]
fn control_chars_in_clip_names_are_not_drawn() {
    let symbols = clip_row_symbols("\u{1b}]0;x\u{7}");
    assert!(
        symbols.iter().all(|s| s.chars().all(|c| !c.is_control())),
        "{symbols:?}"
    );
    assert_eq!(symbols[..5].concat(), " ]0;x");
}
