//! Live notes: a second UI-to-engine queue, for notes that are played by hand
//! and must not wait behind commands.

use rtrb::{Consumer, Producer, PushError, RingBuffer};

/// Capacity of the live-note queue.
pub const LIVE_QUEUE_CAPACITY: usize = 1024;

/// Most live notes applied per block; the rest wait for the next one.
pub const MAX_LIVE_PER_BLOCK: usize = 256;

/// A key going down or up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveNote {
    /// Track slot.
    pub track: u8,
    /// Clamped to 127.
    pub pitch: u8,
    /// 0 releases the key.
    pub vel: u8,
}

/// The sending end of the live-note queue, handed out once by
/// [`EngineHandle::take_live`](crate::EngineHandle::take_live).
#[derive(Debug)]
pub struct LiveProducer(Producer<LiveNote>);

impl LiveProducer {
    /// Queues a note. Returns it back if the queue is full.
    pub fn push(&mut self, note: LiveNote) -> Result<(), LiveNote> {
        self.0.push(note).map_err(|PushError::Full(note)| note)
    }
}

pub(crate) fn queue() -> (LiveProducer, Consumer<LiveNote>) {
    let (tx, rx) = RingBuffer::new(LIVE_QUEUE_CAPACITY);
    (LiveProducer(tx), rx)
}
