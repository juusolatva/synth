//! The `Outbox` (PLAN.md 2.2, 10): every command to the engine goes through it.
//!
//! * A command that cannot be pushed stays queued, in order.
//! * `SetParam` coalesces per id in place: a newer value replaces the queued
//!   older one of the same id and keeps its position.
//! * A new `SetScore` removes the older unsent one and is appended at the
//!   tail. If the older one sits inside a batch that has not been sent, the
//!   batch keeps its place and its `SetScore` is replaced by the newer score
//!   instead (a batch is never broken), and nothing is appended. A score
//!   queued at or before a transport command (a seek converts ticks with the
//!   score installed before it) is never moved or replaced. `SetRouting`
//!   follows the same rule (without the transport exception).
//! * Coalescing barrier: a `SetParam` never replaces an older one with the
//!   same id if a structural command (see `is_structural`) lies after the
//!   older one, because positional ids may then point at something else.
//! * A batch (`BatchBegin` .. `BatchEnd`) is pushed only when the engine queue
//!   has room for all of it, so the engine never sees half of one.
//! * Nothing structural or discrete is ever dropped, so no resync protocol is
//!   needed. Without audio, [`Outbox::discard`] empties the queue.

#[cfg(test)]
mod recorder;
#[cfg(test)]
mod tests;

use std::collections::VecDeque;

use engine::{Command, EngineHandle, TransportCmd};
use project::ids::ParamId;

#[cfg(test)]
pub(crate) use recorder::{MirrorEngine, Recorder};

/// Where an [`Outbox`] sends commands: the engine's queue, or a recorder in tests.
pub trait CommandSink {
    /// Places that are free right now.
    fn free_slots(&self) -> usize;
    /// The most commands the queue can hold at once.
    fn capacity(&self) -> usize;
    /// Pushes one command; hands it back if there is no room.
    fn try_push(&mut self, cmd: Command) -> Result<(), Command>;
    /// Pushes all of `cmds` so that the consumer sees all of them or none, or
    /// hands them back if they do not all fit.
    fn try_push_batch(&mut self, cmds: Vec<Command>) -> Result<(), Vec<Command>>;
}

impl CommandSink for EngineHandle {
    fn free_slots(&self) -> usize {
        EngineHandle::free_slots(self)
    }

    fn capacity(&self) -> usize {
        engine::COMMAND_QUEUE_CAPACITY
    }

    fn try_push(&mut self, cmd: Command) -> Result<(), Command> {
        self.send(cmd)
    }

    fn try_push_batch(&mut self, cmds: Vec<Command>) -> Result<(), Vec<Command>> {
        self.send_batch(cmds)
    }
}

/// Commands waiting for the engine queue, in order. Batch brackets are kept
/// in the same list.
#[derive(Debug, Default)]
pub struct Outbox {
    queue: VecDeque<Command>,
}

impl Outbox {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Commands not yet sent (batch brackets included).
    #[must_use]
    pub fn len(&self) -> usize {
        self.queue.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    /// Queues one command, applying the coalescing rules.
    pub fn push(&mut self, cmd: Command) {
        if let Some(cmd) = self.absorb(cmd) {
            self.queue.push_back(cmd);
        }
    }

    /// Queues commands that must reach the engine in one block. One command
    /// is queued as itself, several are wrapped in `BatchBegin`/`BatchEnd`.
    pub fn push_batch(&mut self, cmds: Vec<Command>) {
        let mut kept: Vec<Command> = Vec::with_capacity(cmds.len());
        for cmd in cmds {
            // The same rules apply between the commands of one batch.
            let Some(cmd) = merge_into_kept(&mut kept, cmd) else {
                continue;
            };
            if self.may_absorb_into_queue(&kept, &cmd) {
                kept.extend(self.absorb(cmd));
            } else {
                kept.push(cmd);
            }
        }
        match kept.len() {
            0 => {}
            1 => self.queue.extend(kept),
            _ => {
                self.queue.push_back(Command::BatchBegin);
                self.queue.extend(kept.drain(..));
                self.queue.push_back(Command::BatchEnd);
            }
        }
    }

    /// A `SetParam` must not merge into an older queued one when a structural
    /// command already sits in the batch ahead of it (the barrier rule).
    fn may_absorb_into_queue(&self, kept: &[Command], cmd: &Command) -> bool {
        !(matches!(cmd, Command::SetParam { .. }) && kept.iter().any(is_structural))
    }

    /// Applies the coalescing rules for `cmd`. Returns the command if it must
    /// be appended, `None` if it was merged into a queued one.
    fn absorb(&mut self, cmd: Command) -> Option<Command> {
        match &cmd {
            Command::SetParam { id, value } => {
                let (value, id) = (*value, *id);
                let slice: &[Command] = self.queue.make_contiguous();
                if let Some(i) = find_mergeable_set_param(slice, id)
                    && let Some(Command::SetParam { value: old, .. }) = self.queue.get_mut(i)
                {
                    *old = value;
                    return None;
                }
                Some(cmd)
            }
            Command::SetScore(_) => {
                // A queued transport command converts ticks to frames with the
                // score installed before it, so scores at or before the last
                // one stay.
                let first = self
                    .queue
                    .iter()
                    .rposition(|c| matches!(c, Command::Transport(_)))
                    .map_or(0, |i| i + 1);
                self.absorb_replaceable(cmd, first, |c| matches!(c, Command::SetScore(_)))
            }
            Command::SetRouting(_) => {
                self.absorb_replaceable(cmd, 0, |c| matches!(c, Command::SetRouting(_)))
            }
            _ => Some(cmd),
        }
    }

    /// Replaces the older unsent command of the same kind (`is_kind`), looking
    /// only at queue positions from `first` on. Outside a batch the older one
    /// is removed and `cmd` is appended at the tail; inside an unsent batch
    /// the batch keeps its place and the last such command is replaced by
    /// `cmd` (moved in, nothing is appended; a batch is never broken).
    fn absorb_replaceable(
        &mut self,
        cmd: Command,
        first: usize,
        is_kind: fn(&Command) -> bool,
    ) -> Option<Command> {
        let mut depth = 0usize;
        let mut in_batch = None;
        let mut keep = Vec::with_capacity(self.queue.len());
        for (i, old) in self.queue.iter().enumerate() {
            depth = batch_depth(old, depth);
            let coalesce = i >= first && is_kind(old);
            if coalesce && depth > 0 {
                in_batch = Some(i);
            }
            keep.push(!(coalesce && depth == 0));
        }
        if keep.iter().any(|k| !k) {
            let mut flags = keep.iter().copied();
            // Index of the in-batch slot after the removals.
            let target = in_batch.map(|i| keep[..i].iter().filter(|k| **k).count());
            self.queue.retain(|_| flags.next().unwrap_or(true));
            return self.place_in_batch(cmd, target);
        }
        self.place_in_batch(cmd, in_batch)
    }

    /// Moves `cmd` into queue slot `at`, or hands it back if there is none.
    fn place_in_batch(&mut self, cmd: Command, at: Option<usize>) -> Option<Command> {
        match at.and_then(|i| self.queue.get_mut(i)) {
            Some(slot) => {
                *slot = cmd;
                None
            }
            None => Some(cmd),
        }
    }

    /// The target of the newest queued `Seek`, if any.
    pub fn last_seek(&self) -> Option<project::timing::Tick> {
        self.queue.iter().rev().find_map(|c| match c {
            Command::Transport(TransportCmd::Seek(tick)) => Some(*tick),
            _ => None,
        })
    }

    /// Sends as much as fits, in order. A batch goes only if all of it fits.
    /// Returns the number of commands sent.
    pub fn flush(&mut self, sink: &mut impl CommandSink) -> usize {
        let mut sent = 0;
        while let Some(need) = self.front_len() {
            if need > 1 && need > sink.capacity() {
                // Can never fit: send it without the brackets rather than
                // block everything behind it for ever.
                unwrap_front_batch(&mut self.queue);
                continue;
            }
            if sink.free_slots() < need || !self.send_front(sink, need) {
                break;
            }
            sent += need;
        }
        sent
    }

    /// How many commands the front item spans: a whole batch, or one command.
    fn front_len(&self) -> Option<usize> {
        let front = self.queue.front()?;
        let end = matches!(front, Command::BatchBegin)
            .then(|| {
                self.queue
                    .iter()
                    .position(|c| matches!(c, Command::BatchEnd))
            })
            .flatten();
        Some(end.map_or(1, |end| end + 1))
    }

    /// Pushes the first `need` commands (one publication for a batch, so the
    /// engine can never run between its commands). On refusal they go back
    /// to the front in order and this returns `false`.
    fn send_front(&mut self, sink: &mut impl CommandSink, need: usize) -> bool {
        if need == 1 {
            let Some(cmd) = self.queue.pop_front() else {
                return false;
            };
            return sink
                .try_push(cmd)
                .map_err(|cmd| self.queue.push_front(cmd))
                .is_ok();
        }
        let cmds: Vec<Command> = self.queue.drain(..need).collect();
        sink.try_push_batch(cmds)
            .map_err(|cmds| {
                for cmd in cmds.into_iter().rev() {
                    self.queue.push_front(cmd);
                }
            })
            .is_ok()
    }

    /// Drops everything (used when there is no engine to send to).
    pub fn discard(&mut self) {
        self.queue.clear();
    }
}

/// Whether `b` supersedes `a`: the same parameter, or both scores or both
/// routing tables.
fn same_slot(a: &Command, b: &Command) -> bool {
    match (a, b) {
        (Command::SetParam { id: x, .. }, Command::SetParam { id: y, .. }) => x == y,
        (Command::SetScore(_), Command::SetScore(_)) => true,
        (Command::SetRouting(_), Command::SetRouting(_)) => true,
        _ => false,
    }
}

/// Commands a later `SetParam` must not be merged across. Structural mixer
/// commands change what a positional id points at (insert params are
/// addressed by position and strips by slot; extend this when new ones are
/// added). `SetPatch` replaces a whole synth patch, so a knob value merged
/// into a `SetParam` queued before it would be overwritten by the older
/// patch. `SetPadPatch` does the same for one drum pad. A `SetParam` holds an
/// automated parameter until `FollowLanes`, so a later one must stay behind it.
/// Starting, seeking and stopping end that hold too.
fn is_structural(cmd: &Command) -> bool {
    matches!(
        cmd,
        Command::SetRouting(_)
            | Command::SetPatch(_)
            | Command::SetPadPatch(_)
            | Command::InsertEffect(_)
            | Command::RemoveInsert { .. }
            | Command::MoveInsert { .. }
            | Command::AddStrip(_)
            | Command::RemoveStrip(_)
            | Command::SetInstrument(_)
            | Command::FollowLanes
            | Command::Transport(
                TransportCmd::Play
                    | TransportCmd::PlayAfter(_)
                    | TransportCmd::Seek(_)
                    | TransportCmd::Stop
            )
    )
}

/// The newest `SetParam` with this id that a new one may replace: scans from
/// the back and stops at the first structural command.
fn find_mergeable_set_param(cmds: &[Command], id: ParamId) -> Option<usize> {
    for (i, c) in cmds.iter().enumerate().rev() {
        match c {
            Command::SetParam { id: other, .. } if *other == id => return Some(i),
            c if is_structural(c) => return None,
            _ => {}
        }
    }
    None
}

/// Merges `cmd` into the commands of the batch being built. Returns it back
/// when there is nothing to merge into.
fn merge_into_kept(kept: &mut [Command], cmd: Command) -> Option<Command> {
    let at = match &cmd {
        Command::SetParam { id, .. } => find_mergeable_set_param(kept, *id),
        _ => kept.iter().position(|k| same_slot(k, &cmd)),
    };
    match at.and_then(|i| kept.get_mut(i)) {
        Some(prev) => {
            *prev = cmd;
            None
        }
        None => Some(cmd),
    }
}

/// The batch nesting depth after `cmd`, given the depth before it.
fn batch_depth(cmd: &Command, depth: usize) -> usize {
    match cmd {
        Command::BatchBegin => depth + 1,
        Command::BatchEnd => depth.saturating_sub(1),
        _ => depth,
    }
}

/// Removes the brackets of the batch at the front of the queue.
fn unwrap_front_batch(queue: &mut VecDeque<Command>) {
    if matches!(queue.front(), Some(Command::BatchBegin)) {
        queue.pop_front();
        if let Some(end) = queue.iter().position(|c| matches!(c, Command::BatchEnd)) {
            queue.remove(end);
        }
    }
}
