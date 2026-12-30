//! Pointer input (PLAN.md 6.7, M12b): the crossterm-free event a frontend
//! translates its mouse events into, and [`App::dispatch_pointer`], the one
//! entry beside `dispatch_key`.
//!
//! Positions are absolute 0-based cells; a window also says where in the cell
//! (`spot.rs`). `Moved` events have no kind:
//! a frontend drops them. A drag only stores its latest position
//! (`ui.pending_drag`); the next press, release, wheel, key or `tick` applies
//! it, so a burst of drag events costs one edit and one compile per frame.

use crate::app::App;
use crate::key::{Key, KeyChord, Modifiers};
use crate::keymap::{Mode, Scope};
use crate::spot::{Spot, Within};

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
    /// Where in the cell, if the frontend can tell; a terminal cannot.
    pub within: Option<Within>,
}

/// A second left press at the same place within this many ms is a double click.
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

/// The clicks and drags of each screen, for the help's mouse page: it has the
/// width for them, "here" does not.
pub(crate) const GESTURE_HELP: [(Scope, &[(&str, &str)]); 9] = [
    (
        Scope::Pattern,
        &[
            ("click", "put the cursor there; leaves Visual"),
            ("double-click", "add a note (enter)"),
            ("right-click", "delete the note (x)"),
            ("drag a note", "move it, in Visual the whole selection"),
            ("drag its end", "resize it (< >)"),
            ("drag empty grid", "select a rectangle (v)"),
            ("click a drum step", "toggle the hit; right-click deletes"),
        ],
    ),
    (
        Scope::Arrangement,
        &[
            ("click a lane", "put the cursor there, on that track"),
            ("click a track", "select it, by its name at the left"),
            ("click the ruler", "go there (g)"),
            ("drag a clip", "move it, also to another track"),
            ("drag its end", "resize it (+ -)"),
            ("drag a loop mark", "set that loop edge ([ ])"),
        ],
    ),
    (
        Scope::Automation,
        &[
            ("click the graph", "cursor there (h l)"),
            ("double-click", "add a point (n)"),
            ("drag a point", "move and set it"),
            ("right-click", "delete a point (x)"),
            ("click a name", "that lane ({ })"),
        ],
    ),
    (
        Scope::Instrument,
        &[
            ("click a row", "select it (j k)"),
            ("drag a bar", "set the value (h l H L)"),
            ("click a page name", "Sound, Mod or Channel (m f)"),
            ("click < >", "drum track: previous / next pad"),
        ],
    ),
    (
        Scope::Matrix,
        &[
            ("click a cell", "select it (j k [ ])"),
            ("click it again", "selected name: choose (enter)"),
            ("drag a bar", "set the amount (h l H L)"),
        ],
    ),
    (
        Scope::Channel,
        &[
            ("click a row", "select it"),
            ("click + add", "add an effect or a send (i S)"),
            ("click it again", "effect: edit, mute: toggle, choke: type"),
            ("click x", "remove the effect or send"),
            ("click on/bypassed", "bypass the effect (b)"),
            ("click pre/post", "change the send's tap (p)"),
            ("drag a bar", "set the level, pan or send"),
            ("editor: click", "select a row; state: bypass; [x]: close"),
            ("editor: drag", "set the value on a bar"),
        ],
    ),
    (
        Scope::Mixer,
        &[
            ("click a name", "select the strip (h l)"),
            ("drag a fader", "set the level (j k)"),
            ("drag the pan", "set the pan (H L)"),
        ],
    ),
    (
        Scope::Picker,
        &[
            ("click an item", "choose it (enter)"),
            ("click outside", "close the list (esc)"),
            ("wheel", "move the selection (j k)"),
        ],
    ),
    (Scope::Help, &[("wheel", "scroll the page (j k)")]),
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
            (Some(false), _) if !self.ui.in_window => MOUSE_OFF_SET,
            (_, true) => MOUSE_ON,
            (_, false) => MOUSE_OFF,
        };
        self.set_status(text);
    }

    /// Whether pointer events act now: capture on, a terminal big enough for
    /// the layout, no overlay and no Command or Text entry.
    pub(crate) fn pointer_active(&self) -> bool {
        self.ui.mouse
            && !self.ui.viewport.too_small
            && !self.ui.overlay_open()
            && matches!(self.ui.mode, Mode::Normal | Mode::Visual)
    }

    /// Handles a pointer event. An open picker or help takes it; otherwise it
    /// is ignored while [`App::pointer_active`] is false. All of these cancel
    /// an open drag. Drags only store their position; see the module docs.
    pub fn dispatch_pointer(&mut self, pointer: Pointer) {
        if !self.pointer_active() {
            self.drag_cancel();
            self.overlay_pointer(pointer);
            return;
        }
        match pointer.kind {
            PointerKind::Drag(_) => {
                self.drag_to(pointer);
                return;
            }
            PointerKind::Wheel(wheel) => self.pointer_wheel(pointer, wheel),
            PointerKind::Down(button) => self.screen_press(pointer, button),
            PointerKind::Up(_) => {
                self.apply_pending_drag();
                self.drag_end();
            }
        }
        self.flush();
    }

    /// A pointer event while the screen does not take it. The question about
    /// unsaved changes takes only keys.
    fn overlay_pointer(&mut self, pointer: Pointer) {
        if !self.ui.mouse || self.ui.viewport.too_small {
            return;
        }
        match self.ui.overlay_scope() {
            Some(Scope::Picker) => self.picker_pointer(pointer),
            Some(Scope::Help) => self.help_wheel(pointer),
            _ => {}
        }
    }

    /// A press on the screen. A stray second press of a double click does
    /// nothing.
    fn screen_press(&mut self, pointer: Pointer, button: Button) {
        self.drag_cancel();
        let double = match button {
            Button::Left => self.left_press(pointer),
            _ => Some(false),
        };
        if let Some(double) = double {
            self.pointer_down(pointer, button, double);
            self.ui.click_switched = self.ui.picker.is_some();
        }
    }

    /// Records a left press and tells whether it completes a double click
    /// (the same place within [`DOUBLE_CLICK_MS`] of the last press).
    pub(crate) fn note_click(&mut self, pointer: Pointer) -> bool {
        let at = Spot::from(pointer);
        let double = self.ui.last_click.is_some_and(|(last, ms)| {
            !at.left(last) && self.now_ms.saturating_sub(ms) <= DOUBLE_CLICK_MS
        });
        self.ui.last_click = (!double).then_some((at, self.now_ms));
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
