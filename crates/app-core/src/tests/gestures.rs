//! The keyboard parity table of the pointer gestures (M12b, PLAN.md 6.7):
//! one row per gesture with the keys that reach the same state. The match in
//! [`gesture_of`] has no wildcard, so a new drag kind does not compile
//! until it has a row here. The rows are checked against real presses: the
//! drag kind a press opens, the history depth a gesture leaves, and the keys
//! of the row parse as keys.

use super::drum_grid::{cell as step_cell, drum_app};
use super::pointer_arr::{BAR, COL, LOOP_BAR_COLS, arr_app, cell, clip, loop_app, marker_cell};
use super::pointer_arr::{down as arr_down, drag as arr_drag, up as arr_up};
use super::pointer_auto::{auto_app, graph_cell, name_cell, point_cell};
use super::pointer_channel::{bare_snare, cell_at, editing, part, snare};
use super::pointer_instrument::{BAR_X, inst_app, list_cell};
use super::pointer_mixer::{Geo, default_app, down as mix_down, drag as mix_drag, up as mix_up};
use super::pointer_roll::{cell as roll_cell, click as roll_click, roll_app};
use crate::drag::DragKind;
use crate::pointer_inst::{BarOf, Knob, KnobDrag, ParamBarDrag};
use crate::{
    App, ArrGeom, Button, ChannelRow, InstPage, KeyChord, LoopEnd, Modifiers, Pointer, PointerKind,
    RowPart, Scope, Target, Wheel,
};
use project::ids::synth::ModField;

/// One row of the spec's gesture tables.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Gesture {
    MixerSelectStrip,
    MixerFader,
    MixerPan,
    ArrCursor,
    ArrSelectTrack,
    ArrClipMove,
    ArrClipResize,
    ArrRulerSeek,
    ArrLoopMarker,
    RollCursor,
    RollAddNote,
    RollDeleteNote,
    RollNoteMove,
    RollNoteResize,
    RollRectSelect,
    RollStepToggle,
    InstSelectRow,
    InstParamBar,
    InstPageName,
    InstPadArrow,
    InstChannelRow,
    InstAddRow,
    InstOpenEditor,
    InstRemove,
    InstBypass,
    InstSendTap,
    InstMute,
    InstChoke,
    InstChannelBar,
    InstEditorSelect,
    InstEditorClose,
    InstEditorBar,
    HelpScroll,
    PickerChoose,
    PickerClose,
    PickerScroll,
    AutoCursor,
    AutoSelectLane,
    AutoAddPoint,
    AutoDragPoint,
    AutoDeletePoint,
    ModSelectCell,
    ModOpenPicker,
    ModAmountBar,
    #[cfg(test)]
    Probe,
}

impl Gesture {
    const ALL: [Self; 45] = [
        Self::MixerSelectStrip,
        Self::MixerFader,
        Self::MixerPan,
        Self::ArrCursor,
        Self::ArrSelectTrack,
        Self::ArrClipMove,
        Self::ArrClipResize,
        Self::ArrRulerSeek,
        Self::ArrLoopMarker,
        Self::RollCursor,
        Self::RollAddNote,
        Self::RollDeleteNote,
        Self::RollNoteMove,
        Self::RollNoteResize,
        Self::RollRectSelect,
        Self::RollStepToggle,
        Self::InstSelectRow,
        Self::InstParamBar,
        Self::InstPageName,
        Self::InstPadArrow,
        Self::InstChannelRow,
        Self::InstAddRow,
        Self::InstOpenEditor,
        Self::InstRemove,
        Self::InstBypass,
        Self::InstSendTap,
        Self::InstMute,
        Self::InstChoke,
        Self::InstChannelBar,
        Self::InstEditorSelect,
        Self::InstEditorClose,
        Self::InstEditorBar,
        Self::HelpScroll,
        Self::PickerChoose,
        Self::PickerClose,
        Self::PickerScroll,
        Self::AutoCursor,
        Self::AutoSelectLane,
        Self::AutoAddPoint,
        Self::AutoDragPoint,
        Self::AutoDeletePoint,
        Self::ModSelectCell,
        Self::ModOpenPicker,
        Self::ModAmountBar,
        Self::Probe,
    ];

    /// The position in [`Self::ALL`]. No wildcard: a new variant does not
    /// compile until it has an index, and the test checks `ALL` against it.
    fn index(self) -> usize {
        match self {
            Self::MixerSelectStrip => 0,
            Self::MixerFader => 1,
            Self::MixerPan => 2,
            Self::ArrCursor => 3,
            Self::ArrSelectTrack => 4,
            Self::ArrClipMove => 5,
            Self::ArrClipResize => 6,
            Self::ArrRulerSeek => 7,
            Self::ArrLoopMarker => 8,
            Self::RollCursor => 9,
            Self::RollAddNote => 10,
            Self::RollDeleteNote => 11,
            Self::RollNoteMove => 12,
            Self::RollNoteResize => 13,
            Self::RollRectSelect => 14,
            Self::RollStepToggle => 15,
            Self::InstSelectRow => 16,
            Self::InstParamBar => 17,
            Self::InstPageName => 18,
            Self::InstPadArrow => 19,
            Self::InstChannelRow => 20,
            Self::InstAddRow => 21,
            Self::InstOpenEditor => 22,
            Self::InstRemove => 23,
            Self::InstBypass => 24,
            Self::InstSendTap => 25,
            Self::InstMute => 26,
            Self::InstChoke => 27,
            Self::InstChannelBar => 28,
            Self::InstEditorSelect => 29,
            Self::InstEditorClose => 30,
            Self::InstEditorBar => 31,
            Self::HelpScroll => 32,
            Self::PickerChoose => 33,
            Self::PickerClose => 34,
            Self::PickerScroll => 35,
            Self::AutoCursor => 36,
            Self::AutoSelectLane => 37,
            Self::AutoAddPoint => 38,
            Self::AutoDragPoint => 39,
            Self::AutoDeletePoint => 40,
            Self::ModSelectCell => 41,
            Self::ModOpenPicker => 42,
            Self::ModAmountBar => 43,
            #[cfg(test)]
            Self::Probe => 44,
        }
    }

    /// Whether the gesture only selects (history depth stays as it was).
    fn selects_only(self) -> bool {
        matches!(
            self,
            Self::MixerSelectStrip
                | Self::HelpScroll
                | Self::PickerClose
                | Self::PickerScroll
                | Self::ArrCursor
                | Self::ArrSelectTrack
                | Self::ArrRulerSeek
                | Self::RollCursor
                | Self::RollRectSelect
                | Self::InstSelectRow
                | Self::InstPageName
                | Self::InstPadArrow
                | Self::InstChannelRow
                | Self::InstAddRow
                | Self::InstOpenEditor
                | Self::InstChoke
                | Self::InstEditorSelect
                | Self::InstEditorClose
                | Self::AutoCursor
                | Self::AutoSelectLane
                | Self::ModSelectCell
                | Self::ModOpenPicker
        )
    }

    /// Whether the gesture is a click that edits (one undo step, no drag).
    fn click_edit(self) -> bool {
        matches!(
            self,
            Self::PickerChoose
                | Self::RollAddNote
                | Self::RollDeleteNote
                | Self::RollStepToggle
                | Self::InstRemove
                | Self::InstBypass
                | Self::InstSendTap
                | Self::InstMute
                | Self::AutoAddPoint
                | Self::AutoDeletePoint
        )
    }
}

/// The gesture and the key sequence that reaches the same state.
const GESTURES: &[(Gesture, &str)] = &[
    (Gesture::MixerSelectStrip, "h / l"),
    (Gesture::MixerFader, "j / k"),
    (Gesture::MixerPan, "H / L"),
    (Gesture::ArrCursor, "h j k l"),
    (Gesture::ArrSelectTrack, "j / k"),
    (Gesture::ArrClipMove, "< > K J"),
    (Gesture::ArrClipResize, "+ / -"),
    (Gesture::ArrRulerSeek, "g"),
    (Gesture::ArrLoopMarker, "[ / ]"),
    (Gesture::RollCursor, "h j k l"),
    (Gesture::RollAddNote, "enter"),
    (Gesture::RollDeleteNote, "x"),
    (
        Gesture::RollNoteMove,
        "shift-left shift-right shift-up shift-down",
    ),
    (Gesture::RollNoteResize, "< >"),
    (Gesture::RollRectSelect, "v h j k l"),
    (Gesture::RollStepToggle, "enter"),
    (Gesture::InstSelectRow, "j / k"),
    (Gesture::InstParamBar, "h l H L"),
    (Gesture::InstPageName, "f"),
    (Gesture::InstPadArrow, "K J"),
    (Gesture::InstChannelRow, "j / k"),
    (Gesture::InstAddRow, "i / S / R"),
    (Gesture::InstOpenEditor, "enter / e"),
    (Gesture::InstRemove, "x"),
    (Gesture::InstBypass, "b"),
    (Gesture::InstSendTap, "p"),
    (Gesture::InstMute, "m"),
    (Gesture::InstChoke, "enter"),
    (Gesture::InstChannelBar, "h l H L"),
    (Gesture::InstEditorSelect, "j / k"),
    (Gesture::InstEditorClose, "e / esc"),
    (Gesture::InstEditorBar, "h l H L"),
    (Gesture::HelpScroll, "j / k"),
    (Gesture::PickerChoose, "enter"),
    (Gesture::PickerClose, "esc / q"),
    (Gesture::PickerScroll, "j / k"),
    (Gesture::AutoCursor, "h / l"),
    (Gesture::AutoSelectLane, "{ / }"),
    (Gesture::AutoAddPoint, "n k j"),
    (Gesture::AutoDragPoint, "< > k j"),
    (Gesture::AutoDeletePoint, "x"),
    (Gesture::ModSelectCell, "j / k [ / ]"),
    (Gesture::ModOpenPicker, "enter"),
    (Gesture::ModAmountBar, "h l H L"),
    (Gesture::Probe, "(test gesture)"),
];

/// The row of the help's mouse page that tells of each gesture.
const HELP_ROWS: &[(Gesture, Scope, &str)] = &[
    (Gesture::MixerSelectStrip, Scope::Mixer, "click a name"),
    (Gesture::MixerFader, Scope::Mixer, "drag a fader"),
    (Gesture::MixerPan, Scope::Mixer, "drag the pan"),
    (Gesture::ArrCursor, Scope::Arrangement, "click a lane"),
    (Gesture::ArrSelectTrack, Scope::Arrangement, "click a track"),
    (Gesture::ArrClipMove, Scope::Arrangement, "drag a clip"),
    (Gesture::ArrClipResize, Scope::Arrangement, "drag its end"),
    (Gesture::ArrRulerSeek, Scope::Arrangement, "click the ruler"),
    (
        Gesture::ArrLoopMarker,
        Scope::Arrangement,
        "drag a loop mark",
    ),
    (Gesture::RollCursor, Scope::Pattern, "click"),
    (Gesture::RollAddNote, Scope::Pattern, "double-click"),
    (Gesture::RollDeleteNote, Scope::Pattern, "right-click"),
    (Gesture::RollNoteMove, Scope::Pattern, "drag a note"),
    (Gesture::RollNoteResize, Scope::Pattern, "drag its end"),
    (Gesture::RollRectSelect, Scope::Pattern, "drag empty grid"),
    (Gesture::RollStepToggle, Scope::Pattern, "click a drum step"),
    (Gesture::InstSelectRow, Scope::Instrument, "click a row"),
    (Gesture::InstParamBar, Scope::Instrument, "drag a bar"),
    (
        Gesture::InstPageName,
        Scope::Instrument,
        "click a page name",
    ),
    (Gesture::InstPadArrow, Scope::Instrument, "click < >"),
    (Gesture::InstChannelRow, Scope::Channel, "click a row"),
    (Gesture::InstAddRow, Scope::Channel, "click + add"),
    (Gesture::InstOpenEditor, Scope::Channel, "click it again"),
    (Gesture::InstRemove, Scope::Channel, "click x"),
    (Gesture::InstBypass, Scope::Channel, "click on/bypassed"),
    (Gesture::InstSendTap, Scope::Channel, "click pre/post"),
    (Gesture::InstMute, Scope::Channel, "click it again"),
    (Gesture::InstChoke, Scope::Channel, "click it again"),
    (Gesture::InstChannelBar, Scope::Channel, "drag a bar"),
    (Gesture::InstEditorSelect, Scope::Channel, "editor: click"),
    (Gesture::InstEditorClose, Scope::Channel, "editor: click"),
    (Gesture::InstEditorBar, Scope::Channel, "editor: drag"),
    (Gesture::HelpScroll, Scope::Help, "wheel"),
    (Gesture::PickerChoose, Scope::Picker, "click an item"),
    (Gesture::PickerClose, Scope::Picker, "click outside"),
    (Gesture::PickerScroll, Scope::Picker, "wheel"),
    (Gesture::AutoCursor, Scope::Automation, "click the graph"),
    (Gesture::AutoSelectLane, Scope::Automation, "click a name"),
    (Gesture::AutoAddPoint, Scope::Automation, "double-click"),
    (Gesture::AutoDragPoint, Scope::Automation, "drag a point"),
    (Gesture::AutoDeletePoint, Scope::Automation, "right-click"),
    (Gesture::ModSelectCell, Scope::Matrix, "click a cell"),
    (Gesture::ModOpenPicker, Scope::Matrix, "click it again"),
    (Gesture::ModAmountBar, Scope::Matrix, "drag a bar"),
];

#[test]
fn every_gesture_is_on_the_mouse_page_of_the_help() {
    let mut app = App::new();
    super::press(&mut app, "?");
    super::press(&mut app, "shift-tab");
    let view = app.view().help.expect("the help is open");
    assert_eq!(view.page, "mouse");
    for gesture in Gesture::ALL {
        if gesture == Gesture::Probe {
            continue;
        }
        let row = HELP_ROWS.iter().find(|(g, ..)| *g == gesture);
        let &(_, scope, chords) = row.unwrap_or_else(|| panic!("{gesture:?} has no help row"));
        let listed = view
            .groups
            .iter()
            .filter(|group| group.scope == scope)
            .any(|group| group.entries.iter().any(|e| e.chords == chords));
        assert!(listed, "{gesture:?}: no {chords:?} under {scope:?}");
    }
    // The wheel's gestures are no `Gesture`: they are no click or drag.
    for chords in ["wheel", "alt-wheel", "ctrl-wheel"] {
        let listed = view
            .groups
            .iter()
            .filter(|group| group.scope == Scope::Mouse)
            .any(|group| group.entries.iter().any(|e| e.chords == chords));
        assert!(listed, "no {chords:?} under the mouse");
    }
}

/// The gesture a drag kind is. No wildcard: see the module docs.
fn gesture_of(kind: &DragKind) -> Gesture {
    match kind {
        DragKind::Fader(_) => Gesture::MixerFader,
        DragKind::Pan(_) => Gesture::MixerPan,
        DragKind::ClipMove(_) => Gesture::ArrClipMove,
        DragKind::ClipResize(_) => Gesture::ArrClipResize,
        DragKind::LoopMarker(_) => Gesture::ArrLoopMarker,
        DragKind::AutoPoint(_) => Gesture::AutoDragPoint,
        DragKind::NoteMove(_) => Gesture::RollNoteMove,
        DragKind::NoteResize(_) => Gesture::RollNoteResize,
        DragKind::Rect(_) => Gesture::RollRectSelect,
        DragKind::ParamBar(ParamBarDrag {
            of: BarOf::Amount(_),
            ..
        }) => Gesture::ModAmountBar,
        DragKind::ParamBar(_) => Gesture::InstParamBar,
        DragKind::Knob(KnobDrag {
            knob: Knob::Param { .. },
            ..
        }) => Gesture::InstEditorBar,
        DragKind::Knob(_) => Gesture::InstChannelBar,
        DragKind::Probe => Gesture::Probe,
    }
}

/// A pointer helper of the Arrangement or Mixer tests.
type Mouse = fn(&mut App, (u16, u16));

/// An app with the gesture's target on screen, the cell to press and the
/// cells to drag through.
type Setup = (App, (u16, u16), Vec<(u16, u16)>);

fn arr_setup(gesture: Gesture) -> Setup {
    let mut app = arr_app(vec![clip(1, 0, 2 * BAR)], 1);
    let (press, via) = match gesture {
        Gesture::ArrCursor => (cell(&app, 0, 2 * BAR), vec![]),
        Gesture::ArrSelectTrack => {
            let h = ArrGeom::new(app.ui.viewport.body).header(1);
            ((h.x + 1, h.y), vec![])
        }
        Gesture::ArrRulerSeek => (super::pointer_arr::ruler_cell(&app, BAR), vec![]),
        Gesture::ArrClipMove => {
            let from = cell(&app, 0, 100);
            (from, vec![(from.0 + 32, from.1)])
        }
        Gesture::ArrClipResize => {
            let end = cell(&app, 0, 2 * BAR - COL);
            (end, vec![(end.0 - 32, end.1)])
        }
        Gesture::ArrLoopMarker => {
            app = loop_app(BAR, 3 * BAR);
            let start = marker_cell(&app, LoopEnd::Start);
            (start, vec![(start.0 + LOOP_BAR_COLS, start.1)])
        }
        other => unreachable!("{other:?} is not an Arrangement gesture"),
    };
    (app, press, via)
}

fn mixer_setup(gesture: Gesture) -> Setup {
    let app = default_app();
    let geo = Geo::of(&app);
    let (press, via) = match gesture {
        Gesture::MixerSelectStrip => (geo.name(None), vec![]),
        Gesture::MixerFader => (geo.fader(Some(0), 2), vec![geo.fader(Some(0), 6)]),
        Gesture::MixerPan => (geo.pan(Some(0), 3), vec![geo.pan(Some(0), 6)]),
        other => unreachable!("{other:?} is not a Mixer gesture"),
    };
    (app, press, via)
}

/// The Pattern's gestures: a press (a double click, a right click or a drag
/// where the gesture needs one); returns the drag the first press opened and
/// the history depth afterwards.
fn perform_roll(gesture: Gesture) -> (Option<Gesture>, usize) {
    let mut app = roll_app(vec![crate::tests::note(1, 480, 480, 60)]);
    let (tick, pitch) = match gesture {
        Gesture::RollDeleteNote | Gesture::RollNoteMove => (480, 60),
        Gesture::RollNoteResize => (840, 60),
        _ => (1_920, 64),
    };
    let at = roll_cell(&app, tick, pitch);
    let mut opened = None;
    match gesture {
        Gesture::RollCursor | Gesture::RollAddNote => {
            roll_click(&mut app, crate::Button::Left, at);
            if gesture == Gesture::RollAddNote {
                roll_click(&mut app, crate::Button::Left, at);
            }
        }
        Gesture::RollNoteMove | Gesture::RollNoteResize | Gesture::RollRectSelect => {
            super::pointer_arr::down(&mut app, at);
            opened = app.ui.drag.as_ref().map(|d| gesture_of(&d.kind));
            super::pointer_arr::drag(&mut app, (at.0 + 4, at.1));
            super::pointer_arr::up(&mut app, (at.0 + 4, at.1));
        }
        _ => roll_click(&mut app, crate::Button::Right, at),
    }
    (opened, app.history.undo_len())
}

/// The drum grid's gesture: one click on an empty step.
fn perform_step() -> (Option<Gesture>, usize) {
    let mut app = drum_app(vec![]);
    let at = step_cell(&app, 1_920, 38);
    super::pointer_arr::down(&mut app, at);
    let opened = app.ui.drag.as_ref().map(|d| gesture_of(&d.kind));
    super::pointer_arr::up(&mut app, at);
    (opened, app.history.undo_len())
}

/// The Instrument's gestures: a click on a row's name or a press and drag
/// on a bar; returns the drag the press opened and the history depth.
fn perform_inst(gesture: Gesture) -> (Option<Gesture>, usize) {
    let mut app = inst_app();
    let (row, dx) = match gesture {
        Gesture::InstSelectRow => (1, 2),
        _ => (1, BAR_X + 2),
    };
    let at = list_cell(&app, row, dx);
    let to = list_cell(&app, row, BAR_X + 6);
    super::pointer_arr::down(&mut app, at);
    let opened = app.ui.drag.as_ref().map(|d| gesture_of(&d.kind));
    super::pointer_arr::drag(&mut app, to);
    super::pointer_arr::up(&mut app, to);
    (opened, app.history.undo_len())
}

/// The Channel page's gestures and the chrome around it: where to press, on
/// which app, and what is selected first.
fn channel_setup(gesture: Gesture) -> (App, Target) {
    let insert = |p| part(ChannelRow::Insert(0), p);
    match gesture {
        Gesture::InstPageName => (
            snare(),
            Target::PageName {
                page: InstPage::Sound,
            },
        ),
        Gesture::InstPadArrow => (snare(), Target::PadArrow { next: true }),
        Gesture::InstChannelRow => (snare(), part(ChannelRow::Pan, RowPart::Body)),
        Gesture::InstAddRow => (bare_snare(), part(ChannelRow::AddInsert, RowPart::Body)),
        Gesture::InstOpenEditor => {
            let mut app = snare();
            // Selected, so that the press is the second click.
            app.ui.instrument.channel.row = ChannelRow::Insert(0);
            (app, insert(RowPart::Body))
        }
        Gesture::InstRemove => (snare(), insert(RowPart::Remove)),
        Gesture::InstBypass => (snare(), insert(RowPart::Bypass)),
        Gesture::InstSendTap => (snare(), part(ChannelRow::Send(0), RowPart::Tap)),
        Gesture::InstMute => {
            let mut app = snare();
            app.ui.instrument.channel.row = ChannelRow::Mute;
            (app, part(ChannelRow::Mute, RowPart::Body))
        }
        Gesture::InstChoke => {
            let mut app = snare();
            app.ui.instrument.channel.row = ChannelRow::Choke;
            (app, part(ChannelRow::Choke, RowPart::Body))
        }
        Gesture::InstChannelBar => (snare(), part(ChannelRow::Level, RowPart::Bar(1))),
        Gesture::InstEditorSelect => (editing(), Target::EditorRow { index: 1 }),
        Gesture::InstEditorClose => (editing(), Target::EditorClose),
        Gesture::InstEditorBar => (editing(), Target::EditorBar { index: 0, cell: 1 }),
        other => unreachable!("{other:?} is not a Channel page gesture"),
    }
}

/// A press on the target, dragged two cells on when it opens a drag.
fn perform_channel(gesture: Gesture) -> (Option<Gesture>, usize) {
    let (mut app, target) = channel_setup(gesture);
    let at = cell_at(&app, target);
    super::pointer_arr::down(&mut app, at);
    let opened = app.ui.drag.as_ref().map(|d| gesture_of(&d.kind));
    let to = (at.0 + u16::from(opened.is_some()) * 2, at.1);
    super::pointer_arr::drag(&mut app, to);
    super::pointer_arr::up(&mut app, to);
    (opened, app.history.undo_len())
}

/// The help's gesture: a wheel notch scrolls the open page as far as three
/// presses of its row's key do.
fn perform_help() -> (Option<Gesture>, usize) {
    let open = || {
        let mut app = default_app();
        app.set_viewport(crate::Viewport {
            help_rows: 5,
            ..app.ui.viewport
        });
        super::press(&mut app, "?");
        app
    };
    let (mut wheeled, mut keyed) = (open(), open());
    wheeled.dispatch_pointer(Pointer {
        kind: PointerKind::Wheel(Wheel::Down),
        col: 10,
        row: 10,
        mods: Modifiers {
            ctrl: false,
            alt: false,
            shift: false,
        },
        within: None,
    });
    for _ in 0..3 {
        super::press(&mut keyed, "j");
    }
    assert_eq!(wheeled.view().help, keyed.view().help);
    assert_eq!(wheeled.view().help.map(|h| h.first), Some(3));
    (None, wheeled.history.undo_len())
}

/// A pointer event over the effect list, `row` rows below its first item.
fn perform_picker(kind: PointerKind, row: i16) -> (Option<Gesture>, usize) {
    let mut app = super::pointer_picker::effect_list();
    let before = app.history.undo_len();
    super::pointer_picker::at_row(&mut app, kind, row);
    (None, app.history.undo_len() - before)
}

/// The automation panel's gestures: a click, a double click, a right click or
/// a drag; returns the drag the press opened and the history depth.
fn perform_auto(gesture: Gesture) -> (Option<Gesture>, usize) {
    let mut app = auto_app((100, 30));
    let at = match gesture {
        Gesture::AutoSelectLane => name_cell(&app, 1),
        Gesture::AutoDragPoint | Gesture::AutoDeletePoint => point_cell(&app, 1),
        _ => graph_cell(&app, 3 * BAR / 4, 1),
    };
    let button = if gesture == Gesture::AutoDeletePoint {
        Button::Right
    } else {
        Button::Left
    };
    super::pointer_arr::mouse(&mut app, PointerKind::Down(button), at);
    let opened = app.ui.drag.as_ref().map(|d| gesture_of(&d.kind));
    if gesture == Gesture::AutoDragPoint {
        arr_drag(&mut app, (at.0 + 8, at.1));
    }
    super::pointer_arr::mouse(&mut app, PointerKind::Up(button), at);
    if gesture == Gesture::AutoAddPoint {
        roll_click(&mut app, button, at);
    }
    (opened, app.history.undo_len())
}

/// The Mod page's gestures, on the first slot; returns the drag the press
/// opened and the history depth.
fn perform_mod(gesture: Gesture) -> (Option<Gesture>, usize) {
    let mut app = super::pointer_matrix::mod_app();
    let at = match gesture {
        Gesture::ModAmountBar => super::pointer_matrix::bar_cell(&app, 0, 6),
        _ => super::pointer_matrix::name_cell(&app, 0, ModField::To),
    };
    if gesture == Gesture::ModOpenPicker {
        super::pointer_matrix::click(&mut app, at);
    }
    super::pointer_arr::down(&mut app, at);
    let opened = app.ui.drag.as_ref().map(|d| gesture_of(&d.kind));
    super::pointer_arr::up(&mut app, at);
    assert_eq!(app.ui.picker.is_some(), gesture == Gesture::ModOpenPicker);
    (opened, app.history.undo_len())
}

/// Presses, drags and releases; returns the gesture the press opened (`None`
/// for a click that opens no drag) and the history depth afterwards.
fn perform(gesture: Gesture) -> (Option<Gesture>, usize) {
    match gesture {
        Gesture::HelpScroll => return perform_help(),
        Gesture::PickerChoose => return perform_picker(PointerKind::Down(Button::Left), 2),
        Gesture::PickerClose => return perform_picker(PointerKind::Down(Button::Left), -5),
        Gesture::PickerScroll => return perform_picker(PointerKind::Wheel(Wheel::Down), 0),
        Gesture::RollStepToggle => return perform_step(),
        Gesture::ModSelectCell | Gesture::ModOpenPicker | Gesture::ModAmountBar => {
            return perform_mod(gesture);
        }
        _ => {}
    }
    if gesture.index() >= Gesture::AutoCursor.index() {
        return perform_auto(gesture);
    }
    if matches!(gesture, Gesture::InstSelectRow | Gesture::InstParamBar) {
        return perform_inst(gesture);
    }
    if gesture.index() > Gesture::InstParamBar.index() {
        return perform_channel(gesture);
    }
    if matches!(
        gesture,
        Gesture::RollCursor
            | Gesture::RollAddNote
            | Gesture::RollDeleteNote
            | Gesture::RollNoteMove
            | Gesture::RollNoteResize
            | Gesture::RollRectSelect
    ) {
        return perform_roll(gesture);
    }
    perform_drag(gesture)
}

/// The Arrangement's and the Mixer's gestures: a press, a drag where the
/// gesture has one and the release.
fn perform_drag(gesture: Gesture) -> (Option<Gesture>, usize) {
    let (mut app, press, via) = if matches!(
        gesture,
        Gesture::MixerSelectStrip | Gesture::MixerFader | Gesture::MixerPan
    ) {
        mixer_setup(gesture)
    } else {
        arr_setup(gesture)
    };
    let mixer = app.ui.screen == crate::Screen::Mixer;
    let (down, drag, up): (Mouse, Mouse, Mouse) = if mixer {
        (mix_down, mix_drag, mix_up)
    } else {
        (arr_down, arr_drag, arr_up)
    };
    down(&mut app, press);
    let opened = app.ui.drag.as_ref().map(|d| gesture_of(&d.kind));
    for at in &via {
        drag(&mut app, *at);
    }
    up(&mut app, via.last().copied().unwrap_or(press));
    (opened, app.history.undo_len())
}

#[test]
fn gestures_table_exhaustive() {
    for (i, gesture) in Gesture::ALL.iter().enumerate() {
        assert_eq!(gesture.index(), i, "{gesture:?} sits at its index in ALL");
        let rows: Vec<_> = GESTURES.iter().filter(|(g, _)| g == gesture).collect();
        assert_eq!(rows.len(), 1, "{gesture:?} has exactly one row");
        assert!(!rows[0].1.is_empty());
    }
    assert_eq!(GESTURES.len(), Gesture::ALL.len());
    let selecting: Vec<_> = Gesture::ALL.iter().filter(|g| g.selects_only()).collect();
    assert_eq!(selecting.len(), 22);
}

#[test]
fn every_gesture_row_matches_a_real_press_and_its_history_depth() {
    for gesture in Gesture::ALL {
        if gesture == Gesture::Probe {
            continue;
        }
        let (opened, depth) = perform(gesture);
        // The Instrument's selecting gestures open no drag at all.
        if gesture.selects_only() && gesture.index() >= Gesture::InstSelectRow.index() {
            assert_eq!((opened, depth), (None, 0), "{gesture:?} is a click");
        } else if gesture == Gesture::RollRectSelect {
            assert_eq!(opened, Some(gesture), "{gesture:?} opens its own drag");
            assert_eq!(depth, 0, "{gesture:?} leaves no undo step");
        } else if gesture.selects_only() {
            assert_eq!(depth, 0, "{gesture:?} leaves no undo step");
        } else if gesture.click_edit() {
            assert_eq!(depth, 1, "{gesture:?} is one undo step");
        } else {
            assert_eq!(opened, Some(gesture), "{gesture:?} opens its own drag");
            assert_eq!(depth, 1, "{gesture:?} is one undo step");
        }
    }
}

#[test]
fn every_key_of_a_gesture_row_is_a_key() {
    for (gesture, keys) in GESTURES {
        if *gesture == Gesture::Probe {
            continue;
        }
        for key in keys.split_whitespace().filter(|k| *k != "/") {
            assert!(key.parse::<KeyChord>().is_ok(), "{gesture:?}: {key:?}");
        }
    }
}
