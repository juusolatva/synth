//! Which status messages are failures, and how long they stay failures.

use super::{press, status, type_command};
use crate::ui_model::STATUS_MS;
use crate::{App, default_song};

#[test]
fn an_error_stops_being_an_error_when_it_expires() {
    let mut app = App::recording(default_song());
    app.tick(100);
    app.set_error("boom");
    assert!(app.status_is_error());
    app.tick(100 + STATUS_MS - 1);
    assert!(app.status_is_error());
    app.tick(100 + STATUS_MS);
    assert!(!app.status_is_error());
}

#[test]
fn a_parse_error_is_an_error_and_plain_info_is_not() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "bpm abc");
    assert!(app.status_is_error(), "{}", status(&app));
    type_command(&mut app, "gate");
    assert!(!app.status_is_error(), "{}", status(&app));
}

#[test]
fn refusing_to_quit_with_unsaved_changes_is_an_error() {
    let mut app = App::recording(default_song());
    press(&mut app, "enter");
    assert!(app.is_dirty());
    type_command(&mut app, "q");
    assert!(app.status_is_error(), "{}", status(&app));
    assert!(!app.should_quit());
}

#[test]
fn deleting_where_there_is_no_note_is_an_error() {
    let mut app = App::recording(default_song());
    press(&mut app, "x");
    assert_eq!(status(&app), "No note here");
    assert!(app.status_is_error());
}

#[test]
fn a_clip_command_without_a_clip_is_an_error() {
    let mut app = App::recording(default_song());
    press(&mut app, "2");
    app.ui.arr.row = app.project.tracks.len();
    press(&mut app, "x");
    assert!(app.status_is_error(), "{}", status(&app));
}
