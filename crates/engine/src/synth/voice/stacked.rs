//! The frames of a voice with unison: its stacks of copies, and two channels
//! through the filter once they are panned apart.

use std::ops::Range;

use dsp::StereoBuf;

use super::{BlockParams, CONTROL_FRAMES, Voice};

impl Voice {
    /// [`Voice::render`] with unison. A voice that is not spread plays in
    /// mono, so its two sides are the same and one filter does.
    #[inline(never)]
    pub(super) fn render_stacked(
        &mut self,
        bp: &BlockParams,
        out: &mut StereoBuf,
        range: Range<usize>,
    ) {
        let active = self.active_sources(bp);
        self.follow_filter();
        for i in range {
            let phase = i % CONTROL_FRAMES;
            if phase == 0 || self.fresh {
                self.tick(bp, i, CONTROL_FRAMES - phase);
                self.right.follow(&self.filter);
            } else {
                self.modulation.step_trem();
                self.modulation.step_ramps();
            }
            // After the first tick, which tunes the stacks of a new note. The
            // right filter takes over the state, so turning stereo is silent.
            if !self.stereo && self.sources.is_wide(&active) {
                self.right = self.filter.clone();
                self.stereo = true;
            }
            let [left, right] = self.stacked_frame(bp, &active, i);
            out.l[i] += left;
            out.r[i] += right;
            if self.env.is_idle() {
                self.gate = false;
                return;
            }
        }
    }

    /// Gives the right filter a new mode or drive at once, which it would
    /// otherwise learn only at the next tick. Out of line: inlined into
    /// [`Voice::render_stacked`], it slowed voices without unison too.
    #[inline(never)]
    fn follow_filter(&mut self) {
        self.right.follow(&self.filter);
    }

    /// The voice's left and right sample at frame `i`.
    #[inline]
    fn stacked_frame(
        &mut self,
        bp: &BlockParams,
        active: &[bool; super::SOURCES],
        i: usize,
    ) -> [f32; 2] {
        let routed = self.modulation.is_routed(bp);
        let modulation = &self.modulation;
        let [left, right] = self.sources.next_stacked(bp, active, |k| {
            if routed {
                modulation.level(bp, k, i)
            } else {
                bp.levels[k].at(i)
            }
        });
        self.modulation.next_envs();
        let left = self.filter.process(left);
        let right = if self.stereo {
            self.right.process(right)
        } else {
            left
        };
        let env = self.env.next_value();
        let vel = self.vel_gain.next_value();
        let gain = env * vel * self.modulation.trem();
        // The ramps of the mod slots rest at 1 while none is in use.
        let [pan_left, pan_right] = self.modulation.gains();
        [
            left * gain * bp.out_l.at(i) * pan_left,
            right * gain * bp.out_r.at(i) * pan_right,
        ]
    }
}
