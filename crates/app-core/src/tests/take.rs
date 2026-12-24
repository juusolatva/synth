//! Recording: how key events become notes of a take.

use project::model::TempoPoint;
use project::timing::{Tick, snap_nearest, tempo_segments};

use crate::take::{KeyEvent, Moment, Take, TakeNote, TakeRules};

const BAR: Tick = 3840;

/// One thing that happens to a take; the first number is the loop pass.
#[derive(Debug, Clone, Copy)]
enum Ev {
    On(u32, Tick, u8),
    Off(u32, Tick, u8),
    Wrap(u32),
    End(u32, Tick),
}

use Ev::{End, Off, On, Wrap};

/// A finished note as `(closed in, pass, tick, length)`.
type Got = (u32, u32, Tick, Tick);

/// 120 bpm at 48 kHz (25 frames a tick), from tick 0, no loop, no latency.
fn rules() -> TakeRules {
    TakeRules {
        record_start: 0,
        loop_region: None,
        half_beat: 480,
        latency_frames: 0,
        tempo: tempo_segments(&[TempoPoint::default()], 48_000),
        snap: 240,
        quantize: false,
    }
}

fn looped() -> TakeRules {
    TakeRules {
        loop_region: Some((0, BAR)),
        ..rules()
    }
}

/// 40 ticks of latency.
fn late(rules: TakeRules) -> TakeRules {
    TakeRules {
        latency_frames: 1000,
        ..rules
    }
}

fn key(pass: u32, tick: Tick, pitch: u8, vel: u8) -> KeyEvent {
    KeyEvent {
        at: Moment { pass, tick },
        track: 0,
        pitch,
        vel,
        gated: false,
    }
}

/// The grid of a song without clips.
fn song_grid(take: &Take) -> impl Fn(Tick) -> Tick + use<> {
    let snap = take.rules.snap;
    move |tick| snap_nearest(tick, snap)
}

fn play(take: &mut Take, events: &[Ev]) {
    let grid = song_grid(take);
    for &event in events {
        match event {
            On(pass, tick, pitch) => take.key(key(pass, tick, pitch, 90), &grid),
            Off(pass, tick, pitch) => take.key(key(pass, tick, pitch, 0), &grid),
            Wrap(pass) => take.wrapped(pass, &grid),
            End(pass, tick) => take.ended(Moment { pass, tick }, &grid),
        }
    }
}

fn row(note: &TakeNote) -> Got {
    (note.closed_in, note.at.pass, note.at.tick, note.length)
}

fn check(name: &str, rules: TakeRules, events: &[Ev], want: &[Got]) {
    let mut take = Take::new(0, rules);
    play(&mut take, events);
    let got: Vec<Got> = take.drain().iter().map(row).collect();
    assert_eq!(got, want, "{name}");
}

#[test]
fn keys_open_and_close_notes() {
    check(
        "press and release",
        rules(),
        &[On(0, 100, 60), Off(0, 400, 60)],
        &[(0, 0, 100, 300)],
    );
    check("nothing open", rules(), &[Off(0, 400, 60)], &[]);
    check("still down", rules(), &[On(0, 100, 60)], &[]);
    check(
        "a second press closes the first",
        rules(),
        &[On(0, 100, 60), On(0, 500, 60), Off(0, 700, 60)],
        &[(0, 0, 100, 400), (0, 0, 500, 200)],
    );
    check(
        "two pitches",
        rules(),
        &[
            On(0, 0, 60),
            On(0, 100, 62),
            Off(0, 200, 60),
            Off(0, 900, 62),
        ],
        &[(0, 0, 0, 200), (0, 0, 100, 800)],
    );
    check(
        "at least a 64th",
        rules(),
        &[On(0, 100, 60), Off(0, 110, 60)],
        &[(0, 0, 100, 60)],
    );
    check(
        "the end of recording closes",
        rules(),
        &[On(0, 100, 60), On(0, 200, 64), End(0, 1000)],
        &[(0, 0, 100, 900), (0, 0, 200, 800)],
    );
}

#[test]
fn other_tracks_and_gated_keys() {
    let mut take = Take::new(3, rules());
    let grid = song_grid(&take);
    take.key(key(0, 0, 60, 90), &grid);
    let gated = KeyEvent {
        track: 3,
        gated: true,
        ..key(0, 100, 61, 90)
    };
    take.key(gated, &grid);
    let release = KeyEvent {
        track: 3,
        ..key(0, 2000, 61, 0)
    };
    take.key(release, &grid);
    let got: Vec<Got> = take.drain().iter().map(row).collect();
    assert_eq!(got, [(0, 0, 100, 240)], "one snap, whatever the release");
}

#[test]
fn the_loop_boundary() {
    check(
        "held across the wrap",
        looped(),
        &[On(0, 3000, 60), Wrap(1), Off(1, 500, 60)],
        &[(0, 0, 3000, 840)],
    );
    check(
        "pressed again in the block that wraps",
        looped(),
        &[On(0, 3000, 60), On(1, 0, 60), Wrap(1), Off(1, 500, 60)],
        &[(0, 0, 3000, 840), (1, 1, 0, 500)],
    );
    check(
        "released in the block that wraps",
        looped(),
        &[On(0, 3000, 60), Off(1, 0, 60), Wrap(1)],
        &[(0, 0, 3000, 840)],
    );
    check(
        "just before the end is the next start",
        looped(),
        &[On(0, 3720, 60), Off(0, 3800, 60)],
        &[(0, 1, 0, 80)],
    );
    check(
        "earlier than that stays",
        looped(),
        &[On(0, 3719, 60), Off(0, 3800, 60)],
        &[(0, 0, 3719, 81)],
    );
    check(
        "an early downbeat held over keeps its length",
        looped(),
        &[On(0, 3800, 60), Wrap(1), Off(1, 900, 60)],
        &[(1, 1, 0, 940)],
    );
    check(
        "the same, released in the block that wraps",
        looped(),
        &[On(0, 3800, 60), Off(1, 0, 60), Wrap(1)],
        &[(1, 1, 0, 60)],
    );
    check(
        "an early downbeat held to the end of the take",
        looped(),
        &[On(0, 3800, 60), Wrap(1), End(1, 960)],
        &[(1, 1, 0, 1000)],
    );
    check(
        "after the loop nothing is cut",
        looped(),
        &[On(0, 4000, 60), Off(0, 6000, 60)],
        &[(0, 0, 4000, 2000)],
    );
}

#[test]
fn latency_moves_notes_earlier() {
    check(
        "both ends",
        late(rules()),
        &[On(0, 1000, 60), Off(0, 1500, 60)],
        &[(0, 0, 960, 500)],
    );
    check(
        "a note held over the wrap stops at the loop end",
        late(looped()),
        &[On(0, 3000, 60), Wrap(1)],
        &[(0, 0, 2960, 880)],
    );
    check(
        "back over the loop start, near enough the downbeat",
        late(looped()),
        &[On(1, 10, 60), Off(1, 500, 60)],
        &[(1, 1, 0, 490)],
    );
    let slow = TakeRules {
        latency_frames: 7500,
        ..looped()
    };
    check(
        "back into the pass before, cut at its end",
        slow,
        &[On(1, 10, 60), Off(1, 500, 60)],
        &[(1, 0, 3550, 290)],
    );
    // 120 bpm up to tick 960, then 60: 1000 frames are 40 ticks before the
    // change and 20 after it.
    let points = [
        TempoPoint::default(),
        TempoPoint {
            tick: 960,
            bpm: 60.0,
        },
    ];
    let slower = TakeRules {
        tempo: tempo_segments(&points, 48_000),
        ..late(rules())
    };
    check(
        "through frames",
        slower,
        &[On(0, 970, 60), Off(0, 2000, 60)],
        &[(0, 0, 940, 1040)],
    );
}

#[test]
fn the_record_start() {
    let punch = || TakeRules {
        record_start: 1000,
        ..rules()
    };
    check(
        "half a beat early moves to the start",
        punch(),
        &[On(0, 520, 60), Off(0, 620, 60)],
        &[(0, 0, 1000, 100)],
    );
    check(
        "earlier is dropped",
        punch(),
        &[On(0, 519, 60), Off(0, 2000, 60)],
        &[],
    );
    check(
        "count-in",
        rules(),
        &[On(0, -100, 60), Off(0, 200, 60)],
        &[(0, 0, 0, 300)],
    );
    check(
        "far into the count-in",
        rules(),
        &[On(0, -481, 60), Off(0, 200, 60)],
        &[],
    );
    let before_the_end = TakeRules {
        record_start: BAR - 10,
        ..looped()
    };
    check(
        "a start just before the loop end",
        before_the_end,
        &[On(0, BAR - 60, 60), Off(0, BAR - 1, 60)],
        &[(0, 1, 0, 60)],
    );
    // A loop shorter than the window takes nothing from before it.
    let short = TakeRules {
        loop_region: Some((960, 1020)),
        ..rules()
    };
    check(
        "a tiny loop",
        short,
        &[On(0, 0, 60), Off(0, 100, 60)],
        &[(0, 0, 0, 100)],
    );
}

#[test]
fn quantizing_can_round_to_the_loop_start() {
    let quantized = |snap| TakeRules {
        quantize: true,
        snap,
        ..looped()
    };
    check(
        "rounds to the loop end",
        quantized(960),
        &[On(0, 3360, 60), Off(0, 3400, 60)],
        &[(0, 1, 0, 60)],
    );
    check(
        "held over the wrap it keeps its length",
        quantized(960),
        &[On(0, 3360, 60), Wrap(1), Off(1, 900, 60)],
        &[(1, 1, 0, 1380)],
    );
    check(
        "rounds down",
        quantized(960),
        &[On(0, 3359, 60), Off(0, 3459, 60)],
        &[(0, 0, 3359, 100)],
    );
    let off = TakeRules {
        quantize: false,
        ..quantized(960)
    };
    check(
        "not quantizing",
        off,
        &[On(0, 3360, 60), Off(0, 3460, 60)],
        &[(0, 0, 3360, 100)],
    );
}

/// The ticks and undo passes that are due at `now`.
fn due(take: &mut Take, pass: u32, tick: Tick) -> Vec<(u32, Tick)> {
    take.due(Moment { pass, tick }, |note| note.at.tick)
        .iter()
        .map(|n| (n.closed_in, n.at.tick))
        .collect()
}

#[test]
fn notes_wait_for_the_playhead() {
    let mut take = Take::new(0, looped());
    // Closed in pass 0: one for the next pass's start, one behind.
    play(
        &mut take,
        &[
            On(0, 100, 62),
            On(0, 3800, 60),
            Off(0, 3830, 60),
            Off(0, 3835, 62),
        ],
    );
    assert_eq!(due(&mut take, 0, 100), [], "not past it yet");
    assert_eq!(due(&mut take, 0, 3839), [(0, 100)]);
    // One of pass 1 waits for the pass 0 note ahead of it.
    play(&mut take, &[Wrap(1), On(1, 10, 64), Off(1, 20, 64)]);
    assert_eq!(due(&mut take, 1, 0), []);
    assert_eq!(due(&mut take, 1, 30), [(0, 0), (1, 10)]);
    assert_eq!(due(&mut take, 9, 0), []);
}

#[test]
fn a_waiting_note_holds_back_the_next_pass() {
    let mut take = Take::new(0, looped());
    play(
        &mut take,
        &[
            On(0, 3800, 60),
            Off(0, 3830, 60),
            Wrap(1),
            On(1, 10, 64),
            Off(1, 90, 64),
        ],
    );
    // The pass 1 note is behind the playhead, the pass 0 one is not.
    let heard = |note: &TakeNote| if note.pitch == 60 { 500 } else { note.at.tick };
    let now = Moment { pass: 1, tick: 100 };
    assert!(take.due(now, heard).is_empty());
    assert_eq!(take.drain().len(), 2);
}

#[test]
fn a_pass_stays_together_whatever_closes_first() {
    // A note of the block that wraps can end before the wrap is reported.
    check(
        "closed out of pass order",
        looped(),
        &[On(0, 3000, 60), On(1, 0, 64), Off(1, 0, 64), Wrap(1)],
        &[(0, 0, 3000, 840), (1, 1, 0, 60)],
    );
}

#[test]
fn a_loop_moved_later_leaves_earlier_notes_where_they_were_played() {
    let moved = || TakeRules {
        loop_region: Some((2 * BAR, 3 * BAR)),
        ..rules()
    };
    check(
        "played before the new loop start",
        moved(),
        &[On(1, 960, 60), Off(1, 1200, 60)],
        &[(1, 1, 960, 240)],
    );
    check(
        "the same with latency",
        late(moved()),
        &[On(1, 960, 60), Off(1, 1200, 60)],
        &[(1, 1, 920, 240)],
    );

    // Moved while a key is down that the latency had carried back.
    let mut take = Take::new(0, late(looped()));
    play(&mut take, &[On(1, 10, 60)]);
    take.rules.loop_region = moved().loop_region;
    play(&mut take, &[Off(1, 500, 60)]);
    let got: Vec<Got> = take.drain().iter().map(row).collect();
    assert_eq!(got, [(1, 0, BAR - 30, 490)], "the loop it was played in");
}
