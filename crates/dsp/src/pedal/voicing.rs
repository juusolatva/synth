//! Every number of the three pedals that is meant to be chosen by ear. None of
//! them has been chosen yet: they are starting points from memory of the usual
//! circuits, not measured or checked against a source, so nothing should pin
//! their sound.

/// Overdrive: how far the negative half bends compared with the positive.
pub(super) const OVERDRIVE_NEG_KNEE: f64 = 0.7;
/// Distortion: half the width of the quadratic knee around the clip level 1.
pub(super) const DISTORTION_KNEE: f64 = 0.15;
/// Fuzz: the input below this gives nothing, which cuts decaying notes off.
pub(super) const FUZZ_GAP: f64 = 0.5;
/// Fuzz: where the two halves clip. Unequal for even harmonics.
pub(super) const FUZZ_TOP: f64 = 1.0;
pub(super) const FUZZ_BOTTOM: f64 = 0.6;

/// The low-pass after the shaper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PostFilter {
    OnePole { hz: f32 },
    Biquad { hz: f32, q: f32 },
}

/// The gains and filter corners around one shaper.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Voicing {
    /// Gain into the shaper on top of the drive.
    pub gain: f32,
    /// Gain on the wet output, the same at every drive.
    pub trim: f32,
    /// Corner of the one-pole high-pass before the shaper.
    pub pre_hp_hz: f32,
    /// How much of the unfiltered input goes into the shaper beside it.
    pub bleed: f32,
    pub post: PostFilter,
    /// Corner of the DC blocker at the end.
    pub dc_hz: f32,
}

pub(super) const OVERDRIVE: Voicing = Voicing {
    gain: 1.0,
    trim: 1.0,
    pre_hp_hz: 720.0,
    bleed: 0.2,
    post: PostFilter::OnePole { hz: 3500.0 },
    dc_hz: 15.0,
};

pub(super) const DISTORTION: Voicing = Voicing {
    gain: 4.0,
    trim: 1.0,
    pre_hp_hz: 100.0,
    bleed: 0.0,
    post: PostFilter::Biquad { hz: 5000.0, q: 0.7 },
    dc_hz: 15.0,
};

pub(super) const FUZZ: Voicing = Voicing {
    gain: 8.0,
    trim: 1.0,
    pre_hp_hz: 40.0,
    bleed: 0.0,
    post: PostFilter::OnePole { hz: 4000.0 },
    dc_hz: 15.0,
};
