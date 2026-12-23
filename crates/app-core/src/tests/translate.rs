//! Mixer edit to command translation (PLAN.md 4.4): one test per kind of
//! `MixerOp`, plus the structural-order groups, run against a real engine.

use engine::mixer::StripRef;
use engine::{Command, effects::param_index};
use project::dirty::{StripFlag, StripParam};
use project::edit::Edit;
use project::ids::{ParamId, ReturnId, Slot, StripId, TrackId, insert, strip};
use project::model::{
    EffectKind, InsertModel, InstrumentRef, Output, PanLaw, ReturnModel, SendModel, Track,
};

use super::mirror::{check, mirror, settle};
use super::sent;
use crate::{App, default_song};

const T1: StripId = StripId::Track(TrackId(1));

fn eq() -> InsertModel {
    InsertModel::default()
}

/// What `edit` sends, without the batch brackets, as comparable text.
fn commands_of(app: &mut App, edit: Edit) -> Vec<String> {
    let before = sent(app).len();
    assert!(app.edit("test", edit, None), "{:?}", app.ui.status);
    app.flush();
    shown(&sent(app)[before..])
}

fn shown(cmds: &[Command]) -> Vec<String> {
    cmds.iter()
        .filter(|c| !matches!(c, Command::BatchBegin | Command::BatchEnd))
        .map(show)
        .collect()
}

/// Boxed commands (big debug output, no equality worth having) show as their
/// variant name; the small ones in full.
fn show(cmd: &Command) -> String {
    let text = format!("{cmd:?}");
    let name = text.split(['(', ' ', '{']).next().unwrap_or("");
    let boxed = [
        "InsertEffect",
        "SetRouting",
        "AddStrip",
        "SetInstrument",
        "SetPatch",
        "SetScore",
    ];
    if boxed.contains(&name) {
        name.to_owned()
    } else {
        text
    }
}

fn m(name: &str) -> String {
    name.to_owned()
}

fn param(id: ParamId, value: f32) -> String {
    show(&Command::SetParam { id, value })
}

fn return_model(id: u32, slot: u8) -> ReturnModel {
    ReturnModel {
        id: ReturnId(id),
        name: "Return".into(),
        slot: Slot(slot),
        ..ReturnModel::default()
    }
}

fn track(app: &App, id: u32, slot: u8) -> Track {
    Track {
        id: TrackId(id),
        name: "Added".into(),
        instrument: app.project.tracks[0].instrument,
        slot: Slot(slot),
        ..Track::default()
    }
}

fn set_param(target: StripId, param: StripParam, value: f32) -> Edit {
    Edit::SetStripParam {
        target,
        param,
        value,
    }
}

#[test]
fn a_fader_edit_sends_the_exact_param_id_and_value() {
    let mut app = App::recording(default_song());
    let cmds = commands_of(&mut app, set_param(T1, StripParam::FaderDb, -6.0));
    assert_eq!(
        cmds,
        [param(ParamId::track_strip(0, strip::FADER_DB), -6.0)]
    );
    let cmds = commands_of(
        &mut app,
        set_param(StripId::Master, StripParam::FaderDb, -2.0),
    );
    assert_eq!(cmds, [param(ParamId::master(strip::FADER_DB), -2.0)]);
}

#[test]
fn trim_and_pan_edits_use_their_own_ids() {
    let mut app = App::recording(default_song());
    let trim = commands_of(&mut app, set_param(T1, StripParam::TrimDb, 3.0));
    let pan = commands_of(&mut app, set_param(T1, StripParam::Pan, -0.5));
    assert_eq!(
        (trim, pan),
        (
            vec![param(ParamId::track_strip(0, strip::TRIM_DB), 3.0)],
            vec![param(ParamId::track_strip(0, strip::PAN), -0.5)]
        )
    );
}

#[test]
fn mute_solo_and_solo_safe_send_their_commands() {
    let mut app = App::recording(default_song());
    let flag = |flag, value| Edit::SetStripFlag {
        target: T1,
        flag,
        value,
    };
    let mute = commands_of(&mut app, flag(StripFlag::Mute, true));
    let solo = commands_of(&mut app, flag(StripFlag::Solo, true));
    let safe = commands_of(
        &mut app,
        Edit::SetSoloSafe {
            target: T1,
            value: Some(true),
        },
    );
    let strip = StripRef::Track(0);
    assert_eq!(
        (mute, solo, safe),
        (
            vec![show(&Command::SetMute { strip, on: true })],
            vec![show(&Command::SetSolo { strip, on: true })],
            vec![show(&Command::SetSoloSafe { strip, on: true })]
        )
    );
}

#[test]
fn adding_an_insert_sends_the_effect_and_the_routing() {
    let mut app = App::recording(default_song());
    let edit = Edit::AddInsert {
        target: T1,
        index: 0,
        insert: eq(),
    };
    assert_eq!(
        commands_of(&mut app, edit),
        [m("InsertEffect"), m("SetRouting")]
    );
}

#[test]
fn insert_remove_move_param_and_bypass_are_positional() {
    let mut app = App::recording(default_song());
    for _ in 0..2 {
        let add = Edit::AddInsert {
            target: T1,
            index: 0,
            insert: eq(),
        };
        commands_of(&mut app, add);
    }
    let key = param_index(EffectKind::Eq, "b1_gain_db").unwrap();
    let set = Edit::SetInsertParam {
        target: T1,
        index: 1,
        key: "b1_gain_db".into(),
        value: Some(4.0),
    };
    let unset = Edit::SetInsertParam {
        target: T1,
        index: 1,
        key: "b1_gain_db".into(),
        value: None,
    };
    let bypass = Edit::SetInsertBypass {
        target: T1,
        index: 0,
        bypass: true,
    };
    let mv = Edit::MoveInsert {
        target: T1,
        from: 0,
        to: 1,
    };
    let rm = Edit::RemoveInsert {
        target: T1,
        index: 1,
    };
    let got = [set, unset, bypass, mv, rm].map(|e| commands_of(&mut app, e));
    let strip = StripRef::Track(0);
    assert_eq!(
        got,
        [
            vec![param(ParamId::track_insert(0, 1, key), 4.0)],
            vec![param(ParamId::track_insert(0, 1, key), 0.0)],
            vec![param(ParamId::track_insert(0, 0, insert::BYPASS), 1.0)],
            vec![
                show(&Command::MoveInsert {
                    strip,
                    from: 0,
                    to: 1
                }),
                m("SetRouting")
            ],
            vec![
                show(&Command::RemoveInsert { strip, slot: 1 }),
                m("SetRouting")
            ],
        ]
    );
}

#[test]
fn sends_set_and_clear_level_and_position_on_the_return_slot() {
    let mut app = App::recording(default_song());
    let add = Edit::AddReturn {
        index: 0,
        ret: return_model(50, 3),
    };
    commands_of(&mut app, add);
    let send = SendModel {
        to: ReturnId(50),
        level_db: -9.0,
        pre_fader: true,
    };
    let on = commands_of(
        &mut app,
        Edit::AddSend {
            target: StripId::Track(TrackId(1)),
            index: 0,
            send,
        },
    );
    let off = commands_of(
        &mut app,
        Edit::RemoveSend {
            target: StripId::Track(TrackId(1)),
            index: 0,
        },
    );
    let level = ParamId::track_strip(0, strip::SEND_LEVEL_DB_BASE + 3);
    let pre = ParamId::track_strip(0, strip::SEND_PRE_BASE + 3);
    assert_eq!(
        (on, off),
        (
            vec![param(level, -9.0), param(pre, 1.0)],
            vec![param(level, -120.0), param(pre, 0.0)]
        )
    );
}

#[test]
fn returns_are_added_and_removed_by_slot() {
    let mut app = App::recording(default_song());
    let add = Edit::AddReturn {
        index: 0,
        ret: return_model(50, 2),
    };
    let added = commands_of(&mut app, add);
    let removed = commands_of(&mut app, Edit::RemoveReturn { id: ReturnId(50) });
    assert_eq!(
        (added, removed),
        (
            vec![m("AddStrip"), m("SetRouting")],
            vec![
                show(&Command::RemoveStrip(StripRef::Return(2))),
                m("SetRouting")
            ]
        )
    );
}

#[test]
fn adding_and_removing_a_track_send_strip_instrument_and_routing() {
    let mut app = App::recording(default_song());
    let t = track(&app, 9, 5);
    let added = commands_of(&mut app, Edit::AddTrack { index: 1, track: t });
    let removed = commands_of(&mut app, Edit::RemoveTrack { id: TrackId(9) });
    assert_eq!(
        (added, removed),
        (
            vec![
                m("AddStrip"),
                m("SetInstrument"),
                m("SetRouting"),
                m("SetScore")
            ],
            vec![
                show(&Command::RemoveStrip(StripRef::Track(5))),
                m("SetRouting"),
                m("SetScore")
            ]
        )
    );
}

#[test]
fn output_and_pan_law_and_limiter_translate() {
    let mut app = App::recording(default_song());
    let out = commands_of(
        &mut app,
        Edit::SetOutput {
            track: TrackId(1),
            output: Output::None,
        },
    );
    let law = commands_of(&mut app, Edit::SetPanLaw { law: PanLaw::Zero });
    let mut limiter = app.project.mixer.master.limiter;
    limiter.ceiling_db = -3.0;
    limiter.release_ms = 80.0;
    let lim = commands_of(&mut app, Edit::SetMasterLimiter { limiter });
    assert_eq!(
        (out, law, lim),
        (
            vec![m("SetRouting")],
            vec![show(&Command::SetPanLaw(PanLaw::Zero))],
            vec![
                param(ParamId::master(strip::LIMITER_CEILING_DB), -3.0),
                param(ParamId::master(strip::LIMITER_RELEASE_MS), 80.0)
            ]
        )
    );
}

#[test]
fn set_strip_rebuilds_the_strip() {
    let mut app = App::recording(default_song());
    let mut strip = app.project.tracks[0].strip.clone();
    strip.fader_db = -4.0;
    let resync = commands_of(
        &mut app,
        Edit::SetStrip {
            track: TrackId(1),
            strip,
        },
    );
    assert_eq!(resync, [m("AddStrip"), m("SetInstrument"), m("SetRouting")]);
}

#[test]
fn another_patch_on_a_track_sends_set_patch() {
    let mut app = App::recording(default_song());
    let mut patch = app.project.patches[0].clone();
    patch.id = project::ids::PatchId(77);
    commands_of(&mut app, Edit::AddPatch { patch });
    let t = &app.project.tracks[0];
    let props = Edit::SetTrackProps {
        id: t.id,
        name: t.name.clone(),
        color: t.color,
        instrument: InstrumentRef::Synth(project::ids::PatchId(77)),
        armed: t.armed,
    };
    // M13b: the old sound's channel strip goes, whether there was one or not.
    let old = show(&Command::RemoveStrip(StripRef::Sub { track: 0, sub: 16 }));
    let want = [m("SetPatch"), old, m("SetScore")];
    assert_eq!(commands_of(&mut app, props), want);
}

#[test]
fn set_mixer_rebuilds_everything_it_names() {
    let mut app = App::recording(default_song());
    let mut mixer = app.project.mixer.clone();
    mixer.pan_law = PanLaw::Zero;
    let cmds = commands_of(&mut app, Edit::SetMixer { mixer });
    assert!(cmds.contains(&show(&Command::SetPanLaw(PanLaw::Zero))));
    let at = |name: &str| cmds.iter().position(|c| *c == name);
    assert!(at("SetRouting") < at("SettleMixer") && at("SettleMixer").is_some());
}

#[test]
fn undo_sends_the_inverse_commands() {
    let mut app = App::recording(default_song());
    commands_of(&mut app, set_param(T1, StripParam::FaderDb, -6.0));
    let before = sent(&app).len();
    super::press(&mut app, "u");
    assert_eq!(
        shown(&sent(&app)[before..]),
        [param(ParamId::track_strip(0, strip::FADER_DB), 0.0)]
    );
}

#[test]
fn a_group_is_one_batch() {
    let mut app = App::recording(default_song());
    let batches = |app: &App| app.recorder.as_ref().unwrap().batches;
    let before = batches(&app);
    let group = Edit::Group(vec![
        set_param(T1, StripParam::FaderDb, -6.0),
        set_param(T1, StripParam::Pan, 0.5),
    ]);
    assert!(app.edit("group", group, None));
    app.flush();
    assert_eq!(batches(&app), before + 1);
}

#[test]
fn repeated_fader_drags_coalesce_while_the_queue_is_blocked() {
    let mut app = App::recording(default_song());
    app.recorder.as_mut().unwrap().room = 0;
    for db in [-1.0, -2.0, -3.0] {
        assert!(app.edit("drag", set_param(T1, StripParam::FaderDb, db), None));
    }
    app.recorder.as_mut().unwrap().room = usize::MAX;
    let before = sent(&app).len();
    app.flush();
    assert_eq!(
        shown(&sent(&app)[before..]),
        [param(ParamId::track_strip(0, strip::FADER_DB), -3.0)]
    );
}

// ---- structural groups against a real engine ----------------------------

fn mirrored_with_two_tracks() -> App {
    let mut app = App::mirrored(default_song());
    let t = track(&app, 9, 3);
    assert!(app.edit("add", Edit::AddTrack { index: 1, track: t }, None));
    app
}

fn insert_param(index: usize, value: Option<f32>) -> Edit {
    Edit::SetInsertParam {
        target: T1,
        index,
        key: "b1_gain_db".into(),
        value,
    }
}

fn add_eq(index: usize) -> Edit {
    Edit::AddInsert {
        target: T1,
        index,
        insert: eq(),
    }
}

fn run_group(app: &mut App, edits: Vec<Edit>) {
    assert!(
        app.edit("group", Edit::Group(edits), None),
        "{:?}",
        app.ui.status
    );
    check(app);
}

#[test]
fn group_add_track_add_insert_set_param_has_no_duplicate_insert() {
    let mut app = mirrored_with_two_tracks();
    let t = track(&app, 20, 7);
    let new = StripId::Track(TrackId(20));
    let edits = vec![
        Edit::AddTrack { index: 2, track: t },
        Edit::AddInsert {
            target: new,
            index: 0,
            insert: eq(),
        },
        Edit::SetInsertParam {
            target: new,
            index: 0,
            key: "b1_gain_db".into(),
            value: Some(3.0),
        },
    ];
    run_group(&mut app, edits);
    let state = mirror(&mut app).engine.mixer_state();
    assert_eq!(state.tracks[7].as_ref().unwrap().inserts.len(), 1);
}

#[test]
fn group_set_param_then_move_insert() {
    let mut app = mirrored_with_two_tracks();
    run_group(&mut app, vec![add_eq(0), add_eq(1)]);
    let moved = Edit::MoveInsert {
        target: T1,
        from: 0,
        to: 1,
    };
    run_group(&mut app, vec![insert_param(0, Some(4.0)), moved]);
}

#[test]
fn group_set_param_then_remove_insert() {
    let mut app = mirrored_with_two_tracks();
    run_group(&mut app, vec![add_eq(0)]);
    let rm = Edit::RemoveInsert {
        target: T1,
        index: 0,
    };
    run_group(&mut app, vec![insert_param(0, Some(4.0)), rm]);
}

#[test]
fn group_param_move_param_ends_with_the_right_values() {
    let mut app = mirrored_with_two_tracks();
    run_group(&mut app, vec![add_eq(0), add_eq(1)]);
    let moved = Edit::MoveInsert {
        target: T1,
        from: 0,
        to: 1,
    };
    run_group(
        &mut app,
        vec![
            insert_param(0, Some(4.0)),
            moved,
            insert_param(0, Some(-2.0)),
        ],
    );
}

#[test]
fn undo_of_remove_return_with_a_keyed_insert_restores_the_key() {
    let mut app = mirrored_with_two_tracks();
    let mut ret = return_model(60, 1);
    ret.strip.inserts.push(InsertModel {
        kind: EffectKind::Compressor,
        sidechain: Some(project::model::SidechainModel {
            track: TrackId(1),
            ..Default::default()
        }),
        ..InsertModel::default()
    });
    let add = Edit::AddReturn { index: 0, ret };
    assert!(app.edit("add", add, None));
    check(&mut app);
    assert!(app.edit("rm", Edit::RemoveReturn { id: ReturnId(60) }, None));
    check(&mut app);
    // An unrelated routing resend now drops the stale key.
    let out = Edit::SetOutput {
        track: TrackId(1),
        output: Output::Master,
    };
    assert!(app.edit("out", out, None));
    check(&mut app);
    super::press(&mut app, "u");
    super::press(&mut app, "u");
    check(&mut app);
}

#[test]
fn undo_of_group_remove_insert_remove_track() {
    let mut app = mirrored_with_two_tracks();
    let on_new = StripId::Track(TrackId(9));
    let add = Edit::AddInsert {
        target: on_new,
        index: 0,
        insert: eq(),
    };
    assert!(app.edit("insert", add, None));
    let edits = vec![
        Edit::RemoveInsert {
            target: on_new,
            index: 0,
        },
        Edit::RemoveTrack { id: TrackId(9) },
    ];
    run_group(&mut app, edits);
    super::press(&mut app, "u");
    check(&mut app);
    super::press(&mut app, "ctrl-r");
    check(&mut app);
}

#[test]
fn group_set_mixer_then_add_insert() {
    let mut app = mirrored_with_two_tracks();
    let mut mixer = app.project.mixer.clone();
    mixer.pan_law = PanLaw::Minus6dB;
    mixer.master.fader_db = -5.0;
    let master = Edit::AddInsert {
        target: StripId::Master,
        index: 0,
        insert: eq(),
    };
    run_group(&mut app, vec![Edit::SetMixer { mixer }, master]);
    settle(&mut app);
}

/// A group switches the track to patch B, edits B, rebuilds the strip (which
/// installs B as edited) and restores B: the engine must end on the restored
/// B even though an identical `SetPatch` came before the rebuild.
#[test]
fn group_patch_restored_after_a_strip_rebuild_reaches_the_engine() {
    let mut app = App::mirrored(default_song());
    let original = app.project.patches[0].clone();
    let mut b = original.clone();
    b.id = project::ids::PatchId(77);
    b.name = "B".into();
    b.voices = 3;
    let mut b_edited = b.clone();
    b_edited.voices = 5;
    let t = &app.project.tracks[0];
    let switch = Edit::SetTrackProps {
        id: t.id,
        name: t.name.clone(),
        color: t.color,
        instrument: InstrumentRef::Synth(b.id),
        armed: t.armed,
    };
    let strip = t.strip.clone();
    let edits = vec![
        Edit::AddPatch { patch: b.clone() },
        switch,
        Edit::SetPatch { patch: b_edited },
        Edit::SetStrip {
            track: TrackId(1),
            strip,
        },
        Edit::SetPatch { patch: b },
    ];
    run_group(&mut app, edits);
}
