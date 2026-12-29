//! Autosave: when a recovery file is written, what it holds and when it goes.

use std::fs::Permissions;
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::{Duration, Instant};

use project::recovery::{LockState, Place, lock_current};
use project::{Project, load_project};

use super::pointer::{down, drag, up};
use super::record::{Studio, empty_loop};
use super::{cleanup, press, status, temp_path, type_command};
use crate::autosave::{Hook, Step};
use crate::{App, AutosaveConfig, default_song};

pub(super) const DELAY: u64 = 10_000;
/// Long enough for any write of a test.
const PLENTY: Duration = Duration::from_secs(10);

pub(super) fn config(state_dir: Option<PathBuf>) -> AutosaveConfig {
    AutosaveConfig {
        state_dir,
        delay_ms: DELAY,
    }
}

/// The recovery files in `place`.
fn listed(place: Place) -> Vec<PathBuf> {
    place.files().unwrap()
}

/// An app with autosave on, in a directory of its own.
pub(super) struct Desk {
    pub app: App,
    /// Stands for the path of the song, saved or not.
    pub song: PathBuf,
    pub now: u64,
}

impl Desk {
    /// On a song that was never saved.
    pub fn untitled(name: &str) -> Self {
        let song = temp_path(&format!("autosave-{name}"));
        let mut app = App::new();
        app.init_autosave(config(Some(song.with_file_name("state"))));
        Self { app, song, now: 0 }
    }

    /// On a saved song.
    pub fn named(name: &str) -> Self {
        let mut desk = Self::untitled(name);
        desk.command(&format!("w {}", desk.song.display()));
        assert!(!desk.app.is_dirty(), "{}", status(&desk.app));
        desk
    }

    pub fn file(&self, name: &str) -> PathBuf {
        self.song.with_file_name(name)
    }

    pub fn command(&mut self, text: &str) {
        type_command(&mut self.app, text);
    }

    /// A change that tells the versions of the song apart.
    pub fn edit(&mut self, bpm: u32) {
        self.command(&format!("bpm {bpm}"));
    }

    pub fn after(&mut self, ms: u64) {
        self.now += ms;
        self.app.tick(self.now);
    }

    /// Lets the delay pass and waits for the write it starts.
    pub fn autosave(&mut self) {
        self.after(DELAY);
        self.app.join_autosave();
    }

    /// Every recovery file of this desk, of whatever song.
    pub fn files(&self) -> Vec<PathBuf> {
        let mut files = listed(Place::untitled(&self.file("state")));
        for song in [&self.song, &self.file("other.song.ron")] {
            files.extend(listed(Place::beside(song).unwrap()));
        }
        files
    }

    /// The project in the only recovery file.
    pub fn recovered(&self) -> Project {
        let files = self.files();
        assert_eq!(files.len(), 1, "{files:?}: {}", status(&self.app));
        load_project(&files[0]).unwrap()
    }

    fn assert_recovery_is_current(&self) {
        assert_eq!(self.recovered(), self.app.project);
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        cleanup(&self.song);
    }
}

/// Holds the writer at `at` until the write is cancelled.
fn until_cancelled(at: Step) -> Hook {
    Hook(Box::new(move |step, cancel: &AtomicBool| {
        let start = Instant::now();
        while step == at && !cancel.load(Ordering::Relaxed) {
            assert!(start.elapsed() < PLENTY, "never cancelled");
            std::thread::yield_now();
        }
    }))
}

/// Holds the writer before it starts, until the sender sends or is dropped.
fn until_released() -> (Sender<()>, Hook) {
    let (release, held) = mpsc::channel();
    let mut held = Some(held);
    let hook = Hook(Box::new(move |step, _: &AtomicBool| {
        if step == Step::Start
            && let Some(held) = held.take()
        {
            let _ = held.recv_timeout(PLENTY);
        }
    }));
    (release, hook)
}

/// Signals that the writer is at `at`, then goes on as `then` says.
fn arriving(at: Step, mut then: Hook) -> (Receiver<()>, Hook) {
    let (arrived, seen) = mpsc::channel();
    let hook = Hook(Box::new(move |step, cancel: &AtomicBool| {
        if step == at {
            let _ = arrived.send(());
        }
        (then.0)(step, cancel);
    }));
    (seen, hook)
}

/// Holds the writer after the rename, until the sender sends or is dropped.
fn written_until_released() -> (Receiver<()>, Sender<()>, Hook) {
    let (release, held) = mpsc::channel::<()>();
    let hold = Hook(Box::new(move |step, _: &AtomicBool| {
        if step == Step::Written {
            let _ = held.recv_timeout(PLENTY);
        }
    }));
    let (arrived, hook) = arriving(Step::Written, hold);
    (arrived, release, hook)
}

/// A desk whose song is a symlink, to move where its recovery files go.
#[derive(Debug)]
struct Link;

impl Link {
    fn point(desk: &Desk, target: &str) {
        let target = desk.file(target);
        std::fs::copy(&desk.song, &target).unwrap();
        std::fs::remove_file(&desk.song).unwrap();
        std::os::unix::fs::symlink(target, &desk.song).unwrap();
    }

    fn desk(name: &str) -> Desk {
        let desk = Desk::named(name);
        Self::point(&desk, "a.song.ron");
        desk
    }

    /// The recovery files of any target.
    pub fn files(desk: &Desk) -> Vec<String> {
        std::fs::read_dir(desk.song.parent().unwrap())
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .filter(|name| name.contains(".autosave-"))
            .collect()
    }
}

#[test]
fn a_song_that_resolves_elsewhere_leaves_no_older_copy() {
    let mut desk = Link::desk("link-tick");
    desk.edit(90);
    desk.autosave();
    Link::point(&desk, "b.song.ron");
    desk.edit(91);
    desk.autosave();
    let files = Link::files(&desk);
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].starts_with("b.song.ron"), "{files:?}");
}

#[test]
fn a_save_that_joins_a_moved_write_leaves_no_older_copy() {
    let mut desk = Link::desk("link-save");
    desk.edit(90);
    desk.autosave();
    Link::point(&desk, "b.song.ron");
    desk.edit(91);
    let (arrived, hook) = arriving(Step::Written, until_cancelled(Step::Written));
    desk.app.hold_next_autosave(hook);
    desk.after(DELAY);
    arrived.recv_timeout(PLENTY).unwrap();
    desk.command("w");
    assert_eq!(Link::files(&desk), Vec::<String>::new());
}

#[test]
fn a_last_write_that_moved_leaves_no_older_copy() {
    let mut desk = Link::desk("link-leave");
    desk.edit(90);
    let (arrived, release, hook) = written_until_released();
    desk.app.hold_next_autosave(hook);
    desk.after(DELAY);
    arrived.recv_timeout(PLENTY).unwrap();
    Link::point(&desk, "b.song.ron");
    desk.edit(91);
    press(&mut desk.app, "ctrl-c");
    release.send(()).unwrap();
    assert_eq!(desk.app.finish_autosave(PLENTY), None);
    let files = Link::files(&desk);
    assert_eq!(files.len(), 1, "{files:?}");
    assert!(files[0].starts_with("b.song.ron"), "{files:?}");
}

#[test]
fn the_older_file_stays_locked_until_the_last_write_is_in_place() {
    let mut desk = Desk::named("two-writes");
    desk.edit(90);
    let (release, hook) = until_released();
    desk.app.hold_next_autosave(hook);
    desk.after(DELAY);
    desk.edit(91);
    // Looks at the file from the thread of the second write, on both sides
    // of its rename.
    let (tell, seen) = mpsc::channel();
    let place = Place::beside(&desk.song).unwrap();
    desk.app
        .hold_next_autosave(Hook(Box::new(move |step, _: &AtomicBool| {
            let locked: Vec<bool> = listed(place.clone())
                .iter()
                .map(|file| matches!(lock_current(file), Ok(LockState::InUse)))
                .collect();
            let _ = tell.send((step, locked));
        })));
    press(&mut desk.app, "ctrl-c");
    release.send(()).unwrap();
    assert_eq!(desk.app.finish_autosave(PLENTY), None);
    let seen: Vec<_> = seen.try_iter().collect();
    assert_eq!(
        seen,
        [(Step::Start, vec![true]), (Step::Written, vec![true])]
    );
}

#[test]
fn a_signal_during_a_drag_writes_where_the_pointer_is() {
    let mut desk = Desk::untitled("leave-drag");
    press(&mut desk.app, "3");
    down(&mut desk.app, 10);
    drag(&mut desk.app, 50);
    desk.app.terminate();
    assert_eq!(desk.app.finish_autosave(PLENTY), None);
    assert_eq!(desk.recovered().timing.tempo[0].bpm, 150.0);
}

#[test]
fn a_completed_write_is_not_repeated_on_the_way_out() {
    let mut desk = Desk::named("not-twice");
    desk.edit(90);
    desk.autosave();
    let file = desk.files().remove(0);
    let inode = std::fs::metadata(&file).unwrap().ino();
    press(&mut desk.app, "ctrl-c");
    assert_eq!(desk.app.finish_autosave(PLENTY), None);
    assert_eq!(std::fs::metadata(&file).unwrap().ino(), inode);
}

#[test]
fn turning_autosave_on_with_unsaved_changes_keeps_them_on_ctrl_c() {
    let mut desk = Desk::untitled("late-init");
    desk.app = App::new();
    desk.edit(90);
    desk.app
        .init_autosave(config(Some(desk.song.with_file_name("state"))));
    press(&mut desk.app, "ctrl-c");
    assert_eq!(desk.app.finish_autosave(PLENTY), None);
    desk.assert_recovery_is_current();
}

#[test]
fn a_last_write_that_fails_is_returned() {
    // With and without the same failure already on the status line.
    for before in [false, true] {
        let mut desk = Desk::untitled(&format!("last-fails-{before}"));
        std::fs::write(desk.file("state"), "in the way").unwrap();
        desk.edit(90);
        if before {
            desk.autosave();
        }
        press(&mut desk.app, "ctrl-c");
        let why = desk.app.finish_autosave(PLENTY).expect("a failure");
        assert!(why.contains("Autosave failed: "), "{why}");
    }
    let mut desk = Desk::untitled("last-no-dir");
    desk.app.init_autosave(config(None));
    desk.edit(90);
    press(&mut desk.app, "ctrl-c");
    let why = desk.app.finish_autosave(PLENTY).expect("nowhere to go");
    assert!(why.contains("no state directory"), "{why}");
}

#[test]
fn nothing_is_written_until_autosave_is_on() {
    let song = temp_path("autosave-off");
    let mut app = App::new();
    type_command(&mut app, &format!("w {}", song.display()));
    type_command(&mut app, "bpm 90");
    app.tick(10 * DELAY);
    app.terminate();
    assert_eq!(app.finish_autosave(PLENTY), None);
    let dir = song.parent().unwrap();
    assert_eq!(std::fs::read_dir(dir).unwrap().count(), 1);
    cleanup(&song);
}

#[test]
fn a_write_is_due_a_delay_after_the_first_unwritten_change() {
    // The times of two changes, and of the tick.
    let cases = [
        (None, None, 10 * DELAY, false),
        (Some(0), None, DELAY - 1, false),
        (Some(0), None, DELAY, true),
        (Some(5_000), None, DELAY, false),
        (Some(0), Some(DELAY - 1), DELAY, true),
    ];
    for (i, (first, second, at, due)) in cases.into_iter().enumerate() {
        let mut desk = Desk::named(&format!("due-{i}"));
        for (bpm, time) in [(90, first), (91, second)] {
            if let Some(time) = time {
                desk.app.set_now_ms(time);
                desk.edit(bpm);
            }
        }
        desk.app.tick(at);
        assert_eq!(desk.app.autosave_running(), due, "case {i}");
        desk.app.join_autosave();
        assert_eq!(desk.files().len(), usize::from(due), "case {i}");
    }
}

#[test]
fn a_burst_is_written_once_and_an_idle_song_not_at_all() {
    let mut desk = Desk::untitled("burst");
    for bpm in 90..100 {
        desk.edit(bpm);
        desk.after(100);
    }
    desk.autosave();
    desk.assert_recovery_is_current();
    let file = desk.files().remove(0);
    std::fs::remove_file(&file).unwrap();
    desk.after(10 * DELAY);
    assert!(!desk.app.autosave_running(), "nothing changed");
    // The next change writes it again, under the same name.
    desk.edit(100);
    desk.autosave();
    assert_eq!(desk.files(), [file]);
    desk.assert_recovery_is_current();
}

#[test]
fn a_change_during_a_write_is_written_later() {
    let mut desk = Desk::named("during");
    desk.edit(90);
    let (release, hook) = until_released();
    desk.app.hold_next_autosave(hook);
    desk.after(DELAY);
    let written = desk.app.project.clone();
    desk.edit(91);
    desk.after(2 * DELAY);
    assert!(desk.app.autosave_running(), "one at a time");
    release.send(()).unwrap();
    desk.app.join_autosave();
    assert_eq!(desk.recovered(), written, "a copy was written");
    desk.after(0);
    desk.app.join_autosave();
    desk.assert_recovery_is_current();
}

#[test]
fn an_open_drag_is_not_written_and_a_cancelled_one_is_written_over() {
    let mut desk = Desk::untitled("drag");
    desk.edit(90);
    press(&mut desk.app, "3");
    down(&mut desk.app, 10);
    drag(&mut desk.app, 50);
    desk.after(2 * DELAY);
    assert!(!desk.app.autosave_running());
    up(&mut desk.app, 50);
    desk.after(0);
    desk.app.join_autosave();
    desk.assert_recovery_is_current();
    // A second drag, cancelled.
    down(&mut desk.app, 10);
    drag(&mut desk.app, 70);
    desk.after(0);
    let revision = desk.app.revision;
    press(&mut desk.app, "esc");
    assert!(desk.app.revision > revision, "a rollback is a change");
    desk.autosave();
    desk.assert_recovery_is_current();
}

#[test]
fn an_undo_or_redo_after_a_write_is_written_again() {
    let mut desk = Desk::named("undone");
    desk.edit(90);
    desk.autosave();
    for key in ["u", "ctrl-r"] {
        let before = desk.app.project.clone();
        press(&mut desk.app, key);
        assert_ne!(desk.app.project, before, "{key}");
        desk.autosave();
        desk.assert_recovery_is_current();
    }
}

#[test]
fn a_clean_song_is_not_written_after_a_cancelled_drag() {
    let mut desk = Desk::named("clean-drag");
    press(&mut desk.app, "3");
    let saved = desk.app.project.clone();
    down(&mut desk.app, 10);
    drag(&mut desk.app, 50);
    desk.after(0);
    assert_ne!(desk.app.project, saved);
    press(&mut desk.app, "esc");
    assert!(!desk.app.is_dirty() && desk.app.project == saved);
    desk.after(DELAY);
    assert!(!desk.app.autosave_running());
    assert_eq!(desk.files(), Vec::<PathBuf>::new());
}

#[test]
fn a_failure_is_shown_once_and_tried_again_after_a_minute() {
    let mut desk = Desk::untitled("failure");
    let state = desk.file("state");
    std::fs::write(&state, "in the way").unwrap();
    let failed = |desk: &Desk| {
        status(&desk.app).starts_with("Autosave failed: ") && desk.app.status_is_error()
    };
    desk.edit(90);
    desk.autosave();
    assert!(failed(&desk), "{}", status(&desk.app));
    desk.edit(91);
    desk.after(59_999);
    assert!(!desk.app.autosave_running(), "not before a minute");
    desk.after(1);
    assert!(desk.app.autosave_running());
    desk.app.join_autosave();
    assert!(!failed(&desk), "not said twice");
    std::fs::remove_file(&state).unwrap();
    desk.after(60_000);
    desk.app.join_autosave();
    desk.assert_recovery_is_current();
    // After a success the same failure is news again.
    std::fs::remove_dir_all(&state).unwrap();
    std::fs::write(&state, "in the way").unwrap();
    desk.edit(92);
    desk.autosave();
    assert!(failed(&desk), "{}", status(&desk.app));
    std::fs::remove_file(&state).unwrap();
}

#[test]
fn without_a_state_directory_an_untitled_song_is_said_to_have_none() {
    let mut desk = Desk::untitled("no-dir");
    desk.app.init_autosave(config(None));
    desk.edit(90);
    desk.after(DELAY);
    assert!(status(&desk.app).starts_with("No autosave"));
    desk.edit(91);
    desk.after(DELAY);
    assert_eq!(status(&desk.app), "", "said once");
    assert!(!desk.app.autosave_running());
    desk.command(&format!("w {}", desk.song.display()));
    desk.edit(92);
    desk.autosave();
    desk.assert_recovery_is_current();
}

/// Runs `line` on a saved song with a recovery file, and says whether the
/// file is still there.
fn keeps_the_file_after(name: &str, line: &str) -> bool {
    let mut desk = Desk::named(name);
    desk.edit(90);
    desk.autosave();
    assert_eq!(desk.files().len(), 1);
    let line = line.replace("OTHER", &desk.file("other.song.ron").display().to_string());
    match line.as_str() {
        "ctrl-s" => press(&mut desk.app, "ctrl-s"),
        _ => desk.command(&line),
    }
    let kept = !desk.files().is_empty();
    desk.after(2 * DELAY);
    desk.app.join_autosave();
    assert_eq!(!desk.files().is_empty(), kept, "{line}: written again");
    kept
}

#[test]
fn the_recovery_file_goes_when_the_work_is_saved_or_thrown_away() {
    let removed = [
        "w", "w OTHER", "w! OTHER", "ctrl-s", "wq", "x", "e!", "new!", "q!",
    ];
    for (i, line) in removed.into_iter().enumerate() {
        assert!(!keeps_the_file_after(&format!("gone-{i}"), line), "{line}");
    }
    let kept = ["q", "e", "new", "e! OTHER", "w /nonexistent/x.song.ron"];
    for (i, line) in kept.into_iter().enumerate() {
        assert!(keeps_the_file_after(&format!("kept-{i}"), line), "{line}");
    }
}

#[test]
fn a_clean_song_that_is_replaced_leaves_nothing() {
    for line in ["e", "new"] {
        let mut desk = Desk::named(&format!("clean-{line}"));
        desk.edit(90);
        desk.autosave();
        desk.command("w");
        desk.command(line);
        desk.after(2 * DELAY);
        assert!(!desk.app.autosave_running(), "{line}");
        assert_eq!(desk.files(), Vec::<PathBuf>::new(), "{line}");
    }
}

#[test]
fn saving_elsewhere_moves_the_recovery_file_with_the_song() {
    let mut desk = Desk::untitled("moves");
    desk.edit(90);
    desk.autosave();
    let first = desk.files();
    assert_eq!(first[0].parent().unwrap(), desk.file("state"));
    let other = desk.file("other.song.ron");
    desk.command(&format!("w {}", other.display()));
    desk.edit(91);
    desk.autosave();
    let files = desk.files();
    assert_eq!(files, listed(Place::beside(&other).unwrap()));
    assert_eq!(files.len(), 1);
}

#[test]
fn a_save_during_a_write_leaves_no_recovery_file() {
    for at in [Step::Start, Step::Written] {
        for line in ["w", "q!"] {
            let mut desk = Desk::named(&format!("race-{at:?}-{line}"));
            desk.edit(90);
            desk.app.hold_next_autosave(until_cancelled(at));
            desk.after(DELAY);
            desk.command(line);
            assert!(!desk.app.autosave_running());
            assert_eq!(desk.files(), Vec::<PathBuf>::new(), "{at:?} {line}");
            assert!(!desk.app.status_is_error(), "{}", status(&desk.app));
        }
    }
}

#[test]
fn a_load_forgets_the_failure_and_the_waiting_change() {
    let mut desk = Desk::untitled("load");
    std::fs::write(desk.file("state"), "in the way").unwrap();
    desk.edit(90);
    desk.autosave();
    desk.app.load_project(default_song(), None);
    std::fs::remove_file(desk.file("state")).unwrap();
    desk.after(2 * 60_000);
    assert!(!desk.app.autosave_running(), "nothing of the old song");
    desk.edit(91);
    desk.after(DELAY - 1);
    assert!(!desk.app.autosave_running(), "the delay counts anew");
    desk.after(1);
    desk.app.join_autosave();
    desk.assert_recovery_is_current();
}

#[test]
fn ctrl_c_and_a_signal_write_the_newest_song_and_keep_it() {
    for quit in ["ctrl-c", "signal"] {
        let mut desk = Desk::named(&format!("leave-{quit}"));
        desk.edit(90);
        match quit {
            "ctrl-c" => press(&mut desk.app, "ctrl-c"),
            _ => desk.app.terminate(),
        }
        assert!(desk.app.should_quit());
        desk.app.finish_autosave(PLENTY);
        desk.assert_recovery_is_current();
        // A signal after the quit changes nothing.
        desk.app.terminate();
        desk.after(2 * DELAY);
        assert!(!desk.app.autosave_running(), "{quit}");
    }
}

#[test]
fn leaving_during_a_write_ends_with_the_newest_song() {
    // With and without a change since the running write took its copy.
    for newer in [false, true] {
        let mut desk = Desk::named(&format!("leave-running-{newer}"));
        desk.edit(90);
        let (release, hook) = until_released();
        desk.app.hold_next_autosave(hook);
        desk.after(DELAY);
        if newer {
            desk.edit(91);
        }
        press(&mut desk.app, "ctrl-c");
        release.send(()).unwrap();
        desk.app.finish_autosave(PLENTY);
        assert!(!desk.app.autosave_running(), "newer: {newer}");
        desk.assert_recovery_is_current();
    }
}

#[test]
fn a_write_that_never_ends_does_not_hold_up_the_exit() {
    let mut desk = Desk::named("hung");
    desk.edit(90);
    desk.autosave();
    let older = desk.app.project.clone();
    desk.edit(91);
    let (release, hook) = until_released();
    desk.app.hold_next_autosave(hook);
    press(&mut desk.app, "ctrl-c");
    let start = Instant::now();
    let why = desk.app.finish_autosave(Duration::from_millis(20));
    assert!(start.elapsed() < PLENTY / 2);
    assert!(why.is_some_and(|why| why.ends_with("in time")));
    assert_eq!(desk.recovered(), older);
    // Let the thread end before the directory goes.
    release.send(()).unwrap();
    desk.app.finish_autosave(PLENTY);
}

#[test]
fn a_clean_song_leaves_no_file_on_ctrl_c() {
    let mut desk = Desk::named("leave-clean");
    press(&mut desk.app, "ctrl-c");
    desk.app.finish_autosave(PLENTY);
    assert_eq!(desk.files(), Vec::<PathBuf>::new());
}

#[test]
fn a_take_that_runs_at_the_exit_is_in_the_recovery_file_unless_thrown_away() {
    for quit in ["ctrl-c", "signal", "q!"] {
        let song = temp_path(&format!("autosave-take-{quit}"));
        let state = song.with_file_name("state");
        let mut s = Studio::with_defaults(empty_loop());
        s.app().init_autosave(config(Some(state.clone())));
        s.command("countin 0");
        s.press("r");
        s.play_to(480);
        s.down(60);
        s.play_to(960);
        assert!(!s.app().is_dirty(), "the held note is not written yet");
        match quit {
            "ctrl-c" => s.press("ctrl-c"),
            "signal" => s.app().terminate(),
            _ => s.command(quit),
        }
        assert!(s.app().should_quit(), "{quit}");
        assert_eq!(s.app().finish_autosave(PLENTY), None, "{quit}");
        let files = listed(Place::untitled(&state));
        if quit == "q!" {
            assert_eq!(files, Vec::<PathBuf>::new());
        } else {
            assert_eq!(files.len(), 1, "{quit}");
            let notes = &load_project(&files[0]).unwrap().patterns[0].notes;
            assert_eq!(notes.len(), 1, "{quit}");
            assert_eq!(notes[0].pitch, 60);
        }
        cleanup(&song);
    }
}

#[test]
fn a_recovery_file_that_cannot_be_removed_is_reported() {
    let mut desk = Desk::untitled("stuck");
    desk.edit(90);
    desk.autosave();
    let file = desk.files().remove(0);
    let dir = desk.file("state");
    let mode = |mode| std::fs::set_permissions(&dir, Permissions::from_mode(mode)).unwrap();
    mode(0o500);
    desk.command(&format!("w {}", desk.song.display()));
    mode(0o700);
    assert!(status(&desk.app).starts_with("Cannot remove the recovery file"));
    assert!(desk.app.status_is_error() && !desk.app.is_dirty());
    assert!(file.exists());
}

/// Its lock is gone then, so the file may already be another session's.
#[test]
fn replacing_the_song_stops_a_running_write() {
    let mut desk = Desk::untitled("replaced");
    desk.edit(90);
    desk.autosave();
    desk.edit(91);
    desk.app.hold_next_autosave(until_cancelled(Step::Start));
    desk.after(DELAY);
    assert!(desk.app.autosave_running());
    desk.app.load_project(default_song(), None);
    assert!(!desk.app.autosave_running());
    assert_eq!(desk.recovered().timing.tempo[0].bpm, 90.0);
    let file = desk.files().remove(0);
    assert!(matches!(lock_current(&file).unwrap(), LockState::Free(_)));
}
