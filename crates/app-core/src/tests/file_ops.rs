//! Saving, loading and replacing songs: `:w`, `:e`, `:new`, `:wq`, `Ctrl-s`.

use std::path::{Path, PathBuf};

use engine::{Command, TransportCmd};
use project::file::load_project;

use super::fake_backend::Rig;
use super::mirror::{mirror, settle};
use super::tracks::names_since;
use super::{cleanup, press, sent, status, temp_path, type_command};
use crate::view::AudioView;
use crate::{App, default_song};

/// A song file holding the default song plus one more track, and its directory's path.
fn saved_two_track_song(name: &str) -> PathBuf {
    let path = temp_path(name);
    let mut app = App::new();
    type_command(&mut app, "track");
    type_command(&mut app, &format!("w {}", path.display()));
    assert!(!app.is_dirty());
    path
}

/// The status line shows a failure starting with `prefix`.
fn assert_failed(app: &App, prefix: &str) {
    assert!(status(app).starts_with(prefix), "{}", status(app));
    assert!(app.status_is_error());
}

/// Saved to `path`: clean, remembered path in the title, file equal to the project.
fn assert_saved_as(app: &App, path: &Path) {
    assert!(!app.is_dirty());
    assert_eq!(app.song_path(), Some(path));
    assert!(!app.view().title.ends_with('*'));
    assert_eq!(load_project(path).unwrap(), app.project);
}

/// A freshly loaded song: nothing to undo, no leftover UI state.
fn assert_clean_session(app: &App) {
    assert_eq!(app.history.undo_len(), 0);
    assert_eq!(app.ui.mode, crate::Mode::Normal);
    assert!(app.ui.help.is_none());
    assert!(app.ui.roll.anchor.is_none());
}

/// The cursor and selection are back at their defaults.
fn assert_default_cursor(app: &App) {
    assert_eq!(app.ui.arr.row, 0);
    assert_eq!(app.ui.track, None);
    assert_eq!(app.ui.pattern, app.default_pattern());
    assert_eq!(app.ui.roll.cursor_tick, 0);
}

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
    assert_saved_as(&app, &path);
    assert!(app.view().title.contains(&path.display().to_string()));
    // `:w` without a path saves to the remembered one, then `:q` works.
    press(&mut app, "l");
    press(&mut app, "enter");
    assert!(app.is_dirty());
    type_command(&mut app, "w");
    assert!(!app.is_dirty());
    assert_eq!(load_project(&path).unwrap().patterns[0].notes.len(), 2);
    type_command(&mut app, "q");
    assert!(app.should_quit());
    cleanup(&path);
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
    cleanup(&path);
}

#[test]
fn load_project_replaces_everything_and_clears_history() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "track");
    press(&mut app, "enter");
    press(&mut app, "v");
    press(&mut app, "?");
    app.ui.arr.row = 1;
    let mut other = default_song();
    other.meta.title = "Other".into();
    app.load_project(other.clone(), None);
    assert_eq!(app.project, other);
    assert_clean_session(&app);
    assert_default_cursor(&app);
    press(&mut app, "u");
    assert_eq!(app.project, other, "nothing to undo into the old song");
}

#[test]
fn load_project_resets_dirty_and_title() {
    let mut app = App::new();
    press(&mut app, "enter");
    assert!(app.is_dirty());
    assert!(app.view().title.ends_with('*'));
    app.load_project(default_song(), Some(PathBuf::from("/x/a.song.ron")));
    assert!(!app.is_dirty());
    assert_eq!(app.song_path(), Some(Path::new("/x/a.song.ron")));
    assert_eq!(app.view().title, "Untitled (/x/a.song.ron)");
}

#[test]
fn load_project_discards_queued_commands_and_auditions() {
    let mut app = App::recording(default_song());
    app.recorder.as_mut().unwrap().room = 0;
    press(&mut app, "enter");
    assert!(!app.auditions.is_empty());
    assert!(!app.outbox.is_empty());
    app.recorder.as_mut().unwrap().room = usize::MAX;
    let from = sent(&app).len();
    app.load_project(default_song(), None);
    assert!(app.auditions.is_empty() && app.outbox.is_empty());
    let names = names_since(&app, from);
    assert_eq!(names[..3], ["Transport", "Transport", "Panic"]);
    assert!(!names.iter().any(|n| n == "NoteOn" || n == "NoteOff"));
    assert_eq!(names.last().map(String::as_str), Some("SetScore"));
}

#[test]
fn load_one_track_song_over_four_track_session_leaves_one_strip() {
    let mut app = App::mirrored(default_song());
    for _ in 0..3 {
        type_command(&mut app, "track");
    }
    for track in [0, 3] {
        app.outbox.push(Command::NoteOn {
            track,
            pitch: 60,
            vel: 100,
        });
    }
    settle(&mut app);
    app.load_project(default_song(), None);
    settle(&mut app);
    // The panic fades out within a few thousand frames.
    let mut out = [0.0f32; 128];
    for _ in 0..200 {
        mirror(&mut app).engine.process(&mut out);
    }
    let state = mirror(&mut app).engine.mixer_state();
    assert_eq!(state.tracks.iter().flatten().count(), 1);
    assert_eq!(state.instruments.iter().flatten().count(), 1);
    assert!(out.iter().all(|&x| x == 0.0), "nothing is still sounding");
}

#[test]
fn attach_audio_and_load_share_resync() {
    let mut app = App::recording(default_song());
    type_command(&mut app, "track");
    let from = sent(&app).len();
    app.sync_engine();
    app.flush();
    let resync = names_since(&app, from);
    let from = sent(&app).len();
    let project = app.project.clone();
    app.load_project(project, None);
    let load = names_since(&app, from);
    assert_eq!(load[..3], ["Transport", "Transport", "Panic"]);
    assert_eq!(load[3..], resync[..]);
    assert!(resync.iter().any(|n| n == "RemoveStrip"));
}

#[test]
fn e_with_unsaved_changes_refuses() {
    let path = saved_two_track_song("e-dirty");
    let mut app = App::new();
    press(&mut app, "enter");
    let before = app.project.clone();
    type_command(&mut app, &format!("e {}", path.display()));
    assert_failed(&app, "Unsaved changes");
    assert_eq!(app.project, before);
    cleanup(&path);
}

#[test]
fn e_bang_discards() {
    let path = saved_two_track_song("e-bang");
    let mut app = App::new();
    press(&mut app, "enter");
    type_command(&mut app, &format!("e! {}", path.display()));
    assert_eq!(app.project.tracks.len(), 2);
    assert_saved_as(&app, &path);
    assert!(!app.status_is_error());
    // `:e` without a path re-reads the song's own file.
    type_command(&mut app, "track");
    type_command(&mut app, "e!");
    assert_eq!(app.project.tracks.len(), 2);
    cleanup(&path);
}

#[test]
fn e_missing_file_reports_error_and_keeps_project() {
    let path = temp_path("e-missing");
    let mut app = App::new();
    let before = app.project.clone();
    type_command(&mut app, &format!("e {}", path.display()));
    assert_failed(&app, "Load failed");
    assert_eq!(app.project, before);
    assert_eq!(app.song_path(), None);
    type_command(&mut app, "e");
    assert_eq!(status(&app), "No file name");
    cleanup(&path);
}

#[test]
fn e_corrupt_file_reports_error_and_keeps_project() {
    let path = temp_path("e-corrupt");
    std::fs::write(&path, "this is not a song").unwrap();
    let mut app = App::new();
    let before = app.project.clone();
    type_command(&mut app, &format!("e {}", path.display()));
    assert_failed(&app, "Load failed");
    assert_eq!(app.project, before);
    assert_eq!(app.song_path(), None);
    cleanup(&path);
}

#[test]
fn new_resets_to_default_song() {
    let path = saved_two_track_song("new");
    let mut app = App::new();
    type_command(&mut app, &format!("e {}", path.display()));
    press(&mut app, "enter");
    type_command(&mut app, "new");
    assert!(status(&app).starts_with("Unsaved changes"));
    assert_eq!(app.project.tracks.len(), 2);
    type_command(&mut app, "new!");
    assert_eq!(app.project, default_song());
    assert_eq!(app.song_path(), None);
    assert!(!app.is_dirty());
    cleanup(&path);
}

#[test]
fn w_without_path_reports() {
    let mut app = App::new();
    type_command(&mut app, "w");
    assert_failed(&app, "No file name (use :w PATH)");
}

#[test]
fn w_existing_other_file_refuses_without_bang() {
    let path = saved_two_track_song("w-exists");
    let mut app = App::new();
    type_command(&mut app, &format!("w {}", path.display()));
    assert_failed(&app, "File exists (use :w! PATH to overwrite)");
    assert_eq!(app.song_path(), None);
    assert_eq!(load_project(&path).unwrap().tracks.len(), 2);
    cleanup(&path);
}

#[test]
fn w_bang_overwrites() {
    let path = saved_two_track_song("w-bang");
    let mut app = App::new();
    type_command(&mut app, &format!("w! {}", path.display()));
    assert_eq!(app.song_path(), Some(path.as_path()));
    assert_eq!(load_project(&path).unwrap(), default_song());
    // The file is now the song's own: plain `:w` overwrites it.
    type_command(&mut app, "track");
    type_command(&mut app, "w");
    assert_eq!(load_project(&path).unwrap().tracks.len(), 2);
    cleanup(&path);
}

#[test]
fn ctrl_s_saves() {
    let path = temp_path("ctrl-s");
    let mut app = App::with_project(default_song(), Some(path.clone()));
    press(&mut app, "enter");
    press(&mut app, "ctrl-s");
    assert!(!app.is_dirty());
    assert_eq!(load_project(&path).unwrap(), app.project);
    let mut nameless = App::new();
    press(&mut nameless, "ctrl-s");
    assert_eq!(status(&nameless), "No file name (use :w PATH)");
    cleanup(&path);
}

#[test]
fn ctrl_s_after_w_path_saves_to_that_path() {
    let path = temp_path("ctrl-s-after-w");
    let mut app = App::new();
    type_command(&mut app, &format!("w {}", path.display()));
    press(&mut app, "enter");
    press(&mut app, "ctrl-s");
    assert!(!app.is_dirty());
    assert_eq!(load_project(&path).unwrap(), app.project);
    cleanup(&path);
}

#[test]
fn wq_saves_then_quits() {
    let path = temp_path("wq");
    let mut app = App::with_project(default_song(), Some(path.clone()));
    press(&mut app, "enter");
    type_command(&mut app, "wq");
    assert!(app.should_quit());
    assert_eq!(load_project(&path).unwrap(), app.project);
    cleanup(&path);
}

#[test]
fn wq_failure_stays_open() {
    let path = temp_path("wq-fail");
    let bad = path
        .parent()
        .unwrap()
        .join("missing-dir")
        .join("x.song.ron");
    let mut app = App::with_project(default_song(), Some(bad));
    press(&mut app, "enter");
    type_command(&mut app, "x");
    assert!(!app.should_quit());
    assert_failed(&app, "Save failed");
    assert!(app.is_dirty());
    cleanup(&path);
}

#[test]
fn save_is_atomic_no_tmp_left() {
    let path = temp_path("atomic");
    let mut app = App::new();
    type_command(&mut app, &format!("w {}", path.display()));
    let names: Vec<_> = std::fs::read_dir(path.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    assert_eq!(names.len(), 1, "{names:?}");
    cleanup(&path);
}

#[test]
fn load_project_rewinds_the_engine_to_zero() {
    let mut app = App::recording(default_song());
    let from = sent(&app).len();
    app.load_project(default_song(), None);
    let transport: Vec<_> = sent(&app)[from..]
        .iter()
        .filter_map(|c| match c {
            Command::Transport(t) => Some(*t),
            _ => None,
        })
        .collect();
    // Stop alone returns to the old play start; the Seek zeroes it too.
    assert_eq!(transport, [TransportCmd::Stop, TransportCmd::Seek(0)]);
}

fn master_db(rig: &Rig) -> f32 {
    rig.engine().mixer_state().master.fader_db
}

fn displayed_db(rig: &Rig) -> f32 {
    match rig.audio_view() {
        AudioView::Running { fader_db, .. } => fader_db,
        other => panic!("{other:?}"),
    }
}

#[test]
fn new_resets_the_displayed_fader_with_the_engine() {
    let mut rig = Rig::start(default_song(), []);
    super::master_fader_keys(&mut rig.app, "j", 20);
    rig.run(50);
    assert_eq!(displayed_db(&rig), -20.0);
    rig.app.load_project(default_song(), None);
    rig.run(50);
    assert_eq!(master_db(&rig), 0.0);
    assert_eq!(displayed_db(&rig), 0.0);
    super::master_fader_keys(&mut rig.app, "k", 1);
    rig.run(50);
    assert_eq!(master_db(&rig), 1.0);
}

#[test]
fn loading_a_song_shows_its_master_fader() {
    let mut rig = Rig::start(default_song(), []);
    let mut song = default_song();
    song.mixer.master.fader_db = -6.0;
    rig.app.load_project(song, None);
    rig.run(50);
    assert_eq!(master_db(&rig), -6.0);
    assert_eq!(displayed_db(&rig), -6.0);
}

#[test]
fn w_to_another_spelling_of_the_songs_own_path_needs_no_bang() {
    let path = saved_two_track_song("w-spelling");
    let dir = path.parent().unwrap();
    let mut app = App::new();
    type_command(&mut app, &format!("w! {}", path.display()));
    type_command(&mut app, "track");
    std::fs::create_dir(dir.join("sub")).unwrap();
    let dotted = dir.join("sub").join("..").join(path.file_name().unwrap());
    assert_ne!(dotted, path);
    type_command(&mut app, &format!("w {}", dotted.display()));
    assert!(!app.status_is_error(), "{}", status(&app));
    assert!(!app.is_dirty());
    // A symlink to the song is the same file too.
    let link = dir.join("link.song.ron");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    type_command(&mut app, "track");
    type_command(&mut app, &format!("w {}", link.display()));
    assert!(!app.status_is_error(), "{}", status(&app));
    // A different existing file still needs `!`.
    let other = dir.join("other.song.ron");
    std::fs::write(&other, "x").unwrap();
    type_command(&mut app, &format!("w {}", other.display()));
    assert_failed(&app, "File exists");
    cleanup(&path);
}

#[test]
fn w_through_a_symlink_to_the_song_saves_the_song_file_and_keeps_the_link() {
    let path = saved_two_track_song("w-link-target");
    let link = path.with_file_name("w-link.song.ron");
    std::os::unix::fs::symlink(&path, &link).unwrap();
    let mut app = App::new();
    type_command(&mut app, &format!("w! {}", path.display()));
    type_command(&mut app, "track");
    type_command(&mut app, &format!("w {}", link.display()));
    assert!(!app.status_is_error(), "{}", status(&app));
    assert!(!app.is_dirty());
    let kept_link = std::fs::symlink_metadata(&link).unwrap().is_symlink();
    assert!(kept_link, "the link is still a link");
    assert_eq!(load_project(&path).unwrap(), app.project, "the target");
    assert_eq!(app.song_path(), Some(link.as_path()));
    cleanup(&path);
}
