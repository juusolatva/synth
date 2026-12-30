//! The automation panel of the Arrangement: its states and the ways out of
//! it, its keys, what it shows of a lane and the names it gives parameters.

use engine::{Command, TransportCmd};
use project::automation::{AutoLane, AutoPoint, BYPASS_KEY, LaneTarget, TrackParam};
use project::dirty::StripParam;
use project::effect_param::param_descs;
use project::ids::{ReturnId, synth};
use project::model::{EffectKind, InsertModel, Project, ReturnModel, SendModel, Track};
use project::patch_param::{PATCH_PARAMS, PatchParamId};

use super::drum_grid::drum_app;
use super::hit::{body_of, set_body};
use super::pointer_arr::{BAR, cell, clip, down, gesture, mouse, ruler_cell, song, spans, up};
use super::{press, sent, status, type_command};
use crate::auto_names::{long_name, short_name};
use crate::auto_state::AutoPanel;
use crate::mixer_inserts::INSERT_KINDS;
use crate::{
    App, ArrGeom, AutoGeom, AutomationView, Button, Modifiers, Pointer, PointerKind, Scope, Wheel,
};

pub(super) const HALL: ReturnId = ReturnId(500);

pub(super) fn point(tick: i64, value: f32) -> AutoPoint {
    AutoPoint {
        tick,
        value,
        hold: false,
    }
}

pub(super) fn lane(points: &[(i64, f32)]) -> AutoLane {
    AutoLane {
        muted: false,
        points: points.iter().map(|&(t, v)| point(t, v)).collect(),
    }
}

pub(super) fn strip(param: StripParam) -> LaneTarget {
    LaneTarget::Track(TrackParam::Strip(param))
}

pub(super) fn sound(pad: Option<u8>, id: u16) -> LaneTarget {
    let param = PatchParamId(id);
    LaneTarget::Track(TrackParam::Sound { pad, param })
}

pub(super) fn send() -> LaneTarget {
    LaneTarget::Track(TrackParam::Send(HALL))
}

pub(super) fn of_insert(key: &str) -> LaneTarget {
    let key = key.to_owned();
    LaneTarget::Insert { index: 0, key }
}

/// Puts `lanes` on track 0 as a load would have left them.
pub(super) fn add_lanes(app: &mut App, lanes: &[(LaneTarget, AutoLane)]) {
    let track = &mut app.project.tracks[0];
    for (target, lane) in lanes {
        match target {
            LaneTarget::Track(param) => {
                track.automation.insert(*param, lane.clone());
            }
            LaneTarget::Insert { index, key } => {
                let insert = &mut track.strip.inserts[*index];
                insert.automation.insert(key.clone(), lane.clone());
            }
        }
    }
}

/// A song with one clip and a second track, on a `w` x `h` Arrangement, its
/// first track with a Filter insert and a send.
pub(super) fn app_of((w, h): (u16, u16)) -> App {
    let mut project = song(vec![clip(9, 0, BAR)]);
    project.mixer.returns.push(ReturnModel {
        id: HALL,
        name: "Hall".into(),
        ..ReturnModel::default()
    });
    project.tracks[0].strip.sends.push(SendModel {
        to: HALL,
        level_db: -12.0,
        pre_fader: false,
    });
    project.tracks[0].strip.inserts.push(InsertModel {
        kind: EffectKind::Filter,
        ..InsertModel::default()
    });
    let mut app = App::recording(project);
    set_body(&mut app, body_of(w, h));
    press(&mut app, "1");
    press(&mut app, "T");
    app.ui.arr.row = 0;
    press(&mut app, "1");
    app.history.clear();
    app
}

/// [`app_of`] the minimum size with a fader lane of three points and a cutoff
/// lane.
pub(super) fn with_lanes() -> App {
    let mut app = app_of((100, 30));
    let fader = lane(&[(0, 0.0), (1200, 6.0), (BAR, -120.0)]);
    let cutoff = lane(&[(0, 1000.0)]);
    add_lanes(
        &mut app,
        &[
            (strip(StripParam::FaderDb), fader),
            (sound(None, synth::FILTER_CUTOFF_HZ), cutoff),
        ],
    );
    app
}

pub(super) fn panel(app: &App) -> AutomationView {
    let arr = app.view().arrangement.expect("the Arrangement");
    arr.automation.expect("the panel is open")
}

fn geom(app: &App) -> AutoGeom {
    app.arr_geom().automation().expect("the panel is open")
}

pub(super) fn cursor(app: &App) -> i64 {
    app.ui.arr.cursor_tick
}

/// The panel's focus with the cursor between two bars, off the clips' grid.
fn focused_off_grid() -> App {
    let mut app = with_lanes();
    press(&mut app, "A");
    press(&mut app, "l");
    press(&mut app, "l");
    assert_eq!(cursor(&app), 480);
    app
}

#[test]
fn a_opens_the_panel_under_fewer_tracks_and_closes_it() {
    for (size, rows, tracks) in [((100, 30), 7, 7), ((190, 40), 11, 10)] {
        let mut app = app_of(size);
        for _ in 0..12 {
            press(&mut app, "T");
        }
        let shown = |app: &App| app.view().arrangement.unwrap().tracks.len();
        let full = shown(&app);
        app.ui.arr.row = 13;
        app.ensure_arr_visible();
        press(&mut app, "A");
        assert!(app.auto_focused());
        assert_eq!((geom(&app).rows(), shown(&app)), (rows, tracks), "{size:?}");
        let arr = app.view().arrangement.unwrap();
        assert!(arr.tracks.iter().any(|t| t.selected), "the row stays shown");
        press(&mut app, "A");
        assert_eq!(app.view().arrangement.unwrap().automation, None);
        assert_eq!(shown(&app), full.min(14), "{size:?}");
        assert_eq!(app.ui.arr.row_top, 14 - full.min(14), "no blank rows");
    }
}

#[test]
fn esc_gives_the_keys_to_the_clips_and_the_panel_follows_the_tracks() {
    let mut app = focused_off_grid();
    press(&mut app, "esc");
    assert_eq!(app.ui.auto.panel, AutoPanel::Open);
    assert_eq!(cursor(&app), 0, "back on the clips' grid");
    let open = panel(&app);
    assert_eq!((open.focused, open.lanes.len()), (false, 2));
    press(&mut app, "j");
    let other = panel(&app);
    let empty = Some("No automation on this track.".to_owned());
    assert_eq!((other.lanes, other.empty), (Vec::new(), empty));
    press(&mut app, "k");
    assert_eq!(panel(&app).lanes.len(), 2);
    press(&mut app, "A");
    assert!(app.auto_focused(), "A takes the keys again");
}

#[test]
fn every_way_out_drops_the_focus_and_floors_the_cursor() {
    for key in ["esc", "A", "2", "3", "4", "tab", "shift-tab"] {
        let mut app = focused_off_grid();
        press(&mut app, key);
        assert!(!app.auto_focused(), "{key}");
        assert_eq!(cursor(&app), 0, "{key}");
        press(&mut app, "1");
        assert!(!app.auto_focused(), "{key} and back");
    }
    let mut app = focused_off_grid();
    press(&mut app, "1");
    assert!(app.auto_focused(), "the same screen is no way out");
    assert_eq!(cursor(&app), 480);
}

/// Where a test presses.
type At = fn(&App) -> (u16, u16);

#[test]
fn a_press_outside_the_graph_and_the_names_leaves_the_panel() {
    let presses: [(&str, At, i64); 6] = [
        ("a clip", |app| cell(app, 0, 2400), 0),
        ("an empty lane", |app| cell(app, 1, BAR + 600), BAR),
        ("a header", |app| (3, cell(app, 1, 0).1), 0),
        ("the ruler", |app| ruler_cell(app, BAR + 600), BAR),
        ("the title", |app| (20, geom(app).title().y), 0),
        ("the transport", |_| (5, 1), 0),
    ];
    for (what, at, tick) in presses {
        for button in [Button::Left, Button::Right] {
            let mut app = focused_off_grid();
            let (col, row) = at(&app);
            for kind in [PointerKind::Down(button), PointerKind::Up(button)] {
                let mods = Modifiers::default();
                app.dispatch_pointer(Pointer {
                    kind,
                    col,
                    row,
                    mods,
                    within: None,
                });
            }
            assert!(!app.auto_focused(), "{what} {button:?}");
            if button == Button::Left {
                assert_eq!(cursor(&app), tick, "{what}");
            } else {
                assert_eq!(cursor(&app), 0, "{what}");
            }
            assert_eq!(app.ui.auto.panel, AutoPanel::Open, "{what}");
        }
    }
}

#[test]
fn a_press_on_the_graph_or_the_names_keeps_the_focus() {
    let app = focused_off_grid();
    let (graph, names) = (geom(&app).graph(), geom(&app).lanes());
    for at in [(graph.x + 4, graph.y), (names.x, names.y + 1)] {
        let mut app = focused_off_grid();
        down(&mut app, at);
        up(&mut app, at);
        assert!(app.auto_focused(), "{at:?}");
        assert_eq!(cursor(&app), 480, "{at:?}");
    }
}

fn without_lanes(project: &Project) -> Project {
    let mut project = project.clone();
    for track in &mut project.tracks {
        track.automation.clear();
        for insert in &mut track.strip.inserts {
            insert.automation.clear();
        }
    }
    project
}

#[test]
fn clip_keys_do_not_act_from_the_panel() {
    let mut app = with_lanes();
    press(&mut app, "A");
    let before = app.project.clone();
    for key in [
        "n", "N", "x", "d", "S", "<", ">", "+", "-", "m", "T", "j", "k", "c",
    ] {
        press(&mut app, key);
    }
    // `n`, `x`, `<`, `>`, `m`, `c`, `j` and `k` edit the lane here, so only
    // the lanes may differ.
    assert_eq!(without_lanes(&app.project), without_lanes(&before));
    assert_eq!(app.ui.arr.row, 0);
}

#[test]
fn keys_that_work_on_the_clips_work_in_the_panel() {
    let mut app = with_lanes();
    press(&mut app, "A");
    press(&mut app, "L");
    press(&mut app, "[");
    press(&mut app, "L");
    press(&mut app, "]");
    let region = app.project.loop_region.expect("a loop");
    assert_eq!((region.start, region.end), (BAR, 2 * BAR));
    press(&mut app, "s");
    press(&mut app, "M");
    let strip = &app.project.tracks[0].strip;
    assert!(strip.solo && strip.mute);
    let zoom = app.ui.arr.zoom_index;
    press(&mut app, "Z");
    assert_eq!(app.ui.arr.zoom_index, zoom + 1);
    press(&mut app, "z");
    assert_eq!(app.ui.arr.zoom_index, zoom);
    press(&mut app, "g");
    let seek = Command::Transport(TransportCmd::Seek(cursor(&app)));
    assert_eq!(sent(&app).last(), Some(&seek));
    press(&mut app, "u");
    assert!(app.auto_focused(), "undo keeps the panel");
}

#[test]
fn the_cursor_moves_by_the_panels_snap_and_by_bars() {
    let mut app = with_lanes();
    press(&mut app, "A");
    for (key, tick) in [
        ("l", 240),
        ("right", 480),
        ("h", 240),
        ("L", 240 + BAR),
        ("pagedown", 240 + 2 * BAR),
        ("H", 240 + BAR),
        ("pageup", 240),
        ("left", 0),
        ("h", 0),
    ] {
        press(&mut app, key);
        assert_eq!(cursor(&app), tick, "after {key}");
    }
    app.ui.arr.cursor_tick = 250;
    press(&mut app, "h");
    assert_eq!(cursor(&app), 240, "from between lines to the one before");
    app.ui.arr.cursor_tick = 250;
    press(&mut app, "l");
    assert_eq!(cursor(&app), 480);
}

#[test]
fn the_panel_has_its_own_snap() {
    let mut app = with_lanes();
    let clips = app.ui.arr.snap_index;
    press(&mut app, "A");
    press(&mut app, ".");
    assert_eq!(status(&app), "Automation snap 1/8T");
    press(&mut app, "l");
    assert_eq!(cursor(&app), 320);
    press(&mut app, ".");
    assert_eq!(cursor(&app), 0, "onto the coarser grid");
    for _ in 0..12 {
        press(&mut app, ",");
    }
    assert_eq!(status(&app), "Automation snap 1/64");
    assert!(panel(&app).title.contains("snap 1/64"));
    let snaps = |app: &App| {
        let view = app.view();
        let arr = view.arrangement.unwrap().snap_label;
        (view.transport.snap_label, arr)
    };
    assert_eq!(snaps(&app), ("1/64", "1/64"));
    assert_eq!(app.ui.arr.snap_index, clips, "the clips keep theirs");
    press(&mut app, "esc");
    assert_eq!(snaps(&app), ("bar", "bar"));
}

#[test]
fn b_and_w_go_to_the_points_also_off_the_grid() {
    let mut app = with_lanes();
    add_lanes(
        &mut app,
        &[(strip(StripParam::FaderDb), lane(&[(10, 0.0), (1201, 6.0)]))],
    );
    press(&mut app, "A");
    for (key, tick) in [("w", 10), ("shift-right", 1201), ("b", 10)] {
        press(&mut app, key);
        assert_eq!(cursor(&app), tick, "after {key}");
    }
    press(&mut app, "shift-left");
    assert_eq!(
        (cursor(&app), status(&app).as_str()),
        (10, "No more points")
    );
}

#[test]
fn braces_pick_the_lane_around_the_end_and_each_track_keeps_no_other_s() {
    let mut app = with_lanes();
    press(&mut app, "A");
    let selected = |app: &App| {
        let lanes = panel(app).lanes;
        lanes.iter().position(|l| l.selected).unwrap()
    };
    assert_eq!(selected(&app), 0);
    press(&mut app, "}");
    assert_eq!(selected(&app), 1);
    press(&mut app, "}");
    assert_eq!(selected(&app), 0);
    press(&mut app, "{");
    assert_eq!(selected(&app), 1);
    press(&mut app, "esc");
    press(&mut app, "j");
    press(&mut app, "A");
    press(&mut app, "}");
    assert_eq!(panel(&app).lanes, [], "no lane to pick");
    press(&mut app, "esc");
    press(&mut app, "k");
    assert_eq!(selected(&app), 1, "the pick is kept");
    // The same two parameters on the other track: its first is selected.
    let lanes = app.project.tracks[0].automation.clone();
    app.project.tracks[1].automation = lanes;
    press(&mut app, "j");
    assert_eq!(selected(&app), 0);
}

#[test]
fn the_list_scrolls_to_the_selected_lane() {
    let mut app = app_of((100, 30));
    let lanes: Vec<_> = (0..9)
        .map(|i| (sound(None, synth::AMP_ATTACK_S + i), lane(&[(0, 0.1)])))
        .collect();
    add_lanes(&mut app, &lanes);
    press(&mut app, "A");
    press(&mut app, "{");
    let shown = panel(&app).lanes;
    assert_eq!(shown.len(), 7);
    assert!(shown[6].selected, "the last one, at the foot");
}

#[test]
fn the_title_names_the_lane_its_value_and_range() {
    let mut app = with_lanes();
    press(&mut app, "A");
    assert_eq!(
        panel(&app).title,
        "Automation  Fader  0.0 dB  -inf dB .. 6.0 dB  snap 1/16"
    );
    press(&mut app, "w");
    assert!(panel(&app).title.contains("Fader  6.0 dB"));
    press(&mut app, "}");
    let title = panel(&app).title;
    assert!(
        title.starts_with("Automation  Filter cutoff  1000 Hz  20.0 Hz .. 20000 Hz"),
        "{title}"
    );
}

#[test]
fn muted_and_inert_lanes_are_dimmed_and_say_why() {
    let mut app = app_of((100, 30));
    let muted = AutoLane {
        muted: true,
        ..lane(&[(0, 0.5)])
    };
    add_lanes(
        &mut app,
        &[
            (strip(StripParam::Pan), muted),
            (send(), lane(&[(0, -6.0)])),
            (
                sound(Some(36), synth::FILTER_CUTOFF_HZ),
                lane(&[(0, 500.0)]),
            ),
            (of_insert("nonsense"), lane(&[(0, 1.0)])),
        ],
    );
    app.project.tracks[0].strip.sends.clear();
    press(&mut app, "A");
    let dims: Vec<bool> = panel(&app).lanes.iter().map(|l| l.dim).collect();
    assert_eq!(dims, [true; 4]);
    for (end, drawn) in [
        ("snap 1/16  off", true),
        ("snap 1/16  no such send", true),
        ("snap 1/16  not in this sound", true),
        ("snap 1/16  no such parameter", false),
    ] {
        let view = panel(&app);
        assert!(view.title.ends_with(end), "{}", view.title);
        assert!(view.dim, "{end}");
        assert_eq!(!view.line.is_empty(), drawn, "{end}");
        press(&mut app, "}");
    }
}

#[test]
fn the_rate_lane_of_a_synced_sweep_says_that_it_is_unused() {
    let mut app = app_of((100, 30));
    app.project.tracks[0].strip.inserts[0] = InsertModel {
        kind: EffectKind::Chorus,
        params: [("sync".to_owned(), 6.0)].into(),
        ..InsertModel::default()
    };
    add_lanes(&mut app, &[(of_insert("rate_hz"), lane(&[(0, 2.0)]))]);
    press(&mut app, "A");
    let view = panel(&app);
    assert!(
        view.title.ends_with("synced, rate unused"),
        "{}",
        view.title
    );
    assert!(view.dim);
}

#[test]
fn the_rows_follow_the_axis_of_the_parameter() {
    let mut app = app_of((100, 30));
    // The top, the default and the bottom of the fader and of the pan.
    let fader = lane(&[(0, 6.0), (BAR, 0.0), (2 * BAR, -120.0)]);
    let pan = lane(&[(0, 1.0), (BAR, 0.0), (2 * BAR, -1.0)]);
    add_lanes(
        &mut app,
        &[
            (strip(StripParam::FaderDb), fader),
            (strip(StripParam::Pan), pan),
        ],
    );
    press(&mut app, "A");
    let rows = |app: &App| -> Vec<u16> { panel(app).points.iter().map(|p| p.row).collect() };
    // The fader's axis runs from -61 to 6: 0 dB is 0.54 rows down.
    assert_eq!(rows(&app), [0, 1, 6]);
    press(&mut app, "}");
    assert_eq!(rows(&app), [0, 3, 6], "the middle row is the centre");
    let view = panel(&app);
    assert_eq!(view.line.len(), 2 * 83);
    assert_eq!(view.line[0], 2, "the middle of the top cell");
    assert_eq!(view.line[64], 14, "the middle of the fourth");
    assert_eq!(view.line[165], 26, "flat after the last point");
    let cols: Vec<u16> = view.points.iter().map(|p| p.col).collect();
    assert_eq!(cols, [0, 32, 64]);
}

#[test]
fn a_held_point_keeps_the_line_level() {
    let mut app = app_of((100, 30));
    let mut held = lane(&[(0, -1.0), (960, 1.0)]);
    held.points[0].hold = true;
    add_lanes(&mut app, &[(strip(StripParam::Pan), held)]);
    press(&mut app, "A");
    let view = panel(&app);
    let holds: Vec<bool> = view.points.iter().map(|p| p.held).collect();
    assert_eq!(holds, [true, false]);
    let level_then_up = [vec![26; 16], vec![2]].concat();
    assert_eq!(view.line[..17], level_then_up, "level up to the next point");
}

#[test]
fn the_graph_scrolls_and_zooms_with_the_clips() {
    let mut app = with_lanes();
    press(&mut app, "A");
    for _ in 0..3 {
        press(&mut app, "L");
    }
    let arr = app.view().arrangement.unwrap();
    assert!(arr.scroll_tick > 0, "the cursor was followed");
    let points = arr.automation.unwrap().points;
    let col = (BAR - arr.scroll_tick) / arr.ticks_per_col;
    let cols: Vec<i64> = points.iter().map(|p| i64::from(p.col)).collect();
    assert_eq!(cols, if col >= 0 { vec![col] } else { vec![] });
}

#[test]
fn esc_leaves_piano_mode_before_the_panel_and_w_is_a_note_there() {
    let mut app = with_lanes();
    press(&mut app, "ctrl-k");
    press(&mut app, "A");
    press(&mut app, "w");
    assert_eq!(cursor(&app), 0);
    press(&mut app, "shift-right");
    assert_eq!(cursor(&app), 1200);
    press(&mut app, "esc");
    assert!(app.auto_focused());
    press(&mut app, "esc");
    assert!(!app.auto_focused());
}

#[test]
fn the_focused_panel_has_its_own_help_hints_and_status() {
    let mut app = with_lanes();
    press(&mut app, "A");
    press(&mut app, "l");
    let line = app.view().status;
    assert!(line.contains("Arr  at 1.1.240"), "{line}");
    assert!(line.contains("h/l:move  b/w:point"), "{line}");
    assert!(!line.contains("new clip"), "{line}");
    press(&mut app, "?");
    let scopes: Vec<Scope> = app
        .view()
        .help
        .unwrap()
        .groups
        .iter()
        .map(|g| g.scope)
        .collect();
    assert_eq!(scopes, [Scope::Automation, Scope::Global, Scope::Mouse]);
    press(&mut app, "esc");
    press(&mut app, "esc");
    assert!(app.view().status.contains("clip: "));
}

#[test]
fn a_loaded_song_starts_with_the_panel_closed() {
    let mut app = with_lanes();
    press(&mut app, "A");
    type_command(&mut app, "new!");
    assert_eq!(app.ui.auto.panel, AutoPanel::Closed, "{}", status(&app));
}

#[test]
fn every_kind_of_parameter_has_a_long_and_a_short_name() {
    let app = app_of((100, 30));
    let synth_track = app.project.tracks[0].clone();
    let kit_app = drum_app(Vec::new());
    let drums = kit_app.project.tracks[0].clone();
    let kit = &kit_app.project.drum_kits[0];
    let note = kit.pads[0].note;
    let pad = kit_app.project.patch(kit.pads[0].patch());
    let pad = pad.unwrap().name.clone();
    let names = |app: &App, track, target: &LaneTarget| {
        (
            long_name(&app.project, track, target),
            short_name(&app.project, track, (target, 13)),
        )
    };
    let same = |name: &str| (name.to_owned(), name.to_owned());
    for (target, name) in [
        (strip(StripParam::FaderDb), "Fader"),
        (strip(StripParam::Pan), "Pan"),
        (strip(StripParam::TrimDb), "Trim"),
        (send(), "Send Hall"),
        (sound(None, synth::FILTER_CUTOFF_HZ), "Filter cutoff"),
        (sound(None, synth::LFO_RATE_HZ), "LFO rate"),
        (sound(None, synth::osc(0, synth::OSC_LEVEL)), "Osc 1 level"),
        (sound(None, synth::PAN), "Sound pan"),
    ] {
        assert_eq!(names(&app, &synth_track, &target), same(name));
    }
    assert_eq!(
        names(&app, &synth_track, &of_insert("cutoff_hz")),
        ("1 Filter: Cutoff".to_owned(), "1 Cutoff".to_owned())
    );
    assert_eq!(
        names(&app, &synth_track, &of_insert(BYPASS_KEY)),
        ("1 Filter: Bypass".to_owned(), "1 Bypass".to_owned())
    );
    let cutoff = sound(Some(note), synth::FILTER_CUTOFF_HZ);
    assert_eq!(
        names(&kit_app, &drums, &cutoff),
        (format!("{pad} Filter cutoff"), format!("{pad} Cutoff"))
    );
    assert_eq!(
        long_name(&app.project, &synth_track, &cutoff),
        "Pad C2 Filter cutoff"
    );
    let rate = sound(None, synth::LFO2_RATE_HZ);
    assert_eq!(long_name(&app.project, &synth_track, &rate), "LFO 2 rate");
    let narrow = short_name(&app.project, &synth_track, (&rate, 9));
    assert_eq!(narrow, "L2 rate");
}

/// The short names of `targets` on `track`: each in full and unlike the
/// others.
fn assert_told_apart(app: &App, track: &Track, targets: &[LaneTarget]) {
    let mut seen = std::collections::HashMap::new();
    for target in targets {
        let name = short_name(&app.project, track, (target, 13));
        assert!(!name.contains('\u{2026}'), "{target:?}: {name}");
        assert!(name.chars().count() <= 13, "{target:?}: {name}");
        if let Some(other) = seen.insert(name.clone(), target) {
            panic!("{name}: {other:?} and {target:?}");
        }
    }
}

#[test]
fn the_short_names_of_a_sounds_parameters_all_differ() {
    let app = drum_app(Vec::new());
    let track = &app.project.tracks[0];
    let notes = app.project.drum_kits[0].pads.iter().map(|p| Some(p.note));
    for pad in std::iter::once(None).chain(notes) {
        let targets: Vec<_> = PATCH_PARAMS.iter().map(|d| sound(pad, d.id.0)).collect();
        assert_told_apart(&app, track, &targets);
    }
}

#[test]
fn the_short_names_of_an_effects_parameters_all_differ() {
    let mut app = app_of((100, 30));
    for kind in INSERT_KINDS {
        app.project.tracks[0].strip.inserts[0].kind = kind;
        let keys = param_descs(kind).iter().map(|d| d.key);
        let targets: Vec<_> = keys.chain([BYPASS_KEY]).map(of_insert).collect();
        assert_told_apart(&app, &app.project.tracks[0], &targets);
    }
}

#[test]
fn a_bypass_reads_on_while_the_effect_is_bypassed() {
    let mut app = app_of((100, 30));
    add_lanes(&mut app, &[(of_insert(BYPASS_KEY), lane(&[(0, 1.0)]))]);
    press(&mut app, "A");
    assert_eq!(
        panel(&app).title,
        "Automation  1 Filter: Bypass  On  Off .. On  snap 1/16"
    );
}

#[test]
fn the_wheel_and_the_pointer_keep_to_the_tracks_above_the_panel() {
    let mut app = app_of((100, 30));
    for _ in 0..12 {
        press(&mut app, "T");
    }
    press(&mut app, "1");
    app.ui.arr.row = 0;
    app.ensure_arr_visible();
    press(&mut app, "A");
    press(&mut app, "esc");
    let shown = |app: &App| -> Vec<usize> {
        let arr = app.view().arrangement.unwrap();
        arr.tracks.iter().map(|t| t.index).collect()
    };
    let over = cell(&app, 1, 0);
    for _ in 0..10 {
        mouse(&mut app, PointerKind::Wheel(Wheel::Down), over);
    }
    assert_eq!(shown(&app), [7, 8, 9, 10, 11, 12, 13]);

    let row = app.ui.arr.row;
    let (graph, names) = (geom(&app).graph(), geom(&app).lanes());
    for y in graph.y..graph.y + graph.h {
        for x in [names.x, graph.x + 40] {
            down(&mut app, (x, y));
            up(&mut app, (x, y));
        }
    }
    // The graph takes the cursor in time, never to another track.
    assert_eq!((app.ui.arr.row, cursor(&app)), (row, 40 * 120));
}

#[test]
fn a_clip_dragged_over_the_panel_stops_at_the_last_track_in_view() {
    let mut app = app_of((100, 30));
    for _ in 0..12 {
        press(&mut app, "T");
    }
    press(&mut app, "1");
    app.ui.arr.row = 0;
    app.ensure_arr_visible();
    press(&mut app, "A");
    press(&mut app, "esc");
    let from = cell(&app, 0, 0);
    let graph = geom(&app).graph();
    gesture(&mut app, from, &[(from.0, graph.y + graph.h - 1)]);
    assert_eq!(spans(&app, 6), [(0, BAR)]);
}

#[test]
fn the_geometry_without_the_panel_is_the_old_one() {
    let body = body_of(100, 30);
    assert_eq!(ArrGeom::new(body).automation(), None);
    assert_eq!(ArrGeom::new(body).lane_rows(), 11);
}
