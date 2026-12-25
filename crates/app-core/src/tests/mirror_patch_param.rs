//! Engine mirror of knob edits: after any mix of `SetPatchParam`, preset
//! swaps, undo and redo, the synth of every track plays the patch the project
//! compiles to (PLAN.md 10). `mirror.rs` compares the patch last given as a
//! whole, which a knob does not change, so this compares the live one.

use engine::synth::compile_patch;
use project::edit::Edit;
use project::ids::{PatchId, Slot, TrackId, synth};
use project::model::{InstrumentRef, Track};
use project::patch::{PatchSpec, presets};
use project::patch_param::{PATCH_PARAMS, PatchParamId, rows_for};
use proptest::prelude::*;

use super::lane_actions::{LaneAction, check_mirrored, lane_action, lane_edit};
use super::mirror::{check, mirror, settle};
use super::press;
use crate::{App, default_song};

#[derive(Debug, Clone)]
enum Op {
    /// A knob by row index (wrapped) and a value as a fraction of its range
    /// (outside 0..1 too, and NaN, to exercise the clamp).
    Knob {
        row: usize,
        at: f32,
    },
    /// A key on the Instrument screen.
    Key(&'static str),
    Undo,
    Redo,
    Wait(u16),
    /// A whole preset (0 is "Init").
    Preset(usize),
    Lane(LaneAction),
    /// Starts or stops the song: held knobs are let go only while it plays.
    Play,
    /// Longer than a turned knob holds off its lane.
    LetGo,
}

fn op() -> impl Strategy<Value = Op> {
    prop_oneof![
        8 => (0..PATCH_PARAMS.len(), prop_oneof![-0.5f32..1.5, Just(f32::NAN)])
            .prop_map(|(row, at)| Op::Knob { row, at }),
        6 => prop_oneof![
            Just("j"), Just("k"), Just("l"), Just("h"), Just("L"), Just("H"), Just("0")
        ].prop_map(Op::Key),
        3 => Just(Op::Undo),
        3 => Just(Op::Redo),
        2 => (0u16..900).prop_map(Op::Wait),
        2 => (0..=presets::FACTORY.len()).prop_map(Op::Preset),
        12 => lane_action().prop_map(Op::Lane),
        4 => Just(Op::Play),
        4 => Just(Op::LetGo),
    ]
}

/// A mirrored app on the Instrument screen with a second track on the same
/// patch.
fn start() -> App {
    let mut app = App::mirrored(default_song());
    let second = Track {
        id: TrackId(9),
        name: "Second".into(),
        instrument: app.project.tracks[0].instrument,
        slot: Slot(1),
        ..Track::default()
    };
    assert!(app.edit(
        "Add track",
        Edit::AddTrack {
            index: 1,
            track: second
        },
        None
    ));
    press(&mut app, "3");
    app
}

/// Every track's live synth patch equals the compiled project patch.
fn check_live(app: &mut App) {
    settle(app);
    let want: Vec<_> = app
        .project
        .tracks
        .iter()
        .map(|t| {
            let InstrumentRef::Synth(id) = t.instrument else {
                panic!("a synth track");
            };
            let spec = app.project.patches.iter().find(|p| p.id == id).unwrap();
            (usize::from(t.slot.0), compile_patch(spec))
        })
        .collect();
    for (slot, patch) in want {
        let live = mirror(app).engine.live_patch(slot);
        assert_eq!(live, Some(patch), "track slot {slot}");
    }
    check_mirrored(app);
}

fn run(app: &mut App, op: Op, now: &mut u64) {
    match op {
        Op::Knob { row, at } => {
            let patch = &app.project.patches[0];
            let rows: Vec<_> = rows_for(patch).collect();
            let d = rows[row % rows.len()];
            let value = d.min + at * (d.max - d.min);
            app.edit(
                "Knob",
                Edit::SetPatchParam {
                    patch: patch.id,
                    id: d.id,
                    value,
                },
                None,
            );
        }
        Op::Key(k) => press(app, k),
        Op::Undo => press(app, "u"),
        Op::Redo => press(app, "ctrl-r"),
        Op::Lane(lane) => {
            if let Some(edit) = lane_edit(&app.project, lane) {
                app.edit("Lane", edit, None);
            }
        }
        Op::Play => press(app, "space"),
        Op::LetGo => {
            *now += 1_200;
            app.tick(*now);
        }
        Op::Wait(ms) => {
            *now += u64::from(ms);
            app.tick(*now);
        }
        Op::Preset(i) => {
            let mut items = vec![PatchSpec::default()];
            items.extend(presets::factory());
            let patch = PatchSpec {
                id: app.project.patches[0].id,
                ..items[i % items.len()].clone()
            };
            app.edit("Preset", Edit::SetPatch { patch }, None);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(48))]

    #[test]
    fn the_engine_patch_mirrors_knob_edits(ops in prop::collection::vec(op(), 1..50)) {
        let mut app = start();
        let mut now = 1000u64;
        for op in ops {
            run(&mut app, op, &mut now);
            check_live(&mut app);
        }
        prop_assert!(app.outbox.is_empty());
        prop_assert_eq!(mirror(&mut app).handle.shared.leaked_garbage(), 0);
    }
}

/// A group moves the track to patch B and turns a knob of B; undo and redo
/// follow. The synth ends on the project's patch each time.
#[test]
fn group_instrument_change_then_param_on_new_patch_and_undo() {
    let mut app = App::mirrored(default_song());
    let a = app.project.patches[0].clone();
    let b = PatchSpec {
        id: PatchId(77),
        name: "B".into(),
        voices: 3,
        ..a.clone()
    };
    assert!(app.edit("Add patch", Edit::AddPatch { patch: b.clone() }, None));
    let t = &app.project.tracks[0];
    let switch = Edit::SetTrackProps {
        id: t.id,
        name: t.name.clone(),
        color: t.color,
        instrument: InstrumentRef::Synth(b.id),
        armed: t.armed,
    };
    let knob = Edit::SetPatchParam {
        patch: b.id,
        id: PatchParamId(synth::FILTER_CUTOFF_HZ),
        value: 777.0,
    };
    assert!(app.edit("Switch and turn", Edit::Group(vec![switch, knob]), None));
    check_live(&mut app);
    assert_eq!(
        mirror(&mut app)
            .engine
            .live_patch(0)
            .unwrap()
            .filter
            .cutoff_hz,
        777.0
    );
    press(&mut app, "u");
    check_live(&mut app);
    assert_eq!(
        mirror(&mut app).engine.live_patch(0).unwrap().voices,
        a.voices
    );
    press(&mut app, "ctrl-r");
    check_live(&mut app);
    // The rest of the mirror (mixer, score, routing) is intact.
    assert_eq!(app.project.tracks[0].instrument, InstrumentRef::Synth(b.id));
    let _ = check; // `mirror.rs` compares the whole patch last given; see the module comment.
}
