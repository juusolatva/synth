//! The other open strings ringing along: a damped comb for each of E2, A2, D3,
//! G3, B3 and E4, fed by what is played. Only what has been round a loop comes
//! out.

use std::f64::consts::TAU;

use super::coeffs::{Angle, Pole};
use crate::coeff::{flush, limit, one_pole_alpha, sanitize};
use crate::delay_line::DelayLine;
use crate::ramp::LinearRamp;

/// The open strings in Hz.
const OPEN_HZ: [f64; 6] = [82.407, 110.0, 146.832, 195.998, 246.942, 329.628];
const T60_S: f64 = 2.8;
const LOSS_HZ: f32 = 3500.0;
/// The rate the differenced input is scaled to, so all rates drive alike.
const DRIVE_RATE: f32 = 48_000.0;
/// Puts the ringing 13 dB under the played notes on a lead phrase at level 1
/// (a test holds it there).
const GAIN: f32 = 0.0793;
/// The time for the level to move across its whole range.
const LEVEL_S: f32 = 0.01;
const STOP_S: f32 = 0.03;
/// The old output fades over this when [`StringRing::restart`] cuts a stop short.
const CUT_S: f32 = 0.002;
/// Under this, for [`QUIET_S`], the ringing is over.
const QUIET: f32 = 1e-5;
const QUIET_S: f32 = 0.05;

#[derive(Debug, Clone)]
struct Open {
    line: DelayLine,
    delay: f32,
    gain: f32,
    z: f32,
}

impl Open {
    fn new(hz: f64, sample_rate: f32) -> Self {
        let rate = f64::from(sample_rate);
        // the loss filter delays too; the line is shorter by as much
        let pole = (-TAU * f64::from(LOSS_HZ) / rate).exp();
        let delay = rate / hz - Pole(pole).response(Angle(TAU * hz / rate)).1;
        let len = delay.ceil() as usize + 1;
        let mut line = DelayLine::new(len);
        // write the whole buffer now, so the audio thread meets no new page
        for _ in 0..len + 4 {
            line.push(0.0);
        }
        line.reset();
        Self {
            line,
            delay: delay as f32,
            gain: 10f64.powf(-3.0 / (hz * T60_S)) as f32,
            z: 0.0,
        }
    }

    #[inline]
    fn process(&mut self, drive: f32, a: f32) -> f32 {
        self.z = flush(self.z + a * (self.line.read(self.delay) - self.z));
        let back = self.gain * self.z;
        self.line.push(drive + back);
        back
    }

    fn clear(&mut self) {
        self.line.reset();
        self.z = 0.0;
    }
}

/// One bank of ringing strings. [`StringRing::new`] allocates; nothing else does.
#[derive(Debug, Clone)]
pub struct StringRing {
    strings: [Open; 6],
    loss: f32,
    drive_gain: f32,
    /// The last input, for the difference that keeps DC out of the loops.
    last: f32,
    level: LinearRamp,
    /// 1, or falling to 0 after [`StringRing::stop`].
    fade: LinearRamp,
    idle: bool,
    peak: f32,
    frames: u32,
    quiet_frames: u32,
    /// The last sample given out.
    out: f32,
    /// What is left of the output cut off by a restart, and its steps to go.
    tail_step: f32,
    tail_left: u32,
    cut_frames: u32,
}

impl StringRing {
    #[must_use]
    pub fn new(sample_rate: f32) -> Self {
        let sample_rate = limit(sample_rate, 8000.0, 768_000.0);
        Self {
            strings: OPEN_HZ.map(|hz| Open::new(hz, sample_rate)),
            loss: one_pole_alpha(LOSS_HZ, sample_rate),
            drive_gain: sample_rate / DRIVE_RATE,
            last: 0.0,
            level: LinearRamp::new(0.0, LEVEL_S, sample_rate),
            fade: LinearRamp::new(1.0, STOP_S, sample_rate),
            idle: true,
            peak: 0.0,
            frames: 0,
            quiet_frames: (QUIET_S * sample_rate) as u32,
            out: 0.0,
            tail_step: 0.0,
            tail_left: 0,
            cut_frames: (CUT_S * sample_rate) as u32,
        }
    }

    /// True when nothing rings: [`StringRing::next_sample`] with no input then
    /// gives 0.
    #[must_use]
    pub fn is_idle(&self) -> bool {
        self.idle
    }

    /// The ringing for one sample of the played strings, to be added to them.
    /// `level` 0 to 1; at 0 the bank is silenced and costs next to nothing.
    #[inline]
    pub fn next_sample(&mut self, input: f32, level: f32) -> f32 {
        let input = sanitize(input);
        let drive = (input - self.last) * self.drive_gain;
        self.last = input;
        let level = limit(level, 0.0, 1.0);
        let nothing_to_add = level == 0.0 || drive.abs() < QUIET;
        if self.idle && nothing_to_add {
            return 0.0;
        }
        self.idle = false;
        self.level.set_target(level);
        self.ring(drive)
    }

    #[inline(never)]
    fn ring(&mut self, drive: f32) -> f32 {
        let mut sum = 0.0;
        for s in &mut self.strings {
            sum += s.process(drive, self.loss);
        }
        let mut out = sum * GAIN * self.level.next_value() * self.fade.next_value();
        if self.tail_left > 0 {
            out += self.tail_step * self.tail_left as f32;
            self.tail_left -= 1;
        }
        self.out = out;
        self.watch(drive.abs().max(sum.abs()));
        out
    }

    /// Clears the bank once it was silenced or has died away.
    fn watch(&mut self, size: f32) {
        self.peak = self.peak.max(size);
        self.frames += 1;
        let window_over = self.frames >= self.quiet_frames;
        let died = window_over && self.peak < QUIET;
        if died || self.is_silenced() {
            self.clear();
        } else if window_over {
            (self.peak, self.frames) = (0.0, 0);
        }
    }

    /// Turned down to nothing, or stopped and faded out.
    fn is_silenced(&self) -> bool {
        let turned_down = [self.level.value(), self.level.target()] == [0.0; 2];
        turned_down || self.fade.value() == 0.0
    }

    /// Fades the ringing out over 30 ms and then forgets it.
    pub fn stop(&mut self) {
        if !self.idle {
            self.fade.set_target(0.0);
        }
    }

    /// For a new note while a stop is still fading: forgets what rang, so that
    /// the note feeds the strings in full. The old output fades over 2 ms.
    /// Does nothing to a bank that is not stopping.
    pub fn restart(&mut self) {
        if self.idle || self.fade.target() != 0.0 {
            return;
        }
        let (out, level) = (self.out, self.level.value());
        self.clear();
        self.level.snap(level);
        self.last = 0.0;
        self.idle = false;
        self.tail_step = out / (self.cut_frames + 1) as f32;
        self.tail_left = self.cut_frames;
    }

    /// Silences everything at once, in constant time.
    pub fn clear(&mut self) {
        self.strings.iter_mut().for_each(Open::clear);
        self.level.snap(0.0);
        self.fade.snap(1.0);
        self.idle = true;
        (self.peak, self.frames) = (0.0, 0);
        (self.out, self.tail_left) = (0.0, 0);
    }
}
