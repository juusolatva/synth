//! Saving, renaming and deleting the user's own sounds and effect chains
//! (PLAN.md 6.4, 7.1, M17d). A file is replaced or deleted only after a
//! question (`question.rs`).

use std::path::PathBuf;

use project::edit::Edit;
use project::library::{
    Entry, Library, LibraryError, Listing, MAX_NAME_CHARS, checked_name, same_name,
};
use project::patch::{Chain, PatchSpec, Preset};

use crate::app::App;
use crate::own_file::{Kept, OwnFile, OwnKind};
use crate::preset_pick::{StartRow, file_name, taken_names};
use crate::prompt::Purpose;
use crate::question::Question;
use crate::recover::counted;
use crate::ui_model::PickChoice;

pub(crate) const NO_FOLDER: &str = "No folder for presets: neither XDG_CONFIG_HOME nor HOME is set";
const NO_PATCH: &str = "The track has no patch";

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

/// The names the program has itself. Effect chains have a list of their own,
/// which has only the user's.
fn program_names(kind: OwnKind) -> Vec<String> {
    match kind {
        OwnKind::Sound => taken_names(),
        OwnKind::Chain => Vec::new(),
    }
}

fn has_name(names: &[String], name: &str) -> bool {
    names.iter().any(|taken| same_name(taken, name))
}

/// `text` as a name for one of the user's files, or why it cannot be one.
fn own_name(kind: OwnKind, text: &str) -> Result<String, String> {
    let name = checked_name(text)?;
    if has_name(&program_names(kind), &name) {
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

    fn library<T: Kept>(&self) -> Option<Library<T>> {
        let dir = self.presets_dir.as_ref()?;
        Some(Library::new(dir.join(T::KIND.folder())))
    }

    /// The user's sounds or chains, read from their files.
    pub(crate) fn own_files<T: Kept>(&self) -> Listing<T> {
        self.library().map_or_else(
            || Listing {
                entries: Vec::new(),
                unreadable: Vec::new(),
            },
            |library| library.list(),
        )
    }

    /// The names in the user's files of this kind.
    fn own_names(&self, kind: OwnKind) -> Vec<String> {
        fn names<T: Kept>(files: Listing<T>) -> Vec<String> {
            let entries = files.entries.into_iter();
            entries.map(|e| e.item.name().to_owned()).collect()
        }
        match kind {
            OwnKind::Sound => names::<Preset>(self.own_files()),
            OwnKind::Chain => names::<Chain>(self.own_files()),
        }
    }

    /// The user's file with this name.
    fn own_named(&self, kind: OwnKind, name: &str) -> Option<OwnFile> {
        match kind {
            OwnKind::Sound => {
                let sounds = self.own_files();
                sounds
                    .find(name)
                    .cloned()
                    .map(|e| OwnFile::Sound(Box::new(e)))
            }
            OwnKind::Chain => {
                let chains = self.own_files();
                chains
                    .find(name)
                    .cloned()
                    .map(|e| OwnFile::Chain(Box::new(e)))
            }
        }
    }

    // ---- saving ------------------------------------------------------------

    /// `w` on the Instrument screen: asks for the name to save the sound as.
    pub(crate) fn sound_save(&mut self) {
        self.save_open(OwnKind::Sound);
    }

    /// `W` on the Channel page: the same for its effects alone.
    pub(crate) fn chain_save(&mut self) {
        if self.presets_dir.is_none() {
            return self.set_error(NO_FOLDER);
        }
        let edited = self.edited_patch_spec();
        if edited.is_some_and(|patch| self.channel_chain(patch.id).is_empty()) {
            return self.set_error("There are no effects to save");
        }
        self.save_open(OwnKind::Chain);
    }

    fn save_open(&mut self, kind: OwnKind) {
        if self.presets_dir.is_none() {
            return self.set_error(NO_FOLDER);
        }
        let Some(name) = self.edited_patch_spec().map(|p| p.name.clone()) else {
            return self.set_error(NO_PATCH);
        };
        let name = self.suggested_name(kind, &name);
        self.prompt_open(Purpose::Save(kind), name);
    }

    /// The name to begin with for the sound `name` or its effects. A sound of
    /// the user's keeps it, to save over that one. A name of the program's,
    /// and a pad's, which says what the pad is, get a number, and so do the
    /// effects if a chain has the name: they need not be that chain.
    fn suggested_name(&self, kind: OwnKind, name: &str) -> String {
        // Listed once: this reads every file of the folder.
        let own = self.own_names(kind);
        let program = program_names(kind);
        let fits = match kind {
            OwnKind::Sound => self.edited_kit().is_none() || has_name(&own, name),
            OwnKind::Chain => !has_name(&own, name),
        };
        if fits && !has_name(&program, name) {
            return name.to_owned();
        }
        let taken = [own, program].concat();
        numbered(name, |name| !has_name(&taken, name))
    }

    /// The prompt's text to save under. An error is why it cannot be.
    pub(crate) fn save_as(&mut self, kind: OwnKind, text: &str) -> Result<(), String> {
        let name = own_name(kind, text)?;
        match (self.own_named(kind, &name), kind) {
            (Some(old), _) => {
                self.ask(Question::Replace { old, name });
            }
            (None, OwnKind::Sound) => self.store_sound(name, None),
            (None, OwnKind::Chain) => self.store_chain(name, None),
        }
        Ok(())
    }

    /// Saves over `old`, which the user was asked about.
    pub(crate) fn save_over(&mut self, old: &OwnFile, name: String) {
        match old {
            OwnFile::Sound(old) => self.store_sound(name, Some(old)),
            OwnFile::Chain(old) => self.store_chain(name, Some(old)),
        }
    }

    /// Writes the edited sound under `name`, in the place of `old` if given.
    fn store_sound(&mut self, name: String, old: Option<&Entry<Preset>>) {
        let Some(patch) = self.edited_patch_spec() else {
            return;
        };
        let sound = Preset {
            effects: self.channel_chain(patch.id).to_vec(),
            patch: PatchSpec {
                name: name.clone(),
                ..patch.clone()
            },
        };
        if self.store(&sound, old) {
            self.name_synth_sound(&name);
            self.set_status(match sound.effects.len() as u64 {
                0 => format!("Saved {name}"),
                effects => format!("Saved {name} with {}", counted(effects, "effect")),
            });
        }
    }

    /// Writes the effects of the edited sound as a chain.
    fn store_chain(&mut self, name: String, old: Option<&Entry<Chain>>) {
        let Some(patch) = self.edited_patch_spec() else {
            return;
        };
        let effects = self.channel_chain(patch.id).to_vec();
        let count = counted(effects.len() as u64, "effect");
        let chain = Chain { name, effects };
        if self.store(&chain, old) {
            self.set_status(format!("Saved {}: {count}", chain.name));
        }
    }

    /// Writes `item`; `false` after saying why it is not saved.
    fn store<T: Kept>(&mut self, item: &T, old: Option<&Entry<T>>) -> bool {
        let Some(library) = self.library() else {
            return false;
        };
        let saved = match old {
            Some(old) => library.replace(old, item),
            None => library.save_new(item).map(|_| ()),
        };
        if let Err(e) = &saved {
            self.set_error(format!("{} is not saved: {e}", item.name()));
        }
        saved.is_ok()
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

    // ---- the rows of the user's own in the lists ----------------------------

    /// Opens the list the files of `kind` are in.
    pub(crate) fn own_list_open(&mut self, kind: OwnKind, start: StartRow) {
        match kind {
            OwnKind::Sound => self.picker_open_on(start),
            OwnKind::Chain => {
                self.chain_picker_open_on(start);
            }
        }
    }

    /// The file under the picker's cursor and its row, if it is one of the
    /// user's.
    pub(crate) fn own_picked(&self) -> Option<(&OwnFile, usize)> {
        let row = self.ui.picker.as_ref()?.selected;
        match self.picked_choice()? {
            PickChoice::Own(file) => Some((file, row)),
            _ => None,
        }
    }

    /// Closes the picker and hands out that file, or says why there is none. A
    /// picker for something else has no use for these keys.
    fn take_own_picked(&mut self) -> Option<(OwnFile, usize)> {
        let taken = self.own_picked();
        if let Some((file, row)) = taken {
            let taken = (file.clone(), row);
            self.picker_cancel();
            return Some(taken);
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
        if let Some((file, row)) = self.take_own_picked() {
            let name = file.name().to_owned();
            self.prompt_open(Purpose::Rename { file, row }, name);
        }
    }

    /// The prompt's text as the new name of `file`, which was on `row`. An
    /// error is why it cannot be; otherwise the list opens again.
    pub(crate) fn rename_to(
        &mut self,
        (file, row): (&OwnFile, usize),
        text: &str,
    ) -> Result<(), String> {
        if text.trim() == file.name().trim() {
            self.own_list_open(file.kind(), StartRow::File(file.path(), row));
            return Ok(());
        }
        let name = own_name(file.kind(), text)?;
        match file {
            OwnFile::Sound(entry) => self.rename_entry((entry, row), &name),
            OwnFile::Chain(entry) => self.rename_entry((entry, row), &name),
        }
    }

    fn rename_entry<T: Kept>(
        &mut self,
        (entry, row): (&Entry<T>, usize),
        name: &str,
    ) -> Result<(), String> {
        let own = self.own_files::<T>();
        let mut others = own.entries.iter().filter(|e| e.path() != entry.path());
        if others.any(|e| same_name(e.item.name(), name)) {
            let noun = T::KIND.noun();
            return Err(format!("you have another {noun} named {name}"));
        }
        let Some(library) = self.library() else {
            return Ok(());
        };
        let renamed = library.rename(entry, name);
        let path = renamed.as_deref().unwrap_or(entry.path());
        self.own_list_open(T::KIND, StartRow::File(path, row));
        self.say(renamed.map(|_| format!("Renamed to {name}")), "Not renamed");
        Ok(())
    }

    /// `D` in the picker: asks first.
    pub(crate) fn own_delete(&mut self) {
        if let Some((file, row)) = self.take_own_picked() {
            self.ask(Question::Delete { file, row });
        }
    }

    /// Deletes a file and opens the list where it was.
    pub(crate) fn delete_own(&mut self, file: &OwnFile, row: usize) {
        let deleted = match file {
            OwnFile::Sound(entry) => self.library().map(|library| library.delete(entry)),
            OwnFile::Chain(entry) => self.library().map(|library| library.delete(entry)),
        };
        self.own_list_open(file.kind(), StartRow::Row(row));
        let name = file_name(file.path());
        if let Some(deleted) = deleted {
            self.say(deleted.map(|()| format!("Deleted {name}")), "Not deleted");
        }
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
