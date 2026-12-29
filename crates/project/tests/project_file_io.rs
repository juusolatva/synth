//! Project file I/O details: saving next to symlinks, permissions and
//! temporary files, reading only sane files, and a header that spells the
//! outer struct name.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};

use project::{
    Project, ProjectError, load_project, project_from_ron, project_to_ron, resolve_save_target,
    save_project, save_project_new, save_project_resolved,
};

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("synth-project-io-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn titled(title: &str) -> Project {
    let mut p = Project::default();
    p.meta.title = title.into();
    p
}

#[test]
fn a_file_that_spells_the_outer_struct_name_loads() {
    let plain = project_to_ron(&titled("Named"));
    let named = plain.replacen('(', "ProjectFile(", 1);
    assert!(named.starts_with("ProjectFile("), "{named}");
    assert_eq!(project_from_ron(&named).unwrap().meta.title, "Named");
    assert_eq!(project_from_ron(&plain).unwrap().meta.title, "Named");
}

#[cfg(unix)]
#[test]
fn saving_through_a_symlink_keeps_the_link_and_the_permissions() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = temp_dir("symlink");
    let real = dir.join("real.song.ron");
    save_project(&real, &titled("First")).unwrap();
    std::fs::set_permissions(&real, std::fs::Permissions::from_mode(0o640)).unwrap();
    let link = dir.join("link.song.ron");
    symlink(&real, &link).unwrap();

    save_project(&link, &titled("Second")).unwrap();

    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(load_project(&real).unwrap().meta.title, "Second");
    let mode = std::fs::metadata(&real).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode, 0o640);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn saving_never_touches_an_unrelated_tmp_file_and_survives_long_names() {
    let dir = temp_dir("tmpname");
    let path = dir.join("a.song.ron");
    let bystander = dir.join("a.song.ron.tmp");
    std::fs::write(&bystander, "not ours").unwrap();
    save_project(&path, &titled("Mine")).unwrap();
    assert_eq!(std::fs::read_to_string(&bystander).unwrap(), "not ours");

    // A name of 253 bytes would overflow the 255 byte limit with a `.tmp` suffix.
    let long = dir.join("x".repeat(253));
    save_project(&long, &titled("Long")).unwrap();
    assert_eq!(load_project(&long).unwrap().meta.title, "Long");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn concurrent_saves_to_one_path_do_not_corrupt_it() {
    let dir = temp_dir("concurrent");
    let path = dir.join("a.song.ron");
    let threads: Vec<_> = (0..4)
        .map(|i| {
            let path = path.clone();
            std::thread::spawn(move || {
                for _ in 0..25 {
                    save_project(&path, &titled(&format!("writer {i}"))).unwrap();
                }
            })
        })
        .collect();
    for t in threads {
        t.join().unwrap();
    }
    assert!(
        load_project(&path)
            .unwrap()
            .meta
            .title
            .starts_with("writer ")
    );
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no tmp left");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// A file that appears between the two looks at the path is no symlink.
#[test]
fn a_file_created_while_its_path_is_resolved_is_no_dangling_symlink() {
    let dir = temp_dir("appearing");
    let path = dir.join("a.song.ron");
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        s.spawn(|| {
            while !stop.load(Ordering::Relaxed) {
                std::fs::write(&path, "").unwrap();
                std::fs::remove_file(&path).unwrap();
            }
        });
        let wrong = (0..50_000).find_map(|_| resolve_save_target(&path).err());
        stop.store(true, Ordering::Relaxed);
        assert!(wrong.is_none(), "{wrong:?}");
    });
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn load_refuses_devices_directories_and_huge_files() {
    let dir = temp_dir("load");
    let huge = dir.join("huge.song.ron");
    let f = std::fs::File::create(&huge).unwrap();
    f.set_len(project::file::MAX_PROJECT_FILE_BYTES + 1)
        .unwrap();
    for bad in [&huge, &dir, &PathBuf::from("/dev/zero")] {
        if bad.starts_with("/dev") && !bad.exists() {
            continue;
        }
        match load_project(bad) {
            Err(ProjectError::Io(e)) => {
                assert_eq!(e.kind(), std::io::ErrorKind::InvalidInput, "{bad:?}");
            }
            other => panic!("{bad:?}: expected Io(InvalidInput), got {other:?}"),
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn saving_a_project_larger_than_the_load_cap_fails_and_keeps_the_file() {
    let dir = temp_dir("oversize");
    let path = dir.join("big.song.ron");
    save_project(&path, &titled("Small")).unwrap();
    let before = std::fs::read(&path).unwrap();

    let huge = titled(&"x".repeat(project::MAX_PROJECT_FILE_BYTES as usize + 1));
    let err = save_project(&path, &huge).unwrap_err();

    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    assert_eq!(std::fs::read(&path).unwrap(), before, "file untouched");
    assert_eq!(load_project(&path).unwrap().meta.title, "Small");
    let leftovers = std::fs::read_dir(&dir).unwrap().count();
    assert_eq!(leftovers, 1, "no temporary file left behind");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn saving_through_a_dangling_symlink_is_an_error_and_keeps_the_link() {
    let dir = temp_dir("dangling");
    let link = dir.join("link.song.ron");
    let missing = dir.join("missing.song.ron");
    std::os::unix::fs::symlink(&missing, &link).unwrap();

    let err = save_project(&link, &titled("Lost")).unwrap_err();

    assert_eq!(err.kind(), std::io::ErrorKind::InvalidInput);
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(std::fs::read_link(&link).unwrap(), missing);
    assert!(!missing.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_save_of_a_new_file_keeps_one_that_appeared_meanwhile() {
    let dir = temp_dir("new");
    let target = resolve_save_target(&dir.join("a.song.ron")).unwrap();
    std::fs::write(&target, "someone's").unwrap();
    let err = save_project_new(&target, &titled("Mine")).unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read_to_string(&target).unwrap(), "someone's");
    std::fs::remove_file(&target).unwrap();
    save_project_new(&target, &titled("Mine")).unwrap();
    assert_eq!(load_project(&target).unwrap().meta.title, "Mine");
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1, "no tmp left");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[cfg(unix)]
#[test]
fn a_directory_link_that_changes_after_the_check_does_not_redirect_the_save() {
    use std::os::unix::fs::symlink;
    let dir = temp_dir("dirlink");
    let (first, second, link) = (dir.join("first"), dir.join("second"), dir.join("link"));
    std::fs::create_dir(&first).unwrap();
    std::fs::create_dir(&second).unwrap();
    std::fs::write(second.join("a.song.ron"), "someone's").unwrap();
    symlink(&first, &link).unwrap();
    let target = resolve_save_target(&link.join("a.song.ron")).unwrap();
    std::fs::remove_file(&link).unwrap();
    symlink(&second, &link).unwrap();

    save_project_resolved(&target, &titled("Mine")).unwrap();

    assert_eq!(
        load_project(&first.join("a.song.ron")).unwrap().meta.title,
        "Mine"
    );
    assert_eq!(
        std::fs::read_to_string(second.join("a.song.ron")).unwrap(),
        "someone's"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_new_name_that_is_no_file_name_is_refused() {
    let dir = temp_dir("slash");
    let path = PathBuf::from(format!("{}/new/", dir.display()));
    assert!(save_project(&path, &titled("Mine")).is_err());
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
    std::fs::remove_dir_all(&dir).unwrap();
}
