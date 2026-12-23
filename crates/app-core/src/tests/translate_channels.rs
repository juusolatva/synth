//! Translation of instrument channel edits (PLAN.md 4.4): one command for each
//! (track, sub) that plays the patch, and the channels that travel with an
//! instrument. Here a kit on track 0 and a synth on track 1 share the sound of
//! the kit's second pad, so its channel is on `0.1` and on `1.16` (track.sub).

use engine::Command;
use engine::mixer::StripRef;
use project::dirty::{StripFlag, StripParam};
use project::edit::Edit;
use project::ids::{KitId, PatchId, ReturnId, Slot, StripId, TrackId};
use project::model::{
    EffectKind, InsertModel, InstrumentRef, ReturnModel, SendModel, StripModel, Track,
};

use super::mirror::check;
use super::translate_kit::{add_basic_kit, set_instrument};
use super::{press, sent};
use crate::{App, default_song};

const BOTH: [&str; 2] = ["0.1", "1.16"];
const RETURN: ReturnId = ReturnId(900);

struct Song {
    app: App,
    kit: KitId,
    /// The patch of the kit's second pad, also track 1's synth.
    shared: PatchId,
}

fn apply(app: &mut App, edit: Edit) {
    assert!(app.edit("test", edit, None), "{:?}", app.ui.status);
}

/// On an app that records its commands or feeds an engine.
fn song(start: fn(project::model::Project) -> App) -> Song {
    let mut app = start(default_song());
    let (mut edits, kit) = add_basic_kit(&mut app);
    edits.push(set_instrument(&app, 0, InstrumentRef::DrumKit(kit)));
    apply(&mut app, Edit::Group(edits));
    let shared = app.project.kit(kit).expect("the kit").pads[1].patch();
    let track = Track {
        id: TrackId(901),
        name: "Second".into(),
        instrument: InstrumentRef::Synth(shared),
        slot: Slot(1),
        ..Track::default()
    };
    apply(&mut app, Edit::AddTrack { index: 1, track });
    let ret = ReturnModel {
        id: RETURN,
        slot: Slot(2),
        ..ReturnModel::default()
    };
    apply(&mut app, Edit::AddReturn { index: 0, ret });
    app.flush();
    Song { app, kit, shared }
}

fn at(strip: StripRef) -> String {
    match strip {
        StripRef::Sub { track, sub } => format!("{track}.{sub}"),
        other => format!("{other:?}"),
    }
}

/// A command as its name and the strip or track it acts on.
fn describe(cmd: &Command) -> Option<String> {
    Some(match cmd {
        Command::BatchBegin | Command::BatchEnd => return None,
        Command::AddStrip(swap) => format!("AddStrip {}", at(swap.target)),
        Command::RemoveStrip(strip) => format!("RemoveStrip {}", at(*strip)),
        Command::InsertEffect(swap) => format!("InsertEffect {}", at(swap.strip)),
        Command::RemoveInsert { strip, .. } => format!("RemoveInsert {}", at(*strip)),
        Command::MoveInsert { strip, .. } => format!("MoveInsert {}", at(*strip)),
        Command::SetMute { strip, .. } => format!("SetMute {}", at(*strip)),
        Command::SetParam { id, .. } => format!("SetParam {}.{}", id.slot(), id.sub()),
        Command::SetInstrument(swap) => format!("SetInstrument {}", swap.track),
        Command::SetPatch(swap) => format!("SetPatch {}", swap.track),
        Command::SetPadPatch(swap) => format!("SetPadPatch {}.{}", swap.track, swap.pad),
        Command::SetScore(_) => "SetScore".to_owned(),
        other => format!("{other:?}"),
    })
}

/// What `run` sends.
fn commands_of(app: &mut App, run: impl FnOnce(&mut App)) -> Vec<String> {
    let before = sent(app).len();
    run(app);
    app.flush();
    sent(app)[before..].iter().filter_map(describe).collect()
}

fn sends(app: &mut App, edit: Edit) -> Vec<String> {
    commands_of(app, |a| apply(a, edit))
}

/// Applies the edits in turn and compares what each one sends.
fn each_sends(app: &mut App, cases: impl IntoIterator<Item = (Edit, Vec<String>)>) {
    for (edit, want) in cases {
        let what = format!("{edit:?}");
        assert_eq!(sends(app, edit), want, "{what}");
    }
}

/// `name` on each of the two strips, `times` in a row for each.
fn on_both(name: &str, times: usize) -> Vec<String> {
    BOTH.iter()
        .flat_map(|strip| vec![format!("{name} {strip}"); times])
        .collect()
}

fn channel(song: &Song) -> StripId {
    StripId::Channel(song.shared)
}

fn add_insert(target: StripId, index: usize, kind: EffectKind) -> Edit {
    let insert = InsertModel {
        kind,
        ..InsertModel::default()
    };
    Edit::AddInsert {
        target,
        index,
        insert,
    }
}

fn send(level_db: f32) -> SendModel {
    SendModel {
        to: RETURN,
        level_db,
        pre_fader: false,
    }
}

#[test]
fn the_first_write_adds_neutral_strips_and_each_edit_reaches_both() {
    let mut s = song(App::recording);
    let target = channel(&s);
    let first = sends(&mut s.app, add_insert(target, 0, EffectKind::Eq));
    let mut want = on_both("AddStrip", 1);
    want.extend(on_both("InsertEffect", 1));
    assert_eq!(first, want, "no routing is resent");

    let second = sends(&mut s.app, add_insert(target, 1, EffectKind::Drive));
    assert_eq!(second, on_both("InsertEffect", 1));

    let cases = [
        (
            Edit::MoveInsert {
                target,
                from: 0,
                to: 1,
            },
            on_both("MoveInsert", 1),
        ),
        (
            Edit::SetInsertParam {
                target,
                index: 0,
                key: "drive_db".into(),
                value: Some(12.0),
            },
            on_both("SetParam", 1),
        ),
        (
            Edit::SetInsertBypass {
                target,
                index: 0,
                bypass: true,
            },
            on_both("SetParam", 1),
        ),
        (
            Edit::RemoveInsert { target, index: 0 },
            on_both("RemoveInsert", 1),
        ),
    ];
    each_sends(&mut s.app, cases);
}

#[test]
fn level_pan_mute_and_send_edits_reach_both() {
    let mut s = song(App::recording);
    let target = channel(&s);
    sends(&mut s.app, add_insert(target, 0, EffectKind::Eq));
    let param = |param, value| Edit::SetStripParam {
        target,
        param,
        value,
    };
    let cases = [
        (param(StripParam::FaderDb, -6.0), on_both("SetParam", 1)),
        (param(StripParam::Pan, 0.5), on_both("SetParam", 1)),
        (
            Edit::SetStripFlag {
                target,
                flag: StripFlag::Mute,
                value: true,
            },
            on_both("SetMute", 1),
        ),
        (
            Edit::AddSend {
                target,
                index: 0,
                send: send(-6.0),
            },
            on_both("SetParam", 2),
        ),
        (
            Edit::SetSend {
                target,
                index: 0,
                send: send(-9.0),
            },
            on_both("SetParam", 2),
        ),
        (
            Edit::RemoveSend { target, index: 0 },
            on_both("SetParam", 2),
        ),
    ];
    each_sends(&mut s.app, cases);
}

#[test]
fn a_synth_changing_sound_replaces_its_channel_strip() {
    let mut s = song(App::recording);
    let target = channel(&s);
    sends(&mut s.app, add_insert(target, 0, EffectKind::Eq));
    let other = s.app.project.patches[0].id;
    let to_other = set_instrument(&s.app, 1, InstrumentRef::Synth(other));
    let gone = ["SetPatch 1", "RemoveStrip 1.16", "SetScore"];
    let back = [
        "SetPatch 1",
        "RemoveStrip 1.16",
        "AddStrip 1.16",
        // The pad plays that sound again too.
        "SetPadPatch 0.1",
        "SetScore",
    ];
    assert_eq!(sends(&mut s.app, to_other), gone);
    assert_eq!(commands_of(&mut s.app, |a| press(a, "u")), back);
    assert_eq!(commands_of(&mut s.app, |a| press(a, "ctrl-r")), gone);
}

#[test]
fn a_kit_switch_sends_the_channels_after_the_instrument() {
    let mut s = song(App::recording);
    let target = channel(&s);
    sends(&mut s.app, add_insert(target, 0, EffectKind::Eq));
    let other = s.app.project.patches[0].id;
    let to_synth = set_instrument(&s.app, 0, InstrumentRef::Synth(other));
    let dropped = ["SetInstrument 0", "SetScore"];
    let restored = ["SetInstrument 0", "AddStrip 0.1", "SetScore"];
    assert_eq!(sends(&mut s.app, to_synth), dropped);
    assert_eq!(commands_of(&mut s.app, |a| press(a, "u")), restored);
    assert_eq!(commands_of(&mut s.app, |a| press(a, "ctrl-r")), dropped);
}

#[test]
fn the_engine_follows_a_group_that_edits_around_an_instrument_change() {
    let mut s = song(App::mirrored);
    let target = channel(&s);
    let other = s.app.project.patches[0].id;
    let fader = |value| Edit::SetStripParam {
        target,
        param: StripParam::FaderDb,
        value,
    };
    let switches = [
        (0, InstrumentRef::Synth(other)),
        (0, InstrumentRef::Synth(s.shared)),
        (0, InstrumentRef::DrumKit(s.kit)),
        (1, InstrumentRef::Synth(other)),
        (1, InstrumentRef::Synth(s.shared)),
        (1, InstrumentRef::DrumKit(s.kit)),
    ];
    for (track, instrument) in switches {
        let inserts = |p: &project::model::Project| {
            p.channels
                .get(&s.shared)
                .map_or(0, |c: &StripModel| c.inserts.len())
        };
        let n = inserts(&s.app.project) % 3;
        let group = Edit::Group(vec![
            add_insert(target, n, EffectKind::Drive),
            set_instrument(&s.app, track, instrument),
            add_insert(target, n + 1, EffectKind::Eq),
            fader(-3.0),
        ]);
        apply(&mut s.app, group);
        check(&mut s.app);
        press(&mut s.app, "u");
        check(&mut s.app);
        press(&mut s.app, "ctrl-r");
        check(&mut s.app);
        press(&mut s.app, "u");
        let alone = set_instrument(&s.app, track, instrument);
        apply(&mut s.app, alone);
        apply(&mut s.app, add_insert(target, 0, EffectKind::Filter));
        check(&mut s.app);
        press(&mut s.app, "u");
        check(&mut s.app);
    }
}
