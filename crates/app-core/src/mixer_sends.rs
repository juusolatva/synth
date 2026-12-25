//! Sends and returns (M12 2.7): adding, levels, pre/post and removal of the
//! sends of the chain cursor's strip; new and deleted returns, their names and
//! the pan law. Every change is an existing `Edit`.

use std::collections::BTreeMap;

use project::edit::Edit;
use project::ids::{ReturnId, StripId};
use project::model::{EffectKind, InsertModel, PanLaw, ReturnModel, SendModel, StripModel};
use project::validate::{FADER_MAX_DB, FADER_MIN_DB};

use crate::app::App;
use crate::chain::takes_sends;
use crate::coalesce::send_level_key;
use crate::fader::fader_step;
use crate::names::first_unused_name;
use crate::param_list::{EntryTarget, ParamRow, ScaleKind, UnitKind, parse_entry};
use crate::ui_model::{Picker, PickerItem, PickerPurpose};

/// The level of a new send, in dB.
const NEW_SEND_DB: f32 = -12.0;
/// The send level step of `H` / `L`, and of the fine keys, in dB.
pub(crate) const SEND_STEP_DB: f32 = 1.0;
pub(crate) const SEND_FINE_DB: f32 = 0.1;
const NO_SEND: &str = "no send selected";
/// The typed send level: dB, over the whole project range.
pub(crate) const SEND_ROW: ParamRow = ParamRow {
    name: "Send",
    unit: UnitKind::Db,
    min: FADER_MIN_DB,
    max: FADER_MAX_DB,
    default: 0.0,
    scale: ScaleKind::Linear,
    coarse: SEND_STEP_DB,
    fine: SEND_FINE_DB,
    choices: &[],
};

/// A send: the strip (a track or channel) and the return it goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SendRef {
    pub strip: StripId,
    pub to: ReturnId,
}

/// The pan laws of `:panlaw`, by the dB it names.
const PAN_LAWS: [(&str, PanLaw); 4] = [
    ("0", PanLaw::Zero),
    ("-3", PanLaw::Minus3dB),
    ("-4.5", PanLaw::Minus4_5dB),
    ("-6", PanLaw::Minus6dB),
];

/// The pan law `:panlaw` names, if it is one of the four.
pub(crate) fn parse_pan_law(text: &str) -> Option<PanLaw> {
    let value: f32 = text.trim().parse().ok()?;
    PAN_LAWS
        .iter()
        .find(|(name, _)| name.parse::<f32>().ok() == Some(value))
        .map(|(_, law)| *law)
}

fn pan_law_text(law: PanLaw) -> &'static str {
    PAN_LAWS
        .iter()
        .find(|(_, l)| *l == law)
        .map_or("-3", |(name, _)| name)
}

impl App {
    // ---- sends -------------------------------------------------------------

    /// The selected send of the cursor strip.
    pub(crate) fn selected_send(&mut self) -> Option<(SendRef, SendModel)> {
        let cursor = self.chain_cursor();
        let strip = cursor.strip;
        if !takes_sends(strip) {
            return None;
        }
        let send = self.strip_sends(strip).get(usize::from(cursor.send));
        let Some(send) = send.copied() else {
            self.set_status(NO_SEND);
            return None;
        };
        Some((SendRef { strip, to: send.to }, send))
    }

    /// The returns the strip has no send to yet.
    fn free_returns(&self, strip: StripId) -> Vec<(ReturnId, String)> {
        let used: Vec<ReturnId> = self.strip_sends(strip).iter().map(|s| s.to).collect();
        let returns = self.project.mixer.returns.iter();
        returns
            .filter(|r| !used.contains(&r.id))
            .map(|r| (r.id, r.name.clone()))
            .collect()
    }

    /// `a` in the sends: the picker of the return to send to.
    pub(crate) fn mixer_open_send_picker(&mut self) {
        let strip = self.chain_cursor().strip;
        let free = self.free_returns(strip);
        if free.is_empty() {
            return self.set_status("no return to send to");
        }
        let items = free
            .into_iter()
            .map(|(_, name)| PickerItem {
                label: name,
                detail: String::new(),
            })
            .collect();
        self.ui.picker = Some(Picker {
            purpose: PickerPurpose::SendTarget(strip),
            items,
            selected: 0,
        });
    }

    /// Appends a send to the chosen return (-12 dB, post-fader) and selects it.
    pub(crate) fn mixer_send_picked(&mut self, strip: StripId, chosen: usize) {
        if !takes_sends(strip) {
            return;
        }
        let Some((to, _)) = self.free_returns(strip).into_iter().nth(chosen) else {
            return;
        };
        let index = self.send_count(strip);
        let send = SendModel {
            to,
            level_db: NEW_SEND_DB,
            pre_fader: false,
        };
        let edit = Edit::AddSend {
            target: strip,
            index,
            send,
        };
        if self.edit("Add send", edit, None) {
            self.chain_select_send(strip, index);
        }
    }

    /// `x` on a send.
    pub(crate) fn mixer_remove_send(&mut self) {
        let Some((at, _)) = self.selected_send() else {
            return;
        };
        let index = usize::from(self.chain_cursor().send);
        let edit = Edit::RemoveSend {
            target: at.strip,
            index,
        };
        self.edit("Remove send", edit, None);
    }

    /// `H` / `L` and the fine keys in the sends: the level one step on.
    pub(crate) fn mixer_nudge_send(&mut self, dir: f32, step_db: f32) {
        let Some((at, send)) = self.selected_send() else {
            return;
        };
        self.mixer_set_send_level(at, fader_step(send.level_db, dir, step_db), true);
    }

    /// `0` in the sends: 0 dB.
    pub(crate) fn mixer_send_zero(&mut self) {
        if let Some((at, _)) = self.selected_send() {
            self.mixer_set_send_level(at, 0.0, false);
        }
    }

    /// Sets a send's level (clamped, to a tenth of a dB). `coalesce` makes a
    /// held key one undo step.
    pub(crate) fn mixer_set_send_level(&mut self, at: SendRef, db: f32, coalesce: bool) {
        let level_db = (SEND_ROW.clamp(db) * 10.0).round() / 10.0;
        self.mixer_put_send_level(at, level_db, coalesce);
    }

    /// Writes a send's level as given, when it differs from the stored one
    /// (the gesture's restore of an unrounded stored value).
    pub(crate) fn mixer_put_send_level(&mut self, at: SendRef, level_db: f32, coalesce: bool) {
        let Some((index, send)) = self.send_of(at) else {
            return;
        };
        if level_db == send.level_db {
            return;
        }
        let edit = Edit::SetSend {
            target: at.strip,
            index,
            send: SendModel { level_db, ..send },
        };
        let key = send_level_key(at.strip, at.to);
        self.edit("Send level", edit, coalesce.then_some(key));
    }

    /// The index and model of a send.
    fn send_of(&self, at: SendRef) -> Option<(usize, SendModel)> {
        let sends = self.strip_sends(at.strip);
        let index = sends.iter().position(|s| s.to == at.to)?;
        Some((index, sends[index]))
    }

    /// `p` in the sends: pre- or post-fader.
    pub(crate) fn mixer_toggle_send_tap(&mut self) {
        let Some((at, send)) = self.selected_send() else {
            return;
        };
        let pre_fader = !send.pre_fader;
        let edit = Edit::SetSend {
            target: at.strip,
            index: usize::from(self.chain_cursor().send),
            send: SendModel { pre_fader, ..send },
        };
        self.edit(if pre_fader { "Send pre" } else { "Send post" }, edit, None);
    }

    /// `enter` in the sends: types the level.
    pub(crate) fn mixer_type_send(&mut self) {
        if let Some((at, _)) = self.selected_send() {
            self.entry_start(EntryTarget::SendLevel {
                strip: at.strip,
                to: at.to,
            });
        }
    }

    /// Sets the typed send level, or leaves it and says why not.
    pub(crate) fn send_entry_commit(&mut self, strip: StripId, to: ReturnId, text: &str) {
        if !takes_sends(strip) {
            return;
        }
        match parse_entry(&SEND_ROW, text) {
            Ok(db) => self.mixer_set_send_level(SendRef { strip, to }, db, false),
            Err(message) => self.set_status(format!("Send: {message}")),
        }
    }

    // ---- returns -----------------------------------------------------------

    /// `R`, `:return [NAME]`: a new return with a reverb (all wet), in the
    /// lowest free slot, under the cursor.
    pub(crate) fn new_return(&mut self, name: Option<String>) {
        let Some(slot) = self.project.free_return_slot() else {
            return self.set_status("8 returns is the limit");
        };
        let names = self.project.mixer.returns.iter().map(|r| r.name.as_str());
        let name = name.unwrap_or_else(|| first_unused_name("Reverb", names));
        let reverb = InsertModel {
            kind: EffectKind::Reverb,
            params: BTreeMap::from([("wet".to_owned(), 1.0), ("dry".to_owned(), 0.0)]),
            ..InsertModel::default()
        };
        let id = ReturnId(self.project.alloc_id());
        let added = format!("New return {name}");
        let ret = ReturnModel {
            id,
            name,
            strip: StripModel {
                inserts: vec![reverb],
                ..StripModel::default()
            },
            slot,
        };
        let index = self.project.mixer.returns.len();
        if self.edit("New return", Edit::AddReturn { index, ret }, None) {
            self.mixer_set_cursor(StripId::Return(id));
            // The Mixer shows its new strip; the Channel page has to say so.
            if self.channel_patch().is_some() {
                self.set_status(added);
            }
        }
    }

    /// The return `:delreturn` and `:returnname` act on: the cursor's on the
    /// Mixer, else the last.
    fn target_return(&self) -> Option<ReturnId> {
        let cursor = match (self.ui.screen, self.ui.mixer.cursor) {
            (crate::view::Screen::Mixer, StripId::Return(id)) => Some(id),
            _ => None,
        };
        cursor.or_else(|| self.project.mixer.returns.last().map(|r| r.id))
    }

    /// `x` on a return strip, `:delreturn`: removes the return and the sends
    /// to it, in one undo step.
    pub(crate) fn delete_return(&mut self, id: Option<ReturnId>) {
        let Some(id) = id.or_else(|| self.target_return()) else {
            return self.set_status("no return to delete");
        };
        let mut edits: Vec<Edit> = self
            .project
            .tracks
            .iter()
            .filter_map(|t| {
                let index = t.strip.sends.iter().position(|s| s.to == id)?;
                let target = StripId::Track(t.id);
                Some(Edit::RemoveSend { target, index })
            })
            .collect();
        edits.extend(self.project.channel_send_removals(id));
        edits.push(Edit::RemoveReturn { id });
        self.edit("Delete return", Edit::Group(edits), None);
    }

    /// `:returnname TEXT`: renames the target return (display only).
    pub(crate) fn rename_return(&mut self, name: &str) {
        let Some(id) = self.target_return() else {
            return self.set_status("no return to rename");
        };
        let same = self
            .project
            .mixer
            .returns
            .iter()
            .any(|r| r.id == id && r.name == name);
        if same {
            return self.set_status(format!("Return already named {name}"));
        }
        let edit = Edit::SetReturnName {
            id,
            name: name.to_owned(),
        };
        self.edit("Rename return", edit, None);
    }

    /// `:panlaw 0|-3|-4.5|-6`.
    pub(crate) fn set_pan_law(&mut self, law: PanLaw) {
        if law == self.project.mixer.pan_law {
            return self.set_status(format!("Pan law already {} dB", pan_law_text(law)));
        }
        if self.edit("Pan law", Edit::SetPanLaw { law }, None) {
            self.set_status(format!("Pan law {} dB", pan_law_text(law)));
        }
    }
}
