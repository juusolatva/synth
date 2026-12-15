//! Exponential-approach ADSR envelope with explicit per-stage targets
//! (PLAN.md 3.4). Runs per sample.
//!
//! - **Attack** aims at 1.2 and ends when the level reaches 1.0.
//! - **Decay** aims at `sustain - 1e-3` and ends within 1e-4 of sustain, then
//!   holds at exactly sustain. With sustain 0 the envelope goes idle instead.
//! - **Release** aims at -1e-4 and goes idle below 1e-4, so no denormal tail.
//!
//! Stage times are full-range: attack is 0 to 1, decay is 1 to sustain and
//! release is 1 to silence (-80 dB). A retrigger or a note-off starts the next
//! stage from the current level and never jumps.

// The level runs in f64: with 30 s stages the per-sample step near the end
// of a decay is below f32 resolution and an f32 level would stall.
const ATTACK_TARGET: f64 = 1.2;
const DECAY_UNDERSHOOT: f64 = 1e-3;
const END_EPSILON: f64 = 1e-4;
const RELEASE_TARGET: f64 = -1e-4;
/// Release distance ratio: from 1.0 down to [`END_EPSILON`], aiming at [`RELEASE_TARGET`].
const RELEASE_RATIO: f64 = (1.0 - RELEASE_TARGET) / (END_EPSILON - RELEASE_TARGET);

pub const MIN_ATTACK_S: f32 = 0.001;
pub const MIN_DECAY_S: f32 = 0.001;
pub const MIN_RELEASE_S: f32 = 0.002;
/// Longest stage time. Keeps coefficients well away from zero.
pub const MAX_STAGE_S: f32 = 30.0;

/// Envelope settings. Out-of-range values are clamped by [`Adsr::set_params`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AdsrParams {
    pub attack_s: f32,
    pub decay_s: f32,
    pub sustain: f32,
    pub release_s: f32,
}

impl Default for AdsrParams {
    fn default() -> Self {
        Self {
            attack_s: 0.005,
            decay_s: 0.2,
            sustain: 0.7,
            release_s: 0.25,
        }
    }
}

impl AdsrParams {
    /// All values clamped to their ranges; NaN takes the default.
    #[must_use]
    pub fn sanitized(self) -> Self {
        let d = Self::default();
        let time = |v: f32, min: f32, default: f32| {
            if v.is_nan() {
                default
            } else {
                v.clamp(min, MAX_STAGE_S)
            }
        };
        Self {
            attack_s: time(self.attack_s, MIN_ATTACK_S, d.attack_s),
            decay_s: time(self.decay_s, MIN_DECAY_S, d.decay_s),
            sustain: if self.sustain.is_nan() {
                d.sustain
            } else {
                self.sustain.clamp(0.0, 1.0)
            },
            release_s: time(self.release_s, MIN_RELEASE_S, d.release_s),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Idle,
    Attack,
    Decay,
    Sustain,
    Release,
}

#[derive(Debug, Clone)]
pub struct Adsr {
    sample_rate: f32,
    params: AdsrParams,
    stage: Stage,
    level: f64,
    attack_coeff: f64,
    decay_coeff: f64,
    release_coeff: f64,
    /// The coefficient of the release in progress (normal or fast).
    active_release_coeff: f64,
}

/// Per-sample coefficient of a one-pole approach that covers a distance ratio
/// of `ratio` (start distance over end distance from the target) in `time_s`.
fn approach_coeff(time_s: f32, ratio: f64, sample_rate: f32) -> f64 {
    let samples = (f64::from(time_s) * f64::from(sample_rate)).max(1.0);
    (1.0 - (-ratio.ln() / samples).exp()).clamp(1e-12, 1.0)
}

impl Adsr {
    #[must_use]
    pub fn new(params: AdsrParams, sample_rate: f32) -> Self {
        let mut env = Self {
            sample_rate,
            params,
            stage: Stage::Idle,
            level: 0.0,
            attack_coeff: 1.0,
            decay_coeff: 1.0,
            release_coeff: 1.0,
            active_release_coeff: 1.0,
        };
        env.set_params(params);
        env
    }

    /// Clamps and applies new settings. Safe mid-note: the current stage keeps
    /// going from the current level with the new rate.
    pub fn set_params(&mut self, params: AdsrParams) {
        let p = params.sanitized();
        let sr = self.sample_rate;
        let releasing_normally = self.active_release_coeff == self.release_coeff;
        self.params = p;
        self.attack_coeff = approach_coeff(p.attack_s, ATTACK_TARGET / (ATTACK_TARGET - 1.0), sr);
        let decay_start = 1.0 - (f64::from(p.sustain) - DECAY_UNDERSHOOT);
        let decay_end = END_EPSILON + DECAY_UNDERSHOOT;
        self.decay_coeff = approach_coeff(p.decay_s, (decay_start / decay_end).max(1.0 + 1e-6), sr);
        self.release_coeff = approach_coeff(p.release_s, RELEASE_RATIO, sr);
        if releasing_normally {
            self.active_release_coeff = self.release_coeff;
        }
    }

    #[must_use]
    pub fn params(&self) -> AdsrParams {
        self.params
    }

    /// Starts (or restarts) the attack from the current level.
    pub fn note_on(&mut self) {
        self.stage = Stage::Attack;
    }

    /// Releases from the current level with the patch release time.
    pub fn note_off(&mut self) {
        if self.stage != Stage::Idle {
            self.stage = Stage::Release;
            self.active_release_coeff = self.release_coeff;
        }
    }

    /// Releases from the current level over `time_s` (full range), regardless
    /// of the patch. Used by panic and all-notes-off.
    pub fn fast_release(&mut self, time_s: f32) {
        if self.stage != Stage::Idle {
            let time_s = if time_s.is_nan() {
                MIN_RELEASE_S
            } else {
                time_s.clamp(MIN_RELEASE_S, MAX_STAGE_S)
            };
            let coeff = approach_coeff(time_s, RELEASE_RATIO, self.sample_rate);
            // Never slow down a release that is already faster.
            if self.stage != Stage::Release || coeff > self.active_release_coeff {
                self.active_release_coeff = coeff;
            }
            self.stage = Stage::Release;
        }
    }

    /// Silences immediately. Only for voices that are not sounding.
    pub fn reset(&mut self) {
        self.stage = Stage::Idle;
        self.level = 0.0;
    }

    #[must_use]
    pub fn stage(&self) -> Stage {
        self.stage
    }

    #[must_use]
    pub fn level(&self) -> f32 {
        self.level as f32
    }

    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.stage == Stage::Idle
    }

    #[must_use]
    pub fn is_releasing(&self) -> bool {
        self.stage == Stage::Release
    }

    #[inline]
    pub fn next_value(&mut self) -> f32 {
        match self.stage {
            Stage::Idle => {}
            Stage::Attack => {
                self.level += (ATTACK_TARGET - self.level) * self.attack_coeff;
                if self.level >= 1.0 {
                    self.level = 1.0;
                    self.stage = Stage::Decay;
                }
            }
            Stage::Decay if self.level < f64::from(self.params.sustain) => {
                // Sustain was raised above the level mid-decay: hold here and
                // let the Sustain stage glide up, rather than jumping.
                self.stage = Stage::Sustain;
            }
            Stage::Decay => {
                let s = f64::from(self.params.sustain);
                self.level += (s - DECAY_UNDERSHOOT - self.level) * self.decay_coeff;
                if self.level - s <= END_EPSILON {
                    self.level = s;
                    self.stage = if s <= END_EPSILON {
                        self.level = 0.0;
                        Stage::Idle
                    } else {
                        Stage::Sustain
                    };
                }
            }
            Stage::Sustain => {
                // Follows a live sustain change smoothly instead of jumping.
                let s = f64::from(self.params.sustain);
                if self.level != s {
                    self.level += (s - self.level) * self.decay_coeff;
                    if (self.level - s).abs() <= END_EPSILON * 0.1 {
                        self.level = s;
                    }
                }
                if self.level <= END_EPSILON {
                    self.level = 0.0;
                    self.stage = Stage::Idle;
                }
            }
            Stage::Release => {
                self.level += (RELEASE_TARGET - self.level) * self.active_release_coeff;
                if self.level < END_EPSILON {
                    self.level = 0.0;
                    self.stage = Stage::Idle;
                }
            }
        }
        self.level as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn params(a: f32, d: f32, s: f32, r: f32) -> AdsrParams {
        AdsrParams {
            attack_s: a,
            decay_s: d,
            sustain: s,
            release_s: r,
        }
    }

    /// Samples until the stage changes away from `stage`.
    fn time_in(env: &mut Adsr, stage: Stage) -> usize {
        let mut n = 0;
        while env.stage() == stage {
            env.next_value();
            n += 1;
            assert!(n < 60 * SR as usize, "stuck in {stage:?}");
        }
        n
    }

    fn close(samples: usize, seconds: f32) -> bool {
        (samples as f32 - seconds * SR).abs() <= 1.0 + seconds * SR * 0.002
    }

    #[test]
    fn stage_times_match_the_settings() {
        for &(a, d, s, r) in &[
            (0.01, 0.2, 0.5, 0.3),
            (0.001, 0.05, 0.8, 0.002),
            (2.0, 1.0, 0.25, 4.0),
        ] {
            let mut env = Adsr::new(params(a, d, s, r), SR);
            env.note_on();
            let ta = time_in(&mut env, Stage::Attack);
            assert!(close(ta, a), "attack {ta} samples for {a} s");
            assert_eq!(env.level(), 1.0);
            let td = time_in(&mut env, Stage::Decay);
            assert!(close(td, d), "decay {td} samples for {d} s");
            assert_eq!(env.stage(), Stage::Sustain);
            assert_eq!(env.level(), s, "holds at exactly sustain");
            for _ in 0..1000 {
                assert_eq!(env.next_value(), s);
            }
            // Release from sustain takes the share of the full-range time that
            // the distance from `s` down to -80 dB covers.
            env.note_off();
            let tr = time_in(&mut env, Stage::Release);
            let expected = r * ((s + 1e-4) / 2e-4).ln() / (1.0001f32 / 2e-4).ln();
            assert!(
                close(tr, expected),
                "release {tr} samples, expected {} s",
                expected
            );
            assert_eq!(env.stage(), Stage::Idle);
            assert_eq!(env.level(), 0.0);
        }
    }

    #[test]
    fn full_release_time_is_from_full_level() {
        let mut env = Adsr::new(params(0.001, 0.001, 1.0, 0.5), SR);
        env.note_on();
        time_in(&mut env, Stage::Attack);
        // Sustain 1: the decay is already within reach of sustain.
        env.next_value();
        assert_eq!(env.stage(), Stage::Sustain);
        env.note_off();
        assert!(close(time_in(&mut env, Stage::Release), 0.5));
    }

    #[test]
    fn retrigger_and_note_off_never_jump() {
        let mut env = Adsr::new(params(0.01, 0.1, 0.6, 0.2), SR);
        let mut prev = 0.0f32;
        let mut max_step = 0.0f32;
        let mut step = |env: &mut Adsr, n: usize| {
            for _ in 0..n {
                let v = env.next_value();
                max_step = max_step.max((v - prev).abs());
                prev = v;
            }
        };
        env.note_on();
        step(&mut env, 200); // mid-attack
        env.note_off();
        step(&mut env, 300); // mid-release
        env.note_on();
        step(&mut env, 5000); // into sustain
        env.note_off();
        step(&mut env, 100);
        env.note_on();
        step(&mut env, 100);
        env.fast_release(0.05);
        step(&mut env, 48_000);
        assert_eq!(env.stage(), Stage::Idle);
        // The steepest legitimate step is the start of a 10 ms attack from 0.
        let attack_start = (1.2 * approach_coeff(0.01, 6.0, SR)) as f32;
        assert!(
            max_step <= attack_start * 1.0001,
            "max step {max_step} vs {attack_start}"
        );
    }

    #[test]
    fn retrigger_attacks_from_the_current_level() {
        let mut env = Adsr::new(params(0.01, 0.1, 0.5, 0.5), SR);
        env.note_on();
        time_in(&mut env, Stage::Attack);
        time_in(&mut env, Stage::Decay);
        env.note_off();
        for _ in 0..1000 {
            env.next_value();
        }
        let before = env.level();
        assert!(before > 0.1 && before < 0.5);
        env.note_on();
        let after = env.next_value();
        assert!(
            after > before && after - before < 0.01,
            "{before} -> {after}"
        );
        // Attack from part-way up is shorter than a full attack.
        let rest = time_in(&mut env, Stage::Attack);
        assert!(rest < (0.01 * SR) as usize);
    }

    #[test]
    fn zero_sustain_goes_idle_after_the_decay() {
        let mut env = Adsr::new(params(0.001, 0.05, 0.0, 1.0), SR);
        env.note_on();
        time_in(&mut env, Stage::Attack);
        let td = time_in(&mut env, Stage::Decay);
        assert!(close(td, 0.05), "{td}");
        assert_eq!(env.stage(), Stage::Idle);
        assert_eq!(env.level(), 0.0);
    }

    #[test]
    fn note_off_while_idle_stays_idle() {
        let mut env = Adsr::new(AdsrParams::default(), SR);
        env.note_off();
        env.fast_release(0.01);
        assert!(env.is_idle());
        assert_eq!(env.next_value(), 0.0);
    }

    #[test]
    fn fast_release_overrides_a_slow_release_but_not_a_faster_one() {
        let mut env = Adsr::new(params(0.001, 0.001, 1.0, 10.0), SR);
        env.note_on();
        for _ in 0..200 {
            env.next_value();
        }
        env.note_off();
        env.fast_release(0.03);
        let t = time_in(&mut env, Stage::Release);
        assert!(close(t, 0.03), "{t}");

        let mut env = Adsr::new(params(0.001, 0.001, 1.0, 0.003), SR);
        env.note_on();
        for _ in 0..200 {
            env.next_value();
        }
        env.note_off();
        env.fast_release(0.03); // slower than the patch release: ignored
        let t = time_in(&mut env, Stage::Release);
        assert!(close(t, 0.003), "{t}");
    }

    #[test]
    fn live_sustain_change_is_smooth() {
        let mut env = Adsr::new(params(0.001, 0.05, 0.8, 0.1), SR);
        env.note_on();
        time_in(&mut env, Stage::Attack);
        time_in(&mut env, Stage::Decay);
        let mut p = env.params();
        p.sustain = 0.3;
        env.set_params(p);
        let mut prev = env.level();
        for _ in 0..48_000 {
            let v = env.next_value();
            assert!(v <= prev && prev - v < 0.01);
            prev = v;
        }
        assert_eq!(env.level(), 0.3);
        p.sustain = 0.0;
        env.set_params(p);
        time_in(&mut env, Stage::Sustain);
        assert_eq!(env.stage(), Stage::Idle);
    }

    #[test]
    fn raising_sustain_mid_decay_glides_instead_of_jumping() {
        let mut env = Adsr::new(params(0.001, 1.0, 0.2, 0.1), SR);
        env.note_on();
        for _ in 0..10_000 {
            env.next_value();
        }
        assert_eq!(env.stage(), Stage::Decay);
        let before = env.level();
        let mut p = env.params();
        p.sustain = 0.9;
        env.set_params(p);
        let mut prev = before;
        for _ in 0..200_000 {
            let v = env.next_value();
            assert!((v - prev).abs() < 0.001, "step {prev} -> {v}");
            prev = v;
        }
        assert_eq!((env.stage(), env.level()), (Stage::Sustain, 0.9));
    }

    #[test]
    fn a_normal_release_after_a_fast_one_uses_the_patch_time() {
        let mut env = Adsr::new(params(0.001, 0.001, 1.0, 0.5), SR);
        env.note_on();
        time_in(&mut env, Stage::Attack);
        env.next_value();
        env.fast_release(0.005);
        time_in(&mut env, Stage::Release);
        env.note_on();
        time_in(&mut env, Stage::Attack);
        env.next_value();
        env.note_off();
        assert!(close(time_in(&mut env, Stage::Release), 0.5));
    }

    #[test]
    fn attack_curve_aims_at_1_2() {
        // Half-way through a 100 ms attack: 1.2 * (1 - 6^-0.5) = 0.7101.
        let mut env = Adsr::new(params(0.1, 0.1, 0.5, 0.1), SR);
        env.note_on();
        for _ in 0..2400 {
            env.next_value();
        }
        assert!((env.level() - 0.7101).abs() < 0.002, "{}", env.level());
    }

    #[test]
    fn params_are_clamped() {
        let p = params(0.0, -1.0, 7.0, f32::NAN).sanitized();
        assert_eq!(p.attack_s, MIN_ATTACK_S);
        assert_eq!(p.decay_s, MIN_DECAY_S);
        assert_eq!(p.sustain, 1.0);
        assert_eq!(p.release_s, AdsrParams::default().release_s);
        let p = params(1e9, 1e9, -1.0, 1e9).sanitized();
        assert_eq!(
            (p.attack_s, p.decay_s, p.sustain, p.release_s),
            (MAX_STAGE_S, MAX_STAGE_S, 0.0, MAX_STAGE_S)
        );
        // The most extreme settings still finish every stage.
        for p in [params(0.0, 0.0, 0.0, 0.0), params(1e9, 1e9, 0.999_95, 1e9)] {
            let mut env = Adsr::new(p, SR);
            env.note_on();
            time_in(&mut env, Stage::Attack);
            if env.stage() == Stage::Decay {
                time_in(&mut env, Stage::Decay);
            }
            env.note_off();
            time_in(&mut env, Stage::Release);
        }
    }

    #[test]
    fn levels_are_never_subnormal_or_out_of_range() {
        let mut env = Adsr::new(params(0.001, 0.003, 0.0001, 0.002), SR);
        for round in 0..20 {
            env.note_on();
            for _ in 0..(round * 37) {
                let v = env.next_value();
                assert!(!v.is_subnormal() && (0.0..=1.0).contains(&v), "{v}");
            }
            env.note_off();
            for _ in 0..2000 {
                let v = env.next_value();
                assert!(!v.is_subnormal() && (0.0..=1.0).contains(&v), "{v}");
            }
        }
    }
}
