//! Pointer input (PLAN.md 6.7, M12b): the crossterm-free event a frontend
//! translates its mouse events into, and [`App::dispatch_pointer`], the one
//! entry beside `dispatch_key`.
//!
//! Positions are absolute 0-based terminal cells. `Moved` events have no kind:
//! a frontend drops them. A drag only stores its latest position
//! (`ui.pending_drag`); the next press, release, wheel, key or `tick` applies
//! it, so a burst of drag events costs one edit and one compile per frame.

use crate::app::App;
use crate::key::{Key, KeyChord, Modifiers};
use crate::keymap::{Mode, Scope};

/// A mouse button. Only [`Button::Left`] and [`Button::Right`] have gestures.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Left,
    Right,
    Middle,
}

/// The direction of a wheel notch.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wheel {
    Up,
    Down,
    Left,
    Right,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerKind {
    Down(Button),
    Drag(Button),
    Up(Button),
    Wheel(Wheel),
}

/// One pointer event. Nothing reads `mods.shift`: terminals keep Shift for
/// their own text selection.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Pointer {
    pub kind: PointerKind,
    /// Absolute 0-based terminal column.
    pub col: u16,
    /// Absolute 0-based terminal row.
    pub row: u16,
    pub mods: Modifiers,
}

/// A second left press on the same cell within this many ms is a double click.
pub(crate) const DOUBLE_CLICK_MS: u64 = 350;

/// The help overlay's `Mouse` group: `(gesture, effect)` rows, in order.
/// Terse: a column is about 17 characters wide at 100 columns. `:mouse off`
/// gives the terminal its text selection back, and with capture off some
/// terminals turn the wheel into arrow keys (README).
pub const MOUSE_HELP: &[(&str, &str)] = &[
    (":mouse on", "capture the mouse"),
    (":mouse off", "select text"),
    ("--no-mouse", "start with it off"),
    ("wheel", "scroll (ctrl-y/e)"),
    ("alt-wheel", "sideways (alt-h/l)"),
    ("ctrl-wheel", "zoom (z/Z)"),
    ("capture off", "wheel: arrows?"),
];

/// Status texts of the mouse switch (exact; tests and README quote them).
pub(crate) const MOUSE_HINT: &str = "Mouse on: :mouse off to select text";
const MOUSE_ON: &str = "Mouse on";
const MOUSE_OFF: &str = "Mouse off";
const MOUSE_OFF_SET: &str =
    "Mouse off: terminal text selection restored (a wheel may act as arrow keys)";

impl App {
    /// Whether the app wants the terminal's mouse capture on. A frontend polls
    /// this once per frame and applies the edge.
    #[must_use]
    pub fn mouse_enabled(&self) -> bool {
        self.ui.mouse
    }

    /// Turns pointer handling on or off without a message (`:mouse` and
    /// [`App::init_mouse`] add the texts). Turning it off cancels a drag.
    pub fn set_mouse(&mut self, on: bool) {
        if !on {
            self.drag_cancel();
        }
        self.ui.mouse = on;
    }

    /// The startup state: `enabled` unless the user passed `--no-mouse`. With
    /// capture on, a hint tells how to get text selection back.
    pub fn init_mouse(&mut self, enabled: bool) {
        self.set_mouse(enabled);
        if enabled {
            self.set_status(MOUSE_HINT);
        }
    }

    /// `:mouse [on|off]`.
    pub(crate) fn mouse_command(&mut self, on: Option<bool>) {
        if let Some(on) = on {
            self.set_mouse(on);
        }
        let text = match (on, self.ui.mouse) {
            (Some(false), _) => MOUSE_OFF_SET,
            (_, true) => MOUSE_ON,
            (_, false) => MOUSE_OFF,
        };
        self.set_status(text);
    }

    /// Whether pointer events act now: capture on, a terminal big enough for
    /// the layout, no overlay and no Command or Text entry.
    fn pointer_active(&self) -> bool {
        self.ui.mouse
            && !self.ui.viewport.too_small
            && !self.ui.overlay_open()
            && matches!(self.ui.mode, Mode::Normal | Mode::Visual)
    }

    /// Whether the open help has the pointer: the only overlay that does.
    fn help_takes_pointer(&self) -> bool {
        self.ui.mouse && !self.ui.viewport.too_small && self.ui.overlay_scope() == Some(Scope::Help)
    }

    /// Handles a pointer event. The open help takes the wheel. Else ignored while [`App::pointer_active`] is false
    /// (an open drag is cancelled then). Drags only store their position; see
    /// the module docs.
    pub fn dispatch_pointer(&mut self, pointer: Pointer) {
        if self.help_takes_pointer() {
            self.drag_cancel();
            self.help_wheel(pointer);
            return;
        }
        if !self.pointer_active() {
            self.drag_cancel();
            return;
        }
        match pointer.kind {
            PointerKind::Drag(_) => {
                self.drag_to(pointer);
                return;
            }
            PointerKind::Wheel(wheel) => self.pointer_wheel(pointer, wheel),
            PointerKind::Down(button) => {
                self.drag_cancel();
                let double = button == Button::Left && self.note_click(pointer);
                self.pointer_down(pointer, button, double);
            }
            PointerKind::Up(_) => {
                self.apply_pending_drag();
                self.drag_end();
            }
        }
        self.flush();
    }

    /// Records a left press and tells whether it completes a double click
    /// (the same cell within [`DOUBLE_CLICK_MS`] of the last press).
    pub(crate) fn note_click(&mut self, pointer: Pointer) -> bool {
        let at = (pointer.col, pointer.row);
        let double = self.ui.last_click.is_some_and(|(col, row, ms)| {
            (col, row) == at && self.now_ms.saturating_sub(ms) <= DOUBLE_CLICK_MS
        });
        self.ui.last_click = (!double).then_some((at.0, at.1, self.now_ms));
        double
    }

    /// Keys during a drag: Esc cancels it and is consumed; any other key
    /// commits it first and then runs normally. Returns whether the key was
    /// consumed.
    pub(crate) fn key_during_drag(&mut self, chord: KeyChord) -> bool {
        if self.ui.drag.is_none() {
            return false;
        }
        if chord == KeyChord::plain(Key::Esc) {
            self.drag_cancel();
            return true;
        }
        self.apply_pending_drag();
        self.drag_end();
        false
    }
}
