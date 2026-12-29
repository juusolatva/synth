use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::atomic::{AtomicBool, Ordering};

use super::*;
use crate::model::TempoPoint;
use crate::project_to_ron;

/// A directory of its own, removed when the test ends.
struct Dir(PathBuf);

impl Dir {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("synth-recovery-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir.canonicalize().unwrap())
    }

    fn file(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn names(&self) -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(&self.0)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }
}

impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::set_permissions(&self.0, Permissions::from_mode(0o700));
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A valid project told apart by its tempo.
fn song(bpm: f32) -> Project {
    let mut project = Project::default();
    project.timing.tempo = vec![TempoPoint { tick: 0, bpm }];
    crate::validate::validate_and_normalize(&mut project).unwrap();
    project
}

fn put(place: &Place, path: &Path, bpm: f32) -> Owned {
    place.write(path, &song(bpm), || Ok(())).unwrap()
}

fn bpm(held: &Held) -> f32 {
    held.read().unwrap().timing.tempo[0].bpm
}

fn mode(path: &Path) -> u32 {
    std::fs::metadata(path).unwrap().permissions().mode() & 0o777
}

fn in_use(path: &Path) -> bool {
    matches!(lock_current(path).unwrap(), LockState::InUse)
}

fn free(path: &Path) -> Owned {
    match lock_current(path).unwrap() {
        LockState::Free(owned) => owned,
        other => panic!("not free: {other:?}"),
    }
}

#[test]
fn names_are_new_every_time_and_only_they_are_listed() {
    let dir = Dir::new("names");
    let place = Place::beside(&dir.file("a.song.ron")).unwrap();
    let (first, second) = (place.new_file(), place.new_file());
    assert_ne!(first, second);
    assert!(place.holds(&first) && place.holds(&second));
    drop(put(&place, &first, 90.0));
    drop(put(&place, &second, 91.0));
    for other in [
        "a.song.ron",
        "a.song.ron.autosave-",
        "a.song.ron.autosave-1-2",
        "a.song.ron.autosave-1-2-x",
        "a.song.ron.autosave-notes.song.ron",
        "b.song.ron.autosave-1-2-3",
    ] {
        std::fs::write(dir.file(other), "x").unwrap();
        assert!(!place.holds(&dir.file(other)), "{other}");
    }
    symlink(&first, dir.file("a.song.ron.autosave-1-2-3")).unwrap();
    std::fs::create_dir(dir.file("a.song.ron.autosave-4-5-6")).unwrap();
    let old = SystemTime::now() - std::time::Duration::from_secs(60);
    File::options()
        .write(true)
        .open(&second)
        .unwrap()
        .set_modified(old)
        .unwrap();
    assert_eq!(place.files().unwrap(), [first, second], "newest first");
}

#[test]
fn only_the_newest_files_are_listed() {
    let dir = Dir::new("listed");
    let place = Place::untitled(&dir.0);
    let made: Vec<_> = (0..MAX_LISTED as u64 + 20)
        .map(|n| {
            let path = place.new_file();
            let file = File::create(&path).unwrap();
            // Neither the first nor the last made is the newest.
            let age = std::time::Duration::from_secs(60 * (n * 7 % 276));
            file.set_modified(SystemTime::now() - age).unwrap();
            (age, path)
        })
        .collect();
    let mut newest = made;
    newest.sort();
    newest.truncate(MAX_LISTED);
    let expected: Vec<_> = newest.into_iter().map(|(_, path)| path).collect();
    let listing = place.list().unwrap();
    assert_eq!(listing.files, expected);
    assert!(listing.more);
    std::fs::remove_file(&expected[0]).unwrap();
    for _ in 0..19 {
        let oldest = place.files().unwrap().pop().unwrap();
        std::fs::remove_file(oldest).unwrap();
    }
    let listing = place.list().unwrap();
    assert_eq!((listing.files.len(), listing.more), (MAX_LISTED, false));
}

#[test]
fn a_named_song_keeps_them_beside_the_file_it_points_to() {
    let dir = Dir::new("link");
    std::fs::create_dir(dir.file("real")).unwrap();
    let real = dir.file("real/x.song.ron");
    std::fs::write(&real, "x").unwrap();
    symlink(&real, dir.file("link.song.ron")).unwrap();
    let place = Place::beside(&dir.file("link.song.ron")).unwrap();
    let name = place.new_file();
    assert_eq!(name.parent(), real.parent());
    assert!(
        name.file_name()
            .unwrap()
            .as_bytes()
            .starts_with(b"x.song.ron.autosave-")
    );
}

#[test]
fn a_bare_song_name_lists_the_current_directory() {
    let place = Place::beside(Path::new("no-such.song.ron")).unwrap();
    assert!(place.holds(&place.new_file()));
    assert_eq!(place.files().unwrap(), Vec::<PathBuf>::new());
}

#[test]
fn an_untitled_song_gets_a_private_directory_and_file() {
    let dir = Dir::new("untitled");
    let state = dir.file("state/synth");
    let place = Place::untitled(&state);
    assert_eq!(place.files().unwrap(), Vec::<PathBuf>::new());
    assert!(!state.exists(), "listing creates nothing");
    let path = place.new_file();
    let owned = put(&place, &path, 90.0);
    assert_eq!((mode(&state), mode(&path)), (0o700, 0o600));
    assert_eq!(place.files().unwrap(), std::slice::from_ref(&path));
    assert!(
        path.file_name()
            .unwrap()
            .as_bytes()
            .starts_with(b"untitled.song.ron.autosave-")
    );
    drop(owned);
}

#[test]
fn the_file_takes_the_song_files_mode_on_every_write() {
    let dir = Dir::new("modes");
    let song_file = dir.file("m.song.ron");
    std::fs::write(&song_file, "x").unwrap();
    std::fs::set_permissions(&song_file, Permissions::from_mode(0o640)).unwrap();
    let place = Place::beside(&song_file).unwrap();
    let path = place.new_file();
    let first = put(&place, &path, 90.0);
    assert_eq!(mode(&path), 0o640);
    std::fs::set_permissions(&song_file, Permissions::from_mode(0o604)).unwrap();
    let second = put(&place, &path, 91.0);
    drop(first);
    assert_eq!(mode(&path), 0o604, "not the replaced file's");
    drop(second);
    std::fs::remove_file(&song_file).unwrap();
    let _third = put(&place, &path, 92.0);
    assert_eq!(mode(&path), 0o600, "a song never saved");
}

#[test]
fn the_temporary_file_is_private_before_anything_is_in_it() {
    let dir = Dir::new("private-tmp");
    let tmp = TempTarget::create_private(&dir.file("x")).unwrap();
    assert_eq!(
        tmp.file().metadata().unwrap().permissions().mode() & 0o077,
        0
    );
}

#[test]
fn the_lock_is_exclusive_and_stays_across_writes() {
    let dir = Dir::new("lock");
    let place = Place::untitled(&dir.0);
    let path = place.new_file();
    let first = put(&place, &path, 90.0);
    assert!(in_use(&path));
    let second = put(&place, &path, 91.0);
    assert!(in_use(&path));
    assert_eq!((bpm(&first), bpm(&second)), (90.0, 91.0));
    drop(first);
    assert!(in_use(&path));
    drop(second);
    let owned = free(&path);
    assert_eq!(bpm(&owned), 91.0);
    assert_eq!(bpm(&owned), 91.0, "read twice");
    assert!(in_use(&path), "now held here");
    assert!(owned.modified().is_ok());
    owned.remove().unwrap();
    assert_eq!(dir.names(), Vec::<String>::new());
}

#[test]
fn removing_a_file_that_is_already_gone_is_no_error() {
    let dir = Dir::new("gone");
    let place = Place::untitled(&dir.0);
    let path = place.new_file();
    let owned = put(&place, &path, 90.0);
    std::fs::remove_file(&path).unwrap();
    owned.remove().unwrap();
}

#[test]
fn another_file_put_in_its_place_is_not_removed() {
    let dir = Dir::new("replaced");
    let place = Place::beside(&dir.file("a.song.ron")).unwrap();
    let path = place.new_file();
    let owned = put(&place, &path, 90.0);
    crate::save_project(&path, &song(91.0)).unwrap();
    owned.remove().unwrap();
    assert_eq!(bpm(&free(&path)), 91.0);
}

#[test]
fn only_a_locked_recovery_file_is_in_use() {
    let dir = Dir::new("in-use");
    let place = Place::beside(&dir.file("a.song.ron")).unwrap();
    let path = place.new_file();
    assert!(!is_in_use(&path), "missing");
    let owned = put(&place, &path, 90.0);
    assert!(is_in_use(&path));
    drop(owned);
    assert!(!is_in_use(&path));
    // Any other file that somebody locks is not one.
    let locked = dir.file("b.autosave-1.song.ron");
    let file = File::create(&locked).unwrap();
    file.try_lock().unwrap();
    assert!(!is_in_use(&locked));
}

#[test]
fn a_cancelled_write_leaves_what_was_there() {
    let dir = Dir::new("cancel");
    let place = Place::untitled(&dir.0);
    let path = place.new_file();
    let owned = put(&place, &path, 90.0);
    let refused = place.write(&path, &song(91.0), || {
        assert_eq!(dir.names().len(), 2, "asked with the new file written");
        Err(io::ErrorKind::Interrupted.into())
    });
    assert_eq!(refused.unwrap_err().kind(), io::ErrorKind::Interrupted);
    assert_eq!(dir.names().len(), 1);
    assert!(in_use(&path));
    drop(owned);
    assert_eq!(bpm(&free(&path)), 90.0);
}

#[test]
fn an_unwritable_directory_is_an_error() {
    let dir = Dir::new("unwritable");
    let place = Place::untitled(&dir.0);
    std::fs::set_permissions(&dir.0, Permissions::from_mode(0o500)).unwrap();
    let failed = place.write(&place.new_file(), &song(90.0), || Ok(()));
    assert_eq!(failed.unwrap_err().kind(), io::ErrorKind::PermissionDenied);
}

#[test]
fn long_song_names_are_cut_and_kept_apart() {
    let dir = Dir::new("long");
    let long = |end: &str| dir.file(&format!("{}{end}.song.ron", "\u{e9}".repeat(118)));
    let places = [long("a"), long("b")].map(|p| Place::beside(&p).unwrap());
    let paths = [places[0].new_file(), places[1].new_file()];
    for (place, path) in places.iter().zip(&paths) {
        drop(put(place, path, 90.0));
    }
    assert_eq!(places[0].files().unwrap(), [paths[0].clone()]);
    assert_eq!(places[1].files().unwrap(), [paths[1].clone()]);
    assert!(paths[0].file_name().unwrap().len() <= 255);
}

/// The owner writes again while `path` is being looked at.
struct Rewrite<'a> {
    place: &'a Place,
    path: &'a Path,
    held: Option<Owned>,
    calls: usize,
}

impl Rewrite<'_> {
    fn now(&mut self) {
        self.held = Some(put(self.place, self.path, 91.0));
    }
}

#[test]
fn a_file_replaced_between_open_and_lock_is_looked_at_again() {
    let dir = Dir::new("open-lock");
    let place = Place::untitled(&dir.0);
    let path = place.new_file();
    let mut owner = Rewrite {
        place: &place,
        path: &path,
        held: Some(put(&place, &path, 90.0)),
        calls: 0,
    };
    let seen = lock_current_with(&path, |file| {
        owner.calls += 1;
        if owner.calls == 1 {
            owner.now();
        }
        // On the first call this locks the file that was replaced.
        file.try_lock()
    });
    assert!(matches!(seen.unwrap(), LockState::InUse));
    assert_eq!(owner.calls, 2);
}

#[test]
fn a_file_replaced_between_lock_and_stat_is_looked_at_again() {
    let dir = Dir::new("lock-stat");
    let place = Place::untitled(&dir.0);
    let path = place.new_file();
    drop(put(&place, &path, 90.0));
    let mut owner = Rewrite {
        place: &place,
        path: &path,
        held: None,
        calls: 0,
    };
    let seen = lock_current_with(&path, |file| {
        let locked = file.try_lock();
        owner.calls += 1;
        if owner.calls == 1 {
            owner.now();
        }
        locked
    });
    assert!(matches!(seen.unwrap(), LockState::InUse));
    assert_eq!(owner.calls, 2);
}

#[test]
fn a_file_replaced_every_time_counts_as_in_use() {
    let dir = Dir::new("always");
    let place = Place::untitled(&dir.0);
    let path = place.new_file();
    drop(put(&place, &path, 90.0));
    let mut calls = 0;
    let seen = lock_current_with(&path, |file| {
        calls += 1;
        drop(put(&place, &path, 91.0));
        file.try_lock()
    });
    assert!(matches!(seen.unwrap(), LockState::InUse));
    assert_eq!(calls, TRIES);
}

#[test]
fn a_file_is_opened_for_writing_where_its_mode_allows() {
    let dir = Dir::new("open-mode");
    let place = Place::untitled(&dir.0);
    let path = place.new_file();
    drop(put(&place, &path, 90.0));
    for (mode, writable) in [(0o600, true), (0o400, false)] {
        std::fs::set_permissions(&path, Permissions::from_mode(mode)).unwrap();
        let mut could_write = false;
        let seen = lock_current_with(&path, |file| {
            // Writes nothing, but fails on a handle that is read only.
            could_write = (&*file).write(&[]).is_ok();
            file.try_lock()
        });
        assert!(matches!(seen.unwrap(), LockState::Free(_)), "{mode:o}");
        assert!(could_write || !writable, "{mode:o}");
    }
}

#[test]
fn without_locks_the_file_can_be_read_but_is_not_owned() {
    let dir = Dir::new("unknown");
    let place = Place::untitled(&dir.0);
    let path = place.new_file();
    drop(put(&place, &path, 90.0));
    let seen = lock_current_with(&path, |_| {
        Err(TryLockError::Error(io::ErrorKind::Unsupported.into()))
    });
    match seen.unwrap() {
        LockState::Unknown(held) => {
            assert_eq!((bpm(&held), held.path()), (90.0, path.as_path()));
        }
        other => panic!("not unknown: {other:?}"),
    }
}

#[test]
fn only_a_regular_file_is_opened() {
    let dir = Dir::new("regular");
    assert_eq!(
        lock_current(&dir.0).unwrap_err().kind(),
        io::ErrorKind::InvalidInput
    );
    assert_eq!(
        lock_current(&dir.file("none")).unwrap_err().kind(),
        io::ErrorKind::NotFound
    );
}

/// As when one takes the place of a file right after the look at it.
#[test]
fn opening_a_pipe_neither_waits_nor_succeeds() {
    let dir = Dir::new("pipe");
    let pipe = dir.file("pipe");
    let made = std::process::Command::new("mkfifo").arg(&pipe).status();
    assert!(made.unwrap().success());
    for write in [false, true] {
        let opened = open_without_waiting(&pipe, File::options().read(true).write(write));
        assert_eq!(opened.unwrap_err().kind(), io::ErrorKind::InvalidInput);
    }
}

/// Looks at `path` until `done`, and counts the looks. Anything but in use
/// ends both sides.
fn scan_until(path: &Path, done: &AtomicBool) -> u32 {
    let mut looks = 0;
    while !done.load(Ordering::Relaxed) {
        let seen = lock_current(path).unwrap();
        if !matches!(seen, LockState::InUse) {
            done.store(true, Ordering::Relaxed);
            panic!("seen as {seen:?}");
        }
        looks += 1;
    }
    looks
}

#[test]
fn a_file_being_written_is_never_seen_unlocked() {
    let dir = Dir::new("race");
    let place = Place::untitled(&dir.0);
    let path = place.new_file();
    let mut owned = put(&place, &path, 90.0);
    let done = AtomicBool::new(false);
    let looks = std::thread::scope(|scope| {
        let scanner = scope.spawn(|| scan_until(&path, &done));
        let mut rounds = 0;
        while rounds < 200 && !done.load(Ordering::Relaxed) {
            owned = put(&place, &path, 90.0);
            rounds += 1;
        }
        done.store(true, Ordering::Relaxed);
        scanner.join().unwrap()
    });
    assert!(looks > 200, "the scanner looked only {looks} times");
    assert!(project_to_ron(&owned.read().unwrap()).contains("90"));
}
