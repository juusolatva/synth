//! The automation panel under the Arrangement, rendered into a
//! `TestBackend` at the minimum size and at the size of a large window.

use super::tests::{assert_named_colours, render_buffer, rows};
use super::viewport;
use app_core::{Action, App, ArrGeom, AutoGeom, KeyChord};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use std::path::Path;

const SIZES: [(u16, u16); 2] = [(100, 30), (190, 40)];
fn press(app: &mut App, keys: &str) {
    for key in keys.split_whitespace() {
        app.dispatch_key(key.parse::<KeyChord>().unwrap());
    }
}

/// The default song with three lanes on its track: a fader lane (a ramp, then
/// a held step), a muted send lane of a return the track does not send to,
/// with a long name, and a muted cutoff lane.
fn song() -> App {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/ui/automation.song.ron");
    let project = app_core::load_song(Path::new(path)).expect("the song with lanes");
    App::with_project(project, None)
}

fn plain() -> App {
    App::with_project(app_core::default_song(), None)
}

fn arr(mut app: App, (w, h): (u16, u16)) -> App {
    app.set_viewport(viewport(Rect::new(0, 0, w, h)));
    app.dispatch(Action::ScreenArrangement);
    app
}

fn panel_of((w, h): (u16, u16)) -> AutoGeom {
    let body = viewport(Rect::new(0, 0, w, h)).body;
    ArrGeom::new(body).with_automation().automation().unwrap()
}

fn draw(app: &App, (w, h): (u16, u16)) -> Buffer {
    render_buffer(&app.view(), w, h)
}

/// The text of the cells of `area` on its row `row`.
fn text(buf: &Buffer, area: app_core::CellRect, row: u16) -> String {
    (area.x..area.x + area.w)
        .map(|x| buf[(x, area.y + row)].symbol())
        .collect()
}

fn is_braille(symbol: &str) -> bool {
    symbol
        .chars()
        .any(|c| ('\u{2801}'..='\u{28ff}').contains(&c))
}

#[test]
fn the_panel_shows_the_title_the_names_and_the_graph() {
    for size in SIZES {
        let mut app = arr(song(), size);
        press(&mut app, "A");
        let buf = draw(&app, size);
        let panel = panel_of(size);
        let title = text(&buf, panel.title(), 0);
        let whole = "\u{2500} Automation  Fader  -60.0 dB  -inf dB .. 6.0 dB  snap 1/16 \u{2500}";
        assert!(title.starts_with(whole), "{size:?}: {title}");
        assert!(title.ends_with('\u{2500}'), "{size:?}: {title}");
        assert_eq!(text(&buf, panel.lanes(), 0).trim_end(), ">Fader");
        assert_eq!(text(&buf, panel.lanes(), 2).trim_end(), " Filter cutoff");
        let graph = panel.graph();
        // -60 dB is near the foot, 6 dB at the top, 0 dB under it.
        assert_eq!(buf[(graph.x, graph.y + graph.h - 1)].symbol(), "\u{25cf}");
        assert_eq!(buf[(graph.x + 16, graph.y)].symbol(), "\u{25a0}", "held");
        assert_eq!(buf[(graph.x + 32, graph.y + 1)].symbol(), "\u{25cf}");
        let ramp = (graph.x + 1..graph.x + 16)
            .filter(|x| (graph.y..graph.y + graph.h).any(|y| is_braille(buf[(*x, y)].symbol())))
            .count();
        assert_eq!(ramp, 15, "{size:?}: the line has no gaps");
        for x in graph.x + 17..graph.x + 32 {
            assert!(is_braille(buf[(x, graph.y)].symbol()), "held at the top");
        }
        let last = graph.x + graph.w - 1;
        assert!(is_braille(buf[(last, graph.y + 1)].symbol()), "flat on");
        assert_named_colours(&buf);
    }
}

#[test]
fn the_tracks_above_the_panel_stay_clear_of_it() {
    for (size, tracks) in [((100, 30), 7), ((190, 40), 10)] {
        let mut app = arr(song(), size);
        for _ in 0..12 {
            press(&mut app, ": t r a c k enter");
        }
        press(&mut app, "A");
        let shown = app.view().arrangement.unwrap().tracks.len();
        assert_eq!(shown, tracks, "{size:?}");
        let out = rows(&draw(&app, size));
        let title_row = usize::from(panel_of(size).title().y);
        assert!(out[title_row].contains("Automation"), "{size:?}");
        let above = out[..title_row].join("\n");
        assert!(above.contains("13 Track 13"), "the cursor row: {above}");
        let below = out[title_row..].join("\n");
        assert!(!below.contains("Track"), "{size:?}: {below}");
    }
}

#[test]
fn the_cursor_and_the_playhead_are_columns_through_the_graph() {
    let size = (100, 30);
    let mut app = arr(song(), size);
    press(&mut app, "A l l");
    let mut view = app.view();
    let arr = view.arrangement.as_mut().unwrap();
    arr.playhead_col = Some(9);
    assert_eq!(arr.cursor_col, Some(4));
    let buf = render_buffer(&view, size.0, size.1);
    let graph = panel_of(size).graph();
    for y in graph.y..graph.y + graph.h {
        let marks = |col: u16| buf[(graph.x + col, y)].modifier;
        assert!(marks(4).contains(Modifier::REVERSED | Modifier::BOLD));
        assert!(marks(9).contains(Modifier::REVERSED));
        assert!(!marks(5).contains(Modifier::REVERSED));
    }
}

#[test]
fn the_title_is_marked_while_the_panel_has_the_keys() {
    let size = (100, 30);
    let mut app = arr(song(), size);
    press(&mut app, "A");
    let title = panel_of(size).title();
    let cell = |app: &App| draw(app, size)[(title.x + 3, title.y)].clone();
    assert!(cell(&app).modifier.contains(Modifier::REVERSED));
    assert_eq!(cell(&app).fg, Color::Yellow);
    press(&mut app, "esc");
    assert!(!cell(&app).modifier.contains(Modifier::REVERSED));
}

#[test]
fn a_muted_lane_is_dimmed_in_the_list_and_the_graph() {
    for size in SIZES {
        let mut app = arr(song(), size);
        press(&mut app, "A } }");
        let buf = draw(&app, size);
        let panel = panel_of(size);
        let title = text(&buf, panel.title(), 0);
        assert!(title.contains("Filter cutoff  800 Hz"), "{title}");
        assert!(title.contains("snap 1/16  off "), "{title}");
        let names = panel.lanes();
        assert_eq!(buf[(names.x + 1, names.y + 2)].fg, Color::DarkGray);
        assert_ne!(buf[(names.x + 1, names.y)].fg, Color::DarkGray);
        let graph = panel.graph();
        let line: Vec<Color> = (graph.y..graph.y + graph.h)
            .flat_map(|y| (graph.x..graph.x + graph.w).map(move |x| (x, y)))
            .filter(|at| is_braille(buf[*at].symbol()))
            .map(|at| buf[at].fg)
            .collect();
        assert!(!line.is_empty());
        assert!(line.iter().all(|c| *c == Color::DarkGray), "{size:?}");
        assert_named_colours(&buf);
    }
}

#[test]
fn a_track_without_lanes_says_so() {
    for size in SIZES {
        let mut app = arr(plain(), size);
        press(&mut app, "A");
        let buf = draw(&app, size);
        let panel = panel_of(size);
        let title = text(&buf, panel.title(), 0);
        assert!(title.contains(" Automation  snap 1/16 "), "{title}");
        let graph = text(&buf, panel.graph(), 0);
        assert_eq!(graph.trim_end(), "No automation on this track.");
        assert_eq!(text(&buf, panel.lanes(), 0).trim(), "");
    }
}

/// The longest names must leave the whole of the rest of the title.
#[test]
fn a_long_title_cuts_the_name_only() {
    let size = (100, 30);
    let mut app = arr(song(), size);
    press(&mut app, "A }");
    let buf = draw(&app, size);
    let title = text(&buf, panel_of(size).title(), 0);
    let end = "\u{2026}  -inf dB  -inf dB .. 6.0 dB  snap 1/16  off  no such send \u{2500}";
    assert!(title.ends_with(end), "{title}");
    let names = panel_of(size).lanes();
    assert_eq!(text(&buf, names, 1), ">Send xxxxxxx\u{2026} ");
}
