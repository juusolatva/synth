//! The drum step grid of the Pattern screen on a drum track (PLAN.md 6.4):
//! one row per pad, and hits that are found and placed by the step (one snap).
//! The keys, the view and the mouse share the rules here.

use project::edit::Edit;
use project::ids::{NoteId, PatternId};
use project::model::{Note, Pattern};
use project::timing::{Tick, snap_floor};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

use crate::app::App;
use crate::geom_roll::KEY_WIDTH;
use crate::grid::NEW_NOTE_VELOCITY;
use crate::hit::Target;
use crate::note_name;
use crate::pointer::Button;
use crate::row_map::RowMap;
use crate::view_roll::DrumGrid;

/// The hit of `pitch` in the step of `snap` ticks that holds `tick`: of the
/// notes that start in it, the latest. Notes at or past the pattern end are
/// ignored.
pub(crate) fn hit_in_step(pattern: &Pattern, pitch: u8, tick: Tick, snap: Tick) -> Option<&Note> {
    let from = snap_floor(tick, snap);
    pattern
        .notes
        .iter()
        .filter(|n| n.pitch == pitch && n.start < pattern.length)
        .filter(|n| (from..from + snap).contains(&n.start))
        .max_by_key(|n| n.start)
}

/// Whether `other` is in the way of `hit` placed in the grid: it is on the same
/// pad and starts in the same step of `snap` ticks, also when the two do not
/// overlap, since the grid edits one hit per step. An overlap with a hit of
/// another step is not seen there, so [`fit_hits`] cuts it instead.
pub(crate) fn hit_in_the_way(other: &Note, hit: &Note, snap: Tick) -> bool {
    other.pitch == hit.pitch && snap_floor(other.start, snap) == snap_floor(hit.start, snap)
}

/// Fits hits that are placed in the grid, and have nothing in their way, among
/// the notes of `pattern` that stay: each hit ends where the next note of its
/// pad starts, and a note that reaches into a hit from before it is cut back.
/// Returns the notes cut back.
pub(crate) fn fit_hits(pattern: &Pattern, hits: &mut [Note]) -> Vec<Note> {
    let stays: Vec<&Note> = pattern
        .notes
        .iter()
        .filter(|n| n.start < pattern.length && !hits.iter().any(|h| h.id == n.id))
        .collect();
    for hit in hits.iter_mut() {
        let next = stays
            .iter()
            .filter(|n| n.pitch == hit.pitch && n.start > hit.start)
            .map(|n| n.start)
            .min();
        if let Some(next) = next {
            hit.length = hit.length.min(next - hit.start);
        }
    }
    let cut_back = |note: &Note| {
        let end = hits
            .iter()
            .filter(|h| h.pitch == note.pitch && h.start > note.start)
            .map(|h| h.start)
            .min()?;
        (note.start + note.length > end).then(|| Note {
            length: end - note.start,
            ..note.clone()
        })
    };
    stays.into_iter().filter_map(cut_back).collect()
}

/// `text` cut to at most `width` terminal columns.
fn cut(text: &str, width: usize) -> String {
    let mut used = 0;
    text.chars()
        .take_while(|c| {
            used += c.width().unwrap_or(0);
            used <= width
        })
        .collect()
}

/// A pad's name for the key column: the name if it fits, else for several
/// words the first letter and the start of the last (`C Hat`), else cut.
fn pad_label(name: &str) -> String {
    let width = usize::from(KEY_WIDTH);
    if name.width() <= width {
        return name.to_owned();
    }
    let words: Vec<&str> = name.split([' ', '-']).filter(|w| !w.is_empty()).collect();
    let [first, .., last] = words.as_slice() else {
        return cut(name, width);
    };
    let mut rest = last.chars();
    let last: String = rest
        .next()
        .into_iter()
        .flat_map(char::to_uppercase)
        .chain(rest)
        .collect();
    let initial: String = first.chars().take(1).collect();
    cut(&format!("{initial} {}", cut(&last, 3)), width)
}

impl App {
    // ---- rows ---------------------------------------------------------------

    /// The pitches of the roll's rows: the kit's pads on a drum track.
    pub(crate) fn row_map(&self) -> RowMap {
        self.edited_kit().map_or(RowMap::Chromatic, |kit| {
            RowMap::listed(kit.pads.iter().map(|p| p.note))
        })
    }

    /// The name of the pad triggered by `pitch` on a drum track.
    fn pad_name(&self, pitch: u8) -> Option<&str> {
        let pad = self.edited_kit()?.pads.iter().find(|p| p.note == pitch)?;
        Some(&self.project.patch(pad.patch())?.name)
    }

    /// The text of the key column for the row of `pitch`.
    pub(crate) fn row_label(&self, pitch: u8) -> String {
        self.pad_name(pitch)
            .map_or_else(|| note_name(pitch), pad_label)
    }

    /// The cursor's row as the status line names it.
    pub(crate) fn cursor_row_name(&self) -> String {
        let pitch = self.ui.roll.cursor_pitch;
        let name = self
            .pad_name(pitch)
            .map_or_else(|| note_name(pitch), str::to_owned);
        if self.row_is_muted(pitch) {
            format!("{name} (muted)")
        } else {
            name
        }
    }

    /// Whether the row of `pitch` is a drum pad that its channel mutes.
    pub(crate) fn row_is_muted(&self, pitch: u8) -> bool {
        let pad = self
            .edited_kit()
            .and_then(|kit| kit.pads.iter().find(|p| p.note == pitch));
        pad.is_some_and(|p| self.pad_is_muted(p.patch()))
    }

    /// What the grid's title warns about, on a drum track.
    pub(crate) fn drum_grid(&self) -> Option<DrumGrid> {
        self.edited_kit()?;
        let pattern = self.edited_pattern()?;
        let map = self.row_map();
        let clips = self.edited_track()?.clips.iter();
        Some(DrumGrid {
            no_clip: !clips.map(|c| c.pattern).any(|id| id == pattern.id),
            outside: pattern
                .notes
                .iter()
                .filter(|n| n.start < pattern.length && !map.holds(n))
                .count(),
        })
    }

    // ---- keys -------------------------------------------------------------

    /// `Enter` in the grid: removes the hit in the cursor's step, else adds
    /// one at the step's start.
    pub(crate) fn drum_toggle(&mut self, pattern: PatternId) {
        match self.note_under_cursor().map(|n| n.id) {
            Some(id) => {
                self.edit("Remove hit", Edit::RemoveNote { pattern, id }, None);
            }
            None => self.drum_add(pattern),
        }
    }

    /// Adds a hit one step long. A longer note of the pad that reaches into
    /// the step (made in a piano roll) is cut back to it, in the same undo
    /// step.
    fn drum_add(&mut self, pattern: PatternId) {
        let (pitch, snap) = (self.ui.roll.cursor_pitch, self.ui.roll.snap_ticks());
        let start = snap_floor(self.ui.roll.cursor_tick, snap);
        let Some(edited) = self.edited_pattern() else {
            return;
        };
        let length = snap.min(edited.length - start);
        // A hit in the step that is not under the cursor (the velocity lane
        // has it) leaves no room for another.
        if length <= 0 || hit_in_step(edited, pitch, start, snap).is_some() {
            self.set_error("Note blocked");
            return;
        }
        let mut hit = [Note {
            id: NoteId(self.project.alloc_session_id()),
            start,
            length,
            pitch,
            velocity: NEW_NOTE_VELOCITY,
        }];
        let cut = self
            .edited_pattern()
            .map_or_else(Vec::new, |p| fit_hits(p, &mut hit));
        let mut edits: Vec<Edit> = cut
            .into_iter()
            .map(|note| Edit::SetNote { pattern, note })
            .collect();
        let [note] = hit;
        edits.push(Edit::AddNote { pattern, note });
        let edit = if edits.len() == 1 {
            edits.remove(0)
        } else {
            Edit::Group(edits)
        };
        if self.edit("Add hit", edit, None) {
            self.audition_new_note(pitch);
        }
    }

    // ---- mouse ------------------------------------------------------------

    /// The step a press on the grid means: that of the hit under it, else the
    /// one that starts in the pointer's column (where a new hit is then
    /// drawn), else the one the column is in.
    fn pressed_step(&self, target: Target) -> Option<(Tick, u8)> {
        let pattern = self.edited_pattern()?;
        let snap = self.ui.roll.snap_ticks();
        match target {
            Target::RollNote { id, pitch, .. } => {
                let note = pattern.notes.iter().find(|n| n.id == id)?;
                Some((snap_floor(note.start, snap), pitch))
            }
            Target::RollCell { tick, pitch } => {
                let in_column = self.ui.roll.ticks_per_col().min(snap) - 1;
                let step = snap_floor(tick + in_column, snap);
                let step = if step < pattern.length {
                    step
                } else {
                    snap_floor(tick, snap)
                };
                Some((step, pitch))
            }
            _ => None,
        }
    }

    /// A press on the grid: the left button toggles the hit in the step, the
    /// right one deletes it. The second press of a double click does nothing,
    /// and there is no drag.
    pub(crate) fn drum_press(&mut self, target: Target, button: Button, double: bool) {
        let Some((tick, pitch)) = self.pressed_step(target) else {
            return;
        };
        let snap = self.ui.roll.snap_ticks();
        let hit = self
            .edited_pattern()
            .is_some_and(|p| hit_in_step(p, pitch, tick, snap).is_some());
        let acts = match button {
            Button::Left => !double,
            Button::Right => hit,
            Button::Middle => false,
        };
        let Some(pattern) = self.ui.pattern.filter(|_| acts) else {
            return;
        };
        self.roll_leave_selection();
        self.roll_set_cursor(tick, pitch);
        self.keep_view(|app| match button {
            Button::Right => app.note_delete(),
            _ => app.drum_toggle(pattern),
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pad_labels_fit_the_key_column() {
        for (name, label) in [
            ("Kick", "Kick"),
            ("Crash", "Crash"),
            ("Closed Hi-hat", "C Hat"),
            ("Open Hi-hat", "O Hat"),
            ("Cowbell", "Cowbe"),
            ("low tom", "l Tom"),
            ("\u{592a}\u{9f13}\u{592a}\u{9f13}", "\u{592a}\u{9f13}"),
        ] {
            let got = pad_label(name);
            assert!(got.width() <= usize::from(KEY_WIDTH), "{name}: {got:?}");
            assert_eq!(got, label, "{name}");
        }
    }

    #[test]
    fn the_hit_in_a_step_is_the_latest_that_starts_in_it() {
        let note = |id, start| Note {
            id: NoteId(id),
            start,
            length: 60,
            pitch: 36,
            velocity: 100,
        };
        let pattern = Pattern {
            length: 960,
            notes: vec![note(1, 240), note(2, 300), note(3, 960)],
            ..Pattern::default()
        };
        let at = |tick| hit_in_step(&pattern, 36, tick, 240).map(|n| n.id);
        assert_eq!(at(0), None);
        assert_eq!(at(240), Some(NoteId(2)));
        assert_eq!(at(479), Some(NoteId(2)));
        assert_eq!(at(960), None, "past the pattern end");
        assert_eq!(hit_in_step(&pattern, 38, 240, 240), None);
    }
}
