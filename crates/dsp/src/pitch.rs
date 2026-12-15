//! Pitch conversions.

/// MIDI note number (69 = A4 = 440 Hz) to frequency in Hz. Fractional notes are allowed.
#[inline]
#[must_use]
pub fn midi_to_hz(note: f32) -> f32 {
    440.0 * ((note - 69.0) / 12.0).exp2()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_notes() {
        assert!((midi_to_hz(69.0) - 440.0).abs() < 1e-3);
        assert!((midi_to_hz(57.0) - 220.0).abs() < 1e-3);
        assert!((midi_to_hz(60.0) - 261.625_58).abs() < 1e-3);
        assert!((midi_to_hz(69.5) - 452.893).abs() < 1e-2);
    }
}
