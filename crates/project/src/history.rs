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
/// Coalesce keys from this one up (both top bits set) merge however long
/// apart they are pushed: the caller decides what one step is.
pub const UNTIMED_KEYS: u64 = 0b11 << 62;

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

impl Entry {
    /// Whether a push with `key` at `now_ms` becomes part of this step.
    fn takes(&self, key: Option<u64>, now_ms: u64) -> bool {
        key.is_some_and(|key| {
            let in_time = now_ms.saturating_sub(self.time_ms) <= COALESCE_WINDOW_MS;
            self.key == Some(key) && (key >= UNTIMED_KEYS || in_time)
        })
    }
}

/// An open gesture (a pointer drag): every edit pushed while it is open
/// merges into one step, whatever its key and time.
#[derive(Debug, Clone)]
struct Gesture {
    key: u64,
    /// The gesture's step exists (the first push happened).
    pushed: bool,
    /// The redo stack, set aside by the first push so a rollback restores it.
    saved_redo: Vec<Entry>,
}

/// Labelled undo and redo stacks.
#[derive(Debug, Clone, Default)]
pub struct History {
    undo: VecDeque<Entry>,
    redo: Vec<Entry>,
    gesture: Option<Gesture>,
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

/// Whether `forward` sets the lane that the last edit of `counter` set. It
/// replaces that one whole, so a long drag does not keep a lane per step.
fn replaces_lane(counter: &Edit, forward: &Edit) -> bool {
    let last = match counter {
        Edit::Group(edits) => edits.last(),
        edit => Some(edit),
    };
    let (
        Some(Edit::SetLane { track, target, .. }),
        Edit::SetLane {
            track: new_track,
            target: new_target,
            ..
        },
    ) = (last, forward)
    else {
        return false;
    };
    (track, target) == (new_track, new_target)
}

/// Puts `forward` in the place of the last edit of `counter`.
fn replace_last(counter: &mut Edit, forward: Edit) {
    match counter {
        Edit::Group(edits) => {
            if let Some(last) = edits.last_mut() {
                *last = forward;
            }
        }
        edit => *edit = forward,
    }
}

/// Appends `forward` and `inverse` to the step `top` (redo order: old forward
/// then new; undo order: new inverse then old).
fn merge_into(top: &mut Entry, forward: Edit, inverse: Edit, now_ms: u64) {
    top.time_ms = now_ms;
    if replaces_lane(&top.counter, &forward) {
        // The older inverse already restores the lane from before both.
        replace_last(&mut top.counter, forward);
        return;
    }
    top.counter = chain(
        std::mem::replace(&mut top.counter, Edit::Group(Vec::new())),
        forward,
    );
    top.action = chain(
        inverse,
        std::mem::replace(&mut top.action, Edit::Group(Vec::new())),
    );
}

impl History {
    /// An empty history.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Records an applied edit (`forward`) and its `inverse` (from
    /// [`Project::apply`]). Clears redo. If `coalesce` equals the key of the
    /// newest step and it was pushed at most [`COALESCE_WINDOW_MS`] earlier
    /// (at any time for a key of [`UNTIMED_KEYS`]), the two become one step
    /// (so a drag is one undo).
    pub fn push(
        &mut self,
        label: &str,
        forward: Edit,
        inverse: Edit,
        coalesce: Option<u64>,
        now_ms: u64,
    ) {
        let entry = Entry {
            label: label.to_string(),
            action: inverse,
            counter: forward,
            key: coalesce,
            time_ms: now_ms,
        };
        if self.push_in_gesture(&entry) {
            return;
        }
        let Entry {
            action: inverse,
            counter: forward,
            ..
        } = entry;
        self.redo.clear();
        if let Some(top) = self.undo.back_mut()
            && top.takes(coalesce, now_ms)
        {
            merge_into(top, forward, inverse, now_ms);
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

    /// The push of an open gesture. The first one seals the newest step (so
    /// nothing older can merge with it), sets the redo stack aside and starts
    /// the gesture's step; later ones merge into it. `false` when no gesture
    /// is open (or its step is not the newest, which only a caller that
    /// undoes mid-gesture could cause): the push then goes the normal way.
    fn push_in_gesture(&mut self, entry: &Entry) -> bool {
        let Some(gesture) = &mut self.gesture else {
            return false;
        };
        let key = gesture.key;
        if gesture.pushed {
            let Some(top) = self.undo.back_mut().filter(|t| t.key == Some(key)) else {
                return false;
            };
            merge_into(
                top,
                entry.counter.clone(),
                entry.action.clone(),
                entry.time_ms,
            );
            return true;
        }
        gesture.pushed = true;
        gesture.saved_redo = std::mem::take(&mut self.redo);
        self.seal_top();
        // No eviction yet: a rollback could not bring the oldest step back.
        // `end_gesture` trims the stack.
        self.undo.push_back(Entry {
            key: Some(key),
            ..entry.clone()
        });
        true
    }

    /// Opens a gesture: until [`History::end_gesture`] or
    /// [`History::rollback_gesture`], every push merges into one undo step
    /// with the first push's label, whatever its key and time. `key` must be
    /// unique to the gesture (the app counts them from 1 below 2^60, a range no
    /// coalesce key uses). Nothing changes until the first push, so a press
    /// without movement splits no earlier step and clears no redo.
    pub fn begin_gesture(&mut self, key: u64) {
        debug_assert!(self.gesture.is_none(), "a gesture is already open");
        self.gesture = Some(Gesture {
            key,
            pushed: false,
            saved_redo: Vec::new(),
        });
    }

    /// Closes the gesture and keeps its step, sealed against later merges.
    pub fn end_gesture(&mut self) {
        if self.gesture.take().is_some_and(|g| g.pushed) {
            self.seal_top();
            self.trim_undo();
        }
    }

    /// Whether a gesture is open.
    #[must_use]
    pub fn gesture_open(&self) -> bool {
        self.gesture.is_some()
    }

    /// Closes the gesture and undoes what it pushed without a trace: the step
    /// is dropped (not moved to redo) and the redo stack set aside by the
    /// first push comes back. With no push, only the gesture closes. Returns
    /// what the undone edits dirtied, if anything was undone. On an error the
    /// project is unchanged and the step stays as an ordinary one.
    pub fn rollback_gesture(&mut self, project: &mut Project) -> Result<Option<Dirty>, EditError> {
        let Some(gesture) = self.gesture.take() else {
            return Ok(None);
        };
        if !gesture.pushed {
            return Ok(None);
        }
        let Some(entry) = self.undo.pop_back() else {
            return Ok(None);
        };
        match project.apply(entry.action.clone()) {
            Ok((_, dirty)) => {
                self.redo = gesture.saved_redo;
                Ok(Some(dirty))
            }
            Err(e) => {
                self.undo.push_back(entry);
                self.seal_top();
                Err(e)
            }
        }
    }

    fn push_undo(&mut self, entry: Entry) {
        self.undo.push_back(entry);
        self.trim_undo();
    }

    fn trim_undo(&mut self) {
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
        self.gesture = None;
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
