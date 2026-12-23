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

use std::collections::VecDeque;

use engine::{Command, EngineHandle};
use project::ids::ParamId;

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
            Command::Transport(engine::TransportCmd::Seek(tick)) => Some(*tick),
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
/// patch. `SetPadPatch` does the same for one drum pad.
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

/// A real engine fed by a [`Recorder`] next to the record (the mirror test).
#[cfg(test)]
pub(crate) struct MirrorEngine {
    pub engine: engine::Engine,
    pub handle: EngineHandle,
}

#[cfg(test)]
impl std::fmt::Debug for MirrorEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MirrorEngine").finish_non_exhaustive()
    }
}

/// A sink that records what it is sent, with a settable capacity (tests).
/// With a mirror, commands also reach a real engine, and its queue limits
/// what the sink accepts.
#[cfg(test)]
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

#[cfg(test)]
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
}

#[cfg(test)]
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
        if self.room == 0 {
            return Err(cmd);
        }
        match &mut self.mirror {
            Some(m) => m.handle.send(cmd)?,
            None => self.sent.push(cmd),
        }
        self.room = self.room.saturating_sub(1);
        Ok(())
    }

    fn try_push_batch(&mut self, cmds: Vec<Command>) -> Result<(), Vec<Command>> {
        if self.room < cmds.len() {
            return Err(cmds);
        }
        let n = cmds.len();
        match &mut self.mirror {
            Some(m) => m.handle.send_batch(cmds)?,
            None => self.sent.extend(cmds),
        }
        self.room = self.room.saturating_sub(n);
        self.batches += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use engine::TransportCmd;
    use project::compile::Score;
    use project::ids::ParamId;

    use super::*;

    fn score(version: u64) -> Command {
        Command::SetScore(Arc::new(Score {
            tracks: Vec::new(),
            tempo: Vec::new(),
            loop_region: None,
            song_end: 0,
            version,
        }))
    }

    fn version(cmd: &Command) -> u64 {
        match cmd {
            Command::SetScore(s) => s.version,
            other => panic!("not a score: {other:?}"),
        }
    }

    fn param(id: u32, value: f32) -> Command {
        Command::SetParam {
            id: ParamId(id),
            value,
        }
    }

    /// An outbox with `cmds` pushed one by one.
    fn outbox_of(cmds: Vec<Command>) -> Outbox {
        let mut ob = Outbox::new();
        for cmd in cmds {
            ob.push(cmd);
        }
        ob
    }

    /// Everything the outbox sends into an unlimited sink.
    fn flushed(mut ob: Outbox) -> Vec<Command> {
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        sink.sent
    }

    fn play() -> Command {
        Command::Transport(TransportCmd::Play)
    }

    fn limited(room: usize) -> Recorder {
        Recorder {
            sent: Vec::new(),
            room,
            cap: 4096,
            batches: 0,
            mirror: None,
        }
    }

    #[test]
    fn commands_keep_their_order() {
        let mut ob = Outbox::new();
        let mut sink = Recorder::unlimited();
        ob.push(Command::Panic);
        ob.push(play());
        ob.push(Command::NoteOff { track: 0, pitch: 1 });
        assert_eq!(ob.flush(&mut sink), 3);
        assert_eq!(
            sink.sent,
            [
                Command::Panic,
                play(),
                Command::NoteOff { track: 0, pitch: 1 }
            ]
        );
        assert!(ob.is_empty());
    }

    #[test]
    fn a_failed_push_stays_queued_in_order() {
        let mut ob = Outbox::new();
        for p in 0..5 {
            ob.push(Command::NoteOff { track: 0, pitch: p });
        }
        let mut sink = limited(2);
        assert_eq!(ob.flush(&mut sink), 2);
        assert_eq!(ob.len(), 3);
        sink.room = 10;
        ob.flush(&mut sink);
        let pitches: Vec<_> = sink
            .sent
            .iter()
            .map(|c| match c {
                Command::NoteOff { pitch, .. } => *pitch,
                _ => unreachable!(),
            })
            .collect();
        assert_eq!(pitches, [0, 1, 2, 3, 4]);
    }

    #[test]
    fn a_refused_push_is_put_back_at_the_front() {
        // free_slots claims room but try_push refuses (a racing producer).
        struct Liar(Vec<Command>);
        impl CommandSink for Liar {
            fn free_slots(&self) -> usize {
                10
            }
            fn capacity(&self) -> usize {
                10
            }
            fn try_push(&mut self, cmd: Command) -> Result<(), Command> {
                if self.0.is_empty() {
                    self.0.push(cmd);
                    Ok(())
                } else {
                    Err(cmd)
                }
            }
            fn try_push_batch(&mut self, cmds: Vec<Command>) -> Result<(), Vec<Command>> {
                Err(cmds)
            }
        }
        let mut ob = Outbox::new();
        ob.push(Command::Panic);
        ob.push(play());
        ob.push(Command::Panic);
        let mut sink = Liar(Vec::new());
        assert_eq!(ob.flush(&mut sink), 1);
        assert_eq!(ob.len(), 2);
        assert_eq!(ob.queue.front(), Some(&play()));
    }

    #[test]
    fn set_param_coalesces_per_id_in_place() {
        let mut ob = Outbox::new();
        ob.push(param(1, 1.0));
        ob.push(play());
        ob.push(param(2, 5.0));
        ob.push(param(1, 2.0));
        ob.push(param(1, 3.0));
        assert_eq!(ob.len(), 3);
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(sink.sent, [param(1, 3.0), play(), param(2, 5.0)]);
    }

    #[test]
    fn set_param_coalesces_into_a_queued_batch_too() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![param(1, 1.0), play()]);
        ob.push(param(1, 9.0));
        assert_eq!(
            flushed(ob),
            [
                Command::BatchBegin,
                param(1, 9.0),
                play(),
                Command::BatchEnd
            ]
        );
    }

    #[test]
    fn a_new_score_replaces_the_old_one_at_the_tail() {
        let sent = flushed(outbox_of(vec![score(1), Command::Panic, score(2)]));
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0], Command::Panic);
        assert_eq!(version(&sent[1]), 2);
    }

    #[test]
    fn a_score_inside_a_queued_batch_is_replaced_there() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![score(1), param(1, 1.0)]);
        ob.push(Command::Panic);
        ob.push(score(2));
        assert_eq!(ob.len(), 5, "no new score is appended");
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(
            sink.sent,
            [
                Command::BatchBegin,
                score(2),
                param(1, 1.0),
                Command::BatchEnd,
                Command::Panic
            ]
        );
    }

    fn seek(tick: i64) -> Command {
        Command::Transport(engine::TransportCmd::Seek(tick))
    }

    /// A seek converts its tick with the score installed before it, so that
    /// score must stay ahead of it (a tempo change queued before `P`).
    #[test]
    fn a_score_queued_before_a_seek_stays_ahead_of_it() {
        let mut ob = Outbox::new();
        ob.push(score(1));
        ob.push_batch(vec![seek(960), play()]);
        ob.push(score(2));
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        let versions: Vec<Option<u64>> = sink
            .sent
            .iter()
            .map(|c| matches!(c, Command::SetScore(_)).then(|| version(c)))
            .collect();
        assert_eq!(
            versions,
            [Some(1), None, None, None, None, Some(2)],
            "{:?}",
            sink.sent
        );
        assert_eq!(sink.sent[2], seek(960));
    }

    #[test]
    fn a_score_inside_a_batch_before_a_seek_is_not_replaced() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![score(1), param(1, 1.0)]);
        ob.push(seek(0));
        ob.push(score(2));
        assert_eq!(
            ob.len(),
            6,
            "the batched score stays and the new one is appended"
        );
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(version(&sink.sent[1]), 1);
        assert_eq!(version(&sink.sent[5]), 2);
    }

    #[test]
    fn scores_after_the_last_seek_still_coalesce() {
        let mut ob = Outbox::new();
        ob.push(score(1));
        ob.push(seek(0));
        ob.push(score(2));
        ob.push(score(3));
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(sink.sent, [score(1), seek(0), score(3)]);
    }

    #[test]
    fn a_batch_with_a_score_replaces_older_scores() {
        let mut ob = outbox_of(vec![score(1)]);
        ob.push_batch(vec![play(), score(2)]);
        let sent = flushed(ob);
        assert_eq!(sent.len(), 4);
        assert_eq!(sent[0], Command::BatchBegin);
        assert_eq!(version(&sent[2]), 2);
    }

    #[test]
    fn a_batch_that_loses_all_but_one_command_is_not_wrapped() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![param(1, 1.0), param(1, 2.0)]);
        assert_eq!(ob.len(), 1);
        ob.push_batch(vec![]);
        assert_eq!(ob.len(), 1);
        ob.push_batch(vec![play()]);
        assert_eq!(ob.len(), 2);
        assert!(ob.queue.iter().all(|c| !matches!(c, Command::BatchBegin)));
    }

    #[test]
    fn a_batch_waits_until_the_whole_batch_fits() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![play(), Command::Panic, param(3, 1.0)]); // 5 with brackets
        ob.push(Command::Panic);
        let mut sink = limited(4);
        let first = ob.flush(&mut sink);
        let sent_after_first = sink.sent.len();
        sink.room = 5;
        let second = ob.flush(&mut sink);
        sink.room = 1;
        let third = ob.flush(&mut sink);
        assert_eq!(
            (first, sent_after_first, second, third),
            (0, 0, 5, 1),
            "4 free places for 5 needed; then the batch goes and the single command waits"
        );
        assert_eq!(
            sink.sent,
            [
                Command::BatchBegin,
                play(),
                Command::Panic,
                param(3, 1.0),
                Command::BatchEnd,
                Command::Panic
            ]
        );
    }

    #[test]
    fn commands_before_a_waiting_batch_still_go() {
        let mut ob = Outbox::new();
        ob.push(Command::Panic);
        ob.push_batch(vec![play(), play()]);
        let mut sink = limited(2);
        assert_eq!(ob.flush(&mut sink), 1);
        assert_eq!(ob.len(), 4);
    }

    #[test]
    fn a_batch_is_published_in_one_piece() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![play(), Command::Panic]);
        ob.push(Command::Panic);
        let mut sink = Recorder::unlimited();
        assert_eq!(ob.flush(&mut sink), 5);
        assert_eq!(
            sink.batches, 1,
            "brackets and contents go in one publication"
        );
        assert_eq!(sink.sent.len(), 5);
    }

    #[test]
    fn a_refused_batch_goes_back_whole_and_in_order() {
        struct Refuser;
        impl CommandSink for Refuser {
            fn free_slots(&self) -> usize {
                10
            }
            fn capacity(&self) -> usize {
                10
            }
            fn try_push(&mut self, cmd: Command) -> Result<(), Command> {
                Err(cmd)
            }
            fn try_push_batch(&mut self, cmds: Vec<Command>) -> Result<(), Vec<Command>> {
                Err(cmds)
            }
        }
        let mut ob = Outbox::new();
        ob.push_batch(vec![play(), Command::Panic]);
        ob.push(param(1, 1.0));
        assert_eq!(ob.flush(&mut Refuser), 0);
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(
            sink.sent,
            [
                Command::BatchBegin,
                play(),
                Command::Panic,
                Command::BatchEnd,
                param(1, 1.0)
            ]
        );
    }

    #[test]
    fn a_score_after_a_finished_batch_moves_to_the_tail() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![Command::Panic, play()]);
        ob.push(score(1));
        ob.push(Command::NoteOff { track: 0, pitch: 1 });
        ob.push(score(2));
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(
            sink.sent,
            [
                Command::BatchBegin,
                Command::Panic,
                play(),
                Command::BatchEnd,
                Command::NoteOff { track: 0, pitch: 1 },
                score(2)
            ]
        );
    }

    #[test]
    fn coalescing_applies_between_the_commands_of_one_batch() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![param(1, 0.1), param(1, 0.9), play()]);
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(
            sink.sent,
            [
                Command::BatchBegin,
                param(1, 0.9),
                play(),
                Command::BatchEnd
            ]
        );

        let mut ob = Outbox::new();
        ob.push_batch(vec![score(1), score(2)]);
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(sink.sent.len(), 1, "no brackets around one command");
        assert_eq!(version(&sink.sent[0]), 2);

        let mut ob = Outbox::new();
        ob.push_batch(vec![param(1, 0.1), param(2, 0.2)]);
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(
            sink.sent,
            [
                Command::BatchBegin,
                param(1, 0.1),
                param(2, 0.2),
                Command::BatchEnd
            ]
        );
    }

    #[test]
    fn a_batch_of_exactly_the_queue_capacity_keeps_its_brackets() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![play(), Command::Panic]); // 4 with brackets
        let mut sink = Recorder {
            sent: Vec::new(),
            room: 4,
            cap: 4,
            batches: 0,
            mirror: None,
        };
        assert_eq!(ob.flush(&mut sink), 4);
        assert_eq!(sink.sent.first(), Some(&Command::BatchBegin));
        assert_eq!(sink.sent.last(), Some(&Command::BatchEnd));

        let mut ob = Outbox::new();
        ob.push_batch(vec![play(), Command::Panic, play()]); // 5 > 4
        let mut sink = Recorder {
            sent: Vec::new(),
            room: 4,
            cap: 4,
            batches: 0,
            mirror: None,
        };
        assert_eq!(ob.flush(&mut sink), 3);
        assert_eq!(sink.sent, [play(), Command::Panic, play()]);
    }

    #[test]
    fn a_batch_larger_than_the_queue_is_sent_unbracketed() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![play(), Command::Panic, play()]);
        let mut sink = Recorder {
            sent: Vec::new(),
            room: 2,
            cap: 2,
            batches: 0,
            mirror: None,
        };
        assert_eq!(ob.flush(&mut sink), 2);
        sink.room = 2;
        assert_eq!(ob.flush(&mut sink), 1);
        assert_eq!(sink.sent, [play(), Command::Panic, play()]);
    }

    #[test]
    fn a_full_real_queue_keeps_everything() {
        let (_engine, mut handle) = engine::Engine::new(engine::EngineConfig {
            sample_rate: 48_000,
        });
        let total = engine::COMMAND_QUEUE_CAPACITY;
        let mut ob = Outbox::new();
        for _ in 0..total + 10 {
            ob.push(Command::Panic);
        }
        ob.push_batch(vec![play(), play()]);
        let flushed = ob.flush(&mut handle);
        assert_eq!(
            (
                flushed,
                ob.len(),
                handle.queued(),
                handle.shared.dropped_commands()
            ),
            (total, 10 + 4, total, 0),
            "(flushed, left queued, in the engine queue, dropped): \
             a full queue is never probed with a failing push"
        );
    }

    fn routing() -> Command {
        Command::SetRouting(Box::default())
    }

    fn marked_routing(mark: u8) -> Command {
        Command::SetRouting(Box::new(project::routing::RoutingTable {
            order_len: mark,
            ..Default::default()
        }))
    }

    fn mark(cmd: &Command) -> u8 {
        match cmd {
            Command::SetRouting(t) => t.order_len,
            other => panic!("not a routing table: {other:?}"),
        }
    }

    #[test]
    fn set_param_does_not_merge_across_a_structural_command() {
        let mut ob = Outbox::new();
        ob.push(param(1, 1.0));
        ob.push(routing());
        ob.push(param(1, 2.0));
        ob.push(param(1, 3.0)); // merges with the newer one only
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(sink.sent, [param(1, 1.0), routing(), param(1, 3.0)]);
    }

    #[test]
    fn every_structural_mixer_command_is_a_barrier() {
        use engine::mixer::{InsertSwap, InstrumentSwap, StripRef, StripSwap};
        let strip = StripRef::Track(0);
        let barriers = [
            Command::AddStrip(Box::new(StripSwap {
                target: strip,
                strip: None,
            })),
            Command::RemoveStrip(strip),
            Command::InsertEffect(Box::new(InsertSwap {
                strip,
                slot: 0,
                kind: project::model::EffectKind::Eq,
                bypass: false,
                params: [0.0; 16],
                effect: None,
            })),
            Command::RemoveInsert { strip, slot: 0 },
            Command::MoveInsert {
                strip,
                from: 0,
                to: 1,
            },
            Command::SetInstrument(Box::new(InstrumentSwap {
                track: 0,
                patch: None,
                instrument: None,
            })),
            Command::SetPadPatch(Box::new(engine::PadPatchSwap {
                track: 0,
                pad: 0,
                patch: engine::synth::SynthPatch::sine(),
            })),
        ];
        for barrier in barriers {
            let mut ob = Outbox::new();
            ob.push(param(1, 1.0));
            ob.push(barrier);
            ob.push(param(1, 2.0));
            assert_eq!(ob.len(), 3, "{:?}", ob.queue[1]);
        }
    }

    #[test]
    fn set_param_does_not_merge_across_a_structural_command_in_a_queued_batch() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![param(1, 1.0), routing()]);
        ob.push(param(1, 2.0));
        let mut sink = limited(0); // blocked: everything stays queued
        assert_eq!(ob.flush(&mut sink), 0);
        assert_eq!(ob.len(), 5);
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(
            sink.sent,
            [
                Command::BatchBegin,
                param(1, 1.0),
                routing(),
                Command::BatchEnd,
                param(1, 2.0)
            ]
        );
    }

    #[test]
    fn set_param_does_not_merge_across_a_structural_command_inside_one_batch() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![param(1, 1.0), routing(), param(1, 2.0), param(1, 3.0)]);
        assert_eq!(
            flushed(ob),
            [
                Command::BatchBegin,
                param(1, 1.0),
                routing(),
                param(1, 3.0),
                Command::BatchEnd
            ]
        );
    }

    #[test]
    fn a_batch_with_a_structural_command_does_not_merge_into_older_queued_params() {
        let mut ob = Outbox::new();
        ob.push(param(1, 1.0));
        ob.push_batch(vec![routing(), param(1, 2.0)]);
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(
            sink.sent,
            [
                param(1, 1.0),
                Command::BatchBegin,
                routing(),
                param(1, 2.0),
                Command::BatchEnd
            ]
        );
    }

    #[test]
    fn set_param_still_merges_when_the_structural_command_is_older() {
        let mut ob = Outbox::new();
        ob.push(routing());
        ob.push(param(1, 1.0));
        ob.push(param(1, 2.0));
        assert_eq!(ob.len(), 2);
    }

    #[test]
    fn a_new_routing_table_replaces_the_old_one_at_the_tail() {
        let sent = flushed(outbox_of(vec![
            marked_routing(1),
            Command::Panic,
            marked_routing(2),
        ]));
        assert_eq!(sent.len(), 2);
        assert_eq!((&sent[0], mark(&sent[1])), (&Command::Panic, 2));
    }

    #[test]
    fn a_routing_table_inside_a_queued_batch_is_replaced_there() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![marked_routing(1), play()]);
        ob.push(Command::Panic);
        ob.push(marked_routing(2));
        assert_eq!(ob.len(), 5, "no new table is appended");
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(mark(&sink.sent[1]), 2);
        assert_eq!(sink.sent[4], Command::Panic);
    }

    #[test]
    fn routing_tables_in_one_batch_collapse_to_the_last() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![marked_routing(1), play(), marked_routing(2)]);
        let sent = flushed(ob);
        assert_eq!(sent.len(), 4);
        assert_eq!(mark(&sent[1]), 2);
    }

    #[test]
    fn a_routing_table_ignores_the_transport_exception_of_scores() {
        let sent = flushed(outbox_of(vec![
            marked_routing(1),
            seek(0),
            marked_routing(2),
        ]));
        assert_eq!(sent.len(), 2);
        assert_eq!(mark(&sent[1]), 2);
    }

    #[test]
    fn absorbing_a_score_does_not_clone_the_command() {
        // The replaced batch score is moved in: the new Arc is not shared.
        let mut ob = Outbox::new();
        ob.push_batch(vec![score(1), param(1, 1.0)]);
        let new = Arc::new(Score {
            tracks: Vec::new(),
            tempo: Vec::new(),
            loop_region: None,
            song_end: 0,
            version: 2,
        });
        ob.push(Command::SetScore(Arc::clone(&new)));
        assert_eq!(Arc::strong_count(&new), 2, "one here, one in the queue");
    }

    #[test]
    fn discard_empties_the_queue() {
        let mut ob = Outbox::new();
        ob.push(play());
        ob.push_batch(vec![play(), play()]);
        ob.discard();
        assert!(ob.is_empty());
    }
}
