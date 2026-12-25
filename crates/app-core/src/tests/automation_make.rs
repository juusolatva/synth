//! Making lanes: `A` on a parameter of another screen, the panel's picker and
//! the marks beside automated knobs.

use project::automation::{BYPASS_KEY, LaneTarget, TrackParam};
use project::dirty::StripParam;
use project::effect_param::param_descs;
use project::ids::synth;
use project::patch_param::PatchParamId;

use super::automation_panel::{add_lanes, app_of, lane, of_insert, panel, send, sound, strip};
use super::drum_grid::drum_app;
use super::{press, status, type_command};
use crate::auto_marks::AutoMark;
use crate::{App, Screen};

fn keys(app: &mut App, keys: &str) {
    for key in keys.split_whitespace() {
        press(app, key);
    }
}

/// The only lane of track 0: its target and value at tick 0.
fn made(app: &App) -> (LaneTarget, f32) {
    let lanes: Vec<_> = app.project.tracks[0].lanes().collect();
    assert_eq!(lanes.len(), 1, "{lanes:?}");
    let (target, lane) = &lanes[0];
    assert_eq!(lane.points.len(), 1);
    assert_eq!(lane.points[0].tick, 0);
    (target.clone(), lane.points[0].value)
}

fn assert_in_panel(app: &App) {
    assert_eq!(app.ui.screen, Screen::Arrangement);
    assert!(app.auto_focused());
    assert_eq!(app.ui.arr.row, 0);
    assert!(panel(app).lanes.iter().any(|l| l.selected));
}

/// Track 0 with its row selected on the Arrangement, the knobs off their
/// defaults.
fn with_knobs() -> App {
    let mut app = app_of((100, 30));
    let strip = &mut app.project.tracks[0].strip;
    strip.fader_db = -4.0;
    strip.pan = 0.25;
    app.ui.auto.selected = None;
    app
}

#[test]
fn a_on_the_instrument_screen_makes_the_lane_of_the_selected_row() {
    let mut app = with_knobs();
    keys(&mut app, "3");
    while app.selected_param().unwrap().row_id().0 != synth::FILTER_CUTOFF_HZ {
        press(&mut app, "j");
    }
    keys(&mut app, "l A");
    assert_in_panel(&app);
    let (target, value) = made(&app);
    assert_eq!(target, sound(None, synth::FILTER_CUTOFF_HZ));
    assert!(value > 2000.0, "the knob's value: {value}");
    assert_eq!(app.history.undo_len(), 2, "the knob, then the lane");
    // Again: the lane is only shown.
    keys(&mut app, "3 A");
    assert_in_panel(&app);
    assert_eq!(app.history.undo_len(), 2);
}

#[test]
fn a_on_a_drum_pad_automates_the_pads_sound() {
    let mut app = drum_app(Vec::new());
    keys(&mut app, "3 A");
    let note = app.project.drum_kits[0].pads[0].note;
    let (target, _) = made(&app);
    let LaneTarget::Track(TrackParam::Sound { pad, .. }) = target else {
        panic!("{target:?}");
    };
    assert_eq!(pad, Some(note));
}

#[test]
fn voices_and_the_channel_cannot_be_automated() {
    let mut app = with_knobs();
    keys(&mut app, "3");
    while app.selected_param().unwrap().row_id().0 != synth::VOICES {
        press(&mut app, "k");
    }
    keys(&mut app, "A");
    assert_eq!(status(&app), "Voices cannot be automated");
    assert!(app.status_is_error());
    let channel = "The channel cannot be automated: use the track's effects and fader";
    keys(&mut app, "f A");
    assert_eq!(status(&app), channel);
    app.ui.status = None;
    keys(&mut app, "i enter e A");
    assert!(app.ui.instrument.channel.editor.is_some(), "the editor");
    assert_eq!(status(&app), channel);
    assert_eq!(app.ui.screen, Screen::Instrument);
    assert!(!app.project.tracks[0].has_lanes());
}

#[test]
fn a_on_the_mixer_takes_what_the_area_has_selected() {
    // The Level area: the fader, of the cursor strip and not the edited track.
    let mut app = with_knobs();
    keys(&mut app, "4 A");
    assert_in_panel(&app);
    assert_eq!(made(&app), (strip(StripParam::FaderDb), -4.0));
    keys(&mut app, "4 l A");
    assert_eq!(app.ui.arr.row, 1, "the second track's strip");
    assert!(
        app.project.tracks[1]
            .lane(&strip(StripParam::FaderDb))
            .is_some()
    );

    // The Inserts area: the selected effect's bypass.
    let mut app = with_knobs();
    keys(&mut app, "4 J A");
    assert_eq!(made(&app), (of_insert(BYPASS_KEY), 0.0));

    // The Sends area: the selected send's level.
    let mut app = with_knobs();
    keys(&mut app, "4 J J A");
    assert_eq!(made(&app), (send(), -12.0));

    // The insert editor: the selected parameter.
    let mut app = with_knobs();
    keys(&mut app, "4 J e j A");
    let desc = &param_descs(app.project.tracks[0].strip.inserts[0].kind)[1];
    assert_eq!(made(&app), (of_insert(desc.key), desc.default));
    assert_eq!(app.ui.mixer.editor, None);
}

#[test]
fn only_tracks_can_be_automated() {
    let mut app = with_knobs();
    keys(&mut app, "4 l l");
    for what in ["a return", "the master"] {
        keys(&mut app, "A");
        assert_eq!(status(&app), "Only tracks can be automated", "{what}");
        assert_eq!(app.ui.screen, Screen::Mixer, "{what}");
        app.ui.status = None;
        keys(&mut app, "l");
    }
    keys(&mut app, "h h J A");
    assert_eq!(app.ui.screen, Screen::Mixer);
    assert_eq!(status(&app), "no insert selected", "a track with no effect");
}

#[test]
fn a_33rd_lane_is_refused_and_says_so() {
    let mut app = with_knobs();
    let lanes: Vec<_> = (0..32)
        .map(|i| (sound(Some(i), synth::FILTER_CUTOFF_HZ), lane(&[(0, 100.0)])))
        .collect();
    add_lanes(&mut app, &lanes);
    keys(&mut app, "4 A");
    assert!(
        status(&app).ends_with("at most 32 lanes per track"),
        "{}",
        status(&app)
    );
    assert_eq!(app.ui.screen, Screen::Mixer, "nothing to show");
    assert_eq!(app.project.tracks[0].lane_count(), 32);
}

/// The labels of the open picker.
fn picker(app: &App) -> (Vec<String>, usize) {
    let view = app.view().picker.expect("a picker");
    assert_eq!(view.title, "Param");
    (view.items, view.selected)
}

#[test]
fn the_picker_lists_the_track_s_parameters_in_order() {
    let mut app = with_knobs();
    keys(&mut app, "A a");
    let (items, selected) = picker(&app);
    assert_eq!(selected, 0);
    assert_eq!(items[..2], ["  Fader", "  Pan"]);
    assert_eq!(items[2], "  Filter mode");
    let at = |label: &str| items.iter().position(|i| i == label).expect(label);
    let order = [
        "  Filter cutoff",
        "  Trim",
        "  Send Hall",
        "  1 Filter: Bypass",
        "  1 Filter: Cutoff",
        "  LFO rate",
    ]
    .map(at);
    assert!(order.is_sorted(), "{order:?}");
    assert!(!items.iter().any(|i| i.contains("Voices")));
    for item in &items {
        assert!(
            item.chars().count() <= 32 && !item.contains('\u{2026}'),
            "{item}"
        );
    }
}

#[test]
fn choosing_makes_a_lane_and_one_with_a_lane_is_marked_and_only_selected() {
    for open in ["a", "ctrl-a"] {
        let mut app = with_knobs();
        keys(&mut app, "A");
        press(&mut app, open);
        keys(&mut app, "j enter");
        assert_eq!(made(&app), (strip(StripParam::Pan), 0.25), "{open}");
        assert!(app.auto_focused());
        assert_eq!(panel(&app).lanes[0].name, "Pan");
        press(&mut app, open);
        let (items, selected) = picker(&app);
        assert_eq!(
            (items[1].as_str(), selected),
            ("A Pan", 1),
            "the current one"
        );
        keys(&mut app, "k enter");
        assert_eq!(app.project.tracks[0].lane_count(), 2);
        assert_eq!(panel(&app).lanes.iter().position(|l| l.selected), Some(0));
        press(&mut app, open);
        keys(&mut app, "j enter");
        assert_eq!(panel(&app).lanes.iter().position(|l| l.selected), Some(1));
        assert_eq!(app.history.undo_len(), 2);
        keys(&mut app, "a esc");
        assert!(app.auto_focused() && app.ui.picker.is_none());
    }
}

#[test]
fn a_drum_track_s_picker_is_of_the_selected_pad() {
    let mut app = drum_app(Vec::new());
    // The second pad, chosen on the Instrument screen.
    keys(&mut app, "3 K 1 A a");
    let kit = &app.project.drum_kits[0];
    let pad = app.project.patch(kit.pads[1].patch()).unwrap().name.clone();
    let note = kit.pads[1].note;
    let (items, _) = picker(&app);
    let cutoff = format!("  {pad} Filter cutoff");
    let at = items.iter().position(|i| *i == cutoff).expect(&cutoff);
    for _ in 0..at {
        press(&mut app, "j");
    }
    keys(&mut app, "enter");
    let param = PatchParamId(synth::FILTER_CUTOFF_HZ);
    let pad = Some(note);
    let target = LaneTarget::Track(TrackParam::Sound { pad, param });
    assert!(app.project.tracks[0].lane(&target).is_some());
}

#[test]
fn automated_knobs_are_marked_and_a_lane_that_is_off_is_marked_off() {
    let mut app = with_knobs();
    let mut off = lane(&[(0, 0.0)]);
    off.muted = true;
    add_lanes(
        &mut app,
        &[
            (strip(StripParam::FaderDb), lane(&[(0, 0.0)])),
            (strip(StripParam::Pan), off.clone()),
            (send(), lane(&[(0, -6.0)])),
            (sound(None, synth::FILTER_CUTOFF_HZ), lane(&[(0, 500.0)])),
            (sound(None, synth::FILTER_RESONANCE), off.clone()),
            (of_insert("cutoff_hz"), lane(&[(0, 500.0)])),
            (of_insert("resonance"), off),
        ],
    );
    keys(&mut app, "4");
    let mixer = app.view().mixer.unwrap();
    let marked = &mixer.strips[0];
    let marks = (marked.fader_mark, marked.pan_mark, marked.sends[0].mark);
    let (on, is_off) = (Some(AutoMark::On), Some(AutoMark::Off));
    assert_eq!(marks, (on, is_off, on));
    assert_eq!(mixer.strips[1].fader_mark, None, "the other track");
    assert_eq!(mixer.master.fader_mark, None);

    keys(&mut app, "J e");
    let editor = app.view().mixer.unwrap().editor.unwrap();
    let rows: Vec<_> = editor.rows.iter().filter_map(|r| r.mark).collect();
    assert_eq!(rows.len(), 2, "cutoff and resonance");
    assert!(rows.contains(&AutoMark::On) && rows.contains(&AutoMark::Off));

    keys(&mut app, "esc 3");
    let marked: Vec<_> = app
        .view()
        .instrument
        .unwrap()
        .rows
        .into_iter()
        .filter_map(|r| Some((r.label, r.mark?)))
        .collect();
    let expected = [("Cutoff", AutoMark::On), ("Resonance", AutoMark::Off)];
    assert_eq!(marked, expected.map(|(l, m)| (l.to_owned(), m)));
}

#[test]
fn a_pads_mark_shows_with_that_pad_selected() {
    let mut app = drum_app(Vec::new());
    let pad = Some(app.project.drum_kits[0].pads[0].note);
    let cutoff = sound(pad, synth::FILTER_CUTOFF_HZ);
    add_lanes(&mut app, &[(cutoff, lane(&[(0, 500.0)]))]);
    let marks = |app: &App| {
        let rows = app.view().instrument.unwrap().rows;
        rows.iter().filter_map(|r| r.mark).collect::<Vec<_>>()
    };
    keys(&mut app, "3");
    assert_eq!(marks(&app), [AutoMark::On]);
    keys(&mut app, "K");
    assert_eq!(marks(&app), [], "another pad");
}

#[test]
fn the_instrument_help_lists_a_but_not_on_the_channel() {
    let mut app = with_knobs();
    let listed = |app: &mut App| {
        press(app, "?");
        let groups = app.view().help.unwrap().groups;
        press(app, "esc");
        let entries = groups.iter().flat_map(|g| &g.entries);
        entries.filter(|e| e.description == "Automate this").count()
    };
    keys(&mut app, "3");
    assert_eq!(listed(&mut app), 1);
    keys(&mut app, "f");
    assert_eq!(listed(&mut app), 0);
    type_command(&mut app, "new!");
}

#[test]
fn the_selected_lane_follows_its_effect() {
    let mut app = with_knobs();
    let filter = app.project.tracks[0].strip.inserts[0].clone();
    app.project.tracks[0].strip.inserts = vec![filter.clone(), filter];
    let cutoff = |index| LaneTarget::Insert {
        index,
        key: "cutoff_hz".to_owned(),
    };
    let lanes = [500.0, 9000.0].map(|hz| lane(&[(0, hz)]));
    let [low, high] = lanes;
    add_lanes(&mut app, &[(cutoff(0), low), (cutoff(1), high)]);
    let shows = |app: &App, name: &str, hz: &str| {
        let title = panel(app).title;
        let said = status(app);
        assert!(
            title.contains(name) && title.contains(hz),
            "{title}, {said}"
        );
    };
    keys(&mut app, "A }");
    shows(&app, "2 Filter: Cutoff", "9000 Hz");
    // The second effect goes first.
    keys(&mut app, "4 J j < 1");
    shows(&app, "1 Filter: Cutoff", "9000 Hz");
    keys(&mut app, "u");
    shows(&app, "2 Filter: Cutoff", "9000 Hz");
    keys(&mut app, "ctrl-r");
    shows(&app, "1 Filter: Cutoff", "9000 Hz");
    // The effect goes, and its lane with it: the lane that is left is shown.
    keys(&mut app, "4 J x 1");
    shows(&app, "1 Filter: Cutoff", "500 Hz");
}
