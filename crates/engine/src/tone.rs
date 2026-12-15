//! M1 test tone: one sine voice with click-free gating. Replaced by the
//! polyphonic `SynthInstrument` in M2.

use dsp::osc::SineOsc;
use dsp::pitch::midi_to_hz;
use dsp::smoothed::Smoothed;
use dsp::{BLOCK, StereoBuf};

/// Peak level of a full-velocity note, about -12 dBFS (PLAN.md 5.6).
const LEVEL: f32 = 0.25;
/// Amplitude fade time constant: short enough to feel instant, long enough not to click.
const FADE_S: f32 = 0.004;

#[derive(Debug)]
pub(crate) struct TestTone {
    osc: SineOsc,
    amp: Smoothed,
    pitch: Option<u8>,
}

impl TestTone {
    pub(crate) fn new(sample_rate: f32) -> Self {
        Self {
            osc: SineOsc::new(sample_rate),
            amp: Smoothed::new(0.0, FADE_S, sample_rate),
            pitch: None,
        }
    }

    /// A new note glides the pitch instantly (phase-continuous) and fades the level.
    pub(crate) fn note_on(&mut self, pitch: u8, vel: u8) {
        if self.amp.value() == 0.0 {
            self.osc.reset_phase(); // start from a zero crossing when silent
        }
        self.osc.set_freq(midi_to_hz(f32::from(pitch.min(127))));
        self.amp.set_target(LEVEL * f32::from(vel.min(127)) / 127.0);
        self.pitch = Some(pitch);
    }

    pub(crate) fn note_off(&mut self, pitch: u8) {
        if self.pitch == Some(pitch) {
            self.release();
        }
    }

    pub(crate) fn release(&mut self) {
        self.amp.set_target(0.0);
        self.pitch = None;
    }

    pub(crate) fn render(&mut self, out: &mut StereoBuf) {
        for i in 0..BLOCK {
            let s = self.osc.next_sample() * self.amp.next_value();
            out.l[i] = s;
            out.r[i] = s;
        }
    }
}
