//! Making a lane: `A` on a parameter of another screen, and the panel's
//! picker. A new lane holds the knob's value, so nothing changes until it is
//! edited.

use project::automation::{AutoLane, AutoPoint, BYPASS_KEY, LaneTarget, TrackParam, param_info};
use project::dirty::StripParam;
use project::edit::Edit;
use project::effect_param::param_descs;
use project::ids::{StripId, TrackId, synth};
use project::model::{InsertModel, InstrumentRef, Track};
use project::patch_param::{PatchParamDesc, PatchParamId, Section};

use crate::app::App;
use crate::auto_names::{cut, long_name, short_name};
use crate::auto_state::AutoPanel;
use crate::instrument_view::shown_rows;
use crate::mixer_inserts::InsertAt;
use crate::mixer_ui::Area;
use crate::ui_model::{Picker, PickerItem, PickerPurpose};
use crate::view::Screen;

const CHANNEL: &str = "The channel cannot be automated: use the track's effects and fader";
const TRACKS_ONLY: &str = "Only tracks can be automated";
const AMOUNTS_ONLY: &str = "Only the amount of a mod slot can be automated";
const VOICES: &str = "Voices cannot be automated";
/// The cells of a name in the picker, beside its cursor and mark.
const PICKER_CELLS: usize = 30;

/// What the knob of an effect's parameter or bypass is at.
fn insert_value(insert: &InsertModel, key: &str) -> Option<f32> {
    if key == BYPASS_KEY {
        return Some(if insert.bypass { 1.0 } else { 0.0 });
    }
    let desc = param_descs(insert.kind).iter().find(|d| d.key == key)?;
    Some(insert.params.get(desc.key).copied().unwrap_or(desc.default))
}

/// A parameter of a track.
type Picked = (TrackId, LaneTarget);

fn strip_target(param: StripParam) -> LaneTarget {
    LaneTarget::Track(TrackParam::Strip(param))
}

impl App {
    /// `A` outside the Arrangement: the selected parameter's lane, made if
    /// there is none, in the panel.
    pub(crate) fn auto_knob(&mut self) {
        let picked = match self.ui.screen {
            Screen::Instrument => self.instrument_knob(),
            Screen::Mixer => self.mixer_knob(),
            Screen::Arrangement | Screen::Pattern => None,
        };
        let Some((id, target)) = picked else {
            return;
        };
        if !self.make_lane(id, &target) {
            return;
        }
        let Some(row) = self.project.tracks.iter().position(|t| t.id == id) else {
            return;
        };
        self.go_to(Screen::Arrangement);
        self.ui.arr.row = row;
        self.sync_track_to_row();
        self.ui.auto.panel = AutoPanel::Focused;
        self.ensure_arr_visible();
    }

    /// The selected row of the Sound page.
    fn instrument_knob(&mut self) -> Option<Picked> {
        if self.channel_patch().is_some() {
            self.set_error(CHANNEL);
            return None;
        }
        let param = self.selected_param().map(|sel| sel.row_id());
        let Some((id, param)) = self.edited_track().map(|t| t.id).zip(param) else {
            self.set_error("The track has no patch");
            return None;
        };
        if param.0 == synth::VOICES {
            self.set_error(VOICES);
            return None;
        }
        let slot = param.mod_slot();
        if slot.is_some_and(|(_, field)| field != synth::ModField::Amount) {
            self.set_error(AMOUNTS_ONLY);
            return None;
        }
        let pad = self.current_pad().map(|p| p.note);
        Some((id, LaneTarget::Track(TrackParam::Sound { pad, param })))
    }

    /// The open editor's parameter, else what the cursor strip's focused area
    /// has selected.
    fn mixer_knob(&mut self) -> Option<Picked> {
        let StripId::Track(id) = self.ui.mixer.cursor else {
            self.set_error(TRACKS_ONLY);
            return None;
        };
        if let Some(editor) = self.ui.mixer.editor {
            let at = InsertAt {
                strip: editor.strip,
                index: editor.index,
            };
            let kind = self.insert_model(at)?.kind;
            let key = param_descs(kind).get(editor.row)?.key.to_owned();
            let index = usize::from(editor.index);
            return Some((id, LaneTarget::Insert { index, key }));
        }
        let target = match self.ui.mixer.area {
            Area::Level => strip_target(StripParam::FaderDb),
            Area::Inserts => LaneTarget::Insert {
                index: usize::from(self.selected_insert()?.index),
                key: BYPASS_KEY.to_owned(),
            },
            Area::Sends => LaneTarget::Track(TrackParam::Send(self.selected_send()?.0.to)),
        };
        Some((id, target))
    }

    /// What the knob of `target` is at, in stored units.
    fn knob_value(&self, track: &Track, target: &LaneTarget) -> Option<f32> {
        match target {
            LaneTarget::Track(TrackParam::Strip(param)) => Some(match param {
                StripParam::TrimDb => track.strip.trim_db,
                StripParam::FaderDb => track.strip.fader_db,
                StripParam::Pan => track.strip.pan,
            }),
            LaneTarget::Track(TrackParam::Send(to)) => {
                let send = track.strip.sends.iter().find(|s| s.to == *to)?;
                Some(send.level_db)
            }
            LaneTarget::Track(TrackParam::Sound { pad, param }) => {
                self.sound_value(track, (*pad, *param))
            }
            LaneTarget::Insert { index, key } => {
                insert_value(track.strip.inserts.get(*index)?, key)
            }
        }
    }

    /// [`App::knob_value`] of the synth's parameter, or of the pad's on the
    /// note `pad`.
    fn sound_value(&self, track: &Track, (pad, param): (Option<u8>, PatchParamId)) -> Option<f32> {
        let patch = match (track.instrument, pad) {
            (InstrumentRef::Synth(id), None) => id,
            (InstrumentRef::DrumKit(id), Some(note)) => {
                let pads = &self.project.kit(id)?.pads;
                pads.iter().find(|p| p.note == note)?.patch()
            }
            _ => return None,
        };
        self.project.patch(patch)?.get_param(param)
    }

    /// Selects the lane of `target`, after making it if the track has none.
    /// Returns whether there is one.
    fn make_lane(&mut self, id: TrackId, target: &LaneTarget) -> bool {
        let Some(track) = self.project.tracks.iter().find(|t| t.id == id) else {
            return false;
        };
        if track.lane(target).is_none() {
            let Some(value) = self.knob_value(track, target) else {
                return false;
            };
            let name = long_name(&self.project, track, target);
            let point = AutoPoint {
                tick: 0,
                value,
                hold: false,
            };
            let edit = Edit::SetLane {
                track: id,
                target: target.clone(),
                lane: Some(AutoLane {
                    muted: false,
                    points: vec![point],
                }),
            };
            if !self.edit(&format!("Automate {name}"), edit, None) {
                return false;
            }
        }
        self.auto_select(id, target.clone());
        true
    }

    /// The picker's choice: the panel shows it.
    pub(crate) fn auto_picked(&mut self, id: TrackId, target: LaneTarget) {
        self.make_lane(id, &target);
    }

    /// `a` in the panel: the picker of the track's parameters.
    pub(crate) fn auto_open_picker(&mut self) {
        let Some(track) = self.auto_track() else {
            return;
        };
        let targets = self.automatable(track);
        let items = targets
            .iter()
            .map(|target| self.picker_item(track, target))
            .collect();
        let current = self.shown_lane(track).map(|(target, _)| target);
        let selected = targets.iter().position(|t| Some(t) == current.as_ref());
        let track = track.id;
        self.ui.picker = Some(Picker {
            purpose: PickerPurpose::Automation { track, targets },
            items,
            selected: selected.unwrap_or(0),
        });
    }

    /// A name in the picker; one that has a lane is marked.
    fn picker_item(&self, track: &Track, target: &LaneTarget) -> PickerItem {
        let mark = if track.lane(target).is_some() {
            "A "
        } else {
            "  "
        };
        let mut name = long_name(&self.project, track, target);
        if name.chars().count() > PICKER_CELLS {
            name = short_name(&self.project, track, (target, PICKER_CELLS));
        }
        PickerItem {
            label: format!("{mark}{}", cut(&name, PICKER_CELLS)),
            detail: String::new(),
        }
    }

    /// What can be automated on `track`, the track of the cursor row, in the
    /// picker's order.
    fn automatable(&self, track: &Track) -> Vec<LaneTarget> {
        let (filter, rest) = self.sound_targets(track);
        let level = [StripParam::FaderDb, StripParam::Pan].map(strip_target);
        let mut targets: Vec<LaneTarget> = level.into_iter().collect();
        targets.extend(filter);
        targets.push(strip_target(StripParam::TrimDb));
        let sends = track.strip.sends.iter();
        targets.extend(sends.map(|s| LaneTarget::Track(TrackParam::Send(s.to))));
        for (index, insert) in track.strip.inserts.iter().enumerate() {
            let keys = param_descs(insert.kind).iter().map(|d| d.key);
            let of_insert = [BYPASS_KEY].into_iter().chain(keys).map(|key| {
                let key = key.to_owned();
                LaneTarget::Insert { index, key }
            });
            targets.extend(of_insert);
        }
        targets.extend(rest);
        targets
    }

    /// The parameters of the sound (on a drum track, of the current pad): the
    /// filter's, and the others.
    fn sound_targets(&self, track: &Track) -> (Vec<LaneTarget>, Vec<LaneTarget>) {
        // The edited track follows the cursor row.
        let (Some(patch), pad) = (self.edited_patch_spec(), self.current_pad()) else {
            return (Vec::new(), Vec::new());
        };
        debug_assert_eq!(self.edited_track().map(|t| t.id), Some(track.id));
        let pad = pad.map(|p| p.note);
        let target = |param: PatchParamId| LaneTarget::Track(TrackParam::Sound { pad, param });
        let of = |rows: Vec<&PatchParamDesc>| rows.iter().map(|row| target(row.id)).collect();
        let (filter, rest): (Vec<_>, Vec<_>) = shown_rows(patch, pad.is_some())
            .filter(|row| param_info(&target(row.id), None).is_some())
            .partition(|row| row.section == Section::Filter);
        (of(filter), of(rest))
    }
}
