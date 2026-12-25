//! The view model of the Channel page (PLAN.md 6.4, M13b) and the marks that
//! show a muted or processed pad outside it.

use project::ids::{MAX_CHANNEL_INSERTS, PatchId, StripId};

use crate::app::{App, FADER_MIN_DB};
use crate::channel_page::{ChannelRow, NO_RETURN, PAN_ROW};
use crate::geom_inst::{SEND_NAME_CHARS, scroll_offset};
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
            EntryTarget::Pan(_) => "Pan (-100..100, left is negative)> ".to_owned(),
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
