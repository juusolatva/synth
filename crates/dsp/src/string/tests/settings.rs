//! What each setting does to a pluck and to a note that is ringing.

use super::*;

/// The level of harmonic `h` of `note` in 0.2 s of `x`.
fn harmonic(x: &[f32], note: Note, h: f32) -> f64 {
    let part = x.part(SR, Secs(0.05), Secs(0.25));
    part.amplitude(SR, Hz(h * note.hz().0)).db()
}

#[test]
fn a_new_setting_reaches_a_ringing_note() {
    let note = Note(45);
    let later = |settings: StringSettings| {
        let mut string = note.plucked(SR);
        string.play(note.hz(), Secs(0.3));
        string.set(&settings);
        string.play(note.hz(), Secs(0.3))
    };
    let open = later(StringSettings::default());
    let muted = later(StringSettings {
        mute: 1.0,
        ..StringSettings::default()
    });
    let dark = later(StringSettings {
        brightness: 0.0,
        ..StringSettings::default()
    });
    assert!((muted.rms() / open.rms()).db() < -10.0);
    let lost = harmonic(&open, note, 8.0) - harmonic(&dark, note, 8.0);
    assert!(lost > 10.0, "{lost} dB");
}

#[test]
fn the_pick_position_takes_out_its_harmonic() {
    let note = Note(40);
    let fourth = |pick_pos| {
        let mut string = string_with(SR, |s| s.pick_pos = pick_pos);
        string.pluck(note.hz().0, note.0, 0.8);
        harmonic(&string.play(note.hz(), Secs(0.25)), note, 4.0)
    };
    // a quarter of the way along there is no fourth harmonic; at an eighth it
    // is at its strongest
    let notch = fourth(0.125) - fourth(0.25);
    assert!(notch > 15.0, "{notch} dB");
}

/// The hardness, the comb and the level of 64 picks of 1000 samples.
fn picks(change: impl FnOnce(&mut StringSettings)) -> [(f32, f32); 3] {
    let mut string = string_with(SR, change);
    let mut ranges = [(f32::MAX, f32::MIN); 3];
    for _ in 0..64 {
        let pick = string.draw_pick(1000, 1.0);
        let stronger = pick.level / PICK_LEVEL;
        let hardness = (pick.cutoff_hz - 500.0) / (7000.0 * stronger * stronger);
        for (range, v) in ranges
            .iter_mut()
            .zip([hardness, pick.comb as f32, stronger])
        {
            *range = (range.0.min(v), range.1.max(v));
        }
    }
    ranges
}

/// Each range must lie in its bounds and fill most of them.
fn assert_spread(got: [(f32, f32); 3], bounds: [(f32, f32); 3]) {
    for ((low, high), (min, max)) in got.into_iter().zip(bounds) {
        assert!(low >= min - 1e-3 && high <= max + 1e-3, "{low} to {high}");
        assert!(high - low >= 0.8 * (max - min), "{low} to {high}");
    }
}

#[test]
fn unevenness_moves_hardness_position_and_level() {
    assert_spread(picks(|_| ()), [(0.6, 0.6), (140.0, 140.0), (1.0, 1.0)]);
    assert_spread(
        picks(|s| s.unevenness = 1.0),
        [(0.42, 0.78), (90.0, 190.0), (0.88, 1.12)],
    );
}

#[test]
fn a_palm_mute_softens_the_pick_and_never_brightens_the_string() {
    assert_spread(
        picks(|s| s.mute = 1.0),
        [(0.45, 0.45), (140.0, 140.0), (1.0, 1.0)],
    );
    let pole = |brightness, mute| {
        let settings = StringSettings {
            brightness,
            mute,
            ..StringSettings::default()
        };
        coeffs::Tone::new(&settings, Note(40).hz()).b48
    };
    assert_eq!(pole(0.0, 1.0), pole(0.0, 0.0));
    assert!((pole(1.0, 1.0) - 0.72).abs() < 1e-9);
    assert!((pole(1.0, 0.5) - 0.36).abs() < 1e-9);
}

#[test]
fn the_noise_of_a_pick_has_no_offset() {
    // a comb as long as the period leaves the first period bare
    let pick = Pick {
        seed: 5,
        cutoff_hz: 500.0,
        level: PICK_LEVEL,
        period: 100,
        comb: 100,
    };
    let mut burst = Burst::new(pick, SR.0);
    let noise: Vec<f32> = (0..100).map(|_| burst.next_sample()).collect();
    let mean = noise.iter().sum::<f32>() / 100.0;
    assert!(mean.abs() < 1e-3, "{mean}");
    assert!((noise.rms() - f64::from(PICK_LEVEL)).abs() < 1e-3);
}

/// The largest bend from one sample to the next.
fn roughness(x: &[f32]) -> f32 {
    x.windows(3)
        .fold(0.0, |m, w| m.max((w[2] - 2.0 * w[1] + w[0]).abs()))
}

#[test]
fn a_moved_pickup_slides_there_without_a_click() {
    let hz = Note(40).hz();
    let mut string = Note(40).plucked(SR);
    string.play(hz, Secs(1.0));
    let mut kept = string.clone();
    string.set(&StringSettings {
        pickup_pos: 0.45,
        ..StringSettings::default()
    });
    let (moved, still) = (string.play(hz, Secs(0.1)), kept.play(hz, Secs(0.1)));
    let (got, usual) = (roughness(&moved), roughness(&still));
    assert!(got < 4.0 * usual, "{got}, usual {usual}");
    assert!((string.state.pickup.value - 0.45).abs() < 1e-4);
}

#[test]
fn a_glide_past_a_semitone_designs_the_loops_again() {
    let hz = Note(40).hz();
    let mut string = Note(40).plucked(SR);
    string.play(hz, Secs(0.01));
    string.play(Hz(hz.0 * 1.05), Secs(0.01));
    assert_eq!(string.state.design_hz, hz);
    string.play(Hz(hz.0 * 2.0), Secs(0.01));
    assert_eq!(string.state.design_hz, Hz(hz.0 * 2.0));
}

#[test]
fn the_first_tick_jumps_to_its_pitch() {
    // as a pitch envelope gives it: not the pitch of the pluck
    let mut string = Note(40).plucked(SR);
    let hz = Hz(Note(40).hz().0 * 1.03);
    string.tick(hz.0, TICK);
    let want = string.state.loops[0].line(hz, SR);
    assert!((string.state.line[0].value - want).abs() < 0.01);
}

/// The darkest, the default and the brightest string, as chosen by ear.
#[test]
fn brightness_sets_the_loss_pole() {
    for (brightness, want) in [(0.0, 0.9333), (0.7, 0.28), (1.0, 0.0)] {
        let settings = StringSettings {
            brightness,
            ..StringSettings::default()
        };
        let got = Tone::new(&settings, Note(52).hz()).b48;
        assert!((got - want).abs() < 1e-3, "{brightness}: {got}");
    }
}
