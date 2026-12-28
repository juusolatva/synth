//! Typing on the command line's row: a `:` command, or a name (PLAN.md 6.5,
//! M17d), for which a [`Prompt`] says what Enter does with the text.

use crate::app::App;
use crate::key::{Key, KeyChord};
use crate::keymap::Mode;
use crate::own_file::{OwnFile, OwnKind};
use crate::preset_pick::StartRow;
use crate::view::PromptView;

const KEYS: &str = "enter:ok ctrl-u:clear esc:cancel";

/// What the typed name is for.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Purpose {
    /// Saving the edited sound, or its effects alone.
    Save(OwnKind),
    /// Another name for this file of the user's, which was on `row` of its
    /// list.
    Rename { file: OwnFile, row: usize },
}

/// The open prompt; the text is the command line's.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Prompt {
    purpose: Purpose,
    /// Why the text was refused, until the next key.
    refusal: Option<String>,
}

impl App {
    /// A key while the command line is open.
    pub(crate) fn command_key(&mut self, chord: KeyChord) {
        if self.ui.prompt.is_some() {
            return self.prompt_key(chord);
        }
        let mods = chord.mods();
        let plain = !mods.ctrl && !mods.alt;
        match chord.key() {
            Key::Enter => self.run_command_line(),
            Key::Esc => self.close_command_line(),
            Key::Char('c') if mods.ctrl => self.close_command_line(),
            Key::Backspace => {
                if self.ui.command_line.pop().is_none() {
                    self.close_command_line();
                }
            }
            Key::Space if plain => self.ui.command_line.push(' '),
            Key::Char(c) if plain => self.ui.command_line.push(c),
            _ => {}
        }
    }

    pub(crate) fn close_command_line(&mut self) {
        self.ui.mode = Mode::Normal;
        self.ui.command_line.clear();
        self.ui.prompt = None;
    }

    /// Asks for a name, starting with `text`.
    pub(crate) fn prompt_open(&mut self, purpose: Purpose, text: String) {
        self.ui.mode = Mode::Command;
        self.ui.command_line = text;
        self.ui.prompt = Some(Prompt {
            purpose,
            refusal: None,
        });
    }

    /// A key while the prompt is open.
    fn prompt_key(&mut self, chord: KeyChord) {
        let mods = chord.mods();
        let plain = !mods.ctrl && !mods.alt;
        if let Some(prompt) = &mut self.ui.prompt {
            prompt.refusal = None;
        }
        let text = &mut self.ui.command_line;
        match chord.key() {
            Key::Enter => self.prompt_enter(),
            Key::Esc => self.prompt_cancel(),
            Key::Char('c') if mods.ctrl => self.prompt_cancel(),
            Key::Char('u') if mods.ctrl => text.clear(),
            Key::Backspace => {
                text.pop();
            }
            Key::Space if plain => text.push(' '),
            Key::Char(c) if plain => text.push(c),
            _ => {}
        }
    }

    /// Does what the name is for. A refused one stays, with the reason.
    fn prompt_enter(&mut self) {
        let text = self.ui.command_line.clone();
        let Some(Prompt { purpose, .. }) = self.ui.prompt.take() else {
            return;
        };
        self.close_command_line();
        let done = match &purpose {
            Purpose::Save(kind) => self.save_as(*kind, &text),
            Purpose::Rename { file, row } => self.rename_to((file, *row), &text),
        };
        if let Err(why) = done {
            self.prompt_open(purpose, text);
            if let Some(prompt) = &mut self.ui.prompt {
                prompt.refusal = Some(why);
            }
        }
    }

    /// Closes the prompt; one that came from a list goes back to it.
    fn prompt_cancel(&mut self) {
        let prompt = self.ui.prompt.take();
        self.close_command_line();
        if let Some(Purpose::Rename { file, row }) = prompt.map(|p| p.purpose) {
            self.own_list_open(file.kind(), StartRow::File(file.path(), row));
        }
    }

    pub(crate) fn prompt_view(&self) -> Option<PromptView> {
        let prompt = self.ui.prompt.as_ref()?;
        Some(PromptView {
            label: match prompt.purpose {
                Purpose::Save(OwnKind::Sound) => "Save sound as: ",
                Purpose::Save(OwnKind::Chain) => "Save effects as: ",
                Purpose::Rename { .. } => "Rename to: ",
            },
            hint: prompt.refusal.clone().unwrap_or_else(|| KEYS.to_owned()),
            refused: prompt.refusal.is_some(),
        })
    }
}
