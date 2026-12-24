//! Recording: where a finished note goes in the project.

use project::edit::Edit;
use project::ids::{ClipId, KitId, NoteId, PatternId, TrackId};
use project::model::{Clip, InstrumentRef, KitSpec, Note, PadSpec, Pattern, Project, TempoPoint};
use project::timing::{Tick, tempo_segments};

use crate::take::{KeyEvent, Moment, Take, TakeNote, TakeRules};
use crate::take_place::Placer;

const BAR: Tick = 3840;

/// A clip with its own pattern of pattern length `length`.
#[derive(Debug, Clone, Copy)]
struct Placed {
    start: Tick,
    clip: Tick,
    pattern: Tick,
    offset: Tick,
    swing: f32,
}

/// A clip that plays its pattern once.
fn once(start: Tick, length: Tick) -> Placed {
    Placed {
        start,
        clip: length,
        pattern: length,
        offset: 0,
        swing: 0.0,
    }
}

/// The default song's track with these clips instead, and the placer for it.
struct Song {
    project: Project,
    placer: Placer,
}

/// A note of pattern `n`: `(pattern, start, length, pitch)`.
type Row = (usize, Tick, Tick, u8);

/// A clip: `(start, length, pattern length)`.
type Span = (Tick, Tick, Tick);

impl Song {
    fn new(clips: &[Placed]) -> Self {
        let mut project = crate::default_song();
        project.patterns.clear();
        project.tracks[0].clips.clear();
        for (i, c) in clips.iter().enumerate() {
            let id = PatternId(10 + u32::try_from(i).unwrap());
            project.patterns.push(Pattern {
                id,
                length: c.pattern,
                swing: c.swing,
                ..Pattern::default()
            });
            project.tracks[0].clips.push(Clip {
                id: ClipId(100 + i as u64),
                pattern: id,
                start: c.start,
                length: c.clip,
                offset: c.offset,
                ..Clip::default()
            });
        }
        project.next_id = 100;
        project.next_session_id = 1000;
        let placer = Placer::new(project.tracks[0].id);
        Self { project, placer }
    }

    fn with_note(mut self, start: Tick, length: Tick) -> Self {
        let id = NoteId(self.project.alloc_session_id());
        let note = Note {
            id,
            start,
            length,
            pitch: 60,
            velocity: 127,
        };
        self.project.patterns[0].notes.push(note);
        self
    }

    /// Places a note of pitch 60 and applies the edits.
    fn place(&mut self, tick: Tick, length: Tick) -> Vec<Edit> {
        self.place_pitch(tick, length, 60)
    }

    fn place_pitch(&mut self, tick: Tick, length: Tick, pitch: u8) -> Vec<Edit> {
        let note = note(tick, length, pitch);
        let edits = self.placer.place(&mut self.project, &note).unwrap();
        for edit in &edits {
            self.project.apply(edit.clone()).unwrap();
        }
        edits
    }

    /// Plays a 100 tick key of pitch 60 into a quantizing take over
    /// `loop_region`, and places its note.
    fn record(&mut self, loop_region: (Tick, Tick), snap: Tick, tick: Tick) -> u32 {
        let rules = TakeRules {
            record_start: loop_region.0,
            loop_region: Some(loop_region),
            half_beat: 480,
            latency_frames: 0,
            tempo: tempo_segments(&[TempoPoint::default()], 48_000),
            snap,
            quantize: true,
        };
        self.placer.follow(&rules);
        let mut take = Take::new(0, rules);
        for (tick, vel) in [(tick, 90), (tick + 100, 0)] {
            let event = KeyEvent {
                at: Moment { pass: 0, tick },
                track: 0,
                pitch: 60,
                vel,
                gated: false,
            };
            take.key(event, &|t| self.placer.on_grid(&self.project, t));
        }
        let notes = take.drain();
        assert_eq!(notes.len(), 1);
        let edits = self.placer.place(&mut self.project, &notes[0]).unwrap();
        for edit in edits {
            self.project.apply(edit).unwrap();
        }
        notes[0].at.pass
    }

    fn notes(&self) -> Vec<Row> {
        let patterns = self.project.patterns.iter().enumerate();
        patterns
            .flat_map(|(i, p)| p.notes.iter().map(move |n| (i, n.start, n.length, n.pitch)))
            .collect()
    }

    fn spans(&self) -> Vec<Span> {
        let length = |id| {
            let found = self.project.patterns.iter().find(|p| p.id == id);
            found.map_or(0, |p| p.length)
        };
        let clips = self.project.tracks[0].clips.iter();
        clips
            .map(|c| (c.start, c.length, length(c.pattern)))
            .collect()
    }
}

fn note(tick: Tick, length: Tick, pitch: u8) -> TakeNote {
    TakeNote {
        closed_in: 0,
        at: Moment { pass: 0, tick },
        length,
        pitch,
        velocity: 90,
    }
}

/// `(case, clip, played tick, played length, written (start, length))`.
type Case = (&'static str, Placed, Tick, Tick, (Tick, Tick));

fn check_placed(cases: &[Case]) {
    for &(name, clip, tick, length, want) in cases {
        let mut song = Song::new(&[clip]);
        song.place(tick, length);
        assert_eq!(song.notes(), [(0, want.0, want.1, 60)], "{name}");
    }
}

#[test]
fn a_note_goes_into_the_clip_under_it() {
    check_placed(&[
        (
            "first repetition",
            once(BAR, BAR),
            BAR + 100,
            200,
            (100, 200),
        ),
        (
            "a repeating clip",
            Placed {
                clip: 4 * BAR,
                ..once(0, BAR)
            },
            2 * BAR + 100,
            200,
            (100, 200),
        ),
        (
            "an offset",
            Placed {
                offset: 1000,
                ..once(0, BAR)
            },
            100,
            200,
            (1100, 200),
        ),
        (
            "swing undone",
            Placed {
                swing: 0.5,
                ..once(0, BAR)
            },
            240 + 80,
            60,
            (240, 60),
        ),
        (
            "an even cell has no swing",
            Placed {
                swing: 1.0,
                ..once(0, BAR)
            },
            480 + 80,
            60,
            (560, 60),
        ),
    ]);
}

#[test]
fn a_note_is_cut_at_the_ends() {
    check_placed(&[
        (
            "cut at the pattern end",
            Placed {
                clip: 4 * BAR,
                ..once(0, BAR)
            },
            BAR - 100,
            900,
            (BAR - 100, 100),
        ),
        (
            "kept a 64th before the pattern end",
            Placed {
                clip: 4 * BAR,
                ..once(0, BAR)
            },
            BAR - 10,
            900,
            (BAR - 60, 60),
        ),
        (
            "cut at the clip end",
            Placed {
                clip: 1000,
                ..once(0, BAR)
            },
            900,
            900,
            (900, 100),
        ),
    ]);
}

#[test]
fn the_new_note_wins_over_its_pitch() {
    for (name, old, tick, want) in [
        ("same start", (480, 960), 480, vec![(0, 480, 300, 60)]),
        (
            "an earlier one reaching in is cut",
            (0, 960),
            480,
            vec![(0, 0, 480, 60), (0, 480, 300, 60)],
        ),
        (
            "a later one shortens the new note",
            (600, 100),
            480,
            vec![(0, 480, 120, 60), (0, 600, 100, 60)],
        ),
        (
            "apart",
            (0, 480),
            480,
            vec![(0, 0, 480, 60), (0, 480, 300, 60)],
        ),
    ] {
        let mut song = Song::new(&[once(0, BAR)]).with_note(old.0, old.1);
        song.place(tick, 300);
        assert_eq!(song.notes(), want, "{name}");
    }
    // The quieter new note replaces the louder old one; other pitches stay.
    let mut song = Song::new(&[once(0, BAR)]).with_note(480, 960);
    song.place_pitch(480, 100, 62);
    song.place(480, 100);
    assert_eq!(song.project.patterns[0].notes.len(), 2);
    assert!(
        song.project.patterns[0]
            .notes
            .iter()
            .all(|n| n.velocity == 90)
    );
}

#[test]
fn starts_are_snapped_on_the_pattern_grid() {
    for (name, clip, tick, want) in [
        ("nearest line", once(0, BAR), 350, vec![(0, 240, 60, 60)]),
        (
            "the pattern's grid, not the song's",
            once(100, BAR),
            450,
            vec![(0, 240, 60, 60)],
        ),
        (
            "swing undone first",
            Placed {
                swing: 1.0,
                ..once(0, BAR)
            },
            240 + 165,
            vec![(0, 240, 60, 60)],
        ),
        (
            "the pattern end is the next repetition",
            Placed {
                clip: 2 * BAR,
                ..once(0, BAR)
            },
            BAR - 30,
            vec![(0, 0, 60, 60)],
        ),
        (
            "past the clip it is a new one",
            once(0, BAR),
            BAR - 30,
            vec![(1, 0, 60, 60)],
        ),
    ] {
        let mut song = Song::new(&[clip]);
        song.placer.snap = Some(240);
        song.place(tick, 60);
        assert_eq!(song.notes(), want, "{name}");
    }
}

#[test]
fn a_snapped_start_stays_inside_the_loop() {
    let mut song = Song::new(&[once(0, 2 * BAR)]);
    song.placer.snap = Some(960);
    song.placer.loop_region = Some((960, BAR + 100));
    assert_eq!(song.placer.heard(&song.project, &note(BAR, 60, 60)), BAR);
    song.place(BAR, 60);
    assert_eq!(song.notes(), [(0, BAR, 60, 60)]);
    // The line at or after the loop end is the loop start.
    song.placer.loop_region = Some((960, BAR - 100));
    song.place(BAR - 200, 60);
    assert_eq!(song.notes()[0], (0, 960, 60, 60));
}

#[test]
fn a_start_on_the_loop_end_goes_to_the_loop_start() {
    let mut song = Song::new(&[once(0, 2 * BAR)]);
    song.placer.snap = Some(960);
    song.placer.loop_region = Some((960, BAR));
    song.place(BAR - 200, 60);
    assert_eq!(song.notes(), [(0, 960, 60, 60)]);
}

#[test]
fn a_start_on_a_loop_start_off_the_grid_stays_in_the_loop() {
    let mut song = Song::new(&[once(0, 2 * BAR)]);
    song.placer.snap = Some(960);
    // The nearest line, 960, is before the loop.
    song.placer.loop_region = Some((1200, BAR));
    assert_eq!(song.placer.heard(&song.project, &note(1200, 60, 60)), 1200);
    song.place(1200, 60);
    assert_eq!(song.notes(), [(0, 1200, 60, 60)]);
    // One played before the loop is not moved into it.
    song.place(1100, 60);
    assert_eq!(song.notes()[0], (0, 960, 60, 60));
}

#[test]
fn following_the_rules_snaps_and_loops() {
    let mut song = Song::new(&[once(0, 2 * BAR)]);
    assert_eq!(song.record((0, BAR), 960, 2000), 0);
    assert_eq!(song.notes(), [(0, 1920, 100, 60)]);
    assert_eq!(song.record((960, BAR), 960, BAR - 200), 1);
    assert_eq!(song.notes()[0], (0, 960, 100, 60));

    let mut song = Song::new(&[]);
    song.record((0, 4 * BAR), 960, 2000);
    assert_eq!(
        song.spans(),
        [(0, 4 * BAR, 4 * BAR)],
        "the new clip is the loop"
    );
}

#[test]
fn rounding_to_the_loop_end_is_decided_on_the_pattern_grid() {
    // In 7/8 the loop is one bar of 3360 ticks, off the song's 1/4 grid.
    let mut song = Song::new(&[once(3360, 3360)]);
    song.project.timing.time_signature = (7, 8);
    assert_eq!(song.record((3360, 6720), 960, 6300), 0, "7/8");
    assert_eq!(song.notes(), [(0, 2880, 100, 60)]);

    let swung = Placed {
        swing: 1.0,
        ..once(0, BAR)
    };
    let mut song = Song::new(&[swung]);
    assert_eq!(song.record((0, BAR), 320, 3690), 0, "swing undone first");
    assert_eq!(song.notes(), [(0, 3520, 100, 60)]);

    let mut song = Song::new(&[once(480, BAR - 480)]);
    assert_eq!(song.record((0, BAR), 960, 3400), 0, "a clip off the grid");
    assert_eq!(song.spans().len(), 1, "no stray take");
    assert_eq!(song.notes(), [(0, 2880, 100, 60)]);

    // The other way round: the pattern's grid reaches the end, the song's
    // does not.
    let mut song = Song::new(&[once(480, BAR - 480)]);
    assert_eq!(song.record((0, BAR), 960, 3300), 0, "short of the end");
    assert_eq!(song.notes(), [(0, 2880, 100, 60)]);
}

#[test]
fn a_muted_clip_is_recorded_into() {
    let mut song = Song::new(&[once(0, BAR)]);
    song.project.tracks[0].clips[0].muted = true;
    song.place(100, 200);
    assert_eq!(song.spans().len(), 1);
    assert_eq!(song.notes(), [(0, 100, 200, 60)]);
}

#[test]
fn a_note_is_heard_where_the_song_plays_it() {
    let song = Song::new(&[Placed {
        swing: 1.0,
        ..once(0, BAR)
    }]);
    for (tick, heard) in [(100, 100), (250, 400), (240 + 200, 440)] {
        assert_eq!(song.placer.heard(&song.project, &note(tick, 60, 60)), heard);
    }
    // Without a clip it is where it was played.
    assert_eq!(
        song.placer.heard(&song.project, &note(2 * BAR, 60, 60)),
        2 * BAR
    );
}

#[test]
fn without_a_clip_a_take_pattern_fills_the_gap() {
    let mut song = Song::new(&[]);
    let edits = song.place(BAR + 100, 200);
    assert_eq!(edits.len(), 2);
    assert_eq!(song.spans(), [(BAR, BAR, BAR)], "the note's bar");
    assert_eq!(song.project.patterns[0].name, "Take 1");
    assert_eq!(song.notes(), [(0, 100, 200, 60)]);

    let mut song = Song::new(&[]);
    song.place(BAR + 100, BAR);
    assert_eq!(
        song.spans(),
        [(BAR, 2 * BAR, 2 * BAR)],
        "to the bar after it"
    );

    // Cut to what the clips around leave free.
    let mut song = Song::new(&[once(0, BAR + 50), once(BAR + 500, BAR)]);
    song.place(BAR + 100, BAR);
    assert_eq!(song.spans()[1], (BAR + 50, 450, 450));
    assert_eq!(song.notes(), [(2, 50, 400, 60)]);
}

#[test]
fn in_a_loop_the_new_clip_is_the_loop() {
    let mut song = Song::new(&[once(0, BAR)]);
    song.placer.loop_region = Some((0, 4 * BAR));
    song.place(2 * BAR, 200);
    assert_eq!(
        song.spans()[1],
        (BAR, 3 * BAR, 3 * BAR),
        "the free part of it"
    );
    assert_eq!(song.notes(), [(1, BAR, 200, 60)]);
}

#[test]
fn the_takes_own_clip_grows_by_bars() {
    let mut song = Song::new(&[]);
    song.place(100, 200);
    assert_eq!(song.place(BAR + 100, 200).len(), 3, "extended");
    assert_eq!(song.spans(), [(0, 2 * BAR, 2 * BAR)]);
    // A note that runs past the end extends it too.
    song.place_pitch(2 * BAR - 100, 300, 62);
    assert_eq!(song.spans(), [(0, 3 * BAR, 3 * BAR)]);
    assert_eq!(song.notes()[2], (0, 2 * BAR - 100, 300, 62));
    // Past 64 bars a new one starts.
    song.place(64 * BAR + 10, 100);
    assert_eq!(song.spans()[1], (64 * BAR, BAR, BAR));
}

#[test]
fn only_an_unshared_clip_of_the_take_grows() {
    // Another take's (or the user's) clip stays as it is.
    let mut song = Song::new(&[once(0, BAR)]);
    song.place(BAR - 100, 900);
    assert_eq!(song.spans(), [(0, BAR, BAR)]);
    assert_eq!(song.notes(), [(0, BAR - 100, 100, 60)]);
    song.place(BAR + 100, 100);
    assert_eq!(song.spans().len(), 2);

    // Nor does one that someone else plays too, or in a loop.
    let mut song = Song::new(&[]);
    song.place(0, 100);
    let shared = Clip {
        id: ClipId(1),
        start: 4 * BAR,
        ..song.project.tracks[0].clips[0].clone()
    };
    let track = song.project.tracks[0].id;
    song.project
        .apply(Edit::AddClip {
            track,
            clip: shared,
        })
        .unwrap();
    song.place(BAR - 100, 900);
    assert_eq!(song.spans()[0], (0, BAR, BAR));

    let mut song = Song::new(&[]);
    song.place(0, 100);
    song.placer.loop_region = Some((0, 2 * BAR));
    song.place(BAR - 100, 900);
    assert_eq!(song.spans(), [(0, BAR, BAR)]);
}

#[test]
fn growing_stops_at_the_next_clip() {
    let mut song = Song::new(&[once(BAR + 1000, BAR)]);
    song.place(100, 100);
    song.place(BAR - 100, 2 * BAR);
    assert_eq!(song.spans()[0], (0, BAR + 1000, BAR + 1000));
    assert_eq!(song.notes()[1], (1, BAR - 100, 1100, 60));
}

#[test]
fn a_drum_note_needs_a_pad() {
    let mut song = Song::new(&[once(0, BAR)]);
    let patch = song.project.patches[0].id;
    song.project.drum_kits.push(KitSpec {
        id: KitId(1),
        pads: vec![PadSpec {
            note: 36,
            source: project::model::PadSource::Patch(patch),
            ..PadSpec::default()
        }],
        ..KitSpec::default()
    });
    song.project.tracks[0].instrument = InstrumentRef::DrumKit(KitId(1));
    assert!(song.place_pitch(0, 100, 60).is_empty());
    assert_eq!(song.placer.outside_kit, 1);
    song.place_pitch(0, 100, 36);
    assert_eq!(song.notes(), [(0, 0, 100, 36)]);
}

#[test]
fn a_track_that_is_gone_takes_nothing() {
    let mut song = Song::new(&[]);
    song.placer.track = TrackId(999);
    assert!(
        song.placer
            .place(&mut song.project, &note(0, 60, 60))
            .is_none()
    );
    assert_eq!(song.placer.heard(&song.project, &note(5, 60, 60)), 5);
}
