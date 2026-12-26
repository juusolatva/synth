//! The chosen sound: the response of every pedal, where it starts to clip,
//! its gate, its level and the movement of its Drive.

use super::*;
use crate::pedal::voicing::First;
use crate::shaper::{Shape, shape};

/// The app's nominal level of one instrument, dBFS RMS.
const NOMINAL_DB: f32 = -28.0;

/// The RMS in dB of the wet output over the second half of a second of a
/// sine.
fn wet_db(kind: PedalKind, drive: f32, tone: Tone) -> f32 {
    let mut pedal = Pedal::new(kind, SR);
    let out: Vec<f32> = sine(amplitude(tone.level_db), tone.hz, 48_000)
        .map(|x| pedal.one(x, drive).wet)
        .skip(24_000)
        .collect();
    10.0 * (out.iter().map(|y| y * y).sum::<f32>() / out.len() as f32).log10()
}

#[derive(Debug, Clone, Copy)]
struct Tone {
    hz: f32,
    level_db: f32,
}

const REFERENCE: Tone = Tone {
    hz: 440.0,
    level_db: NOMINAL_DB,
};

fn level(level_db: f32) -> Tone {
    Tone {
        level_db,
        ..REFERENCE
    }
}

/// `(hz, input dBFS)` of the tones [`CHOSEN`] gives a level for. The first six
/// are the response, the last three where clipping sets in.
const PROBES: [(f32, f32); 9] = [
    (110.0, -28.0),
    (220.0, -28.0),
    (880.0, -28.0),
    (1760.0, -28.0),
    (3520.0, -28.0),
    (7040.0, -28.0),
    (440.0, -52.0),
    (440.0, -40.0),
    (440.0, -16.0),
];

/// Too quiet to matter: the Octave Fuzz on high notes.
const GONE: f32 = f32::NEG_INFINITY;

/// A pedal at one of the two Drives its sound was chosen at, and how loud each
/// of [`PROBES`] comes out against [`REFERENCE`], in dB.
type Chosen = (PedalKind, f32, [f32; PROBES.len()]);

const CHOSEN: [Chosen; 8] = [
    (
        PedalKind::Overdrive,
        3.6,
        [
            -38.49, -12.26, 6.50, -0.45, -8.81, -20.62, -19.49, -8.02, 2.70,
        ],
    ),
    (
        PedalKind::Overdrive,
        27.0,
        [-19.01, -4.36, 2.85, -0.60, -3.16, -9.41, -6.67, -1.28, 0.21],
    ),
    (
        PedalKind::Distortion,
        3.6,
        [7.73, 3.44, 2.14, 5.67, 9.63, 9.83, -12.26, -2.19, 1.42],
    ),
    (
        PedalKind::Distortion,
        27.0,
        [7.12, 0.23, 2.42, 5.29, 10.11, 11.57, -2.08, -0.28, 0.03],
    ),
    (
        PedalKind::Fuzz,
        3.6,
        [3.68, 2.11, -0.79, -1.43, -4.24, -17.72, -12.49, -1.60, 0.13],
    ),
    (
        PedalKind::Fuzz,
        27.0,
        [
            5.55, 3.36, -4.01, -9.49, -23.83, -45.96, -13.28, -0.33, 0.02,
        ],
    ),
    (
        PedalKind::OctaveFuzz,
        3.6,
        [-2.81, -1.49, -21.46, GONE, GONE, GONE, GONE, -15.14, 3.07],
    ),
    (
        PedalKind::OctaveFuzz,
        27.0,
        [-3.71, -2.52, -1.80, -42.26, GONE, GONE, -9.00, -0.71, 0.05],
    ),
];

#[test]
fn response_and_clip_onset_are_the_chosen_ones() {
    for (kind, drive, levels) in CHOSEN {
        let reference = wet_db(kind, drive, REFERENCE);
        for ((hz, level_db), want) in PROBES.into_iter().zip(levels) {
            let got = wet_db(kind, drive, Tone { hz, level_db }) - reference;
            let right = if want == GONE {
                got < -40.0
            } else {
                (got - want).abs() < 0.5
            };
            let what = format!("{kind:?} at {drive}: {hz} Hz {level_db}");
            assert!(right, "{what}: {got:.2}, not {want}");
        }
    }
}

/// The gain into a pedal's clippers, all of them together, in dB.
fn gain_into_the_clippers(kind: PedalKind, drive: f32) -> f32 {
    let voicing = kind.voicing(drive);
    let first = match voicing.first {
        First::Clip(clip) => clip.gain_db,
        First::Rectify => 0.0,
    };
    first + voicing.second.map_or(0.0, |clip| clip.gain_db)
}

/// Above the high setting the same curves go on: the top of Drive puts 6 to
/// 11 dB more into the clippers than the 27 dB the high sound was chosen at.
#[test]
fn the_top_of_drive_goes_beyond_the_high_setting() {
    for kind in PedalKind::ALL {
        let more = gain_into_the_clippers(kind, 36.0) - gain_into_the_clippers(kind, 27.0);
        assert!((6.0..=11.0).contains(&more), "{kind:?}: {more}");
    }
}

/// Distortion and Fuzz are clearly clipped at every Drive on a note at 440 Hz:
/// one 12 dB above a nominal one comes out less than 2 dB louder. The
/// Distortion cuts the deep end before it clips, so this does not hold for a
/// soft bass note.
#[test]
fn distortion_and_fuzz_are_clipped_at_every_drive() {
    for kind in [PedalKind::Distortion, PedalKind::Fuzz] {
        for drive in [0.0, 3.6, 12.0, 27.0, 36.0] {
            let [soft, loud] = [NOMINAL_DB, -16.0].map(|l| wet_db(kind, drive, level(l)));
            assert!(loud - soft < 2.0, "{kind:?} at {drive}: {}", loud - soft);
        }
    }
}

/// A soft pick, 12 dB under a nominal note, gets past the gate of every pedal
/// at every Drive from the low setting up.
#[test]
fn a_soft_pick_gets_through() {
    for kind in PedalKind::ALL {
        for drive in [3.6, 12.0, 27.0, 36.0] {
            let [soft, normal] = [-40.0, NOMINAL_DB].map(|l| wet_db(kind, drive, level(l)));
            assert!(
                soft - normal > -18.0,
                "{kind:?} at {drive}: {}",
                soft - normal
            );
        }
    }
}

/// The gate of the fuzz shuts on what is left of a note far down, and it stays
/// where it is above the high setting.
#[test]
fn the_fuzz_gate_cuts_only_far_below_a_note() {
    let under = |drive: f32, level_db: f32| {
        wet_db(PedalKind::Fuzz, drive, level(level_db)) - wet_db(PedalKind::Fuzz, drive, REFERENCE)
    };
    for drive in [27.0, 36.0] {
        assert!(under(drive, -40.0) > -3.0, "{drive}");
        assert!(under(drive, -60.0) < -40.0, "{drive}");
    }
}

/// The RMS in dB of a saw at the nominal level, and of what `shaper` makes of
/// it, over the second of two seconds.
fn saw_db(hz: f32, mut shaper: impl FnMut(f32) -> f32) -> f32 {
    let peak = 10f32.powf(NOMINAL_DB / 20.0) * 3f32.sqrt();
    let out: Vec<f32> = (0..96_000)
        .map(|i| shaper(peak * (2.0 * (hz * i as f32 / SR).fract() - 1.0)))
        .skip(48_000)
        .collect();
    10.0 * (out.iter().map(|y| y * y).sum::<f32>() / out.len() as f32).log10()
}

fn pedal_saw_db(kind: PedalKind, drive: f32, hz: f32) -> f32 {
    let mut pedal = Pedal::new(kind, SR);
    saw_db(hz, |x| pedal.one(x, drive).wet)
}

/// Over the range of Drive each pedal's level on a saw moves by a few dB, far
/// less than the tanh Drive's.
#[test]
fn the_level_does_not_run_away_with_drive() {
    for kind in PedalKind::ALL {
        for hz in [110.0, 220.0] {
            let levels: Vec<f32> = (0..=12)
                .map(|i| pedal_saw_db(kind, 3.0 * i as f32, hz))
                .collect();
            let low = levels.iter().copied().fold(f32::MAX, f32::min);
            let high = levels.iter().copied().fold(f32::MIN, f32::max);
            assert!(high - low < 8.0, "{kind:?} at {hz}: {levels:?}");
        }
    }
}

/// Each pedal comes within 2 dB of the tanh Drive at 12 dB on a saw at the
/// nominal level.
#[test]
fn every_pedal_is_about_as_loud_as_the_tanh_drive() {
    for hz in [110.0, 220.0] {
        let want = saw_db(hz, |x| shape(x, 12.0, Shape::Tanh));
        for kind in PedalKind::ALL {
            let off = pedal_saw_db(kind, 12.0, hz) - want;
            assert!(off.abs() < 2.0, "{kind:?} at {hz}: {off:.2}");
        }
    }
}

/// The knob is followed within a control period and the Drive then sounds as
/// one that was there from the start.
#[test]
fn a_turned_drive_arrives() {
    for kind in PedalKind::ALL {
        let mut turned = Pedal::new(kind, SR);
        let mut there = Pedal::new(kind, SR);
        let mut worst = 0.0f32;
        for (i, x) in sine(amplitude(NOMINAL_DB), 220.0, 48_000).enumerate() {
            let drive = if i < 1000 { 6.0 } else { 30.0 };
            let (a, b) = (turned.one(x, drive).wet, there.one(x, 30.0).wet);
            if i >= 24_000 {
                worst = worst.max((a - b).abs());
            }
        }
        assert!(worst < 1e-3, "{kind:?}: {worst}");
    }
}
