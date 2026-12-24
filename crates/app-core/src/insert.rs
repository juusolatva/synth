//! Insert mode: the letter keys write notes into the edited pattern, one snap
//! at a time like a tracker (PLAN.md 6.4). Their layout is the piano's.

use std::ops::Range;

use project::edit::Edit;
use project::ids::{NoteId, PatternId};
use project::model::{Note, Pattern};
use project::timing::{Tick, snap_floor};

use crate::action::Action;
use crate::app::App;
use crate::grid::NEW_NOTE_VELOCITY;
use crate::key::{Key, KeyChord};
use crate::keymap::{Mode, Scope};
use crate::piano::{OCTAVE_DOWN, OCTAVE_UP, PlayMode, semitone};
use crate::view::{HelpEntry, HelpGroup, Screen};

/// The help overlay's rows of Insert mode.
const HELP: [(&str, &str); 6] = [
    ("a s d ... '", "Write, step on"),
    ("A S D ...", "Write, stay"),
    ("backspace", "Delete step back"),
    ("arrows", "Move (rest)"),
    ("z/x", "Octave -/+"),
    ("esc", "Leave insert"),
];

/// What a key does in Insert mode instead of what the keymap says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StepKey {
    /// Writes the note of a layout key; `advance` moves on to the next step.
    Write {
        key: char,
        advance: bool,
    },
    OctaveDown,
    OctaveUp,
    /// Steps back and deletes.
    Erase,
    /// Nothing: there is no selecting by key.
    Ignore,
}

/// A layout key writes and moves on; with Shift (a capital) it stays, so
/// that a chord can be written.
fn write_key(c: char) -> Option<StepKey> {
    if semitone(c).is_some() {
        return Some(StepKey::Write {
            key: c,
            advance: true,
        });
    }
    let lower = c.to_lowercase().next()?;
    (c.is_uppercase() && semitone(lower).is_some()).then_some(StepKey::Write {
        key: lower,
        advance: false,
    })
}

/// The edits that write `note` into `pattern`: a note of its pitch that starts
/// in `step` gives way, and one that reaches in from before is cut back. None
/// if the pattern holds exactly this already.
fn write_edits(pattern: &Pattern, id: PatternId, note: Note, step: Range<Tick>) -> Vec<Edit> {
    let same_pitch = || {
        pattern
            .notes
            .iter()
            .filter(|n| n.pitch == note.pitch && n.start < pattern.length)
    };
    let replaced: Vec<&Note> = same_pitch().filter(|n| step.contains(&n.start)).collect();
    let cut: Vec<Edit> = same_pitch()
        .filter(|n| n.start < step.start && n.start + n.length > step.start)
        .map(|n| Edit::SetNote {
            pattern: id,
            note: Note {
                length: step.start - n.start,
                ..n.clone()
            },
        })
        .collect();
    if cut.is_empty() && replaced == [&note] {
        return Vec::new();
    }
    let mut edits: Vec<Edit> = replaced
        .iter()
        .map(|n| Edit::RemoveNote {
            pattern: id,
            id: n.id,
        })
        .collect();
    edits.extend(cut);
    edits.push(Edit::AddNote { pattern: id, note });
    edits
}

impl App {
    /// `i` on the Pattern screen.
    pub(crate) fn start_insert(&mut self) {
        if self.ui.screen != Screen::Pattern {
            return;
        }
        if self.edited_pattern().is_none() {
            self.set_error("No pattern to edit");
            return;
        }
        self.leave_visual();
        self.ui.play_mode = PlayMode::Insert;
    }

    /// Insert mode does not outlive the Pattern screen.
    pub(crate) fn end_insert_on(&mut self, screen: Screen) {
        if screen != Screen::Pattern && self.ui.play_mode == PlayMode::Insert {
            self.ui.play_mode = PlayMode::Off;
        }
    }

    /// What `chord` does in Insert mode, if it takes it from the keymap.
    pub(crate) fn step_key(&self, chord: KeyChord) -> Option<StepKey> {
        let mods = chord.mods();
        let inserting = self.ui.play_mode == PlayMode::Insert && self.letters_taken();
        let chorded = mods.ctrl || mods.alt;
        if !inserting || chorded {
            return None;
        }
        match chord.key() {
            // A selection made with the mouse keeps its delete.
            Key::Backspace => (self.ui.mode != Mode::Visual).then_some(StepKey::Erase),
            Key::Char('v') => Some(StepKey::Ignore),
            Key::Char(OCTAVE_DOWN) => Some(StepKey::OctaveDown),
            Key::Char(OCTAVE_UP) => Some(StepKey::OctaveUp),
            Key::Char(c) => write_key(c),
            _ => None,
        }
    }

    pub(crate) fn run_step_key(&mut self, key: StepKey) {
        match key {
            StepKey::Write { key, advance } => self.write_step(key, advance),
            StepKey::OctaveDown => self.shift_octave(false),
            StepKey::OctaveUp => self.shift_octave(true),
            StepKey::Erase => self.erase_step(),
            StepKey::Ignore => {}
        }
    }

    /// Writes the note of `key`, one snap long, into the cursor's step.
    fn write_step(&mut self, key: char, advance: bool) {
        self.leave_visual();
        // A drum track's upper row and the keys past its pads do nothing.
        let Some(pitch) = self.edited_track().and_then(|t| self.key_pitch(key, t)) else {
            return;
        };
        let snap = self.ui.roll.snap_ticks();
        let start = snap_floor(self.ui.roll.cursor_tick, snap);
        let id = NoteId(self.project.alloc_session_id());
        let Some(pattern) = self.edited_pattern() else {
            self.set_error("No pattern to edit");
            return;
        };
        let note = Note {
            id,
            start,
            length: snap.min(pattern.length - start),
            pitch,
            velocity: NEW_NOTE_VELOCITY,
        };
        let edits = write_edits(pattern, pattern.id, note, start..start + snap);
        let label = if self.edited_kit().is_some() {
            "Enter hit"
        } else {
            "Enter note"
        };
        if !self.apply_step(label, edits) {
            return;
        }
        self.audition_new_note(pitch);
        self.ui.roll.cursor_pitch = pitch;
        let next = if advance { start + snap } else { start };
        self.set_step(if next > self.last_cursor_tick() {
            0
        } else {
            next
        });
    }

    /// `Backspace`: steps back one snap, from the first step to the last, and
    /// deletes the notes that start there.
    fn erase_step(&mut self) {
        self.leave_visual();
        let snap = self.ui.roll.snap_ticks();
        let here = snap_floor(self.ui.roll.cursor_tick, snap);
        let start = if here >= snap {
            here - snap
        } else {
            self.last_cursor_tick().max(0)
        };
        let Some(pattern) = self.edited_pattern() else {
            return;
        };
        // Notes without a row (outside the drum kit) stay.
        let map = self.row_map();
        let edits = pattern
            .notes
            .iter()
            .filter(|n| n.start < pattern.length && map.holds(n))
            .filter(|n| (start..start + snap).contains(&n.start))
            .map(|n| Edit::RemoveNote {
                pattern: pattern.id,
                id: n.id,
            })
            .collect();
        if self.apply_step("Delete step", edits) {
            self.set_step(start);
        }
    }

    /// Applies the edits of one key as one undo step. Returns false if they
    /// failed.
    fn apply_step(&mut self, label: &str, mut edits: Vec<Edit>) -> bool {
        match edits.len() {
            0 => true,
            1 => self.edit(label, edits.remove(0), None),
            _ => self.edit(label, Edit::Group(edits), None),
        }
    }

    fn set_step(&mut self, tick: Tick) {
        self.ui.roll.cursor_tick = tick;
        self.ui.roll.selected = None;
        self.ensure_cursor_visible();
    }
}

/// The help group of Insert mode.
pub(crate) fn help_group() -> HelpGroup {
    let entries = HELP
        .iter()
        .map(|&(chords, description)| HelpEntry {
            chords: chords.to_owned(),
            action: Action::Noop,
            description,
        })
        .collect();
    HelpGroup {
        scope: Scope::Pattern,
        mode: Mode::Insert,
        entries,
    }
}
