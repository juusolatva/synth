//! How an automated value reads: as the knob of its parameter shows it.

use project::automation::{BYPASS_KEY, LaneTarget, TrackParam};
use project::dirty::StripParam;
use project::effect_param::{param_descs, param_index};
use project::model::Track;
use project::patch_param::desc;

use crate::mixer_view::{level_text, pan_text};
use crate::param_list::{ParamRow, format_value};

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
