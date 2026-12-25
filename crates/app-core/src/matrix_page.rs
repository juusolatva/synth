//! The Instrument screen's pages and the cursor of the Mod page (PLAN.md 6.4):
//! a slot and a column. A cell is an ordinary row of the parameter table, so
//! stepping, typing, undo and lanes work on it as on the Sound page. A name is
//! picked from a list, and a whole slot is emptied in one undo step.

use project::edit::Edit;
use project::ids::synth::{MOD_SLOTS, ModField, mod_slot};
use project::patch_param::{PatchParamDesc, PatchParamId, desc};

use crate::app::App;
use crate::instrument::Selected;
use crate::ui_model::{Picker, PickerItem, PickerPurpose};
use crate::view::{InstPage, ModCell, Screen};

/// The table row of a cell.
pub(crate) fn mod_cell_desc(cell: ModCell) -> Option<&'static PatchParamDesc> {
    desc(PatchParamId(mod_slot(cell.slot, cell.field)))
}

/// The position `delta` from `at`, kept below `len`.
fn moved(at: usize, delta: isize, len: usize) -> usize {
    at.saturating_add_signed(delta).min(len - 1)
}

impl App {
    /// Whether the Instrument screen is shown with `page`.
    pub(crate) fn shows_page(&self, page: InstPage) -> bool {
        self.ui.screen == Screen::Instrument && self.ui.instrument.page == page
    }

    /// Goes to `page`; an effect editor does not outlive the Channel page.
    pub(crate) fn show_page(&mut self, page: InstPage) {
        self.ui.instrument.page = page;
        self.ui.instrument.channel.editor = None;
    }

    /// `m`: to the Mod page, and from there back to Sound.
    pub(crate) fn toggle_mod_page(&mut self) {
        let to = match self.ui.instrument.page {
            InstPage::Mod => InstPage::Sound,
            InstPage::Sound | InstPage::Channel => InstPage::Mod,
        };
        self.show_page(to);
    }

    /// `j` / `k` on the Mod page.
    pub(crate) fn mod_slot_move(&mut self, delta: isize) {
        let slot = &mut self.ui.instrument.cell.slot;
        let to = moved(usize::from(*slot), delta, usize::from(MOD_SLOTS));
        *slot = u8::try_from(to).unwrap_or(0);
    }

    /// `[` / `]`: the column beside the cursor's. Only the Mod page has any.
    pub(crate) fn mod_column_move(&mut self, delta: isize) {
        if !self.shows_page(InstPage::Mod) {
            return;
        }
        let field = &mut self.ui.instrument.cell.field;
        let at = ModField::ALL.iter().position(|f| f == field).unwrap_or(0);
        *field = ModField::ALL[moved(at, delta, ModField::ALL.len())];
    }

    /// `enter` on a name: the list of what the cell can hold.
    pub(crate) fn mod_picker_open(&mut self, field: ModField, sel: &Selected) {
        let items = sel.row.choices.iter().map(|name| PickerItem {
            label: (*name).to_owned(),
            detail: String::new(),
        });
        self.ui.picker = Some(Picker {
            purpose: PickerPurpose::ModName(field),
            items: items.collect(),
            // A choice is stored as its place in the names.
            selected: sel.value as usize,
        });
    }

    /// The picker's choice for the cell, which cannot move while it is open.
    pub(crate) fn mod_name_picked(&mut self, chosen: usize) {
        if let Some(sel) = self.selected_param() {
            self.set_param_value(&sel, chosen as f32);
        }
    }

    /// `x`: the slot back to nothing, as one undo step. Its lanes stay.
    pub(crate) fn mod_clear(&mut self) {
        let slot = self.ui.instrument.cell.slot;
        let Some(patch) = self.edited_patch_spec() else {
            return;
        };
        let changed = ModField::ALL.into_iter().filter_map(|field| {
            let desc = mod_cell_desc(ModCell { slot, field })?;
            (patch.get_param(desc.id)? != desc.default).then_some(Edit::SetPatchParam {
                patch: patch.id,
                id: desc.id,
                value: desc.default,
            })
        });
        let edits: Vec<Edit> = changed.collect();
        if !edits.is_empty() {
            let label = format!("Clear mod slot {}", slot + 1);
            self.edit(&label, Edit::Group(edits), None);
        }
    }
}
