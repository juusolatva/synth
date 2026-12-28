//! The files the user keeps outside the song (PLAN.md 7.1, M17d): their sounds
//! and their effect chains. The files are [`project::library`]'s.

use std::path::Path;

use project::library::{Entry, Item};
use project::patch::{Chain, Preset};

/// What such a file holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OwnKind {
    Sound,
    Chain,
}

impl OwnKind {
    /// Their folder in the app's own.
    pub(crate) const fn folder(self) -> &'static str {
        match self {
            Self::Sound => "presets",
            Self::Chain => "chains",
        }
    }

    pub(crate) const fn noun(self) -> &'static str {
        match self {
            Self::Sound => "sound",
            Self::Chain => "effect chain",
        }
    }
}

/// An [`Item`] of one of the kinds.
pub(crate) trait Kept: Item {
    const KIND: OwnKind;
}

impl Kept for Preset {
    const KIND: OwnKind = OwnKind::Sound;
}

impl Kept for Chain {
    const KIND: OwnKind = OwnKind::Chain;
}

/// One of the files, as it was listed.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum OwnFile {
    Sound(Box<Entry<Preset>>),
    Chain(Box<Entry<Chain>>),
}

impl OwnFile {
    pub(crate) const fn kind(&self) -> OwnKind {
        match self {
            Self::Sound(_) => OwnKind::Sound,
            Self::Chain(_) => OwnKind::Chain,
        }
    }

    pub(crate) fn name(&self) -> &str {
        match self {
            Self::Sound(entry) => entry.item.name(),
            Self::Chain(entry) => entry.item.name(),
        }
    }

    pub(crate) fn path(&self) -> &Path {
        match self {
            Self::Sound(entry) => entry.path(),
            Self::Chain(entry) => entry.path(),
        }
    }
}
