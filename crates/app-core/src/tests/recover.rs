//! The question about unsaved changes: what is offered and what the answers
//! do to the song and the files.

use std::fs::{File, Permissions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use project::recovery::{LockState, Owned, Place, lock_current, lock_current_unsupported};
use project::{Project, load_project, save_project};

use super::autosave::{DELAY, Desk, config};
use super::mirror::check;
use super::pointer::{down, up};
use super::{press, status, type_command};
use crate::{
    App, Modifiers, Pointer, PointerKind, QuestionView, Viewport, Wheel, default_song,
    newest_recovery,
};

const MINUTE: Duration = Duration::from_secs(60);

/// The default song at `bpm`, which tells the files apart.
fn version(bpm: f32) -> Project {
    let mut project = default_song();
    project.timing.tempo[0].bpm = bpm;
    project
}

fn bpm(project: &Project) -> f32 {
    project.timing.tempo[0].bpm
}

/// Where the recovery files of the desk's song are.
fn place(desk: &Desk) -> Place {
    if desk.song.exists() {
        Place::beside(&desk.song).unwrap()
    } else {
        Place::untitled(&desk.file("state"))
    }
}

/// A recovery file holding `project`, `age` old, still locked.
fn held(desk: &Desk, project: &Project, age: Duration) -> Owned {
    let place = place(desk);
    let owned = place.write(&place.new_file(), project, || Ok(())).unwrap();
    let file = File::options().write(true).open(owned.path()).unwrap();
    file.set_modified(SystemTime::now() - age).unwrap();
    owned
}

/// What a session that crashed `age` ago left behind.
fn leftover(desk: &Desk, project: &Project, age: Duration) -> PathBuf {
    held(desk, project, age).path().to_path_buf()
}

/// The next start on the desk's song, without looking for recovery files. The
/// app before it goes without a word, as in a crash.
fn start(desk: &mut Desk) {
    let named = desk.song.exists();
    let song = if named {
        load_project(&desk.song).unwrap()
    } else {
        default_song()
    };
    desk.app = App::with_project(song, named.then(|| desk.song.clone()));
    desk.app.init_autosave(config(Some(desk.file("state"))));
    desk.now = 0;
}

fn restart(desk: &mut Desk) {
    start(desk);
    desk.app.check_recovery();
}

fn question(desk: &Desk) -> Option<QuestionView> {
    desk.app.view().question
}

fn asked(desk: &Desk) -> QuestionView {
    question(desk).unwrap_or_else(|| panic!("no question: {}", status(&desk.app)))
}

/// The status line, wide enough for its key hints.
fn hints(desk: &mut Desk) -> String {
    let mut viewport = Viewport::default();
    viewport.body.w = 100;
    desk.app.set_viewport(viewport);
    desk.app.view().status
}

/// Longer than the pause `D` needs.
const PAUSE: u64 = 700;

/// `D`, pressed once the question has been up long enough.
fn delete(desk: &mut Desk) {
    desk.after(PAUSE);
    press(&mut desk.app, "D");
}

/// Whether nobody holds the file at `path`.
fn free(path: &Path) -> bool {
    matches!(lock_current(path).unwrap(), LockState::Free(_))
}

#[test]
fn a_crash_is_recovered_into_the_unsaved_song() {
    let mut desk = Desk::named("accept");
    desk.edit(90);
    desk.autosave();
    let file = desk.files().remove(0);
    restart(&mut desk);
    let view = asked(&desk);
    assert_eq!(view.title, "Unsaved changes found");
    assert_eq!(
        view.lines,
        [
            "song.song.ron, just now (newer than the song file)",
            "1 track, 1 pattern, 0 notes",
        ]
    );
    assert_eq!(view.keys, "Enter recover   D delete   Esc later");
    assert!(!free(&file), "locked while asked");
    let hint = hints(&mut desk);
    assert!(hint.ends_with("enter:recover  D:delete  q:later"), "{hint}");
    press(&mut desk.app, "enter");
    assert_eq!(question(&desk), None);
    assert_eq!(bpm(&desk.app.project), 90.0);
    assert!(desk.app.is_dirty());
    assert_eq!(desk.app.song_path(), Some(desk.song.as_path()));
    assert_eq!(
        status(&desk.app),
        "Recovered: :w to save, :e! to go back to the saved song"
    );
    // This session's now: locked, and not written again before a change.
    assert!(!free(&file));
    desk.after(2 * DELAY);
    assert!(!desk.app.autosave_running());
    assert_eq!(desk.files(), std::slice::from_ref(&file));
    desk.edit(91);
    desk.autosave();
    assert_eq!(desk.files(), [file]);
    desk.command("w");
    assert_eq!(desk.files(), Vec::<PathBuf>::new());
}

#[test]
fn a_song_never_saved_is_recovered_without_a_name() {
    let mut desk = Desk::untitled("accept-untitled");
    desk.edit(90);
    desk.autosave();
    restart(&mut desk);
    assert_eq!(asked(&desk).lines[0], "untitled song, just now");
    press(&mut desk.app, "enter");
    assert_eq!(bpm(&desk.app.project), 90.0);
    assert!(desk.app.is_dirty());
    assert_eq!(desk.app.song_path(), None);
    assert_eq!(status(&desk.app), "Recovered: :w PATH to save");
}

#[test]
fn a_recovered_song_survives_another_crash() {
    let mut desk = Desk::named("twice");
    desk.edit(90);
    desk.autosave();
    restart(&mut desk);
    press(&mut desk.app, "enter");
    restart(&mut desk);
    press(&mut desk.app, "enter");
    assert_eq!(bpm(&desk.app.project), 90.0);
}

#[test]
fn going_back_to_the_saved_song_removes_the_file() {
    let mut desk = Desk::named("back");
    desk.edit(90);
    desk.autosave();
    restart(&mut desk);
    press(&mut desk.app, "enter");
    desk.command("e!");
    assert_eq!(bpm(&desk.app.project), 120.0);
    assert_eq!(question(&desk), None);
    assert_eq!(desk.files(), Vec::<PathBuf>::new());
}

#[test]
fn files_are_offered_newest_first_and_delete_or_stay() {
    let mut desk = Desk::named("order");
    let old = leftover(&desk, &version(91.0), 3 * 24 * 60 * MINUTE);
    let new = leftover(&desk, &version(90.0), 12 * MINUTE);
    let mut middle = version(92.0);
    middle.patterns[0].notes = vec![super::note(1, 0, 240, 60)];
    let middle = leftover(&desk, &middle, 120 * MINUTE);
    restart(&mut desk);
    let heading = asked(&desk).lines[0].clone();
    assert!(heading.contains("12 minutes ago"), "{heading}");
    // A second session does not get them meanwhile.
    let mut second = App::with_project(default_song(), Some(desk.song.clone()));
    second.init_autosave(config(None));
    second.check_recovery();
    assert_eq!(second.view().question, None);
    delete(&mut desk);
    assert!(!new.exists());
    let view = asked(&desk);
    assert!(view.lines[0].contains("2 hours ago"), "{view:?}");
    assert_eq!(view.lines[1], "1 track, 1 pattern, 1 note");
    press(&mut desk.app, "esc");
    assert_eq!(question(&desk), None);
    assert!(free(&middle) && free(&old));
    desk.after(2 * DELAY);
    assert_eq!(question(&desk), None, "not asked again");
    assert_eq!(bpm(&desk.app.project), 120.0);
    assert!(!desk.app.is_dirty());
    restart(&mut desk);
    delete(&mut desk);
    assert!(asked(&desk).lines[0].contains("3 days ago"));
    delete(&mut desk);
    assert_eq!(question(&desk), None);
    assert!(!middle.exists() && !old.exists());
}

#[test]
fn a_held_d_deletes_one_file_and_none_before_the_question_is_seen() {
    let mut desk = Desk::named("held-d");
    let old = leftover(&desk, &version(91.0), 2 * MINUTE);
    let new = leftover(&desk, &version(90.0), MINUTE);
    restart(&mut desk);
    // Typed while the app was starting.
    press(&mut desk.app, "D");
    assert!(new.exists());
    delete(&mut desk);
    assert!(!new.exists());
    // The repeats: each one starts the pause again.
    for _ in 0..40 {
        desk.after(PAUSE - 1);
        press(&mut desk.app, "D");
    }
    assert!(old.exists());
    delete(&mut desk);
    assert!(!old.exists());
}

#[test]
fn a_file_that_cannot_be_removed_is_reported_and_stays() {
    let mut desk = Desk::named("stuck-offer");
    let file = leftover(&desk, &version(90.0), MINUTE);
    restart(&mut desk);
    let dir = file.parent().unwrap();
    let mode = |mode| std::fs::set_permissions(dir, Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    delete(&mut desk);
    mode(0o700);
    let said = status(&desk.app);
    assert!(
        said.starts_with("Cannot remove the recovery file: "),
        "{said}"
    );
    assert_eq!(question(&desk), None);
    assert!(file.exists());
}

#[test]
fn ctrl_c_quits_from_the_question_and_keeps_the_file() {
    let mut desk = Desk::named("ctrl-c");
    let file = leftover(&desk, &version(90.0), MINUTE);
    let kept = std::fs::read(&file).unwrap();
    restart(&mut desk);
    asked(&desk);
    press(&mut desk.app, "ctrl-c");
    assert!(desk.app.should_quit());
    desk.app.finish_autosave(MINUTE);
    assert_eq!(std::fs::read(&file).unwrap(), kept);
}

#[test]
fn recovering_one_file_leaves_the_others_to_the_next_start() {
    let mut desk = Desk::named("others");
    let old = leftover(&desk, &version(91.0), 2 * MINUTE);
    leftover(&desk, &version(90.0), MINUTE);
    restart(&mut desk);
    press(&mut desk.app, "enter");
    assert_eq!(bpm(&desk.app.project), 90.0);
    assert!(free(&old));
}

#[test]
fn a_file_older_than_the_song_says_so() {
    let mut desk = Desk::named("older");
    leftover(&desk, &version(90.0), 24 * 60 * MINUTE);
    restart(&mut desk);
    assert_eq!(
        asked(&desk).lines[0],
        "song.song.ron, 1 day ago (older than the song file)"
    );
}

#[test]
fn a_file_that_holds_the_loaded_song_is_removed_silently() {
    for named in [true, false] {
        let mut desk = if named {
            Desk::named("equal")
        } else {
            Desk::untitled("equal-untitled")
        };
        let file = leftover(&desk, &desk.app.project.clone(), MINUTE);
        restart(&mut desk);
        assert_eq!(question(&desk), None, "named: {named}");
        assert!(!file.exists(), "named: {named}");
        assert_eq!(status(&desk.app), "");
    }
}

#[test]
fn a_file_in_use_is_not_offered() {
    let mut desk = Desk::named("in-use");
    let other = held(&desk, &version(90.0), MINUTE);
    restart(&mut desk);
    assert_eq!(question(&desk), None);
    assert!(other.path().exists());
}

#[test]
fn a_file_that_cannot_be_read_is_shown_and_kept() {
    let mut desk = Desk::named("unreadable");
    leftover(&desk, &version(90.0), 2 * MINUTE);
    let bad = leftover(&desk, &version(91.0), MINUTE);
    std::fs::write(&bad, "not a project").unwrap();
    restart(&mut desk);
    let view = asked(&desk);
    assert_eq!(view.title, "Recovery file");
    assert_eq!(view.keys, "Esc continue");
    let why = format!("{} cannot be read: ", bad.display());
    assert!(view.lines[0].starts_with(&why), "{view:?}");
    let hint = hints(&mut desk);
    assert!(hint.ends_with("q:continue"), "{hint}");
    assert!(!free(&bad), "locked while shown");
    press(&mut desk.app, "enter");
    delete(&mut desk);
    assert_eq!(asked(&desk), view);
    press(&mut desk.app, "esc");
    assert_eq!(asked(&desk).title, "Unsaved changes found");
    assert!(free(&bad));
    press(&mut desk.app, "esc");
    assert_eq!(question(&desk), None);
    assert!(bad.exists());
}

#[test]
fn a_d_right_after_passing_over_an_unreadable_file_deletes_nothing() {
    let mut desk = Desk::named("esc-then-d");
    let file = leftover(&desk, &version(90.0), 2 * MINUTE);
    let bad = leftover(&desk, &version(91.0), MINUTE);
    std::fs::write(&bad, "not a song").unwrap();
    restart(&mut desk);
    assert_eq!(asked(&desk).title, "Recovery file");
    desk.after(PAUSE);
    press(&mut desk.app, "esc");
    press(&mut desk.app, "D");
    assert_eq!(asked(&desk).title, "Unsaved changes found");
    assert!(file.exists());
    delete(&mut desk);
    assert!(!file.exists());
}

/// Its session would remove or replace what is saved there.
#[test]
fn a_recovery_file_in_use_is_neither_saved_over_nor_opened() {
    let mut desk = Desk::named("onto-own");
    let own = leftover(&desk, &version(90.0), MINUTE);
    restart(&mut desk);
    press(&mut desk.app, "enter");
    let refused = "That is a recovery file in use (choose another path)";
    for command in ["w", "w!"] {
        desk.command(&format!("{command} {}", own.display()));
        assert_eq!(status(&desk.app), refused);
    }
    desk.command(&format!("e! {}", own.display()));
    let said = status(&desk.app);
    assert!(
        said.starts_with("That is this song's recovery file"),
        "{said}"
    );
    assert!(desk.app.is_dirty());
    assert_eq!(bpm(&load_project(&own).unwrap()), 90.0);

    let other = held(&desk, &version(92.0), MINUTE);
    desk.command(&format!("w! {}", other.path().display()));
    assert_eq!(status(&desk.app), refused);
    // One that a crash left is a file like any other.
    let path = other.path().to_path_buf();
    drop(other);
    desk.command(&format!("w! {}", path.display()));
    assert_eq!(bpm(&load_project(&path).unwrap()), 90.0);
    assert!(!own.exists());
}

#[test]
fn without_locks_a_file_is_recovered_but_never_removed() {
    let mut desk = Desk::named("unknown");
    // Also one that holds nothing new.
    let same = leftover(&desk, &desk.app.project.clone(), 2 * MINUTE);
    let file = leftover(&desk, &version(90.0), MINUTE);
    start(&mut desk);
    desk.app.check_recovery_with(lock_current_unsupported);
    assert_eq!(asked(&desk).lines[2], "another session may be using it");
    delete(&mut desk);
    let note = asked(&desk).lines[3].clone();
    assert!(note.ends_with(&file.display().to_string()), "{note}");
    assert!(file.exists());
    press(&mut desk.app, "enter");
    assert_eq!(bpm(&desk.app.project), 90.0);
    assert!(desk.app.is_dirty());
    // The changes get a file of their own, which saving removes.
    desk.autosave();
    assert_eq!(desk.files().len(), 3);
    desk.command("w");
    assert_eq!(desk.files(), [file, same]);
}

#[test]
fn a_terminal_too_small_for_the_question_only_quits() {
    for quit in ["q", "ctrl-c"] {
        let mut desk = Desk::named(&format!("small-{quit}"));
        let file = leftover(&desk, &version(90.0), MINUTE);
        restart(&mut desk);
        desk.app.set_viewport(Viewport {
            too_small: true,
            ..Viewport::default()
        });
        let view = asked(&desk);
        for key in ["enter", "D", "esc", "space", ":"] {
            press(&mut desk.app, key);
        }
        desk.app.dispatch(crate::Action::RecoverAccept);
        desk.app.dispatch(crate::Action::RecoverDelete);
        desk.app.dispatch(crate::Action::RecoverLater);
        assert_eq!(asked(&desk), view);
        assert!(!desk.app.should_quit() && !desk.app.is_dirty());
        press(&mut desk.app, quit);
        assert!(desk.app.should_quit(), "{quit}");
        desk.app.finish_autosave(MINUTE);
        assert_eq!(desk.files(), [file], "{quit}");
    }
}

#[test]
fn the_question_takes_all_keys_and_ignores_the_mouse() {
    let mut desk = Desk::named("keys");
    leftover(&desk, &version(90.0), MINUTE);
    start(&mut desk);
    desk.app.init_mouse(true);
    desk.app.check_recovery();
    let project = desk.app.project.clone();
    let view = asked(&desk);
    for key in ["2", "x", "space", ":", "?", "p", "u", "ctrl-k", "ctrl-s"] {
        press(&mut desk.app, key);
    }
    for col in [10, 50] {
        down(&mut desk.app, col);
        up(&mut desk.app, col);
    }
    desk.app.dispatch_pointer(Pointer {
        kind: PointerKind::Wheel(Wheel::Down),
        col: 10,
        row: 10,
        mods: Modifiers {
            ctrl: false,
            alt: false,
            shift: false,
        },
        within: None,
    });
    assert_eq!(asked(&desk), view);
    assert_eq!(desk.app.project, project);
    let drawn = desk.app.view();
    assert!(drawn.command_line.is_none() && drawn.help.is_none() && drawn.picker.is_none());
    press(&mut desk.app, "q");
    assert_eq!(question(&desk), None);
    assert!(!desk.app.should_quit());
}

#[test]
fn opening_a_song_asks_and_a_new_one_does_not() {
    let mut desk = Desk::named("open");
    let other = desk.file("other.song.ron");
    save_project(&other, &default_song()).unwrap();
    let place = Place::beside(&other).unwrap();
    let file = place.new_file();
    place.write(&file, &version(90.0), || Ok(())).unwrap();
    desk.command(&format!("e {}", other.display()));
    assert!(asked(&desk).lines[0].starts_with("other.song.ron, "));
    press(&mut desk.app, "esc");
    // A file of a never saved song.
    std::fs::create_dir_all(desk.file("state")).unwrap();
    let untitled = Place::untitled(&desk.file("state"));
    let new = untitled.new_file();
    untitled.write(&new, &version(91.0), || Ok(())).unwrap();
    desk.command("new");
    assert_eq!(question(&desk), None);
}

#[test]
fn without_autosave_nothing_is_looked_for() {
    let desk = Desk::named("off");
    let file = leftover(&desk, &desk.app.project.clone(), MINUTE);
    let mut app = App::with_project(default_song(), Some(desk.song.clone()));
    app.check_recovery();
    assert_eq!(app.view().question, None);
    type_command(&mut app, &format!("e {}", desk.song.display()));
    assert_eq!(app.view().question, None);
    assert!(file.exists());
}

#[test]
fn a_recovered_song_reaches_the_engine() {
    let desk = Desk::untitled("mirror");
    let mut project = version(90.0);
    project.patterns[0].notes = vec![super::note(1, 0, 240, 60)];
    project.next_session_id = 1000;
    let state = desk.file("state");
    let place = Place::untitled(&state);
    place.write(&place.new_file(), &project, || Ok(())).unwrap();
    let mut app = App::mirrored(default_song());
    app.init_autosave(config(Some(state)));
    app.check_recovery();
    press(&mut app, "enter");
    assert_eq!(app.project.patterns[0].notes.len(), 1);
    check(&mut app);
}

#[test]
fn the_newest_file_of_a_song_that_cannot_be_loaded_is_named() {
    let desk = Desk::named("newest");
    assert_eq!(newest_recovery(&desk.song), None);
    leftover(&desk, &version(90.0), 2 * MINUTE);
    let new = leftover(&desk, &version(91.0), MINUTE);
    std::fs::write(&desk.song, "broken").unwrap();
    assert_eq!(newest_recovery(&desk.song), Some(new));
}

#[test]
fn only_the_newest_files_are_looked_at_and_the_rest_wait() {
    let mut desk = Desk::named("many");
    let files: Vec<_> = (0..18u16)
        .map(|n| {
            leftover(
                &desk,
                &version(100.0 + f32::from(n)),
                u32::from(n + 1) * MINUTE,
            )
        })
        .collect();
    restart(&mut desk);
    let says_more = |desk: &Desk| {
        let lines = asked(desk).lines;
        lines.iter().any(|line| line.contains("older files"))
    };
    assert!(says_more(&desk));
    assert!(files[16..].iter().all(|path| free(path)), "not held");
    for _ in 0..16 {
        delete(&mut desk);
    }
    assert_eq!(question(&desk), None);
    restart(&mut desk);
    assert!(asked(&desk).lines[0].contains("17 minutes ago"));
    assert!(!says_more(&desk));
}

/// Reading them takes the time, whether they are offered or not.
#[test]
fn files_that_are_not_offered_count_too() {
    let mut desk = Desk::named("bulky");
    for n in 0..4 {
        let path = leftover(&desk, &version(90.0), n * MINUTE);
        let file = File::options().write(true).open(path).unwrap();
        file.set_len(30 * 1024 * 1024).unwrap();
    }
    start(&mut desk);
    let looks = std::cell::Cell::new(0);
    desk.app.check_recovery_with(|_| {
        looks.set(looks.get() + 1);
        Ok(LockState::InUse)
    });
    assert_eq!(looks.get(), 3, "the third passes 64 MiB");
    assert_eq!(question(&desk), None);
    assert!(status(&desk.app).contains("more recovery files"));
}

/// The newest 256 hold what the song does and go; the older one has the work.
#[test]
fn a_file_beyond_the_listed_ones_is_mentioned() {
    let mut desk = Desk::named("beyond");
    let work = leftover(&desk, &version(90.0), 60 * MINUTE);
    let saved = desk.app.project.clone();
    let copy = std::fs::read(leftover(&desk, &saved, MINUTE)).unwrap();
    for _ in 1..256 {
        std::fs::write(place(&desk).new_file(), &copy).unwrap();
    }
    restart(&mut desk);
    assert_eq!(question(&desk), None);
    let line = status(&desk.app);
    assert!(line.contains("more recovery files"), "{line}");
    assert!(work.exists());
    restart(&mut desk);
    assert!(asked(&desk).lines[0].contains("1 hour ago"));
}
