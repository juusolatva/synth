//! Engine mirror of drum kits: after any mix of instrument swaps, pad knobs
//! and presets, undo and redo, every synth and every pad plays the patch the
//! project compiles to (PLAN.md 10).

use engine::synth::{SynthPatch, compile_patch};
use project::edit::Edit;
use project::ids::{KitId, PatchId, Slot, TrackId};
use project::model::{InstrumentRef, Track};
use project::patch::{PatchSpec, presets};
use project::patch_param::{PATCH_PARAMS, rows_for};
use proptest::prelude::*;

use super::lane_actions::{LaneAction, check_mirrored, lane_action, lane_edit};
use super::mirror::{check_chokes, mirror, settle};
use super::press;
use super::translate_kit::{add_basic_kit, set_instrument};
use crate::{App, default_song};

#[derive(Debug, Clone)]
enum Op {
    /// Gives track `0` or `1` the kit.
    ToKit(usize),
    /// Gives a track the synth of a pool patch.
    ToSynth {
        track: usize,
        patch: usize,
    },
    /// A knob of a pool patch, by row and fraction of its range.
    Knob {
        patch: usize,
        row: usize,
        at: f32,
    },
    /// A whole preset onto a pool patch.
    Preset {
        patch: usize,
        preset: usize,
    },
    /// Both at once, in one undo step.
    SwapAndPreset {
        track: usize,
        preset: usize,
    },
    /// A third track on the kit, or away with it.
    ThirdTrack,
    /// The choke group of a pad.
    Choke {
        pad: usize,
        group: u8,
    },
    /// A group and the kit on a track in one undo step, in either order.
    SwapAndChoke {
        track: usize,
        pad: usize,
        group: u8,
        swap_first: bool,
    },
    /// Moves the current pad.
    Cursor(u8),
    Lane(LaneAction),
    /// Starts or stops the song, and lets a turned knob go.
    Play,
    LetGo,
    Key(&'static str),
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        3 => (0usize..2).prop_map(Op::ToKit),
        3 => (0usize..2, 0usize..16).prop_map(|(track, patch)| Op::ToSynth { track, patch }),
        5 => (0usize..16, 0..PATCH_PARAMS.len(), 0.0f32..1.0)
            .prop_map(|(patch, row, at)| Op::Knob { patch, row, at }),
        2 => (0usize..16, 0..=presets::FACTORY.len()).prop_map(|(patch, preset)| Op::Preset { patch, preset }),
        1 => (0usize..2, 0..=presets::FACTORY.len())
            .prop_map(|(track, preset)| Op::SwapAndPreset { track, preset }),
        1 => Just(Op::ThirdTrack),
        4 => (0usize..6, 0u8..=8).prop_map(|(pad, group)| Op::Choke { pad, group }),
        2 => (0usize..2, 0usize..6, 0u8..=8, any::<bool>()).prop_map(
            |(track, pad, group, swap_first)| Op::SwapAndChoke { track, pad, group, swap_first }
        ),
        10 => lane_action().prop_map(Op::Lane),
        4 => Just(Op::Play),
        5 => Just(Op::LetGo),
        2 => prop_oneof![Just(36u8), Just(38), Just(42), Just(46), Just(49), Just(51)]
            .prop_map(Op::Cursor),
        4 => prop_oneof![
            Just("j"), Just("k"), Just("l"), Just("h"), Just("u"), Just("u"), Just("ctrl-r")
        ].prop_map(Op::Key),
    ]
}

/// A mirrored app with a kit, on the Instrument screen: track 0 plays the kit
/// and track 1 the song's synth.
fn start() -> (App, KitId) {
    let mut app = App::mirrored(default_song());
    let synth = app.project.tracks[0].instrument;
    let (mut edits, kit) = add_basic_kit(&mut app);
    edits.push(set_instrument(&app, 0, InstrumentRef::DrumKit(kit)));
    edits.push(Edit::AddTrack {
        index: 1,
        track: Track {
            id: TrackId(900),
            name: "Second".into(),
            instrument: synth,
            slot: Slot(1),
            ..Track::default()
        },
    });
    assert!(app.edit("Setup", Edit::Group(edits), None));
    press(&mut app, "3");
    (app, kit)
}

fn pool_patch(app: &App, at: usize) -> PatchId {
    app.project.patches[at % app.project.patches.len()].id
}

fn preset_onto(patch: PatchId, preset: usize) -> Edit {
    let mut items = vec![PatchSpec::default()];
    items.extend(presets::factory());
    let patch = PatchSpec {
        id: patch,
        ..items[preset % items.len()].clone()
    };
    Edit::SetPatch { patch }
}

fn third_track(app: &App, kit: KitId) -> Edit {
    if app.project.tracks.len() > 2 {
        let id = app.project.tracks[2].id;
        return Edit::RemoveTrack { id };
    }
    let track = Track {
        id: TrackId(901),
        name: "Third".into(),
        instrument: InstrumentRef::DrumKit(kit),
        slot: Slot(2),
        ..Track::default()
    };
    Edit::AddTrack { index: 2, track }
}

fn choke_edit(app: &App, kit: KitId, pad: usize, group: u8) -> Option<Edit> {
    let note = app.project.kit(kit)?.pads[pad].note;
    Some(Edit::SetPadChoke {
        kit,
        note,
        choke: group,
    })
}

fn swap_and_choke(
    app: &App,
    kit: KitId,
    (track, swap_first): (usize, bool),
    (pad, group): (usize, u8),
) -> Option<Edit> {
    let swap = set_instrument(app, track, InstrumentRef::DrumKit(kit));
    let mut edits = vec![choke_edit(app, kit, pad, group)?, swap];
    if swap_first {
        edits.reverse();
    }
    Some(Edit::Group(edits))
}

/// The edit of `op`, if it is one. Undo may have removed the kit or a track, so
/// an edit can be refused.
fn edit_of(app: &App, kit: KitId, op: &Op) -> Option<Edit> {
    let tracks = app.project.tracks.len();
    Some(match *op {
        Op::ToKit(track) if track < tracks => {
            set_instrument(app, track, InstrumentRef::DrumKit(kit))
        }
        Op::ToSynth { track, patch } if track < tracks => {
            set_instrument(app, track, InstrumentRef::Synth(pool_patch(app, patch)))
        }
        Op::Knob { patch, row, at } => {
            let patch = app.project.patch(pool_patch(app, patch))?;
            let rows: Vec<_> = rows_for(patch).collect();
            let d = rows[row % rows.len()];
            Edit::SetPatchParam {
                patch: patch.id,
                id: d.id,
                value: d.min + at * (d.max - d.min),
            }
        }
        Op::Preset { patch, preset } => preset_onto(pool_patch(app, patch), preset),
        Op::SwapAndPreset { track, preset } if track < tracks => {
            let patch = app.project.kit(kit)?.pads[preset % 6].patch();
            Edit::Group(vec![
                set_instrument(app, track, InstrumentRef::DrumKit(kit)),
                preset_onto(patch, preset),
            ])
        }
        Op::ThirdTrack => third_track(app, kit),
        Op::Choke { pad, group } => choke_edit(app, kit, pad, group)?,
        Op::SwapAndChoke {
            track,
            pad,
            group,
            swap_first,
        } if track < tracks => swap_and_choke(app, kit, (track, swap_first), (pad, group))?,
        Op::Lane(lane) => lane_edit(&app.project, lane)?,
        _ => return None,
    })
}

fn run(app: &mut App, kit: KitId, op: &Op) {
    match *op {
        Op::Cursor(pitch) => app.ui.roll.cursor_pitch = pitch,
        Op::Key(key) => press(app, key),
        Op::Play => press(app, "space"),
        Op::LetGo => app.tick(app.now_ms + 1_200),
        _ => {
            if let Some(edit) = edit_of(app, kit, op) {
                app.edit("Op", edit, None);
            }
        }
    }
}

/// What one synth or pad should be playing.
struct Played {
    slot: usize,
    is_kit: bool,
    pad: Option<u8>,
    patch: SynthPatch,
}

fn played(app: &App) -> Vec<Played> {
    let mut all = Vec::new();
    for t in &app.project.tracks {
        let one = |(pad, id)| Played {
            slot: usize::from(t.slot.0),
            is_kit: t.instrument.is_kit(),
            pad,
            patch: compile_patch(app.project.patch(id).expect("the patch")),
        };
        all.extend(
            app.project
                .played_patches(t.instrument)
                .into_iter()
                .map(one),
        );
    }
    all
}

/// Every synth's live patch and every pad's equals the compiled project patch,
/// and each track holds the kind of instrument the project says.
fn check_live(app: &mut App) {
    settle(app);
    let want = played(app);
    let engine = &mirror(app).engine;
    for p in want {
        let live = match p.pad {
            Some(pad) => engine.live_pad_patch(p.slot, pad),
            None => engine.live_patch(p.slot),
        };
        assert_eq!(live, Some(p.patch), "slot {}, pad {:?}", p.slot, p.pad);
        assert_eq!(
            engine.live_patch(p.slot).is_none(),
            p.is_kit,
            "slot {}",
            p.slot
        );
    }
    let held = app.recorder.as_ref().and_then(|r| r.mirror.as_ref());
    check_chokes(app, &held.expect("a mirrored app").engine);
    check_mirrored(app);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn the_engine_mirrors_kit_operations(ops in prop::collection::vec(op(), 1..50)) {
        let (mut app, kit) = start();
        check_live(&mut app);
        for op in &ops {
            run(&mut app, kit, op);
            check_live(&mut app);
        }
        prop_assert!(app.outbox.is_empty());
        prop_assert_eq!(mirror(&mut app).handle.shared.leaked_garbage(), 0);
    }
}
