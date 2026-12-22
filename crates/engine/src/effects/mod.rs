//! Insert effects (PLAN.md 5.3): the [`Effect`] trait, parameter descriptions
//! and the constructors. Every [`EffectKind`] has a real implementation:
//! [`Eq`], [`FilterFx`], [`Compressor`], [`Delay`], [`Reverb`] and [`Drive`].

use std::collections::BTreeMap;

use dsp::StereoBuf;
use dsp::smoothed::Smoothed;
use project::model::EffectKind;

mod compressor;
mod delay;
mod drive;
mod eq;
mod filter;
mod reverb;

pub use compressor::Compressor;
pub use delay::Delay;
pub use drive::Drive;
pub use eq::Eq;
pub use filter::FilterFx;
pub use reverb::Reverb;

/// Most parameters one effect can have.
pub const MAX_EFFECT_PARAMS: usize = 16;

/// Per-block context handed to [`Effect::process`].
#[derive(Debug, Clone, Copy)]
pub struct ProcessCtx<'a> {
    /// The key signal for a keyed insert, always `Some` when a route exists.
    pub sidechain: Option<&'a StereoBuf>,
    pub bpm: f32,
    pub playing: bool,
}

/// An insert effect. `Send` only; it lives on the audio thread.
pub trait Effect: Send {
    fn prepare(&mut self, sr: f32, max_block: usize);
    fn reset(&mut self);
    /// Clamps to the `ParamDesc` range (infinities clamp). NaN never reaches
    /// it: the command handler drops it. Unknown ids are ignored.
    fn set_param(&mut self, id: u16, v: f32);
    fn process(&mut self, buf: &mut StereoBuf, ctx: &ProcessCtx, n: usize);
    fn accepts_sidechain(&self) -> bool {
        false
    }
    fn latency(&self) -> usize {
        0
    }
    fn tail_samples(&self) -> usize {
        0
    }
    /// Gain reduction in dB (positive), compressor only.
    fn meter(&self) -> Option<f32> {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamUnit {
    None,
    Hz,
    Db,
    Ms,
    S,
    Ratio,
    Percent,
    Choice(&'static [&'static str]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParamScale {
    Linear,
    Log,
    Stepped,
}

/// One effect parameter. Its index in [`param_descs`] is its `u16` id.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ParamDesc {
    pub key: &'static str,
    pub name: &'static str,
    pub unit: ParamUnit,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub scale: ParamScale,
    pub step: f32,
}

impl ParamDesc {
    /// UI-thread helper: NaN gives the default, anything else is clamped
    /// (and rounded for stepped parameters).
    #[must_use]
    pub fn clamp(&self, v: f32) -> f32 {
        if v.is_nan() {
            return self.default;
        }
        let v = v.clamp(self.min, self.max);
        if self.scale == ParamScale::Stepped {
            v.round()
        } else {
            v
        }
    }

    /// UI-thread helper: the coarse keyboard step. `step` when set, else a
    /// fiftieth of a Linear range, `0.05` (a factor) for Log, and 1 for
    /// Stepped. For Log parameters a step is a multiplicative increment
    /// (0.1 is x1.1); the fine step is `coarse_step() / 10`.
    #[must_use]
    pub fn coarse_step(&self) -> f32 {
        if self.step > 0.0 {
            return self.step;
        }
        match self.scale {
            ParamScale::Linear => (self.max - self.min) / 50.0,
            ParamScale::Log => 0.05,
            ParamScale::Stepped => 1.0,
        }
    }

    /// The same description with a keyboard step.
    const fn stepped(mut self, step: f32) -> Self {
        self.step = step;
        self
    }
}

const fn desc(
    (key, name): (&'static str, &'static str),
    unit: ParamUnit,
    range: (f32, f32, f32),
    scale: ParamScale,
) -> ParamDesc {
    ParamDesc {
        key,
        name,
        unit,
        min: range.0,
        max: range.1,
        default: range.2,
        scale,
        step: 0.0,
    }
}

const fn hz(key: &'static str, name: &'static str, range: (f32, f32, f32)) -> ParamDesc {
    desc((key, name), ParamUnit::Hz, range, ParamScale::Log)
}

const fn hz_linear(key: &'static str, name: &'static str, range: (f32, f32, f32)) -> ParamDesc {
    desc((key, name), ParamUnit::Hz, range, ParamScale::Linear)
}

const fn gain(key: &'static str, name: &'static str) -> ParamDesc {
    desc(
        (key, name),
        ParamUnit::Db,
        (-24.0, 24.0, 0.0),
        ParamScale::Linear,
    )
}

const fn q(key: &'static str, name: &'static str) -> ParamDesc {
    desc(
        (key, name),
        ParamUnit::None,
        (0.1, 10.0, 0.707),
        ParamScale::Log,
    )
}

/// Eq parameter table (index == `u16` id).
static EQ_PARAMS: [ParamDesc; 14] = [
    hz("hp_hz", "High-pass", (20.0, 2000.0, 20.0)),
    hz("lp_hz", "Low-pass", (1000.0, 20000.0, 20000.0)),
    hz("b1_hz", "Low shelf freq", (20.0, 500.0, 100.0)),
    gain("b1_gain_db", "Low shelf gain"),
    q("b1_q", "Low shelf Q"),
    hz("b2_hz", "Band 2 freq", (50.0, 2000.0, 400.0)),
    gain("b2_gain_db", "Band 2 gain"),
    q("b2_q", "Band 2 Q"),
    hz("b3_hz", "Band 3 freq", (200.0, 8000.0, 2500.0)),
    gain("b3_gain_db", "Band 3 gain"),
    q("b3_q", "Band 3 Q"),
    hz("b4_hz", "High shelf freq", (1000.0, 20000.0, 8000.0)),
    gain("b4_gain_db", "High shelf gain"),
    q("b4_q", "High shelf Q"),
];

const FILTER_MODES: &[&str] = &["LowPass", "HighPass", "BandPass", "Notch"];

/// Filter parameter table (index == `u16` id).
static FILTER_PARAMS: [ParamDesc; 4] = [
    desc(
        ("mode", "Mode"),
        ParamUnit::Choice(FILTER_MODES),
        (0.0, 3.0, 0.0),
        ParamScale::Stepped,
    ),
    hz("cutoff_hz", "Cutoff", (20.0, 20000.0, 1000.0)),
    desc(
        ("resonance", "Resonance"),
        ParamUnit::None,
        (0.0, 0.98, 0.0),
        ParamScale::Linear,
    ),
    desc(
        ("drive", "Drive"),
        ParamUnit::None,
        (0.0, 1.0, 0.0),
        ParamScale::Linear,
    ),
];

const fn pct(key: &'static str, name: &'static str, default: f32) -> ParamDesc {
    desc(
        (key, name),
        ParamUnit::Percent,
        (0.0, 1.0, default),
        ParamScale::Linear,
    )
    .stepped(0.05)
}

const fn log_ms(key: &'static str, name: &'static str, range: (f32, f32, f32)) -> ParamDesc {
    desc((key, name), ParamUnit::Ms, range, ParamScale::Log)
}

const KEY_LISTEN: &[&str] = &["Off", "On"];

/// Compressor parameter table (index == `u16` id). The first four keys are
/// the ones of the golden fixture; the rest are additive.
static COMPRESSOR_PARAMS: [ParamDesc; 9] = [
    desc(
        ("threshold_db", "Threshold"),
        ParamUnit::Db,
        (-60.0, 0.0, -18.0),
        ParamScale::Linear,
    )
    .stepped(1.0),
    desc(
        ("ratio", "Ratio"),
        ParamUnit::Ratio,
        (1.0, 20.0, 4.0),
        ParamScale::Log,
    )
    .stepped(0.1),
    log_ms("attack_ms", "Attack", (0.1, 200.0, 10.0)).stepped(0.15),
    log_ms("release_ms", "Release", (10.0, 2000.0, 100.0)).stepped(0.15),
    desc(
        ("knee_db", "Knee"),
        ParamUnit::Db,
        (0.0, 24.0, 6.0),
        ParamScale::Linear,
    )
    .stepped(1.0),
    desc(
        ("makeup_db", "Makeup"),
        ParamUnit::Db,
        (0.0, 24.0, 0.0),
        ParamScale::Linear,
    )
    .stepped(0.5),
    pct("mix", "Mix", 1.0),
    hz_linear("key_hpf_hz", "Key HPF", (0.0, 500.0, 0.0)).stepped(10.0),
    desc(
        ("key_listen", "Key listen"),
        ParamUnit::Choice(KEY_LISTEN),
        (0.0, 1.0, 0.0),
        ParamScale::Stepped,
    ),
];

/// Delay parameter table (index == `u16` id).
static DELAY_PARAMS: [ParamDesc; 4] = [
    log_ms("time_ms", "Time", (1.0, 4000.0, 250.0)).stepped(0.1),
    pct("feedback", "Feedback", 0.35),
    hz("damp_hz", "Damping", (200.0, 20000.0, 8000.0)).stepped(0.1),
    pct("mix", "Mix", 0.3),
];

/// Reverb parameter table (index == `u16` id). `size`, `damping`, `wet` and
/// `dry` are the keys of the PLAN 7.2 example; `width` is additive.
static REVERB_PARAMS: [ParamDesc; 5] = [
    pct("size", "Size", 0.5),
    pct("damping", "Damping", 0.5),
    pct("width", "Width", 1.0),
    pct("wet", "Wet", 0.33),
    pct("dry", "Dry", 1.0),
];

const DRIVE_MODES: &[&str] = &["Tanh", "HardClip"];

/// Drive parameter table (index == `u16` id).
static DRIVE_PARAMS: [ParamDesc; 5] = [
    desc(
        ("mode", "Mode"),
        ParamUnit::Choice(DRIVE_MODES),
        (0.0, 1.0, 0.0),
        ParamScale::Stepped,
    ),
    desc(
        ("drive_db", "Drive"),
        ParamUnit::Db,
        (0.0, 36.0, 12.0),
        ParamScale::Linear,
    )
    .stepped(1.0),
    hz("tone_hz", "Tone", (200.0, 20000.0, 20000.0)).stepped(0.1),
    desc(
        ("output_db", "Output"),
        ParamUnit::Db,
        (-24.0, 12.0, 0.0),
        ParamScale::Linear,
    )
    .stepped(0.5),
    pct("mix", "Mix", 1.0),
];

/// The parameters of `kind`.
#[must_use]
pub fn param_descs(kind: EffectKind) -> &'static [ParamDesc] {
    match kind {
        EffectKind::Eq => &EQ_PARAMS,
        EffectKind::Filter => &FILTER_PARAMS,
        EffectKind::Compressor => &COMPRESSOR_PARAMS,
        EffectKind::Delay => &DELAY_PARAMS,
        EffectKind::Reverb => &REVERB_PARAMS,
        EffectKind::Drive => &DRIVE_PARAMS,
    }
}

/// The id of parameter `key`. UI thread only (string compare).
#[must_use]
pub fn param_index(kind: EffectKind, key: &str) -> Option<u16> {
    let i = param_descs(kind).iter().position(|d| d.key == key)?;
    u16::try_from(i).ok()
}

/// Whether `kind` has a real implementation (all six do).
#[must_use]
pub fn is_implemented(kind: EffectKind) -> bool {
    match kind {
        EffectKind::Eq
        | EffectKind::Filter
        | EffectKind::Compressor
        | EffectKind::Delay
        | EffectKind::Reverb
        | EffectKind::Drive => true,
    }
}

/// UI/prepare helper shared by the smoothed parameters: jump to `v` while the
/// effect is fresh (nothing has played), else glide.
fn retarget(s: &mut Smoothed, v: f32, snap: bool) {
    if snap {
        s.snap(v);
    } else {
        s.set_target(v);
    }
}

/// The single constructor: prepared, every param at its default.
#[must_use]
pub fn create(kind: EffectKind, sample_rate: f32) -> Box<dyn Effect> {
    let mut fx: Box<dyn Effect> = match kind {
        EffectKind::Eq => Box::new(Eq::new(sample_rate)),
        EffectKind::Filter => Box::new(FilterFx::new(sample_rate)),
        EffectKind::Compressor => Box::new(Compressor::new(sample_rate)),
        EffectKind::Delay => Box::new(Delay::new(sample_rate)),
        EffectKind::Reverb => Box::new(Reverb::new(sample_rate)),
        EffectKind::Drive => Box::new(Drive::new(sample_rate)),
    };
    fx.prepare(sample_rate, crate::BLOCK_FRAMES);
    fx
}

/// An effect plus the parameter values it was configured with.
pub struct Configured {
    pub effect: Box<dyn Effect>,
    /// NaN where the effect has no such parameter.
    pub values: [f32; MAX_EFFECT_PARAMS],
}

impl std::fmt::Debug for Configured {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Configured")
            .field("values", &self.values)
            .finish_non_exhaustive()
    }
}

/// UI thread: [`create`] plus model params by key. Unknown keys are ignored,
/// missing keys take the default, values are clamped.
#[must_use]
pub fn create_configured(
    kind: EffectKind,
    sample_rate: f32,
    params: &BTreeMap<String, f32>,
) -> Configured {
    let mut effect = create(kind, sample_rate);
    let mut values = [f32::NAN; MAX_EFFECT_PARAMS];
    for (i, d) in param_descs(kind).iter().enumerate().take(MAX_EFFECT_PARAMS) {
        let v = d.clamp(params.get(d.key).copied().unwrap_or(d.default));
        values[i] = v;
        effect.set_param(i as u16, v);
    }
    Configured { effect, values }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [EffectKind; 6] = [
        EffectKind::Eq,
        EffectKind::Filter,
        EffectKind::Compressor,
        EffectKind::Delay,
        EffectKind::Reverb,
        EffectKind::Drive,
    ];

    #[test]
    fn every_kind_has_unique_keys_and_consistent_descs() {
        for kind in ALL {
            let descs = param_descs(kind);
            assert!(descs.len() <= MAX_EFFECT_PARAMS);
            for (i, d) in descs.iter().enumerate() {
                assert!(d.min <= d.default && d.default <= d.max, "{}", d.key);
                assert_eq!(param_index(kind, d.key), Some(i as u16));
                assert_eq!(descs.iter().filter(|o| o.key == d.key).count(), 1);
            }
            assert_eq!(param_index(kind, "no_such_key"), None);
        }
    }

    #[test]
    fn all_v1_effects_report_zero_latency() {
        for kind in ALL {
            assert_eq!(create(kind, 48_000.0).latency(), 0, "{kind:?}");
        }
    }

    #[test]
    fn create_configured_ignores_unknown_keys_and_defaults_missing() {
        let mut params = BTreeMap::new();
        params.insert("hp_hz".to_string(), 150.0);
        params.insert("b3_gain_db".to_string(), 99.0);
        params.insert("bogus".to_string(), 1.0);
        let c = create_configured(EffectKind::Eq, 48_000.0, &params);
        assert_eq!(
            (c.values[0], c.values[9], c.values[1]),
            (150.0, 24.0, 20000.0)
        );
        assert!(c.values[14].is_nan() && c.values[15].is_nan());
        let comp = create_configured(EffectKind::Compressor, 48_000.0, &params);
        let defaults: Vec<f32> = param_descs(EffectKind::Compressor)
            .iter()
            .map(|d| d.default)
            .collect();
        assert_eq!(&comp.values[..defaults.len()], &defaults[..]);
        assert!(comp.values[defaults.len()..].iter().all(|v| v.is_nan()));
    }

    #[test]
    fn param_desc_clamp_handles_nan_inf_and_steps() {
        let d = &param_descs(EffectKind::Filter)[0];
        assert_eq!(
            (
                d.clamp(f32::NAN),
                d.clamp(f32::INFINITY),
                d.clamp(1.4),
                d.clamp(-5.0)
            ),
            (0.0, 3.0, 1.0, 0.0)
        );
    }

    /// Position in `ALL`. The match has no wildcard, so a new `EffectKind`
    /// does not compile until it is listed here and in `ALL`.
    fn all_position(kind: EffectKind) -> usize {
        match kind {
            EffectKind::Eq => 0,
            EffectKind::Filter => 1,
            EffectKind::Compressor => 2,
            EffectKind::Delay => 3,
            EffectKind::Reverb => 4,
            EffectKind::Drive => 5,
        }
    }

    #[test]
    fn all_lists_every_kind_once_in_order() {
        for (i, kind) in ALL.iter().enumerate() {
            assert_eq!(all_position(*kind), i);
        }
    }

    /// Four blocks of a loud, busy signal through `fx`, as raw bits.
    fn render_bits(fx: &mut Box<dyn Effect>) -> Vec<u32> {
        let ctx = ProcessCtx {
            sidechain: None,
            bpm: 120.0,
            playing: false,
        };
        let mut bits = Vec::new();
        for block in 0..4 {
            let mut b = StereoBuf::SILENT;
            for i in 0..64 {
                let t = (block * 64 + i) as f32;
                b.l[i] = 0.7 * (t * 0.37).sin() + 0.2 * (t * 1.9).sin();
                b.r[i] = 0.6 * (t * 0.29).sin();
            }
            fx.process(&mut b, &ctx, 64);
            bits.extend(b.l.iter().chain(b.r.iter()).map(|x| x.to_bits()));
        }
        bits
    }

    /// A fresh effect with parameter `id` set to `value` (if any).
    fn rendered_with(kind: EffectKind, id: usize, values: &[f32]) -> Vec<u32> {
        let mut fx = create(kind, 48_000.0);
        for v in values {
            fx.set_param(id as u16, *v);
        }
        render_bits(&mut fx)
    }

    #[test]
    fn set_param_clamps_and_ignores_nan() {
        for kind in ALL {
            for (id, d) in param_descs(kind).iter().enumerate() {
                let what = format!("{kind:?} {}", d.key);
                let untouched = rendered_with(kind, id, &[]);
                // NaN changes nothing, even after a real value was set.
                assert_eq!(rendered_with(kind, id, &[f32::NAN]), untouched, "{what}");
                let set_max = rendered_with(kind, id, &[d.max]);
                assert_eq!(
                    rendered_with(kind, id, &[d.max, f32::NAN]),
                    set_max,
                    "{what}: NaN after a value"
                );
                // Out of range lands on the ends of the range.
                for hi in [f32::INFINITY, 1e30] {
                    assert_eq!(rendered_with(kind, id, &[hi]), set_max, "{what} {hi}");
                }
                let set_min = rendered_with(kind, id, &[d.min]);
                for lo in [f32::NEG_INFINITY, -1e30] {
                    assert_eq!(rendered_with(kind, id, &[lo]), set_min, "{what} {lo}");
                }
            }
            // Unknown ids are ignored.
            let mut fx = create(kind, 48_000.0);
            let untouched = rendered_with(kind, 0, &[]);
            for id in param_descs(kind).len()..20 {
                fx.set_param(id as u16, 1e30);
            }
            assert_eq!(render_bits(&mut fx), untouched, "{kind:?} unknown ids");
        }
    }

    #[test]
    fn every_kind_is_implemented_and_audible() {
        let ctx = ProcessCtx {
            sidechain: None,
            bpm: 120.0,
            playing: false,
        };
        for kind in ALL {
            assert!(is_implemented(kind), "{kind:?}");
        }
        // Reverb and Drive change the signal (they are not pass-throughs).
        for (kind, wet_id) in [(EffectKind::Reverb, 3), (EffectKind::Drive, 4)] {
            let mut fx = create(kind, 48_000.0);
            assert!(!fx.accepts_sidechain() && fx.meter().is_none());
            fx.set_param(wet_id, 1.0);
            let mut b = StereoBuf::SILENT;
            for i in 0..64 {
                b.l[i] = 0.5 * (i as f32 * 0.3).sin();
                b.r[i] = b.l[i];
            }
            let mut changed = false;
            for _ in 0..40 {
                let before = b;
                fx.process(&mut b, &ctx, 64);
                changed |= b != before;
                b = before;
            }
            assert!(changed, "{kind:?}");
        }
    }

    #[test]
    fn create_returns_real_effects() {
        let ctx = ProcessCtx {
            sidechain: None,
            bpm: 120.0,
            playing: false,
        };
        let mut impulse = StereoBuf::SILENT;
        impulse.l[0] = 1.0;
        impulse.r[0] = 1.0;
        let comp = create(EffectKind::Compressor, 48_000.0);
        assert!(comp.accepts_sidechain() && comp.meter() == Some(0.0));
        let mut delay = create(EffectKind::Delay, 48_000.0);
        assert!(!delay.accepts_sidechain() && delay.meter().is_none());
        // A real delay returns the dry impulse scaled by (1 - mix).
        delay.set_param(3, 0.5);
        let mut b = impulse;
        delay.process(&mut b, &ctx, 64);
        assert_eq!((b.l[0], b.r[0]), (0.5, 0.5));
        assert!(delay.tail_samples() > 0);
        let reverb = create(EffectKind::Reverb, 48_000.0);
        assert!(reverb.tail_samples() > 0 && reverb.meter().is_none());
        assert_eq!(create(EffectKind::Drive, 48_000.0).tail_samples(), 0);
    }

    #[test]
    fn coarse_step_follows_the_scale() {
        let step = |kind, key: &str| {
            let i = param_index(kind, key).unwrap();
            param_descs(kind)[usize::from(i)].coarse_step()
        };
        assert_eq!(step(EffectKind::Compressor, "threshold_db"), 1.0);
        assert_eq!(step(EffectKind::Compressor, "release_ms"), 0.15);
        assert_eq!(step(EffectKind::Filter, "mode"), 1.0);
        assert_eq!(step(EffectKind::Filter, "cutoff_hz"), 0.05);
        assert!((step(EffectKind::Filter, "resonance") - 0.0196).abs() < 1e-6);
        assert!((step(EffectKind::Eq, "b1_gain_db") - 0.96).abs() < 1e-6);
    }
}
