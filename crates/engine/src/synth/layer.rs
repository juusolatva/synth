//! The patch of one sound as its knobs set it, and the automated parameters
//! over it. What plays is both; what is reported is the knobs'.

use project::automation::MAX_LANES_PER_TRACK;

use super::patch::SynthPatch;

/// `(parameter index, value)` in engine units; the unused places are zero, so
/// that equal lists compare equal.
#[derive(Debug, Clone, Copy, PartialEq)]
struct LaneList {
    entries: [(u16, f32); MAX_LANES_PER_TRACK],
    len: usize,
}

impl LaneList {
    const EMPTY: Self = Self {
        entries: [(0, 0.0); MAX_LANES_PER_TRACK],
        len: 0,
    };

    fn as_slice(&self) -> &[(u16, f32)] {
        &self.entries[..self.len]
    }

    /// The first `MAX_LANES_PER_TRACK` of `lanes`.
    fn collect(lanes: impl Iterator<Item = (u16, f32)>) -> Self {
        let mut list = Self::EMPTY;
        for (place, lane) in list.entries.iter_mut().zip(lanes) {
            *place = lane;
            list.len += 1;
        }
        list
    }
}

#[derive(Debug)]
pub(crate) struct Layered {
    /// Sanitized.
    base: SynthPatch,
    lanes: LaneList,
}

impl Layered {
    /// `base` is sanitized already.
    pub(crate) fn new(base: SynthPatch) -> Self {
        Self {
            base,
            lanes: LaneList::EMPTY,
        }
    }

    pub(crate) fn base(&self) -> SynthPatch {
        self.base
    }

    /// Replaces the knobs' patch with a sanitized one.
    pub(crate) fn replace(&mut self, base: SynthPatch) {
        self.base = base;
    }

    /// Turns one knob. False for an unknown parameter.
    pub(crate) fn set(&mut self, param: u16, value: f32) -> bool {
        let mut next = self.base;
        let known = next.set(param, value);
        if known {
            self.base = next.sanitized();
        }
        known
    }

    /// Takes the automated parameters. False if they are the ones it has.
    pub(crate) fn set_lanes(&mut self, lanes: impl Iterator<Item = (u16, f32)>) -> bool {
        let next = LaneList::collect(lanes);
        let changed = next != self.lanes;
        self.lanes = next;
        changed
    }

    /// The patch to play, sanitized.
    pub(crate) fn played(&self) -> SynthPatch {
        if self.lanes.len == 0 {
            return self.base;
        }
        let mut patch = self.base;
        for &(param, value) in self.lanes.as_slice() {
            patch.set(param, value);
        }
        patch.sanitized()
    }

    pub(crate) fn lane_value(&self, param: u16) -> Option<f32> {
        let mut lanes = self.lanes.as_slice().iter();
        lanes.find(|(p, _)| *p == param).map(|&(_, v)| v)
    }
}

#[cfg(test)]
mod tests {
    use dsp::StereoBuf;
    use project::ids::{ParamId, synth};

    use crate::instrument::{Instrument, NoteEvent, TimedEvent};
    use crate::synth::{SynthInstrument, SynthPatch};

    const CUTOFF: u16 = synth::FILTER_CUTOFF_HZ;
    const LEVEL: u16 = synth::osc(0, synth::OSC_LEVEL);

    fn instrument() -> SynthInstrument {
        SynthInstrument::new(48_000.0, SynthPatch::sine())
    }

    fn block(synth: &mut SynthInstrument, events: &[TimedEvent]) -> f32 {
        let mut out = StereoBuf::SILENT;
        synth.render(events, &mut out);
        out.l.iter().fold(0.0, |m, x| m.max(x.abs()))
    }

    const NOTE: TimedEvent = TimedEvent {
        frame: 0,
        event: NoteEvent::On {
            pitch: 69,
            vel: 127,
        },
    };

    #[test]
    fn a_lane_plays_over_the_knobs_and_patch_swaps() {
        let cutoffs = |s: &SynthInstrument| {
            let base = s.live_patch().expect("a synth").filter.cutoff_hz;
            (s.patch().filter.cutoff_hz, base)
        };
        let mut s = instrument();
        s.set_param(ParamId::synth(0, CUTOFF), 1000.0);
        s.set_lanes(&[(CUTOFF, 300.0)]);
        assert_eq!(cutoffs(&s), (300.0, 1000.0));
        s.set_param(ParamId::synth(0, CUTOFF), 900.0);
        assert_eq!(cutoffs(&s), (300.0, 900.0));
        s.set_patch(&SynthPatch::sine());
        let knob = SynthPatch::sine().filter.cutoff_hz;
        assert_eq!(cutoffs(&s), (300.0, knob));
        s.set_lanes(&[]);
        assert_eq!(cutoffs(&s), (knob, knob));
        assert_eq!(s.lane_value(CUTOFF), None);
    }

    #[test]
    fn a_silent_instrument_starts_at_the_lane_and_a_sounding_one_glides() {
        let mut idle = instrument();
        idle.set_lanes(&[(LEVEL, 0.0)]);
        assert_eq!(block(&mut idle, &[NOTE]), 0.0);
        let mut sounding = instrument();
        for _ in 0..20 {
            block(&mut sounding, &[NOTE]);
        }
        sounding.set_lanes(&[(LEVEL, 0.0)]);
        assert!(block(&mut sounding, &[]) > 0.01);
    }
}
