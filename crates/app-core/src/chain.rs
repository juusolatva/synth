//! The effect chain that has the keys: a strip, the selected insert and send
//! and the open editor. The insert, send, picker and editor logic works on
//! this, so which screen holds the cursor is decided here (today: the Mixer).

use project::ids::{MAX_CHANNEL_INSERTS, MAX_INSERTS, StripId};

use crate::app::App;
use crate::mixer_inserts::InsertAt;
use crate::mixer_ui::Area;

/// The open insert editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct InsertEditor {
    pub strip: StripId,
    pub index: u8,
    /// The selected parameter row.
    pub row: usize,
}

impl InsertEditor {
    /// Whether the editor still has an insert to edit on the cursor strip.
    pub(crate) fn is_open_on(&self, cursor: StripId, inserts: usize) -> bool {
        self.strip == cursor && usize::from(self.index) < inserts
    }
}

/// Where the keys are in a chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChainCursor {
    pub strip: StripId,
    /// The selected insert.
    pub insert: u8,
    /// The selected send.
    pub send: u8,
    pub editor: Option<InsertEditor>,
}

/// Whether the strip can have sends (returns and the master cannot).
pub(crate) fn takes_sends(strip: StripId) -> bool {
    matches!(strip, StripId::Track(_) | StripId::Channel(_))
}

/// How many inserts the strip can hold.
pub(crate) fn insert_cap(strip: StripId) -> usize {
    match strip {
        StripId::Channel(_) => MAX_CHANNEL_INSERTS,
        StripId::Track(_) | StripId::Return(_) | StripId::Master => MAX_INSERTS,
    }
}

impl App {
    /// The chain the insert and send keys act on.
    pub(crate) fn chain_cursor(&self) -> ChainCursor {
        let ui = &self.ui.mixer;
        ChainCursor {
            strip: ui.cursor,
            insert: ui.insert,
            send: ui.send,
            editor: ui.editor,
        }
    }

    /// Selects insert `index` of `strip`, if the cursor is still on it.
    pub(crate) fn chain_select_insert(&mut self, strip: StripId, index: usize) {
        if self.chain_cursor().strip == strip {
            self.ui.mixer.insert = u8::try_from(index).unwrap_or(0);
            self.revalidate_mixer();
        }
    }

    /// Selects send `index` of `strip`, if the cursor is still on it.
    pub(crate) fn chain_select_send(&mut self, strip: StripId, index: usize) {
        if self.chain_cursor().strip == strip {
            self.ui.mixer.send = u8::try_from(index).unwrap_or(0);
            self.revalidate_mixer();
        }
    }

    /// Opens the editor on an insert of the cursor strip.
    pub(crate) fn chain_open_editor(&mut self, at: InsertAt) {
        self.ui.mixer.area = Area::Inserts;
        self.ui.mixer.editor = Some(InsertEditor {
            strip: at.strip,
            index: at.index,
            row: 0,
        });
        // The panel takes strip columns: keep the cursor strip in view.
        self.revalidate_mixer();
    }

    /// The open editor, to move its row.
    pub(crate) fn chain_editor_mut(&mut self) -> Option<&mut InsertEditor> {
        self.ui.mixer.editor.as_mut()
    }

    pub(crate) fn chain_close_editor(&mut self) {
        self.ui.mixer.editor = None;
    }
}
