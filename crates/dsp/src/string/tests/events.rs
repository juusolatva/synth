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
