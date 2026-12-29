//! A library on a real folder: names, listing, and what each change does when
//! the folder is not as it was.

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::sync::atomic::{AtomicU32, Ordering};

use super::*;
use crate::file::{link_unless_taken, rename_no_replace, rename_unless_taken};
use crate::model::{EffectKind, InsertModel};
use crate::patch::PatchSpec;

/// A new folder, removed at the end of the test.
struct Folder(PathBuf);

impl Folder {
    fn new() -> Self {
        static COUNTER: AtomicU32 = AtomicU32::new(0);
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let name = format!("synth-library-{}-{n}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        fs::create_dir_all(&dir).expect("a folder");
        Self(dir)
    }

    fn library(&self) -> Library<Preset> {
        Library::new(self.0.join("presets"))
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join("presets").join(name)
    }

    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::create_dir_all(self.0.join("presets")).expect("a folder");
        fs::write(self.path(name), bytes).expect("a file");
    }

    /// The names of all files, temporary ones included.
    fn files(&self) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(self.0.join("presets"))
            .expect("the folder")
            .map(|e| e.expect("entry").file_name().into_string().expect("utf-8"))
            .collect();
        names.sort();
        names
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::set_permissions(self.0.join("presets"), fs::Permissions::from_mode(0o755));
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn sound(name: &str) -> Preset {
    let mut patch = PatchSpec {
        name: name.to_string(),
        ..PatchSpec::default()
    };
    patch.filter.cutoff_hz = 777.7;
    Preset {
        patch,
        effects: vec![InsertModel {
            kind: EffectKind::Drive,
            ..InsertModel::default()
        }],
    }
}

fn names(listing: &Listing<Preset>) -> Vec<&str> {
    listing.entries.iter().map(|e| e.item.name()).collect()
}

/// The entry of the only item.
fn only(library: &Library<Preset>) -> Entry<Preset> {
    let listing = library.list();
    assert_eq!(listing.entries.len(), 1, "{listing:?}");
    listing.entries[0].clone()
}

/// Runs as root: permissions stop nothing.
fn is_root(folder: &Folder) -> bool {
    folder.put("probe.txt", "x");
    let probe = folder.path("probe.txt");
    fs::set_permissions(&probe, fs::Permissions::from_mode(0o0)).expect("mode");
    let root = fs::read(&probe).is_ok();
    fs::remove_file(probe).expect("remove");
    root
}

#[test]
fn a_saved_item_is_listed_equal() {
    let folder = Folder::new();
    let library = folder.library();
    let none = library.list();
    assert_eq!((none.entries, none.unreadable), (vec![], vec![]));
    let path = library.save_new(&sound("My Bass")).expect("saves");
    assert_eq!(path, folder.path("my-bass.ron"));
    let entry = only(&library);
    assert_eq!(
        (entry.item.clone(), entry.path()),
        (sound("My Bass"), &*path)
    );
    assert_eq!(folder.files(), ["my-bass.ron"]);
}

#[test]
fn file_names_are_made_from_any_name() {
    let long = "\u{e4}".repeat(100);
    let cut_at_a_gap = format!("{} x", "a".repeat(79));
    let cases = [
        ("My Bass 2", "my-bass-2"),
        ("  A / ../ b.ron ", "a-b-ron"),
        ("..", "preset"),
        ("/", "preset"),
        (
            "\u{c4}\u{e4}ni \u{2014} \u{97f3}",
            "\u{e4}\u{e4}ni-\u{97f3}",
        ),
        (long.as_str(), &long[..80]),
        (&cut_at_a_gap, &cut_at_a_gap[..79]),
    ];
    for (name, stem) in cases {
        assert_eq!(file_stem(name), stem, "{name}");
    }
}

#[test]
fn names_are_checked() {
    let n = |count| "\u{e4}".repeat(count);
    assert_eq!(checked_name("  My Bass "), Ok("My Bass".to_string()));
    assert_eq!(checked_name(&n(32)), Ok(n(32)));
    for bad in ["", "  ", "a\tb", &n(33)] {
        assert!(checked_name(bad).is_err(), "{bad:?}");
    }
    assert!(same_name("My B\u{c4}ss", " my b\u{e4}ss "));
    assert!(!same_name("Bass", "Bass 2"));
}

#[test]
fn two_names_with_one_file_name_are_two_files() {
    let folder = Folder::new();
    let library = folder.library();
    symlink("nowhere", {
        folder.put("x.txt", "");
        folder.path("a-b-2.ron")
    })
    .expect("a link");
    for name in ["A B", "A-B", "a_b"] {
        library.save_new(&sound(name)).expect("saves");
    }
    let listing = library.list();
    let mut found = names(&listing);
    found.sort_unstable();
    assert_eq!(found, ["A B", "A-B", "a_b"]);
    let files = folder.files();
    assert_eq!(
        files,
        ["a-b-2.ron", "a-b-3.ron", "a-b-4.ron", "a-b.ron", "x.txt"]
    );
    assert_eq!(listing.unreadable.len(), 1, "the dangling link");
}

#[test]
fn every_file_that_is_no_preset_has_its_reason_and_hides_nothing() {
    let folder = Folder::new();
    let library = folder.library();
    library.save_new(&sound("Good")).expect("saves");
    let good = fs::read(folder.path("good.ron")).expect("reads");
    folder.put("cut.ron", &good[..good.len() / 2]);
    folder.put(
        "new.ron",
        r#"(format: "synth-patch", version: 99, patch: 3)"#,
    );
    folder.put("song.ron", r#"(format: "synth-project")"#);
    folder.put("bytes.RON", [0xff, 0xfe]);
    folder.put("big.ron", vec![b' '; 256 * 1024 + 1]);
    let mut full = sound("Full").to_ron().into_bytes();
    full.resize(256 * 1024, b' ');
    folder.put("full.ron", full);
    folder.put(".hidden.ron", "x");
    folder.put("notes.txt", "x");
    fs::create_dir(folder.path("dir.ron")).expect("a folder");
    let fifo = std::process::Command::new("mkfifo")
        .arg(folder.path("fifo.ron"))
        .status();
    assert!(fifo.expect("mkfifo runs").success());

    let listing = library.list();
    assert_eq!(names(&listing), ["Full", "Good"]);
    let why: Vec<_> = listing
        .unreadable
        .iter()
        .map(|u| {
            let name = u.path.file_name().expect("a name").to_str().expect("utf-8");
            (name, u.refusal.newer, u.refusal.why.as_str())
        })
        .collect();
    let expected = [
        ("big.ron", false, "larger than 256 KiB"),
        ("bytes.RON", false, "not a text file"),
        ("cut.ron", false, "cannot parse preset"),
        ("dir.ron", false, "not a regular file"),
        ("fifo.ron", false, "not a regular file"),
        ("new.ron", true, "preset version 99 is newer"),
        ("song.ron", false, "not a preset file"),
    ];
    assert_eq!(why.len(), expected.len(), "{why:?}");
    for (found, wanted) in why.iter().zip(expected) {
        assert_eq!((found.0, found.1), (wanted.0, wanted.1));
        assert!(found.2.starts_with(wanted.2), "{found:?}");
    }
}

#[test]
fn an_unreadable_file_or_folder_is_reported() {
    let folder = Folder::new();
    let library = folder.library();
    folder.put("a.ron", sound("A").to_ron());
    folder.put("b.ron", sound("B").to_ron());
    if !is_root(&folder) {
        fs::set_permissions(folder.path("a.ron"), fs::Permissions::from_mode(0o0)).expect("mode");
        let listing = library.list();
        assert_eq!(names(&listing), ["B"]);
        assert_eq!(listing.unreadable[0].path, folder.path("a.ron"));
    }
    let file = Library::<Preset>::new(folder.path("b.ron"));
    let listing = file.list();
    assert_eq!(listing.unreadable[0].path, folder.path("b.ron"));
    assert!(file.save_new(&sound("C")).is_err());
    let kept = fs::read_to_string(folder.path("b.ron")).expect("reads");
    assert_eq!(kept, sound("B").to_ron());
}

#[test]
fn listing_is_by_name_and_finds_without_regard_to_case() {
    let folder = Folder::new();
    let library = folder.library();
    for (file, name) in [("1.ron", "beta"), ("2.ron", "Alpha"), ("3.ron", " Beta")] {
        folder.put(file, sound(name).to_ron());
    }
    folder.put("no name.ron", sound(" ").to_ron());
    let listing = library.list();
    assert_eq!(names(&listing), ["Alpha", "beta", " Beta", "no name"]);
    let found = listing.find("BETA").expect("found");
    assert_eq!(found.path(), folder.path("1.ron"));
    assert_eq!(listing.find("gamma"), None);
}

#[test]
fn a_hand_written_sound_is_listed_clamped() {
    let folder = Folder::new();
    let text = r#"(format: "synth-patch", patch: (name: "X", filter: (cutoff_hz: 1e9),
        oscs: [(), (), (level: NaN), (level: NaN)]))"#;
    folder.put("x.ron", text);
    let entry = only(&folder.library());
    assert!(entry.item.patch.filter.cutoff_hz < 1e6);
    assert_eq!(entry.item.patch.oscs.len(), 3);
    assert_eq!(entry.item.clone().normalized(), Ok(entry.item.clone()));
    folder.library().rename(&entry, "Y").expect("renames");
}

#[test]
fn a_sound_with_values_out_of_range_is_saved_in_range() {
    let folder = Folder::new();
    let library = folder.library();
    let mut loud = sound("Loud");
    loud.patch.id = crate::ids::PatchId(7);
    for (key, value) in [("drive_db", 1e6), ("mode", 1.4), ("other", 5.0)] {
        loud.effects[0].params.insert(key.to_string(), value);
    }
    library.save_new(&loud).expect("saves");
    let params = &only(&library).item.effects[0].params;
    let value = |key: &str| params[key];
    assert_eq!(
        (value("drive_db"), value("mode"), value("other")),
        (36.0, 1.0, 5.0)
    );
}

#[test]
fn what_would_not_load_is_not_written() {
    let folder = Folder::new();
    let library = folder.library();
    library.save_new(&sound("Old")).expect("saves");
    let old = only(&library);
    let mut many = sound("Many");
    many.effects = vec![InsertModel::default(); 5];
    let mut huge = sound("Huge");
    let params = (0..20_000).map(|n| (format!("key-{n:020}"), 1.0));
    huge.effects[0].params = params.collect();
    for item in [many, huge] {
        assert!(matches!(
            library.save_new(&item),
            Err(LibraryError::Unfit(_))
        ));
        let replaced = library.replace(&old, &item);
        assert!(matches!(replaced, Err(LibraryError::Unfit(_))));
    }
    assert_eq!(folder.files(), ["old.ron"]);
    assert_eq!(only(&library), old);
}

#[test]
fn replacing_changes_only_the_file_that_was_listed() {
    let folder = Folder::new();
    let library = folder.library();
    folder.put("by hand.ron", sound("Lead").to_ron());
    let old = only(&library);
    let mut new = sound("Lead");
    new.patch.filter.cutoff_hz = 100.0;
    library.replace(&old, &new).expect("replaces");
    assert_eq!(only(&library).item, new);
    assert_eq!(folder.files(), ["by hand.ron"]);
    // `old` is out of date now.
    assert!(matches!(
        library.replace(&old, &old.item),
        Err(LibraryError::Changed)
    ));
    assert!(matches!(
        library.rename(&old, "Other"),
        Err(LibraryError::Changed)
    ));
    assert!(matches!(library.delete(&old), Err(LibraryError::Changed)));
    assert_eq!(only(&library).item, new);
    fs::remove_file(folder.path("by hand.ron")).expect("removes");
    assert!(matches!(
        library.replace(&old, &new),
        Err(LibraryError::Changed)
    ));
    library.delete(&old).expect("gone is deleted");
    assert_eq!(folder.files(), [""; 0]);
    // Nor does it matter how much is gone.
    fs::remove_dir(folder.0.join("presets")).expect("removes");
    let replaced = library.replace(&old, &new);
    assert!(matches!(replaced, Err(LibraryError::Changed)));
    let renamed = library.rename(&old, "Other");
    assert!(matches!(renamed, Err(LibraryError::Changed)));
    library.delete(&old).expect("gone is deleted");
}

#[test]
fn a_failed_change_leaves_the_file_whole() {
    let folder = Folder::new();
    let library = folder.library();
    library.save_new(&sound("Lead")).expect("saves");
    let old = only(&library);
    if is_root(&folder) {
        return;
    }
    let dir = folder.0.join("presets");
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o555)).expect("mode");
    let mut new = sound("Lead");
    new.effects.clear();
    assert!(matches!(
        library.replace(&old, &new),
        Err(LibraryError::Io(_))
    ));
    assert!(matches!(
        library.rename(&old, "New"),
        Err(LibraryError::Io(_))
    ));
    assert!(matches!(library.save_new(&new), Err(LibraryError::Io(_))));
    assert!(matches!(library.delete(&old), Err(LibraryError::Io(_))));
    assert_eq!(only(&library), old);
    assert_eq!(folder.files(), ["lead.ron"]);
}

#[test]
fn renaming_changes_the_name_and_a_free_file_name() {
    let folder = Folder::new();
    let library = folder.library();
    library.save_new(&sound("Lead")).expect("saves");
    let path = library.rename(&only(&library), "Solo").expect("renames");
    assert_eq!(path, folder.path("solo.ron"));
    assert_eq!(only(&library).item, sound("Solo"));

    // Only the case: the file name stays.
    library.rename(&only(&library), "SOLO").expect("renames");
    assert_eq!(only(&library).item, sound("SOLO"));
    assert_eq!(folder.files(), ["solo.ron"]);

    // The file name is taken: the file keeps its own, and nothing is replaced.
    folder.put("bass.ron", "someone's");
    let path = library.rename(&only(&library), "Bass").expect("renames");
    assert_eq!(path, folder.path("solo.ron"));
    assert_eq!(only(&library).item, sound("Bass"));
    assert_eq!(folder.files(), ["bass.ron", "solo.ron"]);
    assert_eq!(
        fs::read(folder.path("bass.ron")).expect("reads"),
        b"someone's"
    );
}

#[test]
fn a_linked_preset_is_changed_where_it_is_and_only_its_link_moves() {
    let folder = Folder::new();
    let library = folder.library();
    let outside = folder.0.join("outside.ron");
    fs::write(&outside, sound("Lead").to_ron()).expect("a file");
    folder.put("x.txt", "");
    symlink(&outside, folder.path("lead.ron")).expect("a link");

    library.rename(&only(&library), "Solo").expect("renames");
    let link = fs::symlink_metadata(folder.path("solo.ron")).expect("moved");
    assert!(link.is_symlink());
    let text = fs::read_to_string(&outside).expect("still there");
    assert_eq!(text, sound("Solo").to_ron());

    let linked = only(&library);
    library.delete(&linked).expect("deletes");
    assert_eq!(folder.files(), ["x.txt"]);
    assert!(outside.exists());

    // The link is there, though the file it leads to is gone.
    symlink(&outside, folder.path("solo.ron")).expect("a link");
    fs::remove_file(outside).expect("removes");
    let deleted = library.delete(&linked);
    assert!(matches!(deleted, Err(LibraryError::Changed)));
    assert_eq!(folder.files(), ["solo.ron", "x.txt"]);
}

#[test]
fn a_file_that_changes_during_the_write_is_kept() {
    let folder = Folder::new();
    let library = folder.library();
    library.save_new(&sound("Lead")).expect("saves");
    let old = only(&library);
    folder.put("lead.ron", "someone's");
    let written = write_over(&old, "mine");
    assert!(matches!(written, Err(LibraryError::Changed)));
    let kept = fs::read(folder.path("lead.ron")).expect("reads");
    assert_eq!(
        (kept, folder.files()),
        (b"someone's".to_vec(), vec!["lead.ron".into()])
    );
}

/// [`move_new`] and each of the ways it has.
const MOVERS: [fn(&Path, &Path) -> std::io::Result<()>; 4] = [
    move_new,
    rename_no_replace,
    link_unless_taken,
    rename_unless_taken,
];

#[test]
fn moving_never_replaces_with_or_without_hard_links() {
    for mover in MOVERS {
        let folder = Folder::new();
        folder.put("from", "a");
        folder.put("to", "b");
        symlink("nowhere", folder.path("link")).expect("a link");
        for taken in ["to", "link", "from"] {
            let moved = mover(&folder.path("from"), &folder.path(taken));
            assert_eq!(moved.expect_err("taken").kind(), ErrorKind::AlreadyExists);
        }
        assert_eq!(folder.files(), ["from", "link", "to"]);
        assert_eq!(fs::read(folder.path("to")).expect("reads"), b"b");
        mover(&folder.path("from"), &folder.path("free")).expect("moves");
        assert_eq!(folder.files(), ["free", "link", "to"]);
        assert_eq!(fs::read(folder.path("free")).expect("reads"), b"a");
    }
}

#[test]
fn a_new_file_never_replaces_one_that_appeared_meanwhile() {
    let folder = Folder::new();
    folder.put("x.txt", "");
    let target = folder.path("lead.ron");
    let tmp = TempTarget::create(&target).expect("a temporary file");
    tmp.file().write_all(b"mine").expect("writes");
    folder.put("lead.ron", "someone's");
    let done = tmp.commit_new();
    assert_eq!(done.expect_err("taken").kind(), ErrorKind::AlreadyExists);
    assert_eq!(fs::read(&target).expect("reads"), b"someone's");
    assert_eq!(folder.files(), ["lead.ron", "x.txt"], "no temporary file");
}

/// Without the folder's lock, as on a disk that has none.
#[test]
fn of_savers_at_the_same_time_one_gets_the_name() {
    let folder = Folder::new();
    folder.put("x.txt", "");
    for mover in MOVERS {
        for round in 0..20 {
            let to = folder.path(&format!("{round}.ron"));
            let start = std::sync::Barrier::new(4);
            let winners: Vec<_> = std::thread::scope(|scope| {
                let saver = |n: usize| {
                    let from = folder.path(&format!("from-{n}"));
                    fs::write(&from, n.to_string()).expect("a file");
                    start.wait();
                    mover(&from, &to).is_ok().then(|| n.to_string())
                };
                let savers: Vec<_> = (0..4).map(|n| scope.spawn(move || saver(n))).collect();
                let done = savers.into_iter().map(|s| s.join().expect("no panic"));
                done.flatten().collect()
            });
            assert_eq!(winners, [fs::read_to_string(&to).expect("reads")]);
            fs::remove_file(&to).expect("removes");
        }
    }
}

/// Another session changes the file while `change` waits for the folder. It
/// must then find that out, not go by an earlier look.
fn loses_to_another_session(change: fn(&Library<Preset>, &Entry<Preset>) -> LibraryError) {
    let folder = Folder::new();
    let library = folder.library();
    library.save_new(&sound("Lead")).expect("saves");
    let old = only(&library);
    let other = lock(&folder.0.join("presets")).expect("free");
    assert!(other.is_some(), "a folder can be locked here");
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| change(&library, &old));
        std::thread::sleep(LOCK_WAIT * 5);
        assert!(!waiting.is_finished());
        folder.put("lead.ron", "theirs");
        drop(other);
        let done = waiting.join().expect("no panic");
        assert!(matches!(done, LibraryError::Changed), "{done}");
    });
    let kept = fs::read(folder.path("lead.ron")).expect("reads");
    assert_eq!(kept, b"theirs");
}

#[test]
fn a_change_waits_for_another_session_and_then_looks_again() {
    loses_to_another_session(|library, old| library.replace(old, &old.item).expect_err("changed"));
    loses_to_another_session(|library, old| library.rename(old, "Solo").expect_err("changed"));
    loses_to_another_session(|library, old| library.delete(old).expect_err("changed"));
}

#[test]
fn a_folder_that_stays_locked_is_an_error_and_nothing_changes() {
    let folder = Folder::new();
    let library = folder.library();
    library.save_new(&sound("Lead")).expect("saves");
    let _other = lock(&folder.0.join("presets")).expect("free");
    let e = library.save_new(&sound("Solo")).expect_err("locked");
    assert_eq!(e.to_string(), "another session is changing the folder");
    assert_eq!(folder.files(), ["lead.ron"]);
}

/// An item whose file loses something.
#[derive(Debug, Clone, PartialEq)]
struct Forgetful(u8);

impl Item for Forgetful {
    fn name(&self) -> &str {
        "x"
    }
    fn set_name(&mut self, _: String) {}
    fn normalized(self) -> Result<Self, String> {
        Ok(self)
    }
    fn to_text(&self) -> String {
        "text".to_string()
    }
    fn from_text(_: &str) -> Result<Self, Refusal> {
        Ok(Self(0))
    }
}

#[test]
fn what_would_load_as_something_else_is_not_written() {
    let folder = Folder::new();
    let library = Library::<Forgetful>::new(folder.0.join("presets"));
    library.save_new(&Forgetful(0)).expect("saves");
    let old = library.list().entries.remove(0);
    let unfit = |done| matches!(done, Err(LibraryError::Unfit(_)));
    assert!(unfit(library.save_new(&Forgetful(1)).map(|_| ())));
    assert!(unfit(library.replace(&old, &Forgetful(1))));
    assert_eq!(folder.files(), ["x.ron"]);
}

#[test]
fn a_chain_library_works_the_same() {
    let folder = Folder::new();
    let library = Library::<Chain>::new(folder.0.join("presets"));
    let board = Chain {
        name: "Board".to_string(),
        effects: sound("").effects,
    };
    library.save_new(&board).expect("saves");
    folder.put("new.ron", r#"(format: "synth-chain", version: 2)"#);
    folder.put("sound.ron", sound("Lead").to_ron());
    let listing = library.list();
    assert_eq!(listing.entries.len(), 1);
    assert_eq!(listing.entries[0].item, board);
    let refusals: Vec<_> = listing.unreadable.iter().map(|u| &u.refusal).collect();
    assert!(refusals[0].newer && !refusals[1].newer);
    assert!(refusals[1].why.starts_with("not an effect chain"));
    let empty = Chain {
        effects: Vec::new(),
        ..board
    };
    assert!(matches!(
        library.save_new(&empty),
        Err(LibraryError::Unfit(_))
    ));
}
