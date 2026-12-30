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

/// Time constant of the glide to a live sustain change. Independent of the
/// decay time: a decay coefficient derived from sustain near 1.0 is ~0.
const SUSTAIN_GLIDE_S: f32 = 0.02;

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
    /// Glide toward a live sustain change (fixed time constant).
    sustain_coeff: f64,
    /// The coefficient of the release in progress (normal or fast).
    active_release_coeff: f64,
    /// Set by a fast release, which new settings must not replace. A flag, as
    /// a fast and a patch release time can give the same coefficient.
    fast: bool,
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
            sustain_coeff: 1.0,
            active_release_coeff: 1.0,
            fast: false,
        };
        env.set_params(params);
        env
    }

    /// Clamps and applies new settings. Safe mid-note: the current stage keeps
    /// going from the current level with the new rate.
    pub fn set_params(&mut self, params: AdsrParams) {
        let p = params.sanitized();
        let sr = self.sample_rate;
        self.params = p;
        self.attack_coeff = approach_coeff(p.attack_s, ATTACK_TARGET / (ATTACK_TARGET - 1.0), sr);
        let decay_start = 1.0 - (f64::from(p.sustain) - DECAY_UNDERSHOOT);
        let decay_end = END_EPSILON + DECAY_UNDERSHOOT;
        self.decay_coeff = approach_coeff(p.decay_s, (decay_start / decay_end).max(1.0 + 1e-6), sr);
        self.release_coeff = approach_coeff(p.release_s, RELEASE_RATIO, sr);
        self.sustain_coeff = approach_coeff(SUSTAIN_GLIDE_S, std::f64::consts::E, sr);
        if !self.fast {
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

    /// Starts the decay from full level, for a sound that is already there.
    pub fn start_decay(&mut self) {
        self.stage = Stage::Decay;
        self.level = 1.0;
    }

    /// Releases from the current level with the patch release time.
    pub fn note_off(&mut self) {
        if self.stage != Stage::Idle {
            self.stage = Stage::Release;
            self.active_release_coeff = self.release_coeff;
            self.fast = false;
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
            self.fast = true;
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
                    self.level += (s - self.level) * self.sustain_coeff;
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

/// Virtual sample rate of [`shape`]. Display-only: the curve is drawn by
/// stepping a real [`Adsr`] at this rate, so the engine rate is not needed.
pub const SHAPE_RATE_HZ: f32 = 2000.0;
/// First time on the log axis of [`shape`] (one step of [`MIN_ATTACK_S`]).
const SHAPE_MIN_T_S: f32 = 0.001;

/// Timeline of a curve drawn by [`shape`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeInfo {
    /// Length of the whole curve, at most [`MAX_STAGE_S`].
    pub total_s: f32,
    /// When the sustain level is reached (the end of the curve if it never is).
    pub hold_start_s: f32,
    /// When the note-off happens.
    pub release_start_s: f32,
    /// Number of [`Adsr`] steps taken, at most `MAX_STAGE_S * SHAPE_RATE_HZ`.
    pub steps: usize,
}

/// Draws the envelope of one note into `points` on a log time axis from 1 ms
/// to the end of the curve: note-on, attack and decay, `hold_s` at sustain,
/// note-off, release until idle. The curve is capped at [`MAX_STAGE_S`].
/// For display only (UI thread): it allocates.
pub fn shape(params: AdsrParams, hold_s: f32, points: &mut [f32]) -> ShapeInfo {
    shape_to(params, hold_s, 0.0, points)
}

/// Like [`shape`], but the log time axis ends at `axis_end_s` when that is
/// longer than the curve (the curve then reads 0 after its end), so several
/// envelopes can share one axis. [`ShapeInfo::total_s`] is still the curve's
/// own length.
pub fn shape_to(params: AdsrParams, hold_s: f32, axis_end_s: f32, points: &mut [f32]) -> ShapeInfo {
    let span = ShapeSpan { hold_s, axis_end_s };
    let steps = Steps::of_note(params, span);
    steps.fill_log_axis(span, points, Steps::nearest);
    steps.info
}

/// Like [`shape_to`], but straight between the steps of the envelope: near
/// 1 ms the points of a log axis are closer together than those.
pub fn shape_smooth_to(params: AdsrParams, span: ShapeSpan, points: &mut [f32]) -> ShapeInfo {
    let steps = Steps::of_note(params, span);
    steps.fill_log_axis(span, points, Steps::between);
    steps.info
}

/// The times of a drawn envelope.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ShapeSpan {
    /// How long the sustain is held before the note-off.
    pub hold_s: f32,
    /// Where the axis ends, if the curve is not longer.
    pub axis_end_s: f32,
}

/// The envelope of one note, one level per `1 / SHAPE_RATE_HZ` from the
/// note-on; there is at least one.
struct Steps {
    levels: Vec<f32>,
    info: ShapeInfo,
}

impl Steps {
    fn of_note(params: AdsrParams, span: ShapeSpan) -> Self {
        let hold_s = span.hold_s;
        let max_steps = (MAX_STAGE_S * SHAPE_RATE_HZ) as usize;
        let mut env = Adsr::new(params, SHAPE_RATE_HZ);
        let mut levels = vec![0.0f32];
        env.note_on();
        while matches!(env.stage(), Stage::Attack | Stage::Decay) && levels.len() <= max_steps {
            levels.push(env.next_value());
        }
        let hold_start = levels.len() - 1;
        let hold_steps = (hold_s.max(0.0) * SHAPE_RATE_HZ) as usize; // NaN gives 0
        let release_start = if env.is_idle() {
            hold_start
        } else {
            hold_start.saturating_add(hold_steps).min(max_steps)
        };
        while !env.is_idle() && levels.len() <= release_start {
            levels.push(env.next_value());
        }
        env.note_off();
        while !env.is_idle() && levels.len() <= max_steps {
            levels.push(env.next_value());
        }
        let steps = levels.len() - 1;
        let info = ShapeInfo {
            total_s: steps as f32 / SHAPE_RATE_HZ,
            hold_start_s: hold_start as f32 / SHAPE_RATE_HZ,
            release_start_s: release_start.min(steps) as f32 / SHAPE_RATE_HZ,
            steps,
        };
        Self { levels, info }
    }

    /// The level at the step nearest to `at`, counted in steps.
    fn nearest(&self, at: f32) -> f32 {
        self.levels[(at.round() as usize).min(self.levels.len() - 1)]
    }

    /// The level at `at`, on the line between the steps around it.
    fn between(&self, at: f32) -> f32 {
        let last = self.levels.len() - 1;
        // Held to the last step first: the axis may end at infinity.
        let at = at.min(last as f32);
        let step = at as usize;
        let (from, to) = (self.levels[step], self.levels[(step + 1).min(last)]);
        from + (to - from) * at.fract()
    }

    /// Samples the levels at log-spaced times, up to the later one of
    /// `span.axis_end_s` and the end of the curve.
    fn fill_log_axis(&self, span: ShapeSpan, points: &mut [f32], sample: fn(&Self, f32) -> f32) {
        let last = points.len().saturating_sub(1).max(1) as f32;
        let end_s = self.info.total_s.max(span.axis_end_s);
        let ratio = (end_s / SHAPE_MIN_T_S).max(1.0);
        for (i, p) in points.iter_mut().enumerate() {
            let t = SHAPE_MIN_T_S * ratio.powf(i as f32 / last);
            *p = sample(self, t * SHAPE_RATE_HZ);
        }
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
    fn raising_sustain_to_one_mid_note_converges_quickly() {
        let mut env = Adsr::new(params(0.001, 0.01, 0.5, 0.1), SR);
        env.note_on();
        for _ in 0..SR as usize / 2 {
            env.next_value();
        }
        assert_eq!(env.stage(), Stage::Sustain);
        env.set_params(params(0.001, 0.01, 1.0, 0.1));
        for _ in 0..SR as usize {
            env.next_value();
        }
        assert!(env.level() > 0.9999, "level {} after 1 s", env.level());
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
    fn a_fast_release_as_long_as_the_patch_release_outlasts_new_settings() {
        for release_s in [0.002, 0.005] {
            let mut env = Adsr::new(params(0.001, 1.0, 0.5, release_s), SR);
            env.note_on();
            time_in(&mut env, Stage::Attack);
            env.fast_release(0.005);
            env.set_params(params(0.001, 1.0, 0.5, 2.0));
            assert!(close(time_in(&mut env, Stage::Release), 0.005));
            // The next note releases with the new time.
            env.note_on();
            time_in(&mut env, Stage::Attack);
            env.note_off();
            assert!(time_in(&mut env, Stage::Release) > SR as usize);
        }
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

    fn curve(p: AdsrParams, hold_s: f32) -> (ShapeInfo, Vec<f32>) {
        let mut pts = vec![0.0; 256];
        let info = shape(p, hold_s, &mut pts);
        (info, pts)
    }

    #[test]
    fn shape_attack_reaches_one() {
        let (info, pts) = curve(params(0.05, 0.2, 0.5, 0.3), 0.5);
        assert!(info.total_s > 0.5);
        let peak_idx = pts.iter().position(|&v| v >= 0.999).expect("reaches 1");
        // The log axis puts the peak at about the attack time.
        let t = 0.001 * (info.total_s / 0.001).powf(peak_idx as f32 / 255.0);
        assert!(t < 0.05 * 1.3, "peak at {t} s");
        assert!(pts.iter().all(|&v| (0.0..=1.0).contains(&v)));
    }

    #[test]
    fn shape_hold_equals_sustain() {
        let (info, pts) = curve(params(0.01, 0.1, 0.4, 0.3), 1.0);
        assert!((info.release_start_s - info.hold_start_s - 1.0).abs() < 1e-3);
        let t = 0.5 * (info.hold_start_s + info.release_start_s);
        let idx = (255.0 * (t / 0.001).ln() / (info.total_s / 0.001).ln()).round() as usize;
        assert!((pts[idx] - 0.4).abs() < 1e-3, "{}", pts[idx]);
        assert!(pts[255] < 1e-3, "ends silent: {}", pts[255]);
    }

    #[test]
    fn shape_sustain_zero_ends_early() {
        let (info, pts) = curve(params(0.01, 0.1, 0.0, 5.0), 2.0);
        assert!(info.total_s < 0.5, "{}", info.total_s);
        assert_eq!(info.hold_start_s, info.total_s);
        assert_eq!(pts[255], 0.0);
    }

    #[test]
    fn shape_total_capped_at_30s() {
        let (info, pts) = curve(params(30.0, 30.0, 0.5, 30.0), 100.0);
        assert!(info.total_s <= MAX_STAGE_S);
        assert!(info.release_start_s <= info.total_s);
        assert!(pts.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn shape_step_budget() {
        let budget = (MAX_STAGE_S * SHAPE_RATE_HZ) as usize;
        let (info, _) = curve(params(30.0, 30.0, 0.5, 30.0), 30.0);
        assert!(info.steps <= budget, "{} steps", info.steps);
        let (info, _) = curve(params(f32::NAN, 0.1, f32::NAN, 0.1), f32::NAN);
        assert!(info.steps <= budget, "{} steps", info.steps);
        let (info, pts) = curve(params(0.01, 0.01, 0.5, 0.01), f32::INFINITY);
        assert!(info.steps <= budget, "{} steps", info.steps);
        assert!(pts.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn shape_handles_tiny_buffers() {
        let p = AdsrParams::default();
        shape(p, 0.1, &mut []);
        let mut one = [9.0];
        shape(p, 0.1, &mut one);
        assert!(one[0] <= 1.0);
    }

    #[test]
    fn a_smooth_shape_has_no_stairs() {
        // Eight steps of attack, over most of the axis.
        let p = params(0.008, 0.002, 1.0, 0.001);
        let mut stairs = [0.0; 200];
        let info = shape(p, 0.0, &mut stairs);
        let mut smooth = [0.0; 200];
        let span = |hold_s, axis_end_s| ShapeSpan { hold_s, axis_end_s };
        assert_eq!(shape_smooth_to(p, span(0.0, 0.0), &mut smooth), info);
        let flat = |points: &[f32]| {
            let rising = points[..100].windows(2);
            rising.filter(|w| w[0] == w[1]).count()
        };
        assert!(flat(&stairs) > 50, "{}", flat(&stairs));
        assert_eq!(flat(&smooth), 0);
        for (a, b) in stairs.iter().zip(&smooth).take(100) {
            assert!((a - b).abs() < 0.3, "{a} {b}");
        }
        shape_smooth_to(p, span(f32::NAN, f32::INFINITY), &mut smooth);
        assert!(smooth.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn shape_to_extends_the_axis_and_keeps_the_curve() {
        let p = params(0.01, 0.1, 0.5, 0.05);
        let mut own = [0.0; 64];
        let info = shape(p, 0.2, &mut own);
        let mut same = [0.0; 64];
        assert_eq!(shape_to(p, 0.2, 0.0, &mut same), info);
        assert_eq!(own, same, "no axis end is the curve's own end");
        let mut wide = [0.0; 64];
        let wide_info = shape_to(p, 0.2, 10.0, &mut wide);
        assert_eq!(wide_info, info, "the timeline is the curve's own");
        assert_eq!(wide[63], 0.0, "idle after the curve's end");
        let own_end = own.iter().rposition(|&v| v > 0.01).unwrap();
        let wide_end = wide.iter().rposition(|&v| v > 0.01).unwrap();
        assert!(
            wide_end < own_end,
            "the same curve ends earlier on a longer axis"
        );
    }
}
