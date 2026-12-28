//! The context key hints of the status line: the keys that matter for what
//! has the focus right now, most useful first. The chords come from the
//! keymap, so a hint never names a key that does something else.

use project::dirty::StripFlag;
use project::ids::StripId;
use unicode_width::UnicodeWidthStr;

use crate::action::Action;
use crate::app::App;
use crate::key::KeyChord;
use crate::keymap::{Mode, Scope};
use crate::mixer_ui::Area;
use crate::piano::PlayMode;
use crate::recover::Offers;
use crate::view::InstPage;
use crate::view::Screen;

/// The hints that end the status line while no overlay has the keys.
const GENERAL: &[Hint] = &[(&[Action::HelpToggle], "help"), (&[Action::Quit], "quit")];
/// Between two hints.
const GAP: &str = "  ";

/// Actions shown together (`j/k`) and what they do.
type Hint = (&'static [Action], &'static str);

const PICKER: &[Hint] = &[
    (&[Action::PickerDown, Action::PickerUp], "pick"),
    (&[Action::PickerConfirm], "choose"),
    (&[Action::PickerCancel], "cancel"),
];
/// Beside [`PICKER`], on a row of the user's own.
const OWN: &[Hint] = &[
    (&[Action::PickerRename], "rename"),
    (&[Action::PickerDelete], "delete"),
];
const QUESTION: &[Hint] = &[
    (&[Action::QuestionYes], "yes"),
    (&[Action::QuestionNo], "no"),
];
const RECOVER: &[Hint] = &[
    (&[Action::RecoverAccept], "recover"),
    (&[Action::RecoverDelete], "delete"),
    (&[Action::RecoverLater], "later"),
];
/// A file that cannot be read can only be passed over.
const UNREADABLE: &[Hint] = &[(&[Action::RecoverLater], "continue")];
const HELP: &[Hint] = &[
    (&[Action::HelpToggle], "close help"),
    (&[Action::HelpNextPage], "page"),
    (&[Action::HelpDown, Action::HelpUp], "scroll"),
];
/// The piano's note keys are a fixed layout, not actions.
const PIANO_KEYS: [&str; 2] = ["a-':notes", "z/x:octave"];
const PIANO: &[Hint] = &[
    (&[Action::NormalMode], "leave"),
    (&[Action::TransportPlayStop], "play"),
    (&[Action::TransportRecord], "record"),
];
/// While a take runs.
const RECORDING: &[Hint] = &[
    (&[Action::TransportRecord], "end take"),
    (&[Action::TransportPlayStop], "stop"),
    (&[Action::PianoToggle], "piano"),
    (&[Action::MetronomeCycle], "click"),
    (&[Action::EditUndo], "undo"),
];
const PIANO_RECORDING: &[Hint] = &[
    (&[Action::TransportRecord], "end take"),
    (&[Action::TransportPlayStop], "stop"),
    (&[Action::NormalMode], "leave"),
];
/// So are Insert mode's, with Shift for a chord. Backspace is left to the
/// help, so that the way out fits in 100 columns.
const INSERT_KEYS: [&str; 3] = ["a-':write", "shift:chord", "z/x:octave"];
const INSERT: &[Hint] = &[
    (&[Action::NormalMode], "leave"),
    (&[Action::TransportPlayStop], "play"),
];
const ARRANGEMENT: &[Hint] = &[
    (&[Action::ClipNew], "new clip"),
    (&[Action::ClipOpen], "open"),
    (&[Action::ClipDelete], "delete"),
    (&[Action::ClipMoveLeft, Action::ClipMoveRight], "move"),
    (&[Action::TrackMute], "mute"),
    (&[Action::TrackSolo], "solo"),
    (&[Action::TrackNew], "new track"),
];
/// The Arrangement's automation panel, while it has the keys.
const AUTOMATION: &[Hint] = &[
    (&[Action::AutoLeft, Action::AutoRight], "move"),
    (&[Action::AutoPrevPoint, Action::AutoNextPoint], "point"),
    (&[Action::AutoDown, Action::AutoUp], "value"),
    (&[Action::AutoPick], "parameter"),
    (&[Action::AutoBack], "clips"),
    (&[Action::AutoDelete], "delete"),
    (&[Action::AutoType], "type"),
    (&[Action::AutoHold], "hold"),
    (&[Action::AutoPrevLane, Action::AutoNextLane], "lane"),
    (&[Action::AutoSnapNext, Action::AutoSnapPrev], "snap"),
    (&[Action::AutoToggle], "close"),
];
/// The panel of a track without lanes.
const NO_AUTOMATION: &[Hint] = &[
    (&[Action::AutoPick], "choose a parameter"),
    (&[Action::AutoBack], "clips"),
    (&[Action::AutoToggle], "close"),
];
const PATTERN: &[Hint] = &[
    (&[Action::NoteToggle], "note"),
    (&[Action::InsertStart], "insert"),
    (&[Action::NoteShorter, Action::NoteLonger], "length"),
    (
        &[Action::StepVelocityDown, Action::StepVelocityUp],
        "velocity",
    ),
    (&[Action::SelectToggle], "select"),
    (&[Action::LaneFocusToggle], "lane"),
    (&[Action::PickerOpen], "patch"),
    (&[Action::PatternQuantize], "quantize"),
];
/// The selection's move keys, shown as one (`S-arrows`, as the help writes
/// shift) when they are the shifted arrows.
const MOVE: &[Action] = &[
    Action::NoteMoveLeft,
    Action::NoteMoveRight,
    Action::NoteMoveUp,
    Action::NoteMoveDown,
];
const SHIFT_ARROWS: &str = "shift-left/shift-right/shift-up/shift-down";
const VISUAL: &[Hint] = &[
    (MOVE, "move"),
    (&[Action::Yank], "copy"),
    (&[Action::SelectDelete], "delete"),
    (&[Action::NoteShorter, Action::NoteLonger], "length"),
    (&[Action::SelectCancel], "cancel"),
    (&[Action::PatternQuantize], "quantize"),
];
/// The drum grid, and a selection in it.
const DRUMS: &[Hint] = &[
    (&[Action::NoteToggle], "hit"),
    (&[Action::InsertStart], "insert"),
    (
        &[Action::StepVelocityDown, Action::StepVelocityUp],
        "velocity",
    ),
    (&[Action::RollSnapNext, Action::RollSnapPrev], "step"),
    (&[Action::SelectToggle], "select"),
    (&[Action::PickerOpen], "sound"),
    (&[Action::PatternQuantize], "quantize"),
];
const DRUMS_VISUAL: &[Hint] = &[
    (MOVE, "move"),
    (&[Action::Yank], "copy"),
    (&[Action::SelectDelete], "delete"),
    (&[Action::SelectCancel], "cancel"),
    (&[Action::PatternQuantize], "quantize"),
];
const LANE: &[Hint] = &[
    (&[Action::LanePrevNote, Action::LaneNextNote], "note"),
    (&[Action::LaneVelDown, Action::LaneVelUp], "velocity"),
    (&[Action::LaneExit], "back"),
];
/// Last in its tables: at 100 columns it shows only where there is room.
const SAVE_SOUND: Hint = (&[Action::SoundSave], "save sound");
const INSTRUMENT: &[Hint] = &[
    (&[Action::InstrumentPage], "channel"),
    (&[Action::InstrumentModPage], "mod"),
    (&[Action::ParamNext, Action::ParamPrev], "row"),
    (&[Action::ParamCoarseDown, Action::ParamCoarseUp], "change"),
    (&[Action::ParamEnterValue], "type value"),
    (&[Action::InstrumentAudition], "play note"),
    SAVE_SOUND,
];
/// The Instrument screen of a drum track.
const KIT_INSTRUMENT: &[Hint] = &[
    (&[Action::InstrumentPage], "channel"),
    (&[Action::InstrumentModPage], "mod"),
    (&[Action::CursorOctaveUp, Action::CursorOctaveDown], "pad"),
    (&[Action::ParamNext, Action::ParamPrev], "row"),
    (&[Action::ParamCoarseDown, Action::ParamCoarseUp], "change"),
    (&[Action::InstrumentAudition], "audition"),
    (&[Action::PickerOpen], "sound"),
    SAVE_SOUND,
];
/// The Mod page of a synth sound and of a drum pad.
const MATRIX: &[Hint] = &[
    (&[Action::InstrumentModPage], "sound"),
    (&[Action::ParamNext, Action::ParamPrev], "slot"),
    (&[Action::ModColumnPrev, Action::ModColumnNext], "column"),
    (&[Action::ParamCoarseDown, Action::ParamCoarseUp], "change"),
    (&[Action::ParamEnterValue], "pick/type"),
    (&[Action::ModClear], "clear"),
    SAVE_SOUND,
];
const KIT_MATRIX: &[Hint] = &[
    (&[Action::InstrumentModPage], "sound"),
    (&[Action::CursorOctaveUp, Action::CursorOctaveDown], "pad"),
    (&[Action::ParamNext, Action::ParamPrev], "slot"),
    (&[Action::ModColumnPrev, Action::ModColumnNext], "column"),
    (&[Action::ParamCoarseDown, Action::ParamCoarseUp], "change"),
    (&[Action::InstrumentAudition], "audition"),
    (&[Action::ModClear], "clear"),
    SAVE_SOUND,
];
/// Last in the Channel page's tables, as [`SAVE_SOUND`].
const SAVED_EFFECTS: Hint = (&[Action::ChainOpen], "saved effects");
const SAVE_EFFECTS: Hint = (&[Action::ChainSave], "save effects");
/// The Channel page of a drum pad and of a synth sound.
const KIT_CHANNEL: &[Hint] = &[
    (&[Action::InstrumentPage], "sound"),
    (&[Action::CursorOctaveUp, Action::CursorOctaveDown], "pad"),
    (&[Action::ParamCoarseDown, Action::ParamCoarseUp], "change"),
    (&[Action::ChannelAddEffect], "add effect"),
    (&[Action::InstrumentAudition], "audition"),
    (&[Action::MixerMute], "mute"),
    SAVED_EFFECTS,
    SAVE_EFFECTS,
    SAVE_SOUND,
];
const CHANNEL: &[Hint] = &[
    (&[Action::InstrumentPage], "sound"),
    (&[Action::ChannelAddEffect], "add effect"),
    (&[Action::ParamEnterValue], "edit"),
    (&[Action::MixerBypass], "bypass"),
    (&[Action::InstrumentAudition], "play note"),
    SAVED_EFFECTS,
    SAVE_EFFECTS,
    SAVE_SOUND,
];
const CHANNEL_EDITOR: &[Hint] = &[
    (&[Action::MixerEditorDown, Action::MixerEditorUp], "row"),
    (
        &[Action::MixerEditorCoarseDown, Action::MixerEditorCoarseUp],
        "change",
    ),
    (&[Action::MixerBypass], "bypass"),
    (&[Action::InstrumentAudition], "audition"),
    (&[Action::MixerEditorClose], "close"),
    SAVE_SOUND,
    SAVE_EFFECTS,
];
const MIXER_EDITOR: &[Hint] = &[
    (&[Action::MixerEditorDown, Action::MixerEditorUp], "row"),
    (
        &[Action::MixerEditorCoarseDown, Action::MixerEditorCoarseUp],
        "change",
    ),
    (&[Action::MixerEditorEnter], "type value"),
    (&[Action::MixerBypass], "bypass"),
    (&[Action::MixerEditorClose], "close"),
];
const MIXER_LEVEL: &[Hint] = &[
    (&[Action::MixerDown, Action::MixerUp], "fader"),
    (&[Action::MixerAreaNext], "to inserts"),
    (&[Action::MixerAdd], "add insert"),
    (&[Action::MixerMute], "mute"),
    (&[Action::MixerSolo], "solo"),
    (&[Action::MixerAddReturn], "new return"),
];
const MASTER_LEVEL: &[Hint] = &[
    (&[Action::MixerDown, Action::MixerUp], "fader"),
    (&[Action::MixerAreaNext], "to inserts"),
    (&[Action::MixerAdd], "add insert"),
];
const INSERTS_NEXT_SENDS: Hint = (&[Action::MixerAreaNext], "to sends");
const NEXT_LEVEL: Hint = (&[Action::MixerAreaNext], "to level");
const INSERTS: &[Hint] = &[
    (&[Action::MixerDown, Action::MixerUp], "pick"),
    (&[Action::MixerAdd], "add"),
    (&[Action::MixerRemove], "remove"),
    (&[Action::MixerEdit], "edit"),
    (&[Action::MixerBypass], "bypass"),
];
const NO_INSERTS: &[Hint] = &[(&[Action::MixerAdd], "add insert")];
/// Only worth a hint when there is another send to pick.
const PICK_SEND: Hint = (&[Action::MixerDown, Action::MixerUp], "pick");
const SENDS: &[Hint] = &[
    (&[Action::MixerMinus, Action::MixerPlus], "send level"),
    (&[Action::MixerAdd], "add"),
    (&[Action::MixerRemove], "remove"),
    (&[Action::MixerAlt], "pre/post"),
];
const NO_SENDS: &[Hint] = &[(&[Action::MixerAdd], "add send")];
/// A send needs a return to go to.
const NO_RETURNS: &[Hint] = &[(&[Action::MixerAddReturn], "new return to send to")];

impl App {
    /// The end of the status line: the context hints that fit beside `used`
    /// columns, then the general ones.
    pub(crate) fn hint_line(&self, used: usize) -> String {
        let overlay = self.ui.overlay_open();
        let general: Vec<String> = GENERAL
            .iter()
            .filter(|_| !overlay)
            .filter_map(|hint| self.hint_text(hint))
            .collect();
        let general = general.join(GAP);
        let mut room = usize::from(self.ui.viewport.body.w)
            .saturating_sub(used)
            .saturating_sub(general.width());
        let mut line = String::new();
        for text in self.context_texts() {
            let width = text.width() + GAP.len();
            if width > room {
                break;
            }
            room -= width;
            line.push_str(&text);
            line.push_str(GAP);
        }
        line.push_str(&general);
        line.trim_end().to_owned()
    }

    /// The context hints as they are written, most useful first.
    fn context_texts(&self) -> Vec<String> {
        let (fixed, hints) = self.hint_table();
        let fixed = fixed.iter().map(|text| (*text).to_owned());
        fixed
            .chain(hints.iter().filter_map(|hint| self.hint_text(hint)))
            .collect()
    }

    /// The fixed texts and the hints of what has the keys.
    fn hint_table(&self) -> (&'static [&'static str], Vec<Hint>) {
        let takes = self.letters_taken() && self.ui.mode == Mode::Normal;
        let recording = self.recording_now() && self.takes_hints();
        match self.ui.play_mode {
            PlayMode::Piano if takes => {
                let hints = if recording { PIANO_RECORDING } else { PIANO };
                (&PIANO_KEYS, hints.to_vec())
            }
            PlayMode::Insert if takes => (&INSERT_KEYS, INSERT.to_vec()),
            _ if recording => (&[], RECORDING.to_vec()),
            _ => (&[], self.context_hints()),
        }
    }

    /// Whether no overlay, selection or text entry has its own hints.
    fn takes_hints(&self) -> bool {
        self.ui.mode == Mode::Normal && !self.ui.overlay_open()
    }

    fn context_hints(&self) -> Vec<Hint> {
        self.overlay_hints().unwrap_or_else(|| self.screen_hints())
    }

    /// Those of the overlay that has the keys.
    fn overlay_hints(&self) -> Option<Vec<Hint>> {
        let hints = match self.ui.overlay_scope()? {
            Scope::Recover if self.ui.recover.as_ref().is_some_and(Offers::readable) => RECOVER,
            Scope::Recover => UNREADABLE,
            Scope::Question => QUESTION,
            Scope::Picker if self.own_picked().is_some() => return Some([PICKER, OWN].concat()),
            Scope::Picker => PICKER,
            _ => HELP,
        };
        Some(hints.to_vec())
    }

    fn screen_hints(&self) -> Vec<Hint> {
        match (self.ui.screen, self.ui.mode) {
            // Typed entry and the command line take every key themselves.
            (_, Mode::Text | Mode::Command) => Vec::new(),
            (Screen::Arrangement, _) if self.auto_focused() => self.auto_hints().to_vec(),
            (Screen::Arrangement, _) => ARRANGEMENT.to_vec(),
            (Screen::Pattern, _) => self.pattern_hints().to_vec(),
            (Screen::Instrument, _) => self.instrument_hints().to_vec(),
            (Screen::Mixer, _) if self.ui.mixer.editor.is_some() => MIXER_EDITOR.to_vec(),
            (Screen::Mixer, _) => self.mixer_hints(),
        }
    }

    fn auto_hints(&self) -> &'static [Hint] {
        if self.auto_track().is_some_and(|t| t.has_lanes()) {
            AUTOMATION
        } else {
            NO_AUTOMATION
        }
    }

    fn pattern_hints(&self) -> &'static [Hint] {
        let drums = self.edited_kit().is_some();
        match self.ui.mode {
            Mode::Visual if drums => DRUMS_VISUAL,
            Mode::Visual => VISUAL,
            _ if self.ui.roll.lane_focus => LANE,
            _ if drums => DRUMS,
            _ => PATTERN,
        }
    }

    fn instrument_hints(&self) -> &'static [Hint] {
        // The hints of a synth sound and of a drum pad.
        let (synth, pad) = if self.shows_page(InstPage::Mod) {
            (MATRIX, KIT_MATRIX)
        } else if self.channel_patch().is_none() {
            (INSTRUMENT, KIT_INSTRUMENT)
        } else if self.ui.instrument.channel.editor.is_some() {
            (CHANNEL_EDITOR, CHANNEL_EDITOR)
        } else {
            (CHANNEL, KIT_CHANNEL)
        };
        if self.edited_kit().is_some() {
            pad
        } else {
            synth
        }
    }

    fn mixer_hints(&self) -> Vec<Hint> {
        let strip = self.ui.mixer.cursor;
        match self.ui.mixer.area {
            Area::Level if strip == StripId::Master => MASTER_LEVEL.to_vec(),
            Area::Level => self.level_hints(strip),
            Area::Inserts => self.insert_hints(strip),
            Area::Sends => self.send_hints(strip),
        }
    }

    /// Without solo where it is refused (returns, key-only tracks).
    fn level_hints(&self, strip: StripId) -> Vec<Hint> {
        let no_solo = self.flag_refusal(strip, StripFlag::Solo, true).is_some();
        let mut hints = MIXER_LEVEL.to_vec();
        hints.retain(|(actions, _)| !(no_solo && actions.contains(&Action::MixerSolo)));
        hints
    }

    fn insert_hints(&self, strip: StripId) -> Vec<Hint> {
        let empty = self.strip_inserts(strip).is_empty();
        let mut hints = if empty { NO_INSERTS } else { INSERTS }.to_vec();
        hints.push(if Self::strip_has_area(strip, Area::Sends) {
            INSERTS_NEXT_SENDS
        } else {
            NEXT_LEVEL
        });
        hints
    }

    fn send_hints(&self, strip: StripId) -> Vec<Hint> {
        let no_returns = self.project.mixer.returns.is_empty();
        let mut hints = match self.send_count(strip) {
            0 if no_returns => NO_RETURNS.to_vec(),
            0 => NO_SENDS.to_vec(),
            1 => SENDS.to_vec(),
            _ => [&[PICK_SEND], SENDS].concat(),
        };
        hints.push(NEXT_LEVEL);
        hints
    }

    /// `j/k:fader`, or `None` if one of the actions has no key here.
    fn hint_text(&self, &(actions, label): &Hint) -> Option<String> {
        let chords: Option<Vec<String>> = actions.iter().map(|a| self.chord_of(*a)).collect();
        let chords = chords?.join("/").replace(SHIFT_ARROWS, "S-arrows");
        // The drum grid has no drag.
        let drags = self.mouse_enabled() && self.edited_kit().is_none();
        let drag = if actions == MOVE && drags {
            "drag/"
        } else {
            ""
        };
        Some(format!("{drag}{chords}:{label}"))
    }

    /// The shortest chord that runs `action` now (`x`, not `backspace`).
    pub(crate) fn chord_of(&self, action: Action) -> Option<String> {
        let scopes = self.key_scopes();
        let runs_it = |chord: &KeyChord| {
            let found = self
                .keymap
                .lookup_with_fallback(self.ui.mode, &scopes, *chord);
            found == Some(action) && !self.takes_play_key(*chord)
        };
        let in_scope = |scope: &Scope| {
            [self.ui.mode, Mode::Normal]
                .into_iter()
                .flat_map(|mode| self.keymap.bindings(mode, *scope))
                .filter(|(_, a)| *a == action)
                .map(|(chord, _)| chord)
                .collect::<Vec<_>>()
        };
        scopes
            .iter()
            .flat_map(in_scope)
            .filter(runs_it)
            .map(|chord| chord.to_string())
            .min_by_key(String::len)
    }
}
