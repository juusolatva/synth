//! How an automated value reads: as the knob of its parameter shows it.

use project::automation::{BYPASS_KEY, LaneTarget, TrackParam};
use project::dirty::StripParam;
use project::effect_param::{param_descs, param_index};
use project::model::Track;
use project::patch_param::desc;

use crate::channel_page::PAN_ROW;
use crate::fader::fader_step;
use crate::mixer_edit::{DB_SCALE, FADER_ROW, PAN_SCALE, rounded};
use crate::mixer_sends::SEND_ROW;
use crate::mixer_view::{level_text, pan_text};
use crate::param_list::{
    ParamRow, ScaleKind, StepSize, UnitKind, entry_accepts, format_value, parse_entry,
    stepped_value,
};

/// The trim as a row: its steps and what it takes typed.
const TRIM_ROW: ParamRow = ParamRow {
    name: "Trim",
    unit: UnitKind::Db,
    min: -60.0,
    max: 24.0,
    default: 0.0,
    scale: ScaleKind::Linear,
    coarse: 1.0,
    fine: 0.1,
    choices: &[],
};

/// The bypass switch of an effect as a row.
const BYPASS_ROW: ParamRow = ParamRow {
    name: "Bypass",
    unit: UnitKind::Toggle,
    min: 0.0,
    max: 1.0,
    default: 0.0,
    scale: ScaleKind::Stepped,
    coarse: 1.0,
    fine: 1.0,
    choices: &[],
};

/// The stored `value` of `target` with its unit, e.g. `1500 Hz`, `-inf dB` or
/// `L30`. A bypass is `On` while the effect is bypassed.
pub(crate) fn value_text(track: &Track, target: &LaneTarget, value: f32) -> String {
    match target {
        LaneTarget::Track(TrackParam::Strip(StripParam::Pan)) => pan_text(value),
        LaneTarget::Track(TrackParam::Strip(_) | TrackParam::Send(_)) => {
            format!("{} dB", level_text(value))
        }
        LaneTarget::Track(TrackParam::Sound { param, .. }) => match desc(*param) {
            Some(row) => format_value(&ParamRow::from_patch(row), value),
            None => value.to_string(),
        },
        LaneTarget::Insert { index, key } if key == BYPASS_KEY => {
            let on = value >= 0.5 && *index < track.strip.inserts.len();
            if on { "On" } else { "Off" }.to_owned()
        }
        LaneTarget::Insert { index, key } => {
            let row = track.strip.inserts.get(*index).and_then(|insert| {
                let at = usize::from(param_index(insert.kind, key)?);
                param_descs(insert.kind).get(at)
            });
            row.map_or_else(
                || value.to_string(),
                |row| format_value(&ParamRow::from_effect(row), value),
            )
        }
    }
}

/// The row of `target` as its knob steps and types it. `None` for a parameter
/// the track's insert does not have.
pub(crate) fn knob_row(track: &Track, target: &LaneTarget) -> Option<ParamRow> {
    Some(match target {
        LaneTarget::Track(TrackParam::Strip(StripParam::FaderDb)) => FADER_ROW,
        LaneTarget::Track(TrackParam::Strip(StripParam::Pan)) => PAN_ROW,
        LaneTarget::Track(TrackParam::Strip(StripParam::TrimDb)) => TRIM_ROW,
        LaneTarget::Track(TrackParam::Send(_)) => SEND_ROW,
        LaneTarget::Track(TrackParam::Sound { param, .. }) => ParamRow::from_patch(desc(*param)?),
        LaneTarget::Insert { index, key } => {
            let kind = track.strip.inserts.get(*index)?.kind;
            if key == BYPASS_KEY {
                return Some(BYPASS_ROW);
            }
            ParamRow::from_effect(param_descs(kind).get(usize::from(param_index(kind, key)?))?)
        }
    })
}

/// Whether the value is a fader or send level, whose bottom is "-inf".
fn is_level(target: &LaneTarget) -> bool {
    matches!(
        target,
        LaneTarget::Track(TrackParam::Strip(StripParam::FaderDb) | TrackParam::Send(_))
    )
}

/// `value` rounded as the screens store it.
pub(crate) fn as_stored(target: &LaneTarget, value: f32) -> f32 {
    match target {
        LaneTarget::Track(TrackParam::Strip(StripParam::Pan)) => rounded(value, PAN_SCALE),
        LaneTarget::Track(TrackParam::Strip(_) | TrackParam::Send(_)) => rounded(value, DB_SCALE),
        _ => value,
    }
}

/// A value of the knob of one parameter.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Knob<'a> {
    pub target: &'a LaneTarget,
    pub row: ParamRow,
}

impl Knob<'_> {
    /// `value` one step of `size` up (`dir` = 1.0) or down (-1.0), as the key
    /// of the parameter's knob steps it.
    pub(crate) fn stepped(&self, value: f32, size: StepSize, dir: f32) -> f32 {
        let step = match size {
            StepSize::Coarse => self.row.coarse,
            StepSize::Fine => self.row.fine,
        };
        let next = match self.target {
            target if is_level(target) => fader_step(value, dir, step),
            LaneTarget::Track(TrackParam::Strip(_)) => self.row.clamp(value + dir * step),
            _ => return stepped_value(&self.row, value, size, dir),
        };
        as_stored(self.target, next)
    }

    /// What a typed entry means, in stored units.
    pub(crate) fn parse(&self, text: &str) -> Result<f32, String> {
        if is_level(self.target) && text.trim().eq_ignore_ascii_case("-inf") {
            return Ok(self.row.min);
        }
        let value = parse_entry(&self.row, text)?;
        Ok(as_stored(self.target, self.row.clamp(value)))
    }

    /// Whether `c` can start or continue a typed value.
    pub(crate) fn accepts(&self, c: char) -> bool {
        entry_accepts(&self.row, c) || is_level(self.target) && "infINF".contains(c)
    }
}
