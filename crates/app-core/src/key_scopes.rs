//! Which keymap tables a key press is looked up in.

use crate::app::App;
use crate::keymap::Scope;
use crate::view::{InstPage, Screen};

impl App {
    /// The keymap scopes that apply to a key press right now.
    pub(crate) fn key_scopes(&self) -> Vec<Scope> {
        if let Some(overlay) = self.ui.overlay_scope() {
            vec![overlay]
        } else if let Some(focused) = self.focus_scopes() {
            focused
        } else if self.channel_patch().is_some() {
            self.channel_scopes()
        } else if self.shows_page(InstPage::Mod) {
            vec![Scope::Matrix, Scope::Instrument, Scope::Global]
        } else {
            vec![self.ui.screen.scope(), Scope::Global]
        }
    }

    /// The tables of the part of a screen that has the keys to itself: the
    /// automation panel, the velocity lane or the Mixer's insert editor.
    fn focus_scopes(&self) -> Option<Vec<Scope>> {
        if self.auto_focused() {
            return Some(vec![Scope::Automation, Scope::Global]);
        }
        match self.ui.screen {
            Screen::Pattern if self.ui.roll.lane_focus => {
                Some(vec![Scope::Lane, Scope::Pattern, Scope::Global])
            }
            Screen::Mixer if self.ui.mixer.editor.is_some() => {
                Some(vec![Scope::MixerEditor, Scope::Global])
            }
            _ => None,
        }
    }
}
