use super::*;

const SR: f32 = 48_000.0;
const WAVES: [Waveform; 4] = Waveform::ALL;

fn osc(wave: Waveform, hz: f32) -> Osc {
    let mut osc = Osc::new(SR);
    osc.set_wave(wave);
    osc.set_freq(hz);
    osc
}

/// `voices` copies 25 cents either side, in mono.
fn stack(voices: u8) -> Stack {
    Stack {
        voices,
        detune_cents: 25.0,
        spread: 0.0,
    }
}

fn bank(stacked: Stack, osc: &mut Osc) -> Unison {
    let mut bank = Unison::default();
    bank.follow(stacked, osc);
    bank
}

fn play(bank: &mut Unison, osc: &Osc, frames: usize) -> [Vec<f32>; 2] {
    let (left, right) = (0..frames)
        .map(|_| bank.next_sample(osc, None).into())
        .unzip();
    [left, right]
}

fn power(x: &[f32]) -> f64 {
    x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len() as f64
}

/// One copy of a bank, which `follow` never asks for, to compare with [`Osc`].
fn single(osc: &Osc) -> Unison {
    let mut bank = Unison::default();
    bank.place(stack(1));
    [bank.left[0], bank.right[0]] = bank.wanted[0];
    bank.tune(osc);
    bank
}

/// Plays `shape` as one oscillator and as one copy of a bank.
fn assert_copy_matches(shape: &Osc, bend: Option<f32>) {
    let mut plain = shape.clone();
    let mut bank = single(shape);
    for n in 0..2000 {
        let want = match bend {
            Some(bend) => plain.next_bent(bend),
            None => plain.next_sample(),
        };
        let [left, right] = bank.next_sample(shape, bend);
        assert_eq!(left, right);
        assert!(
            (left - want).abs() < 2e-3,
            "{shape:?} {bend:?} sample {n}: {left} against {want}"
        );
    }
}

#[test]
fn a_copy_plays_what_the_oscillator_plays_bent_or_not() {
    let shapes = WAVES.iter().flat_map(|&wave| [(wave, 0.2), (wave, 0.5)]);
    for (wave, width) in shapes {
        let mut shape = osc(wave, 997.0);
        shape.set_pulse_width(width);
        for bend in [None, Some(1.3), Some(0.7)] {
            assert_copy_matches(&shape, bend);
        }
    }
}

#[test]
fn a_hostile_bend_stays_finite_and_bounded() {
    let bends = [0.0, -2.0, f32::NAN, f32::INFINITY, 1e9];
    for wave in WAVES {
        let mut o = osc(wave, 997.0);
        let mut bank = bank(
            Stack {
                spread: 1.0,
                ..stack(8)
            },
            &mut o,
        );
        let worst = (0..1000)
            .flat_map(|n| bank.next_sample(&o, Some(bends[n / 200])))
            .fold(0.0f32, |m, x| {
                if x.is_finite() {
                    m.max(x.abs())
                } else {
                    f32::MAX
                }
            });
        assert!(worst < 8.0, "{wave:?}: {worst}");
    }
}

#[test]
fn a_note_starts_at_zero_with_every_number_of_copies() {
    for n in 2..=8 {
        for wave in [Waveform::Saw, Waveform::Triangle, Waveform::Square] {
            let mut o = osc(wave, 100.0);
            let [left, right] = bank(stack(n), &mut o).next_sample(&o, None);
            assert!(
                left.abs() < 0.02 && right.abs() < 0.02,
                "{wave:?} {n}: {left}"
            );
        }
    }
}

/// Each copy has the same power, parted between the sides by how far out it
/// stands, and the sides alternate from the outside in.
#[test]
fn a_note_starts_a_little_below_one_oscillator() {
    for hz in [110.0, 220.0, 440.0] {
        for voices in 2..=MAX_COPIES as u8 {
            let mut o = osc(Waveform::Saw, hz);
            let [left, _] = play(&mut bank(stack(voices), &mut o), &o, 960);
            // A saw has a power of a third.
            let db = 10.0 * (3.0 * power(&left)).log10();
            assert!((-4.0..=-1.0).contains(&db), "{voices} at {hz}: {db} dB");
        }
    }
}

#[test]
fn the_copies_are_panned_in_mirrored_pairs_that_alternate() {
    let spread = 0.6;
    for n in 2..=8usize {
        for k in 0..n {
            let [left, right] = gains(k, n, spread).map(|g| f64::from(g).powi(2));
            let power = left + right;
            assert!((power - 2.0 / n as f64).abs() < 1e-6, "{k} of {n}: {power}");
            // The place of the copy, -1..1, and of the pair from outside.
            let u = 2.0 * k as f64 / (n - 1) as f64 - 1.0;
            let from_outside = k.min(n - 1 - k);
            let lower = if from_outside % 2 == 0 { 1.0 } else { -1.0 };
            let side = if u < 0.0 { lower } else { -lower };
            let want = side * f64::from(spread) * u.abs();
            let pan = (right - left) / power;
            assert!((pan - want).abs() < 1e-6, "{k} of {n}: {pan} for {want}");
        }
    }
}

#[test]
fn both_sides_have_equal_power_and_the_spread_parts_them() {
    for n in 2..=8 {
        let mut o = osc(Waveform::Saw, 440.0);
        let wide = Stack {
            detune_cents: 100.0,
            spread: 1.0,
            ..stack(n)
        };
        let [left, right] = play(&mut bank(wide, &mut o), &o, 192_000);
        let db = 10.0 * (power(&left) / power(&right)).log10();
        assert!(db.abs() < 0.2, "{n} copies: {db} dB");
        assert!(left != right, "{n} copies are in stereo");
        let narrow = Stack {
            spread: 0.0,
            ..wide
        };
        let [left, right] = play(&mut bank(narrow, &mut o), &o, 4800);
        assert_eq!(left, right, "{n} copies without spread are mono");
    }
}

#[test]
fn a_change_of_the_count_keeps_the_oscillators_phase() {
    let mut o = osc(Waveform::Saw, 440.0);
    o.phase = 0.3;
    let mut bank = bank(stack(7), &mut o);
    bank.follow(stack(4), &mut o);
    // The oscillator stands still while the copies play in its place.
    play(&mut bank, &o, 1000);
    let base = bank.phase[0].wrapping_sub(start_phase(0, 4));
    bank.follow(stack(1), &mut o);
    assert_eq!(bank.copies(), 1);
    let want = f64::from(base) / CYCLE;
    assert!((o.phase - want).abs() < 1e-6, "{} not {want}", o.phase);
    assert!((o.phase - 0.3).abs() > 1e-3, "it never moved");
}

/// `voices` copies panned apart by `spread`.
fn wide(voices: u8, spread: f32) -> Stack {
    Stack {
        spread,
        ..stack(voices)
    }
}

/// Follows `stacked` once and returns how far the furthest gain moved.
fn moved_by(bank: &mut Unison, stacked: Stack, osc: &mut Osc) -> f32 {
    let before = [bank.left, bank.right];
    bank.follow(stacked, osc);
    let after = [bank.left, bank.right];
    let pairs = before.iter().flatten().zip(after.iter().flatten());
    pairs.fold(0.0, |m, (a, b)| m.max((a - b).abs()))
}

/// Follows `stacked` until the gains rest and returns how far they moved in
/// each call.
fn settle(bank: &mut Unison, stacked: Stack, osc: &mut Osc) -> Vec<f32> {
    std::iter::repeat_with(|| moved_by(bank, stacked, osc))
        .take_while(|&step| step > 0.0)
        .collect()
}

#[test]
fn a_change_of_the_spread_moves_the_copies_there_in_steps() {
    for voices in 2..=MAX_COPIES as u8 {
        let mut o = osc(Waveform::Saw, 220.0);
        let mut moved = bank(wide(voices, 0.0), &mut o);
        for spread in [1.0, 0.3, 0.0] {
            let steps = settle(&mut moved, wide(voices, spread), &mut o);
            assert!((5..=50).contains(&steps.len()), "{} calls", steps.len());
            let largest = steps.into_iter().fold(0.0, f32::max);
            assert!(largest <= 0.04 / f32::from(voices).sqrt(), "{largest}");
            // It ends exactly where a new note starts.
            let fresh = bank(wide(voices, spread), &mut o);
            assert_eq!([moved.left, moved.right], [fresh.left, fresh.right]);
        }
    }
}

#[test]
fn the_copies_never_start_at_one_phase_after_a_change() {
    let mut o = osc(Waveform::Saw, 110.0);
    // Without detune, so that the copies stay where the change put them.
    let still = |voices| Stack {
        detune_cents: 0.0,
        ..stack(voices)
    };
    let mut bank = bank(still(3), &mut o);
    bank.follow(still(7), &mut o);
    let [left, _] = play(&mut bank, &o, 4800);
    let peak = left.iter().fold(0.0f32, |m, x| m.max(x.abs()));
    // All seven in step would reach the square root of seven.
    assert!(peak < 2.0, "{peak}");
}

/// Iterative radix-2 FFT; the power of each bin below half the length.
fn spectrum(samples: &[f32]) -> Vec<f64> {
    let n = samples.len();
    let bits = n.trailing_zeros();
    let mut re = vec![0.0f64; n];
    let mut im = vec![0.0f64; n];
    for (i, &x) in samples.iter().enumerate() {
        re[i.reverse_bits() >> (usize::BITS - bits)] = f64::from(x);
    }
    let mut size = 2;
    while size <= n {
        let turn = -std::f64::consts::TAU / size as f64;
        for k in 0..size / 2 {
            let (s, c) = (turn * k as f64).sin_cos();
            for start in (0..n).step_by(size) {
                let (a, b) = (start + k, start + k + size / 2);
                let (x, y) = (re[b] * c - im[b] * s, re[b] * s + im[b] * c);
                (re[b], im[b]) = (re[a] - x, im[a] - y);
                (re[a], im[a]) = (re[a] + x, im[a] + y);
            }
        }
        size *= 2;
    }
    (0..n / 2).map(|i| re[i] * re[i] + im[i] * im[i]).collect()
}

const POINTS: usize = 65_536;

/// Energy off every copy's harmonics, relative to the total, in dB.
fn alias_db(samples: &[f32], bins: &[usize]) -> f64 {
    let wanted = |k: usize| bins.iter().any(|&bin| k.is_multiple_of(bin));
    let power = spectrum(samples);
    let total: f64 = power.iter().skip(1).sum();
    let alias: f64 = power
        .iter()
        .enumerate()
        .skip(1)
        .filter(|&(k, _)| !wanted(k))
        .map(|(_, p)| p)
        .sum();
    10.0 * (alias / total).log10()
}

/// The test entry for the bank: the copies of `tone`, each moved onto an odd
/// bin of its own near its detune, so that no window is needed.
fn on_bins(tone: Tone, o: &mut Osc) -> (Unison, Vec<usize>) {
    let Tone {
        copies, hz, spread, ..
    } = tone;
    let stacked = Stack {
        spread,
        ..stack(copies.max(2))
    };
    let mut bank = bank(stacked, o);
    if copies == 1 {
        bank = single(o);
    }
    let mut bins: Vec<usize> = Vec::new();
    for ratio in &bank.ratio[..usize::from(copies)] {
        let near = hz * ratio * POINTS as f64 / f64::from(SR);
        let mut bin = near.round() as usize | 1;
        while bins.contains(&bin) {
            bin += 2;
        }
        bins.push(bin);
    }
    o.inc = bins[0] as f64 / POINTS as f64;
    for (k, &bin) in bins.iter().enumerate() {
        bank.ratio[k] = bin as f64 / bins[0] as f64;
    }
    bank.tune(o);
    (bank, bins)
}

/// `bank` without the PolyBLEP, from the same phases, steps and gains.
fn naive(bank: &Unison, wave: Waveform, width: f32) -> Vec<f32> {
    let mut phase = bank.phase;
    (0..POINTS)
        .map(|_| {
            let mut sum = 0.0;
            for k in 0..bank.copies {
                let x = match wave {
                    Waveform::Saw => 2.0 * unit(phase[k].wrapping_add(0x8000_0000)) - 1.0,
                    _ if unit(phase[k]) < width => 1.0,
                    _ => -1.0,
                };
                sum += x * bank.left[k];
                phase[k] = phase[k].wrapping_add(bank.step[k]);
            }
            sum
        })
        .collect()
}

/// One case of the alias test.
#[derive(Debug, Clone, Copy)]
struct Tone {
    wave: Waveform,
    width: f32,
    copies: u8,
    hz: f64,
    spread: f32,
}

/// The alias energy of the left side, and of its naive copy.
fn measure(tone: Tone) -> (f64, f64) {
    let mut o = osc(tone.wave, tone.hz as f32);
    o.set_pulse_width(tone.width);
    let (mut bank, bins) = on_bins(tone, &mut o);
    let plain = alias_db(&naive(&bank, tone.wave, tone.width), &bins);
    let [left, _] = play(&mut bank, &o, POINTS);
    (alias_db(&left, &bins), plain)
}

/// Every number of copies, in mono and spread, at each pitch with its limit.
fn tones(
    (wave, width): (Waveform, f32),
    limits: &'static [(f64, f64)],
) -> impl Iterator<Item = (Tone, f64)> {
    limits.iter().flat_map(move |&(hz, limit)| {
        [1, 3, 7, 8].into_iter().flat_map(move |copies| {
            [0.0, 0.8].map(|spread| {
                let tone = Tone {
                    wave,
                    width,
                    copies,
                    hz,
                    spread,
                };
                (tone, limit)
            })
        })
    })
}

#[test]
fn unison_adds_no_aliasing() {
    let limits = &[(440.0, -32.0), (1000.0, -29.0), (2300.0, -25.0)];
    let shapes = [
        (Waveform::Saw, 0.5),
        (Waveform::Square, 0.5),
        (Waveform::Square, 0.25),
    ];
    for (tone, limit) in shapes.into_iter().flat_map(|shape| tones(shape, limits)) {
        let (got, plain) = measure(tone);
        assert!(
            got < limit && got < plain - 12.0,
            "{tone:?}: {got:.1} dB, naive {plain:.1}"
        );
    }
    // The triangle is naive by design: this only catches a broken one.
    let limits = &[(440.0, -55.0), (2300.0, -35.0)];
    for (tone, limit) in tones((Waveform::Triangle, 0.5), limits) {
        let (got, _) = measure(tone);
        assert!(got < limit, "{tone:?}: {got:.1} dB");
    }
}
