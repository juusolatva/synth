//! Order, coalescing, barriers and batches of the outbox.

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
    ob.push(Command::Panic);
    ob.push(param(2, 5.0));
    ob.push(param(1, 2.0));
    ob.push(param(1, 3.0));
    assert_eq!(ob.len(), 3);
    let mut sink = Recorder::unlimited();
    ob.flush(&mut sink);
    assert_eq!(sink.sent, [param(1, 3.0), Command::Panic, param(2, 5.0)]);
}

#[test]
fn set_param_coalesces_into_a_queued_batch_too() {
    let mut ob = Outbox::new();
    ob.push_batch(vec![param(1, 1.0), Command::Panic]);
    ob.push(param(1, 9.0));
    assert_eq!(
        flushed(ob),
        [
            Command::BatchBegin,
            param(1, 9.0),
            Command::Panic,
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
        Command::FollowLanes,
        // These end the hold a `SetParam` starts.
        play(),
        Command::Transport(TransportCmd::PlayAfter(960)),
        seek(0),
        Command::Transport(TransportCmd::Stop),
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
