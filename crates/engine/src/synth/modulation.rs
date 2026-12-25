//! What moves a voice's sound over a note: the LFO with its fade-in, the
//! filter and pitch envelopes and the tremolo ramp (PLAN.md 3.5, 3.6).
//!
//! The sums keep their order of terms: `f32` addition is not associative, and
//! an old song has to sound bit for bit as it did.

use dsp::adsr::{Adsr, AdsrParams};
use dsp::lfo::Lfo;

use super::voice::BlockParams;

/// The LFO's noise seeds differ from the voice noise seeds (the voice index).
const LFO_SEED_OFFSET: u32 = 0x100;
/// `ln(1000)`: the pitch envelope is 60 dB down after its decay time.
const PITCH_ENV_RATE: f32 = 6.908;

/// What the note itself brings to the modulation.
#[derive(Debug, Clone, Copy)]
pub(super) struct Played {
    /// The glide position, as a fractional MIDI note.
    pub(super) pitch: f32,
    /// Velocity 0..1.
    pub(super) velocity: f32,
}

#[derive(Debug)]
pub(super) struct Modulation {
    pub(super) filter_env: Adsr,
    /// The pitch envelope at the last control tick, in semitones.
    pitch_env_now: f32,
    lfo: Lfo,
    /// The LFO output (after the fade) at the last control tick.
    lfo_value: f32,
    /// Seconds since the note started, for the LFO fade-in.
    fade_elapsed_s: f32,
    /// Tremolo gain now, its target at the last tick (reached at the next) and
    /// its change per frame.
    trem: f32,
    trem_target: f32,
    trem_step: f32,
    sample_rate: f32,
}

impl Modulation {
    pub(super) fn new(index: u32, filter_env: AdsrParams, sample_rate: f32) -> Self {
        Self {
            filter_env: Adsr::new(filter_env, sample_rate),
            pitch_env_now: 0.0,
            lfo: Lfo::new(index.wrapping_add(LFO_SEED_OFFSET)),
            lfo_value: 0.0,
            fade_elapsed_s: 0.0,
            trem: 1.0,
            trem_target: 1.0,
            trem_step: 0.0,
            sample_rate,
        }
    }

    /// Before a note from silence. The LFO runs on unless it retriggers.
    pub(super) fn reset(&mut self) {
        self.filter_env.reset();
        self.lfo_value = 0.0;
        self.trem = 1.0;
        self.trem_target = 1.0;
        self.trem_step = 0.0;
    }

    /// A new attack.
    pub(super) fn retrigger(&mut self, bp: &BlockParams) {
        self.filter_env.note_on();
        self.pitch_env_now = bp.pitch_env_semis;
        self.fade_elapsed_s = 0.0;
        if bp.lfo.retrigger {
            self.lfo.reset();
        }
    }

    pub(super) fn set_wave(&mut self, bp: &BlockParams) {
        self.lfo.set_wave(bp.lfo.wave);
    }

    /// The control tick: the pitch envelope, the LFO and the tremolo ramp over
    /// the `span` frames up to the next tick.
    pub(super) fn tick(&mut self, bp: &BlockParams, span: usize) {
        let dt_s = span as f32 / self.sample_rate;
        let fade = if bp.lfo.fade_s > 0.0 {
            (self.fade_elapsed_s / bp.lfo.fade_s).min(1.0)
        } else {
            1.0
        };
        if bp.pitch_env_semis != 0.0 {
            // Before the clock advances: the first tick has the full amount.
            let fallen = PITCH_ENV_RATE * self.fade_elapsed_s / bp.pitch_env_decay_s;
            self.pitch_env_now = bp.pitch_env_semis * (-fallen).exp();
        }
        self.fade_elapsed_s += dt_s;
        let lfo_raw = self.lfo.next(bp.lfo.rate_hz, dt_s);
        self.lfo_value = lfo_raw * fade;
        // Tremolo gain: linear from the last tick's value to this one's.
        self.trem = self.trem_target;
        // The fade scales the depth (not the LFO), so a fading-in tremolo
        // starts at full level.
        self.trem_target = 1.0 - bp.routing.lfo_to_amp * fade * (0.5 + 0.5 * lfo_raw);
        self.trem_step = (self.trem_target - self.trem) / span as f32;
    }

    /// One frame further along the tremolo ramp, between two ticks.
    #[inline]
    pub(super) fn step_trem(&mut self) {
        self.trem += self.trem_step;
    }

    /// The tremolo gain of the current frame.
    #[inline]
    pub(super) fn trem(&self) -> f32 {
        self.trem
    }

    pub(super) fn fade_elapsed_s(&self) -> f32 {
        self.fade_elapsed_s
    }

    /// The note the oscillators play at the glide position `glide`, and how far
    /// an oscillator of fixed frequency moves, both with the vibrato and the
    /// pitch envelope.
    pub(super) fn pitch(&self, bp: &BlockParams, glide: f32) -> (f32, f32) {
        let vibrato = self.lfo_value * bp.routing.lfo_to_pitch_semis;
        let mut pitch = glide + vibrato;
        let mut offset = vibrato;
        if bp.pitch_env_semis != 0.0 {
            pitch += self.pitch_env_now;
            offset += self.pitch_env_now;
        }
        (pitch, offset)
    }

    /// Pulse width of oscillator `k` at frame `i`, with the LFO. The
    /// oscillator clamps it.
    pub(super) fn pulse_width(&self, bp: &BlockParams, k: usize, i: usize) -> f32 {
        bp.pulse_widths[k].at(i) + self.lfo_value * bp.routing.lfo_to_pw
    }

    /// The filter cutoff as `log2(hz)` at frame `i` of the note `played`.
    pub(super) fn cutoff_oct(&self, bp: &BlockParams, i: usize, played: Played) -> f32 {
        let r = &bp.routing;
        bp.cutoff_oct.at(i)
            + self.filter_env.level() * r.filter_env_oct
            + self.lfo_value * r.lfo_to_cutoff_oct
            + bp.keytrack * (played.pitch - 60.0) / 12.0
            + played.velocity * r.vel_to_cutoff_oct
    }
}
