//! Compiler golden tests, the PLAN 7.2 example and incremental compilation.

use std::sync::Arc;

use project::compile::{Compiler, ScoreEvent, compile_all, compile_track, swing_shift, unswing};
use project::ids::{MAX_TRACKS, PatternId, Slot, TrackId};
use project::model::{Clip, Note, Pattern, TempoPoint, Track};
use project::{Dirty, Project, project_from_ron};

const PLAN: &str = include_str!("../../../PLAN.md");

fn note(start: i64, length: i64, pitch: u8) -> Note {
    Note {
        start,
        length,
        pitch,
        velocity: 100,
        ..Note::default()
    }
}

fn ev(tick: i64, pitch: u8, len_ticks: u32) -> ScoreEvent {
    ScoreEvent {
        tick,
        pitch,
        velocity: 100,
        len_ticks,
    }
}

fn clip(start: i64, length: i64, offset: i64) -> Clip {
    Clip {
        pattern: PatternId(1),
        start,
        length,
        offset,
        ..Clip::default()
    }
}

/// One track (id 1, slot 0) with pattern 1 of the given length, swing and notes.
fn project(len: i64, swing: f32, notes: Vec<Note>, clips: Vec<Clip>) -> Project {
    let mut p = Project::default();
    p.patterns.push(Pattern {
        id: PatternId(1),
        length: len,
        swing,
        notes,
        ..Pattern::default()
    });
    p.tracks.push(Track {
        id: TrackId(1),
        clips,
        ..Track::default()
    });
    p
}

fn events(p: &Project) -> Vec<ScoreEvent> {
    compile_track(p, &p.tracks[0]).events.to_vec()
}

#[test]
fn one_bar_loops_over_four() {
    let p = project(
        3840,
        0.0,
        vec![note(0, 240, 36), note(960, 240, 38)],
        vec![clip(0, 15360, 0)],
    );
    let want: Vec<_> = (0..4)
        .flat_map(|b| [ev(b * 3840, 36, 240), ev(b * 3840 + 960, 38, 240)])
        .collect();
    assert_eq!(events(&p), want);
}

#[test]
fn clip_start_shifts_everything() {
    let p = project(960, 0.0, vec![note(0, 240, 60)], vec![clip(1000, 1920, 0)]);
    assert_eq!(events(&p), vec![ev(1000, 60, 240), ev(1960, 60, 240)]);
}

#[test]
fn short_clip_truncates_and_drops() {
    // Clip ends at 1000: the note at 900 is cut to 100, the one at 1000 is dropped.
    let p = project(
        3840,
        0.0,
        vec![note(0, 240, 60), note(900, 500, 62), note(1000, 100, 64)],
        vec![clip(0, 1000, 0)],
    );
    assert_eq!(events(&p), vec![ev(0, 60, 240), ev(900, 62, 100)]);
}

#[test]
fn offset_into_the_pattern() {
    let notes = vec![note(0, 100, 60), note(960, 100, 62), note(1920, 100, 64)];
    let p = project(2880, 0.0, notes.clone(), vec![clip(0, 2880, 960)]);
    // Starts at pattern position 960, wraps after 1920 ticks.
    assert_eq!(
        events(&p),
        vec![ev(0, 62, 100), ev(960, 64, 100), ev(1920, 60, 100)]
    );
    // offset > L is taken modulo L: 2880 + 960 == 960.
    let q = project(2880, 0.0, notes.clone(), vec![clip(0, 2880, 2880 + 960)]);
    assert_eq!(events(&q), events(&p));
    // Offset past the first note: the note at 0 shows up one lap later.
    let r = project(2880, 0.0, vec![note(0, 100, 60)], vec![clip(0, 5760, 100)]);
    assert_eq!(events(&r), vec![ev(2780, 60, 100), ev(5660, 60, 100)]);
}

#[test]
fn notes_beyond_the_pattern_are_not_played() {
    let p = project(
        960,
        0.0,
        vec![note(0, 10, 60), note(960, 10, 61), note(5000, 10, 62)],
        vec![clip(0, 1920, 0)],
    );
    assert_eq!(events(&p), vec![ev(0, 60, 10), ev(960, 60, 10)]);
}

#[test]
fn swing_moves_odd_sixteenths_only() {
    // Positions 0, 240, 480, 720 are 1/16 grid indices 0..3; swing 0.5 shifts by 80.
    let notes = vec![
        note(0, 100, 60),
        note(240, 100, 61),
        note(480, 100, 62),
        note(720, 100, 63),
        note(300, 100, 64),
    ];
    let p = project(960, 0.5, notes, vec![clip(0, 960, 0)]);
    assert_eq!(
        events(&p),
        vec![
            ev(0, 60, 100),
            ev(320, 61, 100),
            ev(380, 64, 100), // 300 is inside grid cell 1 (odd): moves too
            ev(480, 62, 100),
            ev(800, 63, 100),
        ]
    );
}

#[test]
fn swung_note_pushed_past_the_clip_end_is_dropped() {
    // Note at 240 swings to 320; the clip ends at 300.
    let p = project(
        960,
        0.5,
        vec![note(0, 100, 60), note(240, 100, 61)],
        vec![clip(0, 300, 0)],
    );
    assert_eq!(events(&p), vec![ev(0, 60, 100)]);
    // Clip ends at 330: kept, truncated to 10.
    let q = project(960, 0.5, vec![note(240, 100, 61)], vec![clip(0, 330, 0)]);
    assert_eq!(events(&q), vec![ev(320, 61, 10)]);
}

#[test]
fn muted_clips_are_skipped() {
    let mut c = clip(0, 960, 0);
    c.muted = true;
    let p = project(960, 0.0, vec![note(0, 100, 60)], vec![c, clip(960, 960, 0)]);
    assert_eq!(events(&p), vec![ev(960, 60, 100)]);
}

#[test]
fn missing_pattern_and_empty_pattern_compile_to_nothing() {
    let mut p = project(960, 0.0, vec![], vec![clip(0, 960, 0)]);
    assert!(events(&p).is_empty());
    p.tracks[0].clips[0].pattern = PatternId(9);
    assert!(events(&p).is_empty());
}

#[test]
fn hostile_loop_is_capped() {
    let p = project(1, 0.0, vec![note(0, 1, 60)], vec![clip(0, 1 << 40, 0)]);
    assert_eq!(events(&p).len(), project::compile::MAX_EVENTS_PER_TRACK);
}

#[test]
fn hostile_tracks_stay_within_a_song_wide_budget() {
    // One 1-tick pattern looped over 2^40 ticks on every one of the MAX_TRACKS tracks. The old
    // per-track cap of 4M events let this reach 67M events (about 1 GB).
    let mut p = project(1, 0.0, vec![note(0, 1, 60)], vec![clip(0, 1 << 40, 0)]);
    for i in 1..MAX_TRACKS as u8 {
        p.tracks.push(Track {
            id: TrackId(u32::from(i) + 1),
            slot: Slot(i),
            clips: vec![clip(0, 1 << 40, 0)],
            ..Track::default()
        });
    }
    let score = compile_all(&p, 48_000);
    let total: usize = score.tracks.iter().flatten().map(|t| t.events.len()).sum();
    assert_eq!(total, MAX_TRACKS * project::compile::MAX_EVENTS_PER_TRACK);
    assert!(total * std::mem::size_of::<ScoreEvent>() <= 64 << 20);
}

#[test]
fn clips_after_the_cap_add_nothing() {
    let cap = project::compile::MAX_EVENTS_PER_TRACK;
    let mut p = project(1, 0.0, vec![note(0, 1, 60)], vec![clip(0, 1 << 40, 0)]);
    p.tracks[0].clips.push(clip(1 << 41, 1000, 0));
    assert_eq!(events(&p).len(), cap);
}

#[test]
fn long_note_length_saturates() {
    let p = project(
        1 << 40,
        0.0,
        vec![note(0, 1 << 40, 60)],
        vec![clip(0, 1 << 40, 0)],
    );
    assert_eq!(events(&p)[0].len_ticks, u32::MAX);
}

#[test]
fn events_are_sorted_by_tick_then_pitch() {
    let p = project(
        960,
        0.0,
        vec![note(0, 10, 70), note(0, 10, 60), note(100, 10, 50)],
        vec![clip(0, 960, 0)],
    );
    let e = events(&p);
    assert!(
        e.windows(2)
            .all(|w| (w[0].tick, w[0].pitch) <= (w[1].tick, w[1].pitch))
    );
}

// ---- the PLAN 7.2 example ----

fn example() -> Project {
    let sec = PLAN.split("### 7.2").nth(1).unwrap();
    let body = sec.split("```ron\n").nth(1).unwrap();
    project_from_ron(body.split("\n```").next().unwrap()).unwrap()
}

#[test]
fn example_compiles() {
    let p = example();
    let score = compile_all(&p, 48_000);
    assert_eq!(score.tracks.len(), 64);
    assert_eq!(score.song_end, 15_360);
    assert_eq!(score.loop_region, Some((0, 15_360)));
    assert_eq!(score.tempo.len(), 1);
    assert_eq!(score.tempo[0].bpm, 124.0);

    let kick = score.tracks[0].as_ref().unwrap();
    assert_eq!(kick.events.len(), 16);
    assert_eq!(kick.events[1].tick, 960);
    assert_eq!(kick.events[4].tick, 3840);
    assert_eq!(kick.events[0].velocity, 110);

    // Bass: swing 0.15 shifts odd 1/16 cells by round(0.15*240*2/3) = 24 ticks. The note
    // at 1680 is on cell 7 (odd) and plays at 1704; 480, 2400 and 3360 sit on even cells.
    let bass = score.tracks[1].as_ref().unwrap();
    assert_eq!(bass.events.len(), 16);
    let first_bar: Vec<_> = bass.events[..4].iter().map(|e| (e.tick, e.pitch)).collect();
    assert_eq!(
        first_bar,
        vec![(480, 33), (1704, 33), (2400, 36), (3360, 31)]
    );

    let lead = score.tracks[2].as_ref().unwrap();
    assert_eq!(lead.events.len(), 8);
    assert_eq!((lead.events[4].tick, lead.events[4].pitch), (7680, 69));
    assert_eq!(lead.events[3].len_ticks, 960);
}

#[test]
fn example_bass_with_a_swing_that_bites() {
    // Same bass, but shifted to the odd 1/16 cell 240+: 0.15 -> +24.
    let mut p = example();
    p.patterns[1].notes = vec![note(240, 240, 33)];
    let e = compile_track(&p, &p.tracks[1]).events;
    assert_eq!(e[0].tick, 264);
    assert_eq!(e.len(), 4);
}

// ---- incremental compile ----

#[test]
fn untouched_tracks_keep_their_arc() {
    let mut p = example();
    let mut c = Compiler::new();
    let a = c.compile(&p, &Dirty::default(), 48_000);

    // Edit pattern 2 (bass) and mark only the bass track.
    p.patterns[1].notes.push(note(0, 10, 40));
    p.patterns[1].sort_notes();
    let mut d = Dirty::default();
    d.tracks.insert(TrackId(2));
    let b = c.compile(&p, &d, 48_000);

    assert!(Arc::ptr_eq(
        a.tracks[0].as_ref().unwrap(),
        b.tracks[0].as_ref().unwrap()
    ));
    assert!(Arc::ptr_eq(
        a.tracks[2].as_ref().unwrap(),
        b.tracks[2].as_ref().unwrap()
    ));
    assert!(!Arc::ptr_eq(
        a.tracks[1].as_ref().unwrap(),
        b.tracks[1].as_ref().unwrap()
    ));
    assert_eq!(b.tracks[1].as_ref().unwrap().events.len(), 20);
    assert_eq!(b.version, a.version + 1);
}

#[test]
fn incremental_equals_full_after_marking_everything() {
    let mut p = example();
    let mut c = Compiler::new();
    c.compile(&p, &Dirty::default(), 44_100);
    p.timing.tempo.push(TempoPoint {
        tick: 3840,
        bpm: 90.0,
    });
    p.patterns[0].notes.clear();
    let inc = c.compile(
        &p,
        &Dirty {
            all_tracks: true,
            ..Dirty::default()
        },
        44_100,
    );
    let full = compile_all(&p, 44_100);
    assert_eq!(inc.tempo, full.tempo);
    assert_eq!(inc.song_end, full.song_end);
    for (a, b) in inc.tracks.iter().zip(&full.tracks) {
        assert_eq!(a.as_deref(), b.as_deref());
    }
    assert_eq!(inc.tempo.len(), 2);
}

#[test]
fn removed_tracks_leave_the_cache_and_new_tracks_compile() {
    let mut p = example();
    let mut c = Compiler::new();
    c.compile(&p, &Dirty::default(), 48_000);
    let removed = p.tracks.remove(0);
    let s = c.compile(&p, &Dirty::default(), 48_000);
    assert!(s.tracks[usize::from(removed.slot.0)].is_none());
    // Re-adding the same id must not resurrect a stale entry.
    p.patterns[0].notes.clear();
    p.tracks.insert(0, removed);
    let s = c.compile(&p, &Dirty::default(), 48_000);
    assert!(s.tracks[0].as_ref().unwrap().events.is_empty());
}

#[test]
fn slots_index_the_score() {
    let mut p = example();
    p.tracks[0].slot = Slot(5);
    let s = compile_all(&p, 48_000);
    assert_eq!(s.tracks[5].as_ref().unwrap().events.len(), 16);
    assert!(s.tracks[0].is_none());
}

// ---- review follow-ups ----

#[test]
fn swing_shift_rounds_to_the_nearest_tick() {
    // 240 * 0.33 * 2/3 = 52.8, which rounds to 53 (flooring would give 52).
    let p = project(960, 0.33, vec![note(240, 100, 60)], vec![clip(0, 960, 0)]);
    assert_eq!(events(&p), vec![ev(293, 60, 100)]);
}

#[test]
fn clip_offset_beyond_the_pattern_length_wraps() {
    let notes = || vec![note(100, 50, 60), note(700, 50, 61)];
    let expected = vec![
        ev(500, 61, 50),
        ev(860, 60, 50),
        ev(1460, 61, 50),
        ev(1820, 60, 50),
    ];
    // 1160 is 200 modulo the pattern length 960.
    let p = project(960, 0.0, notes(), vec![clip(0, 1920, 1160)]);
    assert_eq!(events(&p), expected);
    let q = project(960, 0.0, notes(), vec![clip(0, 1920, 200)]);
    assert_eq!(events(&q), expected);
    // An offset of exactly the length is no offset.
    let r = project(960, 0.0, notes(), vec![clip(0, 1920, 960)]);
    let s = project(960, 0.0, notes(), vec![clip(0, 1920, 0)]);
    assert_eq!(events(&r), events(&s));
}

#[test]
fn song_end_counts_muted_clips() {
    let muted = Clip {
        muted: true,
        ..clip(8640, 960, 0)
    };
    let p = project(
        960,
        0.0,
        vec![note(0, 100, 60)],
        vec![clip(0, 960, 0), muted],
    );
    assert_eq!(compile_all(&p, 48_000).song_end, 9600);
}

#[test]
fn absurd_tempo_ticks_do_not_overflow() {
    use project::timing::{frame_of, tempo_segments};
    let pts = vec![
        TempoPoint { tick: 0, bpm: 20.0 },
        TempoPoint {
            tick: i64::MAX / 2,
            bpm: 20.0,
        },
        TempoPoint {
            tick: i64::MAX - 1,
            bpm: 20.0,
        },
    ];
    let segs = tempo_segments(&pts, 96_000);
    assert_eq!(segs.len(), 3);
    assert!(frame_of(i64::MAX - 1, &segs) > 0);
}

#[test]
fn a_loaded_file_with_absurd_tempo_ticks_cannot_reach_the_compiler() {
    let mut p = project(960, 0.0, vec![note(0, 100, 60)], vec![clip(0, 960, 0)]);
    p.patches.push(project::patch::PatchSpec::default());
    p.timing.tempo = vec![
        TempoPoint {
            tick: 0,
            bpm: 999.0,
        },
        TempoPoint {
            tick: 9_000_000_000_000_000_000,
            bpm: 20.0,
        },
        TempoPoint {
            tick: 9_100_000_000_000_000_000,
            bpm: 20.0,
        },
    ];
    let text = project::project_to_ron(&p);
    match project_from_ron(&text) {
        Err(project::ProjectError::Invalid(m)) => {
            assert!(m.iter().any(|x| x.contains("strictly increasing")), "{m:?}");
        }
        Err(e) => panic!("unexpected error {e}"),
        Ok(q) => {
            let _ = compile_all(&q, 48_000);
        }
    }
    // A single far point is clamped to the limit and compiles.
    p.timing.tempo.pop();
    let q = project_from_ron(&project::project_to_ron(&p)).unwrap();
    assert_eq!(q.timing.tempo[1].tick, 1 << 40);
    let _ = compile_all(&q, 48_000);
}

#[test]
fn a_huge_clip_offset_compiles_in_bounded_time() {
    // The offset is reduced modulo the pattern length. Without that the pass loop
    // would spin offset / length (about 1.5e11) times before reaching the clip.
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let p = project(7, 0.0, vec![note(0, 1, 60)], vec![clip(0, 100, 1 << 40)]);
        tx.send(events(&p)).unwrap();
    });
    let e = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("compile finished");
    // 2^40 mod 7 = 2, so the note (at 0) first plays at 5, then every 7 ticks.
    let ticks: Vec<_> = e.iter().map(|x| x.tick).collect();
    assert_eq!(ticks.len(), 14);
    assert_eq!(ticks[..3], [5, 12, 19]);
}

/// Taking the swing off a played position and compiling it swings it back.
#[test]
fn unswing_is_the_inverse_of_swing() {
    for swing in [0.0_f32, 0.5, 1.0] {
        let shift = swing_shift(swing, 240);
        for start in [240, 300, 479 - shift, 720] {
            assert_eq!(unswing(swing, start + shift), start, "{swing} {start}");
        }
        // Even cells have no swing, and nothing goes before its cell.
        for at in [0, 100, 480, 700] {
            assert_eq!(unswing(swing, at), at, "{swing} {at}");
        }
        assert_eq!(unswing(swing, 240), 240);
        assert_eq!(unswing(swing, 250), 250 - shift.min(10));
    }
    assert_eq!([0.0, 0.5, 1.0].map(|s| swing_shift(s, 240)), [0, 80, 160]);
}
