//! Undo and redo (PLAN.md 4.4).
//!
//! Time is passed in by the caller (milliseconds on any monotonic clock), so
//! the model has no clock and tests are deterministic.

use std::collections::VecDeque;

use crate::dirty::Dirty;
use crate::edit::{Edit, EditError};
use crate::model::Project;

/// Most undo steps kept; the oldest is dropped beyond this.
pub const HISTORY_LIMIT: usize = 500;
/// Two pushes with the same coalesce key at most this far apart become one step.
pub const COALESCE_WINDOW_MS: u64 = 500;

#[derive(Debug, Clone)]
struct Entry {
    label: String,
    /// What moves this entry off the stack it sits on: the inverse edit on the
    /// undo stack, the redo edit on the redo stack.
    action: Edit,
    /// What would move it back.
    counter: Edit,
    key: Option<u64>,
    time_ms: u64,
}

/// Labelled undo and redo stacks.
#[derive(Debug, Clone, Default)]
pub struct History {
    undo: VecDeque<Entry>,
    redo: Vec<Entry>,
}

/// Concatenates two edits into one group, flattening groups so repeated
/// coalescing does not nest.
fn chain(a: Edit, b: Edit) -> Edit {
    let mut all = Vec::new();
    for e in [a, b] {
        match e {
            Edit::Group(v) => all.extend(v),
            other => all.push(other),
        }
    }
    Edit::Group(all)
}

impl History {
    /// An empty history.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records an applied edit (`forward`) and its `inverse` (from
    /// [`Project::apply`]). Clears redo. If `coalesce` equals the key of the
    /// newest step and it was pushed at most [`COALESCE_WINDOW_MS`] earlier,
    /// the two become one step (so a drag is one undo).
    pub fn push(
        &mut self,
        label: &str,
        forward: Edit,
        inverse: Edit,
        coalesce: Option<u64>,
        now_ms: u64,
    ) {
        self.redo.clear();
        if let (Some(key), Some(top)) = (coalesce, self.undo.back_mut())
            && top.key == Some(key)
            && now_ms.saturating_sub(top.time_ms) <= COALESCE_WINDOW_MS
        {
            // Redo order: old forward then new. Undo order: new inverse then old.
            top.counter = chain(
                std::mem::replace(&mut top.counter, Edit::Group(Vec::new())),
                forward,
            );
            top.action = chain(
                inverse,
                std::mem::replace(&mut top.action, Edit::Group(Vec::new())),
            );
            top.time_ms = now_ms;
            return;
        }
        self.push_undo(Entry {
            label: label.to_string(),
            action: inverse,
            counter: forward,
            key: coalesce,
            time_ms: now_ms,
        });
    }

    fn push_undo(&mut self, entry: Entry) {
        self.undo.push_back(entry);
        while self.undo.len() > HISTORY_LIMIT {
            self.undo.pop_front();
        }
    }

    /// Stops the newest undo step from absorbing later edits: after an undo
    /// or redo a new edit starts its own step, whatever its key.
    fn seal_top(&mut self) {
        if let Some(top) = self.undo.back_mut() {
            top.key = None;
        }
    }

    /// Undoes the newest step. `None` if there is nothing to undo. On an
    /// error the project and the history are unchanged.
    pub fn undo(&mut self, project: &mut Project) -> Option<Result<Dirty, EditError>> {
        let entry = self.undo.pop_back()?;
        match project.apply(entry.action.clone()) {
            Ok((redo, dirty)) => {
                self.redo.push(Entry {
                    label: entry.label,
                    action: redo,
                    counter: entry.action,
                    key: None,
                    time_ms: entry.time_ms,
                });
                self.seal_top();
                Some(Ok(dirty))
            }
            Err(e) => {
                self.undo.push_back(entry);
                Some(Err(e))
            }
        }
    }

    /// Redoes the newest undone step. `None` if there is nothing to redo.
    pub fn redo(&mut self, project: &mut Project) -> Option<Result<Dirty, EditError>> {
        let entry = self.redo.pop()?;
        match project.apply(entry.action.clone()) {
            Ok((undo, dirty)) => {
                self.push_undo(Entry {
                    label: entry.label,
                    action: undo,
                    counter: entry.action,
                    key: None,
                    time_ms: entry.time_ms,
                });
                self.seal_top();
                Some(Ok(dirty))
            }
            Err(e) => {
                self.redo.push(entry);
                Some(Err(e))
            }
        }
    }

    #[must_use]
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    #[must_use]
    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// Label of the step [`History::undo`] would undo.
    #[must_use]
    pub fn undo_label(&self) -> Option<&str> {
        self.undo.back().map(|e| e.label.as_str())
    }

    /// Label of the step [`History::redo`] would redo.
    #[must_use]
    pub fn redo_label(&self) -> Option<&str> {
        self.redo.last().map(|e| e.label.as_str())
    }

    /// Number of undo steps.
    #[must_use]
    pub fn undo_len(&self) -> usize {
        self.undo.len()
    }

    /// Forgets everything (after loading another project).
    pub fn clear(&mut self) {
        self.undo.clear();
        self.redo.clear();
    }
}

impl Project {
    /// Applies `edit` and records it in `history`.
    pub fn edit(
        &mut self,
        history: &mut History,
        label: &str,
        edit: Edit,
        coalesce: Option<u64>,
        now_ms: u64,
    ) -> Result<Dirty, EditError> {
        let (inverse, dirty) = self.apply(edit.clone())?;
        history.push(label, edit, inverse, coalesce, now_ms);
        Ok(dirty)
    }
}
