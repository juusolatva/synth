//! What moves a voice's sound over a note: the LFOs with their fade-in, the
//! filter, mod and pitch envelopes, the tremolo ramp and what the mod slots
//! add (PLAN.md 3.5, 3.6).
//!
//! The sums keep their order of terms: `f32` addition is not associative, and
//! an old song has to sound bit for bit as it did.

use dsp::adsr::{Adsr, AdsrParams};
use dsp::lfo::{Lfo, SongPhase, SyncedStep};
use project::patch::ModSource;
use project::timing::PPQ;

use super::matrix::ModBus;
use super::patch::{LfoSettings, OSCS};
use super::voice::BlockParams;
use crate::instrument::BeatClock;

/// The LFOs' noise seeds differ from the voice noise seeds (the voice index)
/// and from each other's.
const LFO_SEED_OFFSET: u32 = 0x100;
const LFO2_SEED_OFFSET: u32 = 0x200;
/// `ln(1000)`: the pitch envelope is 60 dB down after its decay time.
const PITCH_ENV_RATE: f32 = 6.908;

/// What the note itself brings to the modulation.
#[derive(Debug, Clone, Copy)]
pub(super) struct Played {
    /// The glide position, as a fractional MIDI note.
    pub(super) pitch: f32,
    /// Velocity 0..1.
    pub(super) velocity: f32,
    /// The amp envelope's level.
    pub(super) amp_env: f32,
}

/// One control tick of a voice.
#[derive(Debug, Clone, Copy)]
pub(super) struct Tick {
    /// The frames up to the next tick.
    pub(super) span: usize,
    /// The first tick of a note from silence.
    pub(super) fresh: bool,
}

/// What the oscillators of a voice are tuned to, the detune aside.
#[derive(Debug, Clone, Copy)]
pub(super) struct Tuning {
    /// The note they play, as a fractional MIDI note.
    pub(super) pitch: f32,
    /// How far an oscillator of fixed frequency moves, in semitones.
    pub(super) offset: f32,
    /// How far the mod slots move each oscillator, in semitones.
    pub(super) own: [f32; OSCS],
}

/// How far into its fade-in an LFO is, `elapsed_s` after the note started.
fn fade_in(elapsed_s: f32, fade_s: f32) -> f32 {
    if fade_s > 0.0 {
        (elapsed_s / fade_s).min(1.0)
    } else {
        1.0
    }
}

/// The seed of each LFO's sample-and-hold while it is locked to the song. One
/// for all voices, tracks and pads, so that a chord steps together.
const LOCKED_SEEDS: [u32; 2] = [1, 2];

/// The rate of a free LFO that the mod slots move by `octaves`.
fn moved_rate(lfo: &LfoSettings, octaves: f32) -> f32 {
    if octaves != 0.0 {
        lfo.rate_hz * octaves.exp2()
    } else {
        lfo.rate_hz
    }
}

/// How a synced LFO moves at a control tick. The mod slots leave its rate alone.
#[derive(Debug, Clone, Copy)]
enum Synced {
    /// Runs on at the tempo's rate.
    On(SyncedStep),
    /// Stands where the song is.
    Locked(SongPhase),
}

/// What a control tick gives a synced LFO to move by.
#[derive(Debug, Clone, Copy)]
struct Beat<'a> {
    clock: &'a BeatClock,
    /// The tick's frame in the block.
    frame: usize,
    /// The seconds up to the next tick.
    dt_s: f32,
}

impl Beat<'_> {
    /// How `lfo`, of `length` ticks a cycle, moves. One that does not retrigger
    /// is locked to the song while that runs, with `seed` for its
    /// sample-and-hold.
    fn moves(self, lfo: &LfoSettings, length: i64, seed: u32) -> Synced {
        if self.clock.running && !lfo.retrigger {
            let cycles = self.clock.tick_at(self.frame) / length as f64;
            Synced::Locked(SongPhase { cycles, seed })
        } else {
            let hz = self.clock.bpm / 60.0 * (PPQ as f32 / length as f32);
            Synced::On(SyncedStep {
                hz,
                dt_s: self.dt_s,
            })
        }
    }
}

/// The value of a synced `lfo` at this tick; then it moves on.
/// Out of line, as is [`skip_synced`]: inlined, they slow every voice, synced
/// or not.
#[inline(never)]
fn read_synced(lfo: &mut Lfo, motion: Synced) -> f32 {
    match motion {
        Synced::On(step) => lfo.next_synced(step),
        Synced::Locked(at) => lfo.next_locked(at),
    }
}

/// [`read_synced`] without working out the value.
#[inline(never)]
fn skip_synced(lfo: &mut Lfo, motion: Synced) {
    match motion {
        Synced::On(step) => lfo.advance_synced(step),
        Synced::Locked(at) => lfo.lock(at),
    }
}

#[derive(Debug)]
pub(super) struct Modulation {
    pub(super) filter_env: Adsr,
    /// Acts only through the mod slots.
    pub(super) mod_env: Adsr,
    /// The pitch envelope at the last control tick, in semitones.
    pitch_env_now: f32,
    lfo: Lfo,
    /// The LFO output (after the fade) at the last control tick.
    lfo_value: f32,
    /// The second LFO and its output, for the mod slots.
    lfo2: Lfo,
    lfo2_value: f32,
    bus: ModBus,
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
    /// `envs` are the filter and the mod envelope.
    pub(super) fn new(index: u32, envs: [AdsrParams; 2], sample_rate: f32) -> Self {
        let [filter_env, mod_env] = envs.map(|params| Adsr::new(params, sample_rate));
        Self {
            filter_env,
            mod_env,
            pitch_env_now: 0.0,
            lfo: Lfo::new(index.wrapping_add(LFO_SEED_OFFSET)),
            lfo_value: 0.0,
            lfo2: Lfo::new(index.wrapping_add(LFO2_SEED_OFFSET)),
            lfo2_value: 0.0,
            bus: ModBus::default(),
            fade_elapsed_s: 0.0,
            trem: 1.0,
            trem_target: 1.0,
            trem_step: 0.0,
            sample_rate,
        }
    }

    /// Before a note from silence. The LFOs run on unless they retrigger.
    pub(super) fn reset(&mut self) {
        self.filter_env.reset();
        self.mod_env.reset();
        self.lfo_value = 0.0;
        self.lfo2_value = 0.0;
        self.bus = ModBus::default();
        self.trem = 1.0;
        self.trem_target = 1.0;
        self.trem_step = 0.0;
    }

    /// A new attack.
    pub(super) fn retrigger(&mut self, bp: &BlockParams) {
        self.filter_env.note_on();
        self.mod_env.note_on();
        self.pitch_env_now = bp.pitch_env_semis;
        self.fade_elapsed_s = 0.0;
        if bp.lfo.retrigger {
            self.lfo.reset();
        }
        if bp.lfo2.retrigger {
            self.lfo2.reset();
        }
    }

    pub(super) fn release(&mut self) {
        self.filter_env.note_off();
        self.mod_env.note_off();
    }

    pub(super) fn fast_release(&mut self, time_s: f32) {
        self.filter_env.fast_release(time_s);
        self.mod_env.fast_release(time_s);
    }

    /// The envelopes' next frame. They run whether anything reads them or not,
    /// so a mod slot switched on later finds them where they should be.
    #[inline]
    pub(super) fn next_envs(&mut self) {
        self.filter_env.next_value();
        self.mod_env.next_value();
    }

    pub(super) fn set_waves(&mut self, bp: &BlockParams) {
        self.lfo.set_wave(bp.lfo.wave);
        self.lfo2.set_wave(bp.lfo2.wave);
    }

    /// The control tick at frame `i` of the block: the pitch envelope, the LFOs
    /// and the tremolo ramp over the `span` frames up to the next tick.
    pub(super) fn tick(&mut self, bp: &BlockParams, i: usize, span: usize) {
        let dt_s = span as f32 / self.sample_rate;
        let fade = fade_in(self.fade_elapsed_s, bp.lfo.fade_s);
        let fade2 = fade_in(self.fade_elapsed_s, bp.lfo2.fade_s);
        if bp.pitch_env_semis != 0.0 {
            // Before the clock advances: the first tick has the full amount.
            let fallen = PITCH_ENV_RATE * self.fade_elapsed_s / bp.pitch_env_decay_s;
            self.pitch_env_now = bp.pitch_env_semis * (-fallen).exp();
        }
        self.fade_elapsed_s += dt_s;
        let beat = Beat {
            clock: &bp.clock,
            frame: i,
            dt_s,
        };
        // The rates come from the slots' sources at the last tick.
        let [rate_oct, rate2_oct] = self.bus.rate_oct;
        let lfo_raw = match bp.lfo.sync.ticks() {
            None => self.lfo.next(moved_rate(&bp.lfo, rate_oct), dt_s),
            Some(length) => {
                let motion = beat.moves(&bp.lfo, length, LOCKED_SEEDS[0]);
                read_synced(&mut self.lfo, motion)
            }
        };
        self.lfo_value = lfo_raw * fade;
        // Advanced also while no slot reads it, so that switching one on does
        // not depend on history. Only a slot reads it, so only then is its
        // value worked out: that is the costly part.
        let routed = self.is_routed(bp);
        match bp.lfo2.sync.ticks() {
            None => {
                let rate = moved_rate(&bp.lfo2, rate2_oct);
                if routed {
                    self.lfo2_value = self.lfo2.next(rate, dt_s) * fade2;
                } else {
                    self.lfo2.advance(rate, dt_s);
                }
            }
            Some(length) => {
                let motion = beat.moves(&bp.lfo2, length, LOCKED_SEEDS[1]);
                if routed {
                    self.lfo2_value = read_synced(&mut self.lfo2, motion) * fade2;
                } else {
                    skip_synced(&mut self.lfo2, motion);
                }
            }
        }
        // Tremolo gain: linear from the last tick's value to this one's.
        self.trem = self.trem_target;
        // The fade scales the depth (not the LFO), so a fading-in tremolo
        // starts at full level.
        self.trem_target = 1.0 - bp.routing.lfo_to_amp * fade * (0.5 + 0.5 * lfo_raw);
        self.trem_step = (self.trem_target - self.trem) / span as f32;
    }

    /// Whether the mod slots act on this voice: one is in use, or a ramp is
    /// still on its way back from one.
    #[inline]
    pub(super) fn is_routed(&self, bp: &BlockParams) -> bool {
        bp.matrix.in_use() || self.bus.is_live()
    }

    /// Sums the mod slots, once per control tick after the LFOs have moved.
    pub(super) fn route(&mut self, bp: &BlockParams, played: Played, tick: Tick) {
        if !self.is_routed(bp) {
            return;
        }
        let mut sources = [1.0; ModSource::ALL.len()];
        for (value, source) in sources.iter_mut().zip(ModSource::ALL) {
            *value = match source {
                // Only ever read as "scaled by nothing".
                ModSource::Off => 1.0,
                ModSource::Lfo1 => self.lfo_value,
                ModSource::Lfo2 => self.lfo2_value,
                ModSource::AmpEnv => played.amp_env,
                ModSource::FilterEnv => self.filter_env.level(),
                ModSource::ModEnv => self.mod_env.level(),
                ModSource::Velocity => played.velocity,
                ModSource::Key => ((played.pitch - 60.0) / 60.0).clamp(-1.0, 1.0),
            };
        }
        self.bus.update(&bp.matrix, &sources, tick);
    }

    /// One frame further along the ramps of the mod slots, between two ticks.
    #[inline]
    pub(super) fn step_ramps(&mut self) {
        self.bus.step();
    }

    /// The level of source `k` (the oscillators, then the noise) at frame `i`,
    /// with the mod slots.
    #[inline]
    pub(super) fn level(&self, bp: &BlockParams, k: usize, i: usize) -> f32 {
        (bp.levels[k].at(i) + self.bus.level(k)).clamp(0.0, 1.0)
    }

    /// Whether a mod slot moves the level of source `k`, or did until now.
    pub(super) fn moves_level(&self, bp: &BlockParams, k: usize) -> bool {
        bp.matrix.moves_level(k) || self.bus.holds_level(k)
    }

    /// The left and right gain of the mod slots' volume and pan.
    #[inline]
    pub(super) fn gains(&self) -> [f32; 2] {
        self.bus.gains()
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

    /// The tuning at the glide position `glide`, with the vibrato, the pitch
    /// envelope and the mod slots.
    pub(super) fn tuning(&self, bp: &BlockParams, glide: f32) -> Tuning {
        let vibrato = self.lfo_value * bp.routing.lfo_to_pitch_semis;
        let mut pitch = glide + vibrato;
        let mut offset = vibrato;
        if bp.pitch_env_semis != 0.0 {
            pitch += self.pitch_env_now;
            offset += self.pitch_env_now;
        }
        Tuning {
            pitch,
            offset,
            own: self.bus.pitch,
        }
    }

    /// The note a string plays: that of [`Modulation::tuning`] and the `Pitch`
    /// slots. An oscillator's own pitch slots do not move it.
    pub(super) fn string_pitch(&self, bp: &BlockParams, glide: f32) -> f32 {
        self.tuning(bp, glide).pitch + self.bus.all_pitch
    }

    /// Pulse width of oscillator `k` at frame `i`, with the LFO and the mod
    /// slots. The oscillator clamps it.
    pub(super) fn pulse_width(&self, bp: &BlockParams, k: usize, i: usize) -> f32 {
        bp.pulse_widths[k].at(i) + self.lfo_value * bp.routing.lfo_to_pw + self.bus.pulse_width
    }

    /// The filter resonance at frame `i`, with the mod slots.
    pub(super) fn resonance(&self, bp: &BlockParams, i: usize) -> f32 {
        (bp.resonance.at(i) + self.bus.resonance).clamp(0.0, 1.0)
    }

    /// The filter cutoff as `log2(hz)` at frame `i` of the note `played`.
    pub(super) fn cutoff_oct(&self, bp: &BlockParams, i: usize, played: Played) -> f32 {
        let r = &bp.routing;
        bp.cutoff_oct.at(i)
            + self.filter_env.level() * r.filter_env_oct
            + self.lfo_value * r.lfo_to_cutoff_oct
            + bp.keytrack * (played.pitch - 60.0) / 12.0
            + played.velocity * r.vel_to_cutoff_oct
            + self.bus.cutoff_oct
    }
}
