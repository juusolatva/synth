//! The sound sources of a voice: the oscillators and the noise, each under
//! its level envelope (PLAN.md 3.2).

use dsp::adsr::{Adsr, AdsrParams, MIN_ATTACK_S, MIN_RELEASE_S, Stage};
use dsp::noise::{Pink, WhiteNoise};
use dsp::osc::Osc;
use dsp::pitch::midi_to_hz;
use dsp::unison::Unison;

use super::modulation::Tuning;
use super::noise_fm::FmState;
use super::patch::OSCS;
use super::voice::BlockParams;

/// Sound sources with a level envelope: the oscillators, then the noise.
pub(crate) const SOURCES: usize = OSCS + 1;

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

/// A source's sample under its level envelope, if it has one.
#[inline]
fn shaped(sample: f32, env_on: bool, env: f32) -> f32 {
    if env_on { sample * env } else { sample }
}

#[derive(Debug)]
pub(super) struct Sources {
    oscs: [Osc; OSCS],
    /// The copies that play in place of a stacked oscillator. On the heap, so
    /// that a voice without unison stays as small as it was.
    stacks: Box<[Unison; OSCS]>,
    /// A stack may hold more than one copy.
    stacked: bool,
    noise: WhiteNoise,
    /// Filters the noise source; the pitch noise stays white.
    pink: Pink,
    fm_state: FmState,
    /// One-shot level envelopes of the sources.
    level_envs: [Adsr; SOURCES],
    noise_hold: Hold,
    sample_rate: f32,
}

impl Sources {
    pub(super) fn new(index: u32, levels: LevelSettings, sample_rate: f32) -> Self {
        let mut noise_hold = Hold::default();
        noise_hold.set(levels.noise_hold_s, sample_rate);
        Self {
            oscs: std::array::from_fn(|_| Osc::new(sample_rate)),
            stacks: Box::default(),
            stacked: false,
            noise: WhiteNoise::new(index),
            pink: Pink::default(),
            fm_state: FmState::default(),
            level_envs: levels.envelopes().map(|p| Adsr::new(p, sample_rate)),
            noise_hold,
            sample_rate,
        }
    }

    /// Before a note from silence: phases at 0 and no state from the last
    /// note. The noise runs on.
    pub(super) fn reset(&mut self) {
        for o in &mut self.oscs {
            o.reset_phase();
        }
        if self.stacked {
            self.stacks.iter_mut().for_each(Unison::reset);
            self.stacked = false;
        }
        self.fm_state = FmState::default();
        self.pink = Pink::default();
        self.level_envs.iter_mut().for_each(Adsr::reset);
    }

    pub(super) fn retrigger(&mut self) {
        self.level_envs.iter_mut().for_each(Adsr::note_on);
        self.noise_hold.restart();
    }

    /// Switches the level envelopes from the settings `old` to `levels`. A
    /// source without an envelope sounds at full level, so one turned on while
    /// it sounds decays from there: starting at zero would click.
    pub(super) fn set_level_envs(
        &mut self,
        old: LevelSettings,
        levels: LevelSettings,
        sounding: bool,
    ) {
        for (k, params) in levels.envelopes().into_iter().enumerate() {
            let env = &mut self.level_envs[k];
            env.set_params(params);
            if sounding && levels.turns_on(k, &old) {
                env.start_decay();
            }
        }
        self.noise_hold.set(levels.noise_hold_s, self.sample_rate);
    }

    pub(super) fn set_waves(&mut self, bp: &BlockParams) {
        for (o, wave) in self.oscs.iter_mut().zip(bp.waves) {
            o.set_wave(wave);
        }
    }

    pub(super) fn set_pulse_width(&mut self, k: usize, width: f32) {
        self.oscs[k].set_pulse_width(width);
    }

    /// Sets each oscillator to the note of `tuning`, or a fixed one to its own
    /// frequency moved as far.
    pub(super) fn set_freqs(&mut self, bp: &BlockParams, tuning: Tuning) {
        for (k, o) in self.oscs.iter_mut().enumerate() {
            let fixed = bp.fixed_hz[k];
            if fixed > 0.0 {
                o.set_freq(fixed * ((tuning.offset + tuning.own[k]) / 12.0).exp2());
            } else {
                o.set_freq(midi_to_hz(tuning.pitch + bp.detune[k] + tuning.own[k]));
            }
        }
        if bp.stacked || self.stacked {
            self.follow_stacks(bp);
        }
    }

    /// Gives each stack its settings and the frequency of its oscillator.
    #[inline(never)]
    fn follow_stacks(&mut self, bp: &BlockParams) {
        for ((stack, osc), want) in self.stacks.iter_mut().zip(&mut self.oscs).zip(bp.unison) {
            stack.follow(want, osc);
        }
        self.stacked = bp.stacked;
    }

    #[cfg(test)]
    pub(super) fn freq(&self, k: usize) -> f32 {
        self.oscs[k].freq()
    }

    #[cfg(test)]
    pub(super) fn fm_is_clean(&self) -> bool {
        self.fm_state == FmState::default()
    }

    #[cfg(test)]
    pub(super) fn pink_is_clean(&self) -> bool {
        self.pink == Pink::default()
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

    /// The noise source's sample, made from this frame's white one.
    #[inline]
    fn coloured(&mut self, pink: bool, white: f32) -> f32 {
        if pink {
            self.pink.process(white)
        } else {
            white
        }
    }

    /// This frame's white noise, one sample for the source and the pitch
    /// noise, and the bend that the latter gives.
    #[inline(always)]
    fn next_noise(&mut self, bp: &BlockParams, active: &[bool; SOURCES]) -> (f32, Option<f32>) {
        let fm_on = bp.noise_fm.is_on();
        let white = if active[OSCS] || fm_on {
            self.noise.next_sample()
        } else {
            0.0
        };
        (white, fm_on.then(|| self.fm_state.bend(bp.noise_fm, white)))
    }

    /// The noise alone for one frame, under its level envelope: what a voice
    /// without oscillators takes from here.
    #[inline]
    pub(super) fn next_noise_alone(&mut self, bp: &BlockParams, on: bool, level: f32) -> f32 {
        let envs = self.next_level_envs(bp.env_on);
        if !on {
            return 0.0;
        }
        let white = self.noise.next_sample();
        let noise = self.coloured(bp.pink, white) * level;
        shaped(noise, bp.env_on[OSCS], envs[OSCS])
    }

    /// Whether a source that sounds has more than one copy and they are panned
    /// apart.
    pub(super) fn is_wide(&self, active: &[bool; SOURCES]) -> bool {
        let oscs = self.stacks.iter().zip(active);
        oscs.into_iter().any(|(stack, &on)| on && stack.is_spread())
    }

    /// [`Sources::next_sample`] for a voice with unison: the left and right
    /// sample. The noise and an oscillator alone are in the middle.
    #[inline]
    pub(super) fn next_stacked(
        &mut self,
        bp: &BlockParams,
        active: &[bool; SOURCES],
        level: impl Fn(usize) -> f32,
    ) -> [f32; 2] {
        let envs = self.next_level_envs(bp.env_on);
        let (white, bend) = self.next_noise(bp, active);
        let mut sum = [0.0; 2];
        let oscs = self.oscs.iter_mut().zip(self.stacks.iter_mut());
        for (k, (o, stack)) in oscs.enumerate() {
            if active[k] {
                let sample = if stack.copies() > 1 {
                    stack.next_sample(o, bend)
                } else {
                    let x = match bend {
                        Some(bend) => o.next_bent(bend),
                        None => o.next_sample(),
                    };
                    [x, x]
                };
                let level = level(k);
                for (s, x) in sum.iter_mut().zip(sample) {
                    *s += shaped(x * level, bp.env_on[k], envs[k]);
                }
            }
        }
        if active[OSCS] {
            let noise = self.coloured(bp.pink, white) * level(OSCS);
            sum = sum.map(|s| s + shaped(noise, bp.env_on[OSCS], envs[OSCS]));
        }
        sum
    }

    /// The oscillators and noise of one frame, each at its `level` and under
    /// its level envelope.
    #[inline]
    pub(super) fn next_sample(
        &mut self,
        bp: &BlockParams,
        active: &[bool; SOURCES],
        level: impl Fn(usize) -> f32,
    ) -> f32 {
        let envs = self.next_level_envs(bp.env_on);
        let (white, bend) = self.next_noise(bp, active);
        let mut s = 0.0;
        for (k, o) in self.oscs.iter_mut().enumerate() {
            if active[k] {
                let x = match bend {
                    Some(bend) => o.next_bent(bend),
                    None => o.next_sample(),
                };
                s += shaped(x * level(k), bp.env_on[k], envs[k]);
            }
        }
        if active[OSCS] {
            let noise = self.coloured(bp.pink, white) * level(OSCS);
            s += shaped(noise, bp.env_on[OSCS], envs[OSCS]);
        }
        s
    }
}
