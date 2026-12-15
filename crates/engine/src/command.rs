use project::ids::ParamId;

use crate::synth::SynthPatch;

/// A whole compiled patch for one track, boxed so [`Command`] stays small.
/// The engine returns the box through the garbage queue after applying it.
#[derive(Debug, Clone, PartialEq)]
pub struct PatchSwap {
    pub track: u8,
    pub patch: SynthPatch,
}

/// UI-to-engine messages (PLAN.md 2.5). So far: live notes, panic,
/// parameters (synth and master fader) and patch swaps; later milestones add
/// score, strip and transport commands. Anything larger than a few words is
/// boxed so this stays <= 32 bytes.
#[derive(Debug, Clone, PartialEq)]
pub enum Command {
    NoteOn {
        track: u8,
        pitch: u8,
        vel: u8,
    },
    NoteOff {
        track: u8,
        pitch: u8,
    },
    /// Release everything immediately (with a short fade, never a click).
    Panic,
    SetParam {
        id: ParamId,
        value: f32,
    },
    /// Replaces a track's whole patch (structural change or preset load). In
    /// order with the notes around it. Only `INSTRUMENT_TRACK` has an
    /// instrument until M8; the box is retired either way.
    SetPatch(Box<PatchSwap>),
}

#[cfg(test)]
mod tests {
    #[test]
    fn command_is_small() {
        assert!(size_of::<super::Command>() <= 32);
    }
}
