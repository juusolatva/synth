//! Engine-mirror property test (PLAN.md 10): after any sequence of edits a
//! real engine fed through the outbox has the mixer, score and patches of a
//! from-scratch build of the project (also while the engine queue is blocked
//! and commands pile up).

use engine::build::mixer_commands;
use engine::state::{InstrumentState, MixerState};
use engine::synth::compile_patch;
use engine::{Engine, EngineConfig};
use project::compile::{Score, compile_all};
use project::edit::Edit;
use project::ids::PatternId;
use project::model::{Clip, InstrumentRef};
use proptest::prelude::*;

use super::lane_actions::{LaneAction, check_driven, lane_action, seed_lanes};
use super::mixer_actions::{MixerAction, action, resolve, resolve_group};
use super::{press, type_command};
use crate::lane_hold::LET_GO_MS;
use crate::outbox::MirrorEngine;
use crate::{App, default_song};

#[derive(Debug, Clone)]
enum Op {
    Key(&'static str),
    Bpm(u16),
    /// `:bars N`: resizes the edited pattern (and its clip and loop).
    Bars(u8),
    /// Time passes (ms): lets velocity edits coalesce or not.
    Wait(u16),
    /// Longer than a turned knob holds off its lane.
    LetGo,
    /// The engine queue stops accepting commands, or accepts them again.
    Block,
    Unblock,
    /// One mixer edit, or a group of two or three.
    Mixer(MixerAction),
    Group(Vec<MixerAction>),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        6 => Just(Op::Key("enter")),
        2 => Just(Op::Key("x")),
        3 => Just(Op::Key("]")),
        3 => Just(Op::Key("[")),
        3 => Just(Op::Key("l")),
        2 => Just(Op::Key("h")),
        2 => Just(Op::Key("L")),
        2 => Just(Op::Key("k")),
        2 => Just(Op::Key("j")),
        1 => Just(Op::Key("K")),
        1 => Just(Op::Key("J")),
        1 => Just(Op::Key("}")),
        1 => Just(Op::Key("{")),
        2 => Just(Op::Key("ctrl-l")),
        3 => Just(Op::Key("u")),
        3 => Just(Op::Key("ctrl-r")),
        2 => Just(Op::Key("space")),
        2 => (20u16..400).prop_map(Op::Bpm),
        2 => (1u8..9).prop_map(Op::Bars),
        2 => (0u16..800).prop_map(Op::Wait),
        6 => Just(Op::LetGo),
        // Turned knobs are let go only while the song plays.
        4 => Just(Op::Key("space")),
        10 => lane_action().prop_map(|a| Op::Mixer(MixerAction::Lane(a))),
        1 => Just(Op::Block),
        1 => Just(Op::Unblock),
        8 => action().prop_map(Op::Mixer),
        3 => prop::collection::vec(action(), 2..4).prop_map(Op::Group),
        // The picker: open, move, confirm.
        2 => Just(Op::Key("p")),
        2 => Just(Op::Key("down")),
        2 => Just(Op::Key("up")),
    ]
}

/// The default song plus a second pattern with its own clip.
pub(super) fn start_app() -> App {
    let mut app = App::mirrored(default_song());
    let track = app.project.tracks[0].id;
    let mut second = app.project.patterns[0].clone();
    second.id = PatternId(app.project.alloc_id());
    second.name = "Pattern 2".into();
    let id = second.id;
    assert!(app.edit("Add pattern", Edit::AddPattern { pattern: second }, None));
    let clip = Clip {
        id: project::ids::ClipId(app.project.alloc_session_id()),
        pattern: id,
        start: 15360, // after the default 4-bar clip
        length: 7680,
        ..Clip::default()
    };
    assert!(app.edit("Add clip", Edit::AddClip { track, clip }, None));
    app
}

fn same_content(a: &Score, b: &Score) -> bool {
    a.tracks == b.tracks
        && a.tempo == b.tempo
        && a.loop_region == b.loop_region
        && a.song_end == b.song_end
}

pub(super) fn mirror(app: &mut App) -> &mut MirrorEngine {
    app.recorder.as_mut().unwrap().mirror.as_mut().unwrap()
}

/// Runs the engine until it has taken everything the outbox can give it
/// (an unblock may release more than the queue holds), then one more block.
pub(super) fn settle(app: &mut App) {
    for _ in 0..200 {
        app.flush();
        let m = mirror(app);
        m.engine.process(&mut [0.0; 128]);
        m.handle.collect_garbage();
        if m.handle.queued() == 0 && app.outbox.is_empty() {
            break;
        }
    }
    let m = mirror(app);
    m.engine.process(&mut [0.0; 128]);
    m.handle.collect_garbage();
}

/// The mixer of a bare engine built from `app.project` alone.
pub(super) fn fresh_state(app: &App) -> MixerState {
    let (mut engine, mut handle) = Engine::bare(EngineConfig {
        sample_rate: 48_000,
    });
    let cmds = mixer_commands(&app.project, 48_000);
    handle.send_batch(cmds).expect("the mixer fits the queue");
    engine.process(&mut [0.0; 128]);
    engine.mixer_state()
}

pub(super) fn check(app: &mut App) {
    settle(app);
    let engine = &app
        .recorder
        .as_ref()
        .unwrap()
        .mirror
        .as_ref()
        .unwrap()
        .engine;
    compare(app, engine);
}

/// Whether `engine` has what a fresh build of the app's project has.
pub(super) fn compare(app: &App, engine: &Engine) {
    let want_mixer = fresh_state(app);
    let expected = compile_all(&app.project, 48_000);
    // Every synth's patch and every drum pad's, as `(slot, pad, patch)`.
    let patches: Vec<_> = app
        .project
        .tracks
        .iter()
        .flat_map(|t| {
            let played = app.project.played_patches(t.instrument);
            let slot = usize::from(t.slot.0);
            played.into_iter().map(move |(pad, id)| (slot, pad, id))
        })
        .map(|(slot, pad, id)| {
            let spec = app.project.patch(id).unwrap();
            (slot, pad, compile_patch(spec))
        })
        .collect();
    let state = engine.mixer_state();
    assert_eq!(state.tracks, want_mixer.tracks, "track strips");
    assert_eq!(state.returns, want_mixer.returns, "return strips");
    assert_eq!(state.subs, want_mixer.subs, "channel strips");
    assert_eq!(state.master, want_mixer.master, "master");
    assert_eq!(state.pan_law, want_mixer.pan_law, "pan law");
    assert_eq!(state.routing, want_mixer.routing, "routing");
    // Which slots have a synth or a kit; what they play is compared below, as
    // the state keeps the last whole patch and not the knobs turned since.
    let kinds = |s: &MixerState| -> Vec<Option<bool>> {
        let kind = |i: &InstrumentState| i.patch.is_some();
        s.instruments.iter().map(|i| i.as_ref().map(kind)).collect()
    };
    assert_eq!(kinds(&state), kinds(&want_mixer), "instruments");
    let got = engine.score().expect("a score was sent");
    assert!(
        same_content(got, &expected),
        "the score differs from a full compile:\n got {got:?}\n want {expected:?}"
    );
    check_driven(app, engine, got);
    for (slot, pad, patch) in patches {
        let held = match pad {
            None => engine.live_patch(slot),
            Some(pad) => engine.live_pad_patch(slot, pad),
        };
        assert_eq!(held, Some(patch), "track slot {slot}, pad {pad:?}");
    }
    check_chokes(app, engine);
}

/// Every drum pad of the engine is in the choke group the project says.
pub(super) fn check_chokes(app: &App, engine: &Engine) {
    for track in &app.project.tracks {
        let InstrumentRef::DrumKit(id) = track.instrument else {
            continue;
        };
        let kit = app.project.kit(id).expect("the kit");
        for (pad, spec) in (0u8..).zip(&kit.pads) {
            let slot = usize::from(track.slot.0);
            let held = engine.pad_choke(slot, pad);
            assert_eq!(held, Some(spec.choke), "track slot {slot}, pad {pad}");
        }
    }
}

/// The queue takes commands again, and a frame passes, as after every input:
/// there the app lets the lanes drive that it may have left held.
fn unblock(app: &mut App) {
    app.recorder.as_mut().unwrap().room = usize::MAX;
    app.tick(app.now_ms);
}

/// Plays until every knob is let go: then every lane drives.
fn let_go_and_check(app: &mut App) {
    if !app.playing {
        // A picker left open would swallow the space.
        press(app, "esc");
        press(app, "space");
    }
    app.tick(app.now_ms + LET_GO_MS);
    settle(app);
    let engine = &mirror(app).engine;
    let score = engine.score().expect("a score was sent");
    for lane in score.tracks.iter().flatten().flat_map(|t| &t.lanes) {
        let driven = engine.lane_value(lane.id).is_some();
        assert!(driven, "{:?} is still held", lane.id);
    }
}

pub(super) fn run_action(app: &mut App, edit: Option<Edit>) -> bool {
    edit.is_some_and(|edit| app.edit("Mixer", edit, None))
}

fn step(app: &mut App, op: Op, now: &mut u64) {
    match op {
        Op::Key(k) => press(app, k),
        Op::Bpm(n) => {
            // A picker left open would swallow the command line's `:`.
            press(app, "esc");
            type_command(app, &format!("bpm {n}"));
        }
        Op::Bars(n) => {
            press(app, "esc");
            type_command(app, &format!("bars {n}"));
        }
        Op::Wait(ms) => {
            *now += u64::from(ms);
            app.tick(*now);
        }
        Op::LetGo => {
            *now += 1_200;
            app.tick(*now);
        }
        Op::Block => app.recorder.as_mut().unwrap().room = 0,
        Op::Unblock => unblock(app),
        Op::Mixer(a) => {
            let edit = resolve(&app.project, &a);
            run_action(app, edit);
        }
        Op::Group(g) => {
            let edit = resolve_group(&app.project, &g);
            run_action(app, edit);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn the_engine_mirrors_the_project(ops in prop::collection::vec(op(), 1..60)) {
        let mut app = start_app();
        let mut now = 1000u64;
        let mut blocked = false;
        for op in ops {
            match op {
                Op::Block => blocked = true,
                Op::Unblock => blocked = false,
                _ => {}
            }
            step(&mut app, op, &mut now);
            if !blocked {
                check(&mut app);
            }
        }
        unblock(&mut app);
        check(&mut app);
        let_go_and_check(&mut app);
        prop_assert!(app.outbox.is_empty());
        prop_assert_eq!(mirror(&mut app).handle.shared.leaked_garbage(), 0);
    }
}

/// A new track, then, while the queue takes nothing, a return, a lane on that
/// track's fader, a send lane and its send: the score that drives the send's
/// lane goes ahead of the send's level, so the engine takes the level for a
/// turned knob. `more` is done before the queue takes commands again.
fn send_lane_behind_a_blocked_queue(more: Option<MixerAction>) -> App {
    use MixerAction as M;
    let lane = |t, which, shape| M::Lane(LaneAction { t, which, shape });
    let mut app = start_app();
    let mut now = 1000;
    let send = M::AddSend {
        track: 2,
        ret: 0,
        level: 0.0,
        pre: false,
    };
    let first = [
        Op::Group(vec![M::AddTrack, M::DeleteReturn(0)]),
        Op::Block,
        Op::Group(vec![M::AddReturn, lane(1, 0, 0)]),
        Op::Mixer(lane(0, 19, 0)),
        Op::Mixer(send),
    ];
    for op in first.into_iter().chain(more.map(Op::Mixer)) {
        step(&mut app, op, &mut now);
    }
    unblock(&mut app);
    check(&mut app);
    app
}

#[test]
fn a_send_lane_added_behind_a_blocked_queue_drives_after_a_frame() {
    let mut app = send_lane_behind_a_blocked_queue(None);
    let_go_and_check(&mut app);
}

/// The fader's knob is turned too: the send's lane waits with it.
#[test]
fn a_send_lane_held_by_mistake_is_let_go_with_a_turned_knob() {
    let turn = MixerAction::Lane(LaneAction {
        t: 0,
        which: 1,
        shape: 12,
    });
    let mut app = send_lane_behind_a_blocked_queue(Some(turn));
    assert!(app.lane_hold.stray_waits());
    let_go_and_check(&mut app);
}

/// A mirrored app with a second track, a return, an insert on each strip
/// kind and a send, so every mixer action has something to act on.
pub(super) fn rich_app() -> App {
    use MixerAction as M;
    let mut app = start_app();
    let setup = [
        M::AddTrack,
        M::AddReturn,
        M::AddReturn,
        M::AddInsert {
            t: 0,
            kind: 0,
            at: 0,
        },
        M::AddInsert {
            t: 0,
            kind: 1,
            at: 1,
        },
        M::AddInsert {
            t: 2,
            kind: 0,
            at: 0,
        },
        M::AddInsert {
            t: 3,
            kind: 1,
            at: 0,
        },
        M::AddInsert {
            t: 1,
            kind: 2,
            at: 0,
        },
        M::Sidechain {
            t: 1,
            at: 0,
            src: Some(0),
            pre: true,
        },
        M::AddSend {
            track: 0,
            ret: 0,
            level: -6.0,
            pre: false,
        },
    ];
    for a in &setup {
        let edit = resolve(&app.project, a);
        assert!(run_action(&mut app, edit), "{a:?}");
    }
    app
}

/// Level, pan and flag edits.
fn strip_actions() -> Vec<MixerAction> {
    use MixerAction as M;
    vec![
        M::Param {
            t: 0,
            which: 0,
            v: -6.0,
        },
        M::Param {
            t: 1,
            which: 1,
            v: 3.0,
        },
        M::Param {
            t: 2,
            which: 2,
            v: 20.0,
        },
        M::Param {
            t: 3,
            which: 0,
            v: -3.0,
        },
        M::Flag {
            t: 0,
            solo: false,
            on: true,
        },
        M::Flag {
            t: 1,
            solo: true,
            on: true,
        },
        M::SoloSafe { t: 0, v: 2 },
    ]
}

/// Insert edits.
fn insert_actions() -> Vec<MixerAction> {
    use MixerAction as M;
    vec![
        M::AddInsert {
            t: 1,
            kind: 1,
            at: 0,
        },
        M::RemoveInsert { t: 0, at: 0 },
        M::MoveInsert {
            t: 0,
            from: 0,
            to: 1,
        },
        M::InsertParam {
            t: 0,
            at: 0,
            key: 3,
            v: Some(0.7),
        },
        M::InsertParam {
            t: 0,
            at: 1,
            key: 2,
            v: None,
        },
        M::Bypass {
            t: 0,
            at: 1,
            on: true,
        },
    ]
}

/// Every effect kind added on a track, a return and the master, and keys.
pub(super) fn real_effect_actions() -> Vec<MixerAction> {
    use MixerAction as M;
    let adds = (2..6).flat_map(|kind| [0, 2, 4].map(|t| M::AddInsert { t, kind, at: 0 }));
    let keys = [(Some(0), false), (Some(0), true), (None, false)].map(|(src, pre)| M::Sidechain {
        t: 1,
        at: 0,
        src,
        pre,
    });
    adds.chain(keys).collect()
}

/// Sends, returns, tracks, routing and whole-mixer edits.
fn structure_actions() -> Vec<MixerAction> {
    use MixerAction as M;
    vec![
        M::AddSend {
            track: 1,
            ret: 0,
            level: -12.0,
            pre: true,
        },
        M::RemoveSend { track: 0, at: 0 },
        M::AddReturn,
        M::RemoveReturn(1),
        M::RenameReturn(0),
        M::PanLaw(3),
        M::Limiter {
            ceiling: -3.0,
            release: 40.0,
        },
        M::Output {
            track: 1,
            none: true,
        },
        M::AddTrack,
        M::RemoveTrack(1),
        M::SetStrip {
            track: 0,
            fader: -9.0,
        },
        M::SetMixer {
            fader: -4.0,
            law: 0,
            drop_return: true,
        },
        M::DeleteKeyed(0),
        M::DeleteReturn(0),
        M::DeleteReturn(1),
        M::KeyOnly(0),
    ]
}

#[test]
fn every_mixer_action_is_mirrored() {
    let actions = [
        strip_actions(),
        insert_actions(),
        real_effect_actions(),
        structure_actions(),
    ]
    .concat();
    for a in &actions {
        let mut app = rich_app();
        seed_lanes(&mut app);
        check(&mut app);
        let edit = resolve(&app.project, a);
        let ok = run_action(&mut app, edit);
        assert!(
            ok,
            "{a:?} was refused: {:?} {:?}",
            app.ui.status,
            app.project
                .mixer
                .returns
                .iter()
                .map(|r| r.id)
                .collect::<Vec<_>>()
        );
        check(&mut app);
        press(&mut app, "u");
        check(&mut app);
        press(&mut app, "ctrl-r");
        check(&mut app);
        assert_eq!(mirror(&mut app).handle.shared.leaked_garbage(), 0, "{a:?}");
    }
}
