//! What an automated parameter is called.

use project::automation::{BYPASS_KEY, LaneTarget, TrackParam};
use project::dirty::StripParam;
use project::effect_param::{param_descs, param_index};
use project::model::{InstrumentRef, Project, Track};
use project::patch_param::{PatchParamId, Section, desc};

use crate::instrument_view::row_label;
use crate::mixer_view::kind_name;

/// The name of the parameter `target` of `track`, e.g. `Fader`, `Kick Filter
/// cutoff` or `2 Filter: Cutoff`. `None` if the track has no such parameter.
pub(crate) fn long_name(project: &Project, track: &Track, target: &LaneTarget) -> Option<String> {
    match target {
        LaneTarget::Track(TrackParam::Strip(param)) => Some(strip_name(*param).to_owned()),
        LaneTarget::Track(TrackParam::Send(to)) => {
            let ret = project.mixer.returns.iter().find(|r| r.id == *to)?;
            Some(format!("Send {}", ret.name))
        }
        LaneTarget::Track(TrackParam::Sound { pad, param }) => {
            let name = sound_name(*param)?;
            match pad {
                Some(note) => Some(format!("{} {name}", pad_name(project, track, *note)?)),
                None => Some(name),
            }
        }
        LaneTarget::Insert { index, key } => {
            let kind = track.strip.inserts.get(*index)?.kind;
            let name = if key == BYPASS_KEY {
                "Bypass"
            } else {
                let at = usize::from(param_index(kind, key)?);
                param_descs(kind).get(at)?.name
            };
            Some(format!("{} {}: {name}", index + 1, kind_name(kind)))
        }
    }
}

fn strip_name(param: StripParam) -> &'static str {
    match param {
        StripParam::TrimDb => "Trim",
        StripParam::FaderDb => "Fader",
        StripParam::Pan => "Pan",
    }
}

/// A patch parameter's name where its section header is not shown.
fn sound_name(param: PatchParamId) -> Option<String> {
    let row = desc(param)?;
    let lower = || row.name.to_lowercase();
    Some(match (row.section, row.osc) {
        (_, Some(_)) => {
            let label = row_label(row);
            let (osc, name) = label.split_at(label.len() - row.name.len());
            format!("{osc}{}", name.to_lowercase())
        }
        (Section::Filter, None) => format!("Filter {}", lower()),
        (Section::Lfo, None) => format!("LFO {}", lower()),
        // The strip has a pan and a trim too.
        (Section::Global, None) if matches!(row.name, "Pan" | "Trim") => {
            format!("Sound {}", lower())
        }
        _ => row.name.to_owned(),
    })
}

/// The name of the pad on `note`: that of its patch.
fn pad_name(project: &Project, track: &Track, note: u8) -> Option<String> {
    let InstrumentRef::DrumKit(kit) = track.instrument else {
        return None;
    };
    let pad = project.kit(kit)?.pads.iter().find(|p| p.note == note)?;
    Some(project.patch(pad.patch())?.name.clone())
}
