//! The Instrument screen's pages and the cursor of the Mod page (PLAN.md 6.4):
//! a slot and a column. A cell is an ordinary row of the parameter table, so
//! stepping, typing, undo and lanes work on it as on the Sound page.

use project::ids::synth::{MOD_SLOTS, ModField, mod_slot};
use project::patch_param::{PatchParamDesc, PatchParamId, desc};

use crate::app::App;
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
}
