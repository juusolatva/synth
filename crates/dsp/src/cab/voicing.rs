//! Every number that decides how the cabinets sound.
//!
//! They are starting points from general knowledge of guitar speakers, not
//! fitted to or copied from any measurement or impulse response, and
//! **provisional until chosen by ear**. A song stores the type as its index in
//! [`TYPES`], so the order is permanent.

use crate::biquad::{Band, BiquadCoeffs, BiquadKind};

/// Biquads in the chain.
pub const SECTIONS: usize = 9;

/// The type of a new cabinet: the 1x12.
pub const DEFAULT_TYPE: usize = 1;

/// Mic position: the gain added to the presence peak is `.0 - .1 * tone` dB.
const MIC_PRESENCE: (f32, f32) = (1.0, 4.0);
/// Mic position: the gain of a high shelf is `.0 - .1 * tone` dB.
const MIC_SHELF_DB: (f32, f32) = (3.0, 9.0);
const MIC_SHELF_HZ: f32 = 2800.0;
const MIC_SHELF_Q: f32 = 0.707;
/// Mic position: the low-pass corner moves over this many octaves from centre
/// to edge, unchanged half way.
const MIC_LOW_PASS_OCTAVES: f32 = 0.7;

/// One peaking filter.
#[derive(Debug, Clone, Copy)]
pub struct Peak {
    pub hz: f32,
    pub db: f32,
    pub q: f32,
}

const fn peak(hz: f32, db: f32, q: f32) -> Peak {
    Peak { hz, db, q }
}

/// One cabinet type.
#[derive(Debug, Clone, Copy)]
pub struct CabType {
    /// High-pass corner and Q.
    pub high_pass: (f32, f32),
    /// The low resonance of speaker and box.
    pub resonance: Peak,
    pub low_mid: Peak,
    pub presence: Peak,
    /// Two dips where the cone breaks up.
    pub notches: [Peak; 2],
    /// Corner of the two low-pass sections.
    pub low_pass_hz: f32,
    pub low_pass_q: (f32, f32),
    /// One reflection (box or rear wave): its time and signed gain.
    pub tap_ms: f32,
    pub tap_gain: f32,
    /// Brings the types near each other in level.
    pub trim_db: f32,
}

/// 1x8 open, 1x12 open, 2x12 open and 4x12 closed.
pub const TYPES: [CabType; 4] = [
    CabType {
        high_pass: (130.0, 0.8),
        resonance: peak(170.0, 4.0, 1.6),
        low_mid: peak(850.0, 2.0, 0.8),
        presence: peak(3200.0, 4.0, 1.2),
        notches: [peak(1900.0, -4.0, 4.0), peak(4300.0, -5.0, 6.0)],
        low_pass_hz: 5200.0,
        low_pass_q: (0.6, 1.1),
        tap_ms: 0.20,
        tap_gain: -0.15,
        trim_db: -1.0,
    },
    CabType {
        high_pass: (85.0, 0.7),
        resonance: peak(110.0, 3.0, 1.4),
        low_mid: peak(450.0, -2.5, 0.8),
        presence: peak(2600.0, 4.0, 1.1),
        notches: [peak(1500.0, -3.0, 4.0), peak(3800.0, -4.0, 6.0)],
        low_pass_hz: 5500.0,
        low_pass_q: (0.54, 1.31),
        tap_ms: 0.30,
        tap_gain: -0.18,
        trim_db: 0.25,
    },
    CabType {
        high_pass: (75.0, 0.8),
        resonance: peak(100.0, 3.5, 1.6),
        low_mid: peak(550.0, -2.0, 0.9),
        presence: peak(2400.0, 3.5, 1.0),
        notches: [peak(1700.0, -2.5, 3.0), peak(3400.0, -5.0, 7.0)],
        low_pass_hz: 5800.0,
        low_pass_q: (0.54, 1.31),
        tap_ms: 0.40,
        tap_gain: -0.20,
        trim_db: 0.14,
    },
    CabType {
        high_pass: (70.0, 1.0),
        resonance: peak(120.0, 5.0, 1.8),
        low_mid: peak(420.0, -3.5, 0.8),
        presence: peak(2200.0, 4.0, 1.0),
        notches: [peak(1300.0, -2.0, 3.0), peak(3600.0, -6.0, 7.0)],
        low_pass_hz: 4800.0,
        low_pass_q: (0.54, 1.31),
        tap_ms: 0.45,
        tap_gain: 0.20,
        trim_db: -1.73,
    },
];

/// The knobs that shape the filters.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Knobs {
    /// Mic position: 0 = centre of the cone (bright), 1 = edge (dark).
    pub tone: f32,
    /// Added to the low resonance, in dB.
    pub res_db: f32,
}

impl Knobs {
    pub const DEFAULT: Self = Self {
        tone: 0.35,
        res_db: 0.0,
    };
}

/// The filters of `t` at `knobs`. Allocation free.
#[must_use]
pub fn designs(t: &CabType, knobs: Knobs, sample_rate: f32) -> [BiquadCoeffs; SECTIONS] {
    let design = |kind, freq_hz, q| {
        let band = Band {
            sample_rate,
            freq_hz,
            q,
        };
        BiquadCoeffs::design(kind, band)
    };
    let peaking = |p: Peak, add_db: f32| {
        let gain_db = p.db + add_db;
        design(BiquadKind::Peaking { gain_db }, p.hz, p.q)
    };
    let tone = knobs.tone.clamp(0.0, 1.0);
    let lp_hz = t.low_pass_hz * (MIC_LOW_PASS_OCTAVES * (0.5 - tone)).exp2();
    let shelf = BiquadKind::HighShelf {
        gain_db: MIC_SHELF_DB.0 - MIC_SHELF_DB.1 * tone,
    };
    [
        design(BiquadKind::HighPass, t.high_pass.0, t.high_pass.1),
        peaking(t.resonance, knobs.res_db),
        peaking(t.low_mid, 0.0),
        peaking(t.presence, MIC_PRESENCE.0 - MIC_PRESENCE.1 * tone),
        peaking(t.notches[0], 0.0),
        peaking(t.notches[1], 0.0),
        design(shelf, MIC_SHELF_HZ, MIC_SHELF_Q),
        design(BiquadKind::LowPass, lp_hz, t.low_pass_q.0),
        design(BiquadKind::LowPass, lp_hz, t.low_pass_q.1),
    ]
}
