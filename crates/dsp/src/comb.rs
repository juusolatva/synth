//! Freeverb comb and allpass filters (PLAN.md 5.3).

use crate::coeff::{flush, sanitize};

/// Length in samples of a 44.1 kHz tuning at another sample rate (at least 1).
#[must_use]
pub fn scaled_len(base_44k1: usize, sample_rate: f32) -> usize {
    ((base_44k1 as f32 * sample_rate / 44_100.0).round() as usize).max(1)
}

/// Lowpass-feedback comb. `damp1 = damping`, `damp2 = 1 - damping`.
#[derive(Debug, Clone)]
pub struct Comb {
    buf: Box<[f32]>,
    idx: usize,
    feedback: f32,
    damp1: f32,
    damp2: f32,
    store: f32,
}

impl Comb {
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)].into_boxed_slice(),
            idx: 0,
            feedback: 0.0,
            damp1: 0.0,
            damp2: 1.0,
            store: 0.0,
        }
    }

    pub fn set_feedback(&mut self, feedback: f32) {
        self.feedback = feedback;
    }

    /// `damping` 0 (bright) ..= 1 (dark).
    pub fn set_damping(&mut self, damping: f32) {
        self.damp1 = damping;
        self.damp2 = 1.0 - damping;
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        false
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let out = self.buf[self.idx];
        self.store = flush(out * self.damp2 + self.store * self.damp1);
        self.buf[self.idx] = flush(sanitize(x) + self.store * self.feedback);
        self.idx += 1;
        if self.idx == self.buf.len() {
            self.idx = 0;
        }
        out
    }

    pub fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
        self.store = 0.0;
    }
}

/// Schroeder allpass with fixed feedback 0.5: `w = x + g*d`, `y = d - g*w`
/// (unit magnitude at every frequency).
#[derive(Debug, Clone)]
pub struct Allpass {
    buf: Box<[f32]>,
    idx: usize,
}

const ALLPASS_FEEDBACK: f32 = 0.5;

impl Allpass {
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            buf: vec![0.0; len.max(1)].into_boxed_slice(),
            idx: 0,
        }
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.buf.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        false
    }

    #[inline]
    pub fn process(&mut self, x: f32) -> f32 {
        let d = self.buf[self.idx];
        let w = flush(sanitize(x) + ALLPASS_FEEDBACK * d);
        self.buf[self.idx] = w;
        self.idx += 1;
        if self.idx == self.buf.len() {
            self.idx = 0;
        }
        d - ALLPASS_FEEDBACK * w
    }

    pub fn reset(&mut self) {
        self.buf.fill(0.0);
        self.idx = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaled_len_rounds_and_right_offset_23() {
        assert_eq!(scaled_len(1116, 44_100.0), 1116);
        assert_eq!(scaled_len(1116, 48_000.0), 1215); // 1214.69
        assert_eq!(scaled_len(556, 96_000.0), 1210); // 1210.35
        assert_eq!(scaled_len(1, 8_000.0), 1);
        assert_eq!(scaled_len(0, 48_000.0), 1);
        // Right channel: the offset is added before scaling.
        let right = scaled_len(1116 + 23, 48_000.0);
        assert_eq!(right, 1240); // 1239.8
        assert_ne!(right, scaled_len(1116, 48_000.0) + 23);
        assert_eq!(
            scaled_len(1116 + 23, 44_100.0) - scaled_len(1116, 44_100.0),
            23
        );
    }

    #[test]
    fn comb_decay_matches_feedback() {
        let len = 100;
        let mut c = Comb::new(len);
        c.set_feedback(0.8);
        c.set_damping(0.0);
        let mut out = Vec::new();
        for n in 0..len * 5 {
            out.push(c.process(if n == 0 { 1.0 } else { 0.0 }));
        }
        // The impulse comes back after one buffer length, then every echo is
        // scaled by the feedback (damping 0 leaves the filter transparent).
        assert_eq!(out[0], 0.0);
        assert!((out[len] - 1.0).abs() < 1e-6);
        assert!((out[2 * len] - 0.8).abs() < 1e-6);
        assert!((out[3 * len] - 0.64).abs() < 1e-6);
        assert!((out[4 * len] - 0.512).abs() < 1e-6);
    }

    #[test]
    fn comb_damping_darkens_and_tail_reaches_exact_zero() {
        let mut c = Comb::new(50);
        c.set_feedback(0.5);
        c.set_damping(0.5);
        let mut last = 1.0;
        for n in 0..20_000 {
            last = c.process(if n == 0 { 1.0 } else { 0.0 });
            assert!(!last.is_subnormal());
        }
        assert_eq!(last, 0.0);
    }

    #[test]
    fn allpass_energy_preserved() {
        let mut a = Allpass::new(113);
        let mut e = 0.0_f64;
        for n in 0..20_000 {
            let y = a.process(if n == 0 { 1.0 } else { 0.0 });
            e += f64::from(y) * f64::from(y);
        }
        assert!((e - 1.0).abs() < 1e-4, "{e}");
    }

    #[test]
    fn reset_clears_and_nan_is_sanitised() {
        let mut c = Comb::new(10);
        c.set_feedback(0.9);
        c.process(f32::NAN);
        c.process(1.0);
        c.reset();
        for _ in 0..30 {
            assert_eq!(c.process(0.0), 0.0);
        }
        let mut a = Allpass::new(10);
        a.process(1.0);
        a.reset();
        for _ in 0..30 {
            assert_eq!(a.process(0.0), 0.0);
        }
        assert!(a.process(f32::INFINITY).is_finite());
    }
}
