//! Chorus insert (PLAN.md 5.3): up to four voices per channel read one delay
//! line at a swept delay. No feedback.

use dsp::StereoBuf;
use dsp::coeff::limit;
use dsp::delay_line::DelayLine;
use dsp::smoothed::Smoothed;
use project::model::EffectKind;

use super::glide::Glide;
use super::sweep::{Sweep, cycles};
use super::{Effect, ProcessCtx, param_descs, retarget};

const RATE: u16 = 0;
const SYNC: u16 = 1;
const DEPTH: u16 = 2;
const DELAY: u16 = 3;
const VOICES: u16 = 4;
const STEREO: u16 = 5;
const MIX: u16 = 6;

const MAX_VOICES: usize = 4;
/// Where each voice stands in the sweep, in cycles. Fixed per voice, so a
/// change of the voice count never moves a sounding voice.
const OFFSETS: [f64; MAX_VOICES] = [0.0, 0.5, 0.25, 0.75];
/// Room of the delay line in seconds: the longest delay and depth.
const MAX_DELAY_S: f32 = 0.040;
/// Largest read-position move per sample: a jump of the sweep bends the pitch
/// and never clicks.
const SLEW: f32 = 0.5;
/// Delay and depth glide slowly, so that a knob turn bends the pitch gently.
const TIME_SMOOTH_S: f32 = 0.05;
/// Mix, stereo spread and the voices' gains.
const SMOOTH_S: f32 = 0.005;
/// The input of an empty line fades in over this time, so that a voice does not
/// start in the middle of the signal when it reaches its first samples.
const FADE_IN_S: f32 = 0.005;

/// One channel: the line and the read position of each voice in samples.
#[derive(Debug, Clone)]
struct Channel {
    line: DelayLine,
    pos: [f32; MAX_VOICES],
}

impl Channel {
    fn new(sr: f32) -> Self {
        Self {
            line: DelayLine::new((MAX_DELAY_S * sr).ceil() as usize),
            pos: [1.0; MAX_VOICES],
        }
    }

    /// One sample: the voices are read before the input is written.
    #[inline]
    fn step(&mut self, x: f32, to: [f32; MAX_VOICES], gains: &[f32; MAX_VOICES]) -> f32 {
        let mut wet = 0.0;
        for ((pos, to), &gain) in self.pos.iter_mut().zip(to).zip(gains) {
            *pos += limit(to - *pos, -SLEW, SLEW);
            if gain > 0.0 {
                wet += gain * self.line.read(*pos);
            }
        }
        self.line.push(x);
        wet
    }
}

/// Where the voices read: the delay and the depth of the sweep on top of it.
#[derive(Debug, Clone, Copy)]
struct Times {
    delay_ms: f32,
    depth_ms: f32,
}

/// The smoothed settings.
#[derive(Debug)]
struct Knobs {
    depth_ms: Smoothed,
    delay_ms: Smoothed,
    stereo: Smoothed,
    mix: Smoothed,
    voices: [Smoothed; MAX_VOICES],
}

impl Knobs {
    fn new(sr: f32) -> Self {
        let d = param_descs(EffectKind::Chorus);
        let of = |id: u16, time_s: f32| Smoothed::new(d[usize::from(id)].default, time_s, sr);
        let mut knobs = Self {
            depth_ms: of(DEPTH, TIME_SMOOTH_S),
            delay_ms: of(DELAY, TIME_SMOOTH_S),
            stereo: of(STEREO, SMOOTH_S),
            mix: of(MIX, SMOOTH_S),
            voices: [Smoothed::new(0.0, SMOOTH_S, sr); MAX_VOICES],
        };
        knobs.set_voices(d[usize::from(VOICES)].default as usize, true);
        knobs
    }

    /// The gains of `count` voices, so that uncorrelated voices keep the level.
    fn set_voices(&mut self, count: usize, snap: bool) {
        let gain = 1.0 / (count as f32).sqrt();
        for (k, voice) in self.voices.iter_mut().enumerate() {
            retarget(voice, if k < count { gain } else { 0.0 }, snap);
        }
    }

    fn times(&self) -> Times {
        Times {
            delay_ms: self.delay_ms.value(),
            depth_ms: self.depth_ms.value(),
        }
    }

    fn all(&mut self) -> impl Iterator<Item = &mut Smoothed> {
        [
            &mut self.depth_ms,
            &mut self.delay_ms,
            &mut self.stereo,
            &mut self.mix,
        ]
        .into_iter()
        .chain(&mut self.voices)
    }
}

/// Stereo chorus.
#[derive(Debug)]
pub struct Chorus {
    sr: f32,
    channels: [Channel; 2],
    sweep: Sweep,
    knobs: Knobs,
    /// The sine of each voice, left then right.
    waves: Glide<{ 2 * MAX_VOICES }>,
    /// How far the fade-in of the input has come, `0..=1`.
    fade: f32,
    fresh: bool,
}

/// The sine of each voice at `phase`, left then right.
fn waves_at(phase: u64, stereo: f32) -> [f32; 2 * MAX_VOICES] {
    let at = cycles(phase);
    let mut waves = [0.0; 2 * MAX_VOICES];
    for (side, half) in waves.as_chunks_mut::<MAX_VOICES>().0.iter_mut().enumerate() {
        let shift = side as f64 * f64::from(stereo) * 0.5;
        for (wave, offset) in half.iter_mut().zip(OFFSETS) {
            *wave = (std::f64::consts::TAU * (at + offset + shift)).sin() as f32;
        }
    }
    waves
}

impl Chorus {
    /// A chorus at its default parameters (allocates; UI thread only).
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let rate = param_descs(EffectKind::Chorus)[usize::from(RATE)].default;
        Self {
            sr: sample_rate,
            channels: [Channel::new(sample_rate), Channel::new(sample_rate)],
            sweep: Sweep::new(sample_rate, rate),
            knobs: Knobs::new(sample_rate),
            waves: Glide::new(),
            fade: 0.0,
            fresh: true,
        }
    }

    /// The read positions in samples that `waves` stand for, per channel.
    #[inline]
    fn positions(&self, waves: &[f32; 2 * MAX_VOICES], times: Times) -> [[f32; MAX_VOICES]; 2] {
        let mut positions = [[0.0; MAX_VOICES]; 2];
        for (to, wave) in positions.as_flattened_mut().iter_mut().zip(waves) {
            let ms = times.delay_ms + times.depth_ms * (0.5 + 0.5 * wave);
            *to = ms * self.sr / 1000.0;
        }
        positions
    }

    /// Takes up the sweep where `ctx` has it, without a slew from before.
    fn start(&mut self, ctx: &ProcessCtx) {
        let waves = waves_at(self.sweep.phase_now(&ctx.clock), self.knobs.stereo.value());
        let positions = self.positions(&waves, self.knobs.times());
        for (channel, pos) in self.channels.iter_mut().zip(positions) {
            channel.pos = pos;
        }
        self.waves.snap(waves);
        self.fresh = false;
    }

    #[inline]
    fn frame(&mut self, l: &mut f32, r: &mut f32) {
        let waves = self.waves.next_frame();
        let times = Times {
            delay_ms: self.knobs.delay_ms.next_value(),
            depth_ms: self.knobs.depth_ms.next_value(),
        };
        let mix = self.knobs.mix.next_value();
        let mut gains = [0.0; MAX_VOICES];
        for (gain, voice) in gains.iter_mut().zip(&mut self.knobs.voices) {
            *gain = voice.next_value();
        }
        let [left, right] = self.positions(&waves, times);
        let fade = self.fade;
        self.fade = (fade + 1.0 / (FADE_IN_S * self.sr)).min(1.0);
        let wl = self.channels[0].step(*l * fade, left, &gains);
        let wr = self.channels[1].step(*r * fade, right, &gains);
        *l = *l * (1.0 - mix) + wl * mix;
        *r = *r * (1.0 - mix) + wr * mix;
    }
}

impl Effect for Chorus {
    fn prepare(&mut self, sr: f32, _max_block: usize) {
        if sr != self.sr {
            self.channels = [Channel::new(sr), Channel::new(sr)];
        }
        self.sr = sr;
        self.sweep.set_sample_rate(sr);
        self.knobs.depth_ms.set_time(TIME_SMOOTH_S, sr);
        self.knobs.delay_ms.set_time(TIME_SMOOTH_S, sr);
        self.knobs.stereo.set_time(SMOOTH_S, sr);
        self.knobs.mix.set_time(SMOOTH_S, sr);
        for voice in &mut self.knobs.voices {
            voice.set_time(SMOOTH_S, sr);
        }
        self.reset();
    }

    fn reset(&mut self) {
        for channel in &mut self.channels {
            channel.line.reset();
        }
        self.sweep.reset();
        for knob in self.knobs.all() {
            knob.snap(knob.target());
        }
        self.fade = 0.0;
        self.fresh = true;
    }

    fn set_param(&mut self, id: u16, v: f32) {
        let Some(d) = param_descs(EffectKind::Chorus).get(usize::from(id)) else {
            return;
        };
        if v.is_nan() {
            return;
        }
        let (v, snap) = (d.clamp(v), self.fresh);
        match id {
            RATE => self.sweep.set_rate_hz(v),
            SYNC => self.sweep.set_sync(v as usize),
            DEPTH => retarget(&mut self.knobs.depth_ms, v, snap),
            DELAY => retarget(&mut self.knobs.delay_ms, v, snap),
            VOICES => self.knobs.set_voices(v as usize, snap),
            STEREO => retarget(&mut self.knobs.stereo, v, snap),
            MIX => retarget(&mut self.knobs.mix, v, snap),
            _ => {}
        }
    }

    fn process(&mut self, buf: &mut StereoBuf, ctx: &ProcessCtx, n: usize) {
        let n = n.min(buf.l.len());
        if self.fresh {
            self.start(ctx);
        }
        for point in self.sweep.block(&ctx.clock, n) {
            let mut stereo = 0.0;
            for _ in point.frames.clone() {
                stereo = self.knobs.stereo.next_value();
            }
            self.waves
                .aim(waves_at(point.phase, stereo), point.frames.len());
            for i in point.frames {
                self.frame(&mut buf.l[i], &mut buf.r[i]);
            }
        }
    }

    fn tail_samples(&self) -> usize {
        let ms = self.knobs.delay_ms.target() + self.knobs.depth_ms.target();
        (ms * self.sr / 1000.0).ceil() as usize
    }
}

#[cfg(test)]
mod tests {
    use super::super::test_util::{SR, max_step, run, run_at, sine};
    use super::*;
    use crate::instrument::BeatClock;

    fn chorus(params: &[(u16, f32)]) -> Chorus {
        let mut fx = Chorus::new(SR);
        for &(id, v) in params {
            fx.set_param(id, v);
        }
        fx
    }

    #[test]
    fn one_voice_without_depth_is_a_plain_delay() {
        let mut fx = chorus(&[(DEPTH, 0.0), (DELAY, 10.0), (VOICES, 1.0), (MIX, 1.0)]);
        let signal = sine(330.0);
        let (l, r) = run(&mut fx, 4000, &signal);
        assert!(l[..480].iter().all(|x| *x == 0.0));
        // The first 5 ms of the input fade in.
        for i in 480 + 241..4000 {
            let want = signal(i - 480).0;
            assert_eq!((l[i], r[i]), (want, want), "frame {i}");
        }
        assert_eq!(fx.tail_samples(), 480);
    }

    #[test]
    fn no_mix_leaves_the_input_bit_for_bit() {
        let mut fx = chorus(&[(MIX, 0.0), (DEPTH, 10.0), (VOICES, 4.0)]);
        let signal = sine(1234.0);
        let (l, _) = run(&mut fx, 4000, &signal);
        assert!((0..4000).all(|i| l[i].to_bits() == signal(i).0.to_bits()));
    }

    #[test]
    fn no_stereo_spread_keeps_a_mono_input_mono() {
        let mut fx = chorus(&[(STEREO, 0.0), (VOICES, 3.0), (RATE, 3.0)]);
        let (l, r) = run(&mut fx, 24_000, sine(440.0));
        assert_eq!(l, r);
        let mut wide = chorus(&[(STEREO, 1.0), (VOICES, 3.0), (RATE, 3.0)]);
        let (l, r) = run(&mut wide, 24_000, sine(440.0));
        assert_ne!(l, r);
    }

    #[test]
    fn the_extremes_at_192_khz_stay_bounded() {
        let mut fx = chorus(&[
            (RATE, 5.0),
            (DEPTH, 10.0),
            (DELAY, 30.0),
            (VOICES, 4.0),
            (STEREO, 1.0),
            (MIX, 1.0),
        ]);
        fx.prepare(192_000.0, 64);
        let (l, r) = run(&mut fx, 96_000, |i| {
            let x = if (i / 37) % 2 == 0 { 1.0 } else { -1.0 };
            (x, -x)
        });
        // Four voices of gain 1/2 each.
        assert!(l.iter().chain(&r).all(|x| x.abs() <= 2.001));
        assert!(l[50_000..].iter().any(|x| x.abs() > 0.1));
        assert_eq!(fx.tail_samples(), 7680);
    }

    #[test]
    fn a_change_of_the_voice_count_does_not_click() {
        let mut fx = chorus(&[(VOICES, 1.0), (MIX, 1.0)]);
        let signal = sine(220.0);
        let (before, _) = run(&mut fx, 9600, &signal);
        let mut all = before.clone();
        for voices in [4.0, 2.0, 1.0] {
            fx.set_param(VOICES, voices);
            let from = all.len();
            all.extend(run(&mut fx, 9600, |i| signal(from + i)).0);
        }
        // A 220 Hz sine of amplitude 1 steps by 0.029 at most.
        assert!(max_step(&all[4800..]) < 0.05, "{}", max_step(&all[4800..]));
    }

    #[test]
    fn a_restart_under_a_sounding_note_does_not_click() {
        let mut fx = chorus(&[(MIX, 1.0), (VOICES, 4.0)]);
        let signal = sine(400.0);
        run(&mut fx, 4800, &signal);
        fx.reset();
        // Start at a crest of the sine.
        let (l, _) = run(&mut fx, 4800, |i| signal(i + 30));
        let all: Vec<f32> = std::iter::once(0.0).chain(l).collect();
        // Four voices in step pass twice the input, which steps by 0.026.
        assert!(max_step(&all) < 0.07, "{}", max_step(&all));
    }

    /// A clock that runs at 120 bpm and wraps to tick 0 every quarter.
    fn looping(frame: usize) -> BeatClock {
        let tick = (frame as f64 * 0.04) % 960.0;
        let left = ((960.0 - tick) / 0.04).ceil() as usize;
        BeatClock {
            running: true,
            tick,
            ticks_per_frame: 0.04,
            wrap: (left < dsp::BLOCK).then_some((left as u16, 0.0)),
            ..BeatClock::default()
        }
    }

    #[test]
    fn a_jump_of_the_synced_sweep_does_not_click() {
        // A loop of a quarter wraps a cycle of 1/1 from its crest and one of
        // 2/1 from an eighth of the cycle.
        for sync in [2.0, 3.0] {
            let mut fx = chorus(&[(DEPTH, 10.0), (MIX, 1.0), (VOICES, 1.0), (SYNC, sync)]);
            let (l, _) = run_at(&mut fx, 220_000, sine(220.0), looping);
            // The input steps by 0.0144; a read position that jumped would
            // step by many times that.
            let step = max_step(&l[4800..]);
            assert!(step < 0.03, "{sync}: {step}");
        }
        let mut fx = chorus(&[(DEPTH, 10.0), (MIX, 1.0), (VOICES, 1.0), (RATE, 5.0)]);
        let signal = sine(220.0);
        let at = |from: usize| move |i: usize| looping(from + i);
        let mut all = run_at(&mut fx, 9600, &signal, at(5000)).0;
        fx.set_param(SYNC, 2.0);
        all.extend(run_at(&mut fx, 9600, |i| signal(9600 + i), at(14_600)).0);
        let step = max_step(&all[4800..]);
        assert!(step < 0.03, "sync on: {step}");
    }

    #[test]
    fn a_reset_chorus_is_a_fresh_one() {
        let params = [(RATE, 2.0), (VOICES, 3.0), (DEPTH, 6.0)];
        let mut used = chorus(&params);
        run(&mut used, 7000, sine(500.0));
        used.reset();
        let mut fresh = chorus(&params);
        assert_eq!(
            run(&mut used, 7000, sine(330.0)),
            run(&mut fresh, 7000, sine(330.0))
        );
    }
}
