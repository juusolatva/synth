//! Recording: raw MIDI bytes and piano keys through a real engine into clips,
//! undo by pass, and everything that ends a take.

use engine::{Event, StreamErrorCode};
use project::edit::Edit;
use project::model::{LoopRegion, Project};
use project::timing::Tick;

use super::fake_backend::Rig;
use super::midi::Inputs;
use super::mirror::compare;
use super::piano::key;
use super::{cleanup, one_bar_song, press, status, temp_path, type_command};
use crate::{App, Button, KeyPhase, Modifiers, Pointer, PointerKind, Screen, default_song};

const BAR: Tick = 3840;
/// How far a recorded tick may be from where the key was played: engine
/// blocks and the UI's frames.
const SLACK: Tick = 40;

/// An app on a real engine with a MIDI keyboard.
pub(super) struct Studio {
    pub(super) rig: Rig,
    pub(super) midi: Inputs,
    /// Of the keys played from now on.
    pub(super) velocity: u8,
}

impl Studio {
    /// With no count-in and no latency, so that ticks are easy to name.
    fn new(song: Project) -> Self {
        let mut studio = Self::with_defaults(song);
        studio.command("countin 0");
        studio.command("latency 0");
        studio
    }

    pub(super) fn with_defaults(song: Project) -> Self {
        let mut studio = Self {
            rig: Rig::start(song, []),
            midi: Inputs::default(),
            velocity: 100,
        };
        studio.run(10);
        studio
    }

    pub(super) fn run(&mut self, ms: u64) {
        for _ in 0..ms {
            self.rig.step();
            self.rig.app.supervise_midi(&mut self.midi);
        }
    }

    pub(super) fn app(&mut self) -> &mut App {
        &mut self.rig.app
    }

    pub(super) fn press(&mut self, chord: &str) {
        press(&mut self.rig.app, chord);
        self.run(5);
    }

    pub(super) fn command(&mut self, text: &str) {
        type_command(&mut self.rig.app, text);
        self.run(5);
    }

    fn playhead(&self) -> Tick {
        self.rig.shared().playhead_ticks()
    }

    /// Runs until the playhead is at `tick` (in this pass or the next).
    pub(super) fn play_to(&mut self, tick: Tick) {
        for _ in 0..10_000 {
            let now = self.playhead();
            if self.rig.shared().count_in_ticks() == 0 && (tick..tick + SLACK).contains(&now) {
                return;
            }
            self.run(1);
        }
        panic!("the playhead never reached {tick}");
    }

    pub(super) fn down(&mut self, pitch: u8) {
        self.midi.router.feed(&[0x90, pitch, self.velocity]);
        self.run(1);
    }

    fn up(&mut self, pitch: u8) {
        self.midi.router.feed(&[0x80, pitch, 0]);
        self.run(1);
    }

    /// Plays `pitch` from `from` to `to`.
    pub(super) fn hit(&mut self, pitch: u8, from: Tick, to: Tick) {
        self.play_to(from);
        self.down(pitch);
        self.play_to(to);
        self.up(pitch);
    }

    pub(super) fn undo_len(&self) -> usize {
        self.rig.app.history.undo_len()
    }

    /// The engine has what a fresh build of the project has.
    pub(super) fn check_mirror(&mut self) {
        self.run(20);
        let engine = self.rig.fake.engine.as_ref().unwrap();
        compare(&self.rig.app, engine);
    }
}

/// One empty bar, looped.
pub(super) fn empty_loop() -> Project {
    let mut p = one_bar_song();
    p.patterns[0].notes.clear();
    p
}

/// A track with nothing on it, and no loop.
fn blank() -> Project {
    let mut p = default_song();
    p.patterns.clear();
    p.tracks[0].clips.clear();
    p.loop_region = None;
    p
}

/// `(pitch, start, length)` of every note of the song, by start.
pub(super) fn notes(app: &App) -> Vec<(u8, Tick, Tick)> {
    let all = app.project.patterns.iter().flat_map(|p| &p.notes);
    let mut notes: Vec<_> = all.map(|n| (n.pitch, n.start, n.length)).collect();
    notes.sort_by_key(|n| (n.1, n.0));
    notes
}

fn pitches(app: &App) -> Vec<u8> {
    notes(app).iter().map(|n| n.0).collect()
}

fn near(got: Tick, want: Tick) {
    assert!((got - want).abs() <= SLACK, "{got} is not near {want}");
}

#[test]
fn a_looped_take_records_each_pass_as_one_undo_step() {
    let mut s = Studio::new(empty_loop());
    let before = s.rig.app.project.clone();
    s.press("r");
    assert!(s.rig.app.view().transport.recording);
    s.hit(60, 480, 960);
    s.hit(64, 1920, 2400);
    s.run(5);
    assert_eq!(pitches(s.app()), [60, 64], "written once passed");
    let note = notes(s.app())[0];
    near(note.1, 480);
    near(note.2, 480);
    s.hit(67, 960, 1440);
    s.run(5);
    assert_eq!(pitches(s.app()), [60, 67, 64], "a second pass overdubs");
    s.press("r");
    assert!(!s.rig.app.view().transport.recording);
    assert!(s.rig.app.playing, "punched out, still playing");
    assert_eq!(status(&s.rig.app), "Recorded 3 notes");
    assert_eq!(s.undo_len(), 2);
    s.check_mirror();
    s.press("u");
    assert_eq!(status(&s.rig.app), "Undo: Record Track 1");
    assert_eq!(pitches(s.app()), [60, 64]);
    s.press("u");
    assert_eq!(s.rig.app.project.patterns, before.patterns);
    assert_eq!(s.undo_len(), 0);
    s.check_mirror();
}

#[test]
fn a_note_is_heard_on_the_next_pass_and_not_before() {
    let mut s = Studio::new(empty_loop());
    s.press("r");
    s.play_to(480);
    s.down(60);
    s.play_to(720);
    s.up(60);
    s.run(5);
    assert_eq!(pitches(s.app()), [60]);
    // A note ahead of the playhead waits for it: here one that the latency
    // moves back is written at once, one at the loop start of the next pass
    // only once that pass has begun.
    s.play_to(3780);
    s.down(72);
    s.play_to(3830);
    s.up(72);
    assert_eq!(pitches(s.app()), [60], "it belongs to the next pass");
    s.play_to(960);
    assert_eq!(pitches(s.app()), [72, 60]);
    assert_eq!(notes(s.app())[0].1, 0, "an early downbeat");
}

#[test]
fn a_take_on_an_empty_track_makes_a_clip_after_the_count_in() {
    let mut s = Studio::with_defaults(blank());
    s.command("latency 0");
    s.press("r");
    assert_eq!(s.rig.app.view().transport.count_in, Some(4));
    assert!(s.rig.shared().is_playing());
    s.run(1100);
    assert_eq!(s.rig.app.view().transport.count_in, Some(2));
    assert!(s.rig.app.view().transport.recording);
    // Just before the downbeat: it counts as the first tick.
    s.rig
        .run_until(2000, |r| (1..200).contains(&r.shared().count_in_ticks()));
    s.down(60);
    s.play_to(480);
    s.up(60);
    s.hit(62, 4320, 4800);
    s.press("space");
    s.run(20);
    assert!(!s.rig.app.playing);
    assert!(!s.rig.app.view().transport.recording);
    assert_eq!(status(&s.rig.app), "Recorded 2 notes");
    let project = &s.rig.app.project;
    assert_eq!(project.patterns.len(), 1);
    assert_eq!(project.patterns[0].name, "Take 1");
    assert_eq!(project.patterns[0].length, 2 * BAR, "grown over the take");
    let notes = notes(&s.rig.app);
    assert_eq!(notes[0].1, 0);
    near(notes[1].1, 4320);
    s.check_mirror();
    assert_eq!(s.undo_len(), 1, "no loop, one pass");
    s.press("u");
    assert!(s.rig.app.project.patterns.is_empty());
    assert!(s.rig.app.project.tracks[0].clips.is_empty());
}

#[test]
fn an_undo_during_a_take_removes_what_was_written_and_the_take_goes_on() {
    let mut s = Studio::new(empty_loop());
    s.press("r");
    s.hit(60, 480, 720);
    s.run(5);
    s.press("u");
    assert!(notes(s.app()).is_empty());
    assert!(s.rig.app.view().transport.recording);
    s.hit(64, 1920, 2160);
    s.run(5);
    s.hit(67, 2880, 3120);
    s.press("r");
    s.run(10);
    assert_eq!(pitches(s.app()), [64, 67]);
    s.check_mirror();
    assert_eq!(s.undo_len(), 1, "the rest of the pass is one step");
    s.press("u");
    assert!(notes(s.app()).is_empty());
}

#[test]
fn two_takes_are_two_undo_steps() {
    let mut s = Studio::new(empty_loop());
    for (pitch, at) in [(60, 480), (64, 1920)] {
        s.press("r");
        s.hit(pitch, at, at + 240);
        s.press("r");
        s.run(10);
    }
    assert_eq!(s.undo_len(), 2);
    s.press("u");
    assert_eq!(pitches(s.app()), [60]);
}

#[test]
fn r_right_after_a_punch_out_starts_a_new_take() {
    let mut s = Studio::new(empty_loop());
    s.press("r");
    s.hit(60, 480, 720);
    // No frame in between.
    press(s.app(), "r");
    press(s.app(), "r");
    s.run(10);
    assert!(s.rig.app.view().transport.recording);
    s.hit(64, 1920, 2160);
    s.run(10);
    s.press("r");
    s.run(10);
    assert_eq!(pitches(s.app()), [60, 64]);
    assert_eq!(s.undo_len(), 2);
}

#[test]
fn punch_out_and_stop_end_a_held_note_there() {
    for stop in ["r", "space"] {
        let mut s = Studio::new(empty_loop());
        s.press("r");
        s.play_to(480);
        s.down(60);
        s.play_to(1440);
        press(s.app(), stop);
        s.run(20);
        let notes = notes(&s.rig.app);
        assert_eq!(notes.len(), 1, "{stop}");
        near(notes[0].2, 960);
        assert_eq!(status(&s.rig.app), "Recorded 1 note", "{stop}");
        // The key that comes up later is nobody's note.
        s.run(500);
        s.up(60);
        s.run(10);
        assert_eq!(s.rig.app.project.patterns[0].notes.len(), 1);
    }
}

#[test]
fn the_piano_records_with_releases_and_by_its_gate() {
    for releases in [true, false] {
        let mut s = Studio::new(empty_loop());
        s.app().set_key_releases(releases);
        s.press("ctrl-k");
        s.press("r");
        assert_eq!(status(&s.rig.app), "Recording");
        s.play_to(480);
        key(s.app(), 'a', KeyPhase::Press);
        s.play_to(1440);
        key(s.app(), 'a', KeyPhase::Release);
        s.play_to(3000);
        s.press("r");
        s.run(10);
        let notes = notes(&s.rig.app);
        assert_eq!(notes.len(), 1, "{releases}");
        assert_eq!(notes[0].0, 60);
        near(notes[0].1, 480);
        // Without releases the note is one snap long.
        near(notes[0].2, if releases { 960 } else { 240 });
    }
}

#[test]
fn the_keys_stay_on_the_recorded_track() {
    let mut s = Studio::new(empty_loop());
    s.command("track");
    s.press("1");
    s.press("up");
    let slot = s.rig.app.edited_track().unwrap().slot.0;
    s.press("r");
    s.press("down");
    assert_ne!(s.rig.app.edited_track().unwrap().slot.0, slot);
    s.hit(60, 480, 720);
    s.app().set_key_releases(true);
    s.press("ctrl-k");
    s.play_to(960);
    key(s.app(), 'd', KeyPhase::Press);
    s.play_to(1200);
    key(s.app(), 'd', KeyPhase::Release);
    s.press("r");
    s.run(10);
    let clip = &s.rig.app.project.tracks[0].clips[0];
    let pattern = s.rig.app.project.patterns.iter();
    let recorded = pattern.clone().find(|p| p.id == clip.pattern).unwrap();
    assert_eq!(recorded.notes.len(), 2);
}

#[test]
fn a_key_only_drum_track_counts_what_its_kit_has_no_pad_for() {
    let mut s = Studio::new(empty_loop());
    s.press("3");
    s.press("p");
    for _ in 0..40 {
        s.press("j");
    }
    s.press("enter");
    s.press("r");
    s.hit(36, 480, 600);
    s.hit(100, 960, 1080);
    s.press("r");
    s.run(10);
    assert_eq!(status(&s.rig.app), "Recorded 1 note, 1 outside the kit");
}

#[test]
fn saving_and_quitting_finish_the_take_before_they_look_for_changes() {
    for command in ["q", "e", "new"] {
        let mut s = Studio::new(empty_loop());
        s.press("r");
        s.play_to(480);
        s.down(60);
        s.run(10);
        assert!(!s.rig.app.is_dirty());
        type_command(s.app(), command);
        assert!(
            status(&s.rig.app).starts_with("Unsaved changes"),
            "{command}"
        );
        assert!(!s.rig.app.should_quit());
        assert!(!s.rig.app.view().transport.recording);
        assert_eq!(pitches(s.app()), [60]);
        s.run(20);
        s.check_mirror();
    }
    let path = temp_path("record-save");
    let mut s = Studio::new(empty_loop());
    s.press("r");
    s.play_to(480);
    s.down(60);
    s.run(10);
    type_command(s.app(), &format!("w {}", path.display()));
    assert!(!s.rig.app.is_dirty());
    let saved = project::load_project(&path).unwrap();
    assert_eq!(saved.patterns[0].notes.len(), 1);
    type_command(s.app(), "q");
    assert!(s.rig.app.should_quit());
    cleanup(&path);
}

#[test]
fn a_load_during_a_take_leaves_the_new_song_alone_and_the_next_take_works() {
    for release_first in [true, false] {
        let mut s = Studio::new(empty_loop());
        s.press("r");
        s.play_to(480);
        s.down(60);
        s.run(10);
        if release_first {
            s.up(60);
        }
        type_command(s.app(), "new!");
        s.run(20);
        assert!(!s.rig.app.view().transport.recording);
        assert_eq!(s.rig.app.project.patterns, default_song().patterns);
        assert_eq!(s.undo_len(), 0);
        s.up(60);
        // The same, with no frame between the load and the next take.
        s.rig.app.load_project(empty_loop(), None);
        s.press("r");
        s.hit(64, 960, 1200);
        s.press("r");
        s.run(10);
        assert_eq!(pitches(s.app()), [64]);
    }
}

#[test]
fn a_lost_device_keeps_the_notes_and_playback_resumes_without_recording() {
    let mut s = Studio::new(empty_loop());
    s.press("r");
    s.hit(60, 480, 720);
    s.play_to(1440);
    s.down(64);
    s.play_to(1920);
    s.rig
        .shared()
        .set_stream_error(StreamErrorCode::DeviceNotAvailable);
    s.run(1000);
    assert!(s.rig.is_running());
    assert!(!s.rig.app.view().transport.recording);
    assert!(s.rig.app.playing);
    assert_eq!(pitches(s.app()), [60, 64]);
    near(notes(s.app())[1].2, 480);
    s.check_mirror();
    s.press("r");
    s.hit(67, 2880, 3120);
    s.press("r");
    s.run(10);
    assert_eq!(pitches(s.app()), [60, 64, 67]);
    assert_eq!(s.undo_len(), 2);
}

#[test]
fn deleting_or_changing_the_instrument_of_the_track_ends_the_take() {
    let mut s = Studio::new(empty_loop());
    s.command("track");
    s.press("r");
    s.hit(60, 480, 720);
    s.command("deltrack");
    assert!(!s.rig.app.view().transport.recording);
    assert_eq!(s.rig.app.project.tracks.len(), 1);
    s.press("u");
    assert_eq!(pitches(s.app()), [60], "written before the track went");

    // A track that an undo takes away mid-take.
    let mut s = Studio::new(empty_loop());
    s.command("track");
    s.press("r");
    s.play_to(480);
    s.down(60);
    s.press("u");
    assert!(!s.rig.app.view().transport.recording);
    assert_eq!(status(&s.rig.app), "Recording stopped: the track is gone");
    s.check_mirror();

    let mut s = Studio::new(empty_loop());
    s.press("r");
    s.play_to(480);
    s.down(36);
    s.press("3");
    s.press("p");
    for _ in 0..40 {
        s.press("j");
    }
    s.press("enter");
    assert!(!s.rig.app.view().transport.recording);
    assert_eq!(pitches(s.app()), [36]);
}

#[test]
fn a_seek_commits_the_take_first() {
    for chord in ["home", "P", "g"] {
        let mut s = Studio::new(empty_loop());
        s.press(if chord == "g" { "1" } else { "2" });
        s.press("r");
        s.play_to(480);
        s.down(60);
        s.play_to(960);
        s.press(chord);
        assert!(!s.rig.app.view().transport.recording, "{chord}");
        assert_eq!(pitches(s.app()), [60], "{chord}");
        near(notes(s.app())[0].2, 480);
        assert!(s.rig.app.playing, "{chord}");
    }
}

#[test]
fn nothing_is_written_during_a_drag_and_a_take_does_not_scroll_the_view() {
    let mut s = Studio::new(empty_loop());
    s.press("2");
    s.press("F"); // follow pages the view on its own
    s.press("r");
    s.hit(60, 480, 600);
    s.run(10);
    // The cursor is off screen; a commit must not bring the view back to it.
    s.app().ui.roll.cursor_tick = 3600;
    s.app().ui.roll.scroll_tick = 0;
    s.app().ui.viewport.roll_cols = 4;
    s.hit(64, 960, 1080);
    s.run(10);
    assert_eq!(pitches(s.app()), [60, 64]);
    assert_eq!(s.rig.app.ui.roll.scroll_tick, 0);
    assert!(!s.rig.app.ui.view_pinned);
    // A press without a movement: the test-only gesture, open until a key.
    s.app().dispatch_pointer(Pointer {
        kind: PointerKind::Down(Button::Left),
        col: 10,
        row: 5,
        mods: Modifiers::default(),
        within: None,
    });
    s.hit(67, 1920, 2040);
    s.run(10);
    assert_eq!(pitches(s.app()), [60, 64], "held back");
    s.press("r");
    s.run(10);
    assert_eq!(pitches(s.app()), [60, 64, 67]);
}

#[test]
fn an_end_lost_on_the_way_still_finishes_the_take() {
    let mut s = Studio::new(empty_loop());
    s.press("r");
    s.hit(60, 480, 600);
    s.press("r");
    s.run(10);
    // As if the event were gone: the take is ending, the engine has nothing
    // left to say.
    s.press("r");
    s.app().end_take();
    s.app().flush();
    let mut events = 0;
    s.rig.fake.engine.as_mut().unwrap().process(&mut [0.0; 128]);
    if let crate::app::AudioState::Running(a) = &mut s.rig.app.audio {
        while a.handle.poll_event().is_some() {
            events += 1;
        }
    }
    assert!(events > 0);
    s.run(10);
    assert_eq!(status(&s.rig.app), "Recorded 0 notes");
}

#[test]
fn the_latency_moves_notes_earlier() {
    let mut s = Studio::new(empty_loop());
    s.command("latency 100");
    s.press("r");
    s.hit(60, 960, 1440);
    s.press("r");
    s.run(10);
    // 100 ms at 120 bpm.
    near(notes(s.app())[0].1, 960 - 192);
    near(notes(s.app())[0].2, 480);
    s.command("latency auto");
    assert!(status(&s.rig.app).starts_with("Latency: auto ("));
}

#[test]
fn record_quantize_snaps_the_starts() {
    let mut s = Studio::new(empty_loop());
    s.command("recq on");
    s.press("r");
    s.hit(60, 1030, 1400);
    s.press("r");
    s.run(10);
    assert_eq!(notes(s.app())[0].1, 960);
}

#[test]
fn what_is_said_when_a_take_starts() {
    let mut p = empty_loop();
    p.tracks[0].clips[0].muted = true;
    let mut s = Studio::new(p);
    s.press("r");
    assert_eq!(
        status(&s.rig.app),
        "Recording: Ctrl-k to play with the keyboard; into a muted clip"
    );
    s.press("space");
    s.press("1");
    s.press("d");
    s.press("ctrl-k");
    s.press("r");
    assert!(status(&s.rig.app).ends_with("Pattern used by 2 clips"));

    let mut app = App::new();
    press(&mut app, "r");
    assert_eq!(status(&app), "No audio");
    assert!(app.status_is_error());
}

#[test]
fn a_held_r_records_once_and_r_works_in_insert_mode() {
    let mut s = Studio::new(empty_loop());
    s.app().set_key_releases(true);
    s.press("ctrl-k");
    key(s.app(), 'r', KeyPhase::Press);
    for _ in 0..3 {
        key(s.app(), 'r', KeyPhase::Repeat);
    }
    assert!(s.rig.app.view().transport.recording);
    key(s.app(), 'r', KeyPhase::Release);
    s.press("r");
    assert!(!s.rig.app.view().transport.recording);
    s.press("2");
    s.press("esc");
    s.press("i");
    s.press("r");
    assert!(s.rig.app.view().transport.recording);
    assert!(notes(s.app()).is_empty(), "not a note key");
}

#[test]
fn the_metronome_follows_its_setting_and_the_take() {
    let mut s = Studio::new(empty_loop());
    let click = |app: &App| app.view().transport.click;
    assert!(!click(&s.rig.app));
    s.press("ctrl-t");
    assert_eq!(status(&s.rig.app), "Metronome: on");
    assert!(click(&s.rig.app));
    s.press("ctrl-t");
    assert_eq!(status(&s.rig.app), "Metronome: off");
    s.press("ctrl-t");
    assert_eq!(status(&s.rig.app), "Metronome: rec");
    s.command("metronome");
    assert_eq!(status(&s.rig.app), "Metronome: rec");
    s.command("countin 2");
    assert_eq!(status(&s.rig.app), "Count-in: 2 bars");
    s.command("recq");
    assert_eq!(status(&s.rig.app), "Record quantize off");
}

/// How loud the empty song is while the transport runs: the clicks alone.
fn level(s: &mut Studio) -> f32 {
    let engine = s.rig.fake.engine.as_mut().unwrap();
    let out = super::render(engine, 48_000);
    out.iter().fold(0.0, |a, x| a.max(x.abs()))
}

#[test]
fn the_click_sounds_while_recording_only_unless_it_is_always_on() {
    let mut s = Studio::new(empty_loop());
    s.press("space");
    assert!(level(&mut s) < 1e-3);
    s.press("r");
    assert!(level(&mut s) > 0.05, "recording");
    s.press("r");
    s.run(50);
    assert!(level(&mut s) < 1e-3, "punched out");
    s.command("metronome on");
    assert!(level(&mut s) > 0.05, "always");
    s.command("metronome off");
    s.press("r");
    s.run(50);
    assert!(level(&mut s) < 1e-3, "off");
    // A new engine hears of the setting too.
    s.command("metronome on");
    s.app().dispatch(crate::Action::AudioRestart);
    s.run(100);
    assert!(level(&mut s) > 0.05);
}

#[test]
fn the_hints_of_a_take_fit_100_columns() {
    let mut s = Studio::new(empty_loop());
    let line = |s: &mut Studio, screen: Screen| {
        s.app().go_to(screen);
        s.app().tick(100_000);
        let line = s.rig.app.view().status;
        assert!(line.chars().count() <= 100, "{line}");
        line
    };
    s.app().set_viewport(crate::Viewport {
        body: crate::CellRect {
            x: 0,
            y: 0,
            w: 100,
            h: 30,
        },
        ..crate::Viewport::default()
    });
    s.press("r");
    let recording = line(&mut s, Screen::Instrument);
    assert!(recording.contains("r:end take  space:stop"), "{recording}");
    for screen in [Screen::Arrangement, Screen::Pattern, Screen::Mixer] {
        let other = line(&mut s, screen);
        assert!(other.contains("r:end take"), "{other}");
    }
    s.press("ctrl-k");
    let piano = line(&mut s, Screen::Pattern);
    assert!(piano.contains("z/x:octave  r:end take"), "{piano}");
}

#[test]
fn a_punch_out_during_the_count_in_leaves_it_clicking() {
    let mut s = Studio::with_defaults(empty_loop());
    s.press("r");
    s.press("r");
    s.run(50);
    assert!(!s.rig.app.view().transport.recording);
    assert!(level(&mut s) > 0.05, "the rest of the count-in");
    assert!(s.rig.shared().count_in_ticks() > 0);
    s.run(1500);
    assert_eq!(s.rig.shared().count_in_ticks(), 0);
    // The click on the downbeat may still ring.
    level(&mut s);
    assert!(level(&mut s) < 1e-3, "the song");
}

#[test]
fn a_loop_changed_during_a_take_moves_its_edge_and_splits_the_undo_step() {
    let mut s = Studio::new(empty_loop());
    s.press("r");
    s.hit(60, 240, 480);
    s.run(5);
    let region = Some(LoopRegion {
        start: 0,
        end: BAR / 2,
    });
    s.app().edit("Loop", Edit::SetLoop { region }, None);
    s.run(5);
    // Just before the new end: the downbeat of the next pass, which has to
    // begin before the note is written.
    s.hit(64, BAR / 2 - 60, BAR / 2 - 20);
    s.play_to(480);
    assert_eq!(pitches(s.app()), [64, 60]);
    assert_eq!(notes(s.app())[0].1, 0);
    s.press("r");
    s.run(10);
    assert_eq!(s.undo_len(), 3);
    for label in ["Record Track 1", "Loop", "Record Track 1"] {
        s.press("u");
        assert_eq!(status(&s.rig.app), format!("Undo: {label}"));
    }
}

#[test]
fn what_changes_during_a_take_holds_for_the_next_note() {
    let mut s = Studio::new(empty_loop());
    s.press("r");
    s.command("latency 100");
    s.hit(60, 960, 1200);
    // 100 ms is 192 ticks at 120 bpm and 96 at 60.
    s.command("bpm 60");
    s.hit(64, 1920, 2160);
    s.command("latency 0");
    s.command("recq on");
    s.hit(67, 2950, 3200);
    s.press("r");
    s.run(10);
    let notes = notes(s.app());
    near(notes[0].1, 960 - 192);
    near(notes[1].1, 1920 - 96);
    assert_eq!(notes[2].1, 2880);
}

/// Has the engine render a block, with no frame of the app.
fn engine_block(s: &mut Studio) {
    s.rig.fake.engine.as_mut().unwrap().process(&mut [0.0; 128]);
}

#[test]
fn a_save_takes_the_keys_the_app_has_not_seen() {
    let path = temp_path("record-unseen");
    let mut s = Studio::new(empty_loop());
    s.press("r");
    s.play_to(480);
    s.midi.router.feed(&[0x90, 60, 100]);
    for _ in 0..8 {
        engine_block(&mut s);
    }
    s.midi.router.feed(&[0x80, 60, 0]);
    engine_block(&mut s);
    type_command(s.app(), &format!("w {}", path.display()));
    let saved = project::load_project(&path).unwrap();
    assert_eq!(saved.patterns[0].notes.len(), 1);
    cleanup(&path);
}

#[test]
fn a_lost_end_of_a_finished_take_does_not_deafen_the_next() {
    let mut s = Studio::new(empty_loop());
    s.press("r");
    s.hit(60, 480, 600);
    // A seek finishes the take at once, before any frame.
    press(s.app(), "home");
    assert!(!s.rig.app.view().transport.recording);
    // The engine's answer is lost on the way.
    s.app().flush();
    engine_block(&mut s);
    let mut lost = false;
    if let crate::app::AudioState::Running(a) = &mut s.rig.app.audio {
        while let Some(event) = a.handle.poll_event() {
            lost |= matches!(event, Event::RecordingEnded { .. });
        }
    }
    assert!(lost);
    s.run(10);
    s.press("r");
    s.hit(64, 960, 1200);
    s.press("r");
    s.run(10);
    assert_eq!(pitches(s.app()), [60, 64]);
}

#[test]
fn a_take_that_lost_keys_says_so_and_the_next_one_does_not() {
    let mut s = Studio::new(empty_loop());
    s.press("r");
    // More keys than the event queue holds, with no frame of the app.
    for _ in 0..engine::EVENT_QUEUE_CAPACITY / 64 + 1 {
        for _ in 0..32 {
            s.midi.router.feed(&[0x90, 60, 100]);
            s.midi.router.feed(&[0x80, 60, 0]);
        }
        engine_block(&mut s);
    }
    assert!(s.rig.shared().dropped_events() > 0);
    s.press("r");
    s.run(10);
    let said = status(&s.rig.app);
    assert!(said.starts_with("Recorded "), "{said}");
    assert!(said.contains("some keys may be missing"), "{said}");
    assert!(s.rig.app.status_is_error());
    s.press("r");
    s.hit(64, 960, 1200);
    s.press("r");
    s.run(10);
    assert_eq!(status(&s.rig.app), "Recorded 1 note");
}
