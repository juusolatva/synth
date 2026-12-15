//! Parameter addressing shared by the synth, mixer and automation (PLAN.md 2.5).

/// What a [`ParamId`] points at.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ParamKind {
    Synth = 0,
    TrackStrip = 1,
    ReturnStrip = 2,
    Master = 3,
}

impl ParamKind {
    const fn from_bits(bits: u32) -> Option<Self> {
        Some(match bits {
            0 => Self::Synth,
            1 => Self::TrackStrip,
            2 => Self::ReturnStrip,
            3 => Self::Master,
            _ => return None,
        })
    }
}

/// `insert` value meaning "a parameter of the strip or synth itself".
pub const NO_INSERT: u8 = 0xF;

/// A parameter address packed into 32 bits: `kind:4 | slot:8 | insert:4 | param:16`.
/// No strings or hashing reach the audio thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ParamId(pub u32);

impl ParamId {
    /// `insert` must be `0..=7` or [`NO_INSERT`].
    #[must_use]
    pub const fn new(kind: ParamKind, slot: u8, insert: u8, param: u16) -> Self {
        assert!(
            insert <= 7 || insert == NO_INSERT,
            "insert slot out of range"
        );
        Self(((kind as u32) << 28) | ((slot as u32) << 20) | ((insert as u32) << 16) | param as u32)
    }

    /// A parameter of the master strip itself.
    #[must_use]
    pub const fn master(param: u16) -> Self {
        Self::new(ParamKind::Master, 0, NO_INSERT, param)
    }

    #[must_use]
    pub const fn kind(self) -> Option<ParamKind> {
        ParamKind::from_bits(self.0 >> 28)
    }

    #[must_use]
    pub const fn slot(self) -> u8 {
        (self.0 >> 20) as u8
    }

    #[must_use]
    pub const fn insert(self) -> u8 {
        ((self.0 >> 16) & 0xF) as u8
    }

    #[must_use]
    pub const fn param(self) -> u16 {
        self.0 as u16
    }
}

/// Parameter indexes of a strip itself (`insert == NO_INSERT`).
pub mod strip {
    /// Fader level in dB.
    pub const FADER_DB: u16 = 0;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip() {
        let id = ParamId::new(ParamKind::ReturnStrip, 7, 3, 0xBEEF);
        assert_eq!(id.kind(), Some(ParamKind::ReturnStrip));
        assert_eq!(id.slot(), 7);
        assert_eq!(id.insert(), 3);
        assert_eq!(id.param(), 0xBEEF);

        let m = ParamId::master(strip::FADER_DB);
        assert_eq!(m.kind(), Some(ParamKind::Master));
        assert_eq!((m.slot(), m.insert(), m.param()), (0, NO_INSERT, 0));

        let max = ParamId::new(ParamKind::Master, 255, NO_INSERT, u16::MAX);
        assert_eq!(
            (max.slot(), max.insert(), max.param()),
            (255, NO_INSERT, u16::MAX)
        );
    }

    #[test]
    fn unknown_kind_bits() {
        assert_eq!(ParamId(0xF000_0000).kind(), None);
    }
}
