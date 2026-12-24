//! Quantize: note starts move to the nearest snap line. The pure helpers, and
//! `Q` on the Pattern screen.

use std::cmp::Reverse;
use std::collections::BTreeSet;

use project::edit::Edit;
use project::ids::{NoteId, PatternId};
use project::model::{Note, Pattern};
use project::timing::{Tick, snap_nearest};

use crate::app::App;

/// The line of `grid` nearest to `start` in a pattern of `length` ticks. The
/// pattern's end is its start: patterns loop.
pub(crate) fn snap_start(start: Tick, grid: Tick, length: Tick) -> Tick {
    let snapped = snap_nearest(start, grid);
    if snapped >= length { 0 } else { snapped }
}

/// Makes the notes of each pitch follow one another: of two with the same
/// start the louder stays (the first of equals), and a note ends where the
/// next one starts.
pub(crate) fn resolve_overlaps(notes: &mut Vec<Note>) {
    // Stable, so the first of equals stays first.
    notes.sort_by_key(|n| (n.pitch, n.start, Reverse(n.velocity)));
    notes.dedup_by_key(|n| (n.pitch, n.start));
    for i in 1..notes.len() {
        let (pitch, start) = (notes[i].pitch, notes[i].start);
        let before = &mut notes[i - 1];
        if before.pitch == pitch {
            before.length = before.length.min(start - before.start);
        }
    }
}

/// The edits that turn `old` into what `new` holds of it.
fn changes(pattern: PatternId, old: &[&Note], new: &[Note]) -> Vec<Edit> {
    old.iter()
        .filter_map(|was| match new.iter().find(|n| n.id == was.id) {
            None => Some(Edit::RemoveNote {
                pattern,
                id: was.id,
            }),
            Some(now) => (now != *was).then(|| Edit::SetNote {
                pattern,
                note: now.clone(),
            }),
        })
        .collect()
}

/// What quantizing does to a pattern's notes.
struct Quantized {
    edits: Vec<Edit>,
    moved: usize,
    merged: usize,
}

/// Moves the starts of `notes` (those of `selected`, if given) to the lines of
/// `grid`, then resolves the overlaps of the pitches that moved.
fn quantized(
    pattern: &Pattern,
    notes: &[&Note],
    selected: Option<&BTreeSet<NoteId>>,
    grid: Tick,
) -> Quantized {
    let mut after: Vec<Note> = notes.iter().map(|&n| n.clone()).collect();
    let mut moved = 0;
    let mut pitches = BTreeSet::new();
    let chosen = |n: &&mut Note| selected.is_none_or(|s| s.contains(&n.id));
    for note in after.iter_mut().filter(chosen) {
        let start = snap_start(note.start, grid, pattern.length);
        if start != note.start {
            note.start = start;
            moved += 1;
            pitches.insert(note.pitch);
        }
    }
    // Only the pitches that moved: others are left as they are.
    after.retain(|n| pitches.contains(&n.pitch));
    let before: Vec<&Note> = notes
        .iter()
        .copied()
        .filter(|n| pitches.contains(&n.pitch))
        .collect();
    resolve_overlaps(&mut after);
    Quantized {
        edits: changes(pattern.id, &before, &after),
        moved,
        merged: before.len() - after.len(),
    }
}

impl App {
    /// `Q`: quantizes the selection, or else the whole pattern, to the snap,
    /// as one undo step. Lengths are kept unless notes of a pitch would
    /// overlap.
    pub(crate) fn quantize(&mut self) {
        let selected = self.frozen_selection();
        let grid = self.ui.roll.snap_ticks();
        let map = self.row_map();
        let Some(pattern) = self.edited_pattern() else {
            self.set_error("No pattern to edit");
            return;
        };
        // Notes past the end are silent, and those outside the drum kit are
        // not shown: both stay as they are.
        let shown: Vec<&Note> = pattern
            .notes
            .iter()
            .filter(|n| n.start < pattern.length && map.holds(n))
            .collect();
        let result = quantized(pattern, &shown, selected.as_ref(), grid);
        self.apply_quantized(result);
    }

    /// The ids of the selected notes while selecting.
    fn frozen_selection(&mut self) -> Option<BTreeSet<NoteId>> {
        self.ui.roll.anchor?;
        self.freeze_selection();
        self.ui.roll.selected.clone()
    }

    fn apply_quantized(&mut self, result: Quantized) {
        let Quantized {
            edits,
            moved,
            merged,
        } = result;
        if moved == 0 {
            self.set_status("Already on the grid");
        } else if self.edit("Quantize", Edit::Group(edits), None) {
            let merged = match merged {
                0 => String::new(),
                n => format!(", {n} merged"),
            };
            self.set_status(format!("Quantized {moved} notes{merged}"));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn note((id, start, length): (u64, Tick, Tick), pitch: u8, velocity: u8) -> Note {
        Note {
            id: NoteId(id),
            start,
            length,
            pitch,
            velocity,
        }
    }

    #[test]
    fn a_start_goes_to_the_nearest_line() {
        for (start, grid, to) in [
            (0, 240, 0),
            (119, 240, 0),
            (120, 240, 240),
            (361, 240, 480),
            (170, 320, 320),
            (150, 320, 0),
            (250, 160, 320),
            (39, 80, 0),
            (3719, 240, 3600),
            (3720, 240, 0),
        ] {
            assert_eq!(snap_start(start, grid, 3840), to, "{start} on {grid}");
        }
        // A 7/8 bar of quarters: the last line is short of the end.
        assert_eq!(snap_start(3300, 960, 3360), 2880);
        assert_eq!(snap_start(3350, 960, 3360), 2880);
        assert_eq!(snap_start(1450, 960, 1500), 0);
    }

    #[test]
    fn overlaps_keep_the_louder_note_and_cut_the_earlier_one() {
        let mut notes = vec![
            note((1, 240, 240), 60, 50),
            note((2, 0, 960), 60, 90),
            note((3, 240, 100), 60, 80),
            note((4, 240, 100), 60, 80),
            note((5, 0, 960), 62, 90),
        ];
        resolve_overlaps(&mut notes);
        let got: Vec<(u64, Tick, Tick)> =
            notes.iter().map(|n| (n.id.0, n.start, n.length)).collect();
        assert_eq!(got, [(2, 0, 240), (3, 240, 100), (5, 0, 960)]);
    }
}
