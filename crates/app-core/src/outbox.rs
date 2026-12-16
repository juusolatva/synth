//! The `Outbox` (PLAN.md 2.2, 10): every command to the engine goes through it.
//!
//! * A command that cannot be pushed stays queued, in order.
//! * `SetParam` coalesces per id in place: a newer value replaces the queued
//!   older one of the same id and keeps its position.
//! * A new `SetScore` removes the older unsent one and is appended at the
//!   tail. If the older one sits inside a batch that has not been sent, the
//!   batch keeps its place and its `SetScore` is replaced by the newer score
//!   instead (a batch is never broken), and nothing is appended.
//! * A batch (`BatchBegin` .. `BatchEnd`) is pushed only when the engine queue
//!   has room for all of it, so the engine never sees half of one.
//! * Nothing structural or discrete is ever dropped, so no resync protocol is
//!   needed. Without audio, [`Outbox::discard`] empties the queue.

use std::collections::VecDeque;

use engine::{Command, EngineHandle};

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
            match kept.iter_mut().find(|k| same_slot(k, &cmd)) {
                Some(prev) => *prev = cmd,
                None => kept.extend(self.absorb(cmd)),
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

    /// Applies the coalescing rules for `cmd`. Returns the command if it must
    /// be appended, `None` if it was merged into a queued one.
    fn absorb(&mut self, cmd: Command) -> Option<Command> {
        match &cmd {
            Command::SetParam { id, value } => {
                let slot = self
                    .queue
                    .iter_mut()
                    .find(|c| matches!(c, Command::SetParam { id: other, .. } if other == id));
                if let Some(Command::SetParam { value: old, .. }) = slot {
                    *old = *value;
                    return None;
                }
                Some(cmd)
            }
            Command::SetScore(_) => self.absorb_score(cmd),
            _ => Some(cmd),
        }
    }

    fn absorb_score(&mut self, cmd: Command) -> Option<Command> {
        let mut depth = 0usize;
        let mut replaced = false;
        let mut keep = Vec::with_capacity(self.queue.len());
        for old in &mut self.queue {
            match old {
                Command::BatchBegin => depth += 1,
                Command::BatchEnd => depth = depth.saturating_sub(1),
                Command::SetScore(_) if depth > 0 => {
                    *old = cmd.clone();
                    replaced = true;
                }
                _ => {}
            }
            keep.push(!(matches!(old, Command::SetScore(_)) && depth == 0));
        }
        if keep.iter().any(|k| !k) {
            let mut flags = keep.into_iter();
            self.queue.retain(|_| flags.next().unwrap_or(true));
        }
        (!replaced).then_some(cmd)
    }

    /// Sends as much as fits, in order. A batch goes only if all of it fits.
    /// Returns the number of commands sent.
    pub fn flush(&mut self, sink: &mut impl CommandSink) -> usize {
        let mut sent = 0;
        while let Some(front) = self.queue.front() {
            let end = if matches!(front, Command::BatchBegin) {
                self.queue
                    .iter()
                    .position(|c| matches!(c, Command::BatchEnd))
            } else {
                None
            };
            let need = end.map_or(1, |end| end + 1);
            if need > 1 && need > sink.capacity() {
                // Can never fit: send it without the brackets rather than
                // block everything behind it for ever.
                unwrap_front_batch(&mut self.queue);
                continue;
            }
            if sink.free_slots() < need {
                break;
            }
            if need == 1 {
                let Some(cmd) = self.queue.pop_front() else {
                    break;
                };
                if let Err(cmd) = sink.try_push(cmd) {
                    self.queue.push_front(cmd);
                    return sent;
                }
                sent += 1;
            } else {
                // One publication: the engine can never run between the
                // commands of a batch.
                let cmds: Vec<Command> = self.queue.drain(..need).collect();
                if let Err(cmds) = sink.try_push_batch(cmds) {
                    for cmd in cmds.into_iter().rev() {
                        self.queue.push_front(cmd);
                    }
                    return sent;
                }
                sent += need;
            }
        }
        sent
    }

    /// Drops everything (used when there is no engine to send to).
    pub fn discard(&mut self) {
        self.queue.clear();
    }
}

/// Whether `b` supersedes `a`: the same parameter, or both scores.
fn same_slot(a: &Command, b: &Command) -> bool {
    match (a, b) {
        (Command::SetParam { id: x, .. }, Command::SetParam { id: y, .. }) => x == y,
        (Command::SetScore(_), Command::SetScore(_)) => true,
        _ => false,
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

/// A sink that records what it is sent, with a settable capacity (tests).
#[cfg(test)]
#[derive(Debug, Default)]
pub(crate) struct Recorder {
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
        }
    }
}

#[cfg(test)]
impl CommandSink for Recorder {
    fn free_slots(&self) -> usize {
        self.room
    }

    fn capacity(&self) -> usize {
        self.cap
    }

    fn try_push(&mut self, cmd: Command) -> Result<(), Command> {
        if self.room == 0 {
            return Err(cmd);
        }
        self.room = self.room.saturating_sub(1);
        self.sent.push(cmd);
        Ok(())
    }

    fn try_push_batch(&mut self, cmds: Vec<Command>) -> Result<(), Vec<Command>> {
        if self.room < cmds.len() {
            return Err(cmds);
        }
        self.room = self.room.saturating_sub(cmds.len());
        self.batches += 1;
        self.sent.extend(cmds);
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

    fn play() -> Command {
        Command::Transport(TransportCmd::Play)
    }

    fn limited(room: usize) -> Recorder {
        Recorder {
            sent: Vec::new(),
            room,
            cap: 4096,
            batches: 0,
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
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(
            sink.sent,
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
        let mut ob = Outbox::new();
        ob.push(score(1));
        ob.push(play());
        ob.push(score(2));
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(sink.sent.len(), 2);
        assert_eq!(sink.sent[0], play());
        assert_eq!(version(&sink.sent[1]), 2);
    }

    #[test]
    fn a_score_inside_a_queued_batch_is_replaced_there() {
        let mut ob = Outbox::new();
        ob.push_batch(vec![score(1), play()]);
        ob.push(Command::Panic);
        ob.push(score(2));
        assert_eq!(ob.len(), 5, "no new score is appended");
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(sink.sent[0], Command::BatchBegin);
        assert_eq!(version(&sink.sent[1]), 2);
        assert_eq!(sink.sent[2], play());
        assert_eq!(sink.sent[3], Command::BatchEnd);
        assert_eq!(sink.sent[4], Command::Panic);
    }

    #[test]
    fn a_batch_with_a_score_replaces_older_scores() {
        let mut ob = Outbox::new();
        ob.push(score(1));
        ob.push_batch(vec![play(), score(2)]);
        let mut sink = Recorder::unlimited();
        ob.flush(&mut sink);
        assert_eq!(sink.sent.len(), 4);
        assert_eq!(sink.sent[0], Command::BatchBegin);
        assert_eq!(version(&sink.sent[2]), 2);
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
        assert_eq!(ob.flush(&mut sink), 0, "4 free places, 5 needed");
        assert!(sink.sent.is_empty());
        sink.room = 5;
        assert_eq!(ob.flush(&mut sink), 5, "the single command behind it waits");
        sink.room = 1;
        assert_eq!(ob.flush(&mut sink), 1);
        assert_eq!(sink.sent.len(), 6);
        assert_eq!(sink.sent[0], Command::BatchBegin);
        assert_eq!(sink.sent[4], Command::BatchEnd);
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
        assert_eq!(sink.sent.len(), 6);
        assert_eq!(sink.sent[3], Command::BatchEnd);
        assert_eq!(sink.sent[4], Command::NoteOff { track: 0, pitch: 1 });
        assert_eq!(version(&sink.sent[5]), 2);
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
        assert_eq!(ob.flush(&mut handle), total);
        assert_eq!(ob.len(), 10 + 4);
        assert_eq!(handle.queued(), total);
        assert_eq!(
            handle.shared.dropped_commands(),
            0,
            "a full queue is never probed with a failing push"
        );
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
