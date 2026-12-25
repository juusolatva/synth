//! The parameter tables of the insert effects (PLAN.md 5.3): key, unit,
//! range, default and scale of each. A parameter's index in its table is its
//! `u16` id, so the order must not change. Pure data: the effects themselves
//! are in `engine`, which re-exports these.

use crate::model::EffectKind;

/// Most parameters one effect can have.
pub const MAX_EFFECT_PARAMS: usize = 16;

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

/// Modes 0 and 1 are waveshapers at the sample rate; the rest are oversampled
/// pedals.
const DRIVE_MODES: &[&str] = &[
    "Tanh",
    "HardClip",
    "Overdrive",
    "Distortion",
    "Fuzz",
    "OctaveFuzz",
];

/// Drive parameter table (index == `u16` id).
static DRIVE_PARAMS: [ParamDesc; 5] = [
    desc(
        ("mode", "Mode"),
        ParamUnit::Choice(DRIVE_MODES),
        (0.0, 5.0, 0.0),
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

/// The cabinets of `dsp::cab`, in its order.
const CABINET_TYPES: &[&str] = &["1x8", "1x12", "2x12", "4x12"];

/// The amps of `dsp::pedal`, in its order, after none.
const CABINET_AMPS: &[&str] = &["None", "Clean", "Crunch", "Modern"];

/// Cabinet parameter table (index == `u16` id).
static CABINET_PARAMS: [ParamDesc; 6] = [
    desc(
        ("type", "Type"),
        ParamUnit::Choice(CABINET_TYPES),
        (0.0, 3.0, 1.0),
        ParamScale::Stepped,
    ),
    pct("tone", "Mic position", 0.35),
    desc(
        ("low_res_db", "Low resonance"),
        ParamUnit::Db,
        (-6.0, 6.0, 0.0),
        ParamScale::Linear,
    )
    .stepped(0.5),
    pct("mix", "Mix", 1.0),
    desc(
        ("output_db", "Output"),
        ParamUnit::Db,
        (-24.0, 12.0, 0.0),
        ParamScale::Linear,
    )
    .stepped(0.5),
    desc(
        ("amp", "Amp"),
        ParamUnit::Choice(CABINET_AMPS),
        (0.0, 3.0, 0.0),
        ParamScale::Stepped,
    ),
];

/// Off, then [`NOTE_LENGTHS`](crate::note_len::NOTE_LENGTHS): what the sweep
/// of a modulation effect can be synced to.
const SYNC_NAMES: &[&str] = &[
    "Off", "4/1", "2/1", "1/1", "1/2", "1/4D", "1/4", "1/8D", "1/4T", "1/8", "1/16D", "1/8T",
    "1/16", "1/16T", "1/32", "1/32T",
];

const SYNC: ParamDesc = desc(
    ("sync", "Sync"),
    ParamUnit::Choice(SYNC_NAMES),
    (0.0, 15.0, 0.0),
    ParamScale::Stepped,
);

// The defaults of the modulation effects are starting points until they have
// been chosen by ear.

/// Chorus parameter table (index == `u16` id).
static CHORUS_PARAMS: [ParamDesc; 7] = [
    hz("rate_hz", "Rate", (0.05, 5.0, 0.8)).stepped(0.1),
    SYNC,
    desc(
        ("depth_ms", "Depth"),
        ParamUnit::Ms,
        (0.0, 10.0, 3.0),
        ParamScale::Linear,
    )
    .stepped(0.25),
    desc(
        ("delay_ms", "Delay"),
        ParamUnit::Ms,
        (1.0, 30.0, 12.0),
        ParamScale::Linear,
    )
    .stepped(0.5),
    desc(
        ("voices", "Voices"),
        ParamUnit::None,
        (1.0, 4.0, 2.0),
        ParamScale::Stepped,
    ),
    pct("stereo", "Stereo", 0.5),
    pct("mix", "Mix", 0.5),
];

const STAGE_NAMES: &[&str] = &["4", "6", "8"];

/// Phaser parameter table (index == `u16` id).
static PHASER_PARAMS: [ParamDesc; 8] = [
    hz("rate_hz", "Rate", (0.02, 10.0, 0.4)).stepped(0.1),
    SYNC,
    desc(
        ("depth_oct", "Depth"),
        ParamUnit::None,
        (0.0, 4.0, 2.0),
        ParamScale::Linear,
    )
    .stepped(0.25),
    hz("center_hz", "Center", (100.0, 5000.0, 800.0)).stepped(0.1),
    desc(
        ("feedback", "Feedback"),
        ParamUnit::None,
        (-0.9, 0.9, 0.3),
        ParamScale::Linear,
    )
    .stepped(0.05),
    desc(
        ("stages", "Stages"),
        ParamUnit::Choice(STAGE_NAMES),
        (0.0, 2.0, 0.0),
        ParamScale::Stepped,
    ),
    pct("stereo", "Stereo", 0.25),
    pct("mix", "Mix", 0.5),
];

const TREMOLO_SHAPES: &[&str] = &["Sine", "Triangle", "Square", "Ramp"];
const TREMOLO_MODES: &[&str] = &["Tremolo", "Pan"];

/// Tremolo parameter table (index == `u16` id).
static TREMOLO_PARAMS: [ParamDesc; 5] = [
    hz("rate_hz", "Rate", (0.1, 20.0, 5.0)).stepped(0.1),
    SYNC,
    pct("depth", "Depth", 0.5),
    desc(
        ("shape", "Shape"),
        ParamUnit::Choice(TREMOLO_SHAPES),
        (0.0, 3.0, 0.0),
        ParamScale::Stepped,
    ),
    desc(
        ("mode", "Mode"),
        ParamUnit::Choice(TREMOLO_MODES),
        (0.0, 1.0, 0.0),
        ParamScale::Stepped,
    ),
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
        EffectKind::Cabinet => &CABINET_PARAMS,
        EffectKind::Chorus => &CHORUS_PARAMS,
        EffectKind::Phaser => &PHASER_PARAMS,
        EffectKind::Tremolo => &TREMOLO_PARAMS,
    }
}

/// The id of parameter `key`. UI thread only (string compare).
#[must_use]
pub fn param_index(kind: EffectKind, key: &str) -> Option<u16> {
    let i = param_descs(kind).iter().position(|d| d.key == key)?;
    u16::try_from(i).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::note_len::NOTE_LENGTHS;

    #[test]
    fn the_sync_names_are_off_and_the_note_lengths() {
        let lengths = NOTE_LENGTHS.iter().map(|l| l.0);
        let want: Vec<&str> = std::iter::once("Off").chain(lengths).collect();
        assert_eq!(SYNC_NAMES, want);
        assert_eq!(SYNC.max, NOTE_LENGTHS.len() as f32);
    }
}
