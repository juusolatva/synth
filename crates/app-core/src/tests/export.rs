//! `:export` and `:export-cancel`: what is written where, what is refused and
//! what a running export does not get in the way of.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use engine::offline::{BitDepth, RenderOptions, render_project_to_wav};
use project::model::{EffectKind, InsertModel, Project, ReturnModel, StripModel};
use project::patch::SoundModel;

use super::{cleanup, note, one_bar_song, press, running, status, temp_path, type_command};
use crate::App;

/// A one-bar song with a note in it.
fn tune() -> Project {
    let mut song = one_bar_song();
    song.loop_region = None;
    song.patterns[0].notes.push(note(900, 0, 960, 60));
    song
}

/// The default song with a clip `bars` bars in: a render that long.
fn long_song(bars: i64) -> Project {
    let mut song = tune();
    song.tracks[0].clips[0].start = bars * 3840;
    song
}

/// A song file's app, its directory removed with it.
struct Desk {
    app: App,
    song: PathBuf,
}

impl Desk {
    fn new(name: &str, project: Project) -> Self {
        let song = temp_path(name);
        let mut app = App::with_project(project, Some(song.clone()));
        type_command(&mut app, "w");
        assert!(status(&app).starts_with("Saved"));
        Self { app, song }
    }

    /// A render that takes far longer than a test needs to act on it.
    fn busy(name: &str) -> Self {
        let mut desk = Self::new(name, long_song(400));
        desk.command("export 16");
        assert!(desk.app.export_running(), "{}", status(&desk.app));
        desk
    }

    fn file(&self, name: &str) -> PathBuf {
        self.song.with_file_name(name)
    }

    fn names(&self) -> Vec<String> {
        let dir = self.song.parent().unwrap();
        let mut names: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().display().to_string())
            .collect();
        names.sort();
        names
    }

    fn command(&mut self, text: &str) {
        type_command(&mut self.app, text);
    }

    /// Runs `text` and returns the status once no export runs.
    fn export(&mut self, text: &str) -> String {
        self.command(text);
        finish(&mut self.app)
    }
}

impl Drop for Desk {
    fn drop(&mut self) {
        self.app.join_export();
        cleanup(&self.song);
    }
}

/// Ticks until the export has reported, and returns the report.
fn finish(app: &mut App) -> String {
    let start = Instant::now();
    let mut now = 0;
    while app.export_running() {
        assert!(start.elapsed() < Duration::from_secs(120), "no report");
        std::thread::sleep(Duration::from_millis(2));
        now += 1;
        app.tick(now);
    }
    status(app)
}

/// The bytes the engine writes for `project` with `options`.
fn expected(desk: &Desk, project: &Project, options: &RenderOptions) -> Vec<u8> {
    let path = desk.file("expected.wav");
    render_project_to_wav(project, options, &path, None).unwrap();
    let bytes = std::fs::read(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    bytes
}

fn default_options() -> RenderOptions {
    RenderOptions {
        depth: BitDepth::I24,
        ..RenderOptions::default()
    }
}

#[test]
fn export_writes_the_song_as_a_wav_next_to_it_the_same_each_time() {
    let mut desk = Desk::new("export-default", tune());
    let report = desk.export("export");
    let out = desk.file("song.wav");
    assert!(report.starts_with("Exported song.wav (0:0"), "{report}");
    assert!(
        report.contains(", peak -") && report.ends_with(" dB)"),
        "{report}"
    );
    assert!(!desk.app.status_is_error());
    let first = std::fs::read(&out).unwrap();
    assert!(first == expected(&desk, &desk.app.project.clone(), &default_options()));
    desk.export("export!");
    assert!(first == std::fs::read(&out).unwrap(), "twice the same");
    assert_eq!(desk.names(), ["song.song.ron", "song.wav"]);
}

#[test]
fn a_song_with_a_crash_is_exported_as_the_engine_renders_it() {
    let mut song = tune();
    for patch in &mut song.patches {
        patch.model = SoundModel::Crash;
    }
    let mut desk = Desk::new("export-crash", song);
    let report = desk.export("export");
    assert!(report.contains(", peak -"), "{report}");
    let project = desk.app.project.clone();
    let out = std::fs::read(desk.file("song.wav")).unwrap();
    assert!(out == expected(&desk, &project, &default_options()));
}

#[test]
fn export_takes_the_range_depth_rate_and_path_it_is_given() {
    let mut song = tune();
    song.loop_region = Some(project::model::LoopRegion {
        start: 0,
        end: 3840,
    });
    let mut desk = Desk::new("export-options", song);
    let out = desk.file("my loop.wav");
    desk.export(&format!("export loop 16 44100 {}", out.display()));
    let options = RenderOptions {
        sample_rate: 44_100,
        range: engine::offline::RenderRange::Loop,
        depth: BitDepth::I16,
        ..RenderOptions::default()
    };
    let project = desk.app.project.clone();
    assert!(std::fs::read(&out).unwrap() == expected(&desk, &project, &options));
}

#[test]
fn an_existing_file_needs_a_bang_and_the_song_file_is_never_written() {
    let mut desk = Desk::new("export-overwrite", tune());
    let song = std::fs::read(&desk.song).unwrap();
    let old = desk.file("old.wav");
    std::fs::write(&old, b"old").unwrap();
    let link = desk.file("to-song.wav");
    std::os::unix::fs::symlink(&desk.song, &link).unwrap();
    let dangling = desk.file("dangling.wav");
    std::os::unix::fs::symlink(desk.file("gone"), &dangling).unwrap();
    for (command, why) in [
        (format!("export {}", old.display()), "File exists"),
        (format!("export {}", desk.song.display()), "song file"),
        (format!("export! {}", desk.song.display()), "song file"),
        (format!("export! {}", link.display()), "song file"),
        (format!("export! {}", dangling.display()), "dangling"),
        (
            format!("export {}", desk.file("a.flac").display()),
            "ending in .wav",
        ),
        // Not a rate, so it starts the path.
        ("export 96000 a".to_owned(), "ending in .wav"),
        ("export loop".to_owned(), "no loop region"),
        (format!("export! loop {}", old.display()), "no loop region"),
    ] {
        desk.app.project.loop_region = None;
        desk.command(&command);
        let said = status(&desk.app);
        assert!(said.contains(why), "{command}: {said}");
        assert!(desk.app.status_is_error(), "{command}");
        assert!(!desk.app.export_running(), "{command}");
    }
    assert_eq!(std::fs::read(&desk.song).unwrap(), song);
    assert_eq!(std::fs::read(&old).unwrap(), b"old");
    assert_eq!(
        desk.names(),
        ["dangling.wav", "old.wav", "song.song.ron", "to-song.wav"]
    );
    desk.export(&format!("export! {}", old.display()));
    assert!(std::fs::metadata(&old).unwrap().len() > 1000);
}

#[test]
fn a_relative_path_and_a_symlink_are_taken_as_a_save_takes_them() {
    let mut desk = Desk::new("export-relative", tune());
    let real = desk.file("real.wav");
    std::fs::write(&real, b"old").unwrap();
    let link = desk.file("link.wav");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    desk.export(&format!("export! {}", relative(&link).display()));
    assert!(std::fs::metadata(&real).unwrap().len() > 1000);
    assert!(std::fs::symlink_metadata(&link).unwrap().is_symlink());
    assert_eq!(desk.names(), ["link.wav", "real.wav", "song.song.ron"]);
}

/// `path` spelled from the working directory.
fn relative(path: &Path) -> PathBuf {
    let depth = std::env::current_dir().unwrap().components().count() - 1;
    let mut out: PathBuf = std::iter::repeat_n("..", depth).collect();
    out.push(path.strip_prefix("/").unwrap());
    out
}

#[test]
fn a_song_without_a_file_needs_a_path() {
    let mut app = App::new();
    type_command(&mut app, "export");
    assert_eq!(status(&app), "No file name (use :export PATH)");
    assert!(app.status_is_error() && !app.export_running());
    type_command(&mut app, "export-cancel");
    assert_eq!(status(&app), "No export is running");
}

#[test]
fn a_cancelled_export_leaves_the_old_file() {
    let mut desk = Desk::new("export-cancel", long_song(400));
    let out = desk.file("song.wav");
    std::fs::write(&out, b"old").unwrap();
    desk.command("export! 16");
    desk.command("export-cancel");
    assert_eq!(finish(&mut desk.app), "Export cancelled");
    assert!(!desk.app.status_is_error());
    assert_eq!(std::fs::read(&out).unwrap(), b"old");
    assert_eq!(desk.names(), ["song.song.ron", "song.wav"]);
}

#[test]
fn a_running_export_shows_its_progress_and_is_the_only_one() {
    let mut desk = Desk::busy("export-one");
    desk.app.tick(1);
    let view = desk.app.view();
    assert!(
        status(&desk.app).starts_with("Exporting "),
        "{}",
        status(&desk.app)
    );
    assert!(view.status.contains("| Exporting "), "{}", view.status);
    let start = Instant::now();
    while status(&desk.app) == "Exporting 0%" {
        assert!(start.elapsed() < Duration::from_secs(60), "no progress");
        std::thread::sleep(Duration::from_millis(2));
    }
    assert!(
        status(&desk.app).starts_with("Exporting "),
        "{}",
        status(&desk.app)
    );
    let second = desk.file("second.wav");
    desk.command(&format!("export {}", second.display()));
    assert!(status(&desk.app).contains("already running"));
    desk.command("export-cancel");
    finish(&mut desk.app);
    assert!(!second.exists());
}

#[test]
fn a_file_that_appears_while_exporting_is_kept_without_a_bang() {
    for (command, kept) in [("export 16", true), ("export! 16", false)] {
        let mut desk = Desk::new("export-appears", long_song(400));
        let out = desk.file("song.wav");
        desk.command(command);
        std::fs::write(&out, b"made meanwhile").unwrap();
        let report = finish(&mut desk.app);
        assert_eq!(desk.app.status_is_error(), kept, "{command}: {report}");
        assert_eq!(report.contains("appeared during the export"), kept);
        assert_eq!(std::fs::read(&out).unwrap() == b"made meanwhile", kept);
        assert_eq!(desk.names(), ["song.song.ron", "song.wav"]);
    }
}

#[test]
fn a_song_is_not_saved_where_a_running_export_will_go() {
    let mut desk = Desk::new("export-save-clash", long_song(400));
    let out = desk.file("take.wav");
    desk.command(&format!("export! 16 {}", out.display()));
    type_command(&mut desk.app, "bpm 100");
    for path in [out.clone(), relative(&out)] {
        for command in ["w", "w!"] {
            desk.command(&format!("{command} {}", path.display()));
            let said = status(&desk.app);
            assert!(said.starts_with("That file is being exported"), "{said}");
        }
    }
    assert!(desk.app.is_dirty() && !out.exists());
    let other = desk.file("other.song.ron");
    desk.command(&format!("w {}", other.display()));
    assert!(other.exists() && !desk.app.is_dirty());
    desk.command("export-cancel");
    finish(&mut desk.app);
    desk.command(&format!("w {}", out.display()));
    assert!(out.exists(), "{}", status(&desk.app));
}

#[test]
fn q_waits_for_an_export_and_a_forced_quit_cancels_it() {
    for quit in ["q!", "signal"] {
        let mut desk = Desk::busy(&format!("export-{quit}"));
        press(&mut desk.app, "q");
        assert!(!desk.app.should_quit());
        assert!(status(&desk.app).starts_with("Export running"));
        desk.command("wq");
        assert!(!desk.app.should_quit(), "saved, but still exporting");
        if quit == "signal" {
            desk.app.terminate();
        } else {
            desk.command(quit);
        }
        assert!(desk.app.should_quit(), "{quit}");
        assert!(desk.app.export_running(), "the frontend joins it");
        desk.app.join_export();
        assert_eq!(desk.names(), ["song.song.ron"], "{quit}");
    }
}

#[test]
fn editing_and_playing_while_exporting_do_not_reach_the_file() {
    let (mut app, mut engine) = running(tune());
    let song = temp_path("export-live");
    let out = song.with_file_name("live.wav");
    let before = app.project.clone();
    type_command(&mut app, "metronome on");
    type_command(&mut app, &format!("export {}", out.display()));
    press(&mut app, "space");
    press(&mut app, "ctrl-k");
    press(&mut app, "a");
    type_command(&mut app, "bpm 200");
    assert_ne!(app.project, before);
    super::render(&mut engine, 4800);
    let report = finish(&mut app);
    assert!(report.starts_with("Exported"), "{report}");
    let expected_path = song.with_file_name("expected.wav");
    render_project_to_wav(&before, &default_options(), &expected_path, None).unwrap();
    assert!(std::fs::read(out).unwrap() == std::fs::read(expected_path).unwrap());
    cleanup(&song);
}

#[test]
fn the_report_says_that_a_solo_is_on_and_that_the_tail_was_cut() {
    let mut song = tune();
    song.tracks[0].strip.solo = true;
    song.tracks[0].strip.inserts.push(InsertModel {
        kind: EffectKind::Delay,
        params: [("feedback".to_owned(), 0.98), ("time_ms".to_owned(), 400.0)].into(),
        ..InsertModel::default()
    });
    let mut desk = Desk::new("export-report", song);
    let report = desk.export("export");
    assert!(
        report.starts_with("Exported song.wav (solo on, tail cut at 10 s, 0:"),
        "{report}"
    );
}

#[test]
fn a_soloed_return_is_a_solo_too() {
    let mut song = tune();
    song.mixer.returns.push(ReturnModel {
        strip: StripModel {
            solo: true,
            ..StripModel::default()
        },
        ..ReturnModel::default()
    });
    let mut desk = Desk::new("export-return-solo", song);
    let report = desk.export("export");
    assert!(
        report.starts_with("Exported song.wav (solo on, "),
        "{report}"
    );
}
