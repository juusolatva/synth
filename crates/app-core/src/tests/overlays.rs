//! The patch picker and the help overlay.

use super::{last_patch, press};
use crate::{Action, App, Mode, Scope, default_song};

#[test]
fn the_picker_sends_the_chosen_preset() {
    let mut app = App::recording(default_song());
    press(&mut app, "p");
    let v = app.view().picker.unwrap();
    assert_eq!(
        v.items,
        [
            "Init",
            "Sub Pluck Bass",
            "Saw Lead",
            "Warm Pad",
            "Wide Lead",
            "Hollow Lead",
            "Wobble Bass",
            "Growl Bass",
            "Drift Pad",
            "Breath Pad",
            "Kick",
            "Snare",
            "Closed Hi-hat",
            "Open Hi-hat",
            "Crash",
            "Ride",
            "Clean Guitar",
            "Crunch Guitar",
            "Heavy Guitar",
            "Lead Guitar",
            "Clean String",
            "Crunch String",
            "Lead String",
            "Drum Kit",
        ]
        .map(String::from)
    );
    assert_eq!(v.selected, 0, "starts on the current patch");
    for _ in 0..24 {
        press(&mut app, "j"); // the last press clamps at the end
    }
    assert_eq!(app.view().picker.unwrap().selected, 23);
    for _ in 0..21 {
        press(&mut app, "k");
    }
    press(&mut app, "enter");
    assert!(app.view().picker.is_none());
    let presets = project::patch::presets::factory();
    let swap = last_patch(&app).unwrap();
    assert_eq!(swap, (0, engine::synth::compile_patch(&presets[1])));
    assert_eq!(app.view().patch_name, presets[1].name);
    assert_eq!(
        app.project.patches[0].id,
        project::ids::PatchId(1),
        "id is kept"
    );
    // Undo restores the old patch and tells the engine.
    press(&mut app, "u");
    assert_eq!(app.view().patch_name, "Init");
    assert_eq!(
        last_patch(&app).unwrap().1,
        engine::offline::slot0_patch(&app.project)
    );
    // Reopening starts on the current patch name.
    press(&mut app, "ctrl-r");
    press(&mut app, "p");
    assert_eq!(app.view().picker.unwrap().selected, 2);
    press(&mut app, "esc");
    assert!(app.view().picker.is_none());
}

#[test]
fn picker_keys_do_not_leak_to_the_screen_and_q_closes_it() {
    let mut app = App::recording(default_song());
    press(&mut app, "p");
    press(&mut app, "l"); // not bound in the picker
    assert_eq!(app.ui.roll.cursor_tick, 0);
    press(&mut app, "q");
    assert!(!app.should_quit());
    assert!(app.view().picker.is_none());
    press(&mut app, "p");
    press(&mut app, "ctrl-c");
    assert!(app.should_quit());
}

#[test]
fn help_lists_the_bindings_of_the_current_screen_and_global() {
    let mut app = App::new();
    assert!(app.view().help.is_none());
    press(&mut app, "?");
    let help = app.view().help.unwrap().groups;
    assert_eq!(
        help.iter().map(|g| (g.scope, g.mode)).collect::<Vec<_>>(),
        [
            (Scope::Pattern, Mode::Normal),
            (Scope::Pattern, Mode::Visual),
            (Scope::Lane, Mode::Normal),
            (Scope::Global, Mode::Normal),
            (Scope::Mouse, Mode::Normal)
        ]
    );
    assert_eq!(help[1].title(), "pattern (visual)");
    let toggle = help[0]
        .entries
        .iter()
        .find(|e| e.action == Action::NoteToggle)
        .unwrap();
    assert_eq!(toggle.chords, "enter");
    assert_eq!(toggle.description, "Toggle the note");
    let left = help[0]
        .entries
        .iter()
        .find(|e| e.action == Action::CursorLeft)
        .unwrap();
    assert_eq!(left.chords, "h/left");
    press(&mut app, "l"); // swallowed by the overlay
    assert_eq!(app.ui.roll.cursor_tick, 0);
    press(&mut app, "?");
    assert!(app.view().help.is_none());
    press(&mut app, "4");
    press(&mut app, "?");
    let help = app.view().help.unwrap().groups;
    assert_eq!(
        help.iter().map(|g| g.scope).collect::<Vec<_>>(),
        [Scope::Mixer, Scope::Global, Scope::Mouse]
    );
    press(&mut app, "esc");
    assert!(app.view().help.is_none());
}

#[test]
fn arrangement_help_lists_each_chord_once_without_shadowed_globals() {
    let mut app = App::recording(default_song());
    press(&mut app, "1");
    press(&mut app, "?");
    let help = app.view().help.unwrap().groups;
    assert_eq!(help[0].scope, Scope::Arrangement);
    let mut chords: Vec<(Scope, String)> = Vec::new();
    for group in help.iter().filter(|g| g.mode == Mode::Normal) {
        for chord in group.entries.iter().flat_map(|e| e.chords.split('/')) {
            chords.push((group.scope, chord.to_owned()));
        }
    }
    let plus = chords.iter().filter(|(_, c)| c == "+").count();
    let minus = chords.iter().filter(|(_, c)| c == "-").count();
    assert_eq!((plus, minus), (1, 1), "+ and - are the clip keys here");
    assert!(
        !chords.iter().any(|(_, c)| c == "="),
        "the master fader keys are gone from the global scope"
    );
}
