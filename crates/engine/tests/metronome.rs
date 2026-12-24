//! The click: where it lands, how it sounds, and that it stays out of the
//! mix it is added to.

mod common;

use std::sync::Arc;

use common::clock::{PLAIN, Rig, Timebase};
use common::*;
use dsp::db::db_to_gain;
use engine::{Command, TransportCmd};
use project::compile::Score;
use project::ids::{ParamId, strip};
use project::timing::{Tick, frame_of};

const BLOCK: i64 = 64;

/// A signature as `SetMetronome` takes it.
#[derive(Clone, Copy)]
struct Signature {
    beat_ticks: u32,
    beats_per_bar: u8,
}

const FOUR_FOUR: Signature = Signature {
    beat_ticks: 960,
    beats_per_bar: 4,
};

fn metronome(on: bool, signature: Signature) -> Command {
    Command::SetMetronome {
        on,
        beat_ticks: signature.beat_ticks,
        beats_per_bar: signature.beats_per_bar,
    }
}

/// An empty song with the click on.
fn clicking(signature: Signature, loop_region: Option<(Tick, Tick)>) -> Rig {
    let mut rig = Rig::with_score(PLAIN.song(vec![], loop_region));
    rig.send(metronome(true, signature));
    rig
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Heard {
    Accent,
    Plain,
}

use Heard::{Accent, Plain};

/// The clicks in `out`: the frame each starts at, with the limiter latency
/// taken off, and which of the two tones it is.
fn clicks(rig: &Rig, out: &[f32]) -> Vec<(i64, Heard)> {
    let latency = rig.engine.latency_frames();
    let mut found = Vec::new();
    let mut i = 0;
    while i < out.len() {
        if out[i] == 0.0 {
            i += 1;
            continue;
        }
        // A click starts at a zero sample: the sine's phase and envelope.
        let start = i - 1;
        let click = &out[start..out.len().min(start + 960)];
        // Samples that are exactly zero would hide a sign change.
        let signs: Vec<bool> = click
            .iter()
            .filter(|&&x| x != 0.0)
            .map(|&x| x > 0.0)
            .collect();
        let crossings = signs.windows(2).filter(|w| w[0] != w[1]).count();
        // 20 ms of 1.5 kHz crosses zero 60 times, of 1 kHz 40 times.
        let heard = if crossings > 50 { Accent } else { Plain };
        found.push(((start - latency) as i64, heard));
        i = start + 960;
    }
    found
}

fn at_beats(beats: &[(Tick, Heard)]) -> Vec<(i64, Heard)> {
    beats
        .iter()
        .map(|&(tick, heard)| (PLAIN.frame(tick), heard))
        .collect()
}

#[test]
fn a_click_on_every_beat_with_an_accent_on_each_bar() {
    let mut rig = clicking(FOUR_FOUR, None);
    rig.transport(TransportCmd::Play);
    let out = rig.run(PLAIN.frame(5 * BEAT));
    let want = at_beats(&[
        (0, Accent),
        (BEAT, Plain),
        (2 * BEAT, Plain),
        (3 * BEAT, Plain),
        (4 * BEAT, Accent),
    ]);
    assert_eq!(clicks(&rig, &out), want);
}

#[test]
fn six_eight_clicks_on_the_eighths() {
    let six_eight = Signature {
        beat_ticks: 480,
        beats_per_bar: 6,
    };
    let mut rig = clicking(six_eight, None);
    rig.transport(TransportCmd::Play);
    let out = rig.run(PLAIN.frame(7 * 480));
    let mut want = vec![(0, Accent)];
    want.extend((1..6).map(|beat| (beat * 480, Plain)));
    want.push((6 * 480, Accent));
    assert_eq!(clicks(&rig, &out), at_beats(&want));
}

#[test]
fn clicks_follow_a_loop_wrap() {
    // The wrap falls on a block boundary, then inside a block.
    for end in [2 * BEAT + 480, 2 * BEAT + 481] {
        let mut rig = clicking(FOUR_FOUR, Some((0, end)));
        rig.transport(TransportCmd::Play);
        let out = rig.run(2 * PLAIN.frame(end) - BLOCK);
        let pass = [(0, Accent), (BEAT, Plain), (2 * BEAT, Plain)];
        let want: Vec<_> = [0, end]
            .iter()
            .flat_map(|&from| pass.map(|(tick, heard)| (from + tick, heard)))
            .collect();
        assert_eq!(clicks(&rig, &out), at_beats(&want), "loop end {end}");
    }
}

#[test]
fn the_count_in_clicks_up_to_the_start() {
    // From the start, and from the middle of a beat in the second bar, with a
    // bar of whole blocks and with one that has to be rounded up.
    let odd = Timebase { bpm: 97.0, ..PLAIN };
    let starts = [0, BAR + BEAT + 480];
    for (base, start) in [PLAIN, odd]
        .into_iter()
        .flat_map(|b| starts.map(|s| (b, s)))
    {
        let mut rig = Rig::with_score(base.song(vec![], None));
        rig.send(metronome(true, FOUR_FOUR));
        rig.transport(TransportCmd::Seek(start));
        rig.transport(TransportCmd::PlayAfter(BAR));
        let lead = base.count_in_frames(BAR);
        let out = rig.run(lead + base.frame(BEAT));
        // Every beat from a bar before the start to a beat after it.
        let want: Vec<_> = (-4..=8)
            .map(|beat| beat * BEAT)
            .filter(|&tick| tick >= start - BAR && tick < start + BEAT)
            .map(|tick| {
                let heard = if tick.rem_euclid(BAR) == 0 {
                    Accent
                } else {
                    Plain
                };
                (lead + base.frame(tick) - base.frame(start), heard)
            })
            .collect();
        assert!(want.len() >= 5, "{want:?}");
        assert_eq!(clicks(&rig, &out), want, "{} from {start}", base.bpm);
    }
}

/// A song that slows from 120 to 97 bpm after two beats.
fn slowing() -> Arc<Score> {
    let tempo = [(0, 120.0), (2 * BEAT, 97.0)];
    compile(&project(&tempo, vec![], vec![], None))
}

#[test]
fn clicks_follow_a_tempo_change() {
    let score = slowing();
    let mut rig = Rig::with_score(Arc::clone(&score));
    rig.send(metronome(true, FOUR_FOUR));
    rig.transport(TransportCmd::Play);
    let out = rig.run(frame_of(5 * BEAT, &score.tempo));
    let want: Vec<_> = (0..5)
        .map(|beat| {
            let heard = if beat % 4 == 0 { Accent } else { Plain };
            (frame_of(beat * BEAT, &score.tempo), heard)
        })
        .collect();
    assert_eq!(clicks(&rig, &out), want);
}

#[test]
fn the_count_in_takes_the_tempo_of_the_position() {
    let score = slowing();
    let mut rig = Rig::with_score(Arc::clone(&score));
    rig.send(metronome(true, FOUR_FOUR));
    rig.transport(TransportCmd::Seek(4 * BEAT));
    rig.transport(TransportCmd::PlayAfter(BAR));
    // A bar at 97 bpm, although the song starts at 120.
    let slow = Timebase { bpm: 97.0, ..PLAIN };
    let lead = slow.count_in_frames(BAR);
    let out = rig.run(lead + BLOCK * 20);
    // Its beats, the ones before the tempo change included, are spaced as in
    // the stretch the position is in.
    let here = &score.tempo[1..];
    let position = frame_of(4 * BEAT, here);
    let want: Vec<_> = (0..=4)
        .map(|beat| {
            let heard = if beat % 4 == 0 { Accent } else { Plain };
            (lead + frame_of(beat * BEAT, here) - position, heard)
        })
        .collect();
    assert_eq!(clicks(&rig, &out), want);
}

#[test]
fn no_click_while_off_or_stopped() {
    let mut rig = clicking(FOUR_FOUR, None);
    let stopped = rig.run(PLAIN.frame(2 * BEAT));
    assert!(stopped.iter().all(|&x| x == 0.0));
    rig.send(metronome(false, FOUR_FOUR));
    rig.transport(TransportCmd::Play);
    let off = rig.run(PLAIN.frame(2 * BEAT));
    assert!(off.iter().all(|&x| x == 0.0));
}

#[test]
fn a_click_rings_out_when_turned_off() {
    let mut whole = clicking(FOUR_FOUR, None);
    whole.transport(TransportCmd::Play);
    let want = whole.run(2048);
    let mut cut = clicking(FOUR_FOUR, None);
    cut.transport(TransportCmd::Play);
    let mut got = cut.run(BLOCK);
    cut.send(metronome(false, FOUR_FOUR));
    cut.transport(TransportCmd::Stop);
    got.extend(cut.run(2048 - BLOCK));
    assert!(want.iter().any(|&x| x != 0.0));
    assert_eq!(got, want);
}

#[test]
fn the_click_ignores_the_master_fader_and_the_meter() {
    let level = |fader_db: f32| {
        let mut rig = clicking(FOUR_FOUR, None);
        rig.send(Command::SetParam {
            id: ParamId::master(strip::FADER_DB),
            value: fader_db,
        });
        rig.send(Command::SettleMixer);
        rig.transport(TransportCmd::Play);
        let out = rig.run(PLAIN.frame(BEAT));
        let peak = out.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        let metered = rig.handle.shared.meters.master().take().peak_l;
        assert_eq!(metered, 0.0, "not in the meter");
        peak
    };
    let peak = level(0.0);
    let full = db_to_gain(-12.0);
    assert!(peak <= full && peak > 0.8 * full, "{peak}");
    assert_eq!(level(-60.0).to_bits(), peak.to_bits());
}

#[test]
fn a_tiny_beat_is_taken_as_a_sixty_fourth() {
    let tiny = Signature {
        beat_ticks: 0,
        beats_per_bar: 0,
    };
    let mut rig = clicking(tiny, None);
    rig.transport(TransportCmd::Play);
    let out = rig.run(PLAIN.frame(BEAT));
    assert!(out.iter().any(|&x| x != 0.0));
    assert!(out.iter().all(|x| x.abs() <= 1.0));
}

#[test]
fn the_handle_reports_the_limiter_latency() {
    let rig = Rig::new(SR);
    let latency = rig.handle.limiter_latency_frames();
    assert!(latency > 0);
    assert_eq!(latency as usize, rig.engine.latency_frames());
    assert_eq!(rig.handle.shared.output_latency_frames(), 0, "not known");
}
