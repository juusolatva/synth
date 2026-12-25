//! Knobs turned under an automation lane: what is held, what is said and when
//! the lanes drive again.

use engine::{Command, TransportCmd};
use project::automation::{AutoLane, AutoPoint, BYPASS_KEY, LaneTarget, TrackParam, compile_lane};
use project::dirty::StripParam;
use project::edit::Edit;
use project::ids::{ParamId, ReturnId, StripId, synth};
use project::model::{EffectKind, InsertModel, ReturnModel, SendModel};
use project::patch_param::PatchParamId;

use super::hit::{body_of, set_body};
use super::mirror::{mirror, settle};
use super::pointer_mixer::{Geo, down, up};
use super::{press, sent, status, type_command};
use crate::lane_hold::LET_GO_MS;
use crate::{App, default_song};

const RETURN: ReturnId = ReturnId(500);
const PLAYING: &str = "is automated: the lane takes over when you let go";
const STOPPED: &str = "is automated: the lane takes over when playback starts";

fn lane(value: f32) -> AutoLane {
    AutoLane {
        muted: false,
        points: vec![AutoPoint {
            tick: 0,
            value,
            hold: false,
        }],
    }
}

fn fader() -> LaneTarget {
    LaneTarget::Track(TrackParam::Strip(StripParam::FaderDb))
}

fn cutoff() -> LaneTarget {
    let param = PatchParamId(synth::FILTER_CUTOFF_HZ);
    LaneTarget::Track(TrackParam::Sound { pad: None, param })
}

fn of_insert(key: &str) -> LaneTarget {
    let key = key.to_owned();
    LaneTarget::Insert { index: 0, key }
}

fn set_lane(app: &mut App, target: LaneTarget, lane: Option<AutoLane>) {
    let track = app.project.tracks[0].id;
    let edit = Edit::SetLane {
        track,
        target,
        lane,
    };
    assert!(app.edit("Lane", edit, None), "{:?}", app.ui.status);
    app.flush();
}

/// The default song with a Filter insert and a send on its track.
fn with_strip(mut app: App) -> App {
    let target = StripId::Track(app.project.tracks[0].id);
    let ret = ReturnModel {
        id: RETURN,
        name: "Hall".into(),
        slot: app.project.free_return_slot().unwrap(),
        ..ReturnModel::default()
    };
    let insert = InsertModel {
        kind: EffectKind::Filter,
        ..InsertModel::default()
    };
    let send = SendModel {
        to: RETURN,
        level_db: -12.0,
        pre_fader: false,
    };
    for edit in [
        Edit::AddReturn { index: 0, ret },
        Edit::AddInsert {
            target,
            index: 0,
            insert,
        },
        Edit::AddSend {
            target,
            index: 0,
            send,
        },
    ] {
        assert!(app.edit("Setup", edit, None), "{:?}", app.ui.status);
    }
    app
}

/// A recording app with a fader lane, on the Mixer.
fn automated() -> App {
    on_mixer(App::recording(default_song()))
}

/// As [`automated`], feeding an engine.
fn automated_mirror() -> App {
    on_mixer(App::mirrored(default_song()))
}

fn turn_fader(target: StripId, value: f32) -> Edit {
    Edit::SetStripParam {
        target,
        param: StripParam::FaderDb,
        value,
    }
}

fn on_mixer(mut app: App) -> App {
    set_lane(&mut app, fader(), Some(lane(-6.0)));
    press(&mut app, "4");
    app
}

fn playing() -> App {
    let mut app = automated();
    press(&mut app, "space");
    app
}

fn follows(app: &App) -> usize {
    let follow = |c: &&Command| **c == Command::FollowLanes;
    sent(app).iter().filter(follow).count()
}

fn id_of(app: &App, target: &LaneTarget) -> ParamId {
    let track = &app.project.tracks[0];
    compile_lane(&app.project, track, target)
        .expect("the lane")
        .id
}

#[test]
fn a_lane_edit_sends_the_score_and_lets_the_lanes_drive() {
    let mut app = App::recording(default_song());
    set_lane(&mut app, fader(), Some(lane(-6.0)));
    let tail = &sent(&app)[sent(&app).len() - 4..];
    assert!(
        matches!(
            tail,
            [
                Command::BatchBegin,
                Command::SetScore(_),
                Command::FollowLanes,
                Command::BatchEnd
            ]
        ),
        "{tail:?}"
    );
    set_lane(&mut app, fader(), None);
    press(&mut app, "u");
    press(&mut app, "ctrl-r");
    assert_eq!(follows(&app), 4, "removing, undo and redo too");
}

#[test]
fn a_turned_knob_is_let_go_a_second_after_the_last_turn() {
    let mut app = playing();
    let before = follows(&app);
    app.tick(10_000);
    press(&mut app, "j");
    assert_eq!(status(&app), format!("Fader {PLAYING}"));
    app.ui.status = None;
    app.tick(10_600);
    press(&mut app, "j");
    assert_eq!(status(&app), "", "said once per hold");
    app.tick(11_599);
    assert_eq!(follows(&app), before);
    app.tick(11_600);
    assert_eq!(follows(&app), before + 1);
    app.tick(20_000);
    assert_eq!(follows(&app), before + 1, "once");
    press(&mut app, "j");
    assert_eq!(status(&app), format!("Fader {PLAYING}"), "a new hold");
}

#[test]
fn the_engine_holds_the_lane_until_the_app_lets_go() {
    let mut app = App::mirrored(default_song());
    set_lane(&mut app, fader(), Some(lane(-6.0)));
    let id = id_of(&app, &fader());
    press(&mut app, "4");
    press(&mut app, "space");
    settle(&mut app);
    assert_eq!(mirror(&mut app).engine.lane_value(id), Some(-6.0));
    app.tick(1_000);
    press(&mut app, "j");
    settle(&mut app);
    assert_eq!(mirror(&mut app).engine.lane_value(id), None, "held");
    app.tick(2_000);
    settle(&mut app);
    assert_eq!(mirror(&mut app).engine.lane_value(id), Some(-6.0));
}

#[test]
fn a_knob_turned_while_stopped_waits_for_playback() {
    let mut app = automated();
    let before = follows(&app);
    press(&mut app, "j");
    assert_eq!(status(&app), format!("Fader {STOPPED}"));
    app.tick(60_000);
    assert_eq!(follows(&app), before, "the engine keeps the knob");
    press(&mut app, "space");
    app.tick(120_000);
    assert_eq!(follows(&app), before, "Play ended the hold by itself");
    press(&mut app, "j");
    assert_eq!(status(&app), format!("Fader {PLAYING}"));
}

#[test]
fn an_open_drag_holds_on_to_the_knob() {
    let mut app = automated();
    set_body(&mut app, body_of(100, 30));
    press(&mut app, "space");
    let before = follows(&app);
    let geo = Geo::of(&app);
    app.tick(1_000);
    down(&mut app, geo.fader(Some(0), 6));
    assert_eq!(status(&app), format!("Fader {PLAYING}"));
    app.tick(30_000);
    assert_eq!(follows(&app), before, "the button is still down");
    up(&mut app, geo.fader(Some(0), 6));
    app.tick(30_016);
    assert_eq!(follows(&app), before + 1);
}

#[test]
fn undo_turns_a_knob_too() {
    let mut app = automated();
    press(&mut app, "j");
    press(&mut app, "space");
    let before = follows(&app);
    app.tick(5_000);
    press(&mut app, "u");
    app.tick(5_999);
    assert_eq!(follows(&app), before);
    app.tick(6_000);
    assert_eq!(follows(&app), before + 1);
}

#[test]
fn a_knob_without_a_lane_that_drives_holds_nothing() {
    let mut app = playing();
    let before = follows(&app);
    press(&mut app, "L");
    assert_eq!(status(&app), "", "the pan has no lane");
    let muted = AutoLane {
        muted: true,
        ..lane(-6.0)
    };
    set_lane(&mut app, fader(), Some(muted));
    press(&mut app, "j");
    assert_eq!(status(&app), "", "a muted lane");
    app.tick(10_000);
    assert_eq!(follows(&app), before + 1, "the lane edit's own");
}

#[test]
fn starting_seeking_and_stopping_end_the_hold() {
    let cases: [(&str, &[&str]); 4] = [
        ("stop", &["space"]),
        ("to the start", &["home"]),
        ("play from the cursor", &["1", "P", "4"]),
        ("seek to the cursor", &["1", "g", "4"]),
    ];
    for (what, keys) in cases {
        let mut app = playing();
        press(&mut app, "j");
        let before = follows(&app);
        for key in keys {
            press(&mut app, key);
        }
        app.tick(10_000);
        assert_eq!(follows(&app), before, "{what}");
        app.ui.status = None;
        press(&mut app, "j");
        assert!(status(&app).starts_with("Fader is automated"), "{what}");
    }
}

#[test]
fn a_recording_and_a_resync_end_the_hold() {
    for what in ["record", "resync", "load"] {
        let mut app = automated();
        press(&mut app, "j");
        app.ui.status = None;
        match what {
            "record" => press(&mut app, "r"),
            "resync" => app.sync_engine(),
            _ => {
                let song = app.project.clone();
                app.load_project(song, None);
            }
        }
        assert!(!app.lane_hold.holds(id_of(&app, &fader())), "{what}");
    }
}

#[test]
fn a_lane_edit_is_heard_over_a_turned_knob() {
    let mut app = playing();
    press(&mut app, "j");
    let before = follows(&app);
    set_lane(&mut app, fader(), Some(lane(-3.0)));
    assert!(!app.lane_hold.holds(id_of(&app, &fader())));
    app.tick(10_000);
    assert_eq!(follows(&app), before + 1, "the lane edit's own");
}

#[test]
fn every_kind_of_knob_is_named_when_it_takes_over() {
    let mut app = with_strip(App::recording(default_song()));
    let track = app.project.tracks[0].id;
    let target = StripId::Track(track);
    let patch = app.project.patches[0].id;
    let param = |param, value| Edit::SetStripParam {
        target,
        param,
        value,
    };
    let send = |level_db, pre_fader| Edit::SetSend {
        target,
        index: 0,
        send: SendModel {
            to: RETURN,
            level_db,
            pre_fader,
        },
    };
    let send_lane = LaneTarget::Track(TrackParam::Send(RETURN));
    let trim = LaneTarget::Track(TrackParam::Strip(StripParam::TrimDb));
    let pan = LaneTarget::Track(TrackParam::Strip(StripParam::Pan));
    let cases = [
        (trim, "Trim", param(StripParam::TrimDb, 3.0)),
        (pan, "Pan", param(StripParam::Pan, 0.5)),
        (send_lane, "Send Hall", send(-3.0, false)),
        (
            of_insert("cutoff_hz"),
            "1 Filter: Cutoff",
            Edit::SetInsertParam {
                target,
                index: 0,
                key: "cutoff_hz".into(),
                value: Some(700.0),
            },
        ),
        (
            of_insert(BYPASS_KEY),
            "1 Filter: Bypass",
            Edit::SetInsertBypass {
                target,
                index: 0,
                bypass: true,
            },
        ),
        (
            cutoff(),
            "Filter cutoff",
            Edit::SetPatchParam {
                patch,
                id: PatchParamId(synth::FILTER_CUTOFF_HZ),
                value: 900.0,
            },
        ),
    ];
    for (target, name, edit) in cases {
        set_lane(&mut app, target.clone(), Some(lane(0.5)));
        app.ui.status = None;
        assert!(app.edit("Knob", edit, None), "{name}");
        assert_eq!(status(&app), format!("{name} {STOPPED}"));
        assert!(app.lane_hold.holds(id_of(&app, &target)), "{name}");
    }
    // The pre/post switch sends the level again but turns nothing.
    set_lane(&mut app, fader(), Some(lane(-6.0)));
    app.ui.status = None;
    assert!(app.edit("Send pre", send(-3.0, true), None));
    assert_eq!(status(&app), "");
}

#[test]
fn a_pads_parameter_is_named_after_the_pad() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "track");
    press(&mut app, "3");
    press(&mut app, "p");
    for _ in 0..20 {
        press(&mut app, "down");
    }
    press(&mut app, "enter");
    let at = app
        .project
        .tracks
        .iter()
        .position(|t| t.instrument.is_kit());
    let track = app.project.tracks[at.expect("a drum track")].clone();
    let kit = &app.project.drum_kits[0];
    let pad = kit.pads[0];
    let patch = app.project.patch(pad.patch()).unwrap();
    let (pad_name, patch) = (patch.name.clone(), patch.id);
    let id = PatchParamId(synth::FILTER_CUTOFF_HZ);
    let edit = Edit::SetLane {
        track: track.id,
        target: LaneTarget::Track(TrackParam::Sound {
            pad: Some(pad.note),
            param: id,
        }),
        lane: Some(lane(500.0)),
    };
    assert!(app.edit("Lane", edit, None));
    let edit = Edit::SetPatchParam {
        patch,
        id,
        value: 900.0,
    };
    assert!(app.edit("Knob", edit, None));
    assert_eq!(status(&app), format!("{pad_name} Filter cutoff {STOPPED}"));
}

#[test]
fn only_a_transport_that_moves_ends_the_hold() {
    let mut app = automated();
    press(&mut app, "j");
    let id = id_of(&app, &fader());
    let pause = app.lane_hold.transport_command(TransportCmd::Pause);
    assert_eq!(pause, Command::Transport(TransportCmd::Pause));
    assert!(app.lane_hold.holds(id));
    app.lane_hold.transport_command(TransportCmd::Seek(0));
    assert!(!app.lane_hold.holds(id));
}

#[test]
fn moving_an_insert_ends_the_hold_as_it_does_in_the_engine() {
    let mut app = with_strip(App::mirrored(default_song()));
    let target = StripId::Track(app.project.tracks[0].id);
    let second = Edit::AddInsert {
        target,
        index: 1,
        insert: InsertModel {
            kind: EffectKind::Filter,
            ..InsertModel::default()
        },
    };
    assert!(app.edit("Second", second, None));
    let automated = of_insert("cutoff_hz");
    set_lane(&mut app, automated.clone(), Some(lane(500.0)));
    let turn = |app: &mut App, value| {
        let edit = Edit::SetInsertParam {
            target,
            index: 0,
            key: "cutoff_hz".into(),
            value: Some(value),
        };
        app.ui.status = None;
        assert!(app.edit("Knob", edit, None));
        assert_eq!(status(app), format!("1 Filter: Cutoff {STOPPED}"));
    };
    turn(&mut app, 700.0);
    for (from, to) in [(0, 1), (1, 0)] {
        let edit = Edit::MoveInsert { target, from, to };
        assert!(app.edit("Move", edit, None));
    }
    settle(&mut app);
    let id = id_of(&app, &automated);
    assert_eq!(mirror(&mut app).engine.lane_value(id), Some(500.0));
    assert!(!app.lane_hold.holds(id));
    turn(&mut app, 900.0);
}

#[test]
fn a_send_removed_and_restored_is_no_longer_held() {
    let mut app = with_strip(App::recording(default_song()));
    let target = StripId::Track(app.project.tracks[0].id);
    let send_lane = LaneTarget::Track(TrackParam::Send(RETURN));
    set_lane(&mut app, send_lane.clone(), Some(lane(-6.0)));
    let turn = |app: &mut App, level_db| {
        let send = SendModel {
            to: RETURN,
            level_db,
            pre_fader: false,
        };
        let edit = Edit::SetSend {
            target,
            index: 0,
            send,
        };
        app.ui.status = None;
        assert!(app.edit("Knob", edit, None));
        assert_eq!(status(app), format!("Send Hall {STOPPED}"));
    };
    turn(&mut app, -3.0);
    let id = id_of(&app, &send_lane);
    let remove = Edit::RemoveSend { target, index: 0 };
    assert!(app.edit("Remove send", remove, None));
    press(&mut app, "u");
    assert!(!app.lane_hold.holds(id));
    turn(&mut app, -9.0);
}

#[test]
fn an_undo_or_redo_that_takes_over_a_lane_says_so() {
    let mut app = automated();
    press(&mut app, "j");
    for key in ["u", "ctrl-r"] {
        // Starting and stopping ends the hold the step before left.
        press(&mut app, "space");
        press(&mut app, "space");
        press(&mut app, key);
        assert_eq!(status(&app), format!("Fader {STOPPED}"), "{key}");
    }
}

/// The engine holds the knob and ends the hold at the insert that follows it
/// in the same batch.
#[test]
fn a_knob_turned_before_an_insert_in_one_edit_is_not_held() {
    let mut app = automated_mirror();
    let target = StripId::Track(app.project.tracks[0].id);
    let turn = Edit::SetStripParam {
        target,
        param: StripParam::FaderDb,
        value: -20.0,
    };
    let add = Edit::AddInsert {
        target,
        index: 0,
        insert: InsertModel {
            kind: EffectKind::Filter,
            ..InsertModel::default()
        },
    };
    assert!(app.edit("Both", Edit::Group(vec![turn.clone(), add]), None));
    settle(&mut app);
    let id = id_of(&app, &fader());
    assert_eq!(mirror(&mut app).engine.lane_value(id), Some(-6.0));
    assert!(!app.lane_hold.holds(id));
    // The other way round the knob comes after, and is held.
    assert!(app.edit("Back", turn_fader(target, 0.0), None));
    let remove = Edit::RemoveInsert { target, index: 0 };
    assert!(app.edit("Both", Edit::Group(vec![remove, turn]), None));
    settle(&mut app);
    assert_eq!(mirror(&mut app).engine.lane_value(id), None);
    assert!(app.lane_hold.holds(id));
}

/// The insert appended moves nothing and the lane keeps its id, but the engine
/// ends every hold at a command that could renumber.
#[test]
fn an_insert_added_later_ends_the_hold() {
    let mut app = automated_mirror();
    let target = StripId::Track(app.project.tracks[0].id);
    press(&mut app, "j");
    settle(&mut app);
    let add = Edit::AddInsert {
        target,
        index: 0,
        insert: InsertModel::default(),
    };
    assert!(app.edit("Add", add, None));
    settle(&mut app);
    let id = id_of(&app, &fader());
    assert_eq!(mirror(&mut app).engine.lane_value(id), Some(-6.0));
    assert!(!app.lane_hold.holds(id));
}

/// A mirrored, playing app with a lane on the send `RETURN`, and the lane's id.
fn playing_send_lane() -> (App, ParamId) {
    let mut app = with_strip(App::mirrored(default_song()));
    let send_lane = LaneTarget::Track(TrackParam::Send(RETURN));
    set_lane(&mut app, send_lane.clone(), Some(lane(-6.0)));
    press(&mut app, "space");
    settle(&mut app);
    let id = id_of(&app, &send_lane);
    (app, id)
}

/// Makes `edits` and undoes them all while the engine takes nothing, then
/// checks that the lane of `id` drives again.
fn undo_in_a_full_queue((mut app, id): (App, ParamId), edits: Vec<Edit>) {
    app.recorder.as_mut().unwrap().room = 0;
    let steps = edits.len();
    for edit in edits {
        assert!(app.edit("Step", edit, None), "{:?}", app.ui.status);
    }
    for _ in 0..steps {
        press(&mut app, "u");
    }
    app.recorder.as_mut().unwrap().room = usize::MAX;
    app.tick(app.now_ms + LET_GO_MS);
    settle(&mut app);
    assert_eq!(mirror(&mut app).engine.lane_value(id), Some(-6.0));
}

/// The score of the undo takes the place of the removal's, so the engine never
/// sees one that would end the hold.
#[test]
fn a_held_send_restored_in_a_full_queue_is_let_go() {
    let (mut app, id) = playing_send_lane();
    let target = StripId::Track(app.project.tracks[0].id);
    let send = SendModel {
        to: RETURN,
        level_db: -3.0,
        pre_fader: false,
    };
    let turn = Edit::SetSend {
        target,
        index: 0,
        send,
    };
    assert!(app.edit("Knob", turn, None));
    settle(&mut app);
    assert_eq!(mirror(&mut app).engine.lane_value(id), None, "held");
    let remove = Edit::RemoveSend { target, index: 0 };
    undo_in_a_full_queue((app, id), vec![remove]);
}

/// The score of the last undo goes into the batch before it, so the restored
/// level reaches an engine whose score drives it already.
#[test]
fn a_send_level_restored_behind_its_score_holds_nothing() {
    let (app, id) = playing_send_lane();
    let target = StripId::Track(app.project.tracks[0].id);
    let remove = Edit::RemoveSend { target, index: 0 };
    let add = Edit::AddInsert {
        target,
        index: 0,
        insert: InsertModel::default(),
    };
    undo_in_a_full_queue((app, id), vec![remove, add]);
}

/// A whole patch without the oscillator ends the hold, and its undo sends no
/// value of the knob.
#[test]
fn a_held_oscillator_restored_in_a_full_queue_is_let_go() {
    let mut app = App::mirrored(default_song());
    let param = PatchParamId(synth::osc(2, synth::OSC_LEVEL));
    let level = LaneTarget::Track(TrackParam::Sound { pad: None, param });
    set_lane(&mut app, level.clone(), Some(lane(0.25)));
    press(&mut app, "space");
    let mut patch = app.project.patches[0].clone();
    let turn = Edit::SetPatchParam {
        patch: patch.id,
        id: param,
        value: 0.9,
    };
    assert!(app.edit("Knob", turn, None));
    settle(&mut app);
    let id = id_of(&app, &level);
    assert_eq!(mirror(&mut app).engine.lane_value(id), None, "held");
    patch.oscs.truncate(2);
    app.recorder.as_mut().unwrap().room = 0;
    assert!(app.edit("Sound", Edit::SetPatch { patch }, None));
    press(&mut app, "u");
    app.recorder.as_mut().unwrap().room = usize::MAX;
    app.tick(app.now_ms + LET_GO_MS);
    settle(&mut app);
    assert_eq!(mirror(&mut app).engine.lane_value(id), Some(0.25));
}

/// The pre/post switch sends the send's level again, which the engine could
/// take for a turn: the lanes are told to drive once, and not while a knob is
/// held.
#[test]
fn a_value_sent_again_lets_the_lanes_drive_once() {
    let mut app = with_strip(App::recording(default_song()));
    let target = StripId::Track(app.project.tracks[0].id);
    let send_lane = LaneTarget::Track(TrackParam::Send(RETURN));
    set_lane(&mut app, send_lane, Some(lane(-6.0)));
    set_lane(&mut app, fader(), Some(lane(-6.0)));
    let switch = |app: &mut App, pre_fader| {
        let send = SendModel {
            to: RETURN,
            level_db: -12.0,
            pre_fader,
        };
        let edit = Edit::SetSend {
            target,
            index: 0,
            send,
        };
        assert!(app.edit("Pre", edit, None));
        let before = follows(app);
        for _ in 0..3 {
            app.tick(app.now_ms + LET_GO_MS);
            app.flush();
        }
        follows(app) - before
    };
    assert_eq!(switch(&mut app, true), 1);
    assert!(app.edit("Knob", turn_fader(target, -20.0), None));
    assert_eq!(switch(&mut app, false), 0, "stopped, a knob is held");
}
