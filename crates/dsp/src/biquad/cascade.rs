//! Several [`StereoBiquad`]s one after another over a whole block.
//!
//! Run sample by sample, every filter waits for the one before it. Here filter
//! `k` works on the sample `k` places back instead, on what the filter before
//! it gave one step earlier, so that within a step none waits for another. Each
//! filter still sees the same samples in the same order, so the output is the
//! same bit for bit.

use super::StereoBiquad;

/// The most filters run side by side; a longer cascade runs in parts.
const MOST: usize = 6;

/// Samples and states up to this cannot overflow an `f32` anywhere in a
/// cascade of filters with any sane gain, so none needs looking at on the way.
const TAME: f64 = 1e12;

/// One sample of both channels, in the precision of the filters.
type Wide = [f64; 2];

/// Filters `left` and `right` in place through `filters` in order, as far as
/// the shorter one goes, as [`StereoBiquad::process_any`] would sample by
/// sample: a channel that is not finite resets the filter it meets.
pub fn process_cascade(filters: &mut [StereoBiquad], left: &mut [f32], right: &mut [f32]) {
    let n = left.len().min(right.len());
    let (left, right) = (&mut left[..n], &mut right[..n]);
    for part in filters.chunks_mut(MOST) {
        if n >= MOST && is_tame(part, left, right) {
            run_part(part, left, right);
        } else {
            one_by_one(part, left, right);
        }
    }
}

fn is_tame(filters: &[StereoBiquad], left: &[f32], right: &[f32]) -> bool {
    let small = |x: &f32| x.abs() <= TAME as f32;
    // no early end, so that the compiler can look at many samples at once
    let all = |xs: &[f32]| xs.iter().fold(true, |ok, x| ok & small(x));
    let calm = |f: &StereoBiquad| f.z1.iter().chain(&f.z2).all(|z| z.abs() <= TAME);
    all(left) && all(right) && filters.iter().all(calm)
}

fn one_by_one(filters: &mut [StereoBiquad], left: &mut [f32], right: &mut [f32]) {
    for (l, r) in left.iter_mut().zip(right) {
        [*l, *r] = filters.iter_mut().fold([*l, *r], |x, f| f.process_any(x));
    }
}

fn run_part(filters: &mut [StereoBiquad], left: &mut [f32], right: &mut [f32]) {
    match filters.len() {
        1 => run::<1>(filters, left, right),
        2 => run::<2>(filters, left, right),
        3 => run::<3>(filters, left, right),
        4 => run::<4>(filters, left, right),
        5 => run::<5>(filters, left, right),
        6 => run::<MOST>(filters, left, right),
        _ => one_by_one(filters, left, right),
    }
}

/// `N` filters on their way through a block. They are a copy, which the
/// compiler can keep in registers.
struct Staggered<const N: usize> {
    filters: [StereoBiquad; N],
    /// What each filter gave in the last step.
    gave: [Wide; N],
}

impl<const N: usize> Staggered<N> {
    /// A step in which every filter has a sample, `x` being the first one's.
    #[inline(always)]
    fn step(&mut self, mut x: Wide) {
        for (filter, gave) in self.filters.iter_mut().zip(&mut self.gave) {
            x = std::mem::replace(gave, filter.step(x));
        }
    }

    /// A step at the start of a block, for the filters up to `last`: the ones
    /// after it have no sample yet.
    #[inline(always)]
    fn fill(&mut self, x: Wide, last: usize) {
        self.drain(1, last);
        self.gave[0] = self.filters[0].step(x);
    }

    /// A step of the filters `first` (at least 1) to `last`: at the end of a
    /// block the ones before it have no samples left.
    #[inline(always)]
    fn drain(&mut self, first: usize, last: usize) {
        for k in (first..=last).rev() {
            self.gave[k] = self.filters[k].step(self.gave[k - 1]);
        }
    }

    /// The last filter's sample.
    #[inline(always)]
    fn out(&self) -> [f32; 2] {
        self.gave[N - 1].map(|y| y as f32)
    }
}

/// `N` filters, for at least `N` samples.
#[inline(never)]
fn run<const N: usize>(filters: &mut [StereoBiquad], left: &mut [f32], right: &mut [f32]) {
    let Some(filters) = filters.first_chunk_mut::<N>() else {
        return;
    };
    let n = left.len();
    let wide = |l: f32, r: f32| [f64::from(l), f64::from(r)];
    let mut line = Staggered {
        filters: filters.clone(),
        gave: [[0.0; 2]; N],
    };
    for t in 0..N - 1 {
        line.fill(wide(left[t], right[t]), t);
    }
    for t in N - 1..n {
        line.step(wide(left[t], right[t]));
        [left[t + 1 - N], right[t + 1 - N]] = line.out();
    }
    for first in 1..N {
        line.drain(first, N - 1);
        let done = n - N + first;
        [left[done], right[done]] = line.out();
    }
    *filters = line.filters;
}

#[cfg(test)]
mod tests {
    use super::super::{Band, BiquadCoeffs, BiquadKind};
    use super::*;

    fn filters(count: usize) -> Vec<StereoBiquad> {
        (0..count)
            .map(|k| {
                let gain_db = if k % 2 == 0 { 9.0 } else { -6.0 };
                let band = Band {
                    sample_rate: 48_000.0,
                    freq_hz: 90.0 * 1.9f32.powi(k as i32),
                    q: 0.6 + k as f32,
                };
                StereoBiquad::new(BiquadCoeffs::design(BiquadKind::Peaking { gain_db }, band))
            })
            .collect()
    }

    /// Two channels of `len` samples that have nothing in common.
    fn noise(len: usize) -> [Vec<f32>; 2] {
        let mut source = crate::noise::WhiteNoise::new(7);
        [(); 2].map(|()| (0..len).map(|_| source.next_sample()).collect())
    }

    /// Runs `input` in blocks of `size` through a cascade and sample by sample,
    /// and compares the bits.
    fn assert_same(count: usize, size: usize, input: &[Vec<f32>; 2]) {
        let (mut fast, mut plain) = (filters(count), filters(count));
        let [mut left, mut right] = input.clone();
        for (l, r) in left.chunks_mut(size).zip(right.chunks_mut(size)) {
            process_cascade(&mut fast, l, r);
        }
        for (i, (l, r)) in input[0].iter().zip(&input[1]).enumerate() {
            let want = plain.iter_mut().fold([*l, *r], |x, f| f.process_any(x));
            let got = [left[i], right[i]];
            assert_eq!(
                got.map(f32::to_bits),
                want.map(f32::to_bits),
                "{count} filters, blocks of {size}, sample {i}"
            );
        }
    }

    #[test]
    fn a_cascade_is_its_filters_one_by_one() {
        let input = noise(1000);
        for count in 0..=9 {
            for size in [1, 5, 6, 7, 64, 1000] {
                assert_same(count, size, &input);
            }
        }
    }

    #[test]
    fn bad_and_huge_samples_reset_as_they_do_one_by_one() {
        let mut input = noise(1000);
        input[0][100] = f32::NAN;
        input[1][300] = f32::INFINITY;
        input[0][500] = f32::MAX;
        input[1][501] = -f32::MAX;
        for size in [1, 64] {
            assert_same(6, size, &input);
        }
    }

    #[test]
    fn the_shorter_channel_sets_the_length() {
        let [mut left, mut right] = noise(64);
        let rest = left[40..].to_vec();
        process_cascade(&mut filters(3), &mut left, &mut right[..40]);
        assert_eq!(left[40..], rest);
    }
}
