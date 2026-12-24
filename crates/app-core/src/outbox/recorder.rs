//! The test sink: records what an [`Outbox`](super::Outbox) sends, or feeds a
//! real engine with it.

use engine::{Command, EngineHandle};

use super::CommandSink;

/// A real engine fed by a [`Recorder`] next to the record (the mirror test).
pub(crate) struct MirrorEngine {
    pub engine: engine::Engine,
    pub handle: EngineHandle,
}

impl std::fmt::Debug for MirrorEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MirrorEngine").finish_non_exhaustive()
    }
}

/// A sink that records what it is sent, with a settable capacity (tests).
/// With a mirror, commands also reach a real engine, and its queue limits
/// what the sink accepts.
#[derive(Debug, Default)]
pub(crate) struct Recorder {
    pub mirror: Option<Box<MirrorEngine>>,
    pub sent: Vec<Command>,
    /// Commands accepted before it reports full; `usize::MAX` for no limit.
    pub room: usize,
    pub cap: usize,
    /// How many batches arrived through `try_push_batch` (one publication each).
    pub batches: usize,
}

impl Recorder {
    pub fn unlimited() -> Self {
        Self {
            sent: Vec::new(),
            room: usize::MAX,
            cap: usize::MAX,
            batches: 0,
            mirror: None,
        }
    }

    /// Unlimited, and feeding a bare 48 kHz engine.
    pub fn mirrored() -> Self {
        let config = engine::EngineConfig {
            sample_rate: 48_000,
        };
        let (engine, handle) = engine::Engine::bare(config);
        Self {
            mirror: Some(Box::new(MirrorEngine { engine, handle })),
            cap: engine::COMMAND_QUEUE_CAPACITY,
            ..Self::unlimited()
        }
    }

    /// Takes room for `n` commands, if there is that much.
    fn spend(&mut self, n: usize) -> bool {
        let fits = self.room >= n;
        if fits {
            self.room -= n;
        }
        fits
    }
}

impl CommandSink for Recorder {
    fn free_slots(&self) -> usize {
        self.mirror
            .as_ref()
            .map_or(self.room, |m| self.room.min(m.handle.free_slots()))
    }

    fn capacity(&self) -> usize {
        self.cap
    }

    fn try_push(&mut self, cmd: Command) -> Result<(), Command> {
        if !self.spend(1) {
            return Err(cmd);
        }
        if let Some(m) = &mut self.mirror {
            return m.handle.send(cmd);
        }
        self.sent.push(cmd);
        Ok(())
    }

    fn try_push_batch(&mut self, cmds: Vec<Command>) -> Result<(), Vec<Command>> {
        if !self.spend(cmds.len()) {
            return Err(cmds);
        }
        match &mut self.mirror {
            Some(m) => m.handle.send_batch(cmds)?,
            None => self.sent.extend(cmds),
        }
        self.batches += 1;
        Ok(())
    }
}
