//! The Mixer screen's actions: their TOML names and help texts, in
//! declaration order (the second slice of the action table, after
//! `action::TABLE`). Several act on the area that has the focus (Level,
//! Inserts or Sends); the help text names each.

use crate::action::{Action, Row};

/// `(action, TOML name, description for the help overlay)`.
pub(crate) const MIXER_TABLE: [Row; 39] = [
    (Action::MixerStripPrev, "mixer.strip_prev", "Previous strip"),
    (Action::MixerStripNext, "mixer.strip_next", "Next strip"),
    (
        Action::MixerAreaNext,
        "mixer.area_next",
        "Focus: level, inserts, sends",
    ),
    (
        Action::MixerAreaPrev,
        "mixer.area_prev",
        "Focus: back one area",
    ),
    (
        Action::MixerDown,
        "mixer.down",
        "Fader -1 dB / next insert / next send",
    ),
    (
        Action::MixerUp,
        "mixer.up",
        "Fader +1 dB / previous insert / previous send",
    ),
    (Action::MixerFineDown, "mixer.fine_down", "Fader -0.1 dB"),
    (Action::MixerFineUp, "mixer.fine_up", "Fader +0.1 dB"),
    (Action::MixerMinus, "mixer.minus", "Send -/pan left"),
    (Action::MixerPlus, "mixer.plus", "Send +/pan right"),
    (
        Action::MixerFineMinus,
        "mixer.fine_minus",
        "Pan left (fine)",
    ),
    (Action::MixerFinePlus, "mixer.fine_plus", "Pan right (fine)"),
    (
        Action::MixerZero,
        "mixer.zero",
        "Fader or send level to 0 dB",
    ),
    (
        Action::MixerAlt,
        "mixer.alt",
        "Pan to centre / send pre or post",
    ),
    (Action::MixerTrimDown, "mixer.trim_down", "Trim -1 dB"),
    (Action::MixerTrimUp, "mixer.trim_up", "Trim +1 dB"),
    (Action::MixerMute, "mixer.mute", "Mute / unmute the strip"),
    (Action::MixerSolo, "mixer.solo", "Solo / unsolo the strip"),
    (
        Action::MixerOutput,
        "mixer.output",
        "Output: master or key-only",
    ),
    (Action::MixerEdit, "mixer.edit", "Edit the selected insert"),
    (
        Action::MixerEnter,
        "mixer.enter",
        "Type the fader / open the insert",
    ),
    (
        Action::MixerEditorClose,
        "mixer.editor_close",
        "Close the insert editor",
    ),
    (
        Action::MixerClearClip,
        "mixer.clear_clip",
        "Clear clip latch",
    ),
    (
        Action::MixerClearAllClips,
        "mixer.clear_all_clips",
        "Clear all latches",
    ),
    (
        Action::MixerAdd,
        "mixer.add",
        "Add an insert, or a send in the sends",
    ),
    (
        Action::MixerRemove,
        "mixer.remove",
        "Remove the insert / send; delete a return",
    ),
    (
        Action::MixerBypass,
        "mixer.bypass",
        "Bypass / enable the insert",
    ),
    (
        Action::MixerMoveEarlier,
        "mixer.move_earlier",
        "Move the insert earlier",
    ),
    (
        Action::MixerMoveLater,
        "mixer.move_later",
        "Move the insert later",
    ),
    (
        Action::MixerSidechain,
        "mixer.sidechain",
        "Choose the compressor's key source",
    ),
    (Action::MixerAddReturn, "mixer.add_return", "New return"),
    (
        Action::MixerEditorDown,
        "mixer.editor_down",
        "Editor: next parameter",
    ),
    (
        Action::MixerEditorUp,
        "mixer.editor_up",
        "Editor: previous parameter",
    ),
    (
        Action::MixerEditorCoarseDown,
        "mixer.editor_coarse_down",
        "Editor: value down",
    ),
    (
        Action::MixerEditorCoarseUp,
        "mixer.editor_coarse_up",
        "Editor: value up",
    ),
    (
        Action::MixerEditorFineDown,
        "mixer.editor_fine_down",
        "Editor: value down (fine)",
    ),
    (
        Action::MixerEditorFineUp,
        "mixer.editor_fine_up",
        "Editor: value up (fine)",
    ),
    (
        Action::MixerEditorDefault,
        "mixer.editor_default",
        "Editor: parameter to its default",
    ),
    (
        Action::MixerEditorEnter,
        "mixer.editor_enter",
        "Editor: type the value",
    ),
];
