//! One synth voice: three oscillators, white noise, a filter with its
//! envelope, an LFO, an amp envelope, glide and velocity (PLAN.md 3.2, 3.5, 3.6).

use std::ops::Range;

use dsp::adsr::{Adsr, AdsrParams, MIN_ATTACK_S, MIN_RELEASE_S, Stage};
use dsp::lfo::Lfo;
use dsp::noise::WhiteNoise;
use dsp::osc::{Osc, Waveform};
use dsp::pitch::midi_to_hz;
use dsp::smoothed::Smoothed;
use dsp::svf::{FilterMode, Svf};
use dsp::{BLOCK, StereoBuf};

use super::noise_fm::{FmState, NoiseFm};
use super::patch::{FixedRouting, LfoSettings, OSCS};

/// Oscillator frequencies, the glide, the LFO, the filter coefficients and the
/// tremolo ramp update every this many frames.
pub(crate) const CONTROL_FRAMES: usize = 16;
/// Velocity changes on a sounding voice (steal, retrigger) glide over this.
const VEL_SMOOTH_S: f32 = 0.005;
/// Full-range release time of panic and all-notes-off.
pub(crate) const PANIC_RELEASE_S: f32 = 0.03;
/// Full-range release time of a choked drum voice.
pub(crate) const CHOKE_S: f32 = 0.005;
/// The LFO's noise seeds differ from the voice noise seeds (the voice index).
const LFO_SEED_OFFSET: u32 = 0x100;
/// Sound sources with a level envelope: the oscillators, then the noise.
pub(crate) const SOURCES: usize = OSCS + 1;
/// `ln(1000)`: the pitch envelope is 60 dB down after its decay time.
const PITCH_ENV_RATE: f32 = 6.908;

/// The level envelope settings of the sources.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct LevelSettings {
    /// Level decay per source (0 = off).
    pub(crate) decays_s: [f32; SOURCES],
    /// Time the noise stays full before its decay (0 = none).
    pub(crate) noise_hold_s: f32,
    /// Attack time of the noise envelope (0 = the shortest, as the others).
    pub(crate) noise_attack_s: f32,
}

impl LevelSettings {
    /// Whether source `k` gets an envelope that it did not have in `old`.
    fn turns_on(&self, k: usize, old: &Self) -> bool {
        old.decays_s[k] == 0.0 && self.decays_s[k] > 0.0
    }

    /// The one-shot envelope of each source: an attack and a decay to silence.
    fn envelopes(&self) -> [AdsrParams; SOURCES] {
        std::array::from_fn(|k| AdsrParams {
            attack_s: if k == OSCS {
                self.noise_attack_s.max(MIN_ATTACK_S)
            } else {
                MIN_ATTACK_S
            },
            decay_s: self.decays_s[k],
            sustain: 0.0,
            release_s: MIN_RELEASE_S,
        })
    }
}

/// Holds the noise level envelope at its peak between attack and decay.
#[derive(Debug, Default)]
struct Hold {
    /// The length of the hold.
    frames: u32,
    /// Frames held since the last attack; the maximum once the decay runs, so
    /// a longer hold set later does not stop it.
    held: u32,
}

impl Hold {
    fn set(&mut self, hold_s: f32, sample_rate: f32) {
        self.frames = (hold_s * sample_rate).round() as u32;
    }

    fn restart(&mut self) {
        self.held = 0;
    }

    /// The next frame of `env`, which stays at its peak while held.
    #[inline]
    fn next(&mut self, env: &mut Adsr) -> f32 {
        if env.stage() == Stage::Decay {
            if self.held < self.frames {
                self.held += 1;
                return env.level();
            }
            self.held = u32::MAX;
        }
        env.next_value()
    }
}

/// What every voice of an instrument is built with.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VoiceConfig {
    /// Amp and filter envelope.
    pub(crate) envs: [AdsrParams; 2],
    pub(crate) levels: LevelSettings,
    pub(crate) glide_s: f32,
    pub(crate) sample_rate: f32,
}

/// A per-block linear ramp: the value at frame `i` is `start + step * i`.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct Ramp {
    pub(crate) start: f32,
    pub(crate) step: f32,
}

impl Ramp {
    pub(crate) fn new(start: f32, end: f32) -> Self {
        Self {
            start,
            step: (end - start) / BLOCK as f32,
        }
    }

    #[inline]
    pub(crate) fn at(self, i: usize) -> f32 {
        self.start + self.step * i as f32
    }

    /// Exactly zero over the whole block, so the source can be skipped.
    fn is_silent(self) -> bool {
        self.start == 0.0 && self.step == 0.0
    }
}

/// Everything a voice needs from the instrument for one block (or the part of
/// it after a parameter event).
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct BlockParams {
    pub(crate) waves: [Waveform; OSCS],
    /// Smoothed like the levels: the DC-free pulse moves both its levels and
    /// an edge when the width changes, so a jump would click.
    pub(crate) pulse_widths: [Ramp; OSCS],
    /// `semis + cents / 100` per oscillator.
    pub(crate) detune: [f32; OSCS],
    /// Fixed frequency per oscillator (0 = follow the note).
    pub(crate) fixed_hz: [f32; OSCS],
    /// Whether each source (oscillators, then noise) has a level envelope.
    pub(crate) env_on: [bool; SOURCES],
    pub(crate) noise_fm: NoiseFm,
    pub(crate) pitch_env_semis: f32,
    pub(crate) pitch_env_decay_s: f32,
    /// Oscillator levels, then the noise level.
    pub(crate) levels: [Ramp; OSCS + 1],
    pub(crate) out_l: Ramp,
    pub(crate) out_r: Ramp,
    /// Base cutoff as `log2(cutoff_hz)` (smoothed in octaves), and resonance.
    pub(crate) cutoff_oct: Ramp,
    pub(crate) resonance: Ramp,
    pub(crate) filter_mode: FilterMode,
    pub(crate) keytrack: f32,
    pub(crate) drive: f32,
    pub(crate) lfo: LfoSettings,
    pub(crate) routing: FixedRouting,
}

/// A source's sample under its level envelope, if it has one.
#[inline]
fn shaped(sample: f32, env_on: bool, env: f32) -> f32 {
    if env_on { sample * env } else { sample }
}

#[derive(Debug)]
pub(crate) struct Voice {
    oscs: [Osc; OSCS],
    noise: WhiteNoise,
    fm_state: FmState,
    env: Adsr,
    filter: Svf,
    filter_env: Adsr,
    /// One-shot level envelopes of the sources.
    level_envs: [Adsr; SOURCES],
    noise_hold: Hold,
    /// The pitch envelope at the last control tick, in semitones.
    pitch_env_now: f32,
    lfo: Lfo,
    /// The LFO output (after the fade) at the last control tick.
    lfo_value: f32,
    /// The voice started from idle and has not had its first control tick.
    fresh: bool,
    /// Seconds since the note started, for the LFO fade-in.
    fade_elapsed_s: f32,
    /// Note velocity 0..1, kept by legato note changes.
    vel_norm: f32,
    /// Tremolo gain now, its target at the last tick (reached at the next) and
    /// its change per frame.
    trem: f32,
    trem_target: f32,
    trem_step: f32,
    /// The MIDI note this voice plays (or last played).
    note: u8,
    /// The key is held (note-on seen, note-off not yet).
    gate: bool,
    /// Note-on order, for stealing the oldest voice.
    age: u64,
    /// Current pitch as a fractional MIDI note, stepped once per control tick.
    pitch: Smoothed,
    vel_gain: Smoothed,
    sample_rate: f32,
}

impl Voice {
    pub(crate) fn new(index: u32, config: &VoiceConfig) -> Self {
        let VoiceConfig {
            envs,
            levels,
            glide_s,
            sample_rate,
        } = *config;
        let mut noise_hold = Hold::default();
        noise_hold.set(levels.noise_hold_s, sample_rate);
        Self {
            oscs: std::array::from_fn(|_| Osc::new(sample_rate)),
            noise: WhiteNoise::new(index),
            fm_state: FmState::default(),
            env: Adsr::new(envs[0], sample_rate),
            filter: Svf::new(sample_rate),
            filter_env: Adsr::new(envs[1], sample_rate),
            level_envs: levels.envelopes().map(|p| Adsr::new(p, sample_rate)),
            noise_hold,
            pitch_env_now: 0.0,
            lfo: Lfo::new(index.wrapping_add(LFO_SEED_OFFSET)),
            lfo_value: 0.0,
            fresh: false,
            fade_elapsed_s: 0.0,
            vel_norm: 0.0,
            trem: 1.0,
            trem_target: 1.0,
            trem_step: 0.0,
            note: 0,
            gate: false,
            age: 0,
            pitch: Smoothed::new(60.0, glide_s, sample_rate / CONTROL_FRAMES as f32),
            vel_gain: Smoothed::new(0.0, VEL_SMOOTH_S, sample_rate),
            sample_rate,
        }
    }

    pub(crate) fn note(&self) -> u8 {
        self.note
    }

    pub(crate) fn gate(&self) -> bool {
        self.gate
    }

    pub(crate) fn age(&self) -> u64 {
        self.age
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.env.is_idle()
    }

    pub(crate) fn is_releasing(&self) -> bool {
        self.env.is_releasing()
    }

    pub(crate) fn level(&self) -> f32 {
        self.env.level()
    }

    #[cfg(test)]
    pub(crate) fn stage(&self) -> dsp::adsr::Stage {
        self.env.stage()
    }

    #[cfg(test)]
    pub(crate) fn pitch(&self) -> f32 {
        self.pitch.value()
    }

    #[cfg(test)]
    pub(crate) fn pitch_target(&self) -> f32 {
        self.pitch.target()
    }

    #[cfg(test)]
    pub(crate) fn filter_env_params(&self) -> AdsrParams {
        self.filter_env.params()
    }

    #[cfg(test)]
    pub(crate) fn filter_env_level(&self) -> f32 {
        self.filter_env.level()
    }

    #[cfg(test)]
    pub(crate) fn filter_env_stage(&self) -> dsp::adsr::Stage {
        self.filter_env.stage()
    }

    /// The tremolo gain applied to the last rendered frame.
    #[cfg(test)]
    pub(crate) fn trem(&self) -> f32 {
        self.trem
    }

    #[cfg(test)]
    pub(crate) fn fade_elapsed_s(&self) -> f32 {
        self.fade_elapsed_s
    }

    #[cfg(test)]
    pub(crate) fn osc_freq(&self, k: usize) -> f32 {
        self.oscs[k].freq()
    }

    pub(crate) fn set_env(&mut self, params: AdsrParams) {
        self.env.set_params(params);
    }

    pub(crate) fn set_filter_env(&mut self, params: AdsrParams) {
        self.filter_env.set_params(params);
    }

    /// Switches the level envelopes from the settings `old` to `levels`. A
    /// source without an envelope sounds at full level, so one turned on while
    /// it sounds decays from there: starting at zero would click.
    pub(crate) fn set_level_envs(&mut self, old: LevelSettings, levels: LevelSettings) {
        let sounding = !self.is_idle() && self.fade_elapsed_s > 0.0;
        for (k, params) in levels.envelopes().into_iter().enumerate() {
            let env = &mut self.level_envs[k];
            env.set_params(params);
            if sounding && levels.turns_on(k, &old) {
                env.start_decay();
            }
        }
        self.noise_hold.set(levels.noise_hold_s, self.sample_rate);
    }

    pub(crate) fn set_glide(&mut self, glide_s: f32, sample_rate: f32) {
        self.pitch
            .set_time(glide_s, sample_rate / CONTROL_FRAMES as f32);
    }

    /// Starts a note. The envelope attacks from its current level, so a steal
    /// or retrigger never jumps. A voice that was silent starts its
    /// oscillators at phase 0 (a zero crossing) and takes the pitch directly.
    pub(crate) fn start(
        &mut self,
        note: u8,
        vel_gain: f32,
        vel_norm: f32,
        age: u64,
        glide: bool,
        bp: &BlockParams,
    ) {
        if self.env.is_idle() {
            for o in &mut self.oscs {
                o.reset_phase();
            }
            // Everything that carries state from the last note starts clean.
            self.filter.reset();
            self.fm_state = FmState::default();
            self.filter_env.reset();
            self.level_envs.iter_mut().for_each(Adsr::reset);
            self.lfo_value = 0.0;
            self.trem = 1.0;
            self.trem_target = 1.0;
            self.trem_step = 0.0;
            self.fresh = true;
            self.vel_gain.snap(vel_gain);
            self.pitch.snap(f32::from(note));
        } else {
            self.vel_gain.set_target(vel_gain);
            self.set_pitch(note, glide);
        }
        self.note = note;
        self.gate = true;
        self.age = age;
        self.vel_norm = vel_norm;
        self.retrigger(bp);
        self.update_freqs(bp);
    }

    /// A new attack: the envelopes, the LFO fade and (if set) the LFO phase.
    fn retrigger(&mut self, bp: &BlockParams) {
        self.env.note_on();
        self.filter_env.note_on();
        self.level_envs.iter_mut().for_each(Adsr::note_on);
        self.noise_hold.restart();
        self.pitch_env_now = bp.pitch_env_semis;
        self.fade_elapsed_s = 0.0;
        if bp.lfo.retrigger {
            self.lfo.reset();
        }
    }

    /// Mono: moves to another note while the key gate stays on. With `retrigger`
    /// the envelope attacks again (from its current level).
    pub(crate) fn change_note(&mut self, note: u8, glide: bool, retrigger: bool, bp: &BlockParams) {
        self.note = note;
        self.gate = true;
        self.set_pitch(note, glide);
        if retrigger {
            self.retrigger(bp);
        }
        self.update_freqs(bp);
    }

    fn set_pitch(&mut self, note: u8, glide: bool) {
        if glide {
            self.pitch.set_target(f32::from(note));
        } else {
            self.pitch.snap(f32::from(note));
        }
    }

    pub(crate) fn release(&mut self) {
        self.gate = false;
        self.env.note_off();
        self.filter_env.note_off();
    }

    /// Quick release for panic and all-notes-off.
    pub(crate) fn kill(&mut self) {
        self.fade_out(PANIC_RELEASE_S);
    }

    /// Cut off by another drum hit.
    pub(crate) fn choke(&mut self) {
        self.fade_out(CHOKE_S);
    }

    fn fade_out(&mut self, time_s: f32) {
        self.gate = false;
        self.env.fast_release(time_s);
        self.filter_env.fast_release(time_s);
    }

    /// Takes the key off a one-shot: the envelopes run on as they are.
    pub(crate) fn lift_gate(&mut self) {
        self.gate = false;
    }

    /// Recomputes oscillator frequencies from the current pitch, the LFO and
    /// the pitch envelope. A fixed oscillator takes the last two only.
    pub(crate) fn update_freqs(&mut self, bp: &BlockParams) {
        let vibrato = self.lfo_value * bp.routing.lfo_to_pitch_semis;
        let mut pitch = self.pitch.value() + vibrato;
        let mut offset = vibrato;
        if bp.pitch_env_semis != 0.0 {
            pitch += self.pitch_env_now;
            offset += self.pitch_env_now;
        }
        for ((o, d), fixed) in self.oscs.iter_mut().zip(bp.detune).zip(bp.fixed_hz) {
            if fixed > 0.0 {
                o.set_freq(fixed * (offset / 12.0).exp2());
            } else {
                o.set_freq(midi_to_hz(pitch + d));
            }
        }
    }

    /// Pulse width of oscillator `k` at frame `i`, with the LFO. The
    /// oscillator clamps it.
    fn pulse_width(&self, bp: &BlockParams, k: usize, i: usize) -> f32 {
        bp.pulse_widths[k].at(i) + self.lfo_value * bp.routing.lfo_to_pw
    }

    /// The control tick at frame `i`: glide, LFO, pitch, pulse width, filter
    /// coefficients and the tremolo ramp. The ramp spans `span` frames, up to
    /// the next tick on the 16-frame grid, and the LFO and fade clock advance
    /// by the same span (a voice started mid-grid gets a short first tick).
    fn tick(&mut self, bp: &BlockParams, i: usize, span: usize) {
        let dt_s = span as f32 / self.sample_rate;
        if !self.pitch.is_settled() {
            self.pitch.next_value();
        }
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
        self.update_freqs(bp);
        for k in 0..OSCS {
            let pw = self.pulse_width(bp, k, i);
            self.oscs[k].set_pulse_width(pw);
        }
        let r = &bp.routing;
        let cutoff_oct = bp.cutoff_oct.at(i)
            + self.filter_env.level() * r.filter_env_oct
            + self.lfo_value * r.lfo_to_cutoff_oct
            + bp.keytrack * (self.pitch.value() - 60.0) / 12.0
            + self.vel_norm * r.vel_to_cutoff_oct;
        self.filter
            .set(cutoff_oct.exp2(), bp.resonance.at(i).clamp(0.0, 1.0));
        // Tremolo gain: linear from the last tick's value to this one's.
        self.trem = self.trem_target;
        // The fade scales the depth (not the LFO), so a fading-in tremolo
        // starts at full level.
        self.trem_target = 1.0 - r.lfo_to_amp * fade * (0.5 + 0.5 * lfo_raw);
        self.trem_step = (self.trem_target - self.trem) / span as f32;
    }

    /// The next value of each source's level envelope (1 without one). An
    /// envelope keeps time while its source is turned down.
    #[inline]
    fn next_level_envs(&mut self, env_on: [bool; SOURCES]) -> [f32; SOURCES] {
        let mut envs = [1.0; SOURCES];
        let sources = envs.iter_mut().zip(&mut self.level_envs).zip(env_on);
        for (k, ((g, env), on)) in sources.enumerate() {
            if on {
                *g = if k == OSCS {
                    self.noise_hold.next(env)
                } else {
                    env.next_value()
                };
            }
        }
        envs
    }

    /// The oscillators and noise at frame `i`, under their level envelopes.
    #[inline]
    fn mix_sources(&mut self, bp: &BlockParams, active: &[bool; SOURCES], i: usize) -> f32 {
        let envs = self.next_level_envs(bp.env_on);
        // One noise sample per frame, for the source and the pitch noise.
        let fm_on = bp.noise_fm.is_on();
        let white = if active[OSCS] || fm_on {
            self.noise.next_sample()
        } else {
            0.0
        };
        let bend = fm_on.then(|| self.fm_state.bend(bp.noise_fm, white));
        let mut s = 0.0;
        for (k, o) in self.oscs.iter_mut().enumerate() {
            if active[k] {
                let x = match bend {
                    Some(bend) => o.next_bent(bend),
                    None => o.next_sample(),
                };
                s += shaped(x * bp.levels[k].at(i), bp.env_on[k], envs[k]);
            }
        }
        if active[OSCS] {
            let noise = white * bp.levels[OSCS].at(i);
            s += shaped(noise, bp.env_on[OSCS], envs[OSCS]);
        }
        s
    }

    /// Adds frames `range` of this voice into `out`.
    pub(crate) fn render(&mut self, bp: &BlockParams, out: &mut StereoBuf, range: Range<usize>) {
        if self.env.is_idle() {
            return;
        }
        self.filter.set_mode(bp.filter_mode);
        self.filter.set_drive(bp.drive);
        self.lfo.set_wave(bp.lfo.wave);
        for (k, o) in self.oscs.iter_mut().enumerate() {
            o.set_wave(bp.waves[k]);
        }
        for k in 0..OSCS {
            let pw = self.pulse_width(bp, k, range.start);
            self.oscs[k].set_pulse_width(pw);
        }
        let active: [bool; SOURCES] = std::array::from_fn(|k| !bp.levels[k].is_silent());
        for i in range {
            let phase = i % CONTROL_FRAMES;
            if phase == 0 || self.fresh {
                // A voice that started mid-grid gets its first tick right
                // away, so no frame uses coefficients from an earlier note.
                self.fresh = false;
                self.tick(bp, i, CONTROL_FRAMES - phase);
            } else {
                self.trem += self.trem_step;
            }
            let s = self.mix_sources(bp, &active, i);
            self.filter_env.next_value();
            let s = self.filter.process(s);
            let v = s * self.env.next_value() * self.vel_gain.next_value() * self.trem;
            out.l[i] += v * bp.out_l.at(i);
            out.r[i] += v * bp.out_r.at(i);
            if self.env.is_idle() {
                self.gate = false;
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::super::patch::SynthPatch;
    use super::super::runtime::PatchRuntime;
    use super::*;

    #[test]
    fn a_note_from_idle_starts_with_clean_pitch_noise() {
        let patch = SynthPatch {
            noise_fm_depth: 0.2,
            ..SynthPatch::sine()
        };
        let mut runtime = PatchRuntime::new(48_000.0, patch);
        runtime.start_ramps();
        let mut voice = runtime.voice(0);
        let mut out = StereoBuf::default();
        voice.start(60, 1.0, 1.0, 0, false, &runtime.bp);
        voice.render(&runtime.bp, &mut out, 0..BLOCK);
        assert_ne!(voice.fm_state, FmState::default());
        voice.kill();
        while !voice.is_idle() {
            voice.render(&runtime.bp, &mut out, 0..BLOCK);
        }
        voice.start(60, 1.0, 1.0, 1, false, &runtime.bp);
        assert_eq!(voice.fm_state, FmState::default());
    }

    #[test]
    fn ramp_ends_exactly_on_the_next_block_start() {
        let r = Ramp::new(0.25, 1.0);
        assert_eq!(r.at(0), 0.25);
        assert!((r.at(BLOCK / 2) - 0.625).abs() < 1e-6);
        assert!((r.at(BLOCK) - 1.0).abs() < 1e-6);
        assert!(Ramp::new(0.0, 0.0).is_silent() && !Ramp::new(0.0, 0.1).is_silent());
    }
}
