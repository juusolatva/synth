//! Linear interpolation of a modulation effect's targets from one control
//! point to the next (see [`super::sweep`]).

/// `N` values that move in straight lines, one segment at a time.
#[derive(Debug, Clone, Copy)]
pub(super) struct Glide<const N: usize> {
    value: [f32; N],
    step: [f32; N],
    end: [f32; N],
}

impl<const N: usize> Glide<N> {
    pub(super) fn new() -> Self {
        Self {
            value: [0.0; N],
            step: [0.0; N],
            end: [0.0; N],
        }
    }

    /// Stands at `at`.
    pub(super) fn snap(&mut self, at: [f32; N]) {
        self.value = at;
        self.step = [0.0; N];
        self.end = at;
    }

    /// Starts a segment of `len` frames from where the last one was heading to
    /// `to`.
    pub(super) fn aim(&mut self, to: [f32; N], len: usize) {
        for ((value, step), (end, to)) in self
            .value
            .iter_mut()
            .zip(&mut self.step)
            .zip(self.end.iter_mut().zip(to))
        {
            *value = *end;
            *step = (to - *end) / len.max(1) as f32;
            *end = to;
        }
    }

    /// The values of the next frame.
    #[inline]
    pub(super) fn next_frame(&mut self) -> [f32; N] {
        let now = self.value;
        for (value, step) in self.value.iter_mut().zip(self.step) {
            *value += step;
        }
        now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_runs_from_the_last_target_to_the_next() {
        let mut glide = Glide::<2>::new();
        glide.snap([1.0, 2.0]);
        glide.aim([5.0, 2.0], 4);
        let got: Vec<[f32; 2]> = (0..4).map(|_| glide.next_frame()).collect();
        assert_eq!(got, [[1.0, 2.0], [2.0, 2.0], [3.0, 2.0], [4.0, 2.0]]);
        glide.aim([5.0, 0.0], 2);
        assert_eq!(glide.next_frame(), [5.0, 2.0]);
        assert_eq!(glide.next_frame(), [5.0, 1.0]);
    }
}
