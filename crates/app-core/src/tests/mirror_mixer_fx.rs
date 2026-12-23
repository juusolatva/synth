//! The engine mirror with the real effects (M12): keyed deletes, return
//! deletes with their sends and slot reuse, display-only edits and the
//! key-only output group.

use project::edit::Edit;
use project::ids::{StripId, TrackId};
use project::model::{EffectKind, InsertModel, Output, SidechainModel, Tap};

use super::mirror::{check, mirror, real_effect_actions, rich_app, run_action, settle};
use super::mixer_actions::{MixerAction as M, resolve};
use super::{press, sent, type_command};
use crate::App;

fn apply(app: &mut App, action: &M) {
    let edit = resolve(&app.project, action);
    assert!(run_action(app, edit), "{action:?} was refused");
}

/// `rich_app` plus every real effect kind and a key from track 0.
fn fx_app() -> App {
    let mut app = rich_app();
    for a in real_effect_actions() {
        let edit = resolve(&app.project, &a);
        run_action(&mut app, edit);
    }
    apply(
        &mut app,
        &M::Sidechain {
            t: 1,
            at: 0,
            src: Some(0),
            pre: false,
        },
    );
    app
}

fn undo_all(app: &mut App) {
    while app.history.undo_len() > 0 {
        press(app, "u");
    }
}

#[test]
fn mirror_with_real_effects_and_keyed_delete() {
    let mut app = fx_app();
    check(&mut app);
    let keyed = app.project.sidechain_users(app.project.tracks[0].id);
    assert_eq!(keyed.len(), 1, "track 1's compressor is keyed by track 0");
    let before = app.project.clone();
    let steps = app.history.undo_len();

    // Deleting the key source clears the key and removes the track.
    app.ui.track = Some(app.project.tracks[0].id);
    type_command(&mut app, "deltrack");
    assert_eq!(app.project.tracks.len(), before.tracks.len() - 1);
    assert_eq!(app.history.undo_len(), steps + 1, "one undo step");
    check(&mut app);
    press(&mut app, "u");
    check(&mut app);
    assert_eq!(app.project, before);

    // Deleting the first return takes its sends with it; its slot is reused.
    let freed = app.project.mixer.returns[0].slot;
    apply(&mut app, &M::DeleteReturn(0));
    assert!(app.project.tracks.iter().all(|t| t.strip.sends.is_empty()));
    check(&mut app);
    apply(&mut app, &M::AddReturn);
    let added = app.project.mixer.returns.last().unwrap();
    assert_eq!(added.slot, freed, "the engine mirror reuses the slot");
    check(&mut app);
    assert!(mirror(&mut app).engine.mixer_state().returns[usize::from(freed.0)].is_some());
    press(&mut app, "u");
    check(&mut app);
    press(&mut app, "u");
    check(&mut app);
    let restored = &app.project.mixer.returns[0];
    assert_eq!(
        (restored.id, restored.slot),
        (before.mixer.returns[0].id, freed)
    );
    assert_eq!(app.project, before);
    press(&mut app, "ctrl-r");
    check(&mut app);

    undo_all(&mut app);
    check(&mut app);
    assert_eq!(mirror(&mut app).handle.shared.leaked_garbage(), 0);
}

/// A compressor keyed by `source` at `tap`, appended to `target`'s inserts.
fn add_keyed_compressor(app: &mut App, target: StripId, source: TrackId, tap: Tap) {
    let (tracks, mixer) = (&app.project.tracks, &app.project.mixer);
    let index = match target {
        StripId::Track(t) => tracks
            .iter()
            .find(|x| x.id == t)
            .unwrap()
            .strip
            .inserts
            .len(),
        StripId::Return(r) => mixer
            .returns
            .iter()
            .find(|x| x.id == r)
            .unwrap()
            .strip
            .inserts
            .len(),
        StripId::Master => mixer.master.inserts.len(),
        StripId::Channel(_) => unreachable!("the mirror does not key channels"),
    };
    let insert = InsertModel {
        kind: EffectKind::Compressor,
        sidechain: Some(SidechainModel { track: source, tap }),
        ..InsertModel::default()
    };
    let edit = Edit::AddInsert {
        target,
        index,
        insert,
    };
    assert!(app.edit("Add keyed compressor", edit, None));
}

#[test]
fn deltrack_clears_keys_held_by_tracks_returns_and_master_in_one_step() {
    let mut app = fx_app();
    apply(&mut app, &M::AddTrack);
    let source = app.project.tracks[0].id;
    let (t2, ret) = (app.project.tracks[2].id, app.project.mixer.returns[0].id);
    for (target, tap) in [
        (StripId::Track(t2), Tap::PreFader),
        (StripId::Return(ret), Tap::PostFader),
        (StripId::Master, Tap::PreFader),
    ] {
        add_keyed_compressor(&mut app, target, source, tap);
    }
    let users = app.project.sidechain_users(source);
    assert_eq!(users.len(), 4, "tracks 1 and 2, the return and the master");
    assert!(users.iter().any(|(s, _)| *s == StripId::Master));
    assert!(users.iter().any(|(s, _)| matches!(s, StripId::Return(_))));
    check(&mut app);
    let before = app.project.clone();
    let steps = app.history.undo_len();

    app.ui.track = Some(source);
    type_command(&mut app, "deltrack");
    assert_eq!(app.project.tracks.len(), before.tracks.len() - 1);
    assert_eq!(app.history.undo_len(), steps + 1, "one undo step");
    assert!(app.project.sidechain_users(source).is_empty());
    check(&mut app);

    press(&mut app, "u");
    assert_eq!(app.project, before, "every key and its tap comes back");
    assert_eq!(app.project.sidechain_users(source), users);
    check(&mut app);
}

#[test]
fn mirror_set_return_name_sends_no_command() {
    let mut app = fx_app();
    settle(&mut app);
    let id = app.project.mixer.returns[0].id;
    let state = mirror(&mut app).engine.mixer_state();
    let sent_before = sent(&app).len();
    let name = |app: &App| app.project.mixer.returns[0].name.clone();
    let old = name(&app);

    let rename = Edit::SetReturnName {
        id,
        name: "Hall".into(),
    };
    assert!(app.edit("Rename return", rename, None));
    assert_eq!(name(&app), "Hall");
    assert!(app.dirty, "a rename is a change to save");
    press(&mut app, "u");
    assert_eq!(name(&app), old);
    press(&mut app, "ctrl-r");
    assert_eq!(name(&app), "Hall");

    settle(&mut app);
    assert_eq!(sent(&app).len(), sent_before, "no command for a name");
    assert!(app.outbox.is_empty());
    assert_eq!(mirror(&mut app).engine.mixer_state(), state);
    check(&mut app);
}

#[test]
fn output_to_key_only_clears_solo_and_undo_restores() {
    let mut app = fx_app();
    apply(
        &mut app,
        &M::Flag {
            t: 1,
            solo: true,
            on: true,
        },
    );
    assert!(app.project.tracks[1].strip.solo);
    let steps = app.history.undo_len();

    apply(&mut app, &M::KeyOnly(1));
    let strip = &app.project.tracks[1].strip;
    assert_eq!(strip.output, Output::None);
    assert!(!strip.solo, "a key-only track keeps no hidden solo");
    assert_eq!(app.history.undo_len(), steps + 1, "one undo step");
    check(&mut app);

    press(&mut app, "u");
    let strip = &app.project.tracks[1].strip;
    assert_eq!((strip.output, strip.solo), (Output::Master, true));
    check(&mut app);
    press(&mut app, "ctrl-r");
    assert!(!app.project.tracks[1].strip.solo);
    check(&mut app);
    // Without a solo the group is just the output change.
    press(&mut app, "u");
    apply(
        &mut app,
        &M::Flag {
            t: 1,
            solo: true,
            on: false,
        },
    );
    apply(&mut app, &M::KeyOnly(1));
    assert_eq!(app.project.tracks[1].strip.output, Output::None);
    check(&mut app);
}
