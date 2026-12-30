//! The marks of the Arrangement that are finer than a cell, against app-core's
//! hit-test.

use app_core::{ArrangementView, LoopEnd, Target, hit_arr, hit_auto};

use super::*;

fn arrangement(view: &ViewSnapshot) -> &ArrangementView {
    view.arrangement.as_ref().expect("the Arrangement")
}

/// The x of `tick` in the window.
fn x_of(grid: &Grid, arr: &ArrangementView, tick: i64) -> f32 {
    let lanes = ArrGeom::new(grid.areas().body).lanes();
    let col = (tick - arr.scroll_tick) as f32 / arr.ticks_per_col as f32;
    grid.at(f32::from(lanes.x) + col, 0.0).x
}

#[test]
fn the_loop_is_drawn_to_the_tick_and_taken_by_its_marks() {
    let (app, grid) = demo(100, 30);
    let mut view = app.view();
    // Neither end is at a column.
    let ticks = (1_000, 5_130);
    let arr = view.arrangement.as_mut().unwrap();
    arr.loop_ticks = Some(ticks);
    let picture = Picture::of(&view, grid);
    let arr = arrangement(&view);
    let (start, end) = (x_of(&grid, arr, ticks.0), x_of(&grid, arr, ticks.1));

    let row = ArrGeom::new(grid.areas().body).ruler_row().y;
    let ruler = grid.at(0.0, f32::from(row)).y;
    let on_ruler = |r: &Rect| (r.top() - ruler).abs() < 3.0;
    let mut marks = picture.blocks(theme::CYAN);
    marks.retain(on_ruler);
    assert_eq!(marks.len(), 2, "{marks:?}");
    assert!((marks[0].left() - start).abs() < 0.1, "{marks:?} {start}");
    assert!((marks[1].right() - end).abs() < 0.1, "{marks:?} {end}");

    let geom = ArrGeom::new(grid.areas().body);
    for (mark, wanted) in marks.iter().zip([LoopEnd::Start, LoopEnd::End]) {
        let mark = mark.shrink(0.1);
        for corner in [mark.left_top(), mark.right_bottom()] {
            let hit = hit_arr(&geom, arr, grid.spot_at(corner));
            assert_eq!(hit, Some(Target::ArrLoopMarker(wanted)));
        }
    }
}

#[test]
fn an_automation_point_is_drawn_where_it_is_taken_and_on_the_line() {
    let (mut app, grid) = demo(100, 30);
    // A lane of the first level with a few points at different heights.
    type_keys(&mut app, "4A");
    for keys in ["lllkkk", "lljjjjjj"] {
        type_keys(&mut app, keys);
        type_keys(&mut app, "n");
    }
    let view = app.view();
    let arr = arrangement(&view);
    let auto = arr.automation.as_ref().expect("the panel");
    assert!(auto.points.len() >= 2, "{:?}", auto.points);
    let picture = Picture::of(&view, grid);
    let points = picture.discs(theme::YELLOW);
    assert_eq!(points.len(), auto.points.len());

    let curves = picture.curves(theme::CYAN);
    let line = curves.iter().max_by_key(|c| c.len()).expect("the line");
    let geom = ArrGeom::new(grid.areas().body).with_automation();
    for (drawn, point) in points.iter().zip(&auto.points) {
        let centre = drawn.center();
        assert!((centre.x - x_of(&grid, arr, point.tick)).abs() < 0.1);
        let hit = hit_auto(&geom, arr, grid.spot_at(centre));
        assert_eq!(hit, Some(Target::AutoPoint { tick: point.tick }));
        let off = line.iter().map(|p| p.distance(centre));
        let off = off.fold(f32::INFINITY, f32::min);
        assert!(off < 1.5, "the line passes {off} points away");
    }
}
