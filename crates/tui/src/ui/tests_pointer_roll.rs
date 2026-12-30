//! The Pattern's pointer gestures against the rendered screen (M12b S5): the
//! cells the renderer draws a note's start, its last cell and an empty
//! lattice dot in are the cells that hit a note, its resize edge and a
//! grid cell, and the key gutter, ruler and lane hit nothing.

use super::tests_pointer_common::{Probe, Size, T100, T120, viewport_for};
use app_core::{
    App, Button, KEY_WIDTH, KeyChord, LANE_ROWS, Modifiers, NotePart, Pointer, PointerKind,
    RollGeom, Target, hit_roll,
};

const NOTE_START: &str = "\u{2588}";
const NOTE_BODY: &str = "\u{2592}";
const DOT: &str = "\u{b7}";

fn press_keys(app: &mut App, keys: &[&str]) {
    for key in keys {
        app.dispatch_key(key.parse::<KeyChord>().unwrap());
    }
}

/// A Pattern screen with a note at tick 0 on C4 and one at tick 480 two
/// semitones up; the cursor rests on an empty cell.
fn roll_app(size: Size) -> App {
    let mut app = App::new();
    app.set_viewport(viewport_for(size));
    press_keys(
        &mut app,
        &[
            "enter", "l", "l", "k", "k", "enter", "l", "l", "l", "l", "j",
        ],
    );
    app
}

fn hit_at(app: &App, size: Size, at: (u16, u16)) -> Option<Target> {
    let body = viewport_for(size).body;
    hit_roll(&RollGeom::new(body, LANE_ROWS), &app.view().roll, at)
}

/// The cells of the roll's grid (not the lane, the keys or the transport)
/// that show `symbol`.
fn cells_with(probe: &Probe, size: Size, symbol: &str) -> Vec<(u16, u16)> {
    let grid = RollGeom::new(viewport_for(size).body, LANE_ROWS).grid();
    (grid.y..grid.y + grid.h)
        .flat_map(|y| (grid.x..grid.x + grid.w).map(move |x| (x, y)))
        .filter(|&(x, y)| probe.buffer[(x, y)].symbol() == symbol)
        .collect()
}

/// Every note start glyph hits a note body, the second cell of the
/// two-column note its resize edge.
fn check_note_cells(app: &App, probe: &Probe, size: Size, tag: &str) {
    let starts = cells_with(probe, size, NOTE_START);
    assert_eq!(starts.len(), 2, "{tag}: two note starts drawn");
    for &(x, y) in &starts {
        let Some(Target::RollNote { part, pitch, .. }) = hit_at(app, size, (x, y)) else {
            panic!("{tag}: the start glyph at {x},{y} is not a note");
        };
        assert_eq!(part, NotePart::Body, "{tag}");
        assert_eq!(probe.buffer[(x + 1, y)].symbol(), NOTE_BODY, "{tag}");
        let last = hit_at(app, size, (x + 1, y));
        let Some(Target::RollNote {
            part, pitch: p2, ..
        }) = last
        else {
            panic!("{tag}: the last cell is not a note");
        };
        assert_eq!((part, p2), (NotePart::End, pitch), "{tag}");
    }
}

/// A grid cell is a note exactly where a note glyph is drawn, and every
/// lattice dot is an empty cell.
fn check_grid_cells(app: &App, probe: &Probe, size: Size, tag: &str) {
    let grid = RollGeom::new(viewport_for(size).body, LANE_ROWS).grid();
    for y in grid.y..grid.y + grid.h {
        for x in grid.x..grid.x + grid.w {
            let drawn = matches!(probe.buffer[(x, y)].symbol(), NOTE_START | NOTE_BODY);
            let hit = matches!(hit_at(app, size, (x, y)), Some(Target::RollNote { .. }));
            assert_eq!(hit, drawn, "{tag}: cell {x},{y}");
        }
    }
    let dots = cells_with(probe, size, DOT);
    assert!(!dots.is_empty(), "{tag}");
    for (x, y) in dots {
        let hit = hit_at(app, size, (x, y));
        assert!(
            matches!(hit, Some(Target::RollCell { .. })),
            "{tag}: dot {x},{y}"
        );
    }
}

/// The key gutter, the ruler row, the velocity lane and the transport hit
/// nothing.
fn check_chrome_cells(app: &App, size: Size, tag: &str) {
    let geom = RollGeom::new(viewport_for(size).body, LANE_ROWS);
    let grid = geom.grid();
    let first_key = geom.inner().x;
    for x in first_key..first_key + KEY_WIDTH {
        assert_eq!(hit_at(app, size, (x, grid.y)), None, "{tag}: key {x}");
    }
    let ruler = (grid.x + 4, geom.ruler_row().y);
    assert_eq!(hit_at(app, size, ruler), None, "{tag}");
    let lane = geom.lane_area();
    for y in lane.y..lane.y + lane.h {
        assert_eq!(hit_at(app, size, (grid.x + 4, y)), None, "{tag}: lane {y}");
    }
    assert_eq!(hit_at(app, size, (0, 0)), None, "{tag}: the transport");
}

#[test]
fn roll_hit_roundtrip_100x30_120x36() {
    for size in [T100, T120] {
        let tag = format!("{}x{}", size.w, size.h);
        let app = roll_app(size);
        let probe = Probe::new(&app, size);
        assert_eq!(app.view().roll.notes.len(), 2, "{tag}");
        check_note_cells(&app, &probe, size, &tag);
        check_grid_cells(&app, &probe, size, &tag);
        check_chrome_cells(&app, size, &tag);
    }
}

/// A double click on an empty cell of the rendered roll adds a note whose
/// start glyph is drawn on that very cell.
#[test]
fn roll_double_click_draws_the_new_note_under_the_pointer() {
    let size = T100;
    let mut app = roll_app(size);
    let probe = Probe::new(&app, size);
    let dot = cells_with(&probe, size, DOT)
        .into_iter()
        .find(|&(x, y)| y > 8 && x > 20 && hit_at(&app, size, (x, y)).is_some())
        .expect("an empty lattice cell");
    for _ in 0..2 {
        for kind in [
            PointerKind::Down(Button::Left),
            PointerKind::Up(Button::Left),
        ] {
            app.dispatch_pointer(Pointer {
                kind,
                col: dot.0,
                row: dot.1,
                mods: Modifiers::default(),
                within: None,
            });
        }
    }
    let after = Probe::new(&app, size);
    assert_eq!(app.view().roll.notes.len(), 3);
    let starts = cells_with(&after, size, NOTE_START);
    assert!(starts.contains(&dot) || after.buffer[dot].symbol() == NOTE_BODY);
    app.dispatch_key("u".parse::<KeyChord>().unwrap());
    assert_eq!(app.view().roll.notes.len(), 2);
}
