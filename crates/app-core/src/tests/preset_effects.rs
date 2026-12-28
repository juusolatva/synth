//! Loading presets with effects (PLAN.md 6.4, M17b). Most of these offer a
//! guitar made here, so that they do not depend on the factory sounds.

use project::dirty::{StripFlag, StripParam};
use project::edit::Edit;
use project::ids::{PatchId, ReturnId, Slot, StripId, TrackId};
use project::model::{
    EffectKind, InsertModel, InstrumentRef, Project, ReturnModel, SendModel, Track,
};
use project::patch::{PatchSpec, Preset, Wave, presets};
use project::{project_from_ron, project_to_ron};

use super::kit_ops::choose;
use super::mirror::{check, mirror, settle};
use super::{press, status};
use crate::ui_model::{PickChoice, PickerPurpose};
use crate::{App, default_song};

fn effect(kind: EffectKind, params: &[(&str, f32)]) -> InsertModel {
    InsertModel {
        kind,
        params: params.iter().map(|&(k, v)| (k.to_string(), v)).collect(),
        ..InsertModel::default()
    }
}

fn named(name: &str, effects: Vec<InsertModel>) -> Preset {
    let mut patch = PatchSpec {
        name: name.to_string(),
        ..PatchSpec::default()
    };
    patch.oscs[0].wave = Wave::Square;
    Preset { patch, effects }
}

fn guitar() -> Preset {
    named(
        "Test Guitar",
        vec![
            effect(EffectKind::Drive, &[("drive_db", 24.0)]),
            effect(EffectKind::Eq, &[("lp_hz", 5000.0)]),
            effect(EffectKind::Reverb, &[("wet", 0.2)]),
        ],
    )
}

fn clean() -> Preset {
    named("Test Clean", vec![effect(EffectKind::Delay, &[])])
}

fn plain() -> Preset {
    named("Test Plain", Vec::new())
}

/// Picks `preset` in a picker that also offers the other test presets.
fn load(app: &mut App, preset: Preset) {
    let mut choices = vec![preset];
    choices.extend([guitar(), clean(), plain()]);
    let choices = choices
        .into_iter()
        .map(|p| PickChoice::Patch(Box::new(p)))
        .collect();
    app.patch_picked(choices, 0);
}

fn sound(app: &App) -> PatchId {
    app.edited_patch_spec().expect("a sound").id
}

fn chain(app: &App) -> Vec<InsertModel> {
    app.channel_chain(sound(app)).to_vec()
}

/// The engine plays what a fresh build of the project would: the channels
/// and, on a synth track, the patch.
fn mirrored(app: &mut App) {
    check(app);
    settle(app);
    let want: Vec<_> = app
        .project
        .tracks
        .iter()
        .flat_map(|t| {
            let slot = usize::from(t.slot.0);
            let played = app.project.played_patches(t.instrument);
            played.into_iter().map(move |(pad, id)| (slot, pad, id))
        })
        .map(|(slot, pad, id)| {
            let spec = app.project.patch(id).expect("the patch");
            (slot, pad, engine::synth::compile_patch(spec))
        })
        .collect();
    for (slot, pad, patch) in want {
        let engine = &mirror(app).engine;
        let live = match pad {
            Some(pad) => engine.live_pad_patch(slot, pad),
            None => engine.live_patch(slot),
        };
        assert_eq!(live, Some(patch), "slot {slot}, pad {pad:?}");
    }
}

/// Loads `preset`, then undoes and redoes it: each is one step, and the engine
/// follows every one.
fn load_undo_redo(app: &mut App, preset: Preset) {
    let before = app.project.clone();
    load(app, preset);
    mirrored(app);
    let after = app.project.clone();
    assert_ne!(before, after);
    press(app, "u");
    assert_eq!(app.project, before);
    mirrored(app);
    press(app, "ctrl-r");
    assert_eq!(app.project, after);
    mirrored(app);
}

fn add(app: &mut App, edit: Edit) {
    assert!(app.edit("Setup", edit, None));
    mirrored(app);
}

fn add_effect(app: &mut App, insert: InsertModel) {
    let target = StripId::Channel(sound(app));
    let index = chain(app).len();
    let edit = Edit::AddInsert {
        target,
        index,
        insert,
    };
    add(app, edit);
}

fn turn(app: &mut App, index: usize, key: &str, value: f32) {
    let edit = Edit::SetInsertParam {
        target: StripId::Channel(sound(app)),
        index,
        key: key.to_string(),
        value: Some(value),
    };
    add(app, edit);
}

/// Gives the edited sound's channel a level, a pan, mute and a send.
fn set_up_channel(app: &mut App) {
    let ret = ReturnModel {
        id: ReturnId(app.project.next_id),
        ..ReturnModel::default()
    };
    let to = ret.id;
    add(app, Edit::AddReturn { index: 0, ret });
    let target = StripId::Channel(sound(app));
    for (param, value) in [(StripParam::FaderDb, -6.0), (StripParam::Pan, 0.5)] {
        add(
            app,
            Edit::SetStripParam {
                target,
                param,
                value,
            },
        );
    }
    let mute = Edit::SetStripFlag {
        target,
        flag: StripFlag::Mute,
        value: true,
    };
    add(app, mute);
    let send = SendModel {
        to,
        level_db: -9.0,
        pre_fader: false,
    };
    add(
        app,
        Edit::AddSend {
            target,
            index: 0,
            send,
        },
    );
}

#[test]
fn a_preset_brings_its_patch_and_effects_in_one_step() {
    let mut app = App::mirrored(default_song());
    load_undo_redo(&mut app, guitar());
    assert_eq!(chain(&app), guitar().effects);
    let patch = app.edited_patch_spec().expect("a sound");
    assert_eq!(patch.name, "Test Guitar");
    assert_eq!(patch.oscs, guitar().patch.oscs);
    press(&mut app, "u");
    assert!(app.project.channels.is_empty());
}

#[test]
fn a_preset_replaces_a_chain_and_says_whose_it_was() {
    let mut app = App::mirrored(default_song());
    load(&mut app, guitar());
    assert_eq!(status(&app), "Test Guitar: with 3 effects");
    // Another preset's untouched chain is not the user's.
    load_undo_redo(&mut app, clean());
    assert_eq!(chain(&app), clean().effects);
    load(&mut app, clean());
    assert_eq!(status(&app), "Test Clean: with 1 effect");
    turn(&mut app, 0, "mix", 0.9);
    load_undo_redo(&mut app, guitar());
    assert_eq!(chain(&app), guitar().effects);
    // Back to the turned chain, then the same load again to read the status.
    press(&mut app, "u");
    load(&mut app, guitar());
    assert_eq!(status(&app), "Test Guitar: with 3 effects, yours replaced");
}

#[test]
fn a_preset_without_effects_takes_an_untouched_preset_chain_away() {
    let mut app = App::mirrored(default_song());
    load(&mut app, guitar());
    // Turned away and back to the default: set as the preset set it.
    turn(&mut app, 2, "size", 0.9);
    turn(&mut app, 2, "size", 0.5);
    load_undo_redo(&mut app, plain());
    assert!(chain(&app).is_empty());
    assert!(app.project.channels.is_empty());
    press(&mut app, "u");
    load(&mut app, plain());
    assert_eq!(status(&app), "Test Plain: preset effects removed");
}

#[test]
fn a_preset_without_effects_leaves_a_changed_chain() {
    let mut app = App::mirrored(default_song());
    load(&mut app, guitar());
    turn(&mut app, 0, "drive_db", 6.0);
    let changed = chain(&app);
    load_undo_redo(&mut app, plain());
    assert_eq!(chain(&app), changed);
    assert_eq!(app.edited_patch_spec().expect("a sound").name, "Test Plain");
    press(&mut app, "u");
    load(&mut app, plain());
    assert_eq!(status(&app), "Test Plain: your effects stay on");

    let mut app = App::mirrored(default_song());
    add_effect(&mut app, effect(EffectKind::Compressor, &[]));
    load(&mut app, plain());
    assert_eq!(chain(&app), [effect(EffectKind::Compressor, &[])]);
}

#[test]
fn a_preset_without_effects_on_a_bare_channel_says_nothing() {
    let mut app = App::mirrored(default_song());
    load(&mut app, plain());
    assert_eq!(status(&app), "");
    assert!(app.project.channels.is_empty());
}

#[test]
fn level_pan_mute_and_sends_of_the_channel_stay() {
    let mut app = App::mirrored(default_song());
    set_up_channel(&mut app);
    let id = sound(&app);
    let kept = app.project.channels[&id].clone();
    for preset in [guitar(), clean(), plain()] {
        load_undo_redo(&mut app, preset.clone());
        let mut want = kept.clone();
        want.inserts = preset.effects;
        assert_eq!(app.project.channels[&id], want);
    }
}

/// The patch and its channel are one, so both tracks get the preset.
#[test]
fn a_shared_sound_changes_on_every_track_that_plays_it() {
    let mut app = App::mirrored(default_song());
    let second = Track {
        id: TrackId(900),
        name: "Second".into(),
        instrument: app.project.tracks[0].instrument,
        slot: Slot(1),
        ..Track::default()
    };
    add(
        &mut app,
        Edit::AddTrack {
            index: 1,
            track: second,
        },
    );
    for preset in [guitar(), clean(), plain()] {
        load_undo_redo(&mut app, preset);
    }
    load(&mut app, guitar());
    mirrored(&mut app);
    assert_eq!(app.project.channels.len(), 1);
}

#[test]
fn a_drum_pad_gets_the_effects_and_keeps_its_name() {
    let mut app = App::mirrored(default_song());
    choose(&mut app, "Drum Kit");
    mirrored(&mut app);
    let (id, name) = {
        let pad = app.edited_patch_spec().expect("the pad's sound");
        (pad.id, pad.name.clone())
    };
    load_undo_redo(&mut app, guitar());
    assert_eq!(app.edited_patch_spec().expect("the pad").name, name);
    assert_eq!(app.project.channels.len(), 1, "the other pads have none");
    assert_eq!(app.project.channels[&id].inserts, guitar().effects);
    load_undo_redo(&mut app, plain());
    assert!(app.project.channels.is_empty());
}

/// The picker of a pad goes by sound, so it must tell two presets apart that
/// differ in their effects alone.
#[test]
fn a_loaded_preset_is_found_again_by_its_effects_too() {
    let mut app = App::mirrored(default_song());
    choose(&mut app, "Drum Kit");
    load(&mut app, guitar());
    let offered = [plain(), guitar()].map(|p| PickChoice::Patch(Box::new(p)));
    let current = app.edited_patch_spec().expect("the pad").clone();
    assert_eq!(app.row_of(&offered, &current), Some(1));
}

fn reloaded(project: &Project) -> Project {
    project_from_ron(&project_to_ron(project)).expect("loads")
}

#[test]
fn a_loaded_preset_is_saved_and_reloaded_with_its_effects() {
    let mut app = App::mirrored(default_song());
    set_up_channel(&mut app);
    load(&mut app, guitar());
    let loaded = reloaded(&app.project);
    assert_eq!(loaded.patches, app.project.patches);
    assert_eq!(loaded.channels, app.project.channels);
    let mut again = App::mirrored(loaded);
    assert_eq!(chain(&again), guitar().effects);
    mirrored(&mut again);
}

/// The picker carries each factory preset's effects to the load.
#[test]
fn the_picker_offers_the_factory_presets_with_their_effects() {
    let mut app = App::mirrored(default_song());
    press(&mut app, "p");
    let picker = app.ui.picker.as_ref().expect("the picker");
    let PickerPurpose::Patch(choices) = &picker.purpose else {
        panic!("not the sound picker");
    };
    let offered: Vec<_> = choices
        .iter()
        .filter_map(|choice| match choice {
            PickChoice::Patch(p) => Some(p.as_ref().clone()),
            _ => None,
        })
        .collect();
    // After Init.
    assert_eq!(offered[1..], presets::with_effects()[..]);
}

/// The factory guitars from the picker: the pedals come with the sound, stay
/// with it in the song's file, and one undo takes both away.
#[test]
fn a_factory_guitar_brings_its_pedals_and_keeps_them_in_the_file() {
    let guitars: Vec<_> = presets::with_effects()
        .into_iter()
        .filter(|p| !p.effects.is_empty())
        .collect();
    assert_eq!(guitars.len(), 7);
    for guitar in guitars {
        let name = &guitar.patch.name;
        assert!(guitar.effects.len() <= 3, "{name} leaves no slot free");
        let mut app = App::mirrored(default_song());
        let before = app.project.clone();
        choose(&mut app, name);
        assert_eq!(chain(&app), guitar.effects, "{name}");
        mirrored(&mut app);
        let text = project_to_ron(&app.project);
        let again = project_from_ron(&text).expect("loads");
        assert_eq!(again.patches, app.project.patches, "{name}");
        assert_eq!(again.channels, app.project.channels, "{name}");
        press(&mut app, "u");
        assert_eq!(app.project.patches, before.patches, "{name}");
        assert_eq!(app.project.channels, before.channels, "{name}");
        mirrored(&mut app);
    }
}

/// Every factory preset as the picker loads it, over a chain of the user's.
#[test]
fn factory_presets_without_effects_leave_the_users_chain() {
    let mut app = App::mirrored(default_song());
    add_effect(&mut app, effect(EffectKind::Filter, &[]));
    let mine = chain(&app);
    for preset in presets::with_effects() {
        if preset.effects.is_empty() {
            choose(&mut app, &preset.patch.name);
            assert_eq!(chain(&app), mine, "{}", preset.patch.name);
        }
    }
    assert!(matches!(
        app.project.tracks[0].instrument,
        InstrumentRef::Synth(_)
    ));
    mirrored(&mut app);
}
