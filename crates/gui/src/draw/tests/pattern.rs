//! The Pattern screen: notes, keys and lines lie where the hit-test has them,
//! or at their exact time inside those cells.

use app_core::{LANE_ROWS, RollGeom, RollView, Target, hit_roll};

use super::*;

fn pattern(size: (u16, u16)) -> (App, Grid) {
    let (mut app, grid) = demo(size.0, size.1);
    app.dispatch(Action::ScreenPattern);
    (app, grid)
}

/// The default song's track as a drum track, with a kick on the first step.
pub(super) fn drums(grid: Grid) -> App {
    let mut app = App::new();
    app.set_viewport(grid.viewport());
    app.dispatch(Action::ScreenPattern);
    app.dispatch(Action::PickerOpen);
    // `Drum Kit` is the last entry; the picker stops there.
    for _ in 0..40 {
        app.dispatch(Action::PickerDown);
    }
    app.dispatch(Action::PickerConfirm);
    app.dispatch(Action::NoteToggle);
    app
}

fn geom(grid: Grid) -> RollGeom {
    RollGeom::new(grid.areas().body, LANE_ROWS)
}

/// The x of a time in the window.
fn x_of(grid: Grid, roll: &RollView, tick: i64) -> f32 {
    let col = (tick - roll.scroll_tick) as f32 / roll.ticks_per_col as f32;
    grid.at(f32::from(geom(grid).grid().x) + col, 0.0).x
}

/// The blocks of every note's colour that lie on the grid.
fn note_blocks(picture: &Picture, grid: Grid, roll: &RollView) -> Vec<Rect> {
    let room = grid.rect(geom(grid).grid()).expand(0.5);
    let mut colours: Vec<Color32> = roll
        .notes
        .iter()
        .map(|n| theme::velocity(n.velocity))
        .collect();
    colours.sort_by_key(Color32::to_array);
    colours.dedup();
    let blocks = colours.into_iter().flat_map(|c| picture.blocks(c));
    let blocks: Vec<Rect> = blocks.collect();
    for block in &blocks {
        assert!(room.contains_rect(*block), "{block:?} outside {room:?}");
    }
    blocks
}

#[test]
fn every_note_is_drawn_at_its_time_over_the_cells_that_take_its_clicks() {
    for size in SIZES {
        let (app, grid) = pattern(size);
        let view = app.view();
        let roll = &view.roll;
        assert!(roll.notes.len() >= 3, "{} notes", roll.notes.len());
        let blocks = note_blocks(&Picture::of(&view, grid), grid, roll);
        assert_eq!(blocks.len(), roll.notes.len());
        let mut cut = 0;
        for note in &roll.notes {
            let row = grid.at(0.0, f32::from(geom(grid).grid().y + u16::from(note.row)));
            let left = x_of(grid, roll, note.start_ticks.max(roll.scroll_tick));
            let near = |r: &&Rect| (r.left() - left).abs() < 1.0 && (r.top() - row.y).abs() < 2.0;
            let block = blocks.iter().find(near).expect("a block for the note");
            if note.cut_right {
                cut += 1;
            } else {
                let right = x_of(grid, roll, note.end_ticks);
                assert!((block.right() - right).abs() < 1.0, "{note:?} {block:?}");
            }
            let cell = grid.cell_at(block.center());
            let hit = hit_roll(&geom(grid), roll, (cell.x, cell.y));
            let Some(Target::RollNote { id, .. }) = hit else {
                panic!("{hit:?} at {cell:?}");
            };
            assert_eq!(id, note.id);
        }
        assert!(cut < roll.notes.len());
    }
}

#[test]
fn a_note_ends_where_it_ends_and_never_vanishes() {
    let (app, grid) = pattern((100, 30));
    let mut view = app.view();
    let roll = &mut view.roll;
    roll.notes.truncate(1);
    let note = &mut roll.notes[0];
    // Half a column in, and a quarter of one long.
    note.start_ticks = roll.scroll_tick + roll.ticks_per_col * 5 / 2;
    note.end_ticks = note.start_ticks + roll.ticks_per_col / 4;
    (note.cut_left, note.cut_right) = (false, false);
    (note.col, note.width_cols) = (2, 1);
    let start = note.start_ticks;
    let blocks = note_blocks(&Picture::of(&view, grid), grid, &view.roll);
    let [block] = blocks[..] else {
        panic!("{blocks:?}");
    };
    assert!((block.left() - x_of(grid, &view.roll, start)).abs() < 1.0);
    assert!((3.0..4.0).contains(&block.width()), "{block:?}");

    // At the last moment of the window it still has room.
    let roll = &mut view.roll;
    let end = roll.scroll_tick + i64::from(roll.cols) * roll.ticks_per_col;
    roll.notes[0].start_ticks = end - 1;
    roll.notes[0].end_ticks = end + 400;
    roll.notes[0].col = roll.cols - 1;
    let blocks = note_blocks(&Picture::of(&view, grid), grid, &view.roll);
    assert_eq!(blocks.len(), 1);
}

#[test]
fn the_keys_stand_beside_their_rows() {
    for size in SIZES {
        let (app, grid) = pattern(size);
        let view = app.view();
        let picture = Picture::of(&view, grid);
        let keys = geom(grid).keys();
        for (row, y) in view.roll.row_list.iter().zip(keys.y..) {
            let cells = grid.rect(CellRect::new(keys.x, y, keys.w, 1));
            assert!(picture.ink(&row.label, cells).is_some(), "{}", row.label);
        }
    }
}

#[test]
fn the_playhead_moves_between_columns() {
    let (app, grid) = pattern((100, 30));
    let mut view = app.view();
    (view.roll.playhead_col, view.roll.playhead_tick) = (None, None);
    assert!(Picture::of(&view, grid).uprights(theme::RED).is_empty());
    let tick = view.roll.scroll_tick + view.roll.ticks_per_col * 7 / 2;
    view.roll.playhead_col = Some(3);
    view.roll.playhead_tick = Some(tick);
    let lines = Picture::of(&view, grid).uprights(theme::RED);
    let [x] = lines[..] else {
        panic!("{lines:?}");
    };
    assert!((x - x_of(grid, &view.roll, tick)).abs() < 0.5);
}

/// The selection's block covers the cells the view names.
fn assert_selection(app: &App, grid: Grid) {
    let view = app.view();
    let roll = &view.roll;
    let selection = roll.selection.expect("a selection");
    let picture = Picture::of(&view, grid);
    let blocks = picture.blocks(theme::TAB.gamma_multiply(0.6));
    let [block] = blocks[..] else {
        panic!("{blocks:?}");
    };
    let row = |pitch: u8| roll.row_list.iter().position(|r| r.pitch == pitch).unwrap() as u16;
    let (top, bottom) = (row(selection.pitch_hi), row(selection.pitch_lo));
    assert!(bottom > top, "several rows");
    let at = geom(grid).grid();
    let cells = CellRect::new(
        at.x + selection.col_start,
        at.y + top,
        selection.col_end - selection.col_start,
        bottom - top + 1,
    );
    let wanted = grid.rect(cells);
    assert!(wanted.expand(0.5).contains_rect(block) && block.expand(0.5).contains_rect(wanted));
}

#[test]
fn a_selection_covers_its_rows_and_marks_its_notes() {
    let (mut app, grid) = pattern((100, 30));
    app.dispatch(Action::SelectToggle);
    for action in [[Action::CursorRight; 12], [Action::CursorDown; 12]].concat() {
        app.dispatch(action);
    }
    assert_selection(&app, grid);
    let mut view = app.view();
    view.roll.lane.selected_col = None;
    let selected = view.roll.notes.iter().filter(|n| n.selected).count();
    assert!(selected > 0);
    let yellow = Picture::of(&view, grid).blocks(theme::YELLOW);
    assert_eq!(yellow.len(), selected);

    let mut app = drums(grid);
    app.dispatch(Action::SelectToggle);
    app.dispatch(Action::CursorUp);
    app.dispatch(Action::CursorUp);
    assert_selection(&app, grid);
}

#[test]
fn the_ruler_numbers_its_columns() {
    let (app, grid) = pattern((100, 30));
    let view = app.view();
    let row = grid.rect(geom(grid).ruler_row());
    assert_ruler(&Picture::of(&view, grid), row, &view.roll.ruler);
}

#[test]
fn the_cursor_is_outlined_at_its_cells() {
    let (mut app, grid) = pattern((100, 30));
    app.dispatch(Action::CursorRight);
    app.dispatch(Action::CursorDown);
    let mut view = app.view();
    let cursor = view.roll.cursor;
    let row = view
        .roll
        .row_list
        .iter()
        .position(|r| r.pitch == cursor.pitch);
    let at = geom(grid).grid();
    let cells = CellRect::new(
        at.x + cursor.col.unwrap(),
        at.y + row.unwrap() as u16,
        cursor.width_cols,
        1,
    );
    let outlines = Picture::of(&view, grid).outlines(theme::BRIGHT);
    let [outline] = outlines[..] else {
        panic!("{outlines:?}");
    };
    assert!((outline.min - grid.rect(cells).min).length() < 0.5);
    assert!((outline.max - grid.rect(cells).max).length() < 0.5);
    view.roll.cursor.col = None;
    assert!(Picture::of(&view, grid).outlines(theme::BRIGHT).is_empty());
}

#[test]
fn after_the_pattern_there_is_nothing() {
    let (app, grid) = pattern((190, 40));
    let view = app.view();
    assert!(view.roll.end_col.is_some());
    let end = x_of(grid, &view.roll, view.roll.length_ticks);
    let room = grid.rect(geom(grid).grid());
    let blocks = Picture::of(&view, grid).blocks(theme::BACKGROUND);
    let rest = Rect::from_min_max(eframe::egui::pos2(end, room.top()), room.max);
    let covers = |b: &Rect| b.expand(0.5).contains_rect(rest) && (b.left() - end).abs() < 0.5;
    assert!(blocks.iter().any(covers), "{blocks:?} {rest:?}");
}

/// The left edge of what is shaded after the pattern, in columns.
fn shaded_from(view: &ViewSnapshot, grid: Grid) -> f32 {
    let room = grid.rect(geom(grid).grid());
    let blocks = Picture::of(view, grid).blocks(theme::BACKGROUND);
    let rest =
        |b: &&Rect| (b.right() - room.right()).abs() < 0.5 && room.expand(0.5).contains_rect(**b);
    let rest = blocks.iter().find(rest).expect("the shaded rest");
    (rest.left() - room.left()) / grid.cell.x
}

#[test]
fn a_drum_column_that_the_pattern_ends_in_can_still_be_seen() {
    let grid = grid_of(100, 30);
    let mut view = drums(grid).view();
    // Three and a half columns; a press in the fourth is taken.
    let roll = &mut view.roll;
    (roll.length_ticks, roll.ticks_per_col, roll.end_col) = (3_360, 960, Some(4));
    assert!((shaded_from(&view, grid) - 4.0).abs() < 0.05);
    view.roll.drum = None;
    assert!((shaded_from(&view, grid) - 3.5).abs() < 0.05);
}

#[test]
fn a_selection_stops_at_the_end_of_the_pattern() {
    let (mut app, grid) = pattern((190, 40));
    app.dispatch(Action::SelectToggle);
    let mut view = app.view();
    let end = view.roll.end_col.expect("the end on screen");
    view.roll.selection.as_mut().unwrap().col_end = end + 2;
    let blocks = Picture::of(&view, grid).blocks(theme::TAB.gamma_multiply(0.6));
    let [block] = blocks[..] else {
        panic!("{blocks:?}");
    };
    let wanted = x_of(grid, &view.roll, view.roll.length_ticks);
    assert!((block.right() - wanted).abs() < 0.5, "{block:?} {wanted}");
}

#[test]
fn a_short_note_is_drawn_in_the_column_that_takes_its_clicks() {
    let (app, grid) = pattern((100, 30));
    let mut view = app.view();
    let roll = &mut view.roll;
    roll.notes.truncate(1);
    roll.ticks_per_col = 960;
    let note = &mut roll.notes[0];
    // The last sixteenth of the first column.
    (note.start_ticks, note.end_ticks) = (roll.scroll_tick + 900, roll.scroll_tick + 960);
    (note.col, note.width_cols) = (0, 1);
    (note.cut_left, note.cut_right) = (false, false);
    let blocks = note_blocks(&Picture::of(&view, grid), grid, &view.roll);
    let [block] = blocks[..] else {
        panic!("{blocks:?}");
    };
    let column = grid.rect(CellRect {
        w: 1,
        ..geom(grid).grid()
    });
    assert!(
        column.expand(0.1).contains_rect(block),
        "{block:?} {column:?}"
    );
}

#[test]
fn a_note_that_goes_on_out_of_sight_has_square_ends_there() {
    let (app, grid) = pattern((100, 30));
    let mut view = app.view();
    let roll = &mut view.roll;
    roll.notes.truncate(1);
    let width = i64::from(roll.cols) * roll.ticks_per_col;
    let start = roll.scroll_tick;
    for (from, to, cut) in [
        (start - 500, start + 960, (true, false)),
        (start + 960, start + width + 500, (false, true)),
        (start + 960, start + 1920, (false, false)),
    ] {
        let note = &mut view.roll.notes[0];
        (note.start_ticks, note.end_ticks) = (from, to);
        (note.cut_left, note.cut_right) = cut;
        let picture = Picture::of(&view, grid);
        let blocks = note_blocks(&picture, grid, &view.roll);
        assert_eq!(blocks.len(), 1);
        assert_eq!(picture.round_ends(blocks[0]), (!cut.0, !cut.1));
        let left = x_of(grid, &view.roll, from.max(start));
        assert!((blocks[0].left() - left).abs() < 1.0);
    }
}

#[test]
fn the_drum_grid_has_a_line_where_a_step_starts() {
    let grid = grid_of(100, 30);
    let mut view = drums(grid).view();
    let left = grid.rect(geom(grid).grid()).left();
    // Sixteenths, their triplets, and steps finer than a column.
    for (snap, column, wanted) in [
        (240, 120, [0.0, 2.0, 4.0, 6.0]),
        (160, 120, [0.0, 1.0, 2.0, 4.0]),
        (240, 480, [0.0, 1.0, 2.0, 3.0]),
    ] {
        (view.roll.snap_ticks, view.roll.ticks_per_col) = (snap, column);
        let lines = Picture::of(&view, grid).uprights(theme::BAR);
        let cols: Vec<f32> = lines.iter().map(|x| (x - left) / grid.cell.x).collect();
        for (col, wanted) in cols.iter().zip(wanted) {
            assert!((col - wanted).abs() < 0.05, "{snap} {column}: {cols:?}");
        }
        assert!(cols.len() >= 4);
    }
}

#[test]
fn the_lane_shows_that_it_has_the_keys_and_its_note() {
    let (app, grid) = pattern((100, 30));
    let mut view = app.view();
    let area = geom(grid).lane_area();
    let title = grid.rect(CellRect::new(area.x, area.y, 5, 1));
    let picture = Picture::of(&view, grid);
    assert_eq!(picture.ink(" vel", title), Some(theme::DIM));
    let col = view.roll.lane.bars.iter().position(|b| *b > 0).unwrap();
    view.roll.lane.selected_col = Some(col as u16);
    view.roll.lane.focused = true;
    let picture = Picture::of(&view, grid);
    assert_eq!(picture.ink(" vel", title), Some(theme::YELLOW));
    assert_eq!(picture.blocks(theme::YELLOW).len(), 1);
}

#[test]
fn drum_hits_fill_the_column_they_are_pressed_in() {
    for (cols, rows) in SIZES {
        let grid = grid_of(cols, rows);
        let view = drums(grid).view();
        let roll = &view.roll;
        let picture = Picture::of(&view, grid);
        assert!(picture.shows("drums  step"));
        assert!(picture.shows("Kick"));
        let blocks = note_blocks(&picture, grid, roll);
        let ([hit], [block]) = (&roll.notes[..], &blocks[..]) else {
            panic!("{blocks:?} for {:?}", roll.notes);
        };
        assert!((block.width() - grid.cell.x).abs() < 1.5, "{block:?}");
        let cell = grid.cell_at(block.center());
        let at = geom(grid).grid();
        assert_eq!(
            (cell.x, cell.y),
            (at.x + hit.col, at.y + u16::from(hit.row))
        );
    }
}

#[test]
fn a_muted_pad_is_dim_and_a_warning_is_in_the_title() {
    let grid = grid_of(100, 30);
    let mut view = drums(grid).view();
    let drum = view.roll.drum.as_mut().unwrap();
    (drum.no_clip, drum.outside) = (true, 2);
    // Not the cursor's row, which has colours of its own.
    let kick = view.roll.cursor.pitch;
    let y = view.roll.row_list.iter().position(|r| r.pitch != kick);
    let y = y.unwrap();
    view.roll.row_list[y].muted = true;
    let label = view.roll.row_list[y].label.clone();
    let picture = Picture::of(&view, grid);
    assert!(picture.shows("no clip on this track"));
    assert!(picture.shows("2 notes outside the kit"));
    let keys = geom(grid).keys();
    let cells = grid.rect(CellRect::new(keys.x, keys.y + y as u16, keys.w, 1));
    assert_eq!(picture.ink(&label, cells), Some(theme::MUTED));
}

#[test]
fn the_velocity_bars_stand_under_their_notes() {
    for size in SIZES {
        let (app, grid) = pattern(size);
        let mut view = app.view();
        view.roll.lane.selected_col = None;
        let lane = grid.rect(geom(grid).lane_area());
        let bars = Picture::of(&view, grid).blocks(theme::CYAN);
        let bars: Vec<Rect> = bars
            .into_iter()
            .filter(|b| lane.contains_rect(*b))
            .collect();
        let heights = view.roll.lane.bars.iter().filter(|b| **b > 0);
        assert_eq!(bars.len(), heights.clone().count());
        assert!(!bars.is_empty());
        let columns = view.roll.lane.bars.iter().enumerate();
        let columns = columns.filter(|(_, b)| **b > 0).map(|(col, _)| col);
        for (bar, col) in bars.iter().zip(columns) {
            let left = f32::from(geom(grid).grid().x) + col as f32;
            assert!((bar.center().x - (left + 0.5) * grid.cell.x).abs() < 0.5);
        }
        for (bar, eighths) in bars.iter().zip(heights) {
            let height = f32::from(*eighths) * grid.cell.y / 8.0;
            assert!((bar.height() - height).abs() < 0.5, "{bar:?} {eighths}");
            assert!((bar.bottom() - lane.bottom()).abs() < 0.5);
        }
    }
}

#[test]
fn a_song_without_a_pattern_says_so() {
    let (app, grid) = pattern((100, 30));
    let mut view = app.view();
    view.roll.pattern_name = None;
    assert!(Picture::of(&view, grid).shows("This song has no pattern."));
}

/// Notes and lines keep to the grid.
fn assert_inside(view: &ViewSnapshot, grid: Grid) {
    let picture = Picture::of(view, grid);
    note_blocks(&picture, grid, &view.roll);
    let room = grid.rect(geom(grid).grid()).x_range();
    for x in picture.uprights(theme::BAR) {
        assert!(room.contains(x), "{x} outside {room:?}");
    }
}

#[test]
fn every_zoom_stays_inside_the_grid() {
    let zooms = [[Action::RollZoomOut; 8], [Action::RollZoomIn; 8]].concat();
    for size in SIZES {
        let (mut app, grid) = pattern(size);
        for zoom in &zooms {
            app.dispatch(*zoom);
            assert_inside(&app.view(), grid);
        }
    }
}
