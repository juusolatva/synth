//! Drum kits in the UI (PLAN.md 6.4): what the `p` picker offers and does,
//! switching a track between synth and drum kit, and the current pad.

use std::collections::BTreeSet;

use project::edit::Edit;
use project::ids::{ClipId, KitId, PatchId, PatternId, TrackId};
use project::model::{Clip, InstrumentRef, KitSpec, PadSource, PadSpec, Pattern, Track};
use project::patch::{PatchSpec, Preset, presets, same_chain};
use project::patch_param::PatchParamDesc;
use project::timing::Tick;

use crate::app::App;
use crate::instrument_view::sound_rows;
use crate::names::first_unused_name;
use crate::song::{DEFAULT_PATTERN_BARS, INIT_PATCH_NAME};
use crate::ui_model::{PickChoice, Picker, PickerItem, PickerPurpose};
use crate::view::PadHeader;

/// The picker entry that makes a synth track a drum track.
const DRUM_KIT_ITEM: &str = "Drum Kit";
/// The picker entry that makes a drum track a synth track.
const SYNTH_ITEM: &str = "Synth track";
/// How the picker's status on a drum track starts.
const SOUND_STATUS: &str = "Sound for ";

/// The `Init` patch, not yet in the project.
fn init_patch() -> PatchSpec {
    PatchSpec {
        name: INIT_PATCH_NAME.to_owned(),
        ..PatchSpec::default()
    }
}

/// Whether two patches sound the same: everything but the id and the name.
fn same_sound(a: &PatchSpec, b: &PatchSpec) -> bool {
    let bare = |p: &PatchSpec| PatchSpec {
        id: PatchId(0),
        name: String::new(),
        ..p.clone()
    };
    bare(a) == bare(b)
}

fn choice_label(choice: &PickChoice) -> String {
    match choice {
        PickChoice::Patch(preset) => preset.patch.name.clone(),
        PickChoice::DrumKit => DRUM_KIT_ITEM.to_owned(),
        PickChoice::Synth => SYNTH_ITEM.to_owned(),
    }
}

/// `track` with another instrument.
fn with_instrument(track: &Track, instrument: InstrumentRef) -> Edit {
    Edit::SetTrackProps {
        id: track.id,
        name: track.name.clone(),
        color: track.color,
        instrument,
        armed: track.armed,
    }
}

impl App {
    // ---- the current pad --------------------------------------------------

    /// The kit of the edited track, when it is a drum track.
    pub(crate) fn edited_kit(&self) -> Option<&KitSpec> {
        match self.edited_track()?.instrument {
            InstrumentRef::DrumKit(id) => self.project.kit(id),
            InstrumentRef::Synth(_) => None,
        }
    }

    /// The pad of the edited drum track that is being worked on: the one on the
    /// cursor's note, else the lowest.
    pub(crate) fn current_pad(&self) -> Option<&PadSpec> {
        let pads = &self.edited_kit()?.pads;
        let cursor = self.ui.roll.cursor_pitch;
        pads.iter()
            .find(|p| p.note == cursor)
            .or_else(|| pads.first())
    }

    /// Puts the cursor's pitch on the current pad's note on a drum track, and
    /// back where the piano roll had it on a synth track.
    pub(crate) fn snap_cursor_to_pad(&mut self) {
        let Some(note) = self.current_pad().map(|p| p.note) else {
            if let Some(pitch) = self.ui.roll.synth_pitch.take() {
                self.set_cursor_pad(pitch);
            }
            return;
        };
        self.ui
            .roll
            .synth_pitch
            .get_or_insert(self.ui.roll.cursor_pitch);
        if note != self.ui.roll.cursor_pitch {
            self.set_cursor_pad(note);
        }
    }

    /// Puts the cursor on the row of `note` and scrolls to it.
    fn set_cursor_pad(&mut self, note: u8) {
        self.ui.roll.cursor_pitch = note;
        if !self.scroll_frozen() {
            let map = self.row_map();
            self.ui.ensure_pitch_visible(&map);
        }
    }

    /// The next higher (`up`) or lower pad, stopping at the ends.
    pub(crate) fn select_pad(&mut self, up: bool) {
        let note = self.current_pad().map(|p| p.note);
        let next = self.edited_kit().zip(note).and_then(|(kit, note)| {
            if up {
                kit.pads.iter().find(|p| p.note > note)
            } else {
                kit.pads.iter().rev().find(|p| p.note < note)
            }
        });
        if let Some(note) = next.map(|p| p.note) {
            self.set_cursor_pad(note);
            self.clamp_instrument_row();
            self.instrument_fit_list();
            self.revalidate_channel();
        }
    }

    /// Which pad the Instrument screen edits.
    pub(crate) fn pad_header(&self) -> Option<PadHeader> {
        let kit = self.edited_kit()?;
        let note = self.current_pad()?.note;
        Some(PadHeader {
            note,
            number: kit.pads.iter().position(|p| p.note == note)? + 1,
            pads: kit.pads.len(),
            kit_name: kit.name.clone(),
        })
    }

    /// The parameter rows of the edited patch, as the Instrument screen lists
    /// them.
    pub(crate) fn edited_rows(&self) -> impl Iterator<Item = &'static PatchParamDesc> {
        let pad = self.edited_kit().is_some();
        self.edited_patch_spec()
            .into_iter()
            .flat_map(move |patch| sound_rows(patch, pad))
    }

    // ---- the picker -------------------------------------------------------

    pub(crate) fn picker_open(&mut self) {
        let Some(current) = self.edited_patch_spec().cloned() else {
            self.set_error("The track has no patch");
            return;
        };
        let on_kit = self.edited_kit().is_some();
        let mut offered = vec![Preset {
            patch: init_patch(),
            effects: Vec::new(),
        }];
        offered.extend(presets::with_effects());
        let selected = self.preset_of(&offered, &current);
        let mut choices: Vec<PickChoice> = offered
            .into_iter()
            .map(|p| PickChoice::Patch(Box::new(p)))
            .collect();
        choices.push(if on_kit {
            PickChoice::Synth
        } else {
            PickChoice::DrumKit
        });
        let items = choices
            .iter()
            .map(|c| PickerItem {
                label: choice_label(c),
                detail: String::new(),
            })
            .collect();
        self.ui.picker = Some(Picker {
            purpose: PickerPurpose::Patch(choices),
            items,
            selected: selected.unwrap_or(0),
        });
        if on_kit {
            // The picker's title is too narrow for the pad's name.
            self.set_status(format!("{SOUND_STATUS}{}", current.name));
        }
    }

    /// Which of `offered` the sound `current` is: a synth's by its name, a
    /// pad's by how it sounds. Of several, the one with the channel's effects.
    pub(crate) fn preset_of(&self, offered: &[Preset], current: &PatchSpec) -> Option<usize> {
        let on_kit = self.edited_kit().is_some();
        let chain = self.channel_chain(current.id);
        let matches = |p: &Preset| {
            if on_kit {
                same_sound(&p.patch, current)
            } else {
                p.patch.name == current.name
            }
        };
        offered
            .iter()
            .position(|p| matches(p) && same_chain(&p.effects, chain))
            .or_else(|| offered.iter().position(matches))
    }

    /// Removes the picker's status once the picker is closed. Another message
    /// that has replaced it stays.
    pub(crate) fn clear_sound_status(&mut self) {
        let status = self.ui.status.as_ref();
        if status.is_some_and(|(message, _)| message.starts_with(SOUND_STATUS)) {
            self.ui.status = None;
        }
    }

    /// Carries out item `selected` of the picker's `choices`.
    pub(crate) fn patch_picked(&mut self, mut choices: Vec<PickChoice>, selected: usize) {
        if selected >= choices.len() {
            return;
        }
        let chains: Vec<_> = choices
            .iter()
            .filter_map(|choice| match choice {
                PickChoice::Patch(p) if !p.effects.is_empty() => Some(p.effects.clone()),
                _ => None,
            })
            .collect();
        match choices.swap_remove(selected) {
            PickChoice::Patch(preset) => self.load_preset(*preset, &chains),
            PickChoice::DrumKit => self.switch_to_kit(),
            PickChoice::Synth => self.switch_to_synth(),
        }
    }

    // ---- switching the instrument -----------------------------------------

    /// A take's notes are written before its track changes instrument.
    fn finish_take_of_edited_track(&mut self) {
        if self.edited_track().map(|t| t.id) == self.play_track().map(|t| t.id) {
            self.finish_take();
        }
    }

    /// Gives the edited track the factory kit over new copies of its presets.
    /// A track with no clips also gets a pattern and a clip to type the beat
    /// into, all in one undo step.
    fn switch_to_kit(&mut self) {
        self.finish_take_of_edited_track();
        let Some(track) = self.edited_track().cloned() else {
            return;
        };
        let mut edits = Vec::new();
        let kit = self.add_basic_kit(&mut edits);
        edits.push(with_instrument(&track, InstrumentRef::DrumKit(kit)));
        let pattern = track
            .clips
            .is_empty()
            .then(|| self.add_drum_pattern(track.id, &mut edits));
        if !self.edit("Drum Kit", Edit::Group(edits), None) {
            return;
        }
        if let Some(pattern) = pattern {
            self.select_new_pattern(pattern, track.id);
        }
    }

    /// After a redo that brought back a drum track's new pattern, edits it
    /// again, so that hits do not go into another track's pattern. `before`
    /// holds the patterns that existed before the redo.
    pub(crate) fn select_restored_drum_pattern(&mut self, before: &BTreeSet<PatternId>) {
        let restored = self
            .project
            .tracks
            .iter()
            .filter(|t| t.instrument.is_kit())
            .find_map(|t| {
                let clip = t.clips.iter().find(|c| !before.contains(&c.pattern))?;
                Some((clip.pattern, t.id))
            });
        if let Some((pattern, track)) = restored {
            self.select_new_pattern(pattern, track);
        }
    }

    /// Appends the edits that add a factory kit and returns its id.
    pub(crate) fn add_basic_kit(&mut self, edits: &mut Vec<Edit>) -> KitId {
        let mut pads = Vec::new();
        for (pad, preset) in presets::basic_kit() {
            let id = PatchId(self.project.alloc_id());
            edits.push(Edit::AddPatch {
                patch: PatchSpec { id, ..preset },
            });
            pads.push(PadSpec {
                source: PadSource::Patch(id),
                ..pad
            });
        }
        let id = KitId(self.project.alloc_id());
        let kit = KitSpec {
            id,
            name: presets::BASIC_KIT_NAME.to_owned(),
            pads,
        };
        edits.push(Edit::AddKit { kit });
        id
    }

    /// Appends the edits that add a one-bar "Drums N" pattern and a clip that
    /// repeats it over the loop (without one, over the default song's length).
    fn add_drum_pattern(&mut self, track: TrackId, edits: &mut Vec<Edit>) -> PatternId {
        let bar: Tick = self.bar_ticks();
        let used = self.project.patterns.iter().map(|p| p.name.as_str());
        let name = first_unused_name("Drums", used);
        let pattern = Pattern {
            id: PatternId(self.project.alloc_id()),
            name,
            length: bar,
            ..Pattern::default()
        };
        let (start, length) = self
            .project
            .loop_region
            .map_or((0, bar * DEFAULT_PATTERN_BARS), |l| {
                (l.start, l.end - l.start)
            });
        let clip = Clip {
            id: ClipId(self.project.alloc_session_id()),
            pattern: pattern.id,
            start,
            length,
            ..Clip::default()
        };
        let id = pattern.id;
        edits.push(Edit::AddPattern { pattern });
        edits.push(Edit::AddClip { track, clip });
        id
    }

    /// Gives the edited track a new `Init` patch.
    fn switch_to_synth(&mut self) {
        self.finish_take_of_edited_track();
        let Some(track) = self.edited_track().cloned() else {
            return;
        };
        let patch = PatchSpec {
            id: PatchId(self.project.alloc_id()),
            ..init_patch()
        };
        let swap = with_instrument(&track, InstrumentRef::Synth(patch.id));
        let edits = vec![Edit::AddPatch { patch }, swap];
        self.edit("Synth track", Edit::Group(edits), None);
    }
}
