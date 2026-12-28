//! The question before one of the user's files is replaced or deleted
//! (PLAN.md 6.5, M17d). It holds the file as it was listed, and the library
//! refuses if that is not what is there when the answer comes.

use project::library::Entry;
use project::patch::Preset;

use crate::app::App;
use crate::preset_pick::{StartRow, one_line};
use crate::prompt::Purpose;
use crate::view::QuestionView;

/// The open question.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Question {
    /// Whether the edited sound, saved as `name`, takes the place of `old`.
    ReplaceSound {
        old: Box<Entry<Preset>>,
        name: String,
    },
    /// Whether to delete this sound, which was on `row` of the picker.
    DeleteSound {
        entry: Box<Entry<Preset>>,
        row: usize,
    },
}

impl App {
    pub(crate) fn ask(&mut self, question: Question) {
        self.ui.question = Some(question);
    }

    pub(crate) fn question_yes(&mut self) {
        match self.ui.question.take() {
            Some(Question::ReplaceSound { old, name }) => self.store_sound(name, Some(&old)),
            Some(Question::DeleteSound { entry, row }) => self.delete_sound(&entry, row),
            None => {}
        }
    }

    /// Back to where the question came from.
    pub(crate) fn question_no(&mut self) {
        match self.ui.question.take() {
            Some(Question::ReplaceSound { name, .. }) => {
                self.prompt_open(Purpose::SaveSound, name);
            }
            Some(Question::DeleteSound { entry, row }) => {
                self.picker_open_on(StartRow::File(entry.path(), row));
            }
            None => {}
        }
    }

    pub(crate) fn question_view(&self) -> Option<QuestionView> {
        let (title, entry, note, keys) = match self.ui.question.as_ref()? {
            Question::ReplaceSound { old, .. } => (
                "Replace this sound?",
                old,
                "The saved one is lost. Songs that use it keep their copy.",
                "y replace   n another name",
            ),
            Question::DeleteSound { entry, .. } => (
                "Delete this sound?",
                entry,
                "Songs that use it keep their copy.",
                "y delete   n keep",
            ),
        };
        Some(QuestionView {
            title,
            lines: vec![
                one_line(&entry.item.patch.name),
                entry.path().display().to_string(),
                note.to_owned(),
            ],
            keys,
        })
    }
}
