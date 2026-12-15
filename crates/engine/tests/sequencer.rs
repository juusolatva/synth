//! Sequencer tests (PLAN.md 4.3, 10): sample accuracy for any window size,
//! stuck notes, overflow and the wrap limit.

mod common;

use std::collections::BTreeSet;
use std::sync::Arc;

use common::*;
use engine::NoteEvent;
use engine::sequencer::{EVENTS_PER_TRACK, Sequencer};
use project::compile::Score;
use project::ids::MAX_TRACKS;
use project::timing::frame_of;

/// (absolute timeline frame, slot, 0 = off / 1 = on, pitch, velocity)
type Rec = (i64, usize, u8, u8, u8);

#[derive(Debug, Default, PartialEq)]
struct Run {
    events: Vec<Rec>,
    wraps: u32,
    final_position: i64,
    final_active: usize,
}

fn rec(abs: i64, slot: usize, e: NoteEvent) -> Rec {
    match e {
        NoteEvent::Off { pitch } => (abs, slot, 0, pitch, 0),
        NoteEvent::On { pitch, vel } => (abs, slot, 1, pitch, vel),
        other => panic!("unexpected {other:?}"),
    }
}

/// Drives `seq` over `total` timeline frames in windows of at most `size`,
/// swapping to `swap.1` exactly at timeline frame `swap.0`. Checks on the way
/// that events are sorted and that the sounding notes always equal the
/// active table.
fn drive(
    seq: &mut Sequencer,
    mut score: Arc<Score>,
    size: usize,
    total: i64,
    swap: Option<(i64, Arc<Score>)>,
) -> Run {
    let mut run = Run::default();
    let mut t0 = 0i64;
    let mut sounding: BTreeSet<(usize, u8)> = BTreeSet::new();
    let mut swap = swap;
    while t0 < total {
        let mut n = size.min(usize::try_from(total - t0).unwrap());
        if let Some((at, _)) = &swap {
            if t0 == *at {
                let (_, next) = swap.take().unwrap();
                score = next;
                seq.rederive(&score);
            } else if t0 < *at {
                n = n.min(usize::try_from(*at - t0).unwrap());
            }
        }
        run.wraps += seq.advance(&score, n);
        for slot in 0..4 {
            let evs = seq.events(slot);
            let keys: Vec<_> = evs
                .iter()
                .map(|e| rec(i64::from(e.frame), slot, e.event))
                .map(|r| (r.0, r.2, r.3, r.4))
                .collect();
            assert!(keys.windows(2).all(|w| w[0] <= w[1]), "unsorted: {keys:?}");
            assert!(evs.iter().all(|e| usize::from(e.frame) < n.max(1)));
            for e in evs {
                match e.event {
                    NoteEvent::On { pitch, .. } => {
                        sounding.insert((slot, pitch));
                    }
                    NoteEvent::Off { pitch } => {
                        assert!(sounding.remove(&(slot, pitch)), "off without a note");
                    }
                    _ => unreachable!(),
                }
                run.events.push(rec(t0 + i64::from(e.frame), slot, e.event));
            }
            let active = seq.active_notes(slot);
            assert_eq!(
                sounding.iter().filter(|(s, _)| *s == slot).count(),
                active,
                "sounding notes and the active table agree"
            );
        }
        t0 += n as i64;
    }
    run.events.sort_unstable();
    run.final_position = seq.position();
    run.final_active = (0..MAX_TRACKS).map(|s| seq.active_notes(s)).sum();
    run
}

const TOTAL: i64 = 8 * SR as i64;
const SWAP_AT: i64 = 4 * SR as i64 + 123;

#[test]
fn events_are_identical_for_any_window_size() {
    let a = song_a();
    let b = song_b();
    let mut reference: Option<Run> = None;
    for size in [64, 1, 17, 512, 1021] {
        let mut seq = Sequencer::new();
        seq.rederive(&a);
        let run = drive(&mut seq, a.clone(), size, TOTAL, Some((SWAP_AT, b.clone())));
        assert!(
            run.events.len() > 50,
            "the song makes events ({})",
            run.events.len()
        );
        assert!(
            run.events.iter().any(|e| e.0 > SWAP_AT + 1000),
            "and some after the swap"
        );
        assert!(run.wraps >= 2, "the loop wrapped ({})", run.wraps);
        assert_eq!(seq.take_dropped_notes(), 0);
        match &reference {
            None => reference = Some(run),
            Some(r) => {
                assert_eq!(r.wraps, run.wraps, "size {size}");
                assert_eq!(r.final_position, run.final_position, "size {size}");
                assert_eq!(r.final_active, run.final_active, "size {size}");
                let diff = r.events.iter().zip(&run.events).position(|(x, y)| x != y);
                assert_eq!(diff, None, "size {size}");
                assert_eq!(r.events.len(), run.events.len(), "size {size}");
            }
        }
    }
}

#[test]
fn events_are_identical_without_a_swap_or_loop() {
    let mut p = song_a();
    Arc::make_mut(&mut p).loop_region = None;
    let mut reference: Option<Run> = None;
    for size in [64, 1, 17, 512, 1021] {
        let mut seq = Sequencer::new();
        seq.rederive(&p);
        let run = drive(&mut seq, p.clone(), size, TOTAL, None);
        assert_eq!(run.wraps, 0);
        match &reference {
            None => reference = Some(run),
            Some(r) => assert!(*r == run, "size {size}"),
        }
    }
}

#[test]
fn a_note_ends_at_its_own_length() {
    let s = raw_score(vec![(0, vec![ev(BEAT, 60, 100, 480)])], None, 1);
    let mut seq = Sequencer::new();
    seq.rederive(&s);
    let run = drive(&mut seq, s.clone(), 64, 2 * SR as i64, None);
    let on = frame_of(BEAT, &s.tempo);
    let off = frame_of(BEAT + 480, &s.tempo);
    assert_eq!(run.events, vec![(on, 0, 1, 60, 100), (off, 0, 0, 60, 0)]);
    assert_eq!(run.final_active, 0);
}

#[test]
fn same_pitch_overlap_retriggers_and_the_second_note_sounds_its_full_length() {
    // A: 0..1000 ticks, B: 400..1400 ticks, same pitch.
    let s = raw_score(
        vec![(0, vec![ev(0, 60, 100, 1000), ev(400, 60, 90, 1000)])],
        None,
        1,
    );
    let mut seq = Sequencer::new();
    seq.rederive(&s);
    let run = drive(&mut seq, s.clone(), 17, SR as i64, None);
    let f = |t| frame_of(t, &s.tempo);
    assert_eq!(
        run.events,
        vec![
            (f(0), 0, 1, 60, 100),
            (f(400), 0, 1, 60, 90),
            (f(1400), 0, 0, 60, 0), // A's off at 1000 was cancelled
        ]
    );
}

#[test]
fn an_off_goes_before_an_on_at_the_same_frame() {
    let s = raw_score(
        vec![(0, vec![ev(0, 60, 100, 480), ev(480, 60, 100, 480)])],
        None,
        1,
    );
    let mut seq = Sequencer::new();
    seq.rederive(&s);
    seq.advance(&s, 2 * SR as usize / 2);
    let evs: Vec<_> = seq.events(0).iter().map(|e| (e.frame, e.event)).collect();
    let at = frame_of(480, &s.tempo) as u16;
    assert_eq!(
        evs[1..3],
        [
            (at, NoteEvent::Off { pitch: 60 }),
            (
                at,
                NoteEvent::On {
                    pitch: 60,
                    vel: 100
                }
            )
        ]
    );
}

#[test]
fn there_is_no_note_chasing_after_a_seek() {
    let s = raw_score(vec![(0, vec![ev(0, 60, 100, 4 * BEAT as u32)])], None, 1);
    let mut seq = Sequencer::new();
    seq.seek(&s, frame_of(BEAT, &s.tempo));
    seq.advance(&s, 4096);
    assert!(seq.events(0).is_empty());
    assert_eq!(seq.active_notes(0), 0);
    // An event exactly at the position does fire.
    let at = frame_of(2 * BEAT, &s.tempo);
    let s2 = raw_score(vec![(0, vec![ev(2 * BEAT, 62, 100, 100)])], None, 1);
    seq.seek(&s2, at);
    seq.advance(&s2, 64);
    assert_eq!(seq.events(0)[0].frame, 0);
}

#[test]
fn a_swap_to_the_identical_score_does_not_double_trigger() {
    let a = song_a();
    let mut plain = Sequencer::new();
    plain.rederive(&a);
    let reference = drive(&mut plain, a.clone(), 64, TOTAL, None);
    // Swap at an event frame and at many other places.
    for at in [
        frame_of(0, &a.tempo),
        frame_of(480, &a.tempo),
        frame_of(BEAT, &a.tempo) + 1,
        SWAP_AT,
    ] {
        let mut seq = Sequencer::new();
        seq.rederive(&a);
        let run = drive(&mut seq, a.clone(), 64, TOTAL, Some((at, a.clone())));
        assert!(run == reference, "swap at {at}");
    }
}

#[test]
fn a_swap_to_a_score_without_the_note_still_ends_it_at_its_frame() {
    let a = raw_score(vec![(0, vec![ev(0, 60, 100, 2 * BEAT as u32)])], None, 1);
    let empty = raw_score(vec![], None, 2);
    let mut seq = Sequencer::new();
    seq.rederive(&a);
    let at = frame_of(BEAT, &a.tempo);
    let run = drive(&mut seq, a.clone(), 64, 2 * SR as i64, Some((at, empty)));
    assert_eq!(
        run.events,
        vec![
            (0, 0, 1, 60, 100),
            (frame_of(2 * BEAT, &a.tempo), 0, 0, 60, 0)
        ]
    );
    assert_eq!(run.final_active, 0);
}

#[test]
fn a_loop_wrap_releases_every_note_and_restarts_at_the_loop_start() {
    // A note crossing the loop end, and a note exactly at the loop start.
    let s = raw_score(
        vec![(
            0,
            vec![ev(0, 60, 100, 100), ev(BEAT, 64, 100, 6 * BEAT as u32)],
        )],
        Some((BEAT, 2 * BEAT)),
        1,
    );
    let (ls, le) = (frame_of(BEAT, &s.tempo), frame_of(2 * BEAT, &s.tempo));
    let mut seq = Sequencer::new();
    seq.rederive(&s);
    let run = drive(&mut seq, s.clone(), 100, le + 3 * (le - ls) + 5, None);
    let pitch64: Vec<Rec> = run.events.iter().copied().filter(|e| e.3 == 64).collect();
    let l = le - ls;
    let mut expect: Vec<Rec> = (0..=4).map(|k| (ls + k * l, 0, 1, 64, 100)).collect();
    expect.extend((1..=4).map(|k| (ls + k * l, 0, 0, 64, 0)));
    expect.sort_unstable();
    assert_eq!(run.wraps, 4);
    assert_eq!(pitch64, expect);
    assert!(seq.position() >= ls && seq.position() < le);
}

#[test]
fn playing_on_from_past_the_loop_end_does_not_wrap() {
    let s = raw_score(vec![], Some((BEAT, 2 * BEAT)), 1);
    let mut seq = Sequencer::new();
    seq.seek(&s, frame_of(3 * BEAT, &s.tempo));
    let wraps = seq.advance(&s, 1000);
    assert_eq!(wraps, 0);
    assert_eq!(seq.position(), frame_of(3 * BEAT, &s.tempo) + 1000);
    // Starting exactly at the loop end after a seek does not wrap either.
    let le = frame_of(2 * BEAT, &s.tempo);
    seq.seek(&s, le);
    assert_eq!(seq.advance(&s, 64), 0);
    assert_eq!(seq.position(), le + 64);
}

#[test]
fn a_window_ending_exactly_at_the_loop_end_wraps_at_the_start_of_the_next() {
    let s = raw_score(vec![], Some((BEAT, 2 * BEAT)), 1);
    let (ls, le) = (frame_of(BEAT, &s.tempo), frame_of(2 * BEAT, &s.tempo));
    let mut seq = Sequencer::new();
    seq.seek(&s, ls);
    assert_eq!(seq.advance(&s, usize::try_from(le - ls).unwrap()), 0);
    assert_eq!(seq.position(), le);
    assert_eq!(seq.advance(&s, 10), 1);
    assert_eq!(seq.position(), ls + 10);
}

#[test]
fn an_unusable_loop_is_ignored() {
    for lp in [(BEAT, BEAT), (2 * BEAT, BEAT)] {
        let s = raw_score(vec![], Some(lp), 1);
        let mut seq = Sequencer::new();
        seq.seek(&s, frame_of(BEAT, &s.tempo));
        assert_eq!(seq.advance(&s, 100_000), 0);
    }
}

#[test]
fn more_than_eight_wraps_in_a_window_keep_the_position_inside_the_loop() {
    // A 100-frame loop and a 1021-frame window: about 10 wraps.
    let s = raw_score(
        vec![(0, vec![ev(0, 60, 100, 100_000)])],
        Some((0, 4)), // 4 ticks = 100 frames at 120 bpm
        1,
    );
    let (ls, le) = (
        frame_of(s.loop_region.unwrap().0, &s.tempo),
        frame_of(s.loop_region.unwrap().1, &s.tempo),
    );
    let len = le - ls;
    assert!((90..=110).contains(&len), "loop of {len} frames");
    let mut seq = Sequencer::new();
    seq.seek(&s, ls);
    let wraps = seq.advance(&s, 1021);
    assert_eq!(i64::from(wraps), 1021 / len);
    assert_eq!(seq.position(), ls + 1021 % len);
    // The first wraps emitted events; the rest of the window did not.
    assert!(seq.events(0).iter().all(|e| i64::from(e.frame) < 9 * len));
    assert_eq!(
        seq.active_notes(0),
        0,
        "nothing sounds after a limited window"
    );
    for _ in 0..20 {
        seq.advance(&s, 1021);
        assert!(seq.position() >= ls && seq.position() < le);
    }
}

#[test]
fn more_than_160_simultaneous_notes_drop_and_count() {
    let events: Vec<_> = (0..200u8).map(|p| ev(0, p, 100, 1000)).collect();
    let s = raw_score(vec![(3, events)], None, 1);
    let mut seq = Sequencer::new();
    seq.rederive(&s);
    seq.advance(&s, 64);
    assert_eq!(seq.active_notes(3), 160);
    assert_eq!(seq.events(3).len(), 160);
    assert_eq!(seq.take_dropped_notes(), 40);
    // Everything that started ends.
    seq.advance(&s, 48_000);
    assert_eq!(seq.active_notes(3), 0);
    assert_eq!(seq.events(3).len(), 160);
    assert_eq!(seq.take_dropped_notes(), 0);
}

#[test]
fn more_than_1024_events_in_a_window_drop_and_count_without_losing_offs() {
    // 100 pitches, 15 velocities each, all at tick 0: 1500 note-ons.
    let mut events = Vec::new();
    for vel in 1..=15u8 {
        for pitch in 0..100u8 {
            events.push(ev(0, pitch, vel, 10));
        }
    }
    events.sort_unstable_by_key(|e| (e.tick, e.pitch, e.velocity, e.len_ticks));
    let s = raw_score(vec![(0, events)], None, 1);
    let mut seq = Sequencer::new();
    seq.rederive(&s);
    seq.advance(&s, 1024);
    let n = seq.events(0).len();
    assert!(n <= EVENTS_PER_TRACK, "{n}");
    let dropped = seq.take_dropped_notes();
    assert!(dropped > 0, "some notes dropped");
    // Every on that was admitted is matched by an off by the end of the window
    // or the next, and the table is empty afterwards.
    seq.advance(&s, 1024);
    assert_eq!(seq.active_notes(0), 0);
}

#[test]
fn a_window_of_1024_frames_holds_the_whole_u16_frame_range() {
    let s = raw_score(vec![(0, vec![ev(BEAT, 60, 100, 100)])], None, 1);
    let mut seq = Sequencer::new();
    seq.rederive(&s);
    // The note starts at frame 24000; windows of 1024 reach it.
    let mut start = 0;
    while start + 1024 <= 24_000 {
        seq.advance(&s, 1024);
        start += 1024;
    }
    seq.advance(&s, 1024);
    assert_eq!(
        seq.events(0)[0].frame,
        u16::try_from(24_000 - start).unwrap()
    );
}

/// A tempo so fast that one tick is a tenth of a frame.
const FAST_BPM: f32 = 30_000.0;

fn all_events(seq: &Sequencer, slot: usize) -> Vec<(u16, NoteEvent)> {
    seq.events(slot)
        .iter()
        .map(|e| (e.frame, e.event))
        .collect()
}

#[test]
fn a_zero_length_loop_is_ignored_even_when_playing_into_it() {
    // Loop (BEAT, BEAT): playing from before it must not wrap (a wrap with a
    // length of 0 frames would divide by zero).
    let s = raw_score(vec![], Some((BEAT, BEAT)), 1);
    let mut seq = Sequencer::new();
    seq.seek(&s, 0);
    assert_eq!(seq.advance(&s, 60_000), 0);
    assert_eq!(seq.position(), 60_000);

    // Different ticks that land on the same frame at a very high tempo.
    let fast = with_bpm(&raw_score(vec![], Some((100, 101)), 1), FAST_BPM);
    let (ls, le) = (frame_of(100, &fast.tempo), frame_of(101, &fast.tempo));
    assert_eq!(ls, le, "the loop is zero frames long");
    let mut seq = Sequencer::new();
    seq.seek(&fast, 0);
    assert_eq!(seq.advance(&fast, 1000), 0);
    assert_eq!(seq.position(), 1000);
    assert_eq!(seq.advance(&fast, 1000), 0);
    assert_eq!(seq.position(), 2000);
}

#[test]
fn a_zero_length_or_sub_frame_note_ends_one_frame_after_it_starts() {
    let s = raw_score(
        vec![(0, vec![ev(BEAT, 60, 100, 0), ev(2 * BEAT, 62, 90, 0)])],
        None,
        1,
    );
    let mut seq = Sequencer::new();
    seq.rederive(&s);
    let run = drive(&mut seq, s.clone(), 64, 3 * BEAT_FRAMES, None);
    let f = |t| frame_of(t, &s.tempo);
    assert_eq!(
        run.events,
        vec![
            (f(BEAT), 0, 1, 60, 100),
            (f(BEAT) + 1, 0, 0, 60, 0),
            (f(2 * BEAT), 0, 1, 62, 90),
            (f(2 * BEAT) + 1, 0, 0, 62, 0),
        ]
    );
    assert_eq!(run.final_active, 0);

    // One tick is a tenth of a frame: the off lands on the on's frame.
    let fast = with_bpm(
        &raw_score(vec![(0, vec![ev(1000, 60, 100, 1)])], None, 1),
        FAST_BPM,
    );
    assert_eq!(frame_of(1000, &fast.tempo), frame_of(1001, &fast.tempo));
    let mut seq = Sequencer::new();
    seq.rederive(&fast);
    let run = drive(&mut seq, fast.clone(), 64, 500, None);
    let on = frame_of(1000, &fast.tempo);
    assert_eq!(run.events, vec![(on, 0, 1, 60, 100), (on + 1, 0, 0, 60, 0)]);
    assert_eq!(run.final_active, 0);
}

/// Frames of one beat at 120 bpm.
const BEAT_FRAMES: i64 = 24_000;

#[test]
fn a_seek_forgets_the_active_notes_so_no_stale_off_follows() {
    // Pitch 60 sounds from 0 to 4 beats. Seek back to beat 1 while it sounds.
    let s = raw_score(
        vec![(
            0,
            vec![ev(0, 60, 100, 4 * BEAT as u32), ev(2 * BEAT, 64, 100, 480)],
        )],
        None,
        1,
    );
    let mut seq = Sequencer::new();
    seq.rederive(&s);
    drive(&mut seq, s.clone(), 1000, 2 * BEAT_FRAMES, None);
    assert_eq!(seq.active_notes(0), 1);
    seq.seek(&s, frame_of(BEAT, &s.tempo));
    assert_eq!(seq.active_notes(0), 0, "seek forgets the sounding notes");
    let run = drive(&mut seq, s.clone(), 1000, 4 * BEAT_FRAMES, None);
    assert!(
        run.events.iter().all(|e| e.3 == 64),
        "no stale off for pitch 60 at beat 4: {:?}",
        run.events
    );
    assert_eq!(run.events.len(), 2);
}

#[test]
fn a_shorter_retrigger_replaces_the_off_of_the_first_note() {
    // A: 0..4 beats, B (same pitch): beat 1..2.
    let s = raw_score(
        vec![(
            0,
            vec![
                ev(0, 60, 100, 4 * BEAT as u32),
                ev(BEAT, 60, 90, BEAT as u32),
            ],
        )],
        None,
        1,
    );
    let mut seq = Sequencer::new();
    seq.rederive(&s);
    let run = drive(&mut seq, s.clone(), 64, 5 * BEAT_FRAMES, None);
    let f = |t| frame_of(t, &s.tempo);
    assert_eq!(
        run.events,
        vec![
            (f(0), 0, 1, 60, 100),
            (f(BEAT), 0, 1, 60, 90),
            (f(2 * BEAT), 0, 0, 60, 0), // one off, at the end of B
        ]
    );
    assert_eq!(run.final_active, 0);
}

/// A short loop (100 frames: 4 ticks at 120 bpm) over one long note at tick 0.
fn short_loop_score(extra: Vec<project::compile::ScoreEvent>) -> Arc<Score> {
    let mut events = vec![ev(0, 60, 100, 100_000)];
    events.extend(extra);
    raw_score(vec![(0, events)], Some((0, 4)), 1)
}

#[test]
fn exactly_eight_wraps_in_a_window_all_emit_events() {
    let s = short_loop_score(vec![]);
    let mut seq = Sequencer::new();
    seq.seek(&s, 0);
    // 8 loops and 50 frames.
    assert_eq!(seq.advance(&s, 850), 8);
    let on = |f| {
        (
            f,
            NoteEvent::On {
                pitch: 60,
                vel: 100,
            },
        )
    };
    let off = |f| (f, NoteEvent::Off { pitch: 60 });
    let mut expect = vec![on(0)];
    for k in 1..=8u16 {
        expect.push(off(100 * k));
        expect.push(on(100 * k));
    }
    // Sorted: at a wrap frame the off goes before the on.
    assert_eq!(all_events(&seq, 0), expect);
    assert_eq!(seq.position(), 50);
    assert_eq!(seq.active_notes(0), 1);
}

#[test]
fn the_ninth_wrap_in_a_window_is_counted_but_emits_nothing() {
    let s = short_loop_score(vec![]);
    let mut seq = Sequencer::new();
    seq.seek(&s, 0);
    // 9 loops and 50 frames.
    assert_eq!(seq.advance(&s, 950), 9);
    let evs = all_events(&seq, 0);
    // The eight handled wraps: ons at 0..=700 and offs at 100..=800; the
    // note that would restart at 800 does not.
    assert_eq!(evs.len(), 16, "{evs:?}");
    assert_eq!(evs.last(), Some(&(800, NoteEvent::Off { pitch: 60 })));
    assert_eq!(seq.position(), 50);
    assert_eq!(seq.active_notes(0), 0);
}

#[test]
fn cursors_are_re_derived_after_an_arithmetic_wrap() {
    // Notes at frame 0 and at frame 50 of the loop.
    let s = short_loop_score(vec![ev(2, 64, 100, 1)]);
    let mut seq = Sequencer::new();
    seq.seek(&s, 0);
    assert_eq!(seq.advance(&s, 950), 9);
    assert_eq!(seq.position(), 50);
    // The reference was seeked to the same place: the note at frame 50 plays,
    // the one at frame 0 is behind and does not.
    let mut reference = Sequencer::new();
    reference.seek(&s, 50);
    assert_eq!(reference.advance(&s, 30), 0);
    assert_eq!(seq.advance(&s, 30), 0);
    assert_eq!(all_events(&seq, 0), all_events(&reference, 0));
    assert_eq!(
        all_events(&seq, 0),
        vec![
            (
                0,
                NoteEvent::On {
                    pitch: 64,
                    vel: 100
                }
            ),
            (25, NoteEvent::Off { pitch: 64 })
        ]
    );
}

/// `held` notes that never end in the window, then `shorts` notes of one tick
/// 50 frames apart. `retrigger_first` adds one retrigger of a held pitch
/// before the shorts, which makes the admission sums odd.
fn crowded_score(held: u8, shorts: usize, retrigger_first: bool) -> Arc<Score> {
    let mut events: Vec<_> = (0..held).map(|p| ev(0, p, 100, 1_000_000)).collect();
    let mut tick = 0;
    if retrigger_first {
        tick += 1;
        events.push(ev(tick, 0, 90, 1_000_000));
    }
    for _ in 0..shorts {
        tick += 2;
        events.push(ev(tick, 100, 80, 1));
    }
    raw_score(vec![(0, events)], None, 1)
}

#[test]
fn the_admission_rule_fills_the_event_list_exactly() {
    let (held, shorts) = (10u8, 700usize);
    // Each admitted short note adds an on and an off; the held notes keep
    // `held` entries in reserve, so the list ends `held` short of 1024.
    for (retrigger_first, admitted) in [(false, 512 - 10), (true, 511 - 10)] {
        let s = crowded_score(held, shorts, retrigger_first);
        let mut seq = Sequencer::new();
        seq.rederive(&s);
        seq.advance(&s, 2 * shorts * 50 + 100);
        let events_len = seq.events(0).len();
        let reserve = usize::from(retrigger_first);
        assert_eq!(
            events_len,
            usize::from(held) + reserve + 2 * admitted,
            "retrigger_first {retrigger_first}"
        );
        assert_eq!(
            seq.take_dropped_notes(),
            u32::try_from(shorts - admitted).unwrap(),
            "retrigger_first {retrigger_first}"
        );
        assert_eq!(seq.active_notes(0), usize::from(held));
    }
}

#[test]
fn a_retrigger_that_exactly_fits_is_admitted_and_one_more_is_not() {
    // Odd case: after the shorts the list holds 1023 - held events and a
    // retrigger of a held pitch needs 1 + (events) + held = 1024: it fits.
    let held = 10u8;
    let mut events: Vec<_> = (0..held).map(|p| ev(0, p, 100, 1_000_000)).collect();
    events.push(ev(1, 0, 90, 1_000_000));
    let mut tick = 1;
    for _ in 0..700 {
        tick += 2;
        events.push(ev(tick, 100, 80, 1));
    }
    events.push(ev(tick + 2, 1, 70, 1_000_000)); // retrigger: fits
    events.push(ev(tick + 4, 2, 70, 1_000_000)); // retrigger: 1025, dropped
    let s = raw_score(vec![(0, events)], None, 1);
    let mut seq = Sequencer::new();
    seq.rederive(&s);
    seq.advance(&s, 60_000);
    let evs = all_events(&seq, 0);
    assert_eq!(evs.len(), 1014, "1013 after the shorts, plus the retrigger");
    assert!(evs.contains(&(
        u16::try_from(frame_of(tick + 2, &s.tempo)).unwrap(),
        NoteEvent::On { pitch: 1, vel: 70 }
    )));
    assert!(
        !evs.iter()
            .any(|e| e.1 == NoteEvent::On { pitch: 2, vel: 70 })
    );
    // 700 shorts, 501 admitted, plus the dropped last retrigger.
    assert_eq!(seq.take_dropped_notes(), 199 + 1);
}

#[test]
fn a_retrigger_is_admitted_when_all_160_notes_are_active() {
    let mut events: Vec<_> = (0..160u8).map(|p| ev(0, p, 100, 1_000_000)).collect();
    events.push(ev(1, 0, 90, 1_000_000)); // retrigger of an active pitch
    events.push(ev(2, 200, 90, 1_000_000)); // the 161st distinct pitch
    let s = raw_score(vec![(0, events)], None, 1);
    let mut seq = Sequencer::new();
    seq.rederive(&s);
    seq.advance(&s, 200);
    assert_eq!(seq.events(0).len(), 161);
    assert_eq!(seq.active_notes(0), 160);
    assert_eq!(seq.take_dropped_notes(), 1, "only the 161st pitch drops");
}

#[test]
fn a_huge_position_does_not_overflow() {
    let s = raw_score(vec![(0, vec![ev(0, 60, 100, 100)])], Some((0, 4)), 1);
    for frame in [i64::MAX, i64::MAX - 10, i64::MIN] {
        let mut seq = Sequencer::new();
        seq.seek(&s, frame);
        seq.advance(&s, 1000);
        seq.advance_idle(1000);
    }
}
