use super::*;
use crate::denormal::FtzGuard;

const SR: f32 = 48_000.0;

/// Hits as (frame at 48 kHz, level in dB) and the length of the render.
struct Scene {
    hits: &'static [(usize, f32)],
    frames: usize,
}

/// Eight hits half a second apart, each 2 dB louder than the last.
const RISING: Scene = Scene {
    hits: &[
        (2400, -14.0),
        (26_400, -12.0),
        (50_400, -10.0),
        (74_400, -8.0),
        (98_400, -6.0),
        (122_400, -4.0),
        (146_400, -2.0),
        (170_400, 0.0),
    ],
    frames: 192_000,
};

/// Two bars of a shuffle ride pattern at 110 BPM and a last hit.
const PATTERN: Scene = Scene {
    hits: &[
        (2400, -7.0),
        (28581, -2.0),
        (46036, -12.0),
        (54763, -7.0),
        (80945, -1.0),
        (98400, -12.0),
        (107_127, -7.0),
        (133_309, -2.0),
        (150_763, -12.0),
        (159_490, -7.0),
        (185_672, -1.0),
        (203_127, -12.0),
        (211_854, -5.0),
    ],
    frames: 432_000,
};

/// `frames` stereo frames at [`LEVEL`], hits given as (frame, level).
fn render(ride: &mut Ride, hits: &[(usize, f32)], frames: usize) -> Vec<[f32; 2]> {
    let _ftz = FtzGuard::new();
    let mut next = hits.iter().peekable();
    (0..frames)
        .map(|i| {
            while let Some(&(_, level)) = next.next_if(|h| h.0 <= i) {
                ride.hit(level);
            }
            if i % 64 == 0 {
                ride.housekeeping();
            }
            let (l, r) = ride.next_frame();
            [LEVEL * l, LEVEL * r]
        })
        .collect()
}

fn scene(s: &Scene) -> Vec<[f32; 2]> {
    render(&mut Ride::new(SR), s.hits, s.frames)
}

fn rms_db(x: &[[f32; 2]]) -> f32 {
    let power: f32 = x.iter().flatten().map(|v| v * v).sum();
    10.0 * (power / (2 * x.len()) as f32).log10()
}

fn peak_db(x: &[[f32; 2]]) -> f32 {
    20.0 * x
        .iter()
        .flatten()
        .fold(0.0f32, |m, v| m.max(v.abs()))
        .log10()
}

/// The part of `x` between two times.
fn span(x: &[[f32; 2]], sample_rate: f32, (from_s, to_s): (f32, f32)) -> &[[f32; 2]] {
    &x[(from_s * sample_rate) as usize..(to_s * sample_rate) as usize]
}

/// The level of the left channel between two frequencies.
fn band_db(x: &[[f32; 2]], sample_rate: f32, (lo, hi): (f32, f32)) -> f32 {
    let hp = |_| biquad(sample_rate, BiquadKind::HighPass, lo, 0.7);
    let lp = |_| biquad(sample_rate, BiquadKind::LowPass, hi, 0.7);
    let mut high = Chain([0, 1].map(hp));
    let mut low = Chain([0, 1].map(lp));
    let filtered: Vec<[f32; 2]> = x.iter().map(|f| [low.run(high.run(f[0])); 2]).collect();
    rms_db(&filtered)
}

const BAND_EDGES: [(f32, f32); 5] = [
    (200.0, 600.0),
    (600.0, 2000.0),
    (2000.0, 4000.0),
    (4000.0, 8000.0),
    (8000.0, 16000.0),
];

/// Bit for bit, on the libm the hashes were pinned on (x86-64, glibc 2.43):
/// `cargo test -p dsp ride -- --ignored`
#[test]
#[ignore = "the bits depend on the platform's libm"]
fn sample_bits_match_the_pinned_hashes() {
    let hash = |x: Vec<[f32; 2]>| {
        x.iter()
            .flatten()
            .flat_map(|v| v.to_bits().to_le_bytes())
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            })
    };
    assert_eq!(hash(scene(&RISING)), 0x55ec_b1f3_4fe6_7e82, "rising");
    assert_eq!(hash(scene(&PATTERN)), 0x86de_7dc1_16ba_e74a, "pattern");
}

#[test]
fn hits_add_to_what_rings() {
    let second = 24_000;
    let play = |hits: &[(usize, f32)]| render(&mut Ride::new(SR), hits, 48_000);
    let alone = play(&[(0, 0.0)]);
    let soft = play(&[(0, 0.0), (second, -40.0)]);
    let hard = play(&[(0, 0.0), (second, 0.0)]);
    assert_eq!(alone[..second], hard[..second]);
    let after = |x: &[[f32; 2]]| rms_db(span(x, SR, (0.6, 1.0)));
    // a soft hit leaves the ring where it was, a hard one builds on it
    assert!((after(&soft) - after(&alone)).abs() < 0.5);
    assert!(after(&hard) > after(&alone) + 2.0);
}

#[test]
fn a_softer_hit_is_quieter_and_darker() {
    let play = |level| render(&mut Ride::new(SR), &[(0, level)], 24_000);
    let (hard, soft) = (play(0.0), play(-20.0));
    let drop = |edges| band_db(&hard, SR, edges) - band_db(&soft, SR, edges);
    assert!(peak_db(&hard) - peak_db(&soft) > 15.0);
    assert!(drop(BAND_EDGES[4]) > drop(BAND_EDGES[1]) + 0.5);
}

#[test]
fn clear_is_silent_and_the_next_hit_sounds() {
    let mut ride = Ride::new(SR);
    render(&mut ride, &[(0, 0.0)], 4800);
    ride.clear();
    let silent = render(&mut ride, &[], 4800);
    assert!(silent.iter().flatten().all(|&v| v == 0.0));
    let again = render(&mut ride, &[(0, 0.0)], 4800);
    assert!(rms_db(&again) > -40.0);
}

#[test]
fn a_level_that_is_not_finite_is_ignored() {
    let mut ride = Ride::new(SR);
    for level in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
        ride.hit(level);
    }
    let got = render(&mut ride, &[(0, -3.0)], 2400);
    let want = render(&mut Ride::new(SR), &[(0, -3.0)], 2400);
    assert_eq!(got, want);
}

#[test]
fn stays_finite_and_bounded_at_any_rate() {
    for sample_rate in [8000.0, 22_050.0, 44_100.0, 192_000.0] {
        let hits = [(0, 0.0), (100, 0.0), (4000, 0.0)];
        let x = render(&mut Ride::new(sample_rate), &hits, 16_000);
        assert!(x.iter().flatten().all(|v| v.is_finite()), "{sample_rate}");
        let peak = peak_db(&x);
        assert!((-30.0..6.0).contains(&peak), "{sample_rate}: {peak} dB");
    }
}

/// Level windows (from, to, RMS, peak; seconds and dB) and the level of each
/// of [`BAND_EDGES`] over the whole scene.
struct Levels {
    windows: [(f32, f32, f32, f32); 3],
    bands: [f32; 5],
}

/// What the pinned bits measure, with room for another libm.
#[test]
fn levels_hold() {
    let rising = Levels {
        windows: [
            (0.0, 0.5, -43.60, -22.36),
            (1.0, 2.0, -37.56, -15.39),
            (3.0, 4.0, -29.45, -5.92),
        ],
        bands: [-41.59, -43.63, -44.21, -44.66, -43.32],
    };
    let pattern = Levels {
        windows: [
            (0.0, 0.5, -36.44, -14.41),
            (3.0, 4.0, -32.04, -10.98),
            (8.0, 9.0, -75.18, -60.27),
        ],
        bands: [-42.73, -44.57, -44.94, -45.72, -44.82],
    };
    for (name, s, want) in [("rising", RISING, rising), ("pattern", PATTERN, pattern)] {
        let x = scene(&s);
        let close = |got: f32, want: f32, what: String| {
            assert!((got - want).abs() < 0.5, "{name} {what}: {got} != {want}");
        };
        for (from, to, rms, peak) in want.windows {
            let part = span(&x, SR, (from, to));
            close(rms_db(part), rms, format!("rms at {from} s"));
            close(peak_db(part), peak, format!("peak at {from} s"));
        }
        for (edges, level) in BAND_EDGES.into_iter().zip(want.bands) {
            close(band_db(&x, SR, edges), level, format!("band {edges:?}"));
        }
    }
}

/// The wash and the tick are noise, so their level per Hz must not move with
/// the sample rate.
#[test]
fn sounds_alike_at_other_sample_rates() {
    let measure = |sample_rate: f32| {
        let x = render(
            &mut Ride::new(sample_rate),
            &[(0, 0.0)],
            (2.0 * sample_rate) as usize,
        );
        // the strike, the early ring and the late ring
        [(0.0, 0.05), (0.05, 0.5), (1.0, 2.0)].map(|w| {
            let part = span(&x, sample_rate, w);
            BAND_EDGES.map(|e| band_db(part, sample_rate, e))
        })
    };
    let want = measure(SR);
    for sample_rate in [44_100.0, 96_000.0, 192_000.0] {
        let got = measure(sample_rate);
        for (got, want) in got.as_flattened().iter().zip(want.as_flattened()) {
            assert!(
                (got - want).abs() < 3.0,
                "{sample_rate}: {got} dB, {want} dB at 48 kHz"
            );
        }
    }
}
