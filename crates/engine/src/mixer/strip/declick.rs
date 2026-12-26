//! Smooths the step that a change of a strip's inserts would leave in its
//! signal: an insert that is added, removed or moved swaps the chain between
//! two samples. The output crossfades over [`FADE_S`] from the last sample of
//! the old chain, held, to the new chain. So the new chain is also faded in: a
//! new insert starts from rest with its input in the middle of a wave, and the
//! jump that a pedal or a cabinet makes of that comes out scaled down. A
//! chain that is new where there was none crossfades from its own input, which
//! is what was heard until then.

use dsp::{BLOCK, StereoBuf};

/// Time of the crossfade.
const FADE_S: f32 = 0.005;

#[derive(Debug, Clone, Copy)]
pub(super) struct Declick {
    /// The last sample that left the chain, left and right.
    last: [f32; 2],
    /// The sample the running fade starts from.
    held: [f32; 2],
    /// The input of the block, for a fade that starts from it.
    dry: StereoBuf,
    from_input: bool,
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
            held: [0.0; 2],
            dry: StereoBuf::SILENT,
            from_input: false,
            left: 0,
            length: (FADE_S * sample_rate).max(1.0) as u32,
            armed: false,
            primed: false,
        }
    }

    /// A fade from the chain's input is due or running.
    fn fades_from_input(&self) -> bool {
        self.from_input && (self.armed || self.left > 0)
    }

    /// The chain changed: fade from where the signal is now. A strip that has
    /// not run yet has no signal to fade from.
    pub(super) fn arm(&mut self) {
        if self.primed {
            self.armed = true;
            self.from_input = false;
        }
    }

    /// A chain where there was none: fade from its input to its output.
    pub(super) fn arm_from_input(&mut self) {
        self.armed = true;
        self.from_input = true;
    }

    /// A block has run, so what this strip is part of has been heard.
    pub(super) fn is_primed(&self) -> bool {
        self.primed
    }

    /// Takes the chain's input of one block, before the inserts change it.
    pub(super) fn keep_input(&mut self, buf: &StereoBuf) {
        if self.fades_from_input() {
            self.dry = *buf;
        }
    }

    /// Takes the chain's output of one block.
    pub(super) fn apply(&mut self, buf: &mut StereoBuf) {
        if self.armed {
            self.armed = false;
            self.held = self.last;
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
        for (i, (l, r)) in buf.l.iter_mut().zip(&mut buf.r).enumerate() {
            let weight = self.left as f32 * per_sample;
            let from = if self.from_input {
                [self.dry.l[i], self.dry.r[i]]
            } else {
                self.held
            };
            *l += (from[0] - *l) * weight;
            *r += (from[1] - *r) * weight;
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

    /// What a new insert with its own delay does: silence, then full level.
    #[test]
    fn a_jump_in_the_new_chain_is_faded_in() {
        let mut declick = Declick::new(48_000.0);
        run(&mut declick, 0.0);
        declick.arm();
        let mut buf = block(0.0);
        buf.l[10..].fill(1.0);
        declick.apply(&mut buf);
        assert!(buf.l[10] < 0.05, "{}", buf.l[10]);
    }

    #[test]
    fn a_new_chain_starts_from_its_input() {
        let mut declick = Declick::new(48_000.0);
        declick.arm_from_input();
        // A later change before the first block does not cancel it.
        declick.arm();
        declick.keep_input(&block(0.5));
        let first = run(&mut declick, -0.5);
        assert_eq!((first.l[0], first.r[0]), (0.5, -0.5));
        assert!(first.l[BLOCK - 1] < first.l[0]);
    }

    #[test]
    fn a_strip_that_has_not_run_does_not_fade() {
        let mut declick = Declick::new(48_000.0);
        declick.arm();
        assert_eq!(run(&mut declick, 0.5).l, block(0.5).l);
    }
}
