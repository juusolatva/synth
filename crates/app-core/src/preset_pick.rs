//! What the `p` picker offers for the edited sound and what choosing does
//! (PLAN.md 6.4): the factory presets, the user's own (M17d) and the switch
//! between synth and drum kit.

use std::path::Path;

use project::ids::PatchId;
use project::library::{Listing, Unreadable};
use project::patch::{PatchSpec, Preset, presets, same_chain};

use crate::app::App;
use crate::preset_load::Source;
use crate::song::INIT_PATCH_NAME;
use crate::ui_model::{PickChoice, Picker, PickerItem, PickerPurpose};

/// The picker entry that makes a synth track a drum track.
const DRUM_KIT_ITEM: &str = "Drum Kit";
/// The picker entry that makes a drum track a synth track.
const SYNTH_ITEM: &str = "Synth track";
/// How the picker's status on a drum track starts.
const SOUND_STATUS: &str = "Sound for ";

/// The `Init` patch, not yet in the project.
pub(crate) fn init_patch() -> PatchSpec {
    PatchSpec {
        name: INIT_PATCH_NAME.to_owned(),
        ..PatchSpec::default()
    }
}

/// The names the picker has for its own rows. A sound of the user's cannot
/// take one, since a synth's sound is found in the picker by its name.
pub(crate) fn taken_names() -> Vec<String> {
    let rows = [INIT_PATCH_NAME, DRUM_KIT_ITEM, SYNTH_ITEM].map(str::to_owned);
    let factory = presets::factory().into_iter().map(|p| p.name);
    rows.into_iter().chain(factory).collect()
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

/// `path`'s file name, for a message or a row.
pub(crate) fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    one_line(&name.to_string_lossy())
}

/// `text` without the line breaks and other controls a file can hold.
pub(crate) fn one_line(text: &str) -> String {
    text.replace(char::is_control, " ")
}

impl PickChoice {
    /// The sound it loads, if it is one.
    fn preset(&self) -> Option<&Preset> {
        match self {
            Self::Patch(preset) => Some(preset),
            Self::Own(entry) => Some(&entry.item),
            Self::Unreadable(_) | Self::DrumKit | Self::Synth => None,
        }
    }

    fn row(&self) -> PickerItem {
        let (label, detail) = match self {
            Self::Patch(preset) => (preset.patch.name.clone(), ""),
            Self::Own(entry) => (one_line(&entry.item.patch.name), "yours"),
            Self::Unreadable(file) if file.refusal.newer => (file_name(&file.path), "newer"),
            Self::Unreadable(file) => (file_name(&file.path), "unreadable"),
            Self::DrumKit => (DRUM_KIT_ITEM.to_owned(), ""),
            Self::Synth => (SYNTH_ITEM.to_owned(), ""),
        };
        PickerItem {
            label,
            detail: detail.to_owned(),
        }
    }
}

/// The rows: Init, the user's sounds and what is no sound among their files,
/// the factory presets, then the `switch` to the other kind of track.
fn choices(own: Listing<Preset>, switch: PickChoice) -> Vec<PickChoice> {
    let patch = |preset| PickChoice::Patch(Box::new(preset));
    let init = Preset {
        patch: init_patch(),
        effects: Vec::new(),
    };
    let own_rows = own
        .entries
        .into_iter()
        .map(|e| PickChoice::Own(Box::new(e)));
    let unreadable = own.unreadable.into_iter();
    std::iter::once(patch(init))
        .chain(own_rows)
        .chain(unreadable.map(|file| PickChoice::Unreadable(Box::new(file))))
        .chain(presets::with_effects().into_iter().map(patch))
        .chain([switch])
        .collect()
}

/// The row to start on, once the choices are known.
#[derive(Debug, Clone, Copy)]
pub(crate) enum StartRow<'a> {
    /// The sound the track or pad has.
    Current,
    /// This file of the user's, else the row it was on.
    File(&'a Path, usize),
    Row(usize),
}

impl App {
    pub(crate) fn picker_open(&mut self) {
        self.picker_open_on(StartRow::Current);
    }

    /// Lists the presets, the user's folder read anew.
    pub(crate) fn picker_open_on(&mut self, start: StartRow) {
        let Some(current) = self.edited_patch_spec().cloned() else {
            self.set_error("The track has no patch");
            return;
        };
        let on_kit = self.edited_kit().is_some();
        let switch = if on_kit {
            PickChoice::Synth
        } else {
            PickChoice::DrumKit
        };
        let choices = choices(self.own_sounds(), switch);
        let of_file = |path: &Path| {
            let is_it = |c: &PickChoice| matches!(c, PickChoice::Own(e) if e.path() == path);
            choices.iter().position(is_it)
        };
        let selected = match start {
            StartRow::Current => self.row_of(&choices, &current).unwrap_or(0),
            StartRow::File(path, row) => of_file(path).unwrap_or(row),
            StartRow::Row(row) => row,
        };
        self.ui.picker = Some(Picker {
            selected: selected.min(choices.len() - 1),
            items: choices.iter().map(PickChoice::row).collect(),
            purpose: PickerPurpose::Patch(choices),
        });
        if on_kit {
            // The picker's title is too narrow for the pad's name.
            self.set_status(format!("{SOUND_STATUS}{}", current.name));
        }
    }

    /// Which row the sound `current` is: a synth's by its name, a pad's by how
    /// it sounds. Of several, the one with the channel's effects, then with
    /// its name, then a factory one, which leaves the user's own effects on.
    pub(crate) fn row_of(&self, choices: &[PickChoice], current: &PatchSpec) -> Option<usize> {
        let on_kit = self.edited_kit().is_some();
        let chain = self.channel_chain(current.id);
        let matches = |p: &Preset| {
            if on_kit {
                same_sound(&p.patch, current)
            } else {
                p.patch.name == current.name
            }
        };
        choices
            .iter()
            .enumerate()
            .filter_map(|(row, choice)| Some((row, choice, choice.preset()?)))
            .filter(|(_, _, preset)| matches(preset))
            .min_by_key(|(_, choice, preset)| {
                (
                    !same_chain(&preset.effects, chain),
                    preset.patch.name != current.name,
                    matches!(choice, PickChoice::Own(_)),
                )
            })
            .map(|(row, ..)| row)
    }

    /// Removes the picker's status once the picker is closed. Another message
    /// that has replaced it stays.
    pub(crate) fn clear_sound_status(&mut self) {
        let status = self.ui.status.as_ref();
        if status.is_some_and(|(message, _)| message.starts_with(SOUND_STATUS)) {
            self.ui.status = None;
        }
    }

    /// The choice under the picker's cursor, if it chooses a sound.
    pub(crate) fn picked_choice(&self) -> Option<&PickChoice> {
        let picker = self.ui.picker.as_ref()?;
        match &picker.purpose {
            PickerPurpose::Patch(choices) => choices.get(picker.selected),
            _ => None,
        }
    }

    /// Whether the picker's cursor is on a file that holds no sound. Then says
    /// why; the picker stays open.
    pub(crate) fn unreadable_picked(&mut self) -> bool {
        let Some(PickChoice::Unreadable(file)) = self.picked_choice() else {
            return false;
        };
        let Unreadable { path, refusal } = file.as_ref();
        let message = format!("{}: {}", file_name(path), one_line(&refusal.why));
        self.set_error(message);
        true
    }

    /// Carries out item `selected` of the picker's `choices`.
    pub(crate) fn patch_picked(&mut self, mut choices: Vec<PickChoice>, selected: usize) {
        if selected >= choices.len() {
            return;
        }
        let chains: Vec<_> = choices
            .iter()
            .filter_map(|choice| Some(&choice.preset()?.effects))
            .filter(|effects| !effects.is_empty())
            .cloned()
            .collect();
        match choices.swap_remove(selected) {
            PickChoice::Patch(preset) => self.load_preset((*preset, Source::Factory), &chains),
            PickChoice::Own(entry) => self.load_preset((entry.item, Source::User), &chains),
            PickChoice::DrumKit => self.switch_to_kit(),
            PickChoice::Synth => self.switch_to_synth(),
            PickChoice::Unreadable(_) => {}
        }
    }
}
