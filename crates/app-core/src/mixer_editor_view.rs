//! The insert editor's view model (M12 2.8): the parameter rows of the
//! insert being edited, with the Instrument screen's row type.

use engine::effects::param_descs;
use project::automation::{LaneTarget, rate_is_synced};
use project::ids::StripId;
use project::model::Tap;

use crate::ParamSection;
use crate::app::App;
use crate::auto_marks::mark_of;
use crate::mixer_inserts::{InsertAt, ParamTarget};
use crate::mixer_view::kind_name;
use crate::param_list::EntryTarget;
use crate::param_list::{ParamRow, fill, format_value, is_default, prompt};
use crate::view::ParamRowView;

/// The open insert editor.
#[derive(Debug, Clone, PartialEq)]
pub struct InsertEditorView {
    /// `Compressor 2/3 on Bass`.
    pub title: String,
    pub bypassed: bool,
    /// `on` or `bypassed` as a line of its own, on the Channel page.
    pub state: Option<&'static str>,
    /// The sidechain key, `Kick post`; compressors only.
    pub key: Option<String>,
    pub rows: Vec<ParamRowView>,
    /// Index into `rows` of the selected parameter.
    pub selected: usize,
    /// While typing a value: the prompt and the text so far.
    pub entry: Option<String>,
}

impl App {
    /// The editor's view, when it is open.
    pub(crate) fn insert_editor_view(&self) -> Option<InsertEditorView> {
        let editor = self.chain_cursor().editor?;
        let at = InsertAt {
            strip: editor.strip,
            index: editor.index,
        };
        let insert = self.insert_model(at)?;
        let track = self.strip_track(at.strip);
        let mark = |key: &str| {
            let key = key.to_owned();
            let index = usize::from(at.index);
            mark_of(track?, &LaneTarget::Insert { index, key })
        };
        // A synced sweep takes its rate from the tempo, so the number on its
        // Rate row would not be heard.
        let synced = rate_is_synced(insert);
        let rows = param_descs(insert.kind)
            .iter()
            .map(|desc| {
                let row = ParamRow::from_effect(desc);
                let stored = insert.params.get(desc.key).copied().unwrap_or(desc.default);
                ParamRowView {
                    section: ParamSection::Global,
                    label: desc.name.to_owned(),
                    value_text: if synced && desc.key == "rate_hz" {
                        "synced".to_owned()
                    } else {
                        format_value(&row, stored)
                    },
                    fill: fill(&row, stored),
                    is_default: is_default(&row, stored),
                    header: false,
                    mark: mark(desc.key),
                }
            })
            .collect();
        let key = insert.sidechain.map(|k| {
            let name = self.project.tracks.iter().find(|t| t.id == k.track);
            let tap = if k.tap == Tap::PreFader {
                "pre"
            } else {
                "post"
            };
            format!("{} {tap}", name.map_or("?", |t| t.name.as_str()))
        });
        let number = usize::from(at.index) + 1;
        let kind = kind_name(insert.kind);
        let (title, state) = match at.strip {
            StripId::Channel(_) => (
                format!("{} \u{b7} {number} {kind}", self.strip_name(at.strip)),
                Some(if insert.bypass { "bypassed" } else { "on" }),
            ),
            _ => (
                format!(
                    "{kind} {number}/{} on {}",
                    self.insert_count(at.strip),
                    self.strip_name(at.strip)
                ),
                None,
            ),
        };
        Some(InsertEditorView {
            title,
            state,
            bypassed: insert.bypass,
            key,
            rows,
            selected: editor.row,
            entry: self.editor_entry_text(),
        })
    }

    /// The prompt and text of an insert parameter being typed.
    fn editor_entry_text(&self) -> Option<String> {
        let entry = self.ui.entry.as_ref()?;
        let EntryTarget::InsertParam {
            strip,
            index,
            param,
        } = entry.target
        else {
            return None;
        };
        let target = ParamTarget {
            at: InsertAt { strip, index },
            param,
        };
        let p = self.editor_param(target)?;
        Some(format!("{}{}", prompt(p.desc.name, &p.row), entry.text))
    }
}
