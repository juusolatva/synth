//! The M14 Done-when (PLAN.md section 9): a melody and a looped drum beat
//! played as MIDI bytes into a real engine become clips, come back off by
//! pass, survive save and reload and render and export to the same bits.

use std::path::Path;
use std::time::{Duration, Instant};

use engine::offline::{BitDepth, RenderOptions, render_project_to_wav};
use project::edit::Edit;
use project::model::{LoopRegion, Project};
use project::timing::Tick;

use super::kit_ops::choose;
use super::mixer_song::render_song;
use super::record::{Studio, notes};
use super::{cleanup, status, temp_path};
use crate::default_song;

const BAR: Tick = 3840;
const KICK: u8 = 36;
const SNARE: u8 = 38;
const HAT: u8 = 42;
/// Engine blocks and the UI's frames, between a key and its recorded tick.
const SLACK: Tick = 40;

/// The default track with no pattern, no clip and no loop.
fn blank() -> Project {
    let mut song = default_song();
    song.patterns.clear();
    song.tracks[0].clips.clear();
    song.loop_region = None;
    song
}

/// `(pitch, start, length, velocity)` of a note.
type Played = (u8, Tick, Tick, u8);

/// The notes of the take on track `track`, by start.
fn taken(song: &Project, track: usize) -> Vec<Played> {
    let mut all: Vec<_> = song.tracks[track]
        .clips
        .iter()
        .flat_map(|clip| {
            let pattern = song.patterns.iter().find(|p| p.id == clip.pattern);
            let notes = pattern.map(|p| p.notes.as_slice()).unwrap_or_default();
            notes
                .iter()
                .map(|n| (n.pitch, clip.start + n.start, n.length, n.velocity))
        })
        .collect();
    all.sort_by_key(|n| (n.1, n.0));
    all
}

/// Ticks may be off by the slack; pitch and velocity may not.
fn is_near(got: &Played, want: &Played) -> bool {
    let close = |a: Tick, b: Tick| (a - b).abs() <= SLACK;
    (got.0, got.3) == (want.0, want.3) && close(got.1, want.1) && close(got.2, want.2)
}

fn assert_taken(song: &Project, track: usize, want: &[Played]) {
    let got = taken(song, track);
    let near = got.len() == want.len() && got.iter().zip(want).all(|(g, w)| is_near(g, w));
    assert!(near, "{got:?} is not near {want:?}");
}

/// Two bars played on the first track with no loop, after a bar of count-in.
fn record_the_melody(s: &mut Studio) {
    s.press("r");
    assert_eq!(s.app().view().transport.count_in, Some(4));
    s.hit(60, 480, 960);
    s.velocity = 70;
    s.hit(64, 1920, 2880);
    s.velocity = 100;
    s.hit(67, BAR + 480, BAR + 1440);
    s.press("space");
    s.run(20);
    assert_eq!(status(s.app()), "Recorded 3 notes");
    assert_eq!(s.undo_len(), 1, "no loop, one pass");
}

/// Kick and snare the first time round a one-bar loop, hats the second.
fn record_the_beat(s: &mut Studio) {
    s.press("home");
    s.command("track");
    choose(s.app(), "Drum Kit");
    let region = Some(LoopRegion { start: 0, end: BAR });
    let looped = s.app().edit("Loop on", Edit::SetLoop { region }, None);
    assert!(looped);
    s.press("r");
    s.hit(KICK, 480, 600);
    s.hit(SNARE, 1920, 2040);
    s.hit(HAT, 960, 1080);
    s.hit(HAT, 2880, 3000);
    s.press("r");
    s.press("space");
    s.run(20);
    assert_eq!(status(s.app()), "Recorded 4 notes");
}

/// `u` takes a pass at a time, and the whole melody at once; `Ctrl-r` puts
/// all of it back.
fn undo_by_pass(s: &mut Studio) {
    let full = s.app().project.clone();
    let steps = s.undo_len();
    s.press("u");
    assert_eq!(status(s.app()), "Undo: Record Track 2");
    let first_pass = [(KICK, 480, 120, 100), (SNARE, 1920, 120, 100)];
    assert_taken(&s.app().project, 1, &first_pass);
    s.check_mirror();
    s.press("u");
    assert_eq!(status(s.app()), "Undo: Record Track 2");
    assert!(taken(&s.app().project, 1).is_empty());
    while s.undo_len() > 1 {
        s.press("u");
    }
    assert_eq!(taken(&s.app().project, 0).len(), 3);
    s.press("u");
    assert_eq!(status(s.app()), "Undo: Record Track 1");
    assert!(notes(s.app()).is_empty());
    s.check_mirror();
    for _ in 0..steps {
        s.press("ctrl-r");
    }
    assert_eq!(s.app().project.patterns, full.patterns);
    assert_eq!(s.app().project.tracks, full.tracks);
    s.check_mirror();
}

fn bits(samples: &[f32]) -> Vec<u32> {
    samples.iter().map(|x| x.to_bits()).collect()
}

/// `:export` writes what an offline render of the song writes, and leaves
/// nothing else behind.
fn export_it(s: &mut Studio, song_file: &Path) {
    let out = song_file.with_file_name("take.wav");
    s.command(&format!("export {}", out.display()));
    let start = Instant::now();
    while s.app().export_running() {
        assert!(start.elapsed() < Duration::from_secs(120), "no report");
        std::thread::sleep(Duration::from_millis(2));
        s.run(1);
    }
    assert!(status(s.app()).starts_with("Exported take.wav"));
    let written = std::fs::read(&out).unwrap();
    let options = RenderOptions {
        depth: BitDepth::I24,
        ..RenderOptions::default()
    };
    let other = song_file.with_file_name("offline.wav");
    render_project_to_wav(&s.app().project, &options, &other, None).unwrap();
    assert!(written == std::fs::read(&other).unwrap());
    let mut names: Vec<_> = std::fs::read_dir(song_file.parent().unwrap())
        .unwrap()
        .map(|e| e.unwrap().file_name().display().to_string())
        .collect();
    names.sort();
    assert_eq!(names, ["offline.wav", "song.song.ron", "take.wav"]);
}

#[test]
fn a_recorded_song_is_undone_by_pass_saved_reloaded_and_exported() {
    let mut s = Studio::with_defaults(blank());
    s.command("latency 0");
    record_the_melody(&mut s);
    record_the_beat(&mut s);
    let song = s.app().project.clone();
    let melody = [
        (60, 480, 480, 100),
        (64, 1920, 960, 70),
        (67, BAR + 480, 960, 100),
    ];
    assert_taken(&song, 0, &melody);
    let beat = [(KICK, 480), (HAT, 960), (SNARE, 1920), (HAT, 2880)];
    let beat = beat.map(|(pitch, start)| (pitch, start, 120, 100));
    assert_taken(&song, 1, &beat);
    s.check_mirror();
    undo_by_pass(&mut s);

    let path = temp_path("record-song");
    s.command(&format!("w {}", path.display()));
    assert!(!s.app().is_dirty());
    let played = render_song(&s.app().project);
    assert!(played.iter().any(|x| x.abs() > 0.01), "silent");
    let saved = s.app().project.clone();
    s.command("new!");
    s.command(&format!("e {}", path.display()));
    assert_eq!(s.app().project, saved);
    s.check_mirror();
    assert_eq!(bits(&render_song(&s.app().project)), bits(&played));
    export_it(&mut s, &path);
    cleanup(&path);
}
