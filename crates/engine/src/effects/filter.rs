//! Filter insert: a stereo pair of TPT state-variable filters.

use dsp::StereoBuf;
use dsp::svf::{FilterMode, Svf};
use project::model::EffectKind;

use super::{Effect, ProcessCtx, param_descs};

/// LP/HP/BP/Notch with resonance and input drive.
#[derive(Debug)]
pub struct FilterFx {
    l: Svf,
    r: Svf,
    cutoff_hz: f32,
    resonance: f32,
}

impl FilterFx {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let d = param_descs(EffectKind::Filter);
        let mut fx = Self {
            l: Svf::new(sample_rate),
            r: Svf::new(sample_rate),
            cutoff_hz: d[1].default,
            resonance: d[2].default,
        };
        fx.apply_cutoff();
        fx
    }

    fn apply_cutoff(&mut self) {
        self.l.set(self.cutoff_hz, self.resonance);
        self.r.set(self.cutoff_hz, self.resonance);
    }
}

impl Effect for FilterFx {
    fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.l = Svf::new(sr);
        self.r = Svf::new(sr);
        self.apply_cutoff();
    }

    fn reset(&mut self) {
        self.l.reset();
        self.r.reset();
    }

    fn set_param(&mut self, id: u16, v: f32) {
        let Some(d) = param_descs(EffectKind::Filter).get(usize::from(id)) else {
            return;
        };
        if v.is_nan() {
            return;
        }
        let v = d.clamp(v);
        match id {
            0 => {
                let mode = FilterMode::from_index(v as usize).unwrap_or_default();
                self.l.set_mode(mode);
                self.r.set_mode(mode);
            }
            1 => self.cutoff_hz = v,
            2 => self.resonance = v,
            _ => {
                self.l.set_drive(v);
                self.r.set_drive(v);
            }
        }
        if id == 1 || id == 2 {
            self.apply_cutoff();
        }
    }

    fn process(&mut self, buf: &mut StereoBuf, _ctx: &ProcessCtx, n: usize) {
        let n = n.min(buf.l.len());
        // Both channels in one loop: each waits for its own last sample, and
        // the processor works on the other one meanwhile. In locals, so that
        // the states need no trip through memory.
        let (mut left, mut right) = (self.l.clone(), self.r.clone());
        for (l, r) in buf.l[..n].iter_mut().zip(&mut buf.r[..n]) {
            *l = left.process(*l);
            *r = right.process(*r);
        }
        (self.l, self.r) = (left, right);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SR: f32 = 48_000.0;

    fn ctx() -> ProcessCtx<'static> {
        ProcessCtx {
            sidechain: None,
            bpm: 120.0,
            playing: false,
            clock: Default::default(),
        }
    }

    /// Steady-state amplitude of a sine through the filter.
    fn gain_at(fx: &mut FilterFx, freq_hz: f32) -> f32 {
        let mut peak = 0.0f32;
        let mut t = 0u64;
        for block in 0..300 {
            let mut b = StereoBuf::SILENT;
            for i in 0..64 {
                let ph = std::f64::consts::TAU * f64::from(freq_hz) * t as f64 / f64::from(SR);
                b.l[i] = ph.sin() as f32;
                b.r[i] = b.l[i];
                t += 1;
            }
            fx.process(&mut b, &ctx(), 64);
            if block >= 200 {
                peak = b.l.iter().fold(peak, |m, x| m.max(x.abs()));
            }
        }
        peak
    }

    #[test]
    fn lowpass_is_minus_3_db_at_cutoff_with_butterworth_resonance() {
        let mut fx = FilterFx::new(SR);
        fx.set_param(1, 2000.0);
        fx.set_param(2, 0.2929); // k = sqrt(2)
        let db = 20.0 * gain_at(&mut fx, 2000.0).log10();
        assert!((db + 3.01).abs() < 0.3, "{db}");
    }

    #[test]
    fn modes_pass_and_reject_the_right_bands() {
        let mut gains = Vec::new();
        for mode in [0.0, 1.0] {
            let mut fx = FilterFx::new(SR);
            fx.set_param(0, mode);
            fx.set_param(1, 1000.0);
            gains.push((gain_at(&mut fx, 100.0), gain_at(&mut fx, 10_000.0)));
        }
        assert!(gains[0].0 > 0.95 && gains[0].1 < 0.05);
        assert!(gains[1].0 < 0.05 && gains[1].1 > 0.95);
    }

    #[test]
    fn drive_zero_is_exact_bypass_of_saturation() {
        let mut a = FilterFx::new(SR);
        let mut reference = Svf::new(SR);
        reference.set(1000.0, 0.0);
        let mut b = StereoBuf::SILENT;
        for (i, x) in b.l.iter_mut().enumerate() {
            *x = ((i * 7) % 13) as f32 / 6.5 - 1.0;
        }
        let input = b;
        a.process(&mut b, &ctx(), 64);
        let expect: Vec<f32> = input.l.iter().map(|x| reference.process(*x)).collect();
        assert_eq!(b.l.to_vec(), expect);
    }

    #[test]
    fn hostile_params_stay_finite() {
        let mut fx = FilterFx::new(SR);
        let mut seed = 1u32;
        for step in 0..200 {
            for id in 0..6u16 {
                let v = [0.0, 1e30, -1e30, f32::INFINITY, 0.5, 3.0][(step + usize::from(id)) % 6];
                fx.set_param(id, v);
            }
            let mut b = StereoBuf::SILENT;
            for i in 0..64 {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                b.l[i] = (seed >> 8) as f32 / 8_388_608.0 - 1.0;
                b.r[i] = b.l[i];
            }
            fx.process(&mut b, &ctx(), 64);
            assert!(b.l.iter().chain(b.r.iter()).all(|x| x.is_finite()));
        }
    }
}
