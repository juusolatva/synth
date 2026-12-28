//! Random edits of lanes, and of what a lane's address is made of: inverses,
//! saving, undo and the incremental compile.

mod common;

use common::lanes::*;
use common::*;
use project::Edit;
use project::automation::{AutoLane, BYPASS_KEY, LaneTarget};
use project::compile::{Compiler, compile_all};
use project::history::History;
use project::ids::{KitId, synth};
use project::model::{EffectKind, InstrumentRef, MixerModel, Project, ReturnModel, StripModel};
use project::patch::SoundModel;
use project::{project_from_ron, project_to_ron};
use proptest::prelude::*;

#[derive(Debug, Clone, Copy)]
struct Op {
    kind: usize,
    a: usize,
    b: usize,
    c: usize,
    v: f32,
}

const KINDS: usize = 16;

fn pick<T: Copy>(of: &[T], i: usize) -> T {
    of[i % of.len()]
}

fn start() -> Project {
    let mut p = with_kit();
    p.apply(add_insert(T5, 0, automated_filter()))
        .expect("insert added");
    p.apply(send_edit_on(0, T5, 0, send_to(ReturnId(7), -6.0)))
        .expect("send added");
    p.apply(set_lane(TrackId(5), send(ReturnId(7)), lane(&[(0, -12.0)])))
        .expect("lane set");
    p.next_id = 100;
    p
}

fn target(op: &Op) -> LaneTarget {
    let keys = ["cutoff_hz", "mode", BYPASS_KEY, "mix", "no_such"];
    let params = [
        synth::FILTER_CUTOFF_HZ,
        synth::GLIDE_S,
        synth::PAN,
        synth::osc(2, synth::OSC_LEVEL),
        synth::STRING_MUTE,
    ];
    match op.b % 6 {
        0 => fader(),
        1 => send(ReturnId(pick(&[7, 30, 31], op.c))),
        2 => sound(None, pick(&params, op.c)),
        3 => sound(Some(pick(&[36, 38, 40], op.c / 4)), pick(&params, op.c)),
        _ => of_insert(op.c % 3, pick(&keys, op.c / 3)),
    }
}

fn random_lane(op: &Op) -> AutoLane {
    let ticks = [0, 480, 960, 1920, 3840];
    let count = 1 + op.a % 3;
    let first = op.c % 3;
    let mut l = lane(&[]);
    l.muted = op.a % 7 == 6;
    for i in 0..count {
        let mut p = point(ticks[first + i], op.v * (i + 1) as f32);
        p.hold = (op.a >> i) & 1 == 1;
        l.points.push(p);
    }
    l
}

fn lane_edit(p: &Project, op: &Op) -> Edit {
    let track = p.tracks[op.a % p.tracks.len()].id;
    let there: Vec<LaneTarget> = p.tracks[op.a % p.tracks.len()]
        .lanes()
        .map(|(t, _)| t)
        .collect();
    let remove = op.a.is_multiple_of(5) && !there.is_empty();
    Edit::SetLane {
        track,
        target: if remove {
            pick_ref(&there, op.c).clone()
        } else {
            target(op)
        },
        lane: (!remove).then(|| random_lane(op)),
    }
}

fn pick_ref<T>(of: &[T], i: usize) -> &T {
    &of[i % of.len()]
}

/// The strip of one of the targets the insert and send edits use.
fn strip_of(p: &Project, target: StripId) -> Option<&StripModel> {
    match target {
        StripId::Track(id) => p.tracks.iter().find(|t| t.id == id).map(|t| &t.strip),
        StripId::Return(id) => p
            .mixer
            .returns
            .iter()
            .find(|r| r.id == id)
            .map(|r| &r.strip),
        StripId::Master | StripId::Channel(_) => None,
    }
}

fn insert_edit(p: &Project, op: &Op) -> Edit {
    let target = pick(&[T5, T5, T6, R7], op.a);
    // Mostly a position that is there.
    let len = strip_of(p, target).map_or(0, |s| s.inserts.len());
    let index = op.b % (len + 1);
    match op.kind {
        1 => {
            let added = match op.c % 3 {
                0 => insert(EffectKind::Delay),
                1 => insert(EffectKind::Eq),
                _ => automated_filter(),
            };
            add_insert(target, index, added)
        }
        2 => Edit::RemoveInsert { target, index },
        _ => Edit::MoveInsert {
            target,
            from: index,
            to: op.c % len.max(1),
        },
    }
}

fn send_edit(p: &Project, op: &Op) -> Edit {
    let kind = u8::try_from(op.kind - 4).unwrap_or(0);
    let target = pick(&[T5, T6], op.a);
    let sends = strip_of(p, target).map_or(&[][..], |s| &s.sends);
    let index = op.b % (sends.len() + 1);
    let other = ReturnId(pick(&[7, 30, 31], op.c));
    let to = match sends.get(index) {
        Some(send) if kind == 2 => send.to,
        _ => other,
    };
    send_edit_on(kind, target, index, send_to(to, op.v))
}

fn return_edit(p: &Project, op: &Op) -> Edit {
    let id = ReturnId(pick(&[7, 30, 31], op.a));
    if op.kind == 8 {
        return Edit::RemoveReturn { id };
    }
    let free = (0..8)
        .map(Slot)
        .filter(|s| p.mixer.returns.iter().all(|r| r.slot != *s));
    let free: Vec<Slot> = free.collect();
    let ret = ReturnModel {
        id,
        slot: pick(&free, op.b),
        ..ReturnModel::default()
    };
    let index = op.c % (p.mixer.returns.len() + 1);
    Edit::AddReturn { index, ret }
}

fn instrument_edit(p: &Project, op: &Op) -> Edit {
    let t = &p.tracks[op.a % p.tracks.len()];
    let instruments = [
        InstrumentRef::Synth(PatchId(1)),
        InstrumentRef::Synth(PatchId(2)),
        InstrumentRef::DrumKit(KitId(20)),
    ];
    Edit::SetTrackProps {
        id: t.id,
        name: t.name.clone(),
        color: t.color,
        instrument: pick(&instruments, op.b),
        armed: t.armed,
    }
}

/// Gives a patch one or three oscillators, or the next sound model.
fn osc_edit(p: &Project, op: &Op) -> Edit {
    let mut patch = p.patches[op.a % p.patches.len()].clone();
    if op.b.is_multiple_of(3) {
        patch.model = match patch.model {
            SoundModel::Synth => SoundModel::Ride,
            SoundModel::Ride => SoundModel::String,
            SoundModel::String => SoundModel::Crash,
            SoundModel::Crash => SoundModel::Synth,
        };
    } else if patch.oscs.len() > 1 {
        patch.oscs.truncate(1);
    } else {
        let osc = patch.oscs[0].clone();
        patch.oscs.resize(3, osc);
    }
    Edit::SetPatch { patch }
}

fn whole_edit(p: &Project, op: &Op) -> Edit {
    let t = &p.tracks[op.a % p.tracks.len()];
    let other = &p.tracks[op.b % p.tracks.len()];
    match op.kind {
        11 => Edit::SetStrip {
            track: t.id,
            strip: if op.c.is_multiple_of(4) {
                StripModel::default()
            } else {
                other.strip.clone()
            },
        },
        12 => {
            let mut mixer: MixerModel = p.mixer.clone();
            mixer.returns.reverse();
            if op.c.is_multiple_of(3) {
                mixer.returns.pop();
            }
            Edit::SetMixer { mixer }
        }
        _ => Edit::RemoveTrack { id: t.id },
    }
}

/// `removed` holds the tracks taken out, to be added back.
fn make_edit(p: &Project, removed: &[project::model::Track], op: &Op) -> Edit {
    match op.kind {
        1..=3 => insert_edit(p, op),
        4..=6 => send_edit(p, op),
        7 | 8 => return_edit(p, op),
        9 => instrument_edit(p, op),
        10 => osc_edit(p, op),
        11 | 12 => whole_edit(p, op),
        13 if p.tracks.len() > 1 => whole_edit(p, op),
        14 => match (removed.last(), p.free_slot()) {
            (Some(track), Some(slot)) if p.tracks.iter().all(|t| t.id != track.id) => {
                let mut track = track.clone();
                track.slot = slot;
                Edit::AddTrack { index: 0, track }
            }
            _ => lane_edit(p, op),
        },
        15 => Edit::Group(vec![
            lane_edit(p, op),
            insert_edit(p, &Op { kind: 2, ..*op }),
        ]),
        _ => lane_edit(p, op),
    }
}

fn ops() -> impl Strategy<Value = Vec<Op>> {
    // Lane edits come up often, so that the others have lanes to move.
    let kind = prop_oneof![2 => Just(0usize), 3 => 1..KINDS];
    let op = (kind, 0usize..64, 0usize..64, 0usize..64, -20.0f32..5000.0)
        .prop_map(|(kind, a, b, c, v)| Op { kind, a, b, c, v });
    prop::collection::vec(op, 1..60)
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(96))]

    #[test]
    fn edits_invert_save_and_compile_incrementally(ops in ops()) {
        let mut p = start();
        let original = p.clone();
        let mut history = History::new();
        let mut removed = Vec::new();
        let mut compiler = Compiler::new();
        compiler.compile(&p, &project::Dirty::default(), 48_000);
        for op in &ops {
            let edit = make_edit(&p, &removed, op);
            let before = p.clone();
            let Ok((inverse, dirty)) = p.apply(edit.clone()) else {
                prop_assert_eq!(&p, &before, "a failed edit changes nothing");
                continue;
            };
            if let Edit::RemoveTrack { .. } = edit {
                removed.extend(before.tracks.iter().find(|t| p.tracks.iter().all(|x| x.id != t.id)).cloned());
            }
            // The incremental compile is told only what the edit says.
            let score = compiler.compile(&p, &dirty, 48_000);
            prop_assert_eq!(&score.tracks, &compile_all(&p, 48_000).tracks, "{:?}", &edit);
            let after = p.clone();
            p.apply(inverse.clone()).expect("the inverse applies");
            prop_assert_eq!(&p, &before, "{:?}", &edit);
            prop_assert_eq!(slots(&p), slots(&before));
            p.apply(edit.clone()).expect("applies again");
            prop_assert_eq!(&p, &after);
            let loaded = project_from_ron(&project_to_ron(&p));
            prop_assert!(loaded.as_ref().is_ok_and(|l| *l == p), "{:?} {:?}", &edit, loaded);
            // One key for all: steps on one lane merge.
            history.push("edit", edit, inverse, Some(1), 0);
        }
        let last = p.clone();
        let mut steps = 0;
        while let Some(undone) = history.undo(&mut p) {
            undone.expect("undo applies");
            steps += 1;
        }
        prop_assert_eq!(&p, &original);
        for _ in 0..steps {
            history.redo(&mut p).expect("a step").expect("redo applies");
        }
        prop_assert_eq!(&p, &last);
    }
}
