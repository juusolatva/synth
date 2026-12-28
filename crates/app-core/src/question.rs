//! The question before one of the user's files is replaced or deleted
//! (PLAN.md 6.5, M17d). It holds the file as it was listed, and the library
//! refuses if that is not what is there when the answer comes.

use crate::app::App;
use crate::own_file::OwnFile;
use crate::preset_pick::{StartRow, one_line};
use crate::prompt::Purpose;
use crate::view::QuestionView;

/// The open question.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Question {
    /// Whether what is saved as `name` takes the place of `old`.
    Replace { old: OwnFile, name: String },
    /// Whether to delete this file, which was on `row` of its list.
    Delete { file: OwnFile, row: usize },
}

impl App {
    pub(crate) fn ask(&mut self, question: Question) {
        self.ui.question = Some(question);
    }

    pub(crate) fn question_yes(&mut self) {
        match self.ui.question.take() {
            Some(Question::Replace { old, name }) => self.save_over(&old, name),
            Some(Question::Delete { file, row }) => self.delete_own(&file, row),
            None => {}
        }
    }

    /// Back to where the question came from.
    pub(crate) fn question_no(&mut self) {
        match self.ui.question.take() {
            Some(Question::Replace { old, name }) => {
                self.prompt_open(Purpose::Save(old.kind()), name);
            }
            Some(Question::Delete { file, row }) => {
                self.own_list_open(file.kind(), StartRow::File(file.path(), row));
            }
            None => {}
        }
    }

    pub(crate) fn question_view(&self) -> Option<QuestionView> {
        let (verb, file, note, keys) = match self.ui.question.as_ref()? {
            Question::Replace { old, .. } => (
                "Replace",
                old,
                "The saved one is lost. Songs that use it keep their copy.",
                "y replace   n another name",
            ),
            Question::Delete { file, .. } => (
                "Delete",
                file,
                "Songs that use it keep their copy.",
                "y delete   n keep",
            ),
        };
        Some(QuestionView {
            title: format!("{verb} this {}?", file.kind().noun()),
            lines: vec![
                one_line(file.name()),
                file.path().display().to_string(),
                note.to_owned(),
            ],
            keys,
        })
    }
}
