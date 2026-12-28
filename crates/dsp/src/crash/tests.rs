use std::sync::LazyLock;

use super::*;

/// Every buffer, calculated once: strengths loudest first, each with its
/// variations.
struct Nine {
    cymbal: Cymbal,
    buffers: [[Stereo; Variation::COUNT]; 3],
}

static NINE: LazyLock<Nine> = LazyLock::new(|| {
    let cymbal = Cymbal::new();
    let buffers = Strength::ALL.map(|s| Variation::ALL.map(|v| cymbal.hit(s, v)));
    Nine { cymbal, buffers }
});

fn all() -> impl Iterator<Item = &'static Stereo> {
    NINE.buffers.iter().flatten()
}

fn rms_db(x: &[[f32; 2]], from_s: f32, to_s: f32) -> f32 {
    let frames = (to_s - from_s) * SR;
    10.0 * (energy(x, from_s, to_s) / (2.0 * frames)).log10()
}

#[test]
fn every_buffer_is_finite_bounded_and_ends_in_silence() {
    for x in all() {
        assert_eq!(x.len(), FRAMES);
        assert!(x.iter().flatten().all(|v| v.is_finite() && v.abs() < 1.0));
        assert_eq!(x[FRAMES - 1], [0.0; 2]);
    }
}

#[test]
fn a_softer_strength_is_quieter() {
    let first = |s: usize| rms_db(&NINE.buffers[s][0], 0.0, 1.0);
    for s in 1..Strength::ALL.len() {
        let step = first(s - 1) - first(s);
        assert!((6.0..12.0).contains(&step), "step {s}: {step} dB");
    }
}

#[test]
fn every_second_is_quieter_than_the_one_before() {
    for x in all() {
        let levels: Vec<f32> = (0..6)
            .map(|s| rms_db(x, s as f32, (s + 1) as f32))
            .collect();
        assert!(levels.windows(2).all(|w| w[1] < w[0]), "{levels:?}");
    }
}

#[test]
fn variations_differ_but_are_as_loud() {
    for takes in &NINE.buffers {
        let levels = takes.each_ref().map(|x| rms_db(x, 0.0, 1.0));
        for (a, b) in [(0, 1), (0, 2), (1, 2)] {
            assert_ne!(takes[a], takes[b]);
            assert!((levels[a] - levels[b]).abs() < 2.0, "{levels:?}");
        }
    }
}

#[test]
fn the_same_arguments_give_the_same_bits() {
    let again = Cymbal::new().hit(Strength::Medium, Variation::new(1));
    assert_eq!(again, NINE.buffers[1][1]);
    assert_eq!(Variation::new(4), Variation::new(1));
}

/// The bell must not come to the front as the hit rings out.
#[test]
fn the_bell_does_not_rise_out_of_the_wash() {
    let _ftz = FtzGuard::new();
    for strength in Strength::ALL {
        for variation in Variation::ALL {
            let layers = NINE.cymbal.layers(strength, variation);
            let bell_gain = db_of(NINE.cymbal.gains.bell);
            let over = |from, to| {
                bell_gain + rms_db(&layers.bell, from, to) - rms_db(&layers.wash, from, to)
            };
            let (early, late) = (over(0.5, 1.0), over(2.5, 3.0));
            assert!(
                late <= early,
                "{strength:?} {variation:?}: {early} dB, then {late} dB"
            );
        }
    }
}

fn db_of(gain: f32) -> f32 {
    20.0 * gain.log10()
}

/// A coarse check of the level and the decay that holds on any libm, for where
/// the pinned hashes do not run.
#[test]
fn the_hard_hit_keeps_its_level() {
    let x = &NINE.buffers[0][0];
    let peak = x.iter().flatten().fold(0.0f32, |m, v| m.max(v.abs()));
    let got = [db_of(peak), rms_db(x, 0.0, 1.0), rms_db(x, 3.0, 4.0)];
    let want = [-14.1, -30.4, -67.9];
    for (got_db, want_db) in got.iter().zip(want) {
        assert!((got_db - want_db).abs() < 0.5, "{got:?} for {want:?}");
    }
}

/// Bit for bit, on the libm the hashes were pinned on (x86-64, glibc 2.43):
/// `cargo test -p dsp crash -- --ignored`
#[test]
#[ignore = "the bits depend on the platform's libm"]
fn sample_bits_match_the_pinned_hashes() {
    let hash = |x: &Stereo| {
        x.iter()
            .flatten()
            .flat_map(|v| v.to_bits().to_le_bytes())
            .fold(0xcbf2_9ce4_8422_2325u64, |h, b| {
                (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
            })
    };
    let got: Vec<u64> = all().map(hash).collect();
    assert_eq!(got, HASHES, "{got:#018x?}");
}

/// Hard, medium, soft; three variations each.
const HASHES: [u64; 9] = [
    0x2c53_6c5d_c05e_5a86,
    0x4afe_b9e7_0ea9_55d8,
    0xb11b_f9fb_106b_8e9f,
    0xe824_a3e4_f076_9c4a,
    0x9fb2_3094_04a9_e068,
    0xb2b8_be5b_31e8_1ce5,
    0xac2e_349b_0cee_b34f,
    0xd40d_5ff9_bb13_41fa,
    0xbd0d_b094_4eea_034c,
];
