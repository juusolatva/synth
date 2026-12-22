//! The Mixer screen's actions: their TOML names and help texts, in
//! declaration order (the second slice of the action table, after
//! `action::TABLE`). Several act on the area that has the focus (Level,
//! Inserts or Sends); the help text names each.

use crate::action::{Action, Row};

/// `(action, TOML name, description for the help overlay)`.
pub(crate) const MIXER_TABLE: [Row; 24] = [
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
    (Action::MixerMinus, "mixer.minus", "Pan left"),
    (Action::MixerPlus, "mixer.plus", "Pan right"),
    (
        Action::MixerFineMinus,
        "mixer.fine_minus",
        "Pan left (fine)",
    ),
    (Action::MixerFinePlus, "mixer.fine_plus", "Pan right (fine)"),
    (Action::MixerZero, "mixer.zero", "Fader to 0 dB"),
    (Action::MixerAlt, "mixer.alt", "Pan to centre"),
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
        "Clear the strip's clip latch",
    ),
    (
        Action::MixerClearAllClips,
        "mixer.clear_all_clips",
        "Clear every clip latch",
    ),
];
