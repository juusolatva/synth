//! What an automated parameter is called.

use project::automation::{BYPASS_KEY, LaneTarget, TrackParam};
use project::dirty::StripParam;
use project::effect_param::{param_descs, param_index};
use project::ids::ReturnId;
use project::model::{EffectKind, InstrumentRef, Project, Track};
use project::patch_param::{PatchParamId, Section, desc};

use crate::instrument_view::row_label;
use crate::mixer_view::kind_name;
use crate::names::one_cell_name;
use crate::note_name;

/// The name of the parameter `target` of `track`, e.g. `Fader`, `Kick Filter
/// cutoff` or `2 Filter: Cutoff`. What the track no longer has is named as
/// far as it can be.
pub(crate) fn long_name(project: &Project, track: &Track, target: &LaneTarget) -> String {
    match target {
        LaneTarget::Track(TrackParam::Strip(param)) => strip_name(*param).to_owned(),
        LaneTarget::Track(TrackParam::Send(to)) => send_name(project, *to),
        LaneTarget::Track(TrackParam::Sound { pad, param }) => {
            let name = sound_name(*param);
            match pad {
                Some(note) => format!("{} {name}", pad_name(project, track, *note)),
                None => name,
            }
        }
        LaneTarget::Insert { index, key } => match track.strip.inserts.get(*index) {
            Some(insert) => {
                let name = effect_param_name(insert.kind, key);
                format!("{} {}: {name}", index + 1, kind_name(insert.kind))
            }
            None => format!("{}: {key}", index + 1),
        },
    }
}

/// The words [`fitted`] shortens, in this order.
const SHORT_WORDS: [(&str, &str); 34] = [
    ("Low resonance", "Low res"),
    ("Mic position", "Mic pos"),
    ("High shelf", "Hi"),
    ("Low shelf", "Lo"),
    ("Pitch noise rate", "P n rate"),
    ("Pitch noise", "P noise"),
    ("pulse width", "PW"),
    ("level decay", "decay"),
    ("fixed freq", "fixed"),
    ("uni detune", "detune"),
    ("Uni spread", "Spread"),
    ("Noise colour", "Noise col"),
    ("LFO 2 ", "L2 "),
    ("Osc ", "O"),
    ("Filter ", "Flt "),
    ("Velocity", "Vel"),
    ("Sound ", "Snd "),
    (" to ", ">"),
    (">cutoff", ">cut"),
    (" attack", " atk"),
    (" decay", " dec"),
    (" sustain", " sus"),
    (" release", " rel"),
    (" hold", " hld"),
    (" amount", " amt"),
    (" retrigger", " trig"),
    (" fade in", " fade"),
    (" from", " src"),
    // The string's, short enough for a pad's lane.
    ("String ", "Str "),
    ("Pickup pos", "Pickup"),
    (" position", " pos"),
    (" hardness", " hard"),
    ("Brightness", "Bright"),
    ("Uneven pick", "Uneven"),
];

/// The cells a pad's name keeps at least, and the blank after it.
const PAD_CELLS: usize = 4;

/// [`long_name`] for a column of `cells` cells: an effect's kind goes, words
/// are shortened where the name does not fit, a pad loses `Filter` before its
/// filter's parameters, and its name is cut to leave room for the parameter.
pub(crate) fn short_name(
    project: &Project,
    track: &Track,
    (target, cells): (&LaneTarget, usize),
) -> String {
    let name = match target {
        LaneTarget::Track(TrackParam::Sound {
            pad: Some(note),
            param,
        }) => {
            let name = sound_name(*param);
            let name = name.strip_prefix(filter_prefix(*param)).unwrap_or(&name);
            let name = fitted(name, cells.saturating_sub(PAD_CELLS));
            let room = cells.saturating_sub(name.chars().count() + 1).max(3);
            let pad: String = pad_name(project, track, *note).chars().take(room).collect();
            format!("{} {}", pad.trim_end(), capitalized(&name))
        }
        LaneTarget::Insert { index, key } => match track.strip.inserts.get(*index) {
            Some(insert) => {
                let number = format!("{} ", index + 1);
                let room = cells.saturating_sub(number.len());
                number + &fitted(effect_param_name(insert.kind, key), room)
            }
            None => long_name(project, track, target),
        },
        LaneTarget::Track(TrackParam::Sound { .. }) => {
            fitted(&long_name(project, track, target), cells)
        }
        // A return's name is the user's own.
        LaneTarget::Track(_) => long_name(project, track, target),
    };
    cut(&name, cells)
}

/// What a pad's parameter name can do without: the pad's name says enough
/// for a parameter of its filter, but not for one of the filter's envelope.
fn filter_prefix(param: PatchParamId) -> &'static str {
    match desc(param) {
        Some(row) if row.section == Section::Filter => "Filter ",
        _ => "",
    }
}

/// `name`, with its words shortened if it is longer than `cells`.
fn fitted(name: &str, cells: usize) -> String {
    let mut name = name.to_owned();
    if name.chars().count() > cells {
        for (long, short) in SHORT_WORDS {
            name = name.replace(long, short);
        }
    }
    name
}

/// `name` in at most `cells` cells, one for each character.
pub(crate) fn cut(name: &str, cells: usize) -> String {
    let name = one_cell_name(name);
    if name.chars().count() <= cells {
        return name;
    }
    let kept: String = name.chars().take(cells.saturating_sub(1)).collect();
    format!("{kept}\u{2026}")
}

fn capitalized(name: &str) -> String {
    let mut chars = name.chars();
    chars.next().map_or_else(String::new, |first| {
        first.to_uppercase().chain(chars).collect()
    })
}

fn send_name(project: &Project, to: ReturnId) -> String {
    let ret = project.mixer.returns.iter().find(|r| r.id == to);
    ret.map_or_else(
        || "Send (removed)".to_owned(),
        |r| format!("Send {}", r.name),
    )
}

/// The name of the parameter `key` of an effect, or the key if it has none.
fn effect_param_name(kind: EffectKind, key: &str) -> &str {
    if key == BYPASS_KEY {
        return "Bypass";
    }
    let at = param_index(kind, key).map(usize::from);
    at.and_then(|at| param_descs(kind).get(at))
        .map_or(key, |desc| desc.name)
}

fn strip_name(param: StripParam) -> &'static str {
    match param {
        StripParam::TrimDb => "Trim",
        StripParam::FaderDb => "Fader",
        StripParam::Pan => "Pan",
    }
}

/// A patch parameter's name where its section header is not shown.
fn sound_name(param: PatchParamId) -> String {
    let Some(row) = desc(param) else {
        return format!("Parameter {}", param.0);
    };
    let lower = || row.name.to_lowercase();
    match (row.section, row.osc) {
        (Section::Lfo2, _) => row_label(row),
        (Section::String, None) => row_label(row),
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
    }
}

/// The name of the pad on `note` (that of its patch), or of the note.
fn pad_name(project: &Project, track: &Track, note: u8) -> String {
    let pad_patch = || {
        let InstrumentRef::DrumKit(kit) = track.instrument else {
            return None;
        };
        let pad = project.kit(kit)?.pads.iter().find(|p| p.note == note)?;
        project.patch(pad.patch())
    };
    pad_patch().map_or_else(
        || format!("Pad {}", note_name(note)),
        |patch| patch.name.clone(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_name_is_cut_to_its_cells() {
        assert_eq!(cut("Fader", 13), "Fader");
        assert_eq!(cut("Filter cutoff", 13), "Filter cutoff");
        assert_eq!(cut("Send Reverb 1234", 13), "Send Reverb \u{2026}");
    }
}
