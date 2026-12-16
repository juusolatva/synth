//! Sidechain taps: copies of a track's signal that keyed inserts read
//! (PLAN.md 5.8). Two taps per track slot, so one source can feed a pre- and
//! a post-fader key in the same block.

use dsp::StereoBuf;
use project::ids::MAX_TRACKS;
use project::model::Tap;
use project::routing::{KeyRoute, RoutingTable};

/// Storage for both taps of every track slot.
#[derive(Debug)]
pub(crate) struct Taps {
    bufs: Box<[[StereoBuf; 2]; MAX_TRACKS]>,
    /// Block counter value at the last write (debug builds only).
    #[cfg(debug_assertions)]
    stamp: [[u64; 2]; MAX_TRACKS],
    #[cfg(debug_assertions)]
    block_counter: u64,
}

fn index(tap: Tap) -> usize {
    match tap {
        Tap::PreFader => 0,
        Tap::PostFader => 1,
    }
}

impl Taps {
    /// Allocates 64 KB. UI thread only.
    pub(crate) fn new() -> Self {
        let bufs: Box<[[StereoBuf; 2]; MAX_TRACKS]> = vec![[StereoBuf::SILENT; 2]; MAX_TRACKS]
            .into_boxed_slice()
            .try_into()
            .expect("the vector has MAX_TRACKS entries");
        Self {
            bufs,
            #[cfg(debug_assertions)]
            stamp: [[0; 2]; MAX_TRACKS],
            #[cfg(debug_assertions)]
            block_counter: 0,
        }
    }

    pub(crate) fn begin_block(&mut self) {
        #[cfg(debug_assertions)]
        {
            self.block_counter += 1;
        }
    }

    /// Copies `buf` into tap `tap` of track `slot`.
    pub(crate) fn write(&mut self, slot: usize, tap: Tap, buf: &StereoBuf) {
        self.bufs[slot][index(tap)] = *buf;
        self.touch(slot, tap);
    }

    /// Makes both taps of `slot` silent for this block (a missing source).
    pub(crate) fn silence(&mut self, slot: usize) {
        self.bufs[slot] = [StereoBuf::SILENT; 2];
        self.touch(slot, Tap::PreFader);
        self.touch(slot, Tap::PostFader);
    }

    fn touch(&mut self, slot: usize, tap: Tap) {
        #[cfg(debug_assertions)]
        {
            self.stamp[slot][index(tap)] = self.block_counter;
        }
        #[cfg(not(debug_assertions))]
        let _ = (slot, tap);
    }

    /// The tap a key route names. In debug builds it must have been written
    /// in this block, which catches a destination run before its source.
    pub(crate) fn read(&self, route: KeyRoute) -> &StereoBuf {
        let slot = usize::from(route.src);
        #[cfg(debug_assertions)]
        debug_assert_eq!(
            self.stamp[slot][index(route.tap)],
            self.block_counter,
            "key tap of track {slot} read before it was written in this block"
        );
        &self.bufs[slot][index(route.tap)]
    }
}

/// What a strip needs besides its own state to process: the scratch buffer
/// for the bypass crossfade, the taps, the routing table and where this strip
/// sits in the table (`TRACK_BASE + slot`, `RETURN_BASE + slot` or
/// `MASTER_INDEX`).
#[derive(Debug)]
pub(crate) struct Bus<'a> {
    pub(crate) dry: &'a mut StereoBuf,
    pub(crate) taps: &'a mut Taps,
    pub(crate) routing: &'a RoutingTable,
    pub(crate) index: usize,
}

impl Bus<'_> {
    /// Copies `buf` to the tap `tap` of this strip when some insert keys from
    /// it. Only track strips (index below 64) can be tapped.
    pub(crate) fn write_tap(&mut self, tap: Tap, buf: &StereoBuf) {
        let mask = match tap {
            Tap::PreFader => self.routing.tapped_pre,
            Tap::PostFader => self.routing.tapped_post,
        };
        if self.index < MAX_TRACKS && mask >> self.index & 1 == 1 {
            self.taps.write(self.index, tap, buf);
        }
    }
}

/// The key signal of insert `position` of the strip at `index`, if it has a
/// route.
pub(crate) fn key_for<'a>(
    taps: &'a Taps,
    routing: &RoutingTable,
    index: usize,
    position: usize,
) -> Option<&'a StereoBuf> {
    routing.key(index, position).map(|r| taps.read(r))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dc(v: f32) -> StereoBuf {
        let mut b = StereoBuf::SILENT;
        b.l.fill(v);
        b.r.fill(v);
        b
    }

    #[test]
    fn a_tap_reads_back_what_was_written_this_block() {
        let mut taps = Taps::new();
        taps.begin_block();
        taps.write(7, Tap::PostFader, &dc(0.25));
        let post = KeyRoute {
            src: 7,
            tap: Tap::PostFader,
        };
        assert_eq!(taps.read(post).l[0], 0.25);
        taps.silence(7);
        assert_eq!(taps.read(post).l[0], 0.0);
    }

    #[test]
    fn only_tapped_track_strips_write() {
        let table = RoutingTable {
            tapped_pre: 1 << 2,
            ..RoutingTable::default()
        };
        let (mut dry, mut taps) = (StereoBuf::SILENT, Taps::new());
        taps.begin_block();
        taps.silence(3); // never written by a strip: reads as silence
        for index in [2, 3, 66] {
            let mut bus = Bus {
                dry: &mut dry,
                taps: &mut taps,
                routing: &table,
                index,
            };
            bus.write_tap(Tap::PreFader, &dc(1.0));
            bus.write_tap(Tap::PostFader, &dc(1.0));
        }
        let pre = |s| {
            taps.read(KeyRoute {
                src: s,
                tap: Tap::PreFader,
            })
            .l[0]
        };
        assert_eq!((pre(2), pre(3)), (1.0, 0.0));
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "read before it was written")]
    fn a_stale_tap_trips_the_debug_stamp() {
        let mut taps = Taps::new();
        taps.begin_block();
        taps.write(1, Tap::PreFader, &dc(1.0));
        taps.begin_block();
        taps.read(KeyRoute {
            src: 1,
            tap: Tap::PreFader,
        });
    }
}
