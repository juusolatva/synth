//! The view model of the Channel page (PLAN.md 6.4, M13b) and the marks that
//! show a muted or processed pad outside it.

use project::ids::{MAX_CHANNEL_INSERTS, PatchId, StripId};

use crate::app::{App, FADER_MIN_DB};
use crate::auto_names::cut;
use crate::channel_page::{CHOKE_PROMPT, ChannelRow, NO_RETURN, PAN_PROMPT, PAN_ROW};
use crate::geom_inst::{LIST_WIDTH, SEND_NAME_CHARS, scroll_offset};
use crate::mixer_layout::scale_fill;
use crate::mixer_view::{kind_name, pan_text};
use crate::names::one_cell_name;
use crate::param_list::{EntryTarget, fill, prompt};

/// One line of the Channel page.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ChannelRowView {
    /// What the row selects; `None` for a header and a note.
    pub row: Option<ChannelRow>,
    pub header: bool,
    pub label: String,
    pub value_text: String,
    /// Where the value lies on its bar, 0..=1; `None` without a bar.
    pub fill: Option<f32>,
    /// An effect or send, which `x` removes.
    pub removable: bool,
}

/// The Channel page's list.
#[derive(Debug, Clone, PartialEq)]
pub struct ChannelView {
    pub rows: Vec<ChannelRowView>,
    /// Index into `rows` of the selected row.
    pub selected: usize,
    /// Index into `rows` of the first row shown.
    pub first: usize,
}

/// Cells of a line of the list, inside its borders.
const LINE_CHARS: usize = LIST_WIDTH as usize - 2;
/// What the note of a shared choke group starts with.
const CUTS: &str = "cuts and is cut by ";
/// Cells left for the names after it. A list too narrow does not compile.
const NAMES_CHARS: usize = LINE_CHARS - CUTS.len();

/// The pads of a choke group in at most `cells` cells: all of them, else as
/// many whole names as fit and a count of the rest, else the first one cut.
fn group_names(names: &[String], cells: usize) -> String {
    let joined = |shown: usize| {
        let list = names[..shown].join(", ");
        match names.len() - shown {
            0 => list,
            more => format!("{list} and {more} more"),
        }
    };
    let fits = |text: &String| text.chars().count() <= cells;
    if let Some(text) = (1..=names.len()).rev().map(joined).find(fits) {
        return text;
    }
    let tail = match names.len() {
        0 | 1 => String::new(),
        n => format!(" and {} more", n - 1),
    };
    let first = names.first().map_or("", String::as_str);
    format!(
        "{}{tail}",
        cut(first, cells.saturating_sub(tail.chars().count()))
    )
}

/// A header or note line.
fn text_line(header: bool, label: impl Into<String>) -> ChannelRowView {
    ChannelRowView {
        header,
        label: label.into(),
        ..ChannelRowView::default()
    }
}

/// A selectable row without a bar.
fn item(row: ChannelRow, label: impl Into<String>, value: impl Into<String>) -> ChannelRowView {
    ChannelRowView {
        row: Some(row),
        label: label.into(),
        value_text: value.into(),
        ..ChannelRowView::default()
    }
}

/// A level or send level with its bar, on the Mixer's fader scale.
fn level_item(row: ChannelRow, label: impl Into<String>, db: f32) -> ChannelRowView {
    let value = if db <= FADER_MIN_DB {
        "-inf dB".to_owned()
    } else {
        format!("{db:.1} dB")
    };
    ChannelRowView {
        fill: Some(scale_fill(db)),
        ..item(row, label, value)
    }
}

impl App {
    /// The list of the channel of `patch`.
    pub(crate) fn channel_view(&self, patch: PatchId) -> ChannelView {
        let strip = StripId::Channel(patch);
        let pad = self.edited_kit().is_some();
        let mut rows = Vec::new();
        if pad {
            self.push_level_rows(strip, &mut rows);
        }
        self.push_effect_rows(strip, &mut rows);
        if pad {
            self.push_send_rows(strip, &mut rows);
        } else {
            rows.push(text_line(false, ""));
            rows.push(text_line(false, "Level, pan and sends of a synth are on"));
            rows.push(text_line(false, "the Mixer (4)."));
        }
        let wanted = self.channel_row(patch);
        let selected = rows.iter().position(|r| r.row == Some(wanted)).unwrap_or(0);
        let height = usize::from(self.ui.viewport.inst_rows);
        ChannelView {
            first: scroll_offset(rows.len(), selected, height),
            rows,
            selected,
        }
    }

    fn push_level_rows(&self, strip: StripId, rows: &mut Vec<ChannelRowView>) {
        rows.push(text_line(true, "LEVEL"));
        let db = self.strip_fader_db(strip);
        rows.push(level_item(ChannelRow::Level, "Level after effects", db));
        let pan = self.channel_pan(strip);
        rows.push(ChannelRowView {
            fill: Some(fill(&PAN_ROW, pan)),
            ..item(ChannelRow::Pan, "Pan after effects", pan_text(pan))
        });
        let muted = self.strip_model(strip).is_some_and(|s| s.mute);
        let state = if muted { "on" } else { "off" };
        rows.push(item(ChannelRow::Mute, "Mute", state));
        self.push_choke_rows(rows);
    }

    /// The choke group and a note on what it does. The note is always there,
    /// so that the list below does not move.
    fn push_choke_rows(&self, rows: &mut Vec<ChannelRowView>) {
        let Some((pad, group)) = self.channel_choke() else {
            return;
        };
        let value = match group {
            0 => "none".to_owned(),
            n => n.to_string(),
        };
        rows.push(item(ChannelRow::Choke, "Choke group", value));
        rows.push(text_line(false, self.choke_note(pad.note, group)));
    }

    /// Which pads the pad on `note`, in `group`, cuts off and is cut off by.
    fn choke_note(&self, note: u8, group: u8) -> String {
        if group == 0 {
            return "cuts off no other pad".to_owned();
        }
        let pads = self.edited_kit().map_or(&[][..], |k| k.pads.as_slice());
        let others: Vec<String> = pads
            .iter()
            .filter(|p| p.choke == group && p.note != note)
            .filter_map(|p| self.project.patch(p.patch()))
            .map(|patch| one_cell_name(&patch.name))
            .collect();
        if others.is_empty() {
            return format!("no other pad is in group {group}");
        }
        format!("{CUTS}{}", group_names(&others, NAMES_CHARS))
    }

    fn push_effect_rows(&self, strip: StripId, rows: &mut Vec<ChannelRowView>) {
        let inserts = self.strip_inserts(strip);
        rows.push(text_line(
            true,
            format!("EFFECTS  {} of {MAX_CHANNEL_INSERTS}", inserts.len()),
        ));
        for (i, insert) in (0u8..).zip(inserts) {
            let label = format!("{} {}", u16::from(i) + 1, kind_name(insert.kind));
            let state = if insert.bypass { "bypassed" } else { "on" };
            rows.push(ChannelRowView {
                removable: true,
                ..item(ChannelRow::Insert(i), label, state)
            });
        }
        rows.push(item(ChannelRow::AddInsert, "+ add effect", "(i)"));
    }

    fn push_send_rows(&self, strip: StripId, rows: &mut Vec<ChannelRowView>) {
        rows.push(text_line(true, "SENDS"));
        let returns = &self.project.mixer.returns;
        for (i, send) in (0u8..).zip(self.strip_sends(strip)) {
            let name = returns
                .iter()
                .find(|r| r.id == send.to)
                .map_or_else(|| "?".to_owned(), |r| one_cell_name(&r.name));
            let tap = if send.pre_fader { "pre" } else { "post" };
            let label = format!("{name:<SEND_NAME_CHARS$.SEND_NAME_CHARS$} {tap}");
            rows.push(ChannelRowView {
                removable: true,
                ..level_item(ChannelRow::Send(i), label, send.level_db)
            });
        }
        rows.push(if returns.is_empty() {
            item(ChannelRow::AddSend, NO_RETURN, "")
        } else {
            item(ChannelRow::AddSend, "+ add send", "(S)")
        });
    }

    /// The prompt and text of a level, pan or send level being typed on the
    /// Channel page.
    pub(crate) fn channel_entry_text(&self) -> Option<String> {
        self.channel_patch()?;
        let entry = self.ui.entry.as_ref()?;
        let lead = match entry.target {
            EntryTarget::Fader(_) => prompt("Level", &crate::mixer_edit::FADER_ROW),
            EntryTarget::Pan(_) => PAN_PROMPT.to_owned(),
            EntryTarget::Choke(_) => CHOKE_PROMPT.to_owned(),
            EntryTarget::SendLevel { .. } => prompt("Send", &crate::mixer_sends::SEND_ROW),
            EntryTarget::PatchParam | EntryTarget::InsertParam { .. } | EntryTarget::AutoValue => {
                return None;
            }
        };
        Some(format!("{lead}{}", entry.text))
    }

    /// Whether the channel of `patch` is muted.
    pub(crate) fn pad_is_muted(&self, patch: PatchId) -> bool {
        self.project.channels.get(&patch).is_some_and(|s| s.mute)
    }

    /// What the Instrument header says about the channel of `patch` right
    /// after the name: `muted`, `2 effects`, both or nothing.
    pub(crate) fn channel_marks(&self, patch: PatchId) -> Vec<String> {
        let Some(strip) = self.project.channels.get(&patch) else {
            return Vec::new();
        };
        let muted = strip.mute.then(|| "muted".to_owned());
        let effects = match strip.inserts.len() {
            0 => None,
            1 => Some("1 effect".to_owned()),
            n => Some(format!("{n} effects")),
        };
        muted.into_iter().chain(effects).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|n| (*n).to_owned()).collect()
    }

    #[test]
    fn a_group_that_does_not_fit_is_counted_or_cut() {
        let hats = names(&["Closed Hi-hat", "Open Hi-hat"]);
        assert_eq!(group_names(&hats, 26), "Closed Hi-hat, Open Hi-hat");
        assert_eq!(group_names(&hats, 25), "Closed Hi-hat and 1 more");
        assert_eq!(group_names(&hats, 20), "Closed H\u{2026} and 1 more");
        let long = names(&["A very long sound name"]);
        assert_eq!(group_names(&long, 8), "A very \u{2026}");
    }
}
