//! Inserts (M12 2.7): the kind picker, remove, move, bypass, the sidechain
//! key picker and the parameter editor, on the chain cursor's strip. Every
//! change is an existing `Edit`, so undo and the engine need nothing new.

use engine::effects::{ParamDesc, param_descs};
use project::edit::Edit;
use project::ids::StripId;
use project::model::{EffectKind, InsertModel, SidechainModel, Tap};

use crate::app::App;
use crate::chain::{InsertEditor, insert_cap};
use crate::coalesce::insert_param_key;
use crate::mixer_view::kind_name;
use crate::param_list::{
    EntryTarget, ParamRow, StepSize, format_value, parse_entry, stepped_value,
};
use crate::ui_model::{Picker, PickerItem, PickerPurpose};

const NO_INSERT: &str = "no insert selected";

/// The kinds the picker offers, in order.
pub(crate) const INSERT_KINDS: [EffectKind; 10] = [
    EffectKind::Eq,
    EffectKind::Filter,
    EffectKind::Compressor,
    EffectKind::Delay,
    EffectKind::Reverb,
    EffectKind::Drive,
    EffectKind::Cabinet,
    EffectKind::Chorus,
    EffectKind::Phaser,
    EffectKind::Tremolo,
];

/// One insert of one strip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InsertAt {
    pub strip: StripId,
    pub index: u8,
}

/// One parameter of one insert (`param` indexes `param_descs(kind)`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ParamTarget {
    pub at: InsertAt,
    pub param: u16,
}

impl From<InsertEditor> for ParamTarget {
    fn from(editor: InsertEditor) -> Self {
        Self {
            at: InsertAt {
                strip: editor.strip,
                index: editor.index,
            },
            param: u16::try_from(editor.row).unwrap_or(0),
        }
    }
}

/// A parameter as the editor shows it.
pub(crate) struct EditorParam {
    pub row: ParamRow,
    pub desc: &'static ParamDesc,
    pub value: f32,
    /// The insert saves a value for it (else it has the default).
    pub stored: bool,
}

impl App {
    pub(crate) fn insert_model(&self, at: InsertAt) -> Option<&InsertModel> {
        self.strip_inserts(at.strip).get(usize::from(at.index))
    }

    /// The selected insert of the cursor strip, or the refusal in the status line.
    pub(crate) fn selected_insert(&mut self) -> Option<InsertAt> {
        let cursor = self.chain_cursor();
        if self.insert_count(cursor.strip) == 0 {
            self.set_status(NO_INSERT);
            return None;
        }
        Some(InsertAt {
            strip: cursor.strip,
            index: cursor.insert,
        })
    }

    // ---- add, remove, move, bypass -----------------------------------------

    /// `a` outside the sends: the picker of the new insert's kind.
    pub(crate) fn mixer_open_insert_picker(&mut self) {
        let strip = self.chain_cursor().strip;
        let cap = insert_cap(strip);
        if self.insert_count(strip) >= cap {
            return self.set_status(match strip {
                StripId::Channel(_) => format!("{cap} effects is the limit"),
                _ => format!("strip has {cap} inserts"),
            });
        }
        let items = INSERT_KINDS
            .iter()
            .map(|k| PickerItem {
                label: kind_name(*k).to_owned(),
                detail: String::new(),
            })
            .collect();
        self.ui.picker = Some(Picker {
            purpose: PickerPurpose::InsertKind(strip),
            items,
            selected: 0,
        });
    }

    /// Appends an insert of the chosen kind (default parameters) and selects it.
    pub(crate) fn mixer_insert_picked(&mut self, strip: StripId, chosen: usize) {
        let Some(kind) = INSERT_KINDS.get(chosen).copied() else {
            return;
        };
        let index = self.insert_count(strip);
        let insert = InsertModel {
            kind,
            ..InsertModel::default()
        };
        let edit = Edit::AddInsert {
            target: strip,
            index,
            insert,
        };
        if self.edit(&format!("Add {}", kind_name(kind)), edit, None) {
            self.chain_select_insert(strip, index);
        }
    }

    /// `x` on an insert.
    pub(crate) fn mixer_remove_insert(&mut self) {
        let Some(at) = self.selected_insert() else {
            return;
        };
        let edit = Edit::RemoveInsert {
            target: at.strip,
            index: usize::from(at.index),
        };
        self.edit("Remove insert", edit, None);
    }

    /// `<` / `>`: the selected insert one place earlier (`-1`) or later; the
    /// selection and the insert's key go with it.
    pub(crate) fn mixer_move_insert(&mut self, delta: isize) {
        let Some(at) = self.selected_insert() else {
            return;
        };
        let from = usize::from(at.index);
        let to = from
            .saturating_add_signed(delta)
            .min(self.insert_count(at.strip) - 1);
        if to == from {
            return;
        }
        let edit = Edit::MoveInsert {
            target: at.strip,
            from,
            to,
        };
        if self.edit("Move insert", edit, None) {
            self.chain_select_insert(at.strip, to);
        }
    }

    /// `b`: bypasses or enables the selected insert.
    pub(crate) fn mixer_toggle_bypass(&mut self) {
        let Some(at) = self.selected_insert() else {
            return;
        };
        let bypass = !self.insert_model(at).is_some_and(|i| i.bypass);
        let edit = Edit::SetInsertBypass {
            target: at.strip,
            index: usize::from(at.index),
            bypass,
        };
        self.edit(if bypass { "Bypass" } else { "Enable" }, edit, None);
    }

    // ---- sidechain ---------------------------------------------------------

    /// The key choices of an insert on `strip`: none, then every other track
    /// before and after its fader. A channel takes no key, so it has none.
    pub(crate) fn sidechain_choices(
        &self,
        strip: StripId,
    ) -> Vec<(String, Option<SidechainModel>)> {
        let own = match strip {
            StripId::Track(t) => Some(t),
            StripId::Channel(_) => return Vec::new(),
            StripId::Return(_) | StripId::Master => None,
        };
        let sources = self.project.tracks.iter().filter(|t| Some(t.id) != own);
        let mut choices = vec![("None".to_owned(), None)];
        for track in sources {
            for (tap, word) in [(Tap::PreFader, "pre"), (Tap::PostFader, "post")] {
                let key = SidechainModel {
                    track: track.id,
                    tap,
                };
                choices.push((format!("{} {word}", track.name), Some(key)));
            }
        }
        choices
    }

    /// `S`: the key source picker of the selected compressor.
    pub(crate) fn mixer_open_sidechain_picker(&mut self) {
        if matches!(self.chain_cursor().strip, StripId::Channel(_)) {
            return;
        }
        let Some(at) = self.selected_insert() else {
            return;
        };
        let Some(insert) = self.insert_model(at) else {
            return;
        };
        if !insert.kind.accepts_sidechain() {
            return self.set_status("only a compressor takes a key");
        }
        let current = insert.sidechain;
        let choices = self.sidechain_choices(at.strip);
        let selected = choices.iter().position(|(_, k)| *k == current);
        let items = choices
            .into_iter()
            .map(|(label, _)| PickerItem {
                label,
                detail: String::new(),
            })
            .collect();
        self.ui.picker = Some(Picker {
            purpose: PickerPurpose::Sidechain {
                strip: at.strip,
                index: at.index,
            },
            items,
            selected: selected.unwrap_or(0),
        });
    }

    /// Sets the key to choice `chosen`. A cycle, or any other refusal, is
    /// shown in the status line and leaves the project as it was.
    pub(crate) fn mixer_sidechain_picked(&mut self, at: InsertAt, chosen: usize) {
        let Some((_, sidechain)) = self.sidechain_choices(at.strip).into_iter().nth(chosen) else {
            return;
        };
        let edit = Edit::SetInsertSidechain {
            target: at.strip,
            index: usize::from(at.index),
            sidechain,
        };
        self.edit("Sidechain", edit, None);
    }

    // ---- the parameter editor ----------------------------------------------

    /// Parameter `param` of an insert, with its row and value.
    pub(crate) fn editor_param(&self, target: ParamTarget) -> Option<EditorParam> {
        let insert = self.insert_model(target.at)?;
        let desc = param_descs(insert.kind).get(usize::from(target.param))?;
        let saved = insert.params.get(desc.key).copied();
        Some(EditorParam {
            row: ParamRow::from_effect(desc),
            desc,
            value: saved.unwrap_or(desc.default),
            stored: saved.is_some(),
        })
    }

    /// `e` / `enter` on an insert: opens the editor on the selected insert.
    pub(crate) fn mixer_open_editor(&mut self) {
        let Some(at) = self.selected_insert() else {
            return;
        };
        self.chain_open_editor(at);
    }

    /// The editor's insert and selected parameter.
    fn editor_target(&self) -> Option<ParamTarget> {
        self.chain_cursor().editor.map(ParamTarget::from)
    }

    /// `j` / `k` in the editor: the parameter `delta` rows on.
    pub(crate) fn mixer_editor_row(&mut self, delta: isize) {
        let Some(editor) = self.chain_cursor().editor else {
            return;
        };
        let at = InsertAt {
            strip: editor.strip,
            index: editor.index,
        };
        let rows = self
            .insert_model(at)
            .map_or(0, |i| param_descs(i.kind).len());
        let row = editor.row.saturating_add_signed(delta);
        if let Some(editor) = self.chain_editor_mut() {
            editor.row = row.min(rows.saturating_sub(1));
        }
    }

    /// `h` / `l` / `H` / `L` in the editor: the value one step on.
    pub(crate) fn mixer_editor_step(&mut self, size: StepSize, dir: f32) {
        let Some(target) = self.editor_target() else {
            return;
        };
        if let Some(p) = self.editor_param(target) {
            let value = stepped_value(&p.row, p.value, size, dir);
            self.set_insert_param(target, Some(value), true);
        }
    }

    /// `0` in the editor: the default, which removes the saved key.
    pub(crate) fn mixer_editor_default(&mut self) {
        if let Some(target) = self.editor_target() {
            self.set_insert_param(target, None, false);
        }
    }

    /// `enter` in the editor: types the value.
    pub(crate) fn mixer_editor_type(&mut self) {
        let Some(target) = self.editor_target() else {
            return;
        };
        self.entry_start(EntryTarget::InsertParam {
            strip: target.at.strip,
            index: target.at.index,
            param: target.param,
        });
    }

    /// Sets a parameter (clamped), or with `None` returns it to the default
    /// by removing its key. A value that changes nothing is not an edit. Only
    /// repeated step actions (`coalesce`) merge into one undo step; resets and
    /// typed values are always their own step.
    pub(crate) fn set_insert_param(
        &mut self,
        target: ParamTarget,
        value: Option<f32>,
        coalesce: bool,
    ) {
        let Some(p) = self.editor_param(target) else {
            return;
        };
        let (shown, saved) = match value {
            Some(v) => (p.desc.clamp(v), Some(p.desc.clamp(v))),
            None => (p.desc.default, None),
        };
        let unchanged = match saved {
            Some(v) => v == p.value,
            None => !p.stored,
        };
        if unchanged {
            return;
        }
        let label = format!("{} {}", p.desc.name, format_value(&p.row, shown));
        let edit = Edit::SetInsertParam {
            target: target.at.strip,
            index: usize::from(target.at.index),
            key: p.desc.key.to_owned(),
            value: saved,
        };
        let key = insert_param_key(target.at.strip, target.at.index, target.param);
        self.edit(&label, edit, coalesce.then_some(key));
    }

    /// Sets the typed value, or leaves the parameter and says why not.
    pub(crate) fn insert_entry_commit(&mut self, target: ParamTarget, text: &str) {
        let Some(p) = self.editor_param(target) else {
            return;
        };
        match parse_entry(&p.row, text) {
            Ok(value) => self.set_insert_param(target, Some(value), false),
            Err(message) => self.set_status(format!("{}: {message}", p.desc.name)),
        }
    }
}
