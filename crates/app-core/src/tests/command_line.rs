//! The `:` command line and the quit commands.

use super::{press, type_command};
use crate::{App, KeyChord, Mode, default_song};

#[test]
fn the_command_line_edits_text() {
    let mut app = App::new();
    press(&mut app, ":");
    assert_eq!(app.view().mode, Mode::Command);
    assert_eq!(app.view().command_line.as_deref(), Some(""));
    for c in "bpmm".chars() {
        app.dispatch_key(KeyChord::char(c));
    }
    press(&mut app, "backspace");
    press(&mut app, "space");
    app.dispatch_key(KeyChord::char('9'));
    press(&mut app, "ctrl-x"); // ignored
    assert_eq!(app.view().command_line.as_deref(), Some("bpm 9"));
    assert!(app.view().status.contains("COMMAND"));
    press(&mut app, "esc");
    assert_eq!(app.view().mode, Mode::Normal);
    assert_eq!(app.view().command_line, None);
    // Backspace on an empty line leaves command mode.
    press(&mut app, ":");
    press(&mut app, "backspace");
    assert_eq!(app.view().mode, Mode::Normal);
    // Ctrl-C cancels instead of quitting.
    press(&mut app, ":");
    press(&mut app, "ctrl-c");
    assert_eq!(app.view().mode, Mode::Normal);
    assert!(!app.should_quit());
    // Keys do not run actions while typing.
    press(&mut app, ":");
    press(&mut app, "q");
    assert!(!app.should_quit());
    assert_eq!(app.view().command_line.as_deref(), Some("q"));
    press(&mut app, "enter"); // ":q" on a clean song
    assert!(app.should_quit());
}

#[test]
fn unknown_commands_show_an_error() {
    let mut app = App::new();
    type_command(&mut app, "frobnicate");
    assert_eq!(
        app.view().status_message.as_deref(),
        Some("Unknown command: frobnicate")
    );
    assert_eq!(app.view().mode, Mode::Normal);
    type_command(&mut app, "");
    assert!(!app.should_quit());
}

#[test]
fn status_messages_expire() {
    let mut app = App::new();
    type_command(&mut app, "nope");
    assert!(app.view().status_message.is_some());
    app.tick(10_000);
    assert!(app.view().status_message.is_none());
}

#[test]
fn quit_command_refuses_when_dirty_unless_forced() {
    let mut app = App::new();
    type_command(&mut app, "q");
    assert!(app.should_quit(), "a clean song quits");
    let mut app = App::recording(default_song());
    press(&mut app, "enter");
    type_command(&mut app, "q");
    assert!(!app.should_quit());
    assert!(
        app.view()
            .status_message
            .unwrap()
            .contains("Unsaved changes")
    );
    type_command(&mut app, "q!");
    assert!(app.should_quit());
}
