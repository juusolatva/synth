//! The live-note queue, and a held key sharing a pitch with the song.

mod common;

use std::sync::{Arc, Mutex};

use common::rig::{RecordingInstrument, instrument_cmd, neutral, pad_param_cmd, strip_cmd};
use common::*;
use engine::live::{LIVE_QUEUE_CAPACITY, LiveNote, LiveProducer, MAX_LIVE_PER_BLOCK};
use engine::mixer::StripRef;
use engine::synth::SynthPatch;
use engine::{Command, Engine, EngineConfig, EngineHandle, NoteEvent, TransportCmd};
use project::ids::{ParamId, synth};

const BEAT_FRAMES: usize = 24_000;
const PITCH: u8 = 60;

fn on(pitch: u8) -> NoteEvent {
    NoteEvent::On { pitch, vel: 100 }
}

fn off(pitch: u8) -> NoteEvent {
    NoteEvent::Off { pitch }
}

fn note_on(pitch: u8) -> Command {
    Command::NoteOn {
        track: 0,
        pitch,
        vel: 100,
    }
}

/// An engine whose track 0 logs the events its instrument is given.
struct Rig {
    engine: Engine,
    handle: EngineHandle,
    live: LiveProducer,
    log: Arc<Mutex<Vec<NoteEvent>>>,
}

impl Rig {
    fn new() -> Self {
        let (engine, mut handle) = common::rig::bare();
        let live = handle.take_live().unwrap();
        let log = Arc::default();
        let mut rig = Self {
            engine,
            handle,
            live,
            log,
        };
        rig.send(strip_cmd(StripRef::Track(0), &neutral()));
        rig.send(recorder(&rig.log));
        rig
    }

    /// One note of `PITCH`, from beat 1 to beat 2, and playing.
    fn playing_song() -> Self {
        Self::playing(song(None))
    }

    fn playing(score: Arc<project::compile::Score>) -> Self {
        let mut rig = Self::new();
        rig.send(Command::SetScore(score));
        rig.transport(TransportCmd::Play);
        rig
    }

    fn send(&mut self, cmd: Command) {
        self.handle.send(cmd).unwrap();
    }

    fn transport(&mut self, cmd: TransportCmd) {
        self.send(Command::Transport(cmd));
    }

    fn key(&mut self, pitch: u8, vel: u8) {
        self.key_on(0, pitch, vel);
    }

    fn key_on(&mut self, track: u8, pitch: u8, vel: u8) {
        let note = LiveNote { track, pitch, vel };
        self.live.push(note).unwrap();
    }

    fn run(&mut self, frames: usize) {
        let mut out = vec![0.0; 2 * frames];
        self.engine.process(&mut out);
        self.handle.collect_garbage();
    }

    /// The events since the last call.
    fn seen(&self) -> Vec<NoteEvent> {
        std::mem::take(&mut self.log.lock().unwrap())
    }
}

fn recorder(log: &Arc<Mutex<Vec<NoteEvent>>>) -> Command {
    instrument_cmd(
        0,
        RecordingInstrument {
            log: Arc::clone(log),
        },
    )
}

fn song(loop_region: Option<(i64, i64)>) -> Arc<project::compile::Score> {
    let note = ev(BEAT, PITCH, 100, BEAT as u32);
    raw_score(vec![(0, vec![note])], loop_region, 1)
}

/// How a key reaches the engine.
#[derive(Debug, Clone, Copy)]
enum Source {
    Queue,
    Command,
}

fn play_key(rig: &mut Rig, source: Source, vel: u8) {
    match source {
        Source::Queue => rig.key(PITCH, vel),
        Source::Command => rig.send(Command::NoteOn {
            track: 0,
            pitch: PITCH,
            vel,
        }),
    }
}

#[test]
fn a_held_key_is_not_cut_by_the_song_note_of_its_pitch() {
    for source in [Source::Queue, Source::Command] {
        let mut rig = Rig::playing_song();
        play_key(&mut rig, source, 100);
        rig.run(3 * BEAT_FRAMES);
        assert_eq!(rig.seen(), [on(PITCH), on(PITCH)], "{source:?}: no off");
        play_key(&mut rig, source, 0);
        rig.run(64);
        assert_eq!(rig.seen(), [off(PITCH)], "{source:?}");
    }
}

#[test]
fn releasing_a_key_does_not_cut_the_song_note_of_its_pitch() {
    for source in [Source::Queue, Source::Command] {
        let mut rig = Rig::playing_song();
        play_key(&mut rig, source, 100);
        rig.run(BEAT_FRAMES + 640);
        play_key(&mut rig, source, 0);
        rig.run(640);
        assert_eq!(rig.seen(), [on(PITCH), on(PITCH)], "{source:?}: not yet");
        rig.run(BEAT_FRAMES);
        assert_eq!(rig.seen(), [off(PITCH)], "{source:?}: the song's own off");
    }
}

#[test]
fn a_command_off_releases_a_live_queue_key() {
    let mut rig = Rig::new();
    rig.key(PITCH, 100);
    rig.run(64);
    rig.send(Command::NoteOff {
        track: 0,
        pitch: PITCH,
    });
    rig.run(64);
    assert_eq!(rig.seen(), [on(PITCH), off(PITCH)]);
}

#[test]
fn a_held_key_survives_a_loop_wrap() {
    // The loop ends inside the song note, so only the wrap releases it.
    let mut rig = Rig::playing(song(Some((0, 3 * BEAT / 2))));
    rig.key(PITCH, 100);
    rig.run(3 * BEAT_FRAMES);
    assert_eq!(rig.seen(), [on(PITCH), on(PITCH), on(PITCH)]);
    rig.key(PITCH, 0);
    rig.run(64);
    assert_eq!(rig.seen(), [off(PITCH)], "the wrap has released the song's");
}

#[test]
fn a_key_pressed_in_the_block_of_the_song_off_is_not_cut() {
    let mut rig = Rig::playing_song();
    // The song note ends at beat 2: the first frame of the block after this.
    rig.run(2 * BEAT_FRAMES);
    assert_eq!(rig.seen(), [on(PITCH)]);
    rig.key(PITCH, 100);
    rig.run(64);
    assert_eq!(rig.seen(), [on(PITCH)]);
}

#[test]
fn all_off_forgets_the_held_keys() {
    let stops = [
        ("panic", Command::Panic),
        ("pause", Command::Transport(TransportCmd::Pause)),
        ("stop", Command::Transport(TransportCmd::Stop)),
        ("seek", Command::Transport(TransportCmd::Seek(0))),
    ];
    for (name, stop) in stops {
        let mut rig = Rig::playing_song();
        rig.key(PITCH, 100);
        rig.run(64);
        rig.send(stop);
        rig.run(64);
        // Does nothing after a panic or a seek, which leave the song playing:
        // only the stop itself may have cleared the keys.
        rig.transport(TransportCmd::Play);
        rig.run(64);
        rig.seen();
        rig.run(3 * BEAT_FRAMES);
        assert_eq!(rig.seen(), [on(PITCH), off(PITCH)], "{name}");
    }
}

#[test]
fn a_new_instrument_or_a_removed_strip_forgets_the_held_keys() {
    for remove in [false, true] {
        let mut rig = Rig::playing_song();
        rig.key(PITCH, 100);
        rig.run(64);
        if remove {
            rig.send(Command::RemoveStrip(StripRef::Track(0)));
            rig.send(strip_cmd(StripRef::Track(0), &neutral()));
        }
        rig.send(recorder(&rig.log));
        rig.run(64);
        rig.seen();
        rig.run(3 * BEAT_FRAMES);
        assert_eq!(rig.seen(), [on(PITCH), off(PITCH)], "remove: {remove}");
    }
}

#[test]
fn a_panic_or_a_new_instrument_forgets_the_song_notes() {
    for panic in [true, false] {
        let mut rig = Rig::playing_song();
        rig.run(BEAT_FRAMES + 640);
        if panic {
            rig.send(Command::Panic);
        } else {
            rig.send(recorder(&rig.log));
        }
        rig.run(64);
        rig.seen();
        // The song note is no longer sounding, so the key releases itself.
        rig.key(PITCH, 100);
        rig.run(64);
        rig.key(PITCH, 0);
        rig.run(64);
        assert_eq!(rig.seen(), [on(PITCH), off(PITCH)], "panic: {panic}");
    }
}

#[test]
fn held_keys_and_song_notes_are_kept_apart_by_track_and_pitch() {
    let mut rig = Rig::new();
    let other = Arc::default();
    rig.send(strip_cmd(StripRef::Track(1), &neutral()));
    rig.send(instrument_cmd(
        1,
        RecordingInstrument {
            log: Arc::clone(&other),
        },
    ));
    let seen_on_other = || std::mem::take(&mut *other.lock().unwrap());
    let note = |pitch| vec![ev(BEAT, pitch, 100, BEAT as u32)];
    let tracks = vec![(0, note(PITCH)), (1, note(PITCH + 1))];
    rig.send(Command::SetScore(raw_score(tracks, None, 1)));
    rig.transport(TransportCmd::Play);
    rig.run(BEAT_FRAMES + 640);
    rig.seen();
    seen_on_other();

    // The song sounds `PITCH` on track 0 only, and nothing on another pitch.
    rig.key_on(1, PITCH, 100);
    rig.key_on(1, PITCH, 0);
    rig.key(PITCH + 5, 100);
    rig.key(PITCH + 5, 0);
    rig.run(64);
    assert_eq!(rig.seen(), [on(PITCH + 5), off(PITCH + 5)]);
    assert_eq!(seen_on_other(), [on(PITCH), off(PITCH)]);

    // Keys held on track 1 filter that track's song offs and no other's.
    rig.key_on(1, PITCH, 100);
    rig.key_on(1, PITCH + 1, 100);
    rig.run(2 * BEAT_FRAMES);
    assert_eq!(rig.seen(), [off(PITCH)]);
    assert_eq!(seen_on_other(), [on(PITCH), on(PITCH + 1)]);
}

#[test]
fn a_patch_swap_keeps_the_held_keys() {
    let mut rig = Rig::playing_song();
    rig.send(note_on(PITCH));
    // Flushes the pending note to the instrument first.
    rig.send(Command::SetPatch(Box::new(engine::PatchSwap {
        track: 0,
        patch: SynthPatch::sine(),
    })));
    rig.run(3 * BEAT_FRAMES);
    assert_eq!(rig.seen(), [on(PITCH), on(PITCH)]);
}

#[test]
fn commands_of_a_block_go_before_its_live_notes() {
    let mut rig = Rig::new();
    rig.key(62, 100);
    rig.send(note_on(61));
    rig.send(Command::Panic);
    rig.run(64);
    assert_eq!(rig.seen(), [on(61), NoteEvent::AllOff, on(62)]);
    // A note queued before the instrument arrives still reaches the new one.
    rig.key(63, 100);
    rig.send(recorder(&rig.log));
    rig.run(64);
    assert_eq!(rig.seen(), [on(63)]);
}

#[test]
fn a_block_takes_a_bounded_number_of_live_notes() {
    let mut rig = Rig::new();
    let note = |k: usize| LiveNote {
        track: 0,
        pitch: (k % 128) as u8,
        vel: 100,
    };
    for k in 0..LIVE_QUEUE_CAPACITY {
        rig.live.push(note(k)).unwrap();
    }
    assert_eq!(rig.live.push(note(7)), Err(note(7)), "full");
    // Stopped, and still drained, in order.
    for block in 0..LIVE_QUEUE_CAPACITY / MAX_LIVE_PER_BLOCK {
        rig.run(64);
        let first = block * MAX_LIVE_PER_BLOCK;
        let want: Vec<_> = (first..first + MAX_LIVE_PER_BLOCK)
            .map(|k| on(note(k).pitch))
            .collect();
        assert_eq!(rig.seen(), want, "block {block}");
    }
    rig.run(64);
    assert_eq!(rig.seen(), []);
}

#[test]
fn a_command_flood_and_live_notes_fit_in_one_block() {
    let mut rig = Rig::new();
    rig.run(64);
    let commands = engine::COMMAND_QUEUE_CAPACITY - 2;
    let mut batch = vec![Command::BatchBegin];
    batch.extend((0..commands).map(|_| note_on(PITCH)));
    batch.push(Command::BatchEnd);
    rig.handle.send_batch(batch).unwrap();
    for _ in 0..MAX_LIVE_PER_BLOCK {
        rig.key(62, 100);
    }
    rig.run(64);
    let seen = rig.seen();
    assert_eq!(seen.len(), commands + MAX_LIVE_PER_BLOCK);
    assert_eq!(seen.last(), Some(&on(62)));
}

#[test]
fn velocity_zero_releases_and_pitches_are_clamped() {
    let mut rig = Rig::new();
    rig.key(200, 100);
    rig.send(note_on(PITCH));
    rig.send(Command::NoteOn {
        track: 0,
        pitch: PITCH,
        vel: 0,
    });
    rig.send(Command::NoteOff {
        track: 0,
        pitch: 255,
    });
    rig.run(64);
    assert_eq!(rig.seen(), [on(PITCH), off(PITCH), off(127), on(127)]);
}

#[test]
fn notes_for_tracks_without_an_instrument_are_dropped() {
    let mut rig = Rig::new();
    for track in [1, 63, 64, 255] {
        let note = LiveNote {
            track,
            pitch: PITCH,
            vel: 100,
        };
        rig.live.push(note).unwrap();
    }
    rig.run(64);
    assert_eq!(rig.seen(), []);
    assert!(rig.handle.take_live().is_none(), "handed out once");
}

/// An engine with a real instrument on track 0, playing a song.
fn sounding(setup: Vec<Command>, notes: Vec<project::compile::ScoreEvent>) -> Rig {
    let (engine, mut handle) = Engine::bare(EngineConfig { sample_rate: SR });
    let live = handle.take_live().unwrap();
    let mut rig = Rig {
        engine,
        handle,
        live,
        log: Arc::default(),
    };
    for cmd in setup {
        rig.send(cmd);
    }
    rig.send(Command::SetScore(raw_score(vec![(0, notes)], None, 1)));
    rig.transport(TransportCmd::Play);
    rig
}

/// [`sounding`], with a key of `PITCH` held from the start.
fn held_over(setup: Vec<Command>, notes: Vec<project::compile::ScoreEvent>) -> Rig {
    let mut rig = sounding(setup, notes);
    rig.key(PITCH, 127);
    rig
}

fn sine_synth() -> Vec<Command> {
    let synth = engine::synth::SynthInstrument::new(SR as f32, SynthPatch::sine());
    vec![
        strip_cmd(StripRef::Track(0), &neutral()),
        instrument_cmd(0, synth),
    ]
}

/// The level after `change` and a tap of the pitch that a long song note plays.
fn level_after_change_and_tap(change: Command) -> f32 {
    let mut rig = sounding(sine_synth(), vec![ev(0, PITCH, 100, 8 * BEAT as u32)]);
    rig.run(BEAT_FRAMES);
    rig.send(change);
    // In the block of the change, which must not see the old song note.
    rig.key(PITCH, 100);
    rig.key(PITCH, 0);
    rig.run(BEAT_FRAMES);
    level(&mut rig)
}

/// The voice count of `patch`, as a knob change.
fn voices_param(patch: SynthPatch) -> Command {
    Command::SetParam {
        id: ParamId::synth(0, synth::VOICES),
        value: f32::from(patch.voices),
    }
}

fn whole_patch(patch: SynthPatch) -> Command {
    Command::SetPatch(Box::new(engine::PatchSwap { track: 0, patch }))
}

#[test]
fn a_new_voice_count_forgets_the_song_notes() {
    let same = SynthPatch::sine();
    let fewer = SynthPatch {
        voices: same.voices - 1,
        ..same
    };
    for (name, change) in [
        ("param", voices_param as fn(SynthPatch) -> _),
        ("patch", whole_patch),
    ] {
        // The voices were released, so the tap ends with its own off.
        let ended = level_after_change_and_tap(change(fewer));
        assert!(ended < 1e-4, "{name}: {ended}");
        // The same count releases nothing: the song note sounds on.
        let kept = level_after_change_and_tap(change(same));
        assert!(kept > 0.05, "{name}: {kept}");
    }
}

/// The master peak of the next quarter of a beat.
fn level(rig: &mut Rig) -> f32 {
    rig.handle.shared.meters.master().take();
    rig.run(BEAT_FRAMES / 4);
    rig.handle.shared.meters.master().take().peak_l
}

/// The key still sounds after the song's notes ended, and stops when let go.
fn assert_sounds_until_released(rig: &mut Rig) {
    rig.run(3 * BEAT_FRAMES);
    let held = level(rig);
    assert!(held > 0.05, "still sounding: {held}");
    rig.key(PITCH, 0);
    rig.run(BEAT_FRAMES);
    let released = level(rig);
    assert!(released < 1e-4, "released: {released}");
}

#[test]
fn a_mono_patch_keeps_the_held_key_under_the_song() {
    for song_pitch in [PITCH, PITCH + 7] {
        let mut setup = sine_synth();
        setup.push(voices_param(SynthPatch {
            voices: 1,
            ..SynthPatch::sine()
        }));
        let mut rig = held_over(setup, vec![ev(BEAT, song_pitch, 100, BEAT as u32)]);
        assert_sounds_until_released(&mut rig);
    }
}

#[test]
fn a_drum_pad_keeps_the_held_key_under_the_song() {
    let setup = vec![
        strip_cmd(StripRef::Track(0), &neutral()),
        common::rig::kit_cmd(),
        pad_param_cmd(common::rig::Pad(0), (synth::AMP_SUSTAIN, 0.8)),
    ];
    let mut rig = held_over(setup, vec![ev(BEAT, PITCH, 100, BEAT as u32)]);
    assert_sounds_until_released(&mut rig);
}
