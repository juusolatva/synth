//! Engine mirror of instrument channels (M13b): after any mix of channel
//! edits, kit and synth switches and patches shared by a synth track and drum
//! pads, with undo, redo, groups and resyncs, the engine has the channel
//! strips of a from-scratch build of the project.

use engine::effects::param_descs;
use project::dirty::{StripFlag, StripParam};
use project::edit::Edit;
use project::ids::{KitId, PatchId, ReturnId, StripId, TrackId};
use project::model::{InsertModel, InstrumentRef, PanLaw, Project, ReturnModel, SendModel, Track};
use proptest::prelude::*;

use super::lane_actions::{LaneAction, lane_action, lane_edit};
use super::mirror::{check, mirror};
use super::mixer_actions::{KINDS, delete_return_edit};
use super::press;
use super::translate_kit::{add_basic_kit, set_instrument};
use crate::{App, default_song};

/// One edit. `p` picks a patch of the pool, `t` a track, `at` an insert or
/// send; all modulo what is there.
#[derive(Debug, Clone)]
enum Op {
    Add {
        p: u8,
        kind: u8,
        at: u8,
    },
    Remove {
        p: u8,
        at: u8,
    },
    Move {
        p: u8,
        from: u8,
        to: u8,
    },
    Param {
        p: u8,
        at: u8,
        key: u8,
        v: Option<f32>,
    },
    Bypass {
        p: u8,
        at: u8,
        on: bool,
    },
    Level {
        p: u8,
        pan: bool,
        v: f32,
    },
    Mute {
        p: u8,
        on: bool,
    },
    AddSend {
        p: u8,
        ret: u8,
        level: f32,
        pre: bool,
    },
    SetSend {
        p: u8,
        at: u8,
        level: f32,
        pre: bool,
    },
    RemoveSend {
        p: u8,
        at: u8,
    },
    AddReturn,
    DeleteReturn(u8),
    ToKit(u8),
    ToSynth {
        t: u8,
        p: u8,
    },
    /// A track with the kit, or with the synth of a pool patch.
    AddTrack(Option<u8>),
    RemoveTrack(u8),
    /// The whole track strip, which resends the strip and its channels.
    TrackFader {
        t: u8,
        v: f32,
    },
    /// The whole mixer, which resends everything.
    PanLaw(bool),
    /// A lane of a track, which the channel edits must leave alone.
    Lane(LaneAction),
    /// The choke group of a pad of the kit.
    Choke {
        pad: u8,
        group: u8,
    },
}

#[derive(Debug, Clone)]
enum Step {
    One(Op),
    Group(Vec<Op>),
    Key(&'static str),
    /// Starts or stops the song, and lets a turned knob go.
    Play,
    LetGo,
    /// The engine gets the whole project again, as after a load.
    Resync,
    Block,
    Unblock,
}

/// Often zero, so that channels go back to the default and are removed.
fn value() -> impl Strategy<Value = f32> {
    prop_oneof![2 => Just(0.0f32), 3 => -30.0f32..6.0]
}

fn channel_op() -> impl Strategy<Value = Op> {
    let p = 0u8..6;
    let at = 0u8..4;
    prop_oneof![
        4 => (p.clone(), 0u8..6, at.clone()).prop_map(|(p, kind, at)| Op::Add { p, kind, at }),
        3 => (p.clone(), at.clone()).prop_map(|(p, at)| Op::Remove { p, at }),
        1 => (p.clone(), at.clone(), at.clone())
            .prop_map(|(p, from, to)| Op::Move { p, from, to }),
        2 => (p.clone(), at.clone(), 0u8..16, prop::option::of(0.0f32..1.0))
            .prop_map(|(p, at, key, v)| Op::Param { p, at, key, v }),
        1 => (p.clone(), at.clone(), any::<bool>())
            .prop_map(|(p, at, on)| Op::Bypass { p, at, on }),
        3 => (p.clone(), any::<bool>(), value()).prop_map(|(p, pan, v)| Op::Level { p, pan, v }),
        2 => (p.clone(), any::<bool>()).prop_map(|(p, on)| Op::Mute { p, on }),
        3 => (p.clone(), 0u8..3, value(), any::<bool>())
            .prop_map(|(p, ret, level, pre)| Op::AddSend { p, ret, level, pre }),
        1 => (p.clone(), at.clone(), value(), any::<bool>())
            .prop_map(|(p, at, level, pre)| Op::SetSend { p, at, level, pre }),
        2 => (p, at).prop_map(|(p, at)| Op::RemoveSend { p, at }),
    ]
}

fn song_op() -> impl Strategy<Value = Op> {
    let t = 0u8..3;
    prop_oneof![
        1 => Just(Op::AddReturn),
        1 => (0u8..3).prop_map(Op::DeleteReturn),
        3 => t.clone().prop_map(Op::ToKit),
        4 => (t.clone(), 0u8..6).prop_map(|(t, p)| Op::ToSynth { t, p }),
        1 => prop::option::of(0u8..6).prop_map(Op::AddTrack),
        1 => t.clone().prop_map(Op::RemoveTrack),
        1 => (t, value()).prop_map(|(t, v)| Op::TrackFader { t, v }),
        1 => any::<bool>().prop_map(Op::PanLaw),
        5 => lane_action().prop_map(Op::Lane),
        3 => (0u8..6, 0u8..=8).prop_map(|(pad, group)| Op::Choke { pad, group }),
    ]
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![3 => channel_op(), 1 => song_op()]
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        12 => op().prop_map(Step::One),
        4 => prop::collection::vec(op(), 2..5).prop_map(Step::Group),
        3 => Just(Step::Key("u")),
        3 => Just(Step::Key("ctrl-r")),
        1 => Just(Step::Resync),
        3 => Just(Step::Play),
        4 => Just(Step::LetGo),
        1 => Just(Step::Block),
        1 => Just(Step::Unblock),
    ]
}

/// A mirrored app: track 0 plays the kit, track 1 the sound of the kit's
/// second pad as a synth, and there is one return.
fn start() -> (App, KitId) {
    let mut app = App::mirrored(default_song());
    let (mut edits, kit) = add_basic_kit(&mut app);
    edits.push(set_instrument(&app, 0, InstrumentRef::DrumKit(kit)));
    assert!(app.edit("Kit", Edit::Group(edits), None));
    let shared = app.project.kit(kit).expect("the kit").pads[1].patch();
    for op in [Op::AddReturn, Op::AddTrack(None)] {
        let mut edit = edit_of(&app.project, kit, &op).expect("a setup edit");
        if let Edit::AddTrack { track, .. } = &mut edit {
            track.instrument = InstrumentRef::Synth(shared);
        }
        assert!(app.edit("Setup", edit, None));
    }
    (app, kit)
}

fn pick<T: Copy>(items: &[T], n: u8) -> Option<T> {
    (!items.is_empty()).then(|| items[usize::from(n) % items.len()])
}

/// The default song's patch and the kit's: any of them can be a pad, a synth
/// or both.
fn pool(p: &Project, n: u8) -> Option<PatchId> {
    let ids: Vec<_> = p.patches.iter().map(|patch| patch.id).collect();
    pick(&ids, n)
}

fn returns(p: &Project) -> Vec<ReturnId> {
    p.mixer.returns.iter().map(|r| r.id).collect()
}

/// The channel of the patch `n` picks, with its insert and send counts.
fn channel(p: &Project, n: u8) -> Option<(StripId, usize, usize)> {
    let id = pool(p, n)?;
    let (inserts, sends) = p
        .channels
        .get(&id)
        .map_or((0, 0), |c| (c.inserts.len(), c.sends.len()));
    Some((StripId::Channel(id), inserts, sends))
}

/// The position `at` picks in a list of `len`.
fn within(at: u8, len: usize) -> Option<usize> {
    (len > 0).then(|| usize::from(at) % len)
}

fn insert_param(p: &Project, (patch, at): (u8, u8), key: u8, v: Option<f32>) -> Option<Edit> {
    let (target, inserts, _) = channel(p, patch)?;
    let index = within(at, inserts)?;
    let kind = p.channels.get(&pool(p, patch)?)?.inserts[index].kind;
    let d = &param_descs(kind)[usize::from(key) % param_descs(kind).len()];
    Some(Edit::SetInsertParam {
        target,
        index,
        key: d.key.to_owned(),
        value: v.map(|v| d.min + v * (d.max - d.min)),
    })
}

fn insert_edit(p: &Project, op: &Op) -> Option<Edit> {
    match *op {
        Op::Add { p: n, kind, at } => {
            let (target, inserts, _) = channel(p, n)?;
            let insert = InsertModel {
                kind: KINDS[usize::from(kind) % KINDS.len()],
                ..InsertModel::default()
            };
            Some(Edit::AddInsert {
                target,
                index: within(at, inserts + 1)?,
                insert,
            })
        }
        Op::Remove { p: n, at } => {
            let (target, inserts, _) = channel(p, n)?;
            Some(Edit::RemoveInsert {
                target,
                index: within(at, inserts)?,
            })
        }
        Op::Move { p: n, from, to } => {
            let (target, inserts, _) = channel(p, n)?;
            Some(Edit::MoveInsert {
                target,
                from: within(from, inserts)?,
                to: within(to, inserts)?,
            })
        }
        Op::Param { p: n, at, key, v } => insert_param(p, (n, at), key, v),
        Op::Bypass { p: n, at, on } => {
            let (target, inserts, _) = channel(p, n)?;
            Some(Edit::SetInsertBypass {
                target,
                index: within(at, inserts)?,
                bypass: on,
            })
        }
        _ => None,
    }
}

fn strip_edit(p: &Project, op: &Op) -> Option<Edit> {
    match *op {
        Op::Level { p: n, pan, v } => Some(Edit::SetStripParam {
            target: channel(p, n)?.0,
            param: if pan {
                StripParam::Pan
            } else {
                StripParam::FaderDb
            },
            value: if pan { v / 30.0 } else { v },
        }),
        Op::Mute { p: n, on } => Some(Edit::SetStripFlag {
            target: channel(p, n)?.0,
            flag: StripFlag::Mute,
            value: on,
        }),
        Op::AddSend {
            p: n,
            ret,
            level,
            pre,
        } => Some(Edit::AddSend {
            target: channel(p, n)?.0,
            index: 0,
            send: SendModel {
                to: pick(&returns(p), ret)?,
                level_db: level,
                pre_fader: pre,
            },
        }),
        Op::SetSend {
            p: n,
            at,
            level,
            pre,
        } => {
            let (target, _, sends) = channel(p, n)?;
            let index = within(at, sends)?;
            let to = p.channels.get(&pool(p, n)?)?.sends[index].to;
            Some(Edit::SetSend {
                target,
                index,
                send: SendModel {
                    to,
                    level_db: level,
                    pre_fader: pre,
                },
            })
        }
        Op::RemoveSend { p: n, at } => {
            let (target, _, sends) = channel(p, n)?;
            Some(Edit::RemoveSend {
                target,
                index: within(at, sends)?,
            })
        }
        _ => None,
    }
}

fn add_track(p: &Project, kit: KitId, synth: Option<u8>) -> Option<Edit> {
    let instrument = match synth {
        Some(n) => InstrumentRef::Synth(pool(p, n)?),
        None => InstrumentRef::DrumKit(kit),
    };
    let track = Track {
        id: TrackId(p.next_id),
        name: "Added".into(),
        instrument,
        slot: p.free_slot().filter(|_| p.tracks.len() < 3)?,
        ..Track::default()
    };
    Some(Edit::AddTrack {
        index: p.tracks.len(),
        track,
    })
}

fn switch(p: &Project, t: u8, instrument: InstrumentRef) -> Option<Edit> {
    let track = p.tracks.get(within(t, p.tracks.len())?)?;
    Some(Edit::SetTrackProps {
        id: track.id,
        name: track.name.clone(),
        color: track.color,
        instrument,
        armed: track.armed,
    })
}

fn add_return(p: &Project) -> Option<Edit> {
    let slot = p.free_return_slot()?;
    Some(Edit::AddReturn {
        index: p.mixer.returns.len(),
        ret: ReturnModel {
            id: ReturnId(p.next_id),
            slot,
            ..ReturnModel::default()
        },
    })
}

/// Deletes a return with every send to it, in one step.
fn delete_return(p: &Project, n: u8) -> Option<Edit> {
    let id = pick(&returns(p), n)?;
    let mut edits = p.channel_send_removals(id);
    edits.push(delete_return_edit(p, id));
    Some(Edit::Group(edits))
}

fn edit_of(p: &Project, kit: KitId, op: &Op) -> Option<Edit> {
    let track_ids: Vec<_> = p.tracks.iter().map(|t| t.id).collect();
    match *op {
        Op::AddReturn => add_return(p),
        Op::Lane(lane) => lane_edit(p, lane),
        Op::Choke { pad, group } => {
            let pads = &p.kit(kit)?.pads;
            let note = pads[within(pad, pads.len())?].note;
            Some(Edit::SetPadChoke {
                kit,
                note,
                choke: group,
            })
        }
        Op::DeleteReturn(n) => delete_return(p, n),
        Op::ToKit(t) => switch(p, t, InstrumentRef::DrumKit(kit)),
        Op::ToSynth { t, p: n } => switch(p, t, InstrumentRef::Synth(pool(p, n)?)),
        Op::AddTrack(synth) => add_track(p, kit, synth),
        Op::RemoveTrack(n) => Some(Edit::RemoveTrack {
            id: pick(&track_ids, n)?,
        }),
        Op::TrackFader { t, v } => {
            let track = p.tracks.get(within(t, p.tracks.len())?)?;
            let mut strip = track.strip.clone();
            strip.fader_db = v;
            Some(Edit::SetStrip {
                track: track.id,
                strip,
            })
        }
        Op::PanLaw(zero) => {
            let mut mixer = p.mixer.clone();
            mixer.pan_law = if zero { PanLaw::Zero } else { PanLaw::Minus3dB };
            Some(Edit::SetMixer { mixer })
        }
        _ => insert_edit(p, op).or_else(|| strip_edit(p, op)),
    }
}

/// The edits of `ops`, each resolved after the ones before it, leaving out the
/// refused ones.
fn group_of(p: &Project, kit: KitId, ops: &[Op]) -> Edit {
    let mut scratch = p.clone();
    let edits = ops.iter().filter_map(|op| {
        let edit = edit_of(&scratch, kit, op)?;
        scratch.apply(edit.clone()).ok()?;
        Some(edit)
    });
    Edit::Group(edits.collect())
}

fn run(app: &mut App, kit: KitId, step: &Step) {
    match step {
        Step::One(op) => {
            if let Some(edit) = edit_of(&app.project, kit, op) {
                app.edit("Op", edit, None);
            }
        }
        Step::Group(ops) => {
            let edit = group_of(&app.project, kit, ops);
            app.edit("Group", edit, None);
        }
        Step::Key(key) => press(app, key),
        Step::Play => press(app, "space"),
        Step::LetGo => app.tick(app.now_ms + 1_200),
        Step::Resync => app.sync_engine(),
        Step::Block => app.recorder.as_mut().unwrap().room = 0,
        Step::Unblock => app.recorder.as_mut().unwrap().room = usize::MAX,
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn the_engine_mirrors_instrument_channels(steps in prop::collection::vec(step(), 1..60)) {
        let (mut app, kit) = start();
        check(&mut app);
        let mut blocked = false;
        for step in &steps {
            match step {
                Step::Block => blocked = true,
                Step::Unblock => blocked = false,
                _ => {}
            }
            run(&mut app, kit, step);
            if !blocked {
                check(&mut app);
            }
        }
        run(&mut app, kit, &Step::Unblock);
        check(&mut app);
        prop_assert!(app.outbox.is_empty());
        prop_assert_eq!(mirror(&mut app).handle.shared.leaked_garbage(), 0);
    }
}
