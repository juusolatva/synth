//! What note events and patch changes do to a sounding string voice.

use super::*;

/// The frame of the untouched copy, in the block after `lead`, where it is
/// furthest from 0: a jump there is the hardest to hide.
fn loudest_frame(make: &dyn Fn() -> SynthInstrument) -> u16 {
    let out = play(&mut make(), &[], BLOCK as f32 / SR);
    // Not the first: the step into it is measured.
    let loudest = (1..BLOCK).max_by(|&a, &b| out[a].abs().total_cmp(&out[b].abs()));
    loudest.expect("a block") as u16
}

/// Plays `event` into one of two equal instruments, at the frame where their
/// output is loudest, and asserts that the two part without a step.
fn assert_no_click(
    make: &dyn Fn() -> SynthInstrument,
    event: NoteEvent,
    change: Option<SynthPatch>,
) {
    let frame = loudest_frame(make);
    let (mut same, mut changed) = (make(), make());
    if let Some(patch) = change {
        changed.set_patch(&patch);
    }
    let old = play(&mut same, &[], 0.01);
    let new = play(&mut changed, &[TimedEvent { frame, event }], 0.01);
    let at = usize::from(frame);
    let loud = old[at].abs();
    assert!(loud > 0.02, "nothing to click from: {loud}");
    let apart: Vec<f32> = new.iter().zip(&old).map(|(a, b)| a - b).collect();
    let step = max_step(&apart[at - 1..at + 8]);
    assert!(step < 0.25 * loud, "a step of {step} beside {loud}");
}

/// An instrument with `note` held for a quarter of a second.
fn held(patch: SynthPatch, note: u8) -> impl Fn() -> SynthInstrument {
    move || {
        let mut s = synth(patch);
        play(&mut s, &[on(note, 127)], 0.25);
        s
    }
}

fn key(pitch: u8) -> NoteEvent {
    NoteEvent::On { pitch, vel: 127 }
}

/// A new note with a soft pick, whose own noise starts too smoothly to pass
/// for a click. `vel_sens` is 0, so it is as loud as a hard one.
fn soft(pitch: u8) -> NoteEvent {
    NoteEvent::On { pitch, vel: 1 }
}

#[test]
fn a_steal_does_not_click() {
    let mono = string_with(|p| p.voices = 1);
    assert_no_click(&held(mono, 45), soft(64), None);
}

#[test]
fn a_change_from_oscillators_to_string_does_not_click() {
    // A sine: a saw's own wrap would be a step between the two copies.
    let sine = SynthPatch {
        voices: 1,
        ..SynthPatch::sine()
    };
    let string = string_with(|p| p.voices = 1);
    assert_no_click(&held(sine, 45), soft(64), Some(string));
    assert_no_click(&held(sine, 45), soft(45), Some(string));
}

#[test]
fn a_change_from_string_to_oscillators_does_not_click() {
    let string = string_with(|p| p.voices = 1);
    let sine = SynthPatch {
        voices: 1,
        ..SynthPatch::sine()
    };
    assert_no_click(&held(string, 45), soft(64), Some(sine));
}

/// With a new source that is silent, only the old output is left: a straight
/// line to 0 over 2 ms, on past the end of its block.
#[test]
fn the_old_source_fades_over_the_whole_2_ms() {
    let mut silent = SynthPatch::sine();
    silent.voices = 1;
    silent.oscs[0].level = 0.0;
    let mut s = held(string_with(|p| p.voices = 1), 45)();
    // The level's own glide to 0 is over before the switch.
    s.set_patch(&string_with(|p| {
        p.voices = 1;
        p.oscs[0].level = 0.0;
    }));
    play(&mut s, &[], 0.2);
    s.set_patch(&silent);
    let out = play(&mut s, &[on(64, 127)], 0.01);
    let step = out[0] - out[1];
    let frames = (0.002 * SR) as usize;
    let straight = |w: &[f32]| (w[0] - w[1] - step).abs() < 0.05 * step.abs();
    assert!(step.abs() > 2e-5, "nothing to fade: {step}");
    assert!(out[..frames].windows(2).all(straight));
    assert_eq!(peak(&out[frames..]), 0.0);
}

/// Twice the same note: the string rings on under the new pick.
#[test]
fn the_same_note_again_rings_on() {
    let mut s = synth(string_patch());
    play(&mut s, &[on(52, 127)], 0.25);
    let out = play(&mut s, &[on(52, 127)], 0.25);
    assert_eq!(s.active_voices(), 1);
    assert!(max_step(&out) < peak(&out));
}

#[test]
fn a_held_note_keeps_its_source_until_the_next_start() {
    let mut s = synth(string_with(|p| p.string.voice.decay_s = 0.5));
    play(&mut s, &[on(52, 127)], 0.1);
    s.set_patch(&SynthPatch::sine());
    let later = play(&mut s, &[], 1.5);
    let (early, late) = later.split_at(later.len() / 2);
    assert!(rms(late) < 0.5 * rms(early), "still the dying string");
    let sine = play(&mut s, &[on(52, 127)], 0.5);
    let off = cents_off(&sine[(0.1 * SR) as usize..], SR, 52);
    assert!(off.abs() < 1.0);
    assert!((peak(&sine) - VOICE_GAIN).abs() < 0.01, "{}", peak(&sine));
}

fn mono_legato() -> SynthInstrument {
    synth(string_with(|p| {
        p.voices = 1;
        p.legato = true;
    }))
}

#[test]
fn legato_moves_the_string_without_a_pick() {
    let mut s = mono_legato();
    let before = play(&mut s, &[on(52, 127)], 0.5);
    let after = play(&mut s, &[on(57, 127)], 1.0);
    let last = |x: &[f32]| rms(&x[x.len() - 4800..]);
    assert!(rms(&after[..4800]) < 1.2 * last(&before), "no new attack");
    let off = cents_off(&after[(0.3 * SR) as usize..], SR, 57);
    assert!(off.abs() < 2.0, "{off} cents");
}

#[test]
fn a_return_without_legato_picks_again() {
    let mut s = synth(string_with(|p| p.voices = 1));
    play(&mut s, &[on(52, 127)], 1.0);
    let other = play(&mut s, &[on(57, 127)], 1.0);
    let back = play(&mut s, &[off(57)], 0.5);
    assert!(peak(&back[..4800]) > 1.5 * peak(&other[other.len() - 4800..]));
    let off = cents_off(&back[(0.1 * SR) as usize..], SR, 52);
    assert!(off.abs() < 2.0, "{off} cents");
}

#[test]
fn release_damps_the_string() {
    let long = string_with(|p| p.amp_env.release_s = 5.0);
    let after = |events: &[TimedEvent]| {
        let mut s = synth(long);
        play(&mut s, &[on(52, 127)], 0.2);
        rms(&play(&mut s, events, 0.5)[(0.3 * SR) as usize..])
    };
    assert!(after(&[off(52)]) < 0.05 * after(&[]));
}

/// A sounding note picked and let go in one frame: the pick waits for the
/// next frame, so the release has to reach the string again after it.
#[test]
fn a_note_released_before_its_pick_is_damped_too() {
    let after = |events: &[TimedEvent]| {
        let mut s = synth(string_with(|p| p.amp_env.release_s = 5.0));
        play(&mut s, &[on(52, 127)], 0.2);
        rms(&play(&mut s, events, 0.5)[(0.3 * SR) as usize..])
    };
    assert!(after(&[on(52, 127), off(52)]) < 0.05 * after(&[on(52, 127)]));
}

#[test]
fn a_pick_between_two_ticks_sounds_on_its_own_frame() {
    let mut s = synth(string_with(|p| p.voices = 1));
    play(&mut s, &[on(45, 127)], 0.25);
    let late = TimedEvent {
        frame: 5,
        event: key(64),
    };
    let out = play(&mut s, &[late], 0.01);
    // Until the next tick there would be only the straight fade of the old.
    let bend = |w: &[f32]| (w[2] - 2.0 * w[1] + w[0]).abs();
    let most = out[5..16].windows(3).map(bend).fold(0.0, f32::max);
    assert!(most > 0.005, "{most}");
}

fn drum_hit(sustain: f32, events: &[NoteEvent]) -> Vec<f32> {
    let pad = PadConfig {
        note: 36,
        tune: 45,
        choke: 0,
        patch: string_with(|p| {
            p.amp_env.sustain = sustain;
            p.amp_env.decay_s = 2.0;
            p.amp_env.release_s = 2.0;
        }),
    };
    let mut kit = DrumKit::new(SR, &[pad]);
    let timed = |event| TimedEvent { frame: 0, event };
    let mut left = Vec::new();
    for block in 0..blocks(0.5) {
        let mut out = StereoBuf::SILENT;
        let first: Vec<TimedEvent> = match block {
            0 => vec![timed(key(36))],
            8 => events.iter().copied().map(timed).collect(),
            _ => Vec::new(),
        };
        kit.render(&first, &mut out);
        left.extend(out.l);
    }
    left
}

#[test]
fn a_one_shot_drum_string_ignores_the_release() {
    let lift = [NoteEvent::Off { pitch: 36 }];
    assert_eq!(drum_hit(0.0, &lift), drum_hit(0.0, &[]));
    let tail = |x: Vec<f32>| rms(&x[(0.3 * SR) as usize..]);
    assert!(tail(drum_hit(1.0, &lift)) < 0.1 * tail(drum_hit(1.0, &[])));
}
