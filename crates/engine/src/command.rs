use project::ids::ParamId;

/// UI-to-engine messages (PLAN.md 2.5). So far: live notes, panic, and
/// parameters (synth and master fader); later milestones add score, patch,
/// strip and transport commands. Anything larger than a few words is boxed so this stays <= 32 bytes.
#[derive(Debug, Clone, Copy, PartialEq)]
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
}

#[cfg(test)]
mod tests {
    #[test]
    fn command_is_small() {
        assert!(size_of::<super::Command>() <= 32);
    }
}
