//! `SetPatchParam` to command translation (PLAN.md 4.4): a knob is one
//! `SetParam` per track that uses the patch, unless the same batch sends the
//! whole patch.

use engine::Command;
use engine::synth::compile_patch;
use project::edit::Edit;
use project::ids::{ParamId, PatchId, Slot, TrackId, synth};
use project::model::Track;
use project::patch_param::PatchParamId;

use super::sent;
use crate::{App, default_song};

const CUTOFF: PatchParamId = PatchParamId(synth::FILTER_CUTOFF_HZ);
const RESONANCE: PatchParamId = PatchParamId(synth::FILTER_RESONANCE);

fn knob(patch: PatchId, id: PatchParamId, value: f32) -> Edit {
    Edit::SetPatchParam { patch, id, value }
}

/// A second track on `app`'s first patch, in slot 1.
fn second_track(app: &App) -> Track {
    Track {
        id: TrackId(9),
        name: "Second".into(),
        instrument: app.project.tracks[0].instrument,
        slot: Slot(1),
        ..Track::default()
    }
}

/// Runs `edit` and returns how many commands had been sent before it.
fn run(app: &mut App, edit: Edit) -> usize {
    let before = sent(app).len();
    assert!(app.edit("test", edit, None), "{:?}", app.ui.status);
    app.flush();
    before
}

/// The commands sent since `before`, batch brackets removed.
fn since(app: &App, before: usize) -> Vec<&Command> {
    sent(app)[before..]
        .iter()
        .filter(|c| !matches!(c, Command::BatchBegin | Command::BatchEnd))
        .collect()
}

fn set(slot: u8, id: PatchParamId, value: f32) -> Command {
    Command::SetParam {
        id: ParamId::synth(slot, id.0),
        value,
    }
}

#[test]
fn patch_param_op_becomes_set_param_per_track() {
    let mut app = App::recording(default_song());
    let before = run(&mut app, knob(PatchId(1), CUTOFF, 1234.0));
    assert_eq!(since(&app, before), [&set(0, CUTOFF, 1234.0)]);
    // The stored (clamped) value is what is sent.
    let before = run(&mut app, knob(PatchId(1), CUTOFF, 1.0e9));
    let cmds = since(&app, before);
    let &Command::SetParam { value, .. } = cmds[0] else {
        panic!("{cmds:?}");
    };
    assert_eq!(value, app.project.patches[0].filter.cutoff_hz);
    assert!(value < 1.0e9);
}

#[test]
fn glide_knob_is_stored_in_ms_and_sent_in_seconds() {
    let glide = PatchParamId(synth::GLIDE_S);
    let mut app = App::recording(default_song());
    let before = run(&mut app, knob(PatchId(1), glide, 250.0));
    assert_eq!(app.project.patches[0].glide_ms, 250.0);
    assert_eq!(since(&app, before), [&set(0, glide, 0.25)]);
    // The sent value agrees with what a whole-patch swap compiles to.
    assert_eq!(compile_patch(&app.project.patches[0]).glide_s, 0.25);
    let before = run(&mut app, knob(PatchId(1), glide, 99_999.0));
    assert_eq!(since(&app, before), [&set(0, glide, 10.0)]);
}

#[test]
fn shared_patch_sends_one_set_param_per_track() {
    let mut app = App::recording(default_song());
    let t = second_track(&app);
    assert!(app.edit("Add track", Edit::AddTrack { index: 1, track: t }, None));
    app.flush();
    let before = run(&mut app, knob(PatchId(1), RESONANCE, 0.4));
    assert_eq!(
        since(&app, before),
        [&set(0, RESONANCE, 0.4), &set(1, RESONANCE, 0.4)]
    );
    assert!(app.view().instrument.is_none());
    app.ui.screen = crate::Screen::Instrument;
    assert_eq!(app.view().instrument.unwrap().shared_by_tracks, 2);
}

#[test]
fn undo_sends_set_param_with_old_value() {
    let mut app = App::recording(default_song());
    let old = app.project.patches[0].filter.resonance;
    run(&mut app, knob(PatchId(1), RESONANCE, 0.4));
    let before = sent(&app).len();
    app.undo();
    app.flush();
    let undone: Vec<_> = sent(&app)[before..]
        .iter()
        .filter(|c| matches!(c, Command::SetParam { .. }))
        .collect();
    assert_eq!(undone, [&set(0, RESONANCE, old)]);
    app.redo();
    app.flush();
    assert_eq!(sent(&app).last(), Some(&set(0, RESONANCE, 0.4)));
}

/// The patch with `cutoff` and `resonance` set, as the engine holds it.
fn with(app: &App, cutoff: f32, resonance: f32) -> engine::synth::SynthPatch {
    let mut spec = app.project.patches[0].clone();
    spec.filter.cutoff_hz = cutoff;
    spec.filter.resonance = resonance;
    compile_patch(&spec)
}

#[test]
fn group_of_set_patch_and_param_skips_stale_param() {
    for param_first in [true, false] {
        let mut app = App::recording(default_song());
        let mut whole = app.project.patches[0].clone();
        whole.filter.cutoff_hz = 900.0;
        let set_patch = Edit::SetPatch { patch: whole };
        let param = knob(PatchId(1), RESONANCE, 0.3);
        let group = if param_first {
            vec![param, set_patch]
        } else {
            vec![set_patch, param]
        };
        let before = run(&mut app, Edit::Group(group));
        let cmds = since(&app, before);
        assert!(
            !cmds.iter().any(|c| matches!(c, Command::SetParam { .. })),
            "{param_first}: {cmds:?}"
        );
        let Some(Command::SetPatch(swap)) = cmds.first().copied() else {
            panic!("{cmds:?}");
        };
        let held = if param_first { 0.5 } else { 0.3 };
        let expected = with(&app, 900.0, held);
        // The whole patch is the end state of the project.
        assert_eq!(swap.patch, compile_patch(&app.project.patches[0]));
        assert_eq!(swap.patch.filter.cutoff_hz, expected.filter.cutoff_hz);
        if !param_first {
            assert_eq!(swap.patch.filter.resonance, 0.3);
        }
    }
}

/// A knob turned before and after a queued whole-patch change (a preset
/// load) while the engine queue is full: the newer `SetParam` must stay after
/// the `SetPatch`, or the engine ends on the patch's older value.
#[test]
fn queued_set_param_does_not_merge_across_a_set_patch() {
    use crate::outbox::{Outbox, Recorder};
    use engine::PatchSwap;

    let id = ParamId::synth(0, CUTOFF.0);
    let cutoff = |value| Command::SetParam { id, value };
    let swap = || {
        Command::SetPatch(Box::new(PatchSwap {
            track: 0,
            patch: engine::synth::SynthPatch::default(),
        }))
    };
    let mut ob = Outbox::new();
    ob.push(cutoff(1500.0));
    ob.push(swap());
    ob.push(cutoff(1000.0));
    let mut blocked = Recorder::unlimited();
    blocked.room = 0;
    assert_eq!(ob.flush(&mut blocked), 0);
    let mut sink = Recorder::unlimited();
    ob.flush(&mut sink);
    assert_eq!(sink.sent, [cutoff(1500.0), swap(), cutoff(1000.0)]);
}
