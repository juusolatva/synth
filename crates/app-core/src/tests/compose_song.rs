//! The M11 Done-when: a four-track, 16-bar song composed with key actions
//! only (PLAN.md section 9), saved, reloaded into a fresh app and compared:
//! equal projects, equal `(TrackId, Slot)` lists, equal compiled scores,
//! identical re-saved bytes and bit-identical offline renders.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use engine::offline::{RenderOptions, RenderRange, VecSink, render_project};
use project::compile::{Score, compile_all};
use project::file::{load_project, project_to_ron};
use project::history::{COALESCE_WINDOW_MS, HISTORY_LIMIT};
use project::ids::{ClipId, NoteId, PatchId, PatternId, Slot, TrackId};
use project::model::{Clip, InstrumentRef, LoopRegion, Note, Pattern, Project, Track};
use project::patch::{PatchSpec, presets};

use super::{press, temp_path, type_command};
use crate::{App, default_song};

/// Low, so the debug-build renders stay fast.
const SR: u32 = 22_050;
const BAR: i64 = 3840;
/// Between logical steps: longer than the undo coalescing window.
const STEP_GAP: Duration = Duration::from_millis(COALESCE_WINDOW_MS + 200);
/// Between presses of one held run (`key*N`): inside the window.
const HELD_GAP: Duration = Duration::from_millis(50);

/// What the project looks like after a step.
#[derive(Debug, Clone, Copy)]
enum Expect {
    /// No error, this many tracks, clips per track and notes per pattern.
    At(usize, &'static [usize], &'static [usize]),
    /// The status line shows an error (only the deliberate `Ctrl-s`).
    Error,
}

/// One key (`"T"`, `"ctrl-p"`), a held run (`"+*12"`: twelve presses 50 ms
/// apart) or a command (`":bpm 140"`; `@PATH` is the song file).
#[derive(Debug, Clone, Copy)]
struct Step {
    input: &'static str,
    expect: Expect,
}

/// A step expecting `tracks` tracks, `[clips per track]`, `[notes per pattern]`.
macro_rules! step {
    ($input:expr, $tracks:expr, [$($clips:expr),*], [$($notes:expr),*]) => {
        Step {
            input: $input,
            expect: Expect::At($tracks, &[$($clips),*], &[$($notes),*]),
        }
    };
}

/// A step expecting the status line to show an error.
macro_rules! step_error {
    ($input:expr) => {
        Step {
            input: $input,
            expect: Expect::Error,
        }
    };
}

impl Step {
    /// Needs a file name: skipped by the flow test that has none.
    fn writes_file(&self) -> bool {
        matches!(self.expect, Expect::Error) || self.input.starts_with(":w")
    }
}

/// Track 1 (bass) is the default track, edited in place and stretched to 16
/// bars with `+`. Tracks 2-4 each get `T` (new track), `N` (new 4-bar
/// pattern and clip), `i` (open it), notes at snap 1/8, a patch from the
/// picker and `d` x3 to tile the clip to bar 16. Track 2 also yanks a bar
/// and pastes it once. Then: split a clip, mute and unmute it, loop bars
/// 1-17, `:bpm 140`, a `Ctrl-s` without a file name (the one error) and `:w`.
const SCRIPT: &[Step] = &[
    step!("2", 1, [1], [0]),
    step!(".*2", 1, [1], [0]),
    step!("J", 1, [1], [0]),
    step!("enter", 1, [1], [1]),
    step!("l*2", 1, [1], [1]),
    step!("enter", 1, [1], [2]),
    step!("]", 1, [1], [2]),
    step!(">", 1, [1], [2]),
    step!("1", 1, [1], [2]),
    step!("+*12", 1, [1], [2]),
    step!("T", 2, [1, 0], [2]),
    step!("N", 2, [1, 1], [2, 0]),
    step!("i", 2, [1, 1], [2, 0]),
    step!("enter", 2, [1, 1], [2, 1]),
    step!("l*2", 2, [1, 1], [2, 1]),
    step!("enter", 2, [1, 1], [2, 2]),
    step!("[", 2, [1, 1], [2, 2]),
    step!("h*2", 2, [1, 1], [2, 2]),
    step!("v", 2, [1, 1], [2, 2]),
    step!("L", 2, [1, 1], [2, 2]),
    step!("y", 2, [1, 1], [2, 2]),
    step!("esc", 2, [1, 1], [2, 2]),
    step!("ctrl-p", 2, [1, 1], [2, 4]),
    step!("p", 2, [1, 1], [2, 4]),
    step!("j", 2, [1, 1], [2, 4]),
    step!("enter", 2, [1, 1], [2, 4]),
    step!("1", 2, [1, 1], [2, 4]),
    step!("d*3", 2, [1, 4], [2, 4]),
    step!("H*12", 2, [1, 4], [2, 4]),
    step!("T", 3, [1, 4, 0], [2, 4]),
    step!("N", 3, [1, 4, 1], [2, 4, 0]),
    step!("i", 3, [1, 4, 1], [2, 4, 0]),
    step!("enter", 3, [1, 4, 1], [2, 4, 1]),
    step!("l*2", 3, [1, 4, 1], [2, 4, 1]),
    step!("enter", 3, [1, 4, 1], [2, 4, 2]),
    step!("p", 3, [1, 4, 1], [2, 4, 2]),
    step!("j*2", 3, [1, 4, 1], [2, 4, 2]),
    step!("enter", 3, [1, 4, 1], [2, 4, 2]),
    step!("1", 3, [1, 4, 1], [2, 4, 2]),
    step!("d*3", 3, [1, 4, 4], [2, 4, 2]),
    step!("H*12", 3, [1, 4, 4], [2, 4, 2]),
    step!("T", 4, [1, 4, 4, 0], [2, 4, 2]),
    step!("N", 4, [1, 4, 4, 1], [2, 4, 2, 0]),
    step!("i", 4, [1, 4, 4, 1], [2, 4, 2, 0]),
    step!("J*2", 4, [1, 4, 4, 1], [2, 4, 2, 0]),
    step!("enter", 4, [1, 4, 4, 1], [2, 4, 2, 1]),
    step!("p", 4, [1, 4, 4, 1], [2, 4, 2, 1]),
    step!("j*3", 4, [1, 4, 4, 1], [2, 4, 2, 1]),
    step!("enter", 4, [1, 4, 4, 1], [2, 4, 2, 1]),
    step!("1", 4, [1, 4, 4, 1], [2, 4, 2, 1]),
    step!("d*3", 4, [1, 4, 4, 4], [2, 4, 2, 1]),
    step!("H*12", 4, [1, 4, 4, 4], [2, 4, 2, 1]),
    step!("L*5", 4, [1, 4, 4, 4], [2, 4, 2, 1]),
    step!("S", 4, [1, 4, 4, 5], [2, 4, 2, 1]),
    step!("m", 4, [1, 4, 4, 5], [2, 4, 2, 1]),
    step!("m", 4, [1, 4, 4, 5], [2, 4, 2, 1]),
    step!("H*5", 4, [1, 4, 4, 5], [2, 4, 2, 1]),
    step!("[", 4, [1, 4, 4, 5], [2, 4, 2, 1]),
    step!("L*16", 4, [1, 4, 4, 5], [2, 4, 2, 1]),
    step!("]", 4, [1, 4, 4, 5], [2, 4, 2, 1]),
    step!(":bpm 140", 4, [1, 4, 4, 5], [2, 4, 2, 1]),
    step_error!("ctrl-s"),
    step!(":w @PATH", 4, [1, 4, 4, 5], [2, 4, 2, 1]),
];

/// Two new tracks, the middle one deleted, a new track in the freed slot:
/// the tracks' order and slots differ after a reload.
const REORDER: &[Step] = &[
    step!("1", 1, [1], [0]),
    step!("T", 2, [1, 0], [0]),
    step!("T", 3, [1, 0, 0], [0]),
    step!("k", 3, [1, 0, 0], [0]),
    step!(":deltrack", 2, [1, 0], [0]),
    step!("T", 3, [1, 0, 0], [0]),
    step!("N", 3, [1, 0, 1], [0, 0]),
    step!("i", 3, [1, 0, 1], [0, 0]),
    step!("enter", 3, [1, 0, 1], [0, 1]),
    step!("1", 3, [1, 0, 1], [0, 1]),
    step!("k", 3, [1, 0, 1], [0, 1]),
    step!("N", 3, [1, 1, 1], [0, 1, 0]),
    step!("i", 3, [1, 1, 1], [0, 1, 0]),
    step!("J", 3, [1, 1, 1], [0, 1, 0]),
    step!("enter", 3, [1, 1, 1], [0, 1, 1]),
    step!("1", 3, [1, 1, 1], [0, 1, 1]),
    step!("k", 3, [1, 1, 1], [0, 1, 1]),
    step!("i", 3, [1, 1, 1], [0, 1, 1]),
    step!("enter", 3, [1, 1, 1], [1, 1, 1]),
    step!("1", 3, [1, 1, 1], [1, 1, 1]),
    step!(":w @PATH", 3, [1, 1, 1], [1, 1, 1]),
];

/// A short single-track run for the undo walk.
const SHORT: &[Step] = &[
    step!("1", 1, [1], [0]),
    step!("T", 2, [1, 0], [0]),
    step!("N", 2, [1, 1], [0, 0]),
    step!("i", 2, [1, 1], [0, 0]),
    step!("enter", 2, [1, 1], [0, 1]),
    step!("l*2", 2, [1, 1], [0, 1]),
    step!("enter", 2, [1, 1], [0, 2]),
    step!("]", 2, [1, 1], [0, 2]),
    step!("p", 2, [1, 1], [0, 2]),
    step!("j", 2, [1, 1], [0, 2]),
    step!("enter", 2, [1, 1], [0, 2]),
    step!("1", 2, [1, 1], [0, 2]),
    step!("d*3", 2, [1, 4], [0, 2]),
];
/// Undo steps of [`SHORT`]: `T`, `N`, two notes, `]`, the patch, three `d`.
const SHORT_UNDO_STEPS: usize = 9;

/// A key, a held run or a command, run on an app with a clock.
struct Session {
    app: App,
    clock: u64,
    path: PathBuf,
}

impl Session {
    fn new(app: App, path: PathBuf) -> Self {
        Self {
            app,
            clock: 0,
            path,
        }
    }

    fn advance(&mut self, gap: Duration) {
        self.clock += u64::try_from(gap.as_millis()).expect("a short gap");
        self.app.set_now_ms(self.clock);
    }

    fn run(&mut self, step: &Step) {
        let input = step
            .input
            .replace("@PATH", &self.path.display().to_string());
        if let Some(command) = input.strip_prefix(':') {
            type_command(&mut self.app, command);
        } else {
            let (key, count) = input.split_once('*').map_or((input.as_str(), 1), |(k, n)| {
                (k, n.parse().expect("a repeat count"))
            });
            for _ in 0..count {
                press(&mut self.app, key);
                self.advance(HELD_GAP);
            }
        }
        self.advance(STEP_GAP);
        self.check(step);
    }

    fn check(&self, step: &Step) {
        let (app, input) = (&self.app, step.input);
        let status = app.view().status_message;
        match step.expect {
            Expect::Error => assert!(app.status_is_error(), "{input}: expected an error"),
            Expect::At(tracks, clips, notes) => {
                assert!(!app.status_is_error(), "{input}: error {status:?}");
                let p = &app.project;
                assert_eq!(p.tracks.len(), tracks, "{input}: tracks");
                let clip_counts: Vec<usize> = p.tracks.iter().map(|t| t.clips.len()).collect();
                assert_eq!(clip_counts, clips, "{input}: clips per track");
                let note_counts: Vec<usize> = p.patterns.iter().map(|q| q.notes.len()).collect();
                assert_eq!(note_counts, notes, "{input}: notes per pattern");
            }
        }
    }

    fn run_all(&mut self, steps: &[Step]) {
        steps.iter().for_each(|step| self.run(step));
    }
}

/// A note: start and length in ticks, pitch, velocity.
macro_rules! note {
    ($start:expr, $length:expr, $pitch:expr, $velocity:expr) => {
        Note {
            id: NoteId(0),
            start: $start,
            length: $length,
            pitch: $pitch,
            velocity: $velocity,
        }
    };
}

/// A clip of `pattern` over bars `[start, start + length)`, played from bar `offset`.
macro_rules! clip {
    ($pattern:expr, $start:expr, $length:expr, $offset:expr) => {
        Clip {
            id: ClipId(0),
            pattern: $pattern,
            start: $start * BAR,
            length: $length * BAR,
            offset: $offset * BAR,
            muted: false,
        }
    };
}

fn pattern(id: PatternId, notes: Vec<Note>) -> Pattern {
    Pattern {
        id,
        name: format!("Pattern {}", id.0 / 3 + 1),
        length: 4 * BAR,
        swing: 0.0,
        notes,
    }
}

/// A new track as `T` makes it: its patch (id `first`, a copy of `preset`),
/// then the track (id `first + 1`) and the pattern `first + 2`.
fn song_track(first: PatchId, preset: &PatchSpec, clips: Vec<Clip>) -> (PatchSpec, Track) {
    let patch = PatchSpec {
        id: first,
        ..preset.clone()
    };
    let n = (first.0 + 1) / 3 + 1;
    let track = Track {
        id: TrackId(first.0 + 1),
        name: format!("Track {n}"),
        color: u8::try_from(n - 1).unwrap(),
        instrument: InstrumentRef::Synth(patch.id),
        clips,
        ..Track::default()
    };
    (patch, track)
}

/// The song the script must have made, from constructors.
fn expected_song() -> Project {
    let mut p = default_song();
    p.patterns[0].notes = vec![note!(0, 480, 48, 100), note!(960, 960, 48, 108)];
    p.tracks[0].clips = vec![clip!(PatternId(1), 0, 16, 0)];
    let mut lead = vec![note!(0, 480, 60, 100), note!(960, 480, 60, 92)];
    lead.extend([note!(BAR, 480, 60, 100), note!(BAR + 960, 480, 60, 92)]);
    let pad = vec![note!(0, 480, 60, 100), note!(960, 480, 60, 100)];
    let tiles = |id: PatternId| (0..4).map(|i| clip!(id, 4 * i, 4, 0)).collect::<Vec<_>>();
    let at = PatternId(10);
    let split = vec![
        clip!(at, 0, 4, 0),
        clip!(at, 4, 1, 0),
        clip!(at, 5, 3, 1),
        clip!(at, 8, 4, 0),
        clip!(at, 12, 4, 0),
    ];
    let bass = vec![note!(0, 480, 36, 100)];
    let presets = presets::factory();
    let rows = [
        (
            PatchId(2),
            &presets[0],
            pattern(PatternId(4), lead),
            tiles(PatternId(4)),
        ),
        (
            PatchId(5),
            &presets[1],
            pattern(PatternId(7), pad),
            tiles(PatternId(7)),
        ),
        (PatchId(8), &presets[2], pattern(at, bass), split),
    ];
    for (first, preset, pattern, clips) in rows {
        let (patch, track) = song_track(first, preset, clips);
        p.patches.push(patch);
        p.patterns.push(pattern);
        p.tracks.push(track);
    }
    p.loop_region = Some(LoopRegion {
        start: 0,
        end: 16 * BAR,
    });
    p.timing.tempo[0].bpm = 140.0;
    p
}

fn same_score(a: &Score, b: &Score) -> bool {
    a.tracks == b.tracks
        && a.tempo == b.tempo
        && a.loop_region == b.loop_region
        && a.song_end == b.song_end
}

fn slots(p: &Project) -> Vec<(TrackId, Slot)> {
    p.tracks.iter().map(|t| (t.id, t.slot)).collect()
}

fn render(p: &Project, range: RenderRange) -> Vec<f32> {
    let options = RenderOptions {
        sample_rate: SR,
        range,
        ..RenderOptions::default()
    };
    let mut sink = VecSink::default();
    render_project(p, &options, &mut sink, None).expect("render");
    sink.samples
}

fn peak(samples: &[f32]) -> f32 {
    samples.iter().fold(0.0, |m, s| s.abs().max(m))
}

fn cleanup(path: &Path) {
    std::fs::remove_dir_all(path.parent().unwrap()).unwrap();
}

/// A recording app loads `path` with `:e`.
fn reload(path: &Path) -> App {
    let mut fresh = App::recording(default_song());
    type_command(&mut fresh, &format!("e {}", path.display()));
    assert!(
        !fresh.status_is_error(),
        "{:?}",
        fresh.view().status_message
    );
    fresh
}

#[test]
fn compose_16_bar_four_track_song_save_reload_identical() {
    let started = Instant::now();
    let path = temp_path("compose");
    let mut s = Session::new(App::mirrored(default_song()), path.clone());
    s.run_all(SCRIPT);
    let app = &s.app;

    // What was composed.
    assert_eq!(app.project, expected_song());
    let ends: Vec<i64> = app
        .project
        .tracks
        .iter()
        .map(|t| {
            let c = t.clips.last().unwrap();
            c.start + c.length
        })
        .collect();
    assert_eq!(ends, [16 * BAR; 4]);
    let patches: Vec<&str> = app
        .project
        .patches
        .iter()
        .map(|p| p.name.as_str())
        .collect();
    assert_eq!(patches, ["Init", "Sub Pluck Bass", "Saw Lead", "Warm Pad"]);
    assert_eq!(compile_all(&app.project, SR).song_end, 16 * BAR);
    assert!(app.view().status_message.unwrap().starts_with("Saved"));
    assert!(!app.is_dirty());

    // The same song from a fresh app.
    let fresh = reload(&path);
    assert_eq!(fresh.project, app.project);
    assert_eq!(slots(&fresh.project), slots(&app.project));
    assert!(same_score(
        &compile_all(&fresh.project, SR),
        &compile_all(&app.project, SR)
    ));
    let saved = std::fs::read_to_string(&path).unwrap();
    assert_eq!(project_to_ron(&fresh.project), saved);
    assert!(!fresh.is_dirty());
    assert!(!fresh.history.can_undo());
    let again = temp_path("compose-again");
    let mut fresh = fresh;
    type_command(&mut fresh, &format!("w {}", again.display()));
    assert_eq!(std::fs::read_to_string(&again).unwrap(), saved);

    // The same sound, bit for bit.
    let (a, b) = (
        render(&app.project, RenderRange::Song),
        render(&fresh.project, RenderRange::Song),
    );
    assert!(peak(&a) > 0.01, "the song is audible");
    assert!(
        a.iter()
            .map(|x| x.to_bits())
            .eq(b.iter().map(|x| x.to_bits()))
    );
    assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
    cleanup(&path);
    cleanup(&again);
}

#[test]
fn compose_flow_makes_no_invalid_edits() {
    let mut s = Session::new(App::mirrored(default_song()), PathBuf::new());
    for step in SCRIPT.iter().filter(|step| !step.writes_file()) {
        s.run(step);
    }
    assert_eq!(s.app.project.tracks.len(), 4);
    assert!(s.app.is_dirty());
}

#[test]
fn compose_script_undoes_to_default_song() {
    let mut s = Session::new(App::recording(default_song()), PathBuf::new());
    s.run_all(SHORT);
    let steps = s.app.history.undo_len();
    assert!(steps < HISTORY_LIMIT, "the walk would lose steps");
    assert_eq!(steps, SHORT_UNDO_STEPS);
    for _ in 0..steps {
        press(&mut s.app, "u");
    }
    assert!(!s.app.history.can_undo());
    assert_eq!(s.app.project, default_song());
}

/// The compiled events of each track, in track order (not slot order).
fn events_by_track(p: &Project) -> Vec<Vec<(i64, u8, u8, u32)>> {
    let score = compile_all(p, SR);
    p.tracks
        .iter()
        .map(|t| {
            let track = score.tracks[usize::from(t.slot.0)].as_ref();
            let events = track.map(|t| t.events.to_vec()).unwrap_or_default();
            events
                .iter()
                .map(|e| (e.tick, e.pitch, e.velocity, e.len_ticks))
                .collect()
        })
        .collect()
}

#[test]
fn compose_with_deltrack_and_reorder_round_trips() {
    let path = temp_path("reorder");
    let mut s = Session::new(App::mirrored(default_song()), path.clone());
    s.run_all(REORDER);
    let app = &s.app;
    let before: Vec<u8> = app.project.tracks.iter().map(|t| t.slot.0).collect();
    assert_eq!(before, [0, 2, 1], "the new track took the freed slot");

    let fresh = reload(&path);
    assert_eq!(fresh.project, app.project);
    let after: Vec<u8> = fresh.project.tracks.iter().map(|t| t.slot.0).collect();
    assert_eq!(after, [0, 1, 2], "slots equal indices after a load");
    assert_eq!(
        events_by_track(&fresh.project),
        events_by_track(&app.project)
    );
    assert_eq!(
        project_to_ron(&fresh.project),
        std::fs::read_to_string(&path).unwrap()
    );
    assert_eq!(load_project(&path).unwrap(), app.project);

    // Slot order changes the mixer's summing order: equal up to rounding.
    let (a, b) = (
        render(&app.project, RenderRange::Song),
        render(&fresh.project, RenderRange::Song),
    );
    assert!(peak(&a) > 0.01);
    assert_eq!(a.len(), b.len());
    assert!(a.iter().zip(&b).all(|(x, y)| (x - y).abs() <= 1e-5));
    cleanup(&path);
}
