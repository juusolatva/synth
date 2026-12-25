//! Low-frequency oscillator (PLAN.md 3.5). Runs at control rate, so it uses
//! plain `f64` maths. Output is bipolar `-1.0..=1.0`.
//!
//! Sine, triangle and saw are 0 at phase 0, so a retriggered LFO starts
//! without a step from zero. Square starts at +1 and sample-and-hold at its
//! last drawn value.

use crate::noise::WhiteNoise;

/// Slowest and fastest LFO rate.
pub const MIN_LFO_HZ: f32 = 0.01;
pub const MAX_LFO_HZ: f32 = 50.0;

/// LFO shape. Discrete: switching takes effect on the next call.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LfoWave {
    /// `sin(2 pi phase)`.
    #[default]
    Sine,
    /// 0 at phase 0, rising to 1 at 0.25, -1 at 0.75, back to 0.
    Triangle,
    /// Rising ramp, 0 at phase 0, reaching 1 just before 0.5 where it jumps to -1.
    Saw,
    /// +1 for phase < 0.5, else -1.
    Square,
    /// A new uniform value each cycle, drawn from a seeded xorshift32.
    SampleAndHold,
}

impl LfoWave {
    pub const ALL: [Self; 5] = [
        Self::Sine,
        Self::Triangle,
        Self::Saw,
        Self::Square,
        Self::SampleAndHold,
    ];

    /// The shape at `index` in [`Self::ALL`], used by `SetParam` values.
    #[must_use]
    pub fn from_index(index: usize) -> Option<Self> {
        Self::ALL.get(index).copied()
    }

    #[must_use]
    pub fn index(self) -> usize {
        self as usize
    }
}

/// Where a locked LFO is in the song.
#[derive(Debug, Clone, Copy)]
pub struct SongPhase {
    /// Cycles from the start of the song.
    pub cycles: f64,
    /// Seeds the sample-and-hold value of each cycle.
    pub seed: u32,
}

impl SongPhase {
    /// The sample-and-hold value of cycle `cycle`: a hash (the finaliser of
    /// SplitMix64), uniform in -1..1.
    fn held_in(self, cycle: i64) -> f32 {
        let mut x =
            (cycle as u64 ^ (u64::from(self.seed) << 32)).wrapping_add(0x9e37_79b9_7f4a_7c15);
        x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        x ^= x >> 31;
        // The top 24 bits, which an f32 holds exactly.
        (x >> 40) as f32 / (1 << 23) as f32 - 1.0
    }
}

/// The step of a synced LFO over one control tick. Its rate follows the tempo
/// and is not clamped, or a fast note length would drift off the beat.
#[derive(Debug, Clone, Copy)]
pub struct SyncedStep {
    pub hz: f32,
    pub dt_s: f32,
}

/// One LFO with an `f64` phase in `0..1` (wrapped, so time never accumulates).
#[derive(Debug, Clone)]
pub struct Lfo {
    phase: f64,
    wave: LfoWave,
    noise: WhiteNoise,
    held: f32,
}

impl Lfo {
    #[must_use]
    pub fn new(seed: u32) -> Self {
        let mut noise = WhiteNoise::new(seed);
        let held = noise.next_sample();
        Self {
            phase: 0.0,
            wave: LfoWave::Sine,
            noise,
            held,
        }
    }

    pub fn set_wave(&mut self, wave: LfoWave) {
        self.wave = wave;
    }

    /// Phase back to 0; sample-and-hold draws a new value.
    pub fn reset(&mut self) {
        self.phase = 0.0;
        self.held = self.noise.next_sample();
    }

    /// Returns the value at the current phase, then advances the phase by
    /// `rate_hz * dt_s`. The rate is clamped to [`MIN_LFO_HZ`]..[`MAX_LFO_HZ`]
    /// (NaN gives the minimum); a NaN or negative `dt_s` counts as 0.
    #[inline]
    pub fn next(&mut self, rate_hz: f32, dt_s: f32) -> f32 {
        let value = self.value();
        self.advance(rate_hz, dt_s);
        value
    }

    /// [`Lfo::next`] for a synced rate.
    #[inline]
    pub fn next_synced(&mut self, step: SyncedStep) -> f32 {
        let value = self.value();
        self.advance_synced(step);
        value
    }

    /// The value at `at`, which depends on that alone. The LFO stays at that
    /// phase, so running on from here does not jump.
    #[inline]
    pub fn next_locked(&mut self, at: SongPhase) -> f32 {
        self.lock(at);
        self.value()
    }

    /// [`Lfo::next_locked`], for a caller that does not need the value. A
    /// position that is not finite changes nothing.
    #[inline]
    pub fn lock(&mut self, at: SongPhase) {
        if !at.cycles.is_finite() {
            return;
        }
        let mut cycle = at.cycles.floor();
        let mut phase = at.cycles - cycle;
        // Just below a whole number the difference rounds up to 1.
        if phase >= 1.0 {
            cycle += 1.0;
            phase = 0.0;
        }
        self.phase = phase;
        self.held = at.held_in(cycle as i64);
    }

    /// The value at the current phase.
    #[inline]
    fn value(&self) -> f32 {
        let p = self.phase;
        let value = match self.wave {
            LfoWave::Sine => (p * std::f64::consts::TAU).sin() as f32,
            LfoWave::Triangle => {
                (if p < 0.25 {
                    4.0 * p
                } else if p < 0.75 {
                    2.0 - 4.0 * p
                } else {
                    4.0 * p - 4.0
                }) as f32
            }
            LfoWave::Saw => {
                let q = p + 0.5;
                (2.0 * (if q >= 1.0 { q - 1.0 } else { q }) - 1.0) as f32
            }
            LfoWave::Square => {
                if p < 0.5 {
                    1.0
                } else {
                    -1.0
                }
            }
            LfoWave::SampleAndHold => self.held,
        };
        value.clamp(-1.0, 1.0)
    }

    /// Advances the phase as [`Lfo::next`] does, for a caller that does not
    /// need the value.
    #[inline]
    pub fn advance(&mut self, rate_hz: f32, dt_s: f32) {
        let rate = if rate_hz.is_nan() {
            MIN_LFO_HZ
        } else {
            rate_hz.clamp(MIN_LFO_HZ, MAX_LFO_HZ)
        };
        self.run(SyncedStep { hz: rate, dt_s });
    }

    /// [`Lfo::advance`] without the clamp; a NaN or negative rate counts as 0.
    #[inline]
    pub fn advance_synced(&mut self, step: SyncedStep) {
        let hz = step.hz.max(0.0);
        self.run(SyncedStep { hz, ..step });
    }

    #[inline]
    fn run(&mut self, SyncedStep { hz: rate, dt_s }: SyncedStep) {
        let dt = if dt_s.is_nan() { 0.0 } else { dt_s.max(0.0) };
        let next = self.phase + f64::from(rate) * f64::from(dt);
        self.phase = next - next.floor();
        if next >= 1.0 {
            self.held = self.noise.next_sample();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(wave: LfoWave, seed: u32, rate: f32, dt: f32, n: usize) -> Vec<f32> {
        let mut l = Lfo::new(seed);
        l.set_wave(wave);
        (0..n).map(|_| l.next(rate, dt)).collect()
    }

    #[test]
    fn indexes_round_trip() {
        for (i, w) in LfoWave::ALL.iter().enumerate() {
            assert_eq!(w.index(), i);
            assert_eq!(LfoWave::from_index(i), Some(*w));
        }
        assert_eq!(LfoWave::from_index(5), None);
        assert_eq!(LfoWave::default(), LfoWave::Sine);
    }

    #[test]
    fn advancing_keeps_step_with_reading_the_values() {
        for wave in LfoWave::ALL {
            let mut read = Lfo::new(5);
            let mut skipped = Lfo::new(5);
            read.set_wave(wave);
            skipped.set_wave(wave);
            for _ in 0..1000 {
                read.next(7.0, 0.001);
                skipped.advance(7.0, 0.001);
            }
            assert_eq!(read.next(7.0, 0.001), skipped.next(7.0, 0.001), "{wave:?}");
        }
    }

    fn at(cycles: f64, seed: u32) -> SongPhase {
        SongPhase { cycles, seed }
    }

    fn step(hz: f32, dt_s: f32) -> SyncedStep {
        SyncedStep { hz, dt_s }
    }

    #[test]
    fn a_locked_value_follows_from_the_position_alone() {
        for wave in LfoWave::ALL {
            let mut used = Lfo::new(1);
            used.set_wave(wave);
            for _ in 0..100 {
                used.next(7.0, 0.01);
            }
            let mut fresh = Lfo::new(2);
            fresh.set_wave(wave);
            for cycles in [-2.75, -0.1, 0.0, 0.3, 5.5, 1e9 + 0.25] {
                let want = fresh.next_locked(at(cycles, 9));
                assert_eq!(used.next_locked(at(cycles, 9)), want, "{wave:?} {cycles}");
                assert!((-1.0..=1.0).contains(&want), "{wave:?} {cycles}: {want}");
            }
        }
    }

    #[test]
    fn a_locked_lfo_repeats_each_cycle_and_wraps_below_zero() {
        let mut l = Lfo::new(1);
        l.set_wave(LfoWave::Saw);
        assert_eq!(l.next_locked(at(0.25, 1)), l.next_locked(at(3.25, 1)));
        assert_eq!(l.next_locked(at(0.25, 1)), l.next_locked(at(-0.75, 1)));
        // A hair below a whole number counts as that number.
        l.set_wave(LfoWave::Square);
        assert_eq!(l.next_locked(at(-1e-18, 1)), 1.0);
    }

    #[test]
    fn locked_sample_and_hold_holds_a_cycle_and_differs_by_seed() {
        let mut l = Lfo::new(1);
        l.set_wave(LfoWave::SampleAndHold);
        let steps = |l: &mut Lfo, seed| {
            (-20..20)
                .map(|cycle| {
                    let first = l.next_locked(at(f64::from(cycle), seed));
                    assert_eq!(l.next_locked(at(f64::from(cycle) + 0.9, seed)), first);
                    first
                })
                .collect::<Vec<_>>()
        };
        let one = steps(&mut l, 1);
        assert!(one.windows(2).all(|w| w[0] != w[1]), "{one:?}");
        assert!(one.iter().any(|&x| x > 0.3) && one.iter().any(|&x| x < -0.3));
        assert_ne!(one, steps(&mut l, 2));
    }

    #[test]
    fn running_on_from_a_locked_position_does_not_jump() {
        for wave in LfoWave::ALL {
            let mut l = Lfo::new(1);
            l.set_wave(wave);
            let locked = l.next_locked(at(7.3, 1));
            assert_eq!(l.next(2.0, 0.001), locked, "{wave:?}");
        }
    }

    #[test]
    fn a_synced_rate_is_not_clamped() {
        let mut l = Lfo::new(1);
        l.set_wave(LfoWave::Saw);
        // 200 Hz for 1 ms is a fifth of a cycle; clamped it would be 1/20.
        l.next_synced(step(200.0, 0.001));
        assert!((l.next_synced(step(200.0, 0.0)) - 0.4).abs() < 1e-6);
        l.advance_synced(step(f32::NAN, 0.001));
        l.advance_synced(step(-5.0, 0.001));
        assert!((l.next_synced(step(0.0, 0.0)) - 0.4).abs() < 1e-6);
    }

    #[test]
    fn frequency_by_rising_zero_crossings() {
        for &(rate, dt) in &[
            (1.0f32, 0.001f32),
            (5.0, 0.00033),
            (20.0, 0.0005),
            (0.5, 0.01),
        ] {
            let seconds = 20.0;
            let n = (seconds / dt) as usize;
            let v = run(LfoWave::Sine, 1, rate, dt, n);
            let crossings = v.windows(2).filter(|w| w[0] < 0.0 && w[1] >= 0.0).count();
            let expected = f64::from(rate) * f64::from(seconds);
            assert!(
                (crossings as f64 - expected).abs() <= 1.0,
                "rate {rate}: {crossings} vs {expected}"
            );
        }
    }

    #[test]
    fn shapes_match_formulas_at_known_phases() {
        // 8 steps per cycle: phases 0, 1/8, ... 7/8.
        let steps = |w| run(w, 1, 1.0, 0.125, 8);
        let sine = steps(LfoWave::Sine);
        for (i, v) in sine.iter().enumerate() {
            let want = (i as f64 / 8.0 * std::f64::consts::TAU).sin() as f32;
            assert!((v - want).abs() < 1e-6);
        }
        let tri = steps(LfoWave::Triangle);
        let want_tri = [0.0, 0.5, 1.0, 0.5, 0.0, -0.5, -1.0, -0.5];
        for (a, b) in tri.iter().zip(want_tri) {
            assert!((a - b).abs() < 1e-6, "{tri:?}");
        }
        let saw = steps(LfoWave::Saw);
        let want_saw = [0.0, 0.25, 0.5, 0.75, -1.0, -0.75, -0.5, -0.25];
        for (a, b) in saw.iter().zip(want_saw) {
            assert!((a - b).abs() < 1e-6, "{saw:?}");
        }
        let sq = steps(LfoWave::Square);
        assert_eq!(sq, [1.0, 1.0, 1.0, 1.0, -1.0, -1.0, -1.0, -1.0]);
    }

    #[test]
    fn output_stays_in_range() {
        for wave in LfoWave::ALL {
            for v in run(wave, 7, 13.7, 0.00137, 20_000) {
                assert!((-1.0..=1.0).contains(&v), "{wave:?}: {v}");
            }
        }
    }

    #[test]
    fn sample_and_hold_changes_once_per_cycle() {
        // 8 calls per cycle, 50 cycles.
        let v = run(LfoWave::SampleAndHold, 3, 2.0, 0.0625, 8 * 50);
        for cycle in v.chunks(8) {
            assert!(cycle.iter().all(|&x| x == cycle[0]), "{cycle:?}");
        }
        for pair in v.chunks(8).collect::<Vec<_>>().windows(2) {
            assert_ne!(pair[0][0], pair[1][0]);
        }
    }

    #[test]
    fn sample_and_hold_is_deterministic_per_seed() {
        let a = run(LfoWave::SampleAndHold, 5, 4.0, 0.01, 2000);
        assert_eq!(a, run(LfoWave::SampleAndHold, 5, 4.0, 0.01, 2000));
        assert_ne!(a, run(LfoWave::SampleAndHold, 6, 4.0, 0.01, 2000));
    }

    #[test]
    fn reset_restarts_at_the_phase_zero_value() {
        for wave in [LfoWave::Sine, LfoWave::Triangle, LfoWave::Saw] {
            let mut l = Lfo::new(1);
            l.set_wave(wave);
            for _ in 0..37 {
                l.next(3.0, 0.013);
            }
            l.reset();
            assert_eq!(l.next(3.0, 0.013), 0.0, "{wave:?}");
        }
        let mut l = Lfo::new(1);
        l.set_wave(LfoWave::Square);
        l.next(1.0, 0.7);
        l.reset();
        assert_eq!(l.next(1.0, 0.1), 1.0);
        // Sample-and-hold draws a fresh value and then holds it.
        let mut l = Lfo::new(1);
        l.set_wave(LfoWave::SampleAndHold);
        let before = l.next(1.0, 0.1);
        l.reset();
        let after = l.next(1.0, 0.1);
        assert_ne!(before, after);
        assert_eq!(after, l.next(1.0, 0.1));
    }

    #[test]
    fn rate_is_clamped_and_nan_safe() {
        // Rates above the maximum behave like the maximum.
        assert_eq!(
            run(LfoWave::Triangle, 1, 1e9, 0.001, 500),
            run(LfoWave::Triangle, 1, MAX_LFO_HZ, 0.001, 500)
        );
        assert_eq!(
            run(LfoWave::Triangle, 1, -4.0, 0.001, 500),
            run(LfoWave::Triangle, 1, MIN_LFO_HZ, 0.001, 500)
        );
        for rate in [f32::NAN, f32::NEG_INFINITY] {
            assert_eq!(
                run(LfoWave::Sine, 1, rate, 0.001, 500),
                run(LfoWave::Sine, 1, MIN_LFO_HZ, 0.001, 500)
            );
        }
        assert_eq!(
            run(LfoWave::Sine, 1, f32::INFINITY, 0.001, 500),
            run(LfoWave::Sine, 1, MAX_LFO_HZ, 0.001, 500)
        );
        // A NaN time step stalls the phase instead of poisoning it.
        let mut l = Lfo::new(1);
        l.next(5.0, f32::NAN);
        assert_eq!(l.next(5.0, 0.01), 0.0);
    }

    #[test]
    fn a_nan_or_negative_time_step_counts_as_zero() {
        let mut l = Lfo::new(1);
        l.next(5.0, f32::NAN);
        let a = l.next(5.0, 0.001);
        let b = l.next(5.0, 0.001);
        assert!(a.is_finite() && b.is_finite());
        assert!(b > a, "the phase still advances after a NaN step: {a} {b}");
        // A negative step must not run the phase backwards (-0.03 s at 5 Hz
        // would move it by -0.15 of a cycle).
        let mut l = Lfo::new(1);
        for _ in 0..3 {
            l.next(5.0, 0.01);
        }
        assert_eq!(l.next(5.0, -0.03), l.next(5.0, -0.03));
        let mut m = Lfo::new(1);
        for _ in 0..3 {
            m.next(5.0, 0.01);
        }
        assert_eq!(l.next(5.0, 0.01), m.next(5.0, 0.01));
    }

    #[test]
    fn deterministic_for_same_seed() {
        for wave in LfoWave::ALL {
            let a = run(wave, 9, 7.0, 0.0123, 1000);
            let b = run(wave, 9, 7.0, 0.0123, 1000);
            assert_eq!(
                a.iter().map(|x| x.to_bits()).collect::<Vec<_>>(),
                b.iter().map(|x| x.to_bits()).collect::<Vec<_>>()
            );
        }
    }
}
