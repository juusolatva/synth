//! Pointer gestures of the automation panel: the cursor, adding, moving and
//! deleting points, selecting a lane, undo and Esc, and the wheel.

use project::automation::{AutoLane, AutoPoint, LaneTarget};
use project::dirty::StripParam;

use super::automation_panel::{add_lanes, app_of, cursor, lane, panel, point, strip};
use super::pointer_arr::{BAR, COL, down, drag, gesture, mouse, up};
use super::{press, status};
use crate::auto_state::AutoPanel;
use crate::{App, AutoGeom, Button, Modifiers, Pointer, PointerKind, Target, Wheel, hit_auto};

/// Ticks of the panel's default snap.
const SNAP: i64 = 240;
const SIZES: [(u16, u16); 2] = [(100, 30), (190, 40)];

/// The panel over a fader lane with points on ticks 0, one bar and two bars,
/// and a pan lane after it, not focused.
pub(super) fn auto_app(size: (u16, u16)) -> App {
    let mut app = app_of(size);
    let fader = lane(&[(0, 0.0), (BAR / 2, -12.0), (BAR, -6.0)]);
    add_lanes(
        &mut app,
        &[
            (strip(StripParam::FaderDb), fader),
            (strip(StripParam::Pan), lane(&[(0, 0.0)])),
        ],
    );
    press(&mut app, "A");
    press(&mut app, "esc");
    app
}

fn geom(app: &App) -> AutoGeom {
    app.arr_geom().automation().expect("the panel is open")
}

/// The graph cell of the column of `tick` and of row `row`.
pub(super) fn graph_cell(app: &App, tick: i64, row: u16) -> (u16, u16) {
    let graph = geom(app).graph();
    let col = (tick - app.ui.arr.scroll_tick) / app.ui.arr.ticks_per_col();
    (graph.x + u16::try_from(col).unwrap(), graph.y + row)
}

/// The cell of the drawn point `index` of the shown lane.
pub(super) fn point_cell(app: &App, index: usize) -> (u16, u16) {
    let shown = panel(app).points[index];
    let graph = geom(app).graph();
    (graph.x + shown.col, graph.y + shown.row)
}

/// The cell of lane name `line`.
pub(super) fn name_cell(app: &App, line: u16) -> (u16, u16) {
    let lanes = geom(app).lanes();
    (lanes.x + 1, lanes.y + line)
}

fn fader(app: &App) -> Vec<AutoPoint> {
    let target = strip(StripParam::FaderDb);
    let lane = app.project.tracks[0].lane(&target);
    lane.map(|l| l.points.clone()).unwrap_or_default()
}

fn ticks_and_values(app: &App) -> Vec<(i64, f32)> {
    fader(app).iter().map(|p| (p.tick, p.value)).collect()
}

const START: [(i64, f32); 3] = [(0, 0.0), (BAR / 2, -12.0), (BAR, -6.0)];

fn click(app: &mut App, at: (u16, u16)) {
    gesture(app, at, &[]);
}

fn right_click(app: &mut App, at: (u16, u16)) {
    mouse(app, PointerKind::Down(Button::Right), at);
    mouse(app, PointerKind::Up(Button::Right), at);
}

/// Later than a double click.
fn wait(app: &mut App) {
    let now = app.now_ms + 700;
    app.set_now_ms(now);
}

#[test]
fn a_click_in_the_graph_puts_the_cursor_there_and_focuses_the_panel() {
    for size in SIZES {
        let mut app = auto_app(size);
        let at = graph_cell(&app, 3 * SNAP + COL, 0);
        click(&mut app, at);
        assert!(app.auto_focused(), "{size:?}");
        assert_eq!(cursor(&app), 3 * SNAP, "snapped down");
        assert_eq!(app.history.undo_len(), 0);
        assert_eq!(ticks_and_values(&app), START);
    }
}

#[test]
fn a_click_on_or_beside_a_point_takes_its_tick_also_off_the_grid() {
    let mut app = auto_app((100, 30));
    let target = strip(StripParam::FaderDb);
    // Between two columns' grid lines.
    let lane = lane(&[(0, 0.0), (BAR / 2 + 10, -12.0)]);
    add_lanes(&mut app, &[(target, lane)]);
    let (col, row) = point_cell(&app, 1);
    for dx in [0, 1, 2] {
        wait(&mut app);
        click(&mut app, (col + dx - 1, row));
        assert_eq!(cursor(&app), BAR / 2 + 10, "column {dx}");
    }
    wait(&mut app);
    click(&mut app, (col + 2, row));
    assert_ne!(cursor(&app), BAR / 2 + 10, "two columns away");
    wait(&mut app);
    click(&mut app, (col, row - 1));
    assert_eq!(cursor(&app), BAR / 2, "another row: only the column");
}

#[test]
fn a_click_on_a_lane_name_selects_the_lane() {
    let mut app = auto_app((100, 30));
    let at = name_cell(&app, 1);
    click(&mut app, at);
    assert!(app.auto_focused());
    assert!(panel(&app).title.contains("Pan"), "{}", panel(&app).title);
    wait(&mut app);
    let first = name_cell(&app, 0);
    click(&mut app, first);
    assert!(panel(&app).title.contains("Fader"));
    wait(&mut app);
    let below = name_cell(&app, 4);
    click(&mut app, below);
    assert!(panel(&app).title.contains("Fader"), "no lane there");
}

#[test]
fn a_scrolled_lane_list_selects_the_lane_that_is_shown() {
    let mut app = app_of((100, 30));
    let params = [StripParam::TrimDb, StripParam::FaderDb, StripParam::Pan];
    let mut lanes: Vec<_> = params
        .map(|p| (strip(p), lane(&[(0, 0.0)])))
        .into_iter()
        .collect();
    let keys = ["cutoff_hz", "resonance", "mode", "bypass"];
    lanes.extend(keys.map(|key| (super::automation_panel::of_insert(key), lane(&[(0, 0.0)]))));
    lanes.push((super::automation_panel::send(), lane(&[(0, 0.0)])));
    add_lanes(&mut app, &lanes);
    press(&mut app, "A");
    press(&mut app, "{");
    let (top, selected) = listed(&app);
    assert_eq!(panel(&app).lanes.len(), 7);
    assert!(top > 0, "scrolled");
    assert_eq!(selected, top + 6, "the last lane, in the last row");
    let at = name_cell(&app, 0);
    click(&mut app, at);
    assert_eq!(listed(&app), (top, top), "the name stays on its row");
    click(&mut app, at);
    assert_eq!(listed(&app), (top, top), "also on a second click");
    // The keys move the list only as far as they must.
    press(&mut app, "}");
    assert_eq!(listed(&app), (top, top + 1));
    press(&mut app, "{");
    press(&mut app, "{");
    assert_eq!(listed(&app), (top - 1, top - 1));
    press(&mut app, "}");
    assert_eq!(listed(&app), (top - 1, top));
}

/// Where the first shown lane and the selected one are among the lanes.
fn listed(app: &App) -> (usize, usize) {
    let lanes = panel(app).lanes;
    let selected = lanes.iter().find(|l| l.selected).expect("shown");
    (lanes[0].index, selected.index)
}

#[test]
fn a_double_click_adds_a_point_with_the_value_of_the_row() {
    for size in SIZES {
        let mut app = auto_app(size);
        let bottom = geom(&app).rows() - 1;
        for (tick, row, value) in [(2 * BAR, 0, 6.0), (2 * BAR + BAR / 4, bottom, -120.0)] {
            let at = graph_cell(&app, tick, row);
            wait(&mut app);
            click(&mut app, at);
            assert_eq!(app.ui.auto.panel, AutoPanel::Focused);
            click(&mut app, at);
            let added = fader(&app).into_iter().find(|p| p.tick == tick);
            assert_eq!(added.map(|p| p.value), Some(value), "{size:?} row {row}");
        }
        assert_eq!(app.history.undo_len(), 2);
        press(&mut app, "u");
        press(&mut app, "u");
        assert_eq!(ticks_and_values(&app), START);
    }
}

#[test]
fn a_double_click_over_a_points_tick_adds_nothing() {
    let mut app = auto_app((100, 30));
    let at = graph_cell(&app, BAR, 0);
    click(&mut app, at);
    click(&mut app, at);
    assert_eq!(ticks_and_values(&app), START);
    assert_eq!(status(&app), "There is a point here already");
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn dragging_a_point_moves_it_in_time_and_value_as_one_step() {
    for size in SIZES {
        let mut app = auto_app(size);
        let mut held = fader(&app);
        held[1].hold = true;
        let target = strip(StripParam::FaderDb);
        let held = AutoLane {
            muted: false,
            points: held,
        };
        add_lanes(&mut app, &[(target, held)]);
        let (col, row) = point_cell(&app, 1);
        let top = geom(&app).graph().y;
        gesture(&mut app, (col, row), &[(col + 3, row), (col + 8, top)]);
        let moved = BAR / 2 + 8 * COL;
        assert_eq!(
            ticks_and_values(&app),
            [(0, 0.0), (moved, 6.0), (BAR, -6.0)],
            "{size:?}"
        );
        assert!(fader(&app)[1].hold, "a held point stays held");
        assert_eq!(cursor(&app), moved);
        assert!(app.auto_focused());
        assert_eq!(app.history.undo_len(), 1);
        press(&mut app, "u");
        assert_eq!(ticks_and_values(&app), START);
    }
}

#[test]
fn a_drag_in_one_row_keeps_the_value_exactly_and_in_one_column_the_tick() {
    let mut app = auto_app((100, 30));
    let target = strip(StripParam::FaderDb);
    let odd = lane(&[(0, 0.0), (BAR / 2 + 10, -12.345)]);
    add_lanes(&mut app, &[(target, odd)]);
    let (col, row) = point_cell(&app, 1);
    gesture(&mut app, (col, row), &[(col + 4, row)]);
    // 10 ticks off the grid and 480 on: the nearest line.
    assert_eq!(ticks_and_values(&app)[1], (BAR / 2 + 480, -12.345));
    press(&mut app, "u");
    wait(&mut app);
    gesture(&mut app, (col, row), &[(col, row - 2)]);
    let (tick, value) = ticks_and_values(&app)[1];
    assert_eq!(tick, BAR / 2 + 10);
    assert!(value > -12.0, "{value}");
    assert_eq!(value, (value * 10.0).round() / 10.0, "a stored step");
}

#[test]
fn a_dragged_point_stops_at_its_neighbours_and_at_the_start() {
    let mut app = auto_app((100, 30));
    let (col, row) = point_cell(&app, 1);
    let graph = geom(&app).graph();
    gesture(&mut app, (col, row), &[(graph.x + graph.w - 1, row)]);
    assert_eq!(ticks_and_values(&app)[1], (BAR - 1, -12.0));
    press(&mut app, "u");
    wait(&mut app);
    gesture(&mut app, (col, row), &[(0, row)]);
    assert_eq!(ticks_and_values(&app)[1], (1, -12.0));
    press(&mut app, "u");
    wait(&mut app);
    let (col, row) = point_cell(&app, 0);
    gesture(&mut app, (col, row), &[(0, row)]);
    assert_eq!(ticks_and_values(&app), START, "already at the start");
}

#[test]
fn esc_takes_a_drag_back_and_a_drag_back_to_the_start_leaves_no_step() {
    let mut app = auto_app((100, 30));
    let (col, row) = point_cell(&app, 1);
    down(&mut app, (col, row));
    drag(&mut app, (col + 8, row + 2));
    assert_ne!(ticks_and_values(&app), START);
    press(&mut app, "esc");
    assert_eq!(ticks_and_values(&app), START);
    assert_eq!(cursor(&app), BAR / 2, "the cursor stays on the point");
    assert!(app.auto_focused(), "Esc took only the drag");
    assert_eq!(app.history.undo_len(), 0);
    press(&mut app, "ctrl-r");
    assert_eq!(status(&app), "Nothing to redo");
    up(&mut app, (col + 8, row + 2));
    wait(&mut app);
    gesture(&mut app, (col, row), &[(col + 8, row + 2), (col, row)]);
    assert_eq!(ticks_and_values(&app), START);
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn a_right_click_deletes_the_point_and_only_a_point() {
    let mut app = auto_app((100, 30));
    let (col, row) = point_cell(&app, 1);
    let elsewhere = graph_cell(&app, 3 * BAR / 2, 0);
    right_click(&mut app, elsewhere);
    right_click(&mut app, (col, row - 1));
    assert_eq!(ticks_and_values(&app), START);
    assert_eq!(app.ui.auto.panel, AutoPanel::Open, "nothing happened");
    right_click(&mut app, (col + 1, row));
    assert_eq!(ticks_and_values(&app), [(0, 0.0), (BAR, -6.0)]);
    assert!(app.auto_focused());
    assert_eq!(app.history.undo_len(), 1);
}

#[test]
fn the_hit_test_knows_the_names_the_graph_and_the_points() {
    for size in SIZES {
        let app = auto_app(size);
        let view = app.view().arrangement.unwrap();
        let hit = |at| hit_auto(&app.arr_geom(), &view, at);
        assert_eq!(hit(name_cell(&app, 1)), Some(Target::AutoLane { index: 1 }));
        assert_eq!(hit(name_cell(&app, 2)), None);
        let at = point_cell(&app, 2);
        assert_eq!(hit(at), Some(Target::AutoPoint { tick: BAR }));
        let empty = graph_cell(&app, 2 * BAR, 0);
        let target = Target::AutoGraph {
            tick: 2 * BAR,
            row: 0,
        };
        assert_eq!(hit(empty), Some(target));
        let title = geom(&app).title();
        assert_eq!(hit((title.x + 20, title.y)), None);
    }
}

#[test]
fn a_track_without_lanes_takes_the_cursor_and_nothing_else() {
    let mut app = auto_app((100, 30));
    press(&mut app, "j");
    let at = graph_cell(&app, BAR, 2);
    click(&mut app, at);
    click(&mut app, at);
    right_click(&mut app, at);
    let name = name_cell(&app, 0);
    wait(&mut app);
    click(&mut app, name);
    assert!(app.auto_focused());
    assert_eq!(cursor(&app), BAR);
    assert_eq!(app.history.undo_len(), 0);
}

#[test]
fn the_wheel_over_the_panel_scrolls_and_zooms_like_over_the_clips() {
    let mut app = auto_app((100, 30));
    let (col, row) = graph_cell(&app, BAR, 1);
    let wheel = |app: &mut App, wheel, mods| {
        let kind = PointerKind::Wheel(wheel);
        app.dispatch_pointer(Pointer {
            kind,
            col,
            row,
            mods,
            within: None,
        });
    };
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    let ctrl = Modifiers {
        ctrl: true,
        ..Modifiers::default()
    };
    wheel(&mut app, Wheel::Down, alt);
    assert_eq!(app.ui.arr.scroll_tick, 4 * COL);
    wheel(&mut app, Wheel::Up, ctrl);
    assert_eq!(app.ui.arr.ticks_per_col(), COL / 2);
    assert_eq!(cursor(&app), 0, "the wheel moves no cursor");
}

#[test]
fn a_press_on_a_lane_of_an_effect_drags_that_lane() {
    let mut app = auto_app((100, 30));
    let target: LaneTarget = super::automation_panel::of_insert("cutoff_hz");
    let cutoff = lane(&[(0, 1000.0)]);
    add_lanes(&mut app, &[(target.clone(), cutoff)]);
    press(&mut app, "A");
    press(&mut app, "{");
    let (col, row) = point_cell(&app, 0);
    gesture(&mut app, (col, row), &[(col + 4, row)]);
    let points = &app.project.tracks[0].lane(&target).unwrap().points;
    assert_eq!(points, &[point(4 * COL, 1000.0)]);
    assert_eq!(ticks_and_values(&app), START);
}

#[test]
fn of_points_in_one_cell_the_mouse_takes_the_one_that_is_drawn() {
    for size in SIZES {
        let mut app = app_of(size);
        // The second, a held one, is drawn over the first.
        let mut points = lane(&[(0, 0.0), (1, 0.0), (BAR, 0.0)]);
        points.points[1].hold = true;
        add_lanes(&mut app, &[(strip(StripParam::FaderDb), points)]);
        press(&mut app, "A");
        let at = point_cell(&app, 1);
        assert_eq!(at, point_cell(&app, 0), "{size:?}: one cell");
        for beside in [0, 1] {
            wait(&mut app);
            click(&mut app, (at.0 + beside, at.1));
            assert_eq!(cursor(&app), 1, "{size:?}: {beside} cells beside");
        }
        right_click(&mut app, at);
        assert_eq!(ticks_and_values(&app), [(0, 0.0), (BAR, 0.0)], "{size:?}");
    }
}
