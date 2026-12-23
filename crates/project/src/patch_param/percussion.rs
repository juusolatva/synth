//! The percussion rows of the parameter table (PLAN.md 3.7): the pitch
//! envelope, fixed oscillator frequencies and the one-shot level decays.

use super::{ParamScale, ParamUnit, PatchParamDesc, PatchParamId, Range, Section, Steps, time};
use crate::ids::synth as p;
use crate::patch::DEFAULT_NOISE_FM_RATE_HZ;

/// A row that is 0 (off) or on a log axis from `floor` to `max`.
const fn log_or_off(
    (id, section, name): (PatchParamId, Section, &'static str),
    unit: ParamUnit,
    (floor, on, max): (f32, f32, f32),
) -> PatchParamDesc {
    let mut row = PatchParamDesc::new(id, section, name, unit);
    row.scale = ParamScale::LogOrOff { floor, on };
    row.range(Range {
        min: 0.0,
        max,
        default: 0.0,
    })
}

/// A level decay row in seconds (shown in ms).
const fn decay(id: u16, name: &'static str) -> PatchParamDesc {
    log_or_off(
        (PatchParamId(id), Section::Osc, name),
        ParamUnit::Ms,
        (0.001, 0.1, 30.0),
    )
}

pub(super) const fn fixed_freq(osc: u8) -> PatchParamDesc {
    log_or_off(
        (
            PatchParamId(p::osc(osc, p::OSC_FIXED_HZ)),
            Section::Osc,
            "Fixed freq",
        ),
        ParamUnit::Hz,
        (10.0, 100.0, 20_000.0),
    )
    .steps(Steps {
        coarse: 0.25,
        fine: 1.0 / 48.0,
    })
    .on_osc(osc)
}

pub(super) const fn level_decay(osc: u8) -> PatchParamDesc {
    decay(p::osc(osc, p::OSC_ENV_DECAY_S), "Level decay").on_osc(osc)
}

pub(super) const NOISE_DECAY_ROW: PatchParamDesc = decay(p::NOISE_ENV_DECAY_S, "Noise decay");

pub(super) const NOISE_HOLD_ROW: PatchParamDesc = log_or_off(
    (
        PatchParamId(p::NOISE_ENV_HOLD_S),
        Section::Osc,
        "Noise hold",
    ),
    ParamUnit::Ms,
    (0.001, 0.02, 4.0),
);

pub(super) const NOISE_ATTACK_ROW: PatchParamDesc = log_or_off(
    (
        PatchParamId(p::NOISE_ENV_ATTACK_S),
        Section::Osc,
        "Noise attack",
    ),
    ParamUnit::Ms,
    (0.001, 0.005, 1.0),
);

pub(super) const PITCH_NOISE_ROWS: [PatchParamDesc; 2] = [
    PatchParamDesc::new(
        PatchParamId(p::NOISE_FM_DEPTH),
        Section::Osc,
        "Pitch noise",
        ParamUnit::None,
    )
    .range(Range {
        min: 0.0,
        max: 0.5,
        default: 0.0,
    })
    .steps(Steps {
        coarse: 0.05,
        fine: 0.01,
    }),
    PatchParamDesc::new(
        PatchParamId(p::NOISE_FM_RATE_HZ),
        Section::Osc,
        "Pitch noise rate",
        ParamUnit::Hz,
    )
    .log()
    .range(Range {
        min: 10.0,
        max: 5000.0,
        default: DEFAULT_NOISE_FM_RATE_HZ,
    }),
];

pub(super) const PITCH_ROWS: [PatchParamDesc; 2] = [
    PatchParamDesc::new(
        PatchParamId(p::PITCH_ENV_SEMIS),
        Section::Env,
        "Pitch amount",
        ParamUnit::Semis,
    )
    .range(Range {
        min: -48.0,
        max: 48.0,
        default: 0.0,
    })
    .steps(Steps {
        coarse: 1.0,
        fine: 0.1,
    }),
    time(
        PatchParamId(p::PITCH_ENV_DECAY_S),
        "Pitch decay",
        Range {
            min: 0.001,
            max: 4.0,
            default: 0.05,
        },
    )
    .steps(Steps {
        coarse: 0.25,
        fine: 0.025,
    }),
];
