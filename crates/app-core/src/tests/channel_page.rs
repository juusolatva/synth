//! The Instrument screen's Channel page and its effect editor, driven by keys.

use project::ids::{PatchId, StripId};
use project::model::{EffectKind, StripModel};

use super::{press, status, type_command};
use crate::{Action, App, ChannelRow, Scope, Viewport, default_song};

/// A recording app on the Channel page of the Snare of a new drum track.
fn snare() -> App {
    let mut app = App::recording(default_song());
    press(&mut app, "3");
    press(&mut app, "p");
    // `Drum Kit` is the last entry; the picker stops there.
    for _ in 0..40 {
        press(&mut app, "j");
    }
    press(&mut app, "enter");
    press(&mut app, "J");
    press(&mut app, "J");
    press(&mut app, "J");
    press(&mut app, "J");
    press(&mut app, "K");
    press(&mut app, "f");
    assert_eq!(patch_name(&app), "Snare");
    app
}

/// A recording app on the Channel page of the default synth sound.
fn synth() -> App {
    let mut app = App::recording(default_song());
    press(&mut app, "3");
    press(&mut app, "f");
    app
}

fn keys(app: &mut App, chords: &str) {
    for chord in chords.split_whitespace() {
        press(app, chord);
    }
}

fn patch(app: &App) -> PatchId {
    app.edited_patch_spec().expect("a patch").id
}

fn patch_name(app: &App) -> &str {
    &app.edited_patch_spec().expect("a patch").name
}

/// The channel of the edited sound, default while it has none.
fn channel(app: &App) -> StripModel {
    let entry = app.project.channels.get(&patch(app));
    entry.cloned().unwrap_or_default()
}

fn row(app: &App) -> ChannelRow {
    app.channel_row(patch(app))
}

fn editor_open(app: &App) -> bool {
    app.view().instrument.is_some_and(|i| i.editor.is_some())
}

/// Adds the effect `down` places into the picker's list.
fn add_effect(app: &mut App, down: usize) {
    press(app, "i");
    for _ in 0..down {
        press(app, "j");
    }
    press(app, "enter");
}

fn kinds(app: &App) -> Vec<EffectKind> {
    channel(app).inserts.iter().map(|i| i.kind).collect()
}

#[test]
fn f_switches_between_the_sound_and_channel_pages() {
    let mut app = snare();
    let view = app.view().instrument.unwrap();
    assert!(view.channel.is_some() && view.rows.is_empty());
    press(&mut app, "f");
    let view = app.view().instrument.unwrap();
    assert!(view.channel.is_none() && !view.rows.is_empty());
}

#[test]
fn the_row_keys_move_step_and_reset_level_and_pan() {
    let mut app = snare();
    assert_eq!(row(&app), ChannelRow::Level);
    keys(&mut app, "h h L");
    assert_eq!(channel(&app).fader_db, -1.9);
    press(&mut app, "0");
    assert!(app.project.channels.is_empty(), "back to the default");
    keys(&mut app, "j l l H");
    assert_eq!(row(&app), ChannelRow::Pan);
    assert_eq!(channel(&app).pan, 0.09);
    keys(&mut app, "0 j");
    assert_eq!((channel(&app).pan, row(&app)), (0.0, ChannelRow::Mute));
    keys(&mut app, "l enter");
    assert!(
        channel(&app).mute,
        "h l leave the mute row; enter toggles it"
    );
    keys(&mut app, "m");
    assert!(!channel(&app).mute);
    keys(&mut app, "k k k k");
    assert_eq!(row(&app), ChannelRow::Level, "stops at the top");
}

#[test]
fn enter_types_a_level_and_a_pan() {
    let mut app = snare();
    keys(&mut app, "enter - 6 enter j enter - 4 0");
    let view = app.view().instrument.unwrap();
    assert_eq!(
        view.entry.as_deref(),
        Some("Pan (-100..100, left is negative)> -40")
    );
    press(&mut app, "enter");
    assert_eq!((channel(&app).fader_db, channel(&app).pan), (-6.0, -0.4));
}

#[test]
fn sends_are_created_set_tapped_and_removed() {
    let mut app = snare();
    press(&mut app, "S");
    assert_eq!(status(&app), "no return: R makes one with a reverb");
    assert_eq!(row(&app), ChannelRow::AddSend);
    press(&mut app, "R");
    assert_eq!(status(&app), "New return Reverb 1");
    keys(&mut app, "enter enter");
    assert_eq!(row(&app), ChannelRow::Send(0));
    keys(&mut app, "h L p");
    let send = channel(&app).sends[0];
    assert_eq!((send.level_db, send.pre_fader), (-12.9, true));
    keys(&mut app, "enter - 3 enter");
    assert_eq!(channel(&app).sends[0].level_db, -3.0);
    press(&mut app, "0");
    assert_eq!(channel(&app).sends[0].level_db, 0.0);
    press(&mut app, "x");
    assert!(app.project.channels.is_empty());
    assert_eq!(row(&app), ChannelRow::AddSend);
}

#[test]
fn effects_are_added_bypassed_moved_and_removed_up_to_four() {
    let mut app = snare();
    add_effect(&mut app, 2);
    add_effect(&mut app, 0);
    assert_eq!(kinds(&app), [EffectKind::Compressor, EffectKind::Eq]);
    assert_eq!(row(&app), ChannelRow::Insert(1));
    keys(&mut app, "<");
    assert_eq!(kinds(&app), [EffectKind::Eq, EffectKind::Compressor]);
    assert_eq!(row(&app), ChannelRow::Insert(0));
    keys(&mut app, "> b");
    assert!(channel(&app).inserts[1].bypass);
    add_effect(&mut app, 5);
    add_effect(&mut app, 4);
    press(&mut app, "i");
    assert_eq!(status(&app), "4 effects is the limit");
    keys(&mut app, "x backspace delete x");
    assert!(app.project.channels.is_empty());
    assert_eq!(row(&app), ChannelRow::AddInsert);
}

#[test]
fn effect_keys_leave_other_rows_alone() {
    let mut app = snare();
    add_effect(&mut app, 2);
    keys(&mut app, "k k k k");
    assert_eq!(row(&app), ChannelRow::Level);
    let before = channel(&app);
    keys(&mut app, "x b < > e p s");
    assert_eq!(channel(&app), before);
    assert!(!editor_open(&app));
}

#[test]
fn the_editor_takes_its_own_keys_and_auditions() {
    let mut app = snare();
    add_effect(&mut app, 2);
    press(&mut app, "e");
    assert_eq!(
        app.key_scopes(),
        [Scope::ChannelEditor, Scope::MixerEditor, Scope::Global]
    );
    let editor = app.view().instrument.unwrap().editor.unwrap();
    assert_eq!(editor.title, "Snare \u{b7} 1 Compressor");
    assert_eq!(editor.state, Some("on"));
    keys(&mut app, "j l");
    assert_eq!(channel(&app).inserts[0].params.len(), 1);
    keys(&mut app, "b S f x a");
    assert!(channel(&app).inserts[0].bypass);
    assert!(app.ui.picker.is_none(), "no sidechain on a channel");
    assert_eq!(app.auditions.len(), 1, "`a` sounds the pad");
    press(&mut app, "esc");
    assert!(!editor_open(&app));
    press(&mut app, "enter");
    assert!(editor_open(&app), "enter on an effect opens it too");
}

#[test]
fn the_editor_closes_with_its_screen_page_pad_and_track() {
    let mut app = snare();
    add_effect(&mut app, 2);
    let leave: [&dyn Fn(&mut App); 4] = [
        &|app| keys(app, "2 3"),
        &|app| {
            app.dispatch(Action::InstrumentPage);
            app.dispatch(Action::InstrumentPage);
        },
        &|app| {
            app.dispatch(Action::CursorOctaveUp);
            app.dispatch(Action::CursorOctaveDown);
        },
        &|app| {
            type_command(app, "track");
            type_command(app, "deltrack");
        },
    ];
    for (n, leave) in leave.iter().enumerate() {
        keys(&mut app, "e");
        assert!(editor_open(&app), "case {n}");
        leave(&mut app);
        assert!(app.ui.instrument.channel.editor.is_none(), "case {n}");
        assert!(!editor_open(&app), "case {n}");
        if n == 3 {
            break;
        }
    }
}

#[test]
fn undo_closes_the_editor_only_when_its_effect_goes_or_moves() {
    let mut app = snare();
    add_effect(&mut app, 2);
    add_effect(&mut app, 0);
    keys(&mut app, "k e j l u");
    assert!(editor_open(&app), "a parameter's undo keeps it");
    keys(&mut app, "ctrl-r");
    assert!(editor_open(&app));
    keys(&mut app, "e > e u");
    assert!(!editor_open(&app), "the move's undo changes what is there");
    keys(&mut app, "e u u u");
    assert!(!editor_open(&app), "its effect is gone");
}

#[test]
fn undoing_an_effect_after_the_edited_one_keeps_the_editor() {
    let mut app = snare();
    add_effect(&mut app, 2);
    add_effect(&mut app, 0);
    keys(&mut app, "k e u");
    assert_eq!(kinds(&app), [EffectKind::Compressor]);
    assert!(editor_open(&app), "the append's undo");
    keys(&mut app, "ctrl-r");
    assert_eq!(kinds(&app), [EffectKind::Compressor, EffectKind::Eq]);
    assert!(editor_open(&app), "and its redo");
}

#[test]
fn redoing_a_removal_before_the_edited_effect_closes_the_editor() {
    let mut app = snare();
    add_effect(&mut app, 2);
    add_effect(&mut app, 0);
    keys(&mut app, "k x u j e");
    assert!(editor_open(&app));
    keys(&mut app, "ctrl-r");
    assert_eq!(kinds(&app), [EffectKind::Eq]);
    assert!(!editor_open(&app));
}

#[test]
fn a_typed_level_and_send_level_show_their_prompt() {
    let mut app = snare();
    let entry = |app: &App| app.view().instrument.unwrap().entry;
    keys(&mut app, "enter - 6");
    assert_eq!(entry(&app).as_deref(), Some("Level (dB)> -6"));
    keys(&mut app, "esc R S enter enter - 3");
    assert_eq!(row(&app), ChannelRow::Send(0));
    assert_eq!(entry(&app).as_deref(), Some("Send (dB)> -3"));
}

#[test]
fn the_help_says_what_the_keys_do_on_the_channel_page() {
    let described = |app: &App| -> Vec<(Action, &'static str)> {
        let groups = app.view().help.expect("help").groups;
        let entries = groups.into_iter().flat_map(|g| g.entries);
        entries.map(|e| (e.action, e.description)).collect()
    };
    let mut app = snare();
    press(&mut app, "?");
    let page = described(&app);
    for expected in [
        (Action::ParamCoarseUp, "Level/pan/send up"),
        (Action::ParamCoarseDown, "Level/pan/send down"),
        (Action::ParamFineUp, "Fine step up"),
        (Action::ParamFineDown, "Fine step down"),
    ] {
        assert!(page.contains(&expected), "{expected:?} in {page:?}");
    }
    press(&mut app, "?");
    add_effect(&mut app, 2);
    keys(&mut app, "e ?");
    let editor = described(&app);
    assert!(!editor.is_empty());
    assert!(editor.iter().all(|(a, _)| *a != Action::MixerSidechain));
}

#[test]
fn undo_labels_name_the_pad() {
    let mut app = snare();
    add_effect(&mut app, 2);
    keys(&mut app, "J u");
    assert_eq!(status(&app), "Undo: Snare: Add Compressor");
    keys(&mut app, "ctrl-r");
    assert_eq!(status(&app), "Redo: Snare: Add Compressor");
    keys(&mut app, "K k k k k h u");
    assert_eq!(status(&app), "Undo: Snare: Level");
    keys(&mut app, "j j j j e enter - 2 4 enter e u");
    assert_eq!(status(&app), "Undo: Snare: Threshold -24.0 dB");
}

#[test]
fn a_synth_page_has_only_effects() {
    let mut app = synth();
    assert_eq!(row(&app), ChannelRow::AddInsert);
    keys(&mut app, "m");
    let on_mixer = "a synth's level, pan and sends are on the Mixer (4)";
    assert_eq!(status(&app), on_mixer);
    keys(&mut app, "R S");
    assert_eq!(status(&app), on_mixer);
    assert!(app.ui.picker.is_none());
    assert!(app.project.channels.is_empty());
    add_effect(&mut app, 5);
    assert_eq!(app.insert_count(StripId::Channel(patch(&app))), 1);
}

#[test]
fn muted_and_effect_marks_show_outside_the_page() {
    let mut app = snare();
    add_effect(&mut app, 2);
    keys(&mut app, "m f");
    let view = app.view().instrument.unwrap();
    assert_eq!(view.marks, ["muted", "1 effect"]);
    assert!(view.channel_changed);
    keys(&mut app, "2");
    let view = app.view();
    let muted: Vec<bool> = view.roll.row_list.iter().map(|r| r.muted).collect();
    assert_eq!(muted, [false, false, false, false, true, false]);
    assert!(view.status.contains("Snare (muted)"), "{}", view.status);
}

#[test]
fn the_sound_list_takes_no_wheel_or_key_scroll_from_the_channel_page() {
    let mut app = snare();
    app.set_viewport(Viewport {
        inst_rows: 4,
        ..Viewport::default()
    });
    let first = app.ui.instrument.first;
    keys(&mut app, "ctrl-e ctrl-e");
    assert_eq!(app.ui.instrument.first, first);
}
