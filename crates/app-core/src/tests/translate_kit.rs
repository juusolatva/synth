//! Edit to command translation for drum kits (PLAN.md 4.4): an instrument
//! swap to and from a kit, pad fan-out of knobs and patches, and the current
//! pad.

use engine::Command;
use engine::synth::compile_patch;
use project::edit::Edit;
use project::ids::synth::{self, pad_param};
use project::ids::{KitId, ParamId, PatchId, Slot, TrackId};
use project::model::{InstrumentRef, KitSpec, PadSource, PadSpec, Project, Track};
use project::patch::{PatchSpec, presets};
use project::patch_param::PatchParamId;

use super::mirror::{check, mirror, settle};
use super::{press, sent};
use crate::{App, default_song};

/// The factory kit over new copies of its presets: the `AddPatch`s and the
/// `AddKit`, and the kit's id.
pub(super) fn add_basic_kit(app: &mut App) -> (Vec<Edit>, KitId) {
    let mut edits = Vec::new();
    let mut pads = Vec::new();
    for (pad, preset) in presets::basic_kit() {
        let id = PatchId(app.project.alloc_id());
        edits.push(Edit::AddPatch {
            patch: PatchSpec { id, ..preset },
        });
        pads.push(PadSpec {
            source: PadSource::Patch(id),
            ..pad
        });
    }
    let id = KitId(app.project.alloc_id());
    let kit = KitSpec {
        id,
        name: presets::BASIC_KIT_NAME.to_owned(),
        pads,
    };
    edits.push(Edit::AddKit { kit });
    (edits, id)
}

/// `SetTrackProps` giving the track at `index` another instrument.
pub(super) fn set_instrument(app: &App, index: usize, instrument: InstrumentRef) -> Edit {
    let t = &app.project.tracks[index];
    Edit::SetTrackProps {
        id: t.id,
        name: t.name.clone(),
        color: t.color,
        instrument,
        armed: t.armed,
    }
}

fn apply(app: &mut App, edit: Edit) {
    assert!(app.edit("test", edit, None), "{:?}", app.ui.status);
}

/// The default song with its track switched to the factory kit, on an app
/// that records its commands (`App::recording`) or feeds an engine
/// (`App::mirrored`).
fn drum_app(start: fn(Project) -> App) -> (App, KitId) {
    let mut app = start(default_song());
    let (mut edits, kit) = add_basic_kit(&mut app);
    edits.push(set_instrument(&app, 0, InstrumentRef::DrumKit(kit)));
    apply(&mut app, Edit::Group(edits));
    app.flush();
    (app, kit)
}

fn pad_patch(app: &App, kit: KitId, pad: usize) -> PatchId {
    app.project.kit(kit).expect("the kit").pads[pad].patch()
}

/// What `run` sends.
fn commands_of(app: &mut App, run: impl FnOnce(&mut App)) -> &[Command] {
    let before = sent(app).len();
    run(app);
    app.flush();
    &sent(app)[before..]
}

fn names(cmds: &[Command]) -> Vec<String> {
    let name = |c: &Command| {
        let text = format!("{c:?}");
        text.split(['(', ' ', '{'])
            .next()
            .unwrap_or_default()
            .to_owned()
    };
    cmds.iter()
        .filter(|c| !matches!(c, Command::BatchBegin | Command::BatchEnd))
        .map(name)
        .collect()
}

/// `(track, pad)` of each `SetPadPatch`.
fn pad_patches(cmds: &[Command]) -> Vec<(u8, u8)> {
    cmds.iter()
        .filter_map(|c| match c {
            Command::SetPadPatch(swap) => Some((swap.track, swap.pad)),
            _ => None,
        })
        .collect()
}

fn params(cmds: &[Command]) -> Vec<ParamId> {
    cmds.iter()
        .filter_map(|c| match c {
            Command::SetParam { id, .. } => Some(*id),
            _ => None,
        })
        .collect()
}

#[test]
fn every_kind_change_sends_set_instrument_with_undo_and_redo() {
    let mut app = App::recording(default_song());
    let synth_ref = app.project.tracks[0].instrument;
    let (edits, kit) = add_basic_kit(&mut app);
    // Adding the kit and its patches plays nothing.
    let cmds = commands_of(&mut app, |a| apply(a, Edit::Group(edits)));
    assert!(names(cmds).is_empty(), "{cmds:?}");

    let swap = ["SetInstrument", "SetScore"];
    let to_kit = set_instrument(&app, 0, InstrumentRef::DrumKit(kit));
    let to_synth = set_instrument(&app, 0, synth_ref);
    for edit in [to_kit, to_synth] {
        let cmds = commands_of(&mut app, |a| apply(a, edit));
        assert_eq!(names(cmds), swap);
        for key in ["u", "ctrl-r"] {
            let cmds = commands_of(&mut app, |a| press(a, key));
            assert_eq!(names(cmds), swap, "{key}");
        }
    }
}

#[test]
fn the_engine_follows_a_kind_change_with_undo_and_redo() {
    let mut app = App::mirrored(default_song());
    let synth_ref = app.project.tracks[0].instrument;
    let (edits, kit) = add_basic_kit(&mut app);
    apply(&mut app, Edit::Group(edits));
    for instrument in [InstrumentRef::DrumKit(kit), synth_ref] {
        let edit = set_instrument(&app, 0, instrument);
        apply(&mut app, edit);
        check(&mut app);
        for key in ["u", "ctrl-r"] {
            press(&mut app, key);
            check(&mut app);
        }
    }
    assert_eq!(mirror(&mut app).handle.shared.leaked_garbage(), 0);
}

/// [`drum_app`] with a synth track on the patch of the closed hi-hat pad.
fn shared_pad_app(start: fn(Project) -> App) -> (App, PatchId) {
    let (mut app, kit) = drum_app(start);
    let patch = pad_patch(&app, kit, 2);
    let second = Track {
        id: TrackId(90),
        name: "Second".into(),
        instrument: InstrumentRef::Synth(patch),
        slot: Slot(1),
        ..Track::default()
    };
    let add = Edit::AddTrack {
        index: 1,
        track: second,
    };
    apply(&mut app, add);
    app.flush();
    (app, patch)
}

fn decay_knob(patch: PatchId) -> Edit {
    Edit::SetPatchParam {
        patch,
        id: PatchParamId(synth::AMP_DECAY_S),
        value: 0.5,
    }
}

fn kick_as(id: PatchId) -> PatchSpec {
    PatchSpec {
        id,
        ..presets::factory()[0].clone()
    }
}

#[test]
fn a_knob_and_a_patch_fan_out_to_pads_and_synths() {
    let (mut app, patch) = shared_pad_app(App::recording);
    let cmds = commands_of(&mut app, |a| apply(a, decay_knob(patch)));
    assert_eq!(
        params(cmds),
        [
            ParamId::synth(Slot(0), pad_param(2, synth::AMP_DECAY_S)),
            ParamId::synth(Slot(1), synth::AMP_DECAY_S),
        ]
    );
    let whole = Edit::SetPatch {
        patch: kick_as(patch),
    };
    let cmds = commands_of(&mut app, |a| apply(a, whole));
    assert_eq!(names(cmds), ["SetPadPatch", "SetPatch"]);
    assert_eq!(pad_patches(cmds), [(0, 2)]);
}

#[test]
fn the_engine_follows_a_shared_pad_patch() {
    let (mut app, patch) = shared_pad_app(App::mirrored);
    apply(&mut app, decay_knob(patch));
    settle(&mut app);
    let engine = &mirror(&mut app).engine;
    let live = engine.live_pad_patch(0, 2).expect("a pad");
    assert_eq!(live.amp_env.decay_s, 0.5);
    assert_eq!(engine.live_patch(1), Some(live));

    let whole = kick_as(patch);
    apply(
        &mut app,
        Edit::SetPatch {
            patch: whole.clone(),
        },
    );
    settle(&mut app);
    let engine = &mirror(&mut app).engine;
    assert_eq!(engine.live_pad_patch(0, 2), Some(compile_patch(&whole)));
    assert_eq!(engine.live_patch(1), Some(compile_patch(&whole)));
}

#[test]
fn a_pad_patch_changed_after_the_swap_in_one_group_is_sent_again() {
    let start: [fn(Project) -> App; 2] = [App::recording, App::mirrored];
    for (mirrored, start) in [false, true].into_iter().zip(start) {
        let mut app = start(default_song());
        let (edits, kit) = add_basic_kit(&mut app);
        apply(&mut app, Edit::Group(edits));
        app.flush();
        let whole = kick_as(pad_patch(&app, kit, 1));
        let group = Edit::Group(vec![
            set_instrument(&app, 0, InstrumentRef::DrumKit(kit)),
            Edit::SetPatch {
                patch: whole.clone(),
            },
        ]);
        if mirrored {
            apply(&mut app, group);
            settle(&mut app);
            let engine = &mirror(&mut app).engine;
            assert_eq!(engine.live_pad_patch(0, 1), Some(compile_patch(&whole)));
        } else {
            let cmds = commands_of(&mut app, |a| apply(a, group));
            assert_eq!(names(cmds), ["SetInstrument", "SetPadPatch", "SetScore"]);
        }
    }
}

#[test]
fn a_new_drum_track_gets_its_strip_and_kit() {
    let (mut app, kit) = drum_app(App::recording);
    let track = Track {
        id: TrackId(90),
        name: "More drums".into(),
        instrument: InstrumentRef::DrumKit(kit),
        slot: Slot(1),
        ..Track::default()
    };
    let add = Edit::AddTrack { index: 1, track };
    let cmds = commands_of(&mut app, |a| apply(a, add));
    assert_eq!(
        names(cmds),
        ["AddStrip", "SetInstrument", "SetRouting", "SetScore"]
    );
}

#[test]
fn a_kit_edit_alone_marks_the_song_unsaved() {
    let mut app = App::mirrored(default_song());
    let patch = app.project.patches[0].id;
    let pad = PadSpec {
        source: PadSource::Patch(patch),
        ..PadSpec::default()
    };
    let id = KitId(app.project.alloc_id());
    assert!(!app.is_dirty());
    let kit = KitSpec {
        id,
        name: "Kit".into(),
        pads: vec![pad],
    };
    apply(&mut app, Edit::AddKit { kit });
    assert!(app.is_dirty());
}

#[test]
fn the_current_pad_is_the_one_on_the_cursor_note_else_the_lowest() {
    let (mut app, kit) = drum_app(App::recording);
    let pads = app.project.kit(kit).expect("the kit").pads.clone();
    for (cursor, pad) in [(49, 4), (38, 1), (60, 0), (0, 0)] {
        app.ui.roll.cursor_pitch = cursor;
        assert_eq!(app.current_pad(), Some(&pads[pad]), "cursor {cursor}");
        let spec = app.edited_patch_spec().map(|p| p.id);
        assert_eq!(spec, Some(pads[pad].patch()));
    }
    // The Instrument screen shows the pad's patch, one track playing it.
    press(&mut app, "3");
    app.ui.roll.cursor_pitch = 38;
    let view = app.view().instrument.expect("the Instrument screen");
    assert_eq!(view.shared_by_tracks, 1);
}

#[test]
fn voices_on_the_first_pad_keeps_the_kit_auditioning() {
    let (mut app, kit) = drum_app(App::recording);
    let patch = pad_patch(&app, kit, 0);
    press(&mut app, "3");
    press(&mut app, "a");
    assert_eq!(app.auditions.len(), 1);
    let voices = Edit::SetPatchParam {
        patch,
        id: PatchParamId(synth::VOICES),
        value: 2.0,
    };
    let cmds = commands_of(&mut app, |a| apply(a, voices));
    assert_eq!(params(cmds), [ParamId::synth(Slot(0), synth::VOICES)]);
    assert_eq!(app.auditions.len(), 1);
}
