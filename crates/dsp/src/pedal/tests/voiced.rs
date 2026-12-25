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

/// A pedal at a Drive, and how loud each tone comes out against the reference,
/// in dB.
struct Chosen {
    kind: PedalKind,
    drive: f32,
    levels: &'static [(f32, f32, f32)],
}

/// `(hz, input dBFS, output dB)`, at the two Drives the sounds were chosen at.
/// The first rows of each are the response, the last three (at 440 Hz) where
/// clipping sets in. The Octave Fuzz is silent above the notes listed.
const CHOSEN: [Chosen; 8] = [
    Chosen {
        kind: PedalKind::Overdrive,
        drive: 3.6,
        levels: &[
            (110.0, -28.0, -38.49),
            (220.0, -28.0, -12.26),
            (880.0, -28.0, 6.50),
            (1760.0, -28.0, -0.45),
            (3520.0, -28.0, -8.81),
            (7040.0, -28.0, -20.62),
            (440.0, -52.0, -19.49),
            (440.0, -40.0, -8.02),
            (440.0, -16.0, 2.70),
        ],
    },
    Chosen {
        kind: PedalKind::Overdrive,
        drive: 27.0,
        levels: &[
            (110.0, -28.0, -19.01),
            (220.0, -28.0, -4.36),
            (880.0, -28.0, 2.85),
            (1760.0, -28.0, -0.60),
            (3520.0, -28.0, -3.16),
            (7040.0, -28.0, -9.41),
            (440.0, -52.0, -6.67),
            (440.0, -40.0, -1.28),
            (440.0, -16.0, 0.21),
        ],
    },
    Chosen {
        kind: PedalKind::Distortion,
        drive: 3.6,
        levels: &[
            (110.0, -28.0, 7.73),
            (220.0, -28.0, 3.44),
            (880.0, -28.0, 2.14),
            (1760.0, -28.0, 5.67),
            (3520.0, -28.0, 9.63),
            (7040.0, -28.0, 9.83),
            (440.0, -52.0, -12.26),
            (440.0, -40.0, -2.19),
            (440.0, -16.0, 1.42),
        ],
    },
    Chosen {
        kind: PedalKind::Distortion,
        drive: 27.0,
        levels: &[
            (110.0, -28.0, 7.12),
            (220.0, -28.0, 0.23),
            (880.0, -28.0, 2.42),
            (1760.0, -28.0, 5.29),
            (3520.0, -28.0, 10.11),
            (7040.0, -28.0, 11.57),
            (440.0, -52.0, -2.08),
            (440.0, -40.0, -0.28),
            (440.0, -16.0, 0.03),
        ],
    },
    Chosen {
        kind: PedalKind::Fuzz,
        drive: 3.6,
        levels: &[
            (110.0, -28.0, 3.68),
            (220.0, -28.0, 2.11),
            (880.0, -28.0, -0.79),
            (1760.0, -28.0, -1.43),
            (3520.0, -28.0, -4.24),
            (7040.0, -28.0, -17.72),
            (440.0, -52.0, -12.49),
            (440.0, -40.0, -1.60),
            (440.0, -16.0, 0.13),
        ],
    },
    Chosen {
        kind: PedalKind::Fuzz,
        drive: 27.0,
        levels: &[
            (110.0, -28.0, 5.55),
            (220.0, -28.0, 3.36),
            (880.0, -28.0, -4.01),
            (1760.0, -28.0, -9.49),
            (3520.0, -28.0, -23.83),
            (7040.0, -28.0, -45.96),
            (440.0, -52.0, -13.28),
            (440.0, -40.0, -0.33),
            (440.0, -16.0, 0.02),
        ],
    },
    Chosen {
        kind: PedalKind::OctaveFuzz,
        drive: 3.6,
        levels: &[
            (110.0, -28.0, -2.81),
            (220.0, -28.0, -1.49),
            (880.0, -28.0, -21.46),
            (440.0, -40.0, -15.14),
            (440.0, -16.0, 3.07),
        ],
    },
    Chosen {
        kind: PedalKind::OctaveFuzz,
        drive: 27.0,
        levels: &[
            (110.0, -28.0, -3.71),
            (220.0, -28.0, -2.52),
            (880.0, -28.0, -1.80),
            (1760.0, -28.0, -42.26),
            (440.0, -52.0, -9.00),
            (440.0, -40.0, -0.71),
            (440.0, -16.0, 0.05),
        ],
    },
];

#[test]
fn response_and_clip_onset_are_the_chosen_ones() {
    for chosen in &CHOSEN {
        let reference = wet_db(chosen.kind, chosen.drive, REFERENCE);
        for &(hz, level_db, want) in chosen.levels {
            let got = wet_db(chosen.kind, chosen.drive, Tone { hz, level_db }) - reference;
            let what = format!("{:?} at {}: {hz} Hz {level_db}", chosen.kind, chosen.drive);
            assert!((got - want).abs() < 0.5, "{what}: {got:.2}, not {want}");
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
