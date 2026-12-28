//! The user's own sounds (PLAN.md 6.4, 7.1, M17d): saving the edited one as a
//! preset file, and renaming and deleting those files from the picker. The
//! files are [`project::library`]'s; a file is replaced or deleted only after
//! a question (`question.rs`).

use std::path::PathBuf;

use project::edit::Edit;
use project::library::{
    Entry, Library, LibraryError, Listing, MAX_NAME_CHARS, checked_name, same_name,
};
use project::patch::{PatchSpec, Preset};

use crate::app::App;
use crate::preset_pick::{StartRow, file_name, taken_names};
use crate::prompt::Purpose;
use crate::question::Question;
use crate::recover::counted;
use crate::ui_model::PickChoice;

/// The folder of the sounds in the app's own.
const SOUNDS_DIR: &str = "presets";
const NO_FOLDER: &str = "No folder for presets: neither XDG_CONFIG_HOME nor HOME is set";

/// What a frontend says about the user's presets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetConfig {
    /// The app's folder for what the user keeps, such as `~/.config/synth`. It
    /// need not exist. Without it there are no presets of the user's.
    pub dir: Option<PathBuf>,
}

/// The first `NAME 2`, `NAME 3`... that `is_free`. A long name is cut, so that
/// the number fits.
fn numbered(name: &str, is_free: impl Fn(&str) -> bool) -> String {
    let with_number = |n: u32| {
        let number = format!(" {n}");
        let room = MAX_NAME_CHARS - number.len();
        let cut: String = name.trim().chars().take(room).collect();
        format!("{}{number}", cut.trim_end())
    };
    (2..)
        .map(with_number)
        .find(|numbered| is_free(numbered))
        .unwrap_or_default()
}

fn is_taken(name: &str) -> bool {
    taken_names().iter().any(|taken| same_name(taken, name))
}

/// `text` as the name of a sound, or why it cannot be one.
fn sound_name(text: &str) -> Result<String, String> {
    let name = checked_name(text)?;
    if is_taken(&name) {
        Err(format!("{name} is one of the program's own names"))
    } else {
        Ok(name)
    }
}

impl App {
    /// Tells the app where the user's presets are. Without this there are
    /// none, and nothing is read or written.
    pub fn init_presets(&mut self, config: PresetConfig) {
        self.presets_dir = config.dir;
    }

    fn sound_library(&self) -> Option<Library<Preset>> {
        let dir = self.presets_dir.as_ref()?;
        Some(Library::new(dir.join(SOUNDS_DIR)))
    }

    /// The user's sounds, read from their files.
    pub(crate) fn own_sounds(&self) -> Listing<Preset> {
        self.sound_library().map_or_else(
            || Listing {
                entries: Vec::new(),
                unreadable: Vec::new(),
            },
            |library| library.list(),
        )
    }

    // ---- saving ------------------------------------------------------------

    /// `w` on the Instrument screen: asks for the name to save the sound as.
    pub(crate) fn sound_save(&mut self) {
        if self.presets_dir.is_none() {
            return self.set_error(NO_FOLDER);
        }
        let Some(name) = self.edited_patch_spec().map(|p| p.name.clone()) else {
            return self.set_error("The track has no patch");
        };
        let name = self.suggested_name(&name);
        self.prompt_open(Purpose::SaveSound, name);
    }

    /// The name of a sound of the user's as it is, to save over it. A name of
    /// the program's, and a pad's, which says what the pad is, get a number.
    fn suggested_name(&self, name: &str) -> String {
        let own = self.own_sounds();
        let fits = self.edited_kit().is_none() || own.find(name).is_some();
        if fits && !is_taken(name) {
            return name.to_owned();
        }
        numbered(name, |name| own.find(name).is_none() && !is_taken(name))
    }

    /// The prompt's text to save the sound as. An error is why it cannot be.
    pub(crate) fn sound_save_as(&mut self, text: &str) -> Result<(), String> {
        let name = sound_name(text)?;
        match self.own_sounds().find(&name).cloned() {
            Some(old) => self.ask(Question::ReplaceSound {
                old: Box::new(old),
                name,
            }),
            None => self.store_sound(name, None),
        }
        Ok(())
    }

    /// Writes the edited sound under `name`, in the place of `old` if given.
    pub(crate) fn store_sound(&mut self, name: String, old: Option<&Entry<Preset>>) {
        let (Some(library), Some(patch)) = (self.sound_library(), self.edited_patch_spec()) else {
            return;
        };
        let sound = Preset {
            effects: self.channel_chain(patch.id).to_vec(),
            patch: PatchSpec {
                name: name.clone(),
                ..patch.clone()
            },
        };
        let saved = match old {
            Some(old) => library.replace(old, &sound),
            None => library.save_new(&sound).map(|_| ()),
        };
        if let Err(e) = saved {
            return self.set_error(format!("{name} is not saved: {e}"));
        }
        self.name_synth_sound(&name);
        self.set_status(match sound.effects.len() as u64 {
            0 => format!("Saved {name}"),
            effects => format!("Saved {name} with {}", counted(effects, "effect")),
        });
    }

    /// Gives a synth's patch the name it was saved under, so that the song and
    /// the picker agree. A pad's patch keeps its name, which is the pad's.
    fn name_synth_sound(&mut self, name: &str) {
        let Some(patch) = self.edited_patch_spec() else {
            return;
        };
        if self.edited_kit().is_some() || patch.name == name {
            return;
        }
        let patch = PatchSpec {
            name: name.to_owned(),
            ..patch.clone()
        };
        self.edit(
            &format!("Sound name: {name}"),
            Edit::SetPatch { patch },
            None,
        );
    }

    // ---- the picker's rows of the user's own --------------------------------

    /// The file under the picker's cursor and its row, if it is a sound of the
    /// user's.
    pub(crate) fn own_picked(&self) -> Option<(&Entry<Preset>, usize)> {
        let row = self.ui.picker.as_ref()?.selected;
        match self.picked_choice()? {
            PickChoice::Own(entry) => Some((entry, row)),
            _ => None,
        }
    }

    /// Closes the picker and hands out that file, or says why there is none. A
    /// picker for something else has no use for these keys.
    fn take_own_picked(&mut self) -> Option<(Entry<Preset>, usize)> {
        let taken = self.own_picked().map(|(entry, row)| (entry.clone(), row));
        if taken.is_some() {
            self.picker_cancel();
            return taken;
        }
        let message = match self.picked_choice()? {
            PickChoice::Unreadable(file) => {
                format!("Change it by hand: {}", file.path.display())
            }
            _ => "Only your own sounds can be renamed or deleted".to_owned(),
        };
        self.set_status(message);
        None
    }

    /// `r` in the picker.
    pub(crate) fn own_rename(&mut self) {
        if let Some((entry, row)) = self.take_own_picked() {
            let name = entry.item.patch.name.clone();
            let entry = Box::new(entry);
            self.prompt_open(Purpose::RenameSound { entry, row }, name);
        }
    }

    /// The prompt's text as the new name of the sound in `entry`. An error is
    /// why it cannot be; otherwise the picker opens again.
    pub(crate) fn sound_rename_to(
        &mut self,
        (entry, row): (&Entry<Preset>, usize),
        text: &str,
    ) -> Result<(), String> {
        if text.trim() == entry.item.patch.name.trim() {
            self.picker_open_on(StartRow::File(entry.path(), row));
            return Ok(());
        }
        let name = sound_name(text)?;
        let own = self.own_sounds();
        let mut others = own.entries.iter().filter(|e| e.path() != entry.path());
        if others.any(|e| same_name(&e.item.patch.name, &name)) {
            return Err(format!("you have another sound named {name}"));
        }
        let Some(library) = self.sound_library() else {
            return Ok(());
        };
        let renamed = library.rename(entry, &name);
        let path = renamed.as_deref().unwrap_or(entry.path());
        self.picker_open_on(StartRow::File(path, row));
        self.say(renamed.map(|_| format!("Renamed to {name}")), "Not renamed");
        Ok(())
    }

    /// `D` in the picker: asks first.
    pub(crate) fn own_delete(&mut self) {
        if let Some((entry, row)) = self.take_own_picked() {
            let entry = Box::new(entry);
            self.ask(Question::DeleteSound { entry, row });
        }
    }

    /// Deletes the file of a sound and opens the picker where it was.
    pub(crate) fn delete_sound(&mut self, entry: &Entry<Preset>, row: usize) {
        let Some(library) = self.sound_library() else {
            return;
        };
        let deleted = library.delete(entry);
        self.picker_open_on(StartRow::Row(row));
        let name = file_name(entry.path());
        self.say(deleted.map(|()| format!("Deleted {name}")), "Not deleted");
    }

    /// Says what was done to a file, or that it was `not` done and why.
    fn say(&mut self, done: Result<String, LibraryError>, not: &str) {
        match done {
            Ok(message) => self.set_status(message),
            Err(e) => self.set_error(format!("{not}: {e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_numbered_name_can_be_saved_whatever_its_length() {
        let long = "\u{e4}".repeat(29);
        let words = format!("{long} abc");
        for (name, taken, wanted) in [
            ("Kick", 1, "Kick 2".to_owned()),
            (" Kick ", 9, "Kick 10".to_owned()),
            (&words, 1, format!("{long} 2")),
            (&words, 9, format!("{long} 10")),
            (&"x".repeat(50), 1, format!("{} 2", "x".repeat(30))),
        ] {
            let last = |n: &str| n.rsplit(' ').next().and_then(|n| n.parse().ok());
            let found = numbered(name, |n| last(n).is_some_and(|n: u32| n > taken));
            assert_eq!(found, wanted);
            assert_eq!(checked_name(&found).as_ref(), Ok(&found));
        }
    }
}
