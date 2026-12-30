//! Drive insert (PLAN.md 5.3): a waveshaper or a pedal with a tone low-pass,
//! output trim and dry/wet mix. Modes 0 and 1 are a tanh and a hard clip at
//! the sample rate ([`shaper`]); modes 2 to 5 are the oversampled pedals of
//! `dsp` ([`pedals`]). The drive amount, trim and mix are smoothed and a mode
//! change crossfades over 5 ms, so no edit steps.

use dsp::StereoBuf;
use dsp::coeff::sanitize;
use dsp::db::db_to_gain;
use dsp::pedal::PedalKind;
use dsp::smoothed::Smoothed;
use project::model::EffectKind;

use super::{Effect, ProcessCtx, param_descs, retarget};

mod pedals;
mod shaper;
mod switch;

use pedals::Pedals;
use shaper::{Corner, Shaper};
use switch::{Mode, Source, Switch};

const MODE: u16 = 0;
const DRIVE: u16 = 1;
const TONE: u16 = 2;
const OUTPUT: u16 = 3;
const MIX: u16 = 4;

/// At or above this the tone low-pass is skipped.
const TONE_OFF_HZ: f32 = 19_900.0;
const SMOOTH_S: f32 = 0.005;
const FADE_S: f32 = 0.005;

/// One input sample and what is applied to it.
#[derive(Debug, Clone, Copy)]
struct Frame {
    x: [f32; 2],
    drive_db: f32,
    /// The output gain, as a factor.
    out: f32,
    mix: f32,
}

impl Frame {
    /// The insert's output from a dry and a wet sample.
    #[inline]
    fn blend(&self, dry: f32, wet: f32) -> f32 {
        let y = wet * self.out;
        dry * (1.0 - self.mix) + y * self.mix
    }
}

/// Waveshaping and pedal drive.
#[derive(Debug)]
pub struct Drive {
    sr: f32,
    /// The mode last asked for; a running crossfade finishes before it is
    /// followed.
    mode: Mode,
    switch: Switch,
    shaper: Shaper,
    pedals: Pedals,
    drive_db: Smoothed,
    output_db: Smoothed,
    mix: Smoothed,
    tone_hz: f32,
    fresh: bool,
}

impl Drive {
    /// A drive at its default parameters.
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let d = param_descs(EffectKind::Drive);
        let mut fx = Self {
            sr: sample_rate,
            mode: Mode(d[0].default),
            switch: Switch::new(sample_rate),
            shaper: Shaper::new(sample_rate),
            pedals: Pedals::new(sample_rate),
            drive_db: Smoothed::new(d[1].default, SMOOTH_S, sample_rate),
            output_db: Smoothed::new(d[3].default, SMOOTH_S, sample_rate),
            mix: Smoothed::new(d[4].default, SMOOTH_S, sample_rate),
            tone_hz: d[2].default,
            fresh: true,
        };
        fx.apply_tone();
        fx
    }

    fn apply_tone(&mut self) {
        let corner = Corner {
            hz: self.tone_hz,
            sr: self.sr,
        };
        self.shaper.set_tone(corner);
        self.pedals.set_tone(corner);
    }

    /// Takes the mode at once, for a drive that has not played.
    fn snap_mode(&mut self) {
        self.switch.snap(Source::of(self.mode));
        self.shaper.snap(self.mode);
    }

    /// Acts on the mode asked for, between two samples. Between tanh and hard
    /// clip the shaper glides by itself; a change to or from a pedal starts a
    /// crossfade, from a state at rest, and one that comes while it runs waits.
    #[inline]
    fn follow_mode(&mut self) {
        if self.switch.running() {
            return;
        }
        let want = Source::of(self.mode);
        if want == self.switch.current() {
            if want == Source::Shaper {
                self.shaper.aim(self.mode);
            }
            return;
        }
        match want {
            Source::Shaper => self.shaper.restart(self.mode),
            Source::Pedal(kind) => self.pedals.restart(kind),
        }
        self.switch.start(want);
    }

    /// One frame through `source`.
    #[inline]
    fn render(&mut self, source: Source, f: &Frame) -> [f32; 2] {
        match source {
            Source::Shaper => self.shaper.process(f),
            Source::Pedal(kind) => self.pedals.process(kind, f),
        }
    }

    /// The settings for the next frame, whose input is `x`.
    #[inline]
    fn frame(&mut self, x: [f32; 2]) -> Frame {
        Frame {
            x,
            drive_db: self.drive_db.next_value(),
            out: db_to_gain(self.output_db.next_value()),
            mix: self.mix.next_value(),
        }
    }

    /// The pedal that plays alone with every knob at rest, if one does: then
    /// all frames up to the next change have the same settings.
    fn steady_pedal(&self) -> Option<PedalKind> {
        let knobs = [&self.drive_db, &self.output_db, &self.mix];
        let still = !self.switch.running() && knobs.iter().all(|s| s.is_settled());
        match Source::of(self.mode) {
            Source::Pedal(kind) if still && self.switch.current() == Source::Pedal(kind) => {
                Some(kind)
            }
            _ => None,
        }
    }

    /// The next output frame, both sources while one fades into the other.
    #[inline]
    fn next_frame(&mut self, f: &Frame) -> [f32; 2] {
        self.follow_mode();
        if !self.switch.running() {
            return self.render(self.switch.current(), f);
        }
        let t = self.switch.advance();
        let from = self.render(self.switch.previous(), f);
        let to = self.render(self.switch.current(), f);
        [0, 1].map(|ch| from[ch] * (1.0 - t) + to[ch] * t)
    }
}

impl Effect for Drive {
    fn prepare(&mut self, sr: f32, _max_block: usize) {
        self.sr = sr;
        self.switch.prepare(sr);
        self.shaper.prepare(sr);
        self.pedals.prepare(sr);
        for s in [&mut self.drive_db, &mut self.output_db, &mut self.mix] {
            s.set_time(SMOOTH_S, sr);
        }
        self.apply_tone();
        self.reset();
    }

    fn reset(&mut self) {
        for s in [&mut self.drive_db, &mut self.output_db, &mut self.mix] {
            s.snap(s.target());
        }
        self.snap_mode();
        self.shaper.reset();
        self.pedals.reset();
        self.fresh = true;
    }

    fn set_param(&mut self, id: u16, v: f32) {
        let Some(d) = param_descs(EffectKind::Drive).get(usize::from(id)) else {
            return;
        };
        if v.is_nan() {
            return;
        }
        let (v, snap) = (d.clamp(v), self.fresh);
        match id {
            MODE => {
                self.mode = Mode(v);
                if snap {
                    self.snap_mode();
                }
            }
            DRIVE => retarget(&mut self.drive_db, v, snap),
            TONE => {
                self.tone_hz = v;
                self.apply_tone();
            }
            OUTPUT => retarget(&mut self.output_db, v, snap),
            MIX => retarget(&mut self.mix, v, snap),
            _ => {}
        }
    }

    fn process(&mut self, buf: &mut StereoBuf, _ctx: &ProcessCtx, n: usize) {
        let n = n.min(buf.l.len());
        self.fresh = false;
        for i in 0..n {
            if let Some(kind) = self.steady_pedal() {
                let frame = self.frame([0.0; 2]);
                self.pedals.process_run(kind, &frame, (buf, i..n));
                return;
            }
            let frame = self.frame([sanitize(buf.l[i]), sanitize(buf.r[i])]);
            [buf.l[i], buf.r[i]] = self.next_frame(&frame);
        }
    }
}

#[cfg(test)]
mod tests;
#[cfg(test)]
mod tests_modes;
