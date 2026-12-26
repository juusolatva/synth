//! Score builders shared by the sequencer and transport tests.
#![allow(dead_code)] // each test binary uses a different subset

use std::sync::Arc;

use project::compile::{Score, ScoreEvent, TrackScore, compile_all};
use project::ids::{ClipId, MAX_TRACKS, NoteId, PatternId, Slot, TrackId};
use project::model::{Clip, LoopRegion, Note, Pattern, Project, TempoPoint, Timing, Track};
use project::timing::{Tick, tempo_segments};

pub const SR: u32 = 48_000;

pub fn note(start: Tick, length: Tick, pitch: u8, velocity: u8) -> Note {
    Note {
        id: NoteId::default(),
        start,
        length,
        pitch,
        velocity,
    }
}

pub fn pattern(id: u32, length: Tick, swing: f32, notes: Vec<Note>) -> Pattern {
    Pattern {
        id: PatternId(id),
        name: String::new(),
        length,
        swing,
        notes,
    }
}

pub fn clip(pattern: u32, start: Tick, length: Tick, offset: Tick) -> Clip {
    Clip {
        id: ClipId::default(),
        pattern: PatternId(pattern),
        start,
        length,
        offset,
        muted: false,
    }
}

pub fn track(id: u32, slot: u8, clips: Vec<Clip>) -> Track {
    Track {
        id: TrackId(id),
        slot: Slot(slot),
        clips,
        ..Track::default()
    }
}

pub fn project(
    tempo: &[(Tick, f32)],
    patterns: Vec<Pattern>,
    tracks: Vec<Track>,
    loop_region: Option<(Tick, Tick)>,
) -> Project {
    Project {
        timing: Timing {
            tempo: tempo
                .iter()
                .map(|&(tick, bpm)| TempoPoint { tick, bpm })
                .collect(),
            ..Timing::default()
        },
        patterns,
        tracks,
        loop_region: loop_region.map(|(start, end)| LoopRegion { start, end }),
        ..Project::default()
    }
}

pub fn compile(p: &Project) -> Arc<Score> {
    Arc::new(compile_all(p, SR))
}

/// A score straight from per-slot events (sorted by the caller), 120 bpm.
pub fn raw_score(
    tracks: Vec<(usize, Vec<ScoreEvent>)>,
    loop_region: Option<(Tick, Tick)>,
    version: u64,
) -> Arc<Score> {
    let mut slots = vec![None; MAX_TRACKS];
    for (slot, events) in tracks {
        slots[slot] = Some(Arc::new(TrackScore {
            events: events.into_boxed_slice(),
            lanes: Box::default(),
        }));
    }
    Arc::new(Score {
        tracks: slots,
        tempo: tempo_segments(&[TempoPoint::default()], SR),
        loop_region,
        song_end: 0,
        version,
    })
}

pub fn ev(tick: Tick, pitch: u8, velocity: u8, len_ticks: u32) -> ScoreEvent {
    ScoreEvent {
        tick,
        pitch,
        velocity,
        len_ticks,
    }
}

/// One bar of 4/4 in ticks.
pub const BAR: Tick = 3840;
/// One quarter note in ticks.
pub const BEAT: Tick = 960;

/// A two-track song with swing, same-pitch overlaps, a clip with an offset,
/// notes that cross the clip end and the loop end, a tempo change and a loop.
pub fn song_a() -> Arc<Score> {
    let lead = pattern(
        1,
        BAR,
        0.5,
        vec![
            note(0, BEAT, 60, 100),
            note(480, BEAT, 60, 90), // overlaps the previous note, same pitch
            note(240, 200, 62, 80),
            note(720, 3000, 64, 70), // crosses the pattern end
            note(1440, 240, 65, 100),
            note(1680, 240, 67, 110),
            note(2400, 480, 69, 120),
            note(3600, 2000, 71, 60),
        ],
    );
    let bass = pattern(
        2,
        2 * BEAT,
        0.0,
        vec![note(0, 1500, 36, 120), note(BEAT, 1900, 43, 100)],
    );
    compile(&project(
        &[(0, 120.0), (2 * BEAT, 150.0)],
        vec![lead, bass],
        vec![
            track(
                1,
                0,
                vec![
                    clip(1, 0, 3 * BAR, 0),
                    clip(1, 3 * BAR, 2 * BAR + 500, BEAT),
                ],
            ),
            track(2, 1, vec![clip(2, 0, 5 * BAR, 0)]),
        ],
        Some((4 * BEAT + 300, 8 * BEAT + 100)),
    ))
}

/// A different song for score swaps: slot 1 is gone, another tempo and loop.
pub fn song_b() -> Arc<Score> {
    let p = pattern(
        1,
        BAR,
        0.2,
        vec![
            note(0, 480, 72, 100),
            note(480, 4000, 60, 90),
            note(960, 240, 74, 100),
            note(1920, 960, 76, 100),
        ],
    );
    let mut s = (*compile(&project(
        &[(0, 100.0)],
        vec![p],
        vec![track(1, 0, vec![clip(1, 0, 6 * BAR, 0)])],
        Some((BEAT, 6 * BEAT)),
    )))
    .clone();
    s.version = 2;
    Arc::new(s)
}

/// `score` with a single tempo of `bpm` (not clamped: use more than 999 to get
/// less than one frame per tick).
pub fn with_bpm(score: &Arc<Score>, bpm: f32) -> Arc<Score> {
    let mut s = (**score).clone();
    s.tempo = vec![project::timing::TempoSeg {
        tick: 0,
        start_frame: 0,
        bpm,
        sample_rate: SR,
    }];
    Arc::new(s)
}

pub mod callbacks;
pub mod clock;
pub mod golden;
pub mod held;
pub mod lanes;
pub mod mixer_util;
pub mod rig;
