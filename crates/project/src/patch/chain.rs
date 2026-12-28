//! The effect chain file (PLAN.md 3.7, 7.1): the effects of an instrument
//! channel under a name, without a sound.
//!
//! It has a format of its own, because a preset file without a patch reads as
//! the Init sound.

use serde::{Deserialize, Serialize};

use super::preset::checked_effects;
use crate::model::InsertModel;

/// The `format` value of a chain file.
pub const CHAIN_FORMAT: &str = "synth-chain";
/// The newest chain file version this build reads and writes.
pub const CHAIN_VERSION: u32 = 1;

/// A chain file. It is also what a hand-written file may name its outer struct.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
struct ChainFile {
    format: String,
    version: u32,
    name: String,
    effects: Vec<InsertModel>,
}

/// The first thing read, so that a newer file with effects this build does not
/// know still reports `TooNew`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename = "ChainFile")]
struct ChainHeader {
    format: String,
    version: u32,
}

/// Named effects for an instrument channel.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Chain {
    pub name: String,
    /// In order: at least one, at most `MAX_CHANNEL_INSERTS`, without
    /// sidechains or lanes.
    pub effects: Vec<InsertModel>,
}

/// Why a chain could not be loaded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChainError {
    /// Not valid RON for a chain; the message includes the position.
    Parse(String),
    /// The `format` field is missing or not [`CHAIN_FORMAT`] (carries what was found).
    WrongFormat(String),
    /// Written by a newer version of the app (carries that version).
    TooNew(u32),
    /// The effects are not ones a channel takes (carries what is wrong).
    Effects(String),
}

impl std::fmt::Display for ChainError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Parse(msg) => write!(f, "cannot parse effect chain: {msg}"),
            Self::WrongFormat(found) if found.is_empty() => {
                write!(f, "not an effect chain file (no format field)")
            }
            Self::WrongFormat(found) => write!(
                f,
                "not an effect chain file (format \"{found}\", expected \"{CHAIN_FORMAT}\")"
            ),
            Self::TooNew(v) => write!(
                f,
                "effect chain version {v} is newer than this app supports ({CHAIN_VERSION})"
            ),
            Self::Effects(why) => write!(f, "{why}"),
        }
    }
}

impl std::error::Error for ChainError {}

impl Chain {
    /// The chain as reading its file gives it: every known value in its range.
    pub fn normalized(self) -> Result<Self, ChainError> {
        if self.effects.is_empty() {
            return Err(ChainError::Effects("the chain has no effects".to_string()));
        }
        let effects =
            checked_effects(self.effects).map_err(|e| ChainError::Effects(e.to_string()))?;
        Ok(Self { effects, ..self })
    }

    /// Writes the chain file, one effect per line. It ends with a newline.
    #[must_use]
    pub fn to_ron(&self) -> String {
        let file = ChainFile {
            format: CHAIN_FORMAT.to_string(),
            version: CHAIN_VERSION,
            name: self.name.clone(),
            effects: self.effects.clone(),
        };
        let config = ron::ser::PrettyConfig::new().depth_limit(2);
        let mut text =
            ron::ser::to_string_pretty(&file, config).expect("a ChainFile always serializes");
        text.push('\n');
        text
    }

    /// Reads a chain file by the rules of [`super::Preset::from_ron`]: the
    /// header first, a missing or 0 version counts as 1, effects are clamped.
    pub fn from_ron(text: &str) -> Result<Self, ChainError> {
        let parse = |e: ron::error::SpannedError| ChainError::Parse(e.to_string());
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let header: ChainHeader = ron::from_str(text).map_err(parse)?;
        if header.format != CHAIN_FORMAT {
            return Err(ChainError::WrongFormat(header.format));
        }
        if header.version > CHAIN_VERSION {
            return Err(ChainError::TooNew(header.version));
        }
        let file: ChainFile = ron::from_str(text).map_err(parse)?;
        Self {
            name: file.name,
            effects: file.effects,
        }
        .normalized()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::EffectKind;
    use crate::patch::{Preset, PresetError};

    fn board() -> Chain {
        let effect = |kind, key: &str, value| InsertModel {
            kind,
            params: [(key.to_string(), value)].into(),
            ..InsertModel::default()
        };
        Chain {
            name: "My \"board\" \u{e4}".to_string(),
            effects: vec![
                effect(EffectKind::Drive, "drive_db", 24.5),
                InsertModel {
                    bypass: true,
                    ..effect(EffectKind::Cabinet, "amp", 2.0)
                },
            ],
        }
    }

    #[test]
    fn a_chain_reads_back_equal_with_an_effect_on_each_line() {
        let text = board().to_ron();
        assert_eq!(Chain::from_ron(&text), Ok(board()));
        assert_eq!(text.lines().count(), 9, "{text}");
        assert_eq!(Chain::from_ron(&format!("\u{feff}{text}")), Ok(board()));
    }

    #[test]
    fn a_chain_and_a_preset_are_not_taken_for_each_other() {
        let chain = Preset::from_ron(&board().to_ron());
        assert_eq!(chain, Err(PresetError::WrongFormat("synth-chain".into())));
        let preset = Chain::from_ron(&Preset::default().to_ron());
        assert_eq!(preset, Err(ChainError::WrongFormat("synth-patch".into())));
    }

    #[test]
    fn a_newer_chain_says_so_whatever_it_holds() {
        let text = r#"(format: "synth-chain", version: 2, effects: [(kind: Wormhole)])"#;
        assert_eq!(Chain::from_ron(text), Err(ChainError::TooNew(2)));
        let text = text.replace('2', "1");
        assert!(matches!(Chain::from_ron(&text), Err(ChainError::Parse(_))));
    }

    #[test]
    fn a_chain_has_one_to_four_effects_in_their_ranges() {
        for (count, fits) in [(0, false), (1, true), (4, true), (5, false)] {
            let chain = Chain {
                effects: vec![InsertModel::default(); count],
                ..board()
            };
            assert_eq!(Chain::from_ron(&chain.to_ron()).is_ok(), fits, "{count}");
        }
        let mut loud = board();
        loud.effects[0].params.insert("drive_db".into(), 1e6);
        let read = Chain::from_ron(&loud.to_ron()).expect("reads");
        assert_eq!(read.effects[0].params["drive_db"], 36.0);
        assert_eq!(loud.normalized(), Ok(read));
    }
}
