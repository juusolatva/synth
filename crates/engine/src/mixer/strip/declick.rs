//! Smooths the step that a change of a strip's inserts would leave in its
//! signal: an insert that is added, removed or moved swaps the chain between
//! two samples. The new chain starts from the last sample of the old one and
//! the difference runs out over [`FADE_S`].

use dsp::{BLOCK, StereoBuf};

/// Time over which the difference runs out.
const FADE_S: f32 = 0.005;

#[derive(Debug, Clone, Copy)]
pub(super) struct Declick {
    /// The last sample that left the chain, left and right.
    last: [f32; 2],
    /// `last` minus the first sample of the changed chain.
    offset: [f32; 2],
    /// Samples the fade has still to run.
    left: u32,
    length: u32,
    armed: bool,
    /// A block has run, so `last` is a sample that was heard.
    primed: bool,
}

impl Declick {
    pub(super) fn new(sample_rate: f32) -> Self {
        Self {
            last: [0.0; 2],
            offset: [0.0; 2],
            left: 0,
            length: (FADE_S * sample_rate).max(1.0) as u32,
            armed: false,
            primed: false,
        }
    }

    /// The chain changed: fade from where the signal is now. A strip that has
    /// not run yet has no signal to fade from.
    pub(super) fn arm(&mut self) {
        self.armed = self.primed;
    }

    /// Takes the chain's output of one block.
    pub(super) fn apply(&mut self, buf: &mut StereoBuf) {
        if self.armed {
            self.armed = false;
            self.offset = [self.last[0] - buf.l[0], self.last[1] - buf.r[0]];
            self.left = self.length;
        }
        if self.left > 0 {
            self.fade(buf);
        }
        self.last = [buf.l[BLOCK - 1], buf.r[BLOCK - 1]];
        self.primed = true;
    }

    fn fade(&mut self, buf: &mut StereoBuf) {
        let per_sample = 1.0 / self.length as f32;
        for (l, r) in buf.l.iter_mut().zip(&mut buf.r) {
            let weight = self.left as f32 * per_sample;
            *l += self.offset[0] * weight;
            *r += self.offset[1] * weight;
            self.left = self.left.saturating_sub(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(value: f32) -> StereoBuf {
        StereoBuf {
            l: [value; BLOCK],
            r: [-value; BLOCK],
        }
    }

    fn run(declick: &mut Declick, value: f32) -> StereoBuf {
        let mut buf = block(value);
        declick.apply(&mut buf);
        buf
    }

    #[test]
    fn a_changed_chain_starts_where_the_old_one_ended_and_runs_out() {
        let mut declick = Declick::new(48_000.0);
        run(&mut declick, 0.5);
        declick.arm();
        let first = run(&mut declick, -0.5);
        assert_eq!((first.l[0], first.r[0]), (0.5, -0.5));
        for pair in first.l.windows(2) {
            assert!((pair[1] - pair[0]).abs() < 0.01, "{pair:?}");
        }
        // 240 samples of fade, so nothing is left after four blocks.
        for _ in 0..3 {
            run(&mut declick, -0.5);
        }
        assert_eq!(run(&mut declick, -0.5).l, block(-0.5).l);
    }

    #[test]
    fn a_strip_that_has_not_run_does_not_fade() {
        let mut declick = Declick::new(48_000.0);
        declick.arm();
        assert_eq!(run(&mut declick, 0.5).l, block(0.5).l);
    }
}
