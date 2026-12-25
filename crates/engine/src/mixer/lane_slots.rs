//! Automation over knob values: the values that lanes hold over the commanded
//! ones of one owner of parameters. What sounds in a slot is the lane value if
//! there is one, else the knob's.

/// Up to 32 parameters. A lane value stays for as long as it is driven again
/// before every [`sweep`](Self::sweep).
#[derive(Debug, Clone, Copy)]
pub(crate) struct LaneSlots<const N: usize> {
    values: [f32; N],
    /// Bit `i`: slot `i` has a lane value.
    on: u32,
    /// Bit `i`: driven since the last sweep.
    fresh: u32,
}

impl<const N: usize> LaneSlots<N> {
    pub(crate) const NEW: Self = Self {
        values: [0.0; N],
        on: 0,
        fresh: 0,
    };

    /// Puts the lane value `v` over slot `i`. True if what sounds may have
    /// changed. A slot out of range is ignored.
    pub(crate) fn drive(&mut self, i: usize, v: f32) -> bool {
        const { assert!(N <= 32) };
        let Some(value) = self.values.get_mut(i) else {
            return false;
        };
        let bit = 1 << i;
        let changed = self.on & bit == 0 || value.to_bits() != v.to_bits();
        *value = v;
        self.on |= bit;
        self.fresh |= bit;
        changed
    }

    /// The lane value over slot `i`.
    pub(crate) fn get(&self, i: usize) -> Option<f32> {
        let value = self.values.get(i)?;
        (self.on >> i & 1 == 1).then_some(*value)
    }

    /// Whether any slot has a lane value.
    pub(crate) fn any(&self) -> bool {
        self.on != 0
    }

    /// Takes away the lane values that were not driven since the last sweep
    /// and returns their slots as bits.
    pub(crate) fn sweep(&mut self) -> u32 {
        let gone = self.on & !self.fresh;
        self.on = self.fresh;
        self.fresh = 0;
        gone
    }
}

/// The positions of the set bits of `mask`, lowest first.
pub(crate) fn bits(mut mask: u32) -> impl Iterator<Item = usize> {
    std::iter::from_fn(move || {
        let i = (mask != 0).then(|| mask.trailing_zeros() as usize)?;
        mask &= mask - 1;
        Some(i)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_value_stays_while_it_is_driven_and_is_swept_after() {
        let mut slots = LaneSlots::<4>::NEW;
        assert_eq!(slots.get(1), None);
        assert!(slots.drive(1, 0.5));
        assert!(slots.drive(3, 0.0));
        assert_eq!(slots.sweep(), 0, "both were driven");
        assert!(!slots.drive(1, 0.5), "the same value");
        assert_eq!(slots.sweep(), 0b1000, "slot 3 was not driven");
        assert_eq!((slots.get(1), slots.get(3)), (Some(0.5), None));
        assert_eq!(slots.sweep(), 0b0010);
        assert_eq!(slots.sweep(), 0);
        assert!(!slots.drive(4, 1.0), "out of range");
        assert_eq!(slots.get(4), None);
        assert_eq!(bits(0b1010).collect::<Vec<_>>(), [1, 3]);
    }
}
