//! The Mixer screen's level edits and flags: fader, pan, trim, mute, solo,
//! the output and the clip latch, as `App` methods the keys call. Every
//! change is an existing `Edit`, so undo, saving and the engine need nothing
//! new (M12 2.7). The `mixer_set_*` methods take values, not keys, so a
//! pointing device can call them too.

use project::dirty::{StripFlag, StripParam};
use project::edit::Edit;
use project::ids::StripId;
use project::model::{Output, StripModel};

use crate::action::Action;
use crate::app::App;
use crate::coalesce::{fader_key, pan_key, trim_key};
use crate::fader::fader_step;
use crate::mixer_sends::{SEND_FINE_DB, SEND_STEP_DB};
use crate::mixer_ui::Area;
use crate::param_list::{ParamRow, ScaleKind, StepSize, UnitKind};

/// The fader step of `j` / `k`, and of the fine keys, in dB.
pub(crate) const FADER_STEP_DB: f32 = 1.0;
pub(crate) const FADER_FINE_DB: f32 = 0.1;
/// The pan step of `H` / `L`, and of the fine keys.
const PAN_STEP: f32 = 0.05;
const PAN_FINE: f32 = 0.01;
/// Values are kept to a tenth of a dB and to 0.01 of pan.
pub(crate) const DB_SCALE: f32 = 10.0;
pub(crate) const PAN_SCALE: f32 = 100.0;
/// The status when pan or trim is asked of the master.
pub(crate) const NO_TRIM_PAN: &str = "master has no trim/pan";
/// The trim step, in dB.
const TRIM_STEP_DB: f32 = 1.0;

/// The typed fader entry: dB, over the whole project range.
pub(crate) const FADER_ROW: ParamRow = ParamRow {
    name: "Fader",
    unit: UnitKind::Db,
    min: project::validate::FADER_MIN_DB,
    max: project::validate::FADER_MAX_DB,
    default: 0.0,
    scale: ScaleKind::Linear,
    coarse: FADER_STEP_DB,
    fine: FADER_FINE_DB,
    choices: &[],
};

/// `value` rounded to `1 / scale` (a division, so 0.1 stays the f32 nearest 0.1).
pub(crate) fn rounded(value: f32, scale: f32) -> f32 {
    (value * scale).round() / scale
}

impl App {
    /// The strip model of a track, return or channel (the master has none, nor
    /// has a channel still at its default).
    pub(crate) fn strip_model(&self, id: StripId) -> Option<&StripModel> {
        match id {
            StripId::Track(t) => self
                .project
                .tracks
                .iter()
                .find(|x| x.id == t)
                .map(|t| &t.strip),
            StripId::Return(r) => self
                .project
                .mixer
                .returns
                .iter()
                .find(|x| x.id == r)
                .map(|r| &r.strip),
            StripId::Master => None,
            StripId::Channel(p) => self.project.channels.get(&p),
        }
    }

    /// The fader of any strip, in dB.
    pub(crate) fn strip_fader_db(&self, id: StripId) -> f32 {
        if id == StripId::Master {
            return self.project.mixer.master.fader_db;
        }
        self.strip_model(id).map_or(0.0, |s| s.fader_db)
    }

    /// The pan of a strip that has one. A channel still at its default has no
    /// model yet, but is centred.
    fn strip_pan(&self, id: StripId) -> Option<f32> {
        match (self.strip_model(id), id) {
            (Some(s), _) => Some(s.pan),
            (None, StripId::Channel(_)) => Some(0.0),
            (None, _) => None,
        }
    }

    /// Carries out the Mixer screen's actions on the cursor strip and the
    /// focused area.
    pub(crate) fn dispatch_mixer(&mut self, action: Action) {
        if self.dispatch_mixer_any_area(action) {
            return;
        }
        match self.ui.mixer.area {
            Area::Level => self.dispatch_level(action),
            Area::Inserts => self.dispatch_inserts(action),
            Area::Sends => self.dispatch_sends(action),
        }
    }

    /// The actions that mean the same in every area. Returns whether it
    /// handled `action`.
    fn dispatch_mixer_any_area(&mut self, action: Action) -> bool {
        match action {
            Action::MixerStripPrev => self.mixer_step_strip(-1),
            Action::MixerStripNext => self.mixer_step_strip(1),
            Action::MixerAreaNext => self.mixer_step_area(1),
            Action::MixerAreaPrev => self.mixer_step_area(-1),
            Action::MixerMute => {
                self.mixer_toggle_flag(self.cursor(), StripFlag::Mute);
            }
            Action::MixerSolo => {
                self.mixer_toggle_flag(self.cursor(), StripFlag::Solo);
            }
            Action::MixerOutput => self.mixer_toggle_output(),
            Action::MixerAdd if self.ui.mixer.area == Area::Sends => self.mixer_open_send_picker(),
            Action::MixerAdd => self.mixer_open_insert_picker(),
            Action::MixerAddReturn => self.new_return(None),
            Action::MixerEditorClose => self.chain_close_editor(),
            Action::MixerClearClip => self.mixer_clear_clip(),
            Action::MixerClearAllClips => self.meters.clear_all_clips(),
            _ => return self.dispatch_editor(action),
        }
        true
    }

    /// The insert editor's actions (its keymap scope is active while it is
    /// open); the bypass and key keys of the Inserts area act on its insert.
    pub(crate) fn dispatch_editor(&mut self, action: Action) -> bool {
        match action {
            Action::MixerEditorDown => self.mixer_editor_row(1),
            Action::MixerEditorUp => self.mixer_editor_row(-1),
            Action::MixerEditorCoarseDown => self.mixer_editor_step(StepSize::Coarse, -1.0),
            Action::MixerEditorCoarseUp => self.mixer_editor_step(StepSize::Coarse, 1.0),
            Action::MixerEditorFineDown => self.mixer_editor_step(StepSize::Fine, -1.0),
            Action::MixerEditorFineUp => self.mixer_editor_step(StepSize::Fine, 1.0),
            Action::MixerEditorDefault => self.mixer_editor_default(),
            Action::MixerEditorEnter => self.mixer_editor_type(),
            _ => return false,
        }
        true
    }

    /// The fader, pan and trim keys; `e`, `enter` and `S` on the selected insert.
    fn dispatch_level(&mut self, action: Action) {
        match action {
            Action::MixerDown => self.mixer_nudge_fader(self.cursor(), -1.0, FADER_STEP_DB),
            Action::MixerUp => self.mixer_nudge_fader(self.cursor(), 1.0, FADER_STEP_DB),
            Action::MixerFineDown => self.mixer_nudge_fader(self.cursor(), -1.0, FADER_FINE_DB),
            Action::MixerFineUp => self.mixer_nudge_fader(self.cursor(), 1.0, FADER_FINE_DB),
            Action::MixerMinus => self.mixer_nudge_pan(-PAN_STEP),
            Action::MixerPlus => self.mixer_nudge_pan(PAN_STEP),
            Action::MixerFineMinus => self.mixer_nudge_pan(-PAN_FINE),
            Action::MixerFinePlus => self.mixer_nudge_pan(PAN_FINE),
            Action::MixerZero => self.mixer_set_fader_db(self.cursor(), 0.0, false),
            Action::MixerAlt => self.mixer_set_pan(self.cursor(), 0.0, false),
            Action::MixerTrimDown => self.mixer_nudge_trim(-TRIM_STEP_DB),
            Action::MixerTrimUp => self.mixer_nudge_trim(TRIM_STEP_DB),
            Action::MixerEnter => self.mixer_type_fader(),
            Action::MixerEdit => self.mixer_open_editor(),
            Action::MixerSidechain => self.mixer_open_sidechain_picker(),
            Action::MixerRemove => {
                if let StripId::Return(id) = self.cursor() {
                    self.delete_return(Some(id));
                }
            }
            _ => {}
        }
    }

    /// Selecting, removing, moving, bypassing and editing inserts.
    fn dispatch_inserts(&mut self, action: Action) {
        match action {
            Action::MixerDown => self.mixer_select_insert(1),
            Action::MixerUp => self.mixer_select_insert(-1),
            Action::MixerRemove => self.mixer_remove_insert(),
            Action::MixerBypass => self.mixer_toggle_bypass(),
            Action::MixerMoveEarlier => self.mixer_move_insert(-1),
            Action::MixerMoveLater => self.mixer_move_insert(1),
            Action::MixerEdit | Action::MixerEnter => self.mixer_open_editor(),
            Action::MixerSidechain => self.mixer_open_sidechain_picker(),
            _ => {}
        }
    }

    /// Selecting sends and setting their levels and tap.
    fn dispatch_sends(&mut self, action: Action) {
        match action {
            Action::MixerDown => self.mixer_select_send(1),
            Action::MixerUp => self.mixer_select_send(-1),
            Action::MixerFineDown => self.mixer_nudge_send(-1.0, SEND_FINE_DB),
            Action::MixerFineUp => self.mixer_nudge_send(1.0, SEND_FINE_DB),
            Action::MixerMinus => self.mixer_nudge_send(-1.0, SEND_STEP_DB),
            Action::MixerPlus => self.mixer_nudge_send(1.0, SEND_STEP_DB),
            Action::MixerZero => self.mixer_send_zero(),
            Action::MixerAlt => self.mixer_toggle_send_tap(),
            Action::MixerRemove => self.mixer_remove_send(),
            Action::MixerEnter => self.mixer_type_send(),
            _ => {}
        }
    }

    fn cursor(&self) -> StripId {
        self.ui.mixer.cursor
    }

    /// One step of a fader: `j` / `k` and the fine keys on the Level area, and
    /// the level row of the Channel page.
    pub(crate) fn mixer_nudge_fader(&mut self, strip: StripId, dir: f32, step_db: f32) {
        let now = self.strip_fader_db(strip);
        let value = rounded(fader_step(now, dir, step_db), DB_SCALE);
        self.mixer_set_fader_db(strip, value, true);
    }

    /// Sets a strip's fader (clamped by the project). `coalesce` makes a
    /// held key one undo step.
    pub(crate) fn mixer_set_fader_db(&mut self, strip: StripId, db: f32, coalesce: bool) {
        if db == self.strip_fader_db(strip) {
            return;
        }
        let label = match strip {
            StripId::Master => "Master fader",
            StripId::Channel(_) => "Level",
            StripId::Track(_) | StripId::Return(_) => "Fader",
        };
        let edit = Edit::SetStripParam {
            target: strip,
            param: StripParam::FaderDb,
            value: db,
        };
        self.edit(label, edit, coalesce.then(|| fader_key(strip)));
    }

    fn mixer_nudge_pan(&mut self, step: f32) {
        let strip = self.cursor();
        let Some(pan) = self.strip_pan(strip) else {
            return self.set_status(NO_TRIM_PAN);
        };
        self.mixer_set_pan(strip, (pan + step).clamp(-1.0, 1.0), true);
    }

    /// Sets a strip's pan, -1 (left) to 1 (right), rounded to 0.01.
    pub(crate) fn mixer_set_pan(&mut self, strip: StripId, pan: f32, coalesce: bool) {
        self.mixer_put_pan(strip, rounded(pan.clamp(-1.0, 1.0), PAN_SCALE), coalesce);
    }

    /// Writes a pan as given, when it differs from the stored one (the gesture's
    /// restore of an unrounded stored value).
    pub(crate) fn mixer_put_pan(&mut self, strip: StripId, pan: f32, coalesce: bool) {
        let Some(now) = self.strip_pan(strip) else {
            return self.set_status(NO_TRIM_PAN);
        };
        if pan == now {
            return;
        }
        let edit = Edit::SetStripParam {
            target: strip,
            param: StripParam::Pan,
            value: pan,
        };
        self.edit("Pan", edit, coalesce.then(|| pan_key(strip)));
    }

    fn mixer_nudge_trim(&mut self, step_db: f32) {
        let strip = self.cursor();
        let Some(trim) = self.strip_model(strip).map(|s| s.trim_db) else {
            return self.set_status(NO_TRIM_PAN);
        };
        let value = project::validate::clamp_trim_db(rounded(trim + step_db, DB_SCALE));
        if value == trim {
            return;
        }
        let edit = Edit::SetStripParam {
            target: strip,
            param: StripParam::TrimDb,
            value,
        };
        self.edit("Trim", edit, Some(trim_key(strip)));
    }

    /// Why `flag` cannot be set on `strip`, if it cannot. Clearing a flag is
    /// always allowed, except that the master has neither.
    pub(crate) fn flag_refusal(
        &self,
        strip: StripId,
        flag: StripFlag,
        setting: bool,
    ) -> Option<&'static str> {
        let key_only = matches!(self.strip_model(strip), Some(s) if s.output == Output::None);
        match (strip, flag) {
            (StripId::Master, StripFlag::Mute) => Some("master cannot be muted"),
            (StripId::Master, StripFlag::Solo) => Some("master cannot be soloed"),
            (StripId::Return(_), StripFlag::Solo) if setting => Some("returns are solo-safe"),
            (StripId::Channel(_), StripFlag::Solo) if setting => Some("a channel has no solo"),
            (StripId::Track(_), StripFlag::Solo) if setting && key_only => {
                Some("key-only track: solo has no effect")
            }
            _ => None,
        }
    }

    /// The flag's current value on a track or return strip.
    fn flag_value(&self, strip: StripId, flag: StripFlag) -> bool {
        self.strip_model(strip).is_some_and(|s| match flag {
            StripFlag::Mute => s.mute,
            StripFlag::Solo => s.solo,
        })
    }

    /// Flips mute or solo on `strip`. Returns the new value, or `None` when
    /// refused (the status line says why) or the edit failed.
    pub(crate) fn mixer_toggle_flag(&mut self, strip: StripId, flag: StripFlag) -> Option<bool> {
        let value = !self.flag_value(strip, flag);
        if let Some(why) = self.flag_refusal(strip, flag, value) {
            self.set_status(why);
            return None;
        }
        let label = match flag {
            StripFlag::Mute => "Mute",
            StripFlag::Solo => "Solo",
        };
        let edit = Edit::SetStripFlag {
            target: strip,
            flag,
            value,
        };
        self.edit(label, edit, None).then_some(value)
    }

    /// Arrangement `M` / `s`: mutes or solos the highlighted track, naming it
    /// in the status line.
    pub(crate) fn arr_track_flag(&mut self, flag: StripFlag) {
        let Some(track) = self.project.tracks.get(self.ui.arr.row) else {
            return;
        };
        let name = track.name.clone();
        let Some(value) = self.mixer_toggle_flag(StripId::Track(track.id), flag) else {
            return;
        };
        let verb = match (flag, value) {
            (StripFlag::Mute, true) => "muted",
            (StripFlag::Mute, false) => "unmuted",
            (StripFlag::Solo, true) => "soloed",
            (StripFlag::Solo, false) => "unsoloed",
        };
        self.set_status(format!("Track {name} {verb}"));
    }

    /// `o`: a track's output, master or key-only. Going key-only clears a
    /// solo in the same edit, so no hidden solo is saved.
    fn mixer_toggle_output(&mut self) {
        let StripId::Track(track) = self.cursor() else {
            return self.set_status("only tracks have an output");
        };
        let Some(strip) = self.strip_model(self.cursor()) else {
            return;
        };
        let (output, soloed) = (strip.output, strip.solo);
        if output == Output::None {
            self.edit(
                "Output",
                Edit::SetOutput {
                    track,
                    output: Output::Master,
                },
                None,
            );
            return;
        }
        let mut edits = Vec::new();
        if soloed {
            edits.push(Edit::SetStripFlag {
                target: StripId::Track(track),
                flag: StripFlag::Solo,
                value: false,
            });
        }
        edits.push(Edit::SetOutput {
            track,
            output: Output::None,
        });
        self.edit("Key-only output", Edit::Group(edits), None);
    }

    /// `c`: clears the clip latch of the cursor strip.
    fn mixer_clear_clip(&mut self) {
        if let Some(slot) = self.strip_index(self.cursor()) {
            self.meters.clear_clip(slot);
        }
    }

    /// `enter` on the Level area: types the fader value.
    fn mixer_type_fader(&mut self) {
        let strip = self.cursor();
        self.entry_start(crate::param_list::EntryTarget::Fader(strip));
    }

    /// Sets the typed fader value, or leaves it and says why not.
    pub(crate) fn fader_entry_commit(&mut self, strip: StripId, text: &str) {
        match crate::param_list::parse_entry(&FADER_ROW, text) {
            Ok(db) => self.mixer_set_fader_db(strip, rounded(FADER_ROW.clamp(db), DB_SCALE), false),
            Err(message) => self.set_status(format!("Fader: {message}")),
        }
    }
}
