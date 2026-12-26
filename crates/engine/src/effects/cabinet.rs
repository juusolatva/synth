//! Cabinet insert (PLAN.md 5.3): the speaker cabinets and amps of
//! [`dsp::cab`] as an effect. The filters, the crossfade of a change of type
//! or amp and the gliding knobs are all in `dsp`.

use dsp::StereoBuf;
use dsp::cab::Cabinet as Filters;
use project::model::EffectKind;

use super::{Effect, ProcessCtx, param_descs};

const TYPE: u16 = 0;
const TONE: u16 = 1;
const LOW_RES: u16 = 2;
const MIX: u16 = 3;
const OUTPUT: u16 = 4;
const AMP: u16 = 5;

/// How long the filters ring: below -100 dB of an impulse's peak by then at
/// every setting.
const TAIL_S: f32 = 0.1;

/// A guitar speaker cabinet, with or without an amp before it.
#[derive(Debug)]
pub struct Cabinet {
    sr: f32,
    filters: Filters,
}

impl Cabinet {
    /// A cabinet at its default parameters.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        Self {
            sr: sample_rate,
            filters: Filters::new(sample_rate),
        }
    }
}

impl Effect for Cabinet {
    fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr;
        self.filters.set_sample_rate(sr);
    }

    fn reset(&mut self) {
        self.filters.reset();
    }

    fn set_param(&mut self, id: u16, v: f32) {
        let Some(d) = param_descs(EffectKind::Cabinet).get(usize::from(id)) else {
            return;
        };
        if v.is_nan() {
            return;
        }
        let v = d.clamp(v);
        match id {
            TYPE => self.filters.set_type(v as usize),
            TONE => self.filters.set_tone(v),
            LOW_RES => self.filters.set_low_res_db(v),
            MIX => self.filters.set_mix(v),
            OUTPUT => self.filters.set_output_db(v),
            AMP => self.filters.set_amp(v as usize),
            _ => {}
        }
    }

    fn process(&mut self, buf: &mut StereoBuf, _ctx: &ProcessCtx, n: usize) {
        let n = n.min(buf.l.len());
        self.filters.process(&mut buf.l[..n], &mut buf.r[..n]);
    }

    fn tail_samples(&self) -> usize {
        (TAIL_S * self.sr) as usize
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names of the `type` knob are one per cabinet of `dsp`, and the
    /// default is the same one.
    #[test]
    fn the_type_knob_matches_the_cabinets() {
        let d = &param_descs(EffectKind::Cabinet)[usize::from(TYPE)];
        assert_eq!(d.max as usize + 1, dsp::cab::voicing::TYPES.len());
        assert_eq!(d.default as usize, dsp::cab::voicing::DEFAULT_TYPE);
    }

    /// The `amp` knob has none and then one name per amp of `dsp`, and none is
    /// the default.
    #[test]
    fn the_amp_knob_matches_the_amps() {
        let d = &param_descs(EffectKind::Cabinet)[usize::from(AMP)];
        assert_eq!(d.max as usize, dsp::pedal::AmpKind::ALL.len());
        assert_eq!(d.default, 0.0);
    }
}
