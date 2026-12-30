//! Note events must not click. Each test looks at what the event itself does,
//! as the pick is far louder than any step a cut would leave.

use super::*;

/// The old output leaves in even steps from `last` and is gone after 2 ms.
fn assert_ramps_out(old: &[f32], last: f32) {
    assert!(last.abs() > 0.005, "too quiet to tell: {last}");
    let joined = [&[last], old].concat();
    let step = joined.max_step();
    assert!(step <= 1.05 * last.abs() / 95.0, "{step} from {last}");
    assert_eq!(old[96..].peak(), 0.0);
}

/// A low note that has rung a while, and its last sample.
fn ringing_low() -> (StringVoice, f32) {
    let mut string = Note(40).plucked(SR);
    // 4803 frames: off the tick grid
    let before = string.play(Note(40).hz(), Secs(4803.0 / SR.0));
    (string, before[before.len() - 1])
}

#[test]
fn a_hushed_string_fades_within_2_ms() {
    let (mut string, last) = ringing_low();
    string.hush();
    let fade = string.play(Note(40).hz(), Secs(0.005));
    assert_ramps_out(&fade, last);
    assert!(string.is_asleep());
}

#[test]
fn a_jump_to_another_note_fades_the_old_one_beside_the_new() {
    let (mut string, last) = ringing_low();
    let mut alone = string.clone();
    alone.reset();
    string.hush();
    let play = |string: &mut StringVoice| {
        string.pluck(Note(76).hz().0, 76, 0.8);
        string.play(Note(76).hz(), Secs(0.005))
    };
    let (both, new) = (play(&mut string), play(&mut alone));
    let old: Vec<f32> = both.iter().zip(&new).map(|(b, n)| b - n).collect();
    assert_ramps_out(&old, last);
}

/// Where the two lines and the pickup are.
fn places(string: &StringVoice) -> [f32; 3] {
    let st = &string.state;
    [st.line[0].value, st.line[1].value, st.pickup.value]
}

fn advance(string: &mut StringVoice, frames: usize) -> [f32; 3] {
    for _ in 0..frames {
        string.next_sample();
    }
    places(string)
}

#[test]
fn a_legato_jump_ramps_the_length_over_the_tick() {
    for (from, to) in [(40, 76), (76, 40), (52, 53)] {
        let hz = Note(to).hz();
        let mut string = Note(from).plucked(SR);
        string.play(Note(from).hz(), Secs(0.5));
        string.legato(to);
        let start = places(&string);
        string.tick(hz.0, TICK);
        assert_eq!(places(&string), start);
        let half = advance(&mut string, TICK / 2);
        let end = advance(&mut string, TICK / 2);
        for k in 0..3 {
            let way = end[k] - start[k];
            assert!(way.abs() > 1e-3, "{from} to {to}, {k}: {way}");
            let at = (half[k] - start[k]) / way;
            assert!((at - 0.5).abs() < 0.01, "{from} to {to}, {k}: {at}");
        }
        assert!((end[0] - string.state.loops[0].line(hz, SR)).abs() < 0.01);
        // still sounding, if thinned out where the old wave meets the new comb
        assert!(string.play(hz, Secs(0.1))[2400..].rms() > 0.001);
    }
}

#[test]
fn a_release_damps_the_loops_gradually() {
    let hz = Note(45).hz();
    let mut string = Note(45).plucked(SR);
    string.play(hz, Secs(0.5));
    let Coeffs { held, released, .. } = string.state.loops[0];
    let moved = |string: &StringVoice| (held - string.state.gain[0]) / (held - released);
    string.release();
    string.next_sample();
    let first = moved(&string);
    assert!(first > 0.0 && first < 0.01, "{first}");
    string.play(hz, Secs(0.05));
    assert!(moved(&string) > 0.99);
}

/// How far the pickup sits from the bridge, in samples of travel.
fn pickup_delay(string: &StringVoice) -> f32 {
    let [line, _, share] = places(string);
    line * share
}

/// Moves to `to` by legato and glides there as the engine does. The delay of
/// the pickup at every tick of the glide, the first before it.
fn glide(string: &mut StringVoice, from: Note, to: Note) -> Vec<f32> {
    string.legato(to.0);
    let mut delays = vec![pickup_delay(string)];
    let mut pitch = f32::from(from.0);
    for _ in 0..SR.frames(Secs(0.5)) / TICK {
        pitch += (f32::from(to.0) - pitch) * TICK as f32 / (0.05 * SR.0);
        string.tick(crate::pitch::midi_to_hz(pitch), TICK);
        advance(string, TICK);
        delays.push(pickup_delay(string));
    }
    delays
}

/// The pickup is screwed to the guitar: a finger that bends a string or slides
/// along it does not move it. When it moved, the bend was noisy.
#[test]
fn a_bend_on_one_string_leaves_the_pickup_where_it_is() {
    for (from, to) in [(64, 66), (74, 76), (47, 45), (40, 43)] {
        let mut string = Note(from).plucked(SR);
        string.play(Note(from).hz(), Secs(0.05));
        let delays = glide(&mut string, Note(from), Note(to));
        for delay in &delays {
            let moved = (delay - delays[0]).abs();
            assert!(moved < 0.1, "{from} to {to}: {moved} samples");
        }
    }
}

/// The tone of a note must not depend on the notes that led to it.
#[test]
fn a_note_reached_by_legato_has_the_pickup_of_a_plucked_one() {
    for (from, to) in [(58, 61), (45, 69), (76, 40), (28, 31), (40, 88), (64, 66)] {
        let mut string = Note(from).plucked(SR);
        string.play(Note(from).hz(), Secs(0.05));
        let delays = glide(&mut string, Note(from), Note(to));
        let mut plucked = Note(to).plucked(SR);
        plucked.play(Note(to).hz(), Secs(0.05));
        let (got, want) = (delays[delays.len() - 1], pickup_delay(&plucked));
        assert!(
            (got - want).abs() < 0.02 * want,
            "{from} to {to}: {got} {want}"
        );
        // on the way there it moves smoothly
        let step = delays.windows(2).map(|w| (w[1] - w[0]).abs());
        let most = step.fold(0.0, f32::max);
        assert!(most < 1.0, "{from} to {to}: {most} samples in a tick");
    }
}

#[test]
fn a_pluck_after_a_legato_change_forgets_it() {
    let mut string = Note(58).plucked(SR);
    string.play(Note(58).hz(), Secs(0.05));
    glide(&mut string, Note(58), Note(61));
    string.pluck(Note(61).hz().0, 61, 0.8);
    string.play(Note(61).hz(), Secs(0.01));
    let mut fresh = Note(61).plucked(SR);
    fresh.play(Note(61).hz(), Secs(0.01));
    assert_eq!(places(&string), places(&fresh));
}

/// Picks that follow within one period: the feedback dips and comes back over
/// 1 ms each way, from wherever the last pick left it.
#[test]
fn a_pick_during_the_dip_of_the_last_does_not_step_the_feedback() {
    let pick = Pick {
        seed: 1,
        cutoff_hz: 4000.0,
        level: 1.0,
        period: 400,
        comb: 50,
    };
    for again in [20, 200, 430] {
        let mut refeed = Refeed::default();
        refeed.start(&pick, SR);
        let mut gains = vec![1.0];
        for i in 0..1000 {
            if i == again {
                refeed.start(&pick, SR);
            }
            gains.push(refeed.next());
        }
        let step = gains.max_step();
        assert!(step < 1.01 * (1.0 - REFEED) / 48.0, "{again}: {step}");
        let least = gains.iter().copied().fold(1.0, f32::min);
        assert_eq!((least, gains[1000]), (REFEED, 1.0));
    }
}

/// A picked string, ringing on, hushed under a fading tail, picked once more
/// and released, in calls of `sizes` in turn.
fn eventful(sizes: &[usize]) -> Vec<u32> {
    let _ftz = FtzGuard::new();
    let mut string = string_with(SR, |s| s.feedback = 1.0);
    let mut out = Vec::new();
    let mut sizes = sizes.iter().cycle();
    for tick in 0..4000 {
        match tick {
            0 | 2500 => string.pluck(110.0, 45, 0.8),
            2700 => {
                string.hush();
                string.pluck(196.0, 55, 0.6);
            }
            3300 => string.release(),
            _ => {}
        }
        string.tick(if tick < 2700 { 110.0 } else { 196.0 }, TICK);
        let mut frames = [0.0; TICK];
        let mut left = &mut frames[..];
        while !left.is_empty() {
            let size = (*sizes.next().expect("a cycle")).min(left.len());
            let (now, rest) = left.split_at_mut(size);
            string.next_samples(now);
            left = rest;
        }
        out.extend(frames.map(f32::to_bits));
    }
    out
}

#[test]
fn samples_do_not_depend_on_how_they_are_split() {
    let one_by_one = eventful(&[1]);
    assert!(one_by_one.iter().any(|&bits| bits != 0));
    for sizes in [&[TICK][..], &[5, 1, 7], &[3]] {
        assert!(eventful(sizes) == one_by_one, "calls of {sizes:?}");
    }
}
