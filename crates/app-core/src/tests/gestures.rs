//! The keyboard parity table of the pointer gestures (M12b, PLAN.md 6.7):
//! one row per gesture with the keys that reach the same state. The match in
//! [`gesture_of`] has no wildcard, so a new drag kind does not compile
//! until it has a row here. The rows are checked against real presses: the
//! drag kind a press opens, the history depth a gesture leaves, and the keys
//! of the row parse as keys.

use super::drum_grid::{cell as step_cell, drum_app};
use super::pointer_arr::{BAR, COL, LOOP_BAR_COLS, arr_app, cell, clip, loop_app, marker_cell};
use super::pointer_arr::{down as arr_down, drag as arr_drag, up as arr_up};
use super::pointer_instrument::{BAR_X, inst_app, list_cell};
use super::pointer_mixer::{Geo, default_app, down as mix_down, drag as mix_drag, up as mix_up};
use super::pointer_roll::{cell as roll_cell, click as roll_click, roll_app};
use crate::drag::DragKind;
use crate::{App, ArrGeom, KeyChord, LoopEnd};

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
    #[cfg(test)]
    Probe,
}

impl Gesture {
    const ALL: [Self; 19] = [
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
            #[cfg(test)]
            Self::Probe => 18,
        }
    }

    /// Whether the gesture only selects (history depth stays as it was).
    fn selects_only(self) -> bool {
        matches!(
            self,
            Self::MixerSelectStrip
                | Self::ArrCursor
                | Self::ArrSelectTrack
                | Self::ArrRulerSeek
                | Self::RollCursor
                | Self::RollRectSelect
                | Self::InstSelectRow
        )
    }

    /// Whether the gesture is a click that edits (one undo step, no drag).
    fn click_edit(self) -> bool {
        matches!(
            self,
            Self::RollAddNote | Self::RollDeleteNote | Self::RollStepToggle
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
    (Gesture::Probe, "(test gesture)"),
];

/// The gesture a drag kind is. No wildcard: see the module docs.
fn gesture_of(kind: &DragKind) -> Gesture {
    match kind {
        DragKind::Fader(_) => Gesture::MixerFader,
        DragKind::Pan(_) => Gesture::MixerPan,
        DragKind::ClipMove(_) => Gesture::ArrClipMove,
        DragKind::ClipResize(_) => Gesture::ArrClipResize,
        DragKind::LoopMarker(_) => Gesture::ArrLoopMarker,
        DragKind::NoteMove(_) => Gesture::RollNoteMove,
        DragKind::NoteResize(_) => Gesture::RollNoteResize,
        DragKind::Rect(_) => Gesture::RollRectSelect,
        DragKind::ParamBar(_) => Gesture::InstParamBar,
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

/// Presses, drags and releases; returns the gesture the press opened (`None`
/// for a click that opens no drag) and the history depth afterwards.
fn perform(gesture: Gesture) -> (Option<Gesture>, usize) {
    if gesture == Gesture::RollStepToggle {
        return perform_step();
    }
    if matches!(gesture, Gesture::InstSelectRow | Gesture::InstParamBar) {
        return perform_inst(gesture);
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
    assert_eq!(selecting.len(), 7);
}

#[test]
fn every_gesture_row_matches_a_real_press_and_its_history_depth() {
    for gesture in Gesture::ALL {
        if gesture == Gesture::Probe {
            continue;
        }
        let (opened, depth) = perform(gesture);
        if gesture == Gesture::InstSelectRow {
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
