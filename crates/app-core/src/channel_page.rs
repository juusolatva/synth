//! The Instrument screen's Channel page (PLAN.md 6.4, M13b): the effects of
//! the edited pad or synth sound, and for a pad also its level, pan, mute and
//! sends. The inserts and sends use the chain cursor's logic (`chain.rs`), so
//! every key makes the edit its Mixer counterpart makes, on
//! `StripId::Channel`.

use project::dirty::StripFlag;
use project::edit::Edit;
use project::ids::{KitId, PatchId, StripId};
use project::model::{InsertModel, MAX_CHOKE};

use crate::action::Action;
use crate::app::App;
use crate::chain::{ChainCursor, InsertEditor};
use crate::coalesce::choke_key;
use crate::keymap::Scope;
use crate::mixer_edit::{FADER_FINE_DB, FADER_STEP_DB};
use crate::mixer_sends::{SEND_FINE_DB, SEND_STEP_DB};
use crate::param_list::{
    EntryTarget, ParamRow, ScaleKind, StepSize, UnitKind, parse_entry, stepped_value,
};
use crate::view::InstPage;

/// The status and row text when there is no return to send to.
pub(crate) const NO_RETURN: &str = "no return: R makes one with a reverb";
/// The status when a pad-only key is used on a synth sound.
const SYNTH_ON_MIXER: &str = "a synth's level, pan and sends are on the Mixer (4)";

/// The prompt of a typed pan: it is shown as L and R, which cannot be typed.
pub(crate) const PAN_PROMPT: &str = "Pan (-100..100, left is negative)> ";

/// A pad's pan: shown and typed as -100 (left) to 100.
pub(crate) const PAN_ROW: ParamRow = ParamRow {
    name: "Pan",
    unit: UnitKind::Percent,
    min: -1.0,
    max: 1.0,
    default: 0.0,
    scale: ScaleKind::Linear,
    coarse: 0.05,
    fine: 0.01,
    choices: &[],
};

/// The prompt of a typed choke group, where 0 needs saying.
pub(crate) const CHOKE_PROMPT: &str = "Choke group (0-8, 0 is none)> ";

/// A pad's choke group, as typed.
pub(crate) const CHOKE_ROW: ParamRow = ParamRow {
    name: "Choke group",
    unit: UnitKind::None,
    min: 0.0,
    max: MAX_CHOKE as f32,
    default: 0.0,
    scale: ScaleKind::Stepped,
    coarse: 1.0,
    fine: 1.0,
    choices: &[],
};

/// The pad a choke group belongs to: its kit and note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PadRef {
    pub kit: KitId,
    pub note: u8,
}

/// One selectable row of the Channel page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ChannelRow {
    #[default]
    Level,
    Pan,
    Mute,
    Choke,
    Insert(u8),
    AddInsert,
    Send(u8),
    AddSend,
}

/// The Channel page's UI state (never saved).
#[derive(Debug, Default)]
pub(crate) struct ChannelUi {
    /// The selection, kept across pads; [`App::channel_row`] fits it to the
    /// rows there are.
    pub row: ChannelRow,
    pub editor: Option<InsertEditor>,
}

/// The rows of a page, in order, with this many inserts and sends. A synth
/// sound has only the effect rows.
fn rows_of(pad: bool, inserts: usize, sends: usize) -> Vec<ChannelRow> {
    let index = |i: usize| u8::try_from(i).unwrap_or(u8::MAX);
    let inserts = (0..inserts).map(|i| ChannelRow::Insert(index(i)));
    let effects = inserts.chain([ChannelRow::AddInsert]);
    if !pad {
        return effects.collect();
    }
    let level = [
        ChannelRow::Level,
        ChannelRow::Pan,
        ChannelRow::Mute,
        ChannelRow::Choke,
    ];
    let sends = (0..sends).map(|i| ChannelRow::Send(index(i)));
    level
        .into_iter()
        .chain(effects)
        .chain(sends)
        .chain([ChannelRow::AddSend])
        .collect()
}

/// `wanted`, or the nearest row there is: the last insert or send, else its
/// `+ add` row, else the first row.
fn fitted(rows: &[ChannelRow], wanted: ChannelRow) -> ChannelRow {
    if rows.contains(&wanted) {
        return wanted;
    }
    let same_list = |row: &&ChannelRow| {
        matches!(
            (wanted, **row),
            (ChannelRow::Insert(_), ChannelRow::Insert(_))
                | (ChannelRow::Send(_), ChannelRow::Send(_))
        )
    };
    let add = match wanted {
        ChannelRow::Insert(_) => Some(ChannelRow::AddInsert),
        ChannelRow::Send(_) => Some(ChannelRow::AddSend),
        _ => None,
    };
    let nearest = rows.iter().rev().find(same_list).copied().or(add);
    nearest
        .filter(|row| rows.contains(row))
        .or_else(|| rows.first().copied())
        .unwrap_or(ChannelRow::AddInsert)
}

/// Whether an editor on the insert at `index` of `before` still shows the same
/// effect on `after`. With as many inserts as before: the same kinds in the
/// same places, and at most one changed (a move changes two). With more or
/// fewer: nothing up to `index` changed.
fn same_effect(before: &[InsertModel], after: &[InsertModel], index: usize) -> bool {
    if before.len() != after.len() {
        return before.get(..=index) == after.get(..=index);
    }
    let pairs = || before.iter().zip(after);
    pairs().all(|(a, b)| a.kind == b.kind) && pairs().filter(|(a, b)| a != b).count() <= 1
}

impl App {
    /// The patch whose channel the keys act on: the Channel page's, while the
    /// Instrument screen shows it.
    pub(crate) fn channel_patch(&self) -> Option<PatchId> {
        let shown = self.shows_page(InstPage::Channel);
        shown.then(|| self.edited_patch_spec().map(|p| p.id))?
    }

    /// The keymap scopes of the Channel page, or of its open editor.
    pub(crate) fn channel_scopes(&self) -> Vec<Scope> {
        if self.ui.instrument.channel.editor.is_some() {
            vec![Scope::ChannelEditor, Scope::MixerEditor, Scope::Global]
        } else {
            vec![Scope::Channel, Scope::Instrument, Scope::Global]
        }
    }

    /// The rows of the channel of `patch`.
    pub(crate) fn channel_rows(&self, patch: PatchId) -> Vec<ChannelRow> {
        let strip = StripId::Channel(patch);
        rows_of(
            self.edited_kit().is_some(),
            self.insert_count(strip),
            self.send_count(strip),
        )
    }

    /// The selected row of the channel of `patch`.
    pub(crate) fn channel_row(&self, patch: PatchId) -> ChannelRow {
        fitted(&self.channel_rows(patch), self.ui.instrument.channel.row)
    }

    /// The chain cursor of the Channel page. While the editor is open the
    /// selected insert is the editor's.
    pub(crate) fn channel_cursor(&self, patch: PatchId) -> ChainCursor {
        let editor = self.ui.instrument.channel.editor;
        let (mut insert, mut send) = (0, 0);
        match self.channel_row(patch) {
            ChannelRow::Insert(i) => insert = i,
            ChannelRow::Send(i) => send = i,
            _ => {}
        }
        ChainCursor {
            strip: StripId::Channel(patch),
            insert: editor.map_or(insert, |e| e.index),
            send,
            editor,
        }
    }

    /// Closes the channel editor when the screen, page, pad, track or patch
    /// it was opened on is gone, or its effect is.
    pub(crate) fn revalidate_channel(&mut self) {
        let Some(editor) = self.ui.instrument.channel.editor else {
            return;
        };
        let stays = self.channel_patch().is_some_and(|patch| {
            let strip = StripId::Channel(patch);
            editor.is_open_on(strip, self.insert_count(strip))
        });
        if !stays {
            self.ui.instrument.channel.editor = None;
        }
    }

    /// The inserts under the open channel editor, to compare after an undo or
    /// redo.
    pub(crate) fn channel_editor_chain(&self) -> Option<Vec<InsertModel>> {
        let editor = self.ui.instrument.channel.editor?;
        Some(self.strip_inserts(editor.strip).to_vec())
    }

    /// Closes the channel editor if an undo or redo removed or moved its
    /// effect, which it addresses by index.
    pub(crate) fn keep_channel_editor(&mut self, before: &[InsertModel]) {
        let Some(editor) = self.ui.instrument.channel.editor else {
            return;
        };
        let after = self.strip_inserts(editor.strip);
        if !same_effect(before, after, usize::from(editor.index)) {
            self.ui.instrument.channel.editor = None;
        }
    }

    /// `f`: to the Channel page, and from there back to Sound.
    fn channel_toggle_page(&mut self) {
        let to = match self.ui.instrument.page {
            InstPage::Channel => InstPage::Sound,
            InstPage::Sound | InstPage::Mod => InstPage::Channel,
        };
        self.show_page(to);
    }

    /// The Instrument screen's actions that have a meaning of their own on the
    /// Channel page. Returns whether it took `action`.
    pub(crate) fn dispatch_channel(&mut self, action: Action) -> bool {
        if action == Action::InstrumentPage {
            self.channel_toggle_page();
            return true;
        }
        let Some(patch) = self.channel_patch() else {
            return false;
        };
        match action {
            Action::ParamNext => self.channel_move(patch, 1),
            Action::ParamPrev => self.channel_move(patch, -1),
            Action::ParamCoarseUp => self.channel_step(patch, StepSize::Coarse, 1.0),
            Action::ParamCoarseDown => self.channel_step(patch, StepSize::Coarse, -1.0),
            Action::ParamFineUp => self.channel_step(patch, StepSize::Fine, 1.0),
            Action::ParamFineDown => self.channel_step(patch, StepSize::Fine, -1.0),
            Action::ParamDefault => self.channel_default(patch),
            Action::ParamEnterValue => self.channel_enter(patch),
            Action::ChannelAddEffect => self.mixer_open_insert_picker(),
            Action::ChannelAddSend => self.channel_add_send(patch),
            _ => return false,
        }
        true
    }

    /// The Mixer actions the Channel page and its editor bind.
    pub(crate) fn dispatch_channel_mixer(&mut self, action: Action) {
        let Some(patch) = self.channel_patch() else {
            return;
        };
        let row = self.channel_row(patch);
        let editing = self.ui.instrument.channel.editor.is_some();
        if editing || matches!(row, ChannelRow::Insert(_)) {
            self.channel_insert_key(action);
        } else if matches!(row, ChannelRow::Send(_)) {
            self.channel_send_key(action);
        }
        match action {
            Action::MixerMute => self.channel_toggle_mute(StripId::Channel(patch)),
            Action::MixerAddReturn => self.new_return(None),
            Action::MixerEditorClose => self.chain_close_editor(),
            _ => {
                self.dispatch_editor(action);
            }
        }
    }

    /// The keys that act on the selected effect.
    fn channel_insert_key(&mut self, action: Action) {
        match action {
            Action::MixerRemove => self.mixer_remove_insert(),
            Action::MixerEdit => self.mixer_open_editor(),
            Action::MixerMoveEarlier => self.mixer_move_insert(-1),
            Action::MixerMoveLater => self.mixer_move_insert(1),
            Action::MixerBypass => self.mixer_toggle_bypass(),
            _ => {}
        }
    }

    /// The keys that act on the selected send.
    fn channel_send_key(&mut self, action: Action) {
        match action {
            Action::MixerRemove => self.mixer_remove_send(),
            Action::MixerAlt => self.mixer_toggle_send_tap(),
            _ => {}
        }
    }

    fn channel_move(&mut self, patch: PatchId, delta: isize) {
        let rows = self.channel_rows(patch);
        let now = self.channel_row(patch);
        let at = rows.iter().position(|r| *r == now).unwrap_or(0);
        let to = at
            .saturating_add_signed(delta)
            .min(rows.len().saturating_sub(1));
        if let Some(row) = rows.get(to) {
            self.ui.instrument.channel.row = *row;
        }
    }

    /// `h` / `l` / `H` / `L`: the level, pan, choke group or send level one
    /// step on.
    fn channel_step(&mut self, patch: PatchId, size: StepSize, dir: f32) {
        let strip = StripId::Channel(patch);
        let coarse = size == StepSize::Coarse;
        match self.channel_row(patch) {
            ChannelRow::Level => {
                let step = if coarse { FADER_STEP_DB } else { FADER_FINE_DB };
                self.mixer_nudge_fader(strip, dir, step);
            }
            ChannelRow::Pan => {
                let pan = stepped_value(&PAN_ROW, self.channel_pan(strip), size, dir);
                self.mixer_set_pan(strip, pan, true);
            }
            ChannelRow::Choke => self.channel_step_choke(patch, dir),
            ChannelRow::Send(_) => {
                let step = if coarse { SEND_STEP_DB } else { SEND_FINE_DB };
                self.mixer_nudge_send(dir, step);
            }
            _ => {}
        }
    }

    /// The edited pad and its choke group.
    pub(crate) fn channel_choke(&self) -> Option<(PadRef, u8)> {
        let kit = self.edited_kit()?.id;
        let pad = self.current_pad()?;
        Some((
            PadRef {
                kit,
                note: pad.note,
            },
            pad.choke,
        ))
    }

    /// One group up or down, stopping at none and the highest.
    fn channel_step_choke(&mut self, patch: PatchId, dir: f32) {
        let Some((pad, now)) = self.channel_choke() else {
            return;
        };
        let to = if dir > 0.0 {
            now.saturating_add(1).min(MAX_CHOKE)
        } else {
            now.saturating_sub(1)
        };
        self.set_choke(pad, to, Some(choke_key(patch, pad.note)));
    }

    /// Gives `pad` the choke group `choke`, when it is another one.
    fn set_choke(&mut self, pad: PadRef, choke: u8, coalesce: Option<u64>) {
        let PadRef { kit, note } = pad;
        let now = self
            .project
            .kit(kit)
            .and_then(|k| k.pads.iter().find(|p| p.note == note));
        if now.is_some_and(|p| p.choke != choke) {
            let edit = Edit::SetPadChoke { kit, note, choke };
            self.edit("Choke group", edit, coalesce);
        }
    }

    /// Sets the typed choke group, or leaves it and says why not.
    pub(crate) fn choke_entry_commit(&mut self, pad: PadRef, text: &str) {
        match parse_entry(&CHOKE_ROW, text) {
            // Clamped and rounded, so the cast keeps the value.
            Ok(group) => self.set_choke(pad, CHOKE_ROW.clamp(group) as u8, None),
            Err(message) => self.set_status(format!("Choke group: {message}")),
        }
    }

    /// The pan of a channel, centred while it has no entry.
    pub(crate) fn channel_pan(&self, strip: StripId) -> f32 {
        self.strip_model(strip).map_or(0.0, |s| s.pan)
    }

    /// `0`: 0 dB, the centre or no choke group.
    fn channel_default(&mut self, patch: PatchId) {
        let strip = StripId::Channel(patch);
        match self.channel_row(patch) {
            ChannelRow::Level => self.mixer_set_fader_db(strip, 0.0, false),
            ChannelRow::Pan => self.mixer_set_pan(strip, 0.0, false),
            ChannelRow::Choke => {
                if let Some((pad, _)) = self.channel_choke() {
                    self.set_choke(pad, 0, None);
                }
            }
            ChannelRow::Send(_) => self.mixer_send_zero(),
            _ => {}
        }
    }

    /// `enter`: types a value, opens the editor or a picker, or mutes.
    fn channel_enter(&mut self, patch: PatchId) {
        let strip = StripId::Channel(patch);
        match self.channel_row(patch) {
            ChannelRow::Level => self.entry_start(EntryTarget::Fader(strip)),
            ChannelRow::Pan => self.entry_start(EntryTarget::Pan(strip)),
            ChannelRow::Mute => self.channel_toggle_mute(strip),
            ChannelRow::Choke => {
                if let Some((pad, _)) = self.channel_choke() {
                    self.entry_start(EntryTarget::Choke(pad));
                }
            }
            ChannelRow::Insert(_) => self.mixer_open_editor(),
            ChannelRow::AddInsert => self.mixer_open_insert_picker(),
            ChannelRow::Send(_) => self.mixer_type_send(),
            ChannelRow::AddSend => self.channel_add_send(patch),
        }
    }

    /// `m`: mutes or unmutes the pad.
    fn channel_toggle_mute(&mut self, strip: StripId) {
        if self.edited_kit().is_none() {
            return self.set_status(SYNTH_ON_MIXER);
        }
        self.mixer_toggle_flag(strip, StripFlag::Mute);
    }

    /// `S`: the picker of the return to send the pad to.
    fn channel_add_send(&mut self, patch: PatchId) {
        if self.edited_kit().is_none() {
            return self.set_status(SYNTH_ON_MIXER);
        }
        self.ui.instrument.channel.row = fitted(&self.channel_rows(patch), ChannelRow::AddSend);
        if self.project.mixer.returns.is_empty() {
            return self.set_status(NO_RETURN);
        }
        self.mixer_open_send_picker();
    }

    /// Sets the typed pan, or leaves it and says why not.
    pub(crate) fn pan_entry_commit(&mut self, strip: StripId, text: &str) {
        match parse_entry(&PAN_ROW, text) {
            Ok(pan) => self.mixer_set_pan(strip, pan, false),
            Err(message) => self.set_status(format!("Pan: {message}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vanished_row_falls_back_within_its_list() {
        let rows = rows_of(true, 1, 0);
        assert_eq!(fitted(&rows, ChannelRow::Insert(3)), ChannelRow::Insert(0));
        assert_eq!(fitted(&rows, ChannelRow::Send(0)), ChannelRow::AddSend);
        let synth = rows_of(false, 0, 0);
        assert_eq!(fitted(&synth, ChannelRow::Level), ChannelRow::AddInsert);
        assert_eq!(fitted(&synth, ChannelRow::Insert(0)), ChannelRow::AddInsert);
    }
}
