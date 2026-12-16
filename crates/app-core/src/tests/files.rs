//! Saving songs to disk.

use project::file::load_project;

use super::{press, temp_path, type_command};
use crate::{App, default_song};

#[test]
fn write_saves_to_the_path_and_clears_the_dirty_flag() {
    let mut app = App::recording(default_song());
    press(&mut app, "enter");
    type_command(&mut app, "w");
    assert_eq!(
        app.view().status_message.as_deref(),
        Some("No file name (use :w PATH)")
    );
    assert!(app.is_dirty());
    let path = temp_path("write");
    type_command(&mut app, &format!("w {}", path.display()));
    assert!(!app.is_dirty());
    assert_eq!(app.song_path(), Some(path.as_path()));
    assert!(app.view().title.contains(&path.display().to_string()));
    assert!(!app.view().title.ends_with('*'));
    assert_eq!(load_project(&path).unwrap(), app.project);
    // `:w` without a path saves to the remembered one, then `:q` works.
    press(&mut app, "l");
    press(&mut app, "enter");
    assert!(app.is_dirty());
    type_command(&mut app, "w");
    assert!(!app.is_dirty());
    assert_eq!(load_project(&path).unwrap().patterns[0].notes.len(), 2);
    type_command(&mut app, "q");
    assert!(app.should_quit());
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

#[test]
fn a_failed_save_is_reported() {
    let mut app = App::new();
    let path = temp_path("fail");
    let bad = path
        .parent()
        .unwrap()
        .join("missing-dir")
        .join("x.song.ron");
    type_command(&mut app, &format!("w {}", bad.display()));
    assert!(
        app.view()
            .status_message
            .unwrap()
            .starts_with("Save failed")
    );
    assert_eq!(app.song_path(), None);
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}
