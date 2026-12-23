//! The garbage queue: how the audio thread gives up heap values (PLAN.md 2.5).
//!
//! The audio thread never drops a `Box`, `Arc` or `Vec`. A value it is done
//! with is pushed onto an `rtrb` queue and the UI thread frees it in
//! [`EngineHandle::collect_garbage`](crate::EngineHandle::collect_garbage). If
//! the queue is full the value parks in a small fixed ring that is retried at
//! the start of every block; if that is full too the value is leaked on
//! purpose and counted in `EngineShared::leaked_garbage`.

use std::sync::Arc;

use project::compile::Score;
use project::routing::RoutingTable;
use rtrb::Producer;

use crate::command::{PadPatchSwap, PatchSwap};
use crate::mixer::{EffectBox, InsertSwap, InstrumentBox, InstrumentSwap, Strip, StripSwap};
use crate::shared::EngineShared;

/// Entries in the garbage queue.
pub const GARBAGE_QUEUE_CAPACITY: usize = 1024;
/// Slots in the pending ring that holds values while the queue is full.
pub const GARBAGE_PENDING: usize = 16;

/// A value on its way out of the audio thread. Wrapped in [`Retire`] so that
/// dropping it on the audio thread trips a debug assertion.
#[derive(Debug)]
pub enum Garbage {
    /// Never read: the value only has to live until the UI thread frees it.
    #[allow(dead_code)]
    Patch(Retire<Box<PatchSwap>>),
    #[allow(dead_code)]
    PadPatch(Retire<Box<PadPatchSwap>>),
    /// A replaced or rejected score. The last owner of its tracks frees them.
    #[allow(dead_code)]
    Score(Retire<Arc<Score>>),
    /// An emptied (or rejected, still full) strip shell.
    #[allow(dead_code)]
    StripSwap(Retire<Box<StripSwap>>),
    /// A replaced or removed strip, with its inserts.
    #[allow(dead_code)]
    Strip(Retire<Box<Strip>>),
    #[allow(dead_code)]
    InsertSwap(Retire<Box<InsertSwap>>),
    /// A removed insert effect.
    #[allow(dead_code)]
    Effect(Retire<EffectBox>),
    #[allow(dead_code)]
    InstrumentSwap(Retire<Box<InstrumentSwap>>),
    /// A replaced or removed instrument.
    #[allow(dead_code)]
    Instrument(Retire<InstrumentBox>),
    /// A replaced or rejected routing table.
    #[allow(dead_code)]
    Routing(Retire<Box<RoutingTable>>),
}

/// Marks a value that must be freed off the audio thread. Its `Drop` asserts
/// (in debug builds) that it does not run inside `Engine::process`.
#[derive(Debug)]
pub struct Retire<T>(T);

impl<T> Retire<T> {
    #[must_use]
    pub fn new(value: T) -> Self {
        Self(value)
    }
}

impl<T> Drop for Retire<T> {
    fn drop(&mut self) {
        debug_assert!(
            !crate::rt::in_audio_scope(),
            "a retired value was dropped on the audio thread"
        );
    }
}

/// The audio-thread side: the queue's producer plus the pending ring.
#[derive(Debug)]
pub(crate) struct GarbageSink {
    queue: Producer<Garbage>,
    pending: [Option<Garbage>; GARBAGE_PENDING],
    head: usize,
    len: usize,
}

impl GarbageSink {
    pub(crate) fn new(queue: Producer<Garbage>) -> Self {
        Self {
            queue,
            pending: std::array::from_fn(|_| None),
            head: 0,
            len: 0,
        }
    }

    /// Moves parked values into the queue, oldest first, until it is full again.
    pub(crate) fn retry_pending(&mut self) {
        while self.len > 0 {
            let Some(item) = self.pending[self.head].take() else {
                break;
            };
            match self.queue.push(item) {
                Ok(()) => {
                    self.head = (self.head + 1) % GARBAGE_PENDING;
                    self.len -= 1;
                }
                Err(rtrb::PushError::Full(item)) => {
                    self.pending[self.head] = Some(item);
                    break;
                }
            }
        }
    }

    /// Hands `item` to the UI thread. Never drops it here: it goes to the
    /// queue, else the pending ring, else it is leaked and counted. Values
    /// queue behind parked ones so the order is kept.
    pub(crate) fn retire(&mut self, item: Garbage, shared: &EngineShared) {
        let item = if self.len == 0 {
            match self.queue.push(item) {
                Ok(()) => return,
                Err(rtrb::PushError::Full(item)) => item,
            }
        } else {
            item
        };
        if self.len < GARBAGE_PENDING {
            let tail = (self.head + self.len) % GARBAGE_PENDING;
            self.pending[tail] = Some(item);
            self.len += 1;
        } else {
            std::mem::forget(item);
            shared.note_leaked_garbage();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mixer::{InsertSwap, InstrumentSwap, StripSwap};
    use crate::synth::SynthPatch;
    use rtrb::{Consumer, RingBuffer};

    const CAP: usize = 4;

    /// A garbage value that carries a sequence number in `track`.
    fn item(seq: u8) -> Garbage {
        Garbage::Patch(Retire::new(Box::new(PatchSwap {
            track: seq,
            patch: SynthPatch::sine(),
        })))
    }

    fn setup() -> (GarbageSink, Consumer<Garbage>, EngineShared) {
        let (tx, rx) = RingBuffer::new(CAP);
        (GarbageSink::new(tx), rx, EngineShared::default())
    }

    fn pop_all(rx: &mut Consumer<Garbage>, into: &mut Vec<u8>) {
        while let Ok(Garbage::Patch(r)) = rx.pop() {
            into.push(r.0.track);
        }
    }

    /// Retries and collects until nothing is left, like a few ticks and blocks.
    fn drain(sink: &mut GarbageSink, rx: &mut Consumer<Garbage>, into: &mut Vec<u8>) {
        for _ in 0..(GARBAGE_PENDING + 2) {
            sink.retry_pending();
            pop_all(rx, into);
        }
        assert_eq!(sink.len, 0, "everything parked came back");
    }

    const VARIANTS: usize = 10;

    fn make(i: usize) -> Garbage {
        use crate::mixer::{EffectBox, InstrumentBox, Strip, StripKind};
        let swap_target = crate::mixer::StripRef::Master;
        match i % VARIANTS {
            0 => Garbage::Routing(Retire::new(Box::default())),
            1 => Garbage::Score(Retire::new(Arc::new(Score {
                tracks: Vec::new(),
                tempo: Vec::new(),
                loop_region: None,
                song_end: 0,
                version: i as u64,
            }))),
            2 => Garbage::StripSwap(Retire::new(Box::new(StripSwap {
                target: swap_target,
                strip: None,
            }))),
            3 => Garbage::Strip(Retire::new(Strip::new(StripKind::Track, 48_000.0))),
            4 => Garbage::InsertSwap(Retire::new(Box::new(InsertSwap {
                strip: swap_target,
                slot: 0,
                kind: project::model::EffectKind::Eq,
                bypass: false,
                params: [0.0; 16],
                effect: None,
            }))),
            5 => Garbage::Effect(Retire::new(EffectBox(crate::effects::create(
                project::model::EffectKind::Eq,
                48_000.0,
            )))),
            6 => Garbage::InstrumentSwap(Retire::new(Box::new(InstrumentSwap {
                track: 0,
                patch: None,
                instrument: None,
            }))),
            7 => Garbage::Instrument(Retire::new(InstrumentBox(Box::new(
                crate::synth::SynthInstrument::new(48_000.0, SynthPatch::sine()),
            )))),
            8 => Garbage::PadPatch(Retire::new(Box::new(PadPatchSwap {
                track: 0,
                pad: 0,
                patch: SynthPatch::sine(),
            }))),
            _ => item(i as u8),
        }
    }

    fn kind_of(g: &Garbage) -> usize {
        match g {
            Garbage::Routing(_) => 0,
            Garbage::Score(_) => 1,
            Garbage::StripSwap(_) => 2,
            Garbage::Strip(_) => 3,
            Garbage::InsertSwap(_) => 4,
            Garbage::Effect(_) => 5,
            Garbage::InstrumentSwap(_) => 6,
            Garbage::Instrument(_) => 7,
            Garbage::PadPatch(_) => 8,
            Garbage::Patch(_) => 9,
        }
    }

    #[test]
    fn mixed_variants_round_trip_through_the_pending_ring_in_order() {
        let (mut sink, mut rx, shared) = setup();
        let total = CAP + 14;
        for i in 0..total {
            sink.retire(make(i), &shared);
        }
        let mut kinds = Vec::new();
        for _ in 0..(GARBAGE_PENDING + 2) {
            sink.retry_pending();
            while let Ok(g) = rx.pop() {
                kinds.push(kind_of(&g));
            }
        }
        let expected: Vec<usize> = (0..total).map(|i| i % VARIANTS).collect();
        assert_eq!((kinds, shared.leaked_garbage()), (expected, 0));
    }

    #[test]
    fn parked_values_return_in_order_exactly_once() {
        let (mut sink, mut rx, shared) = setup();
        for seq in 0..10 {
            sink.retire(item(seq), &shared);
        }
        // The queue holds 0..4 and 4..10 are parked. Retrying while the queue
        // is still full must not lose or move anything.
        sink.retry_pending();
        sink.retry_pending();
        let mut got = Vec::new();
        for _ in 0..2 {
            let Ok(Garbage::Patch(r)) = rx.pop() else {
                panic!("queue holds values");
            };
            got.push(r.0.track);
        }
        // There is room in the queue now, but a new value still queues behind
        // the parked ones.
        sink.retire(item(10), &shared);
        drain(&mut sink, &mut rx, &mut got);
        assert_eq!(got, (0..=10).collect::<Vec<u8>>());
        assert_eq!(shared.leaked_garbage(), 0);
    }

    #[test]
    fn the_pending_ring_wraps_and_overflow_is_leaked_and_counted() {
        let (mut sink, mut rx, shared) = setup();
        // Fill the queue (0..4) and the ring (4..20).
        for seq in 0..(CAP + GARBAGE_PENDING) as u8 {
            sink.retire(item(seq), &shared);
        }
        assert_eq!(sink.len, GARBAGE_PENDING);
        let mut got = Vec::new();
        for _ in 0..2 {
            let Ok(Garbage::Patch(r)) = rx.pop() else {
                panic!("queue holds values");
            };
            got.push(r.0.track);
        }
        // Two slots free up in the ring, so its head is no longer 0.
        sink.retry_pending();
        assert_eq!((sink.head, sink.len), (2, GARBAGE_PENDING - 2));
        // Refill it so the tail wraps past the end, then overflow by one.
        sink.retire(item(20), &shared);
        sink.retire(item(21), &shared);
        assert_eq!(sink.len, GARBAGE_PENDING);
        assert_eq!(shared.leaked_garbage(), 0);
        sink.retire(item(22), &shared);
        assert_eq!(shared.leaked_garbage(), 1);
        drain(&mut sink, &mut rx, &mut got);
        // 0..=21 come back in order, and 22 was leaked.
        assert_eq!(got, (0..=21).collect::<Vec<u8>>());
    }
}
