//! A patch as it plays: the smoothed gains, the block parameters and the way a
//! new patch reaches a set of voices. Each sound of an instrument has one.
//! Also how the instruments built on it split a block at its events.

use dsp::smoothed::Smoothed;
use dsp::unison::Stack;
use dsp::{BLOCK, StereoBuf};
use project::patch::{NoiseKind, SoundModel};

use super::VOICE_GAIN;
use super::matrix::Matrix;
use super::noise_fm::NoiseFm;
use super::patch::{OSCS, SynthPatch};
use super::sources::LevelSettings;
use super::voice::{BlockParams, Ramp, Voice, VoiceConfig};
use crate::instrument::{Instrument, TimedEvent};

/// Time constant of level, pan and trim changes (applied per block).
const GAIN_SMOOTH_S: f32 = 0.010;

/// Values that change smoothly: oscillator levels, noise, left and right
/// output (pan, trim and [`VOICE_GAIN`] folded in), pulse widths, then the base
/// cutoff (in octaves) and resonance. Stepped once per block and ramped
/// linearly within it.
const GAINS: usize = OSCS + 3 + OSCS + 2;
const PW_INDEX: usize = OSCS + 3;
const CUTOFF_INDEX: usize = PW_INDEX + OSCS;

/// An instrument that renders a block in parts, between its events.
pub(crate) trait BlockRender: Instrument {
    /// Steps the smoothers once, for the whole block.
    fn start_ramps(&mut self);
    /// Adds frames `from..to` of every voice into `out`.
    fn render_range(&mut self, out: &mut StereoBuf, from: usize, to: usize);
}

/// Renders one block. Frame-0 events go first, so parameter changes there
/// shape this block's ramps; later events split the block at their frames.
pub(crate) fn render_block(
    inst: &mut impl BlockRender,
    events: &[TimedEvent],
    out: &mut StereoBuf,
) {
    let mut rest = events;
    while let Some((e, tail)) = rest.split_first() {
        if e.frame != 0 {
            break;
        }
        inst.handle(e.event);
        rest = tail;
    }
    inst.start_ramps();
    let mut pos = 0;
    for e in rest {
        let at = usize::from(e.frame).clamp(pos, BLOCK);
        inst.render_range(out, pos, at);
        inst.handle(e.event);
        pos = at;
    }
    inst.render_range(out, pos, BLOCK);
}

#[derive(Debug)]
pub struct PatchRuntime {
    sample_rate: f32,
    pub(crate) patch: SynthPatch,
    gains: [Smoothed; GAINS],
    pub(crate) bp: BlockParams,
}

impl PatchRuntime {
    pub(crate) fn new(sample_rate: f32, patch: SynthPatch) -> Self {
        let block_rate = sample_rate / BLOCK as f32;
        let mut runtime = Self {
            sample_rate,
            patch: patch.sanitized(),
            gains: [Smoothed::new(0.0, GAIN_SMOOTH_S, block_rate); GAINS],
            bp: BlockParams::default(),
        };
        runtime.snap_gains();
        runtime.refresh_discrete();
        runtime
    }

    /// Puts the smoothed gains straight onto the patch's values.
    pub(crate) fn snap_gains(&mut self) {
        let targets = self.gain_targets();
        for (g, target) in self.gains.iter_mut().zip(targets) {
            g.snap(target);
        }
    }

    /// A new idle voice for this patch; `index` seeds its noise.
    pub(crate) fn voice(&self, index: u32) -> Voice {
        let patch = &self.patch;
        Voice::new(
            index,
            &VoiceConfig {
                envs: [patch.amp_env, patch.filter_env, patch.mod_env],
                levels: level_settings(patch),
                glide_s: patch.glide_s,
                sample_rate: self.sample_rate,
            },
        )
    }

    /// Velocity as 0..1.
    pub(crate) fn vel_norm(vel: u8) -> f32 {
        f32::from(vel.min(127)) / 127.0
    }

    /// The amplitude of a note of velocity `vel`.
    pub(crate) fn vel_gain(&self, vel: u8) -> f32 {
        1.0 + (Self::vel_norm(vel) - 1.0) * self.patch.vel_sens
    }

    fn gain_targets(&self) -> [f32; GAINS] {
        let p = &self.patch;
        let out = VOICE_GAIN * dsp::db::db_to_gain(p.trim_db);
        // Balance law: centre is unity on both sides, panning turns one down.
        let (l, r) = ((1.0 - p.pan).min(1.0), (1.0 + p.pan).min(1.0));
        let mut t = [0.0; GAINS];
        for (k, o) in p.oscs.iter().enumerate() {
            t[k] = o.level;
        }
        t[OSCS] = p.noise_level;
        t[OSCS + 1] = out * l;
        t[OSCS + 2] = out * r;
        for (k, o) in p.oscs.iter().enumerate() {
            t[PW_INDEX + k] = o.pulse_width;
        }
        t[CUTOFF_INDEX] = p.filter.cutoff_hz.log2();
        t[CUTOFF_INDEX + 1] = p.filter.resonance;
        t
    }

    /// Copies the settings that switch immediately into the block parameters.
    fn refresh_discrete(&mut self) {
        for (k, o) in self.patch.oscs.iter().enumerate() {
            self.bp.waves[k] = o.wave;
            self.bp.detune[k] = o.semis + o.cents / 100.0;
            self.bp.fixed_hz[k] = o.fixed_freq_hz;
        }
        self.bp.unison = self.patch.oscs.map(|o| Stack {
            voices: o.unison_voices,
            detune_cents: o.uni_detune_cents,
            spread: self.patch.unison_spread,
        });
        self.bp.stacked = self.patch.oscs.iter().any(|o| o.unison_voices > 1);
        self.bp.noise_fm = NoiseFm::new(
            self.patch.noise_fm_depth,
            self.patch.noise_fm_rate_hz,
            self.sample_rate,
        );
        self.bp.env_on = level_settings(&self.patch).decays_s.map(|d| d > 0.0);
        self.bp.pitch_env_semis = self.patch.pitch_env_semis;
        self.bp.pitch_env_decay_s = self.patch.pitch_env_decay_s;
        self.bp.filter_mode = self.patch.filter.mode;
        self.bp.keytrack = self.patch.filter.keytrack;
        self.bp.drive = self.patch.filter.drive;
        self.bp.lfo = self.patch.lfo;
        self.bp.lfo2 = self.patch.lfo2;
        self.bp.routing = self.patch.routing;
        self.bp.matrix = Matrix::new(&self.patch.mods, self.patch.osc_count);
        self.bp.pink = self.patch.noise_kind == NoiseKind::Pink;
        self.bp.strung = self.patch.model == SoundModel::String;
        self.bp.string = self.patch.string.voice;
    }

    /// Steps the gain smoothers once and sets this block's ramps.
    pub(crate) fn start_ramps(&mut self) {
        let targets = self.gain_targets();
        let mut ramps = [Ramp::default(); GAINS];
        for ((g, t), r) in self.gains.iter_mut().zip(targets).zip(&mut ramps) {
            g.set_target(t);
            let start = g.value();
            *r = Ramp::new(start, g.next_value());
        }
        self.bp.levels.copy_from_slice(&ramps[..=OSCS]);
        self.bp.out_l = ramps[OSCS + 1];
        self.bp.out_r = ramps[OSCS + 2];
        self.bp
            .pulse_widths
            .copy_from_slice(&ramps[PW_INDEX..CUTOFF_INDEX]);
        self.bp.cutoff_oct = ramps[CUTOFF_INDEX];
        self.bp.resonance = ramps[CUTOFF_INDEX + 1];
    }

    /// Switches to `new` (already sanitized) on the voices that play this
    /// patch. Sounding notes keep playing with the new settings. What a voice
    /// count change does to held notes is the instrument's business.
    pub(crate) fn apply(&mut self, new: SynthPatch, voices: &mut [Voice]) {
        let old = std::mem::replace(&mut self.patch, new);
        self.push_envelopes(&old, voices);
        self.push_glide(&old, voices);
        self.push_block_params(&old, voices);
    }

    fn push_glide(&self, old: &SynthPatch, voices: &mut [Voice]) {
        if self.patch.glide_s == old.glide_s {
            return;
        }
        for v in voices.iter_mut() {
            v.set_glide(self.patch.glide_s, self.sample_rate);
        }
    }

    /// Refreshes the block parameters and retunes the sounding voices, if a
    /// setting that goes into them changed.
    fn push_block_params(&mut self, old: &SynthPatch, voices: &mut [Voice]) {
        if !block_params_changed(&self.patch, old) {
            return;
        }
        self.refresh_discrete();
        for v in voices.iter_mut().filter(|v| !v.is_idle()) {
            v.update_freqs(&self.bp);
        }
    }

    /// Gives every voice the envelopes that differ from `old`'s. Idle voices
    /// too: they play with these at their next note.
    fn push_envelopes(&self, old: &SynthPatch, voices: &mut [Voice]) {
        let patch = &self.patch;
        let levels = level_settings(patch);
        let old_levels = level_settings(old);
        for v in voices.iter_mut() {
            if patch.amp_env != old.amp_env {
                v.set_env(patch.amp_env);
            }
            if patch.filter_env != old.filter_env {
                v.set_filter_env(patch.filter_env);
            }
            if patch.mod_env != old.mod_env {
                v.set_mod_env(patch.mod_env);
            }
            if levels != old_levels {
                v.set_level_envs(old_levels, levels);
            }
        }
    }
}

/// The level envelopes of the sources: the oscillators, then the noise.
fn level_settings(patch: &SynthPatch) -> LevelSettings {
    LevelSettings {
        decays_s: std::array::from_fn(|k| {
            patch
                .oscs
                .get(k)
                .map_or(patch.noise_env_decay_s, |o| o.env_decay_s)
        }),
        noise_hold_s: patch.noise_env_hold_s,
        noise_attack_s: patch.noise_env_attack_s,
    }
}

/// The single values that go into the block parameters.
fn block_numbers(patch: &SynthPatch) -> [f32; 6] {
    [
        patch.unison_spread,
        patch.noise_env_decay_s,
        patch.noise_fm_depth,
        patch.noise_fm_rate_hz,
        patch.pitch_env_semis,
        patch.pitch_env_decay_s,
    ]
}

/// Whether a setting that [`PatchRuntime::refresh_discrete`] copies, or one
/// that sets frequencies, differs.
fn block_params_changed(new: &SynthPatch, old: &SynthPatch) -> bool {
    new.oscs != old.oscs
        || new.filter != old.filter
        || new.lfo != old.lfo
        || new.lfo2 != old.lfo2
        || new.routing != old.routing
        || (&new.mods, new.osc_count) != (&old.mods, old.osc_count)
        || (new.noise_kind, new.model, new.string) != (old.noise_kind, old.model, old.string)
        || block_numbers(new) != block_numbers(old)
}
