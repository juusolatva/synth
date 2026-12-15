//! Fixed-size planar stereo block buffer (PLAN.md 2.2).

/// Frames per internal control block.
pub const BLOCK: usize = 64;

/// One block of planar stereo audio. Interleaving happens only at the device edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StereoBuf {
    pub l: [f32; BLOCK],
    pub r: [f32; BLOCK],
}

impl StereoBuf {
    pub const SILENT: Self = Self {
        l: [0.0; BLOCK],
        r: [0.0; BLOCK],
    };

    pub fn clear(&mut self) {
        *self = Self::SILENT;
    }
}

impl Default for StereoBuf {
    fn default() -> Self {
        Self::SILENT
    }
}
