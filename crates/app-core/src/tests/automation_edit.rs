//! Editing a lane in the automation panel: its points, typed values, the lane
//! itself, what undo takes back and what is refused.

use project::automation::{AutoLane, AutoPoint, BYPASS_KEY, LaneTarget, TrackParam};
use project::dirty::StripParam;
use project::ids::synth;
use project::model::Project;

use super::automation_panel::{
    add_lanes, app_of, cursor, lane, of_insert, panel, send, sound, strip,
};
use super::{press, status};
use crate::App;
use crate::auto_state::AutoPanel;

const BAR: i64 = 3840;

/// The panel over one lane, the cursor on tick 0.
fn editing(target: LaneTarget, points: &[(i64, f32)]) -> App {
    let mut app = app_of((100, 30));
    add_lanes(&mut app, &[(target, lane(points))]);
    press(&mut app, "A");
    app
}

fn fader(points: &[(i64, f32)]) -> App {
    editing(strip(StripParam::FaderDb), points)
}

fn lane_of(app: &App, target: &LaneTarget) -> Option<AutoLane> {
    app.project.tracks[0].lane(target).cloned()
}

fn fader_lane(app: &App) -> Vec<AutoPoint> {
    let lane = lane_of(app, &strip(StripParam::FaderDb));
    lane.map(|l| l.points).unwrap_or_default()
}

fn ticks_and_values(app: &App) -> Vec<(i64, f32)> {
    fader_lane(app).iter().map(|p| (p.tick, p.value)).collect()
}

fn keys(app: &mut App, keys: &str) {
    for key in keys.split_whitespace() {
        press(app, key);
    }
}

/// Later than a held key's repeat.
fn wait(app: &mut App) {
    let now = app.now_ms + 700;
    app.set_now_ms(now);
}

#[test]
fn k_and_j_step_the_value_and_one_undo_takes_a_held_key_back() {
    let mut app = fader(&[(0, 0.0)]);
    keys(&mut app, "k k up");
    assert_eq!(ticks_and_values(&app), [(0, 3.0)]);
    keys(&mut app, "J");
    assert_eq!(ticks_and_values(&app), [(0, 2.9)]);
    keys(&mut app, "K j down");
    assert_eq!(ticks_and_values(&app), [(0, 1.0)]);
    assert!(panel(&app).title.contains("Fader  1.0 dB"));
    assert_eq!(app.history.undo_len(), 1);
    wait(&mut app);
    press(&mut app, "k");
    assert_eq!(app.history.undo_len(), 2, "a later press is its own step");
    keys(&mut app, "u u");
    assert_eq!(ticks_and_values(&app), [(0, 0.0)]);
}

#[test]
fn where_there_is_no_point_a_step_adds_one_with_the_lanes_value() {
    // A ramp from -12 to 0 dB: 6 dB down half way.
    let mut app = fader(&[(0, -12.0), (480, 0.0)]);
    keys(&mut app, "l k");
    assert_eq!(
        ticks_and_values(&app),
        [(0, -12.0), (240, -5.0), (480, 0.0)]
    );
    keys(&mut app, "k");
    assert_eq!(ticks_and_values(&app)[1], (240, -4.0));
    keys(&mut app, "u");
    assert_eq!(ticks_and_values(&app), [(0, -12.0), (480, 0.0)], "both");
}

#[test]
fn a_step_on_another_point_is_its_own_undo_step() {
    let mut app = fader(&[(0, 0.0), (240, 0.0)]);
    keys(&mut app, "k l k");
    assert_eq!(app.history.undo_len(), 2);
}

#[test]
fn the_same_tick_of_another_lane_is_its_own_undo_step() {
    let mut app = fader(&[(0, 0.0)]);
    add_lanes(&mut app, &[(strip(StripParam::Pan), lane(&[(0, 0.0)]))]);
    keys(&mut app, "k } k");
    let pan = lane_of(&app, &strip(StripParam::Pan)).unwrap();
    assert!(pan.points[0].value > 0.0, "the second lane was edited");
    assert_eq!(app.history.undo_len(), 2);
}

#[test]
fn the_same_point_of_another_track_is_its_own_undo_step() {
    let mut app = fader(&[(0, 0.0)]);
    let fader = lane(&[(0, 0.0)]);
    let track = &mut app.project.tracks[1];
    track
        .automation
        .insert(TrackParam::Strip(StripParam::FaderDb), fader);
    keys(&mut app, "k esc j A k");
    let other = app.project.tracks[1].lane(&strip(StripParam::FaderDb));
    assert_eq!(other.unwrap().points[0].value, 1.0, "the second track");
    assert_eq!(app.history.undo_len(), 2);
}

#[test]
fn fine_steps_of_a_level_and_of_pan_stay_on_the_stored_grid() {
    let rows: [(LaneTarget, &str, f32); 3] = [
        (strip(StripParam::FaderDb), "J", -10.0),
        (send(), "J", -10.0),
        (strip(StripParam::Pan), "K", 100.0),
    ];
    for (target, key, per_unit) in rows {
        let mut app = editing(target.clone(), &[(0, 0.0)]);
        for step in 1..=40_u8 {
            press(&mut app, key);
            let value = lane_of(&app, &target).unwrap().points[0].value;
            assert_eq!(value, f32::from(step) / per_unit, "{target:?}");
        }
    }
}

#[test]
fn a_send_steps_from_its_bottom_to_minus_inf() {
    let mut app = editing(send(), &[(0, -60.0)]);
    press(&mut app, "j");
    assert_eq!(lane_of(&app, &send()).unwrap().points[0].value, -120.0);
}

#[test]
fn a_point_cannot_move_out_of_the_cursors_reach() {
    let mut app = fader(&[(0, 0.0)]);
    press(&mut app, "<");
    assert_eq!(status(&app), "The point cannot move further");
    assert_eq!(ticks_and_values(&app), [(0, 0.0)]);
    let last = 999 * BAR;
    let mut app = fader(&[(last, 0.0)]);
    app.ui.arr.cursor_tick = last;
    press(&mut app, ">");
    assert_eq!(status(&app), "The point cannot move further");
    assert_eq!(ticks_and_values(&app), [(last, 0.0)]);
}

#[test]
fn the_fader_ends_at_minus_inf_and_a_step_there_is_no_edit() {
    let mut app = fader(&[(0, -60.0)]);
    press(&mut app, "j");
    assert_eq!(ticks_and_values(&app), [(0, -120.0)]);
    let steps = app.history.undo_len();
    wait(&mut app);
    press(&mut app, "j");
    assert_eq!(app.history.undo_len(), steps);
    press(&mut app, "k");
    assert_eq!(ticks_and_values(&app), [(0, -60.0)]);
}

#[test]
fn each_parameter_steps_as_its_knob_does() {
    let rows: [(LaneTarget, f32, &str, f32); 6] = [
        (strip(StripParam::Pan), 0.0, "k", 0.05),
        (strip(StripParam::TrimDb), 0.0, "K", 0.1),
        (send(), -6.0, "j", -7.0),
        (of_insert(BYPASS_KEY), 0.0, "k", 1.0),
        (of_insert(BYPASS_KEY), 1.0, "j", 0.0),
        (sound(None, synth::FILTER_CUTOFF_HZ), 1000.0, "k", 0.0),
    ];
    for (target, from, key, to) in rows {
        let mut app = editing(target.clone(), &[(0, from)]);
        press(&mut app, key);
        let value = lane_of(&app, &target).unwrap().points[0].value;
        if to == 0.0 && from == 1000.0 {
            assert!(value > 1000.0 && value < 2100.0, "a factor: {value}");
        } else {
            assert!((value - to).abs() < 1e-6, "{target:?}: {value}");
        }
    }
}

#[test]
fn a_new_point_in_a_held_segment_holds_too() {
    let mut app = fader(&[(0, -6.0), (960, 0.0)]);
    press(&mut app, "c");
    keys(&mut app, "l n");
    let points = fader_lane(&app);
    assert_eq!(points.len(), 3);
    let shape: Vec<(f32, bool)> = points.iter().map(|p| (p.value, p.hold)).collect();
    assert_eq!(shape, [(-6.0, true), (-6.0, true), (0.0, false)]);
    press(&mut app, "n");
    assert_eq!(status(&app), "There is a point here already");
    press(&mut app, "c");
    assert!(!fader_lane(&app)[1].hold);
}

#[test]
fn x_deletes_the_point_and_the_last_one_takes_the_lane() {
    for key in ["x", "backspace", "delete"] {
        let mut app = fader(&[(0, 0.0), (240, 3.0)]);
        keys(&mut app, "l");
        press(&mut app, key);
        assert_eq!(ticks_and_values(&app), [(0, 0.0)], "{key}");
        press(&mut app, key);
        assert_eq!(status(&app), "No point here");
        keys(&mut app, "h");
        press(&mut app, key);
        assert!(!app.project.tracks[0].has_lanes(), "{key}");
        assert!(app.auto_focused(), "the panel stays");
        press(&mut app, "k");
        assert_eq!(
            status(&app),
            "No automation on this track. a: choose a parameter"
        );
        keys(&mut app, "u");
        assert_eq!(ticks_and_values(&app), [(0, 0.0)], "{key}");
    }
}

#[test]
fn angle_brackets_move_the_point_up_to_its_neighbours() {
    let mut app = fader(&[(0, 0.0), (240, 3.0), (600, 0.0)]);
    keys(&mut app, "l >");
    assert_eq!((ticks_and_values(&app)[1], cursor(&app)), ((480, 3.0), 480));
    press(&mut app, ">");
    assert_eq!((ticks_and_values(&app)[1], cursor(&app)), ((599, 3.0), 599));
    press(&mut app, ">");
    assert_eq!(status(&app), "The point cannot move further");
    assert_eq!(app.history.undo_len(), 1, "one step for the point's moves");
    keys(&mut app, "< < <");
    assert_eq!((ticks_and_values(&app)[1], cursor(&app)), ((1, 3.0), 1));
    keys(&mut app, "u");
    assert_eq!(ticks_and_values(&app)[1], (240, 3.0));
}

#[test]
fn moves_of_two_points_are_two_undo_steps() {
    let mut app = fader(&[(0, 0.0), (960, 3.0)]);
    keys(&mut app, "> w >");
    assert_eq!(ticks_and_values(&app), [(240, 0.0), (1200, 3.0)]);
    assert_eq!(app.history.undo_len(), 2);
}

#[test]
fn m_turns_the_lane_off_and_x_removes_it_whole() {
    let mut app = fader(&[(0, 0.0), (240, 3.0)]);
    press(&mut app, "m");
    let lane = lane_of(&app, &strip(StripParam::FaderDb)).unwrap();
    assert!(lane.muted);
    assert_eq!(status(&app), "Fader automation off");
    press(&mut app, "m");
    assert_eq!(status(&app), "Fader automation on");
    press(&mut app, "X");
    assert!(!app.project.tracks[0].has_lanes());
    assert_eq!(status(&app), "Delete Fader automation");
    press(&mut app, "u");
    assert_eq!(fader_lane(&app).len(), 2);
}

#[test]
fn enter_types_a_value_and_adds_the_point_only_then() {
    let mut app = fader(&[(0, 0.0)]);
    keys(&mut app, "l enter");
    assert!(panel(&app).title.starts_with("Automation  Fader (dB)> _"));
    keys(&mut app, "esc");
    assert_eq!(ticks_and_values(&app), [(0, 0.0)], "nothing set");
    keys(&mut app, "enter - 7 . 5 enter");
    assert_eq!(ticks_and_values(&app), [(0, 0.0), (240, -7.5)]);
    keys(&mut app, "enter - i n f enter");
    assert_eq!(ticks_and_values(&app)[1], (240, -120.0));
    keys(&mut app, "enter 9 9 enter");
    assert_eq!(ticks_and_values(&app)[1], (240, 6.0), "clamped");
    keys(&mut app, "enter . enter");
    assert_eq!(status(&app), "Fader: Not a number: .");
    assert!(panel(&app).title.starts_with("Automation  Fader  6.0 dB"));
}

#[test]
fn typed_values_are_in_the_knobs_units() {
    let mut app = editing(strip(StripParam::Pan), &[(0, 0.0)]);
    keys(&mut app, "enter");
    let prompt = "Automation  Pan (-100..100, left is negative)> _";
    assert!(
        panel(&app).title.starts_with(prompt),
        "{}",
        panel(&app).title
    );
    keys(&mut app, "- 3 0 enter");
    let value = lane_of(&app, &strip(StripParam::Pan)).unwrap().points[0].value;
    assert!((value + 0.3).abs() < 1e-6, "{value}");
    let mut app = editing(of_insert(BYPASS_KEY), &[(0, 0.0)]);
    keys(&mut app, "enter o n enter");
    let lane = lane_of(&app, &of_insert(BYPASS_KEY)).unwrap();
    assert_eq!(lane.points[0].value, 1.0);
    keys(&mut app, "enter o f f enter");
    let lane = lane_of(&app, &of_insert(BYPASS_KEY)).unwrap();
    assert_eq!(lane.points[0].value, 0.0);
}

#[test]
fn an_unknown_parameter_takes_no_value_but_can_be_removed() {
    let mut app = editing(of_insert("nonsense"), &[(0, 1.0)]);
    for key in ["k", "enter", "l n"] {
        keys(&mut app, key);
        assert_eq!(status(&app), "The effect has no such parameter", "{key}");
    }
    keys(&mut app, "h x");
    assert!(!app.project.tracks[0].has_lanes());
}

#[test]
fn a_lane_that_is_full_refuses_another_point() {
    let points: Vec<(i64, f32)> = (0..4096).map(|i| (i, 0.0)).collect();
    let mut app = fader(&points);
    app.ui.arr.cursor_tick = BAR * 2;
    for key in ["n", "k"] {
        press(&mut app, key);
        assert!(
            status(&app).ends_with("a lane has too many points"),
            "{key}: {}",
            status(&app)
        );
        assert!(app.status_is_error());
        assert_eq!(fader_lane(&app).len(), 4096);
    }
}

#[test]
fn the_panel_keys_are_listed_in_the_hints_and_the_help() {
    let mut app = fader(&[(0, 0.0)]);
    let line = app.view().status;
    assert!(line.contains("esc:clips"), "at the minimum size: {line}");
    app.set_viewport(crate::Viewport {
        body: super::hit::body_of(190, 40),
        ..app.ui.viewport
    });
    let line = app.view().status;
    for hint in ["j/k:value", "a:parameter", "x:delete", "enter:type"] {
        assert!(line.contains(hint), "{hint}: {line}");
    }
    press(&mut app, "X");
    let line = app.view().status;
    assert!(line.contains("a:choose a parameter"), "{line}");
    assert!(!line.contains("value"), "{line}");
}

#[test]
fn a_new_song_closes_the_panel_and_forgets_a_typed_value() {
    let mut app = fader(&[(0, 0.0)]);
    keys(&mut app, "enter 3");
    assert!(app.ui.auto.typing.is_some());
    app.load_project(Project::default(), None);
    assert_eq!(app.ui.auto.panel, AutoPanel::Closed);
    assert!(app.ui.auto.typing.is_none() && app.ui.entry.is_none());
}

#[test]
fn an_empty_panel_names_the_key_that_works_in_piano_mode() {
    let mut app = fader(&[(0, 0.0)]);
    keys(&mut app, "X");
    let says = |app: &App, key: &str| {
        let text = format!("No automation on this track. {key}: choose a parameter");
        assert_eq!(panel(app).empty, Some(text.clone()));
        text
    };
    says(&app, "a");
    keys(&mut app, "ctrl-k");
    let text = says(&app, "ctrl-a");
    keys(&mut app, "delete");
    assert!(status(&app).contains(&text), "{}", status(&app));
    keys(&mut app, "a");
    assert!(app.ui.picker.is_none(), "a note");
    keys(&mut app, "ctrl-a");
    assert!(app.ui.picker.is_some());
}
