//! The strike itself: the tip's contact, a burst from the edge and a low
//! knock.

use std::f32::consts::{PI, TAU};

use super::modes::{self, Mode};
use super::{CYMBAL_SEED, SR, Stereo, Strike, biquad, db, energy, gauss, pan, unit};
use crate::biquad::BiquadKind;
use crate::noise::WhiteNoise;

const CONTACT_MODES: usize = 600;
const KNOCK_MODES: usize = 44;
const THUD_MODES: usize = 8;
/// How long the edge burst is calculated.
const BURST_S: f32 = 0.15;
/// The knock comes up after the stick.
const KNOCK_AT_S: f32 = 0.004;

/// The contact (short-lived modes and the edge burst) and the knock.
pub(super) fn render(strike: &mut Strike) -> [Stereo; 2] {
    // the same modes at every hit, as a strike point gives
    let mut fixed = WhiteNoise::new(CYMBAL_SEED ^ 0x0F0F);
    let mut contact = contact(&mut fixed, strike);
    add_burst(&mut contact, strike);
    let knock = knock(&mut fixed, strike);
    [contact, knock]
}

/// The spectrum of the tip's contact, which lasts `touch_s`.
fn pulse(hz: f32, touch_s: f32) -> f32 {
    let u = hz * touch_s;
    if (u - 1.0).abs() < 1e-3 {
        return 0.5;
    }
    let s = if u < 1e-3 {
        1.0
    } else {
        (PI * u).sin() / (PI * u)
    };
    (s / (1.0 - u * u)).abs()
}

fn contact(fixed: &mut WhiteNoise, strike: &mut Strike) -> Stereo {
    let level = strike.level;
    // longer, so darker, when soft
    let touch = 0.00012 * db(-0.45 * level);
    let amp = db(level * 0.9);
    let mut modes: Vec<Mode> = (0..CONTACT_MODES)
        .map(|i| {
            let u = (i as f32 + unit(fixed)) / CONTACT_MODES as f32;
            let hz = 1100.0 * (17_000.0f32 / 1100.0).powf(u.powf(0.75));
            let t60 =
                (0.050 * (4000.0 / hz).powf(0.4) * 2f32.powf(gauss(fixed))).clamp(0.012, 0.15);
            // equal power per hertz up to 8 kHz, more above
            let per_hz = (hz / 6000.0).powf(0.9).min(2.0);
            let k = amp * pulse(hz, touch) * per_hz * db(3.0 * strike.rng.next_sample());
            // bending waves: low arrives later
            let delay = 0.0009 * (1000.0 / hz).sqrt() * (0.6 + 0.8 * unit(fixed));
            Mode {
                hz,
                t60,
                rise_s: 0.0,
                rise: 0.0,
                gain: pan(fixed, k),
                phase: 0.6 * strike.rng.next_sample(),
                start: (delay * SR) as usize,
            }
        })
        .collect();
    modes::render(&mut modes, strike.frames)
}

/// The edge: a spiky burst and a short tail above 11 kHz, scaled to the modes.
fn add_burst(contact: &mut Stereo, strike: &mut Strike) {
    let level = strike.level;
    let burst_rms = (energy(contact, 0.0, 0.003) / (0.003 * SR) / 2.0).sqrt();
    let rng = &mut strike.rng;
    for ch in 0..2 {
        let mut hp = [
            biquad(BiquadKind::HighPass, 4500.0, 0.7),
            biquad(BiquadKind::HighPass, 11_000.0, 0.7),
        ];
        for (i, o) in contact.iter_mut().take((BURST_S * SR) as usize).enumerate() {
            let t = i as f32 / SR;
            let a = hp[0].process(rng.next_sample());
            let b = hp[1].process(rng.next_sample());
            let grain = 1.0 + 1.5 * (rng.next_sample().max(0.6) - 0.6) / 0.4;
            o[ch] += burst_rms
                * db(level * 0.5)
                * (1.4 * a * grain * (-t / 0.0012).exp()
                    + 3.0 * b * (-t / 0.0025).exp()
                    + 4.5 * b * (-t / 0.028).exp());
        }
    }
}

/// Heavily damped low mids, and a few lower ones that ring a little longer.
fn knock(fixed: &mut WhiteNoise, strike: &mut Strike) -> Stereo {
    let level = strike.level;
    let start = (KNOCK_AT_S * SR) as usize;
    let mut modes: Vec<Mode> = (0..KNOCK_MODES)
        .map(|i| {
            let u = (i as f32 + unit(fixed)) / KNOCK_MODES as f32;
            Mode {
                hz: 300.0 * (1100.0f32 / 300.0).powf(u),
                t60: 0.075 * 2f32.powf(0.4 * gauss(fixed)),
                rise_s: 0.009,
                rise: 1.0,
                gain: pan(fixed, db(level * 0.7)),
                phase: TAU * unit(&mut strike.rng),
                start,
            }
        })
        .collect();
    modes.extend((0..THUD_MODES).map(|i| Mode {
        hz: 140.0 + 20.0 * (i as f32 + unit(fixed)),
        t60: 0.5 * 2f32.powf(0.4 * gauss(fixed)),
        rise_s: 0.009,
        rise: 1.0,
        gain: pan(fixed, db(level * 0.7 - 24.0)),
        phase: TAU * unit(&mut strike.rng),
        start,
    }));
    modes::render(&mut modes, strike.frames)
}
