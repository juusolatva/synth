//! `Command::SetRecording`: the live notes, loop passes and the end of a
//! recording as the UI is told of them.

mod common;

use common::clock::{PLAIN, Rig, Timebase};
use common::*;
use engine::{Command, Event, TransportCmd};
use project::timing::{Tick, tick_of};

const BLOCK: i64 = 64;
const PITCH: u8 = 60;

/// An event for a key of track 0.
fn heard(tick: Tick, pass: u32, vel: u8) -> Event {
    Event::LiveNote {
        tick,
        pass,
        track: 0,
        pitch: PITCH,
        vel,
    }
}

fn ended(tick: Tick, pass: u32) -> Event {
    Event::RecordingEnded { tick, pass }
}

fn wrapped(pass: u32) -> Event {
    Event::LoopWrapped { pass }
}

/// The tick of a `PLAIN` frame.
fn tick_at(frame: i64) -> Tick {
    frame.div_euclid(25)
}

/// A rig about to play and record `loop_region` of an empty song.
fn recording(loop_region: Option<(Tick, Tick)>) -> Rig {
    let mut rig = Rig::with_score(PLAIN.song(vec![], loop_region));
    rig.send(Command::SetRecording(true));
    rig.transport(TransportCmd::Play);
    rig
}

fn tap(rig: &mut Rig, vel: u8) -> Vec<Event> {
    rig.key(PITCH, vel);
    rig.run(BLOCK);
    rig.events()
}

#[test]
fn keys_are_stamped_with_the_playhead_at_their_block() {
    let mut rig = recording(None);
    rig.run(100 * BLOCK);
    rig.events();
    assert_eq!(tap(&mut rig, 90), [heard(tick_at(6400), 0, 90)]);
    rig.send(Command::NoteOff {
        track: 0,
        pitch: PITCH,
    });
    rig.run(BLOCK);
    assert_eq!(rig.events(), [heard(tick_at(6464), 0, 0)]);
}

#[test]
fn an_off_the_engine_holds_back_is_still_reported() {
    let mut rig = Rig::with_score(PLAIN.song(vec![note(0, BAR, PITCH, 100)], None));
    rig.send(Command::SetRecording(true));
    rig.transport(TransportCmd::Play);
    rig.run(10 * BLOCK);
    rig.events();
    assert_eq!(tap(&mut rig, 0), [heard(tick_at(640), 0, 0)]);
}

#[test]
fn nothing_is_reported_without_recording_transport_or_instrument() {
    let mut rig = Rig::with_score(PLAIN.song(vec![], None));
    rig.send(Command::SetRecording(true));
    rig.run(BLOCK);
    assert_eq!(tap(&mut rig, 100), [], "stopped");
    rig.transport(TransportCmd::Play);
    rig.send(Command::NoteOn {
        track: 1,
        pitch: PITCH,
        vel: 100,
    });
    rig.run(BLOCK);
    assert_eq!(rig.events(), [], "no instrument");
    rig.send(Command::SetRecording(false));
    rig.run(BLOCK);
    rig.events();
    assert_eq!(tap(&mut rig, 100), [], "not recording");
}

#[test]
fn a_key_in_the_count_in_is_stamped_before_the_start() {
    let start = BAR;
    let mut rig = Rig::with_score(PLAIN.song(vec![], None));
    rig.transport(TransportCmd::Seek(start));
    rig.send(Command::SetRecording(true));
    rig.transport(TransportCmd::PlayAfter(BAR));
    // The first block: the whole bar is left.
    assert_eq!(tap(&mut rig, 100), [heard(start - BAR, 0, 100)]);
    let lead = PLAIN.count_in_frames(BAR);
    rig.run(lead - 2 * BLOCK);
    let last = start - tick_of_frames(BLOCK);
    assert_eq!(tap(&mut rig, 0), [heard(last, 0, 0)]);
    assert_eq!(tap(&mut rig, 100), [heard(start, 0, 100)]);
}

/// The ticks in a stretch of `PLAIN` frames, as the count-in counts them.
fn tick_of_frames(frames: i64) -> Tick {
    tick_of(
        frames,
        &project::timing::tempo_segments(&[Default::default()], SR),
    )
}

#[test]
fn a_block_that_starts_by_wrapping_stamps_the_loop_start() {
    for start in [0, BEAT] {
        let mut rig = Rig::with_score(PLAIN.song(vec![], Some((start, start + BEAT))));
        rig.transport(TransportCmd::Seek(start));
        rig.send(Command::SetRecording(true));
        rig.transport(TransportCmd::Play);
        // Exactly up to the loop end: the wrap is still to come.
        rig.run(PLAIN.frame(BEAT));
        rig.events();
        let got = tap(&mut rig, 100);
        assert_eq!(got, [heard(start, 1, 100), wrapped(1)], "from {start}");
        let next = start + tick_at(BLOCK);
        assert_eq!(tap(&mut rig, 0), [heard(next, 1, 0)], "from {start}");
    }
}

#[test]
fn a_wrap_inside_a_block_comes_after_the_keys_of_that_block() {
    let end = BEAT + 1;
    let mut rig = recording(Some((0, end)));
    let before = PLAIN.frame(end) / BLOCK * BLOCK;
    rig.run(before);
    rig.events();
    assert_eq!(
        tap(&mut rig, 100),
        [heard(tick_at(before), 0, 100), wrapped(1)]
    );
    let after = tick_at(before + BLOCK - PLAIN.frame(end));
    assert_eq!(tap(&mut rig, 0), [heard(after, 1, 0)]);
}

#[test]
fn passes_count_from_the_start_of_each_recording() {
    let mut rig = recording(Some((0, BEAT)));
    let pass = PLAIN.frame(BEAT);
    rig.run(2 * pass + BLOCK);
    assert_eq!(rig.events(), [wrapped(1), wrapped(2)]);
    // Turning it on again changes nothing.
    rig.send(Command::SetRecording(true));
    rig.run(pass);
    assert_eq!(rig.events(), [wrapped(3)]);
    rig.send(Command::SetRecording(false));
    rig.run(pass);
    assert_eq!(rig.events()[1..], [wrapped(0)]);
    rig.send(Command::SetRecording(true));
    rig.run(pass);
    assert_eq!(rig.events(), [wrapped(1)]);
}

#[test]
fn stamps_follow_a_tempo_change() {
    let project = project(&[(0, 120.0), (BEAT, 240.0)], vec![], vec![], None);
    let score = compile(&project);
    let mut rig = Rig::with_score(std::sync::Arc::clone(&score));
    rig.send(Command::SetRecording(true));
    rig.transport(TransportCmd::Play);
    rig.run(500 * BLOCK);
    rig.events();
    // 24000 frames of the first tempo, then 12.5 frames a tick.
    let want = BEAT + (500 * BLOCK - 24_000) * 2 / 25;
    assert_eq!(want, tick_of(500 * BLOCK, &score.tempo));
    assert_eq!(tap(&mut rig, 100), [heard(want, 0, 100)]);
}

#[test]
fn every_way_of_ending_a_recording_reports_it_once() {
    let now = tick_at(10 * BLOCK);
    let stopped = Event::TransportStopped;
    let cases = [
        (Command::SetRecording(false), vec![ended(now, 0)]),
        (
            Command::Transport(TransportCmd::Stop),
            vec![ended(now, 0), stopped],
        ),
        (
            Command::Transport(TransportCmd::Pause),
            vec![ended(now, 0), stopped],
        ),
        (
            Command::Transport(TransportCmd::Seek(BAR)),
            vec![ended(now, 0)],
        ),
    ];
    for (cmd, want) in cases {
        let name = format!("{cmd:?}");
        let mut rig = recording(None);
        rig.key(PITCH, 100);
        rig.run(10 * BLOCK);
        rig.events();
        rig.send(cmd);
        rig.run(BLOCK);
        assert_eq!(rig.events(), want, "{name}");
        // The held key's release is not part of it, and nothing ends twice.
        rig.send(Command::SetRecording(false));
        rig.transport(TransportCmd::Stop);
        rig.key(PITCH, 0);
        rig.run(BLOCK);
        let rest = rig.events();
        assert!(rest.iter().all(|e| *e == stopped), "{name}: {rest:?}");
    }
}

#[test]
fn a_stop_in_the_count_in_ends_before_the_start() {
    let mut rig = Rig::with_score(PLAIN.song(vec![], None));
    rig.send(Command::SetRecording(true));
    rig.transport(TransportCmd::PlayAfter(BAR));
    rig.run(100 * BLOCK);
    let left = rig.handle.shared.count_in_ticks();
    assert!(left > 0);
    rig.events();
    rig.transport(TransportCmd::Stop);
    rig.run(BLOCK);
    assert_eq!(rig.events(), [ended(-left, 0), Event::TransportStopped]);
}

/// What one render of [`session`] produced.
struct Take {
    audio: Vec<u32>,
    events: Vec<Event>,
}

/// What happens at the start of block `block` of the session.
fn step(rig: &mut Rig, block: i64) {
    let base = Timebase {
        bpm: 171.0,
        ..PLAIN
    };
    match block {
        0 => {
            let notes = vec![note(0, 480, 48, 100), note(960, 480, 55, 90)];
            rig.send(Command::SetScore(base.song(notes, Some((0, BAR / 2)))));
            rig.send(Command::SetMetronome {
                on: true,
                beat_ticks: 960,
                beats_per_bar: 4,
            });
            rig.send(Command::SetRecording(true));
            rig.transport(TransportCmd::PlayAfter(BAR / 4));
        }
        1500 => rig.send(Command::SetRecording(false)),
        1600 => rig.send(Command::SetRecording(true)),
        1900 => rig.transport(TransportCmd::Stop),
        1910 => rig.transport(TransportCmd::PlayAfter(BEAT)),
        2300 => rig.transport(TransportCmd::Pause),
        b if b % 37 == 5 => rig.key(64 + (b % 5) as u8, 100),
        b if b % 37 == 23 => rig.key(64 + ((b - 18) % 5) as u8, 0),
        _ => {}
    }
}

/// Renders the session in callbacks of `size` frames, with each step at its
/// exact block boundary. The synth, not the log, makes the sound.
fn session(size: i64) -> Take {
    const BLOCKS: i64 = 2500;
    let mut rig = Rig::new(SR);
    let synth = engine::synth::SynthInstrument::new(SR as f32, engine::synth::SynthPatch::sine());
    rig.send(common::rig::instrument_cmd(0, synth));
    let mut take = Take {
        audio: Vec::new(),
        events: Vec::new(),
    };
    let mut frame = 0;
    while frame < BLOCKS * BLOCK {
        if frame % BLOCK == 0 {
            step(&mut rig, frame / BLOCK);
        }
        // Stop at the next block with something to do.
        let mut n = size.min(BLOCKS * BLOCK - frame);
        let mut next = frame / BLOCK + 1;
        while next * BLOCK < frame + n && !has_step(next) {
            next += 1;
        }
        if has_step(next) {
            n = n.min(next * BLOCK - frame);
        }
        take.audio.extend(rig.run(n).iter().map(|x| x.to_bits()));
        take.events.extend(rig.events());
        frame += n;
    }
    take
}

fn has_step(block: i64) -> bool {
    matches!(block % 37, 5 | 23) || matches!(block, 0 | 1500 | 1600 | 1900 | 1910 | 2300)
}

#[test]
fn audio_and_events_are_the_same_for_any_callback_size() {
    let want = session(BLOCK);
    let has = |pred: fn(&Event) -> bool| want.events.iter().any(pred);
    assert!(has(
        |e| matches!(e, Event::LiveNote { tick, .. } if *tick < 0)
    ));
    assert!(has(|e| matches!(e, Event::LiveNote { pass: 2.., .. })));
    assert!(has(|e| matches!(e, Event::LoopWrapped { pass: 2.. })));
    assert!(has(|e| matches!(e, Event::RecordingEnded { .. })));
    let stops = want
        .events
        .iter()
        .filter(|e| **e == Event::TransportStopped);
    assert_eq!(stops.count(), 2, "stopped, restarted and paused");
    assert!(want.audio.iter().any(|&x| f32::from_bits(x) != 0.0));
    for size in [1, 17, 512, 1021] {
        let got = session(size);
        assert_eq!(got.events, want.events, "events at {size}");
        assert!(got.audio == want.audio, "audio at {size}");
    }
}
