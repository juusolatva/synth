//! The keymap (PLAN.md 6.1, 6.5): data loaded from TOML.
//!
//! # File format
//! One table per `<mode>.<scope>` (so `[normal.pattern]`), each holding
//! `chord = "action"` entries; chords and action names are the strings of
//! [`KeyChord`] and [`Action`]. At load a flat `HashMap<(Mode, Scope,
//! KeyChord), Action>` is built (tuple keys cannot be TOML keys). Errors name
//! the offending entry.

use std::collections::{BTreeMap, HashMap};
use std::fmt;

use crate::action::Action;
use crate::key::KeyChord;

/// The embedded default keymap.
pub const DEFAULT_KEYMAP_TOML: &str = include_str!("default_keymap.toml");

/// How keys are read. `Normal` and `Visual` are keymap-driven. `Command`
/// (command line) and `Text` (typed entry) are handled by `App` itself, not
/// through the keymap. `Insert` is not used yet; `[insert.*]`, `[command.*]`
/// and `[text.*]` tables load but never fire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub enum Mode {
    #[default]
    Normal,
    Insert,
    Visual,
    Command,
    Text,
}

impl Mode {
    const ALL: [Self; 5] = [
        Self::Normal,
        Self::Insert,
        Self::Visual,
        Self::Command,
        Self::Text,
    ];

    /// The name used in keymap files and the status line.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Insert => "insert",
            Self::Visual => "visual",
            Self::Command => "command",
            Self::Text => "text",
        }
    }
}

/// Where a binding applies: a screen, an overlay, or everywhere.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Scope {
    Global,
    Arrangement,
    /// The automation panel of the Arrangement, while it has the keys.
    Automation,
    Pattern,
    /// The velocity lane under the piano roll, while it has the keys.
    Lane,
    Instrument,
    /// The Instrument screen's Mod page; unbound chords fall back to
    /// `Instrument`.
    Matrix,
    /// The Instrument screen's Channel page; unbound chords fall back to
    /// `Instrument`.
    Channel,
    Mixer,
    /// The Mixer's insert editor, while it is open (it replaces `Mixer`).
    MixerEditor,
    /// What the Channel page's editor binds beside `MixerEditor`.
    ChannelEditor,
    Picker,
    Help,
    /// The question about unsaved changes found at start.
    Recover,
    /// The question before a file is replaced or deleted.
    Question,
    /// A heading of the help overlay only: the piano keys are a fixed layout,
    /// so a keymap file has no table for it.
    Piano,
    /// A help heading only: the `:` commands.
    Commands,
    /// A help heading only: the mouse.
    Mouse,
}

impl Scope {
    const ALL: [Self; 15] = [
        Self::Global,
        Self::Arrangement,
        Self::Automation,
        Self::Pattern,
        Self::Lane,
        Self::Instrument,
        Self::Matrix,
        Self::Channel,
        Self::Mixer,
        Self::MixerEditor,
        Self::ChannelEditor,
        Self::Picker,
        Self::Help,
        Self::Recover,
        Self::Question,
    ];

    /// The name used in keymap files and as a help heading.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Arrangement => "arrangement",
            Self::Automation => "automation",
            Self::Pattern => "pattern",
            Self::Lane => "lane",
            Self::Instrument => "instrument",
            Self::Matrix => "matrix",
            Self::Channel => "channel",
            Self::Mixer => "mixer",
            Self::MixerEditor => "mixer_editor",
            Self::ChannelEditor => "channel_editor",
            Self::Picker => "picker",
            Self::Help => "help",
            Self::Recover => "recover",
            Self::Question => "question",
            Self::Piano => "piano",
            Self::Commands => "commands",
            Self::Mouse => "mouse",
        }
    }
}

/// Why a keymap could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeymapError {
    /// The text is not valid TOML of the expected shape.
    Toml(String),
    /// A table such as `[bogus.global]` names no mode.
    UnknownMode { mode: String },
    /// A table such as `[normal.bogus]` names no scope.
    UnknownScope { mode: String, scope: String },
    /// An entry whose chord does not parse.
    BadChord {
        table: String,
        chord: String,
        reason: String,
    },
    /// An entry naming an action that does not exist.
    UnknownAction {
        table: String,
        chord: String,
        action: String,
    },
    /// Two entries of one table that are the same chord (e.g. `backtab` and `shift-tab`).
    DuplicateChord { table: String, chord: String },
}

impl fmt::Display for KeymapError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Toml(e) => write!(f, "keymap is not valid: {e}"),
            Self::UnknownMode { mode } => write!(f, "keymap: unknown mode '{mode}'"),
            Self::UnknownScope { mode, scope } => {
                write!(f, "keymap: unknown scope '{scope}' in [{mode}.{scope}]")
            }
            Self::BadChord {
                table,
                chord,
                reason,
            } => write!(f, "keymap [{table}] \"{chord}\": {reason}"),
            Self::UnknownAction {
                table,
                chord,
                action,
            } => write!(f, "keymap [{table}] \"{chord}\": unknown action '{action}'"),
            Self::DuplicateChord { table, chord } => {
                write!(f, "keymap [{table}] \"{chord}\": bound twice")
            }
        }
    }
}

impl std::error::Error for KeymapError {}

/// mode -> scope -> chord -> action name, the shape of the file.
type Tables = BTreeMap<String, BTreeMap<String, BTreeMap<String, String>>>;

/// Chords to actions per mode and scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keymap {
    map: HashMap<(Mode, Scope, KeyChord), Action>,
}

impl Keymap {
    /// Parses a keymap file.
    pub fn from_toml(text: &str) -> Result<Self, KeymapError> {
        let tables: Tables = toml::from_str(text).map_err(|e| KeymapError::Toml(e.to_string()))?;
        let mut map = HashMap::new();
        for (mode_name, scopes) in &tables {
            let mode = Mode::ALL
                .into_iter()
                .find(|m| m.name() == mode_name)
                .ok_or_else(|| KeymapError::UnknownMode {
                    mode: mode_name.clone(),
                })?;
            for (scope_name, entries) in scopes {
                let scope = Scope::ALL
                    .into_iter()
                    .find(|s| s.name() == scope_name)
                    .ok_or_else(|| KeymapError::UnknownScope {
                        mode: mode_name.clone(),
                        scope: scope_name.clone(),
                    })?;
                let table = format!("{mode_name}.{scope_name}");
                for (chord_text, action_text) in entries {
                    let chord: KeyChord =
                        chord_text.parse().map_err(|e: crate::key::ChordError| {
                            KeymapError::BadChord {
                                table: table.clone(),
                                chord: chord_text.clone(),
                                reason: e.to_string(),
                            }
                        })?;
                    let action: Action =
                        action_text
                            .parse()
                            .map_err(|_| KeymapError::UnknownAction {
                                table: table.clone(),
                                chord: chord_text.clone(),
                                action: action_text.clone(),
                            })?;
                    if map.insert((mode, scope, chord), action).is_some() {
                        return Err(KeymapError::DuplicateChord {
                            table,
                            chord: chord_text.clone(),
                        });
                    }
                }
            }
        }
        Ok(Self { map })
    }

    /// The embedded default keymap. Panics only if the embedded file is
    /// broken, which a test guards against.
    #[must_use]
    pub fn default_keymap() -> Self {
        Self::from_toml(DEFAULT_KEYMAP_TOML)
            .unwrap_or_else(|e| panic!("the default keymap is broken: {e}"))
    }

    /// Writes the keymap back as TOML (canonical order: sorted by name).
    #[must_use]
    pub fn to_toml(&self) -> String {
        let mut tables = Tables::new();
        for ((mode, scope, chord), action) in &self.map {
            tables
                .entry(mode.name().to_owned())
                .or_default()
                .entry(scope.name().to_owned())
                .or_default()
                .insert(chord.to_string(), action.name().to_owned());
        }
        toml::to_string(&tables).expect("a keymap always serializes")
    }

    /// The action for `chord` in `mode`, trying `scopes` in order.
    #[must_use]
    pub fn lookup(&self, mode: Mode, scopes: &[Scope], chord: KeyChord) -> Option<Action> {
        scopes
            .iter()
            .find_map(|scope| self.map.get(&(mode, *scope, chord)).copied())
    }

    /// Like [`lookup`](Self::lookup), but Visual mode falls back to the
    /// Normal tables for chords its own tables do not bind, so movement keys
    /// keep working while selecting.
    #[must_use]
    pub fn lookup_with_fallback(
        &self,
        mode: Mode,
        scopes: &[Scope],
        chord: KeyChord,
    ) -> Option<Action> {
        let own = self.lookup(mode, scopes, chord);
        if mode == Mode::Visual {
            own.or_else(|| self.lookup(Mode::Normal, scopes, chord))
        } else {
            own
        }
    }

    /// The bindings of one mode and scope, sorted by action then chord text.
    #[must_use]
    pub fn bindings(&self, mode: Mode, scope: Scope) -> Vec<(KeyChord, Action)> {
        let mut out: Vec<_> = self
            .map
            .iter()
            .filter(|((m, s, _), _)| *m == mode && *s == scope)
            .map(|((_, _, chord), action)| (*chord, *action))
            .collect();
        out.sort_by_key(|(chord, action)| (*action, chord.to_string()));
        out
    }

    /// Whether any binding in any mode or scope runs `action`.
    #[must_use]
    pub fn is_bound(&self, action: Action) -> bool {
        self.map.values().any(|a| *a == action)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::key::Key;

    /// Actions the default keymap leaves unbound on purpose.
    const DELIBERATELY_UNBOUND: [Action; 1] = [Action::AudioRestart];

    #[test]
    fn the_embedded_keymap_parses_and_binds_every_action() {
        let km = Keymap::default_keymap();
        for action in Action::ALL {
            assert!(
                km.is_bound(action) || DELIBERATELY_UNBOUND.contains(&action),
                "{action} is not reachable"
            );
        }
    }

    #[test]
    fn is_bound_is_false_for_an_action_that_is_absent() {
        let km = Keymap::from_toml("[normal.global]\n\"q\" = \"quit\"").unwrap();
        assert!(km.is_bound(Action::Quit));
        assert!(!km.is_bound(Action::EditUndo));
    }

    #[test]
    fn the_first_scope_that_binds_a_chord_wins() {
        let km = Keymap::from_toml(
            "[normal.global]\n\"x\" = \"quit\"\n[normal.pattern]\n\"x\" = \"step.delete\"",
        )
        .unwrap();
        let (n, x) = (Mode::Normal, KeyChord::char('x'));
        assert_eq!(
            km.lookup(n, &[Scope::Pattern, Scope::Global], x),
            Some(Action::StepDelete)
        );
        assert_eq!(
            km.lookup(n, &[Scope::Global, Scope::Pattern], x),
            Some(Action::Quit)
        );
    }

    #[test]
    fn the_keymap_round_trips_through_toml() {
        let km = Keymap::default_keymap();
        let again = Keymap::from_toml(&km.to_toml()).unwrap();
        assert_eq!(km, again);
        assert_eq!(again.to_toml(), km.to_toml());
    }

    #[test]
    fn lookup_tries_scopes_in_order() {
        let km = Keymap::default_keymap();
        let n = Mode::Normal;
        let q = KeyChord::char('q');
        assert_eq!(
            km.lookup(n, &[Scope::Pattern, Scope::Global], q),
            Some(Action::Quit)
        );
        assert_eq!(
            km.lookup(n, &[Scope::Picker], q),
            Some(Action::PickerCancel)
        );
        assert_eq!(km.lookup(n, &[Scope::Help], q), Some(Action::HelpToggle));
        let j = KeyChord::char('j');
        assert_eq!(
            km.lookup(n, &[Scope::Pattern, Scope::Global], j),
            Some(Action::CursorDown)
        );
        assert_eq!(
            km.lookup(n, &[Scope::Mixer, Scope::Global], j),
            Some(Action::MixerDown)
        );
        assert_eq!(km.lookup(Mode::Insert, &[Scope::Global], q), None);
        assert_eq!(
            km.lookup(n, &[Scope::Global], KeyChord::plain(Key::Space)),
            Some(Action::TransportPlayStop)
        );
    }

    #[test]
    fn visual_falls_back_to_the_normal_tables_but_prefers_its_own() {
        let km = Keymap::from_toml(
            "[normal.pattern]\n\"h\" = \"cursor.left\"\n\"x\" = \"step.delete\"\n\
             [visual.pattern]\n\"x\" = \"select.delete\"\n\"enter\" = \"noop\"",
        )
        .unwrap();
        let scopes = [Scope::Pattern, Scope::Global];
        let lookup = |mode, c: char| km.lookup_with_fallback(mode, &scopes, KeyChord::char(c));
        assert_eq!(lookup(Mode::Visual, 'h'), Some(Action::CursorLeft));
        assert_eq!(lookup(Mode::Visual, 'x'), Some(Action::SelectDelete));
        assert_eq!(lookup(Mode::Normal, 'x'), Some(Action::StepDelete));
        let enter = KeyChord::plain(Key::Enter);
        assert_eq!(
            km.lookup_with_fallback(Mode::Visual, &scopes, enter),
            Some(Action::Noop)
        );
        assert_eq!(km.lookup_with_fallback(Mode::Normal, &scopes, enter), None);
        assert_eq!(lookup(Mode::Insert, 'h'), None, "no fallback elsewhere");
    }

    #[test]
    fn bindings_are_listed_by_action() {
        let km = Keymap::default_keymap();
        let b = km.bindings(Mode::Normal, Scope::Pattern);
        let left: Vec<_> = b
            .iter()
            .filter(|(_, a)| *a == Action::CursorLeft)
            .map(|(c, _)| c.to_string())
            .collect();
        assert_eq!(left, ["h", "left"]);
        assert!(b.windows(2).all(|w| w[0].1 <= w[1].1));
    }

    #[test]
    fn errors_name_the_offending_entry() {
        let err = |text: &str| Keymap::from_toml(text).unwrap_err();
        assert!(matches!(err("[normal.global]\n\"q\" = \"nope\""),
            KeymapError::UnknownAction { ref table, ref chord, ref action }
            if table == "normal.global" && chord == "q" && action == "nope"));
        assert!(matches!(err("[normal.global]\n\"ctrl-zz\" = \"quit\""),
            KeymapError::BadChord { ref chord, .. } if chord == "ctrl-zz"));
        assert!(matches!(
            err("[bogus.global]\n"),
            KeymapError::UnknownMode { .. }
        ));
        assert!(matches!(
            err("[normal.bogus]\n"),
            KeymapError::UnknownScope { .. }
        ));
        assert!(matches!(
            err(
                "[normal.global]\n\"tab\" = \"quit\"\n\"shift-tab\" = \"quit\"\n\"backtab\" = \"quit\""
            ),
            KeymapError::DuplicateChord { .. }
        ));
        assert!(matches!(err("[normal"), KeymapError::Toml(_)));
        assert!(matches!(err("normal = 3"), KeymapError::Toml(_)));
        let msg = err("[normal.global]\n\"q\" = \"nope\"").to_string();
        assert!(
            msg.contains("normal.global") && msg.contains("nope"),
            "{msg}"
        );
    }

    #[test]
    fn an_empty_keymap_is_valid() {
        let km = Keymap::from_toml("").unwrap();
        assert_eq!(
            km.lookup(Mode::Normal, &[Scope::Global], KeyChord::char('q')),
            None
        );
    }
}
