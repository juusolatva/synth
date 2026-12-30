//! Drag state machine (PLAN.md 6.7, M12b): a gesture opens with a press,
//! follows the pointer with absolute targets, and ends with one undo step, or
//! none when it ends where it began or is cancelled.
//!
//! An edit gesture clones the project at the press and opens a
//! [`project::history::History`] gesture, so everything it pushes merges into
//! one step. Cancel and a net no-op roll the gesture back instead of undoing:
//! no "Undo:" status, no redo entry, and the dirty flag as it was.

use std::collections::BTreeSet;

use project::ids::{NoteId, PatternId, TrackId};
use project::model::{Pattern, Project};
use project::timing::Tick;

use crate::app::App;
use crate::keymap::Mode;
use crate::pointer::{Button, Pointer};
use crate::pointer_arr::{ClipDrag, LoopDrag};
use crate::pointer_auto::PointDrag;
use crate::pointer_inst::{KnobDrag, ParamBarDrag};
use crate::pointer_mixer::{FaderDrag, PanDrag};
use crate::pointer_roll::{NoteDrag, RectDrag};
use crate::spot::Spot;
use crate::view::Screen;

/// What a drag does.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum DragKind {
    /// The fader of a strip follows the pointer row.
    Fader(FaderDrag),
    /// The pan of a strip follows the pointer column.
    Pan(PanDrag),
    /// A clip follows the pointer in time and across tracks.
    ClipMove(ClipDrag),
    /// A clip's end follows the pointer column.
    ClipResize(ClipDrag),
    /// A loop marker follows the pointer column.
    LoopMarker(LoopDrag),
    /// A point of an automation lane follows the pointer in time and value.
    AutoPoint(PointDrag),
    /// A note (or the selection it belongs to) follows the pointer in time
    /// and pitch.
    NoteMove(NoteDrag),
    /// A note's end (or the selection's) follows the pointer column.
    NoteResize(NoteDrag),
    /// A rectangle selection: Visual mode, the cursor follows the pointer.
    Rect(RectDrag),
    /// The value of an Instrument parameter follows the pointer column on its
    /// bar.
    ParamBar(ParamBarDrag),
    /// A level, pan, send level or effect parameter of a channel follows the
    /// pointer column on its bar.
    Knob(KnobDrag),
    /// Test gesture: the tempo follows the pointer column.
    #[cfg(test)]
    Probe,
}

impl DragKind {
    /// Whether the gesture edits the project (and so needs a history gesture
    /// and a snapshot). Only the rectangle selection does not.
    fn edits_project(self) -> bool {
        !matches!(self, Self::Rect(_))
    }

    /// Whether the press itself sets the value under the pointer (a fader
    /// jumps to the row), as opposed to waiting for the first move.
    fn updates_on_press(self) -> bool {
        matches!(
            self,
            Self::Fader(_) | Self::Pan(_) | Self::ParamBar(_) | Self::Knob(_)
        )
    }
}

/// The Arrangement cursor and selected track at the press, restored when the
/// gesture is discarded (a clip drag moves the cursor along with the clip).
#[derive(Debug, Clone, Copy)]
struct CursorAtPress {
    row: usize,
    tick: Tick,
    track: Option<TrackId>,
}

/// The Pattern cursor, selection and mode at the press, restored when the
/// gesture is discarded (a note drag moves the cursor along with the notes,
/// a rectangle select enters Visual).
#[derive(Debug, Clone)]
struct RollAtPress {
    cursor: (Tick, u8),
    anchor: Option<(Tick, u8)>,
    selected: Option<BTreeSet<NoteId>>,
    mode: Mode,
}

/// An open drag.
#[derive(Debug)]
pub(crate) struct DragState {
    pub kind: DragKind,
    /// The press, for the absolute targets of later updates.
    pub press: Pointer,
    /// The pointer left the place of the press: a release is a drag, not a
    /// click.
    pub moved: bool,
    /// The project at the press (edit gestures), to detect a net no-op.
    snapshot: Option<Project>,
    /// The dirty flag at the press, restored when the gesture is discarded.
    dirty_at_press: bool,
    /// The Arrangement cursor at the press (Arrangement drags only).
    cursor_at_press: Option<CursorAtPress>,
    /// The Pattern cursor and selection at the press (Pattern drags only).
    roll_at_press: Option<RollAtPress>,
}

/// The first gesture key; the counter stays below 2^60, the range no
/// coalesce key uses (`coalesce.rs`).
const FIRST_GESTURE_KEY: u64 = 1;
const GESTURE_KEY_LIMIT: u64 = 1 << 60;

impl App {
    /// A press: starts the gesture under the pointer, if there is one, and
    /// applies it at the press position (a press on a fader sets it).
    pub(crate) fn pointer_down(&mut self, pointer: Pointer, button: Button, double: bool) {
        if let Some(kind) = self.press_gesture(pointer, button, double) {
            self.drag_begin(kind, pointer);
            if kind.updates_on_press() {
                self.drag_update(kind, pointer);
            }
        }
    }

    /// The gesture a press starts (clicks that start none act here).
    fn press_gesture(
        &mut self,
        pointer: Pointer,
        button: Button,
        double: bool,
    ) -> Option<DragKind> {
        #[cfg(test)]
        if button == Button::Left && self.ui.viewport.body == crate::CellRect::default() {
            // No frontend reported a body, so no screen has a target: the
            // tests of the drag machinery use their own gesture.
            return Some(DragKind::Probe);
        }
        self.auto_press(pointer);
        match (self.ui.screen, button) {
            (Screen::Pattern, _) => self.roll_press(pointer, button, double),
            (Screen::Arrangement, _) if self.auto_holds(pointer) => {
                self.auto_mouse_press(pointer, button, double)
            }
            (_, Button::Right | Button::Middle) => None,
            (Screen::Mixer, _) => self.mixer_press(pointer),
            (Screen::Arrangement, _) => self.arr_press(pointer),
            (Screen::Instrument, _) => self.inst_press(pointer),
        }
    }

    fn next_gesture_key(&mut self) -> u64 {
        let key = self.ui.next_gesture.max(FIRST_GESTURE_KEY);
        self.ui.next_gesture = if key + 1 >= GESTURE_KEY_LIMIT {
            FIRST_GESTURE_KEY
        } else {
            key + 1
        };
        key
    }

    pub(crate) fn drag_begin(&mut self, kind: DragKind, press: Pointer) {
        debug_assert!(self.ui.drag.is_none(), "a drag is already open");
        let edits = kind.edits_project();
        if edits {
            let key = self.next_gesture_key();
            self.history.begin_gesture(key);
        }
        self.ui.drag = Some(DragState {
            kind,
            press,
            moved: false,
            snapshot: edits.then(|| self.project.clone()),
            dirty_at_press: self.dirty,
            cursor_at_press: self.cursor_at_press(),
            roll_at_press: self.roll_at_press(),
        });
    }

    /// The Arrangement cursor, for a drag that may move it.
    fn cursor_at_press(&self) -> Option<CursorAtPress> {
        let at = CursorAtPress {
            row: self.ui.arr.row,
            tick: self.ui.arr.cursor_tick,
            track: self.ui.track,
        };
        (self.ui.screen == Screen::Arrangement).then_some(at)
    }

    /// The Pattern cursor and selection, for a drag that may move them.
    fn roll_at_press(&self) -> Option<RollAtPress> {
        let roll = &self.ui.roll;
        (self.ui.screen == Screen::Pattern).then(|| RollAtPress {
            cursor: (roll.cursor_tick, roll.cursor_pitch),
            anchor: roll.anchor,
            selected: roll.selected.clone(),
            mode: self.ui.mode,
        })
    }

    /// The pattern as it was at the press of the open edit drag: the
    /// absolute targets of a note drag are computed from it.
    pub(crate) fn drag_snapshot_pattern(&self, id: PatternId) -> Option<&Pattern> {
        let snapshot = self.ui.drag.as_ref()?.snapshot.as_ref()?;
        snapshot.patterns.iter().find(|p| p.id == id)
    }

    /// Stores a drag position for the next frame. Whether the pointer left the
    /// place of the press is noted at once: a later position may replace this
    /// one before it is applied. Until then a pointer finer than a cell drags
    /// nothing, so that a shaky click stays a click.
    pub(crate) fn drag_to(&mut self, pointer: Pointer) {
        let Some(drag) = self.ui.drag.as_mut() else {
            return;
        };
        drag.moved |= Spot::from(pointer).left(drag.press.into());
        if drag.moved || pointer.within.is_none() {
            self.ui.pending_drag = Some(pointer);
        }
    }

    /// Applies the stored drag position, once. Every entry that must see the
    /// drag's latest state calls it first.
    pub(crate) fn apply_pending_drag(&mut self) {
        let Some(pointer) = self.ui.pending_drag.take() else {
            return;
        };
        if let Some(kind) = self.ui.drag.as_ref().map(|d| d.kind) {
            self.drag_update(kind, pointer);
        }
    }

    fn drag_update(&mut self, kind: DragKind, pointer: Pointer) {
        match kind {
            DragKind::Fader(drag) => self.mixer_fader_update(drag, pointer),
            DragKind::Pan(drag) => self.mixer_pan_update(drag, pointer),
            DragKind::ClipMove(drag) => self.clip_move_update(drag, pointer),
            DragKind::ClipResize(drag) => self.clip_resize_update(drag, pointer),
            DragKind::LoopMarker(drag) => self.loop_marker_update(drag, pointer),
            DragKind::AutoPoint(drag) => self.auto_point_update(drag, pointer),
            DragKind::NoteMove(drag) => self.note_move_update(drag, pointer),
            DragKind::NoteResize(drag) => self.note_resize_update(drag, pointer),
            DragKind::Rect(drag) => self.rect_update(drag, pointer),
            DragKind::ParamBar(drag) => self.param_bar_update(drag, pointer),
            DragKind::Knob(drag) => self.knob_update(drag, pointer),
            #[cfg(test)]
            DragKind::Probe => self.probe_update(pointer),
        }
    }

    /// The release: keeps the gesture's step, or discards the gesture when
    /// the project ended as it began.
    pub(crate) fn drag_end(&mut self) {
        let Some(drag) = self.ui.drag.take() else {
            return;
        };
        self.ui.pending_drag = None;
        let unchanged = drag.snapshot.as_ref().is_some_and(|s| *s == self.project);
        if unchanged {
            self.discard_gesture(&drag);
        } else {
            self.history.end_gesture();
        }
        if drag.moved {
            return;
        }
        match drag.kind {
            DragKind::LoopMarker(marker) => self.loop_marker_click(&marker),
            DragKind::NoteMove(note) => self.selection_click(&note),
            _ => {}
        }
    }

    /// Cancels the open drag (Esc, `:mouse off`, an overlay, a resize, a new
    /// press): the project, redo stack and dirty flag are as before the press.
    pub(crate) fn drag_cancel(&mut self) {
        self.ui.pending_drag = None;
        if let Some(drag) = self.ui.drag.take() {
            self.discard_gesture(&drag);
        }
    }

    /// Rolls the gesture back without a trace. It does not go through
    /// `App::undo`: no `leave_visual`, no status, no editor close, and the
    /// redo stack stays.
    fn discard_gesture(&mut self, drag: &DragState) {
        // Before the revalidation, which scrolls to reveal the cursor.
        if let Some(c) = drag.cursor_at_press {
            self.ui.arr.row = c.row;
            self.ui.arr.cursor_tick = c.tick;
            self.ui.track = c.track;
        }
        if let Some(r) = &drag.roll_at_press {
            self.restore_roll(r);
        }
        match self.history.rollback_gesture(&mut self.project) {
            Ok(Some(dirty)) => {
                self.note_change();
                self.revalidate_ui();
                self.translate(&dirty);
            }
            Ok(None) => {}
            Err(e) => self.set_error(format!("Cancel failed: {e}")),
        }
        self.dirty = drag.dirty_at_press;
    }

    fn restore_roll(&mut self, at: &RollAtPress) {
        self.ui.mode = at.mode;
        let roll = &mut self.ui.roll;
        (roll.cursor_tick, roll.cursor_pitch) = at.cursor;
        roll.anchor = at.anchor;
        roll.selected.clone_from(&at.selected);
    }

    /// Whether the view must stay where it is: an open drag works on a map
    /// frozen at the press, and a wheel scroll is pinned until the next key.
    pub(crate) fn scroll_frozen(&self) -> bool {
        self.ui.drag.is_some() || self.ui.view_pinned
    }
}

#[cfg(test)]
impl App {
    /// The test gesture: tempo = 100 + pointer column bpm, only on change.
    fn probe_update(&mut self, pointer: Pointer) {
        let bpm = 100.0 + f32::from(pointer.col);
        if self.project.timing.tempo.first().map(|t| t.bpm) == Some(bpm) {
            return;
        }
        let tempo = vec![project::model::TempoPoint { tick: 0, bpm }];
        self.edit("Probe", project::edit::Edit::SetTempo { tempo }, None);
    }
}
