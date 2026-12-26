//! Insert fixtures with real parameter keys for every effect kind.
//!
//! `project` cannot depend on `engine`, so the keys and ranges of
//! `engine::effects::param_descs` are copied here; `engine/tests/param_keys.rs`
//! includes this file and asserts that the copy equals the engine tables.

use project::model::{EffectKind, InsertModel};

/// `(key, min, max)` of one insert parameter.
pub type Key = (&'static str, f32, f32);

const EQ: [Key; 14] = [
    ("hp_hz", 20.0, 2000.0),
    ("lp_hz", 1000.0, 20000.0),
    ("b1_hz", 20.0, 500.0),
    ("b1_gain_db", -24.0, 24.0),
    ("b1_q", 0.1, 10.0),
    ("b2_hz", 50.0, 2000.0),
    ("b2_gain_db", -24.0, 24.0),
    ("b2_q", 0.1, 10.0),
    ("b3_hz", 200.0, 8000.0),
    ("b3_gain_db", -24.0, 24.0),
    ("b3_q", 0.1, 10.0),
    ("b4_hz", 1000.0, 20000.0),
    ("b4_gain_db", -24.0, 24.0),
    ("b4_q", 0.1, 10.0),
];
const FILTER: [Key; 4] = [
    ("mode", 0.0, 3.0),
    ("cutoff_hz", 20.0, 20000.0),
    ("resonance", 0.0, 0.98),
    ("drive", 0.0, 1.0),
];
const COMPRESSOR: [Key; 9] = [
    ("threshold_db", -60.0, 0.0),
    ("ratio", 1.0, 20.0),
    ("attack_ms", 0.1, 200.0),
    ("release_ms", 10.0, 2000.0),
    ("knee_db", 0.0, 24.0),
    ("makeup_db", 0.0, 24.0),
    ("mix", 0.0, 1.0),
    ("key_hpf_hz", 0.0, 500.0),
    ("key_listen", 0.0, 1.0),
];
const DELAY: [Key; 4] = [
    ("time_ms", 1.0, 4000.0),
    ("feedback", 0.0, 1.0),
    ("damp_hz", 200.0, 20000.0),
    ("mix", 0.0, 1.0),
];
const REVERB: [Key; 5] = [
    ("size", 0.0, 1.0),
    ("damping", 0.0, 1.0),
    ("width", 0.0, 1.0),
    ("wet", 0.0, 1.0),
    ("dry", 0.0, 1.0),
];
const DRIVE: [Key; 5] = [
    ("mode", 0.0, 5.0),
    ("drive_db", 0.0, 36.0),
    ("tone_hz", 200.0, 20000.0),
    ("output_db", -24.0, 12.0),
    ("mix", 0.0, 1.0),
];

const CABINET: [Key; 6] = [
    ("type", 0.0, 3.0),
    ("tone", 0.0, 1.0),
    ("low_res_db", -6.0, 6.0),
    ("mix", 0.0, 1.0),
    ("output_db", -24.0, 12.0),
    ("amp", 0.0, 3.0),
];

const CHORUS: [Key; 7] = [
    ("rate_hz", 0.05, 5.0),
    ("sync", 0.0, 15.0),
    ("depth_ms", 0.0, 10.0),
    ("delay_ms", 1.0, 30.0),
    ("voices", 1.0, 4.0),
    ("stereo", 0.0, 1.0),
    ("mix", 0.0, 1.0),
];

const PHASER: [Key; 8] = [
    ("rate_hz", 0.02, 10.0),
    ("sync", 0.0, 15.0),
    ("depth_oct", 0.0, 4.0),
    ("center_hz", 100.0, 5000.0),
    ("feedback", -0.9, 0.9),
    ("stages", 0.0, 2.0),
    ("stereo", 0.0, 1.0),
    ("mix", 0.0, 1.0),
];

const TREMOLO: [Key; 5] = [
    ("rate_hz", 0.1, 20.0),
    ("sync", 0.0, 15.0),
    ("depth", 0.0, 1.0),
    ("shape", 0.0, 3.0),
    ("mode", 0.0, 1.0),
];

/// Every kind with its parameter keys, in table order.
pub const KEYS: [(EffectKind, &[Key]); 10] = [
    (EffectKind::Eq, &EQ),
    (EffectKind::Filter, &FILTER),
    (EffectKind::Compressor, &COMPRESSOR),
    (EffectKind::Delay, &DELAY),
    (EffectKind::Reverb, &REVERB),
    (EffectKind::Drive, &DRIVE),
    (EffectKind::Cabinet, &CABINET),
    (EffectKind::Chorus, &CHORUS),
    (EffectKind::Phaser, &PHASER),
    (EffectKind::Tremolo, &TREMOLO),
];

/// The keys of `kind`.
pub fn keys_of(kind: EffectKind) -> &'static [Key] {
    KEYS.iter()
        .find(|(k, _)| *k == kind)
        .map_or(&[], |(_, k)| k)
}

/// An insert of `kind` with a deterministic subset of its keys set inside
/// their ranges; `seed` picks which keys and the values.
pub fn insert_from(kind: EffectKind, seed: u32) -> InsertModel {
    let mut insert = InsertModel {
        kind,
        bypass: seed & 1 == 1,
        ..InsertModel::default()
    };
    for (i, (key, lo, hi)) in keys_of(kind).iter().enumerate() {
        let bits = seed.rotate_left(i as u32 + 1).wrapping_mul(2_654_435_761);
        if bits & 4 == 0 {
            continue;
        }
        let t = f32::from((bits >> 8) as u16 % 1001) / 1000.0;
        insert.params.insert((*key).to_string(), lo + t * (hi - lo));
    }
    insert
}
